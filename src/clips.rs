// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What was copied lately, for Win + V. It is kept in memory only and gone when mac larp ends. What is pinned can be
//! saved, if the settings say so: encrypted by Windows for this account. Nothing of it is ever logged.
use crate::win;
use crate::worker::Event;
use egui::ColorImage;
use image::codecs::bmp::BmpDecoder;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use windows::ApplicationModel::DataTransfer::Clipboard;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};
use winit::event_loop::EventLoopProxy;

/// As many as Windows keeps, besides what is pinned.
const MOST: usize = 25;
/// Together they take no more than this, and a single text no more than Windows takes.
const ROOM: usize = 64 << 20;
const TEXT: usize = 4 << 20;
const PICTURE: usize = 256 << 20;
/// Pictures are shown this large, pixels.
const LARGE: (u32, u32) = (420, 140);

const UNICODE: u32 = 13;
const DIB: u32 = 8;
const HTML: PCWSTR = w!("HTML Format");
const RTF: PCWSTR = w!("Rich Text Format");
const PNG: PCWSTR = w!("PNG");

/// Everything needed to paste it again as it was.
#[derive(Default, PartialEq)]
struct Whole {
    text: String,
    html: Vec<u8>,
    rtf: Vec<u8>,
    /// A picture, if there is no text.
    png: Vec<u8>,
}
impl Whole {
    fn size(&self) -> usize {
        self.text.len() + self.html.len() + self.rtf.len() + self.png.len()
    }
}
#[derive(Clone)]
pub struct Clip {
    pub id: u64,
    whole: Arc<Whole>,
    /// Its beginning, or empty for a picture.
    pub text: String,
    pub art: Option<Arc<ColorImage>>,
    pub pinned: bool,
}
impl Clip {
    fn new(whole: Whole, pinned: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let art = image::load_from_memory(&whole.png).ok().map(|i| {
            let i = i.thumbnail(LARGE.0, LARGE.1).into_rgba8();
            let size = [i.width() as usize, i.height() as usize];
            Arc::new(ColorImage::from_rgba_unmultiplied(size, i.as_raw()))
        });
        Self {
            id: NEXT.fetch_add(1, Relaxed),
            text: if art.is_some() {
                String::new()
            } else {
                beginning(&whole.text)
            },
            whole: Arc::new(whole),
            art,
            pinned,
        }
    }
}

/// The newest first.
static ALL: Mutex<Vec<Clip>> = Mutex::new(vec![]);
/// Whether anything is remembered.
static ON: AtomicBool = AtomicBool::new(false);
/// Whether pinned ones are saved.
static KEEP: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// What is to be pasted, and the window it goes to; without one it is only put on the clipboard.
static PASTE: Mutex<Option<(Arc<Whole>, Option<isize>)>> = Mutex::new(None);
static TELL: OnceLock<EventLoopProxy<Event>> = OnceLock::new();

/// Begins or ends remembering, as the settings say.
pub fn follow(proxy: &EventLoopProxy<Event>, on: bool, keep: bool) {
    let _ = TELL.set(proxy.clone());
    // Only a change while it runs: at the start there is nothing yet, and saving that would lose the pinned ones.
    if KEEP.swap(keep, Relaxed) != keep && (ON.load(Relaxed) || !keep) {
        save();
    }
    let on = on && allowed();
    if ON.swap(on, Relaxed) == on {
        return;
    }
    if !on {
        ALL.lock().unwrap().clear();
        let h = WINDOW.swap(0, Relaxed);
        if h != 0 {
            let _ = unsafe { PostMessageW(Some(HWND(h as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        return;
    }
    if keep {
        *ALL.lock().unwrap() = saved();
    }
    if win::AWAY == 0 {
        std::thread::spawn(listen);
    }
}
/// Whoever looks after this PC can forbid a history.
pub fn allowed() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("Software\\Policies\\Microsoft\\Windows\\System"),
            w!("AllowClipboardHistory"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        );
    }
    v != 0
}
/// The pinned ones, then the others, each with the newest first.
pub fn all() -> Vec<Clip> {
    let mut v = ALL.lock().unwrap().clone();
    v.sort_by_key(|c| !c.pinned);
    v
}
/// Pins it, or lets it go again.
pub fn pin(id: u64) {
    if let Some(c) = ALL.lock().unwrap().iter_mut().find(|c| c.id == id) {
        c.pinned = !c.pinned;
    }
    trim(&mut ALL.lock().unwrap());
    save();
}
pub fn forget(id: u64) {
    let mut pinned = false;
    ALL.lock().unwrap().retain(|c| {
        pinned |= c.id == id && c.pinned;
        c.id != id
    });
    if pinned {
        save();
    }
}
/// Forgets everything that isn't pinned, here and in the history of Windows.
pub fn clear() {
    ALL.lock().unwrap().retain(|c| c.pinned);
    if win::AWAY != 0 {
        return println!("would clear the clipboard history of Windows");
    }
    std::thread::spawn(|| {
        win::com_init();
        if let Err(e) = Clipboard::ClearHistory() {
            crate::config::log(&format!("could not clear the clipboard history of Windows: {e}"));
        }
    });
}
/// Puts it on the clipboard again and pastes it into this window, if there is one.
pub fn paste(id: u64, to: Option<isize>) {
    let found = ALL.lock().unwrap().iter().find(|c| c.id == id).map(|c| c.whole.clone());
    let h = WINDOW.load(Relaxed);
    if h == 0 {
        #[cfg(feature = "offscreen")]
        PASTED.store(id, Relaxed);
        return println!("would paste one");
    }
    *PASTE.lock().unwrap() = found.map(|w| (w, to));
    let _ = unsafe { PostMessageW(Some(HWND(h as _)), WM_APP, WPARAM(0), LPARAM(0)) };
}

/// All of a text, for our own windows.
pub fn text_of(id: u64) -> Option<String> {
    let all = ALL.lock().unwrap();
    all.iter().find(|c| c.id == id).map(|c| c.whole.text.clone())
}
/// Puts it on the clipboard and has the app paste it.
fn send(h: HWND, what: &Arc<Whole>, to: Option<isize>) {
    if !write(h, what) {
        return crate::config::log("nothing was pasted: another program has the clipboard");
    }
    used(what);
    let Some(to) = to else { return };
    win::ready_for_keys(to);
    // Others look at whatever is new on the clipboard, such as the history of Windows. An app that is told to paste
    // meanwhile finds it taken, and many then paste nothing at all.
    std::thread::sleep(std::time::Duration::from_millis(30));
    drop(Open::new(h));
    win::send_keys(&[0x11, 0x56]);
    crate::config::detail(|| format!("pasted into {}", win::program_of(win::foreground())));
}
/// What was pasted is the newest again.
fn used(what: &Arc<Whole>) {
    let mut all = ALL.lock().unwrap();
    if let Some(i) = all.iter().position(|c| Arc::ptr_eq(&c.whole, what)) {
        let c = all.remove(i);
        all.insert(0, c);
    }
    drop(all);
    if let Some(t) = TELL.get() {
        let _ = t.send_event(Event::Clips);
    }
}

fn remember(whole: Whole) {
    if whole.size() == 0 {
        return;
    }
    let mut all = ALL.lock().unwrap();
    // The same again is still one, and stays pinned.
    let new = match all.iter().position(|c| *c.whole == whole) {
        Some(i) => all.remove(i),
        None => Clip::new(whole, false),
    };
    all.insert(0, new);
    trim(&mut all);
    drop(all);
    if let Some(t) = TELL.get() {
        let _ = t.send_event(Event::Clips);
    }
}
/// The oldest make room, but never the newest or what is pinned.
fn trim(all: &mut Vec<Clip>) {
    let (mut n, mut size) = (0, 0);
    all.retain(|c| {
        if c.pinned {
            return true;
        }
        n += 1;
        size += c.whole.size();
        n == 1 || n <= MOST && size <= ROOM
    });
}

/// Hears of everything that is copied, until its window is closed.
fn listen() {
    unsafe extern "system" fn on(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            match m {
                // Some programs copy in several steps, and others look at it first.
                WM_CLIPBOARDUPDATE => {
                    SetTimer(Some(h), 1, 80, None);
                }
                WM_TIMER => {
                    let _ = KillTimer(Some(h), 1);
                    // What was put there from here is known already.
                    if GetClipboardOwner().is_ok_and(|o| o == h) {
                        return LRESULT(0);
                    }
                    if let Some(w) = read(h) {
                        remember(w);
                    }
                }
                WM_APP => {
                    let what = PASTE.lock().unwrap().take();
                    if let Some((what, to)) = what {
                        send(h, &what, to);
                    }
                }
                WM_DESTROY => {
                    let _ = RemoveClipboardFormatListener(h);
                    PostQuitMessage(0);
                }
                _ => return DefWindowProcW(h, m, w, l),
            }
            LRESULT(0)
        }
    }
    unsafe {
        let me: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("maclarpClips");
        // Only the first one gets to do this, which is enough.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on),
            hInstance: me,
            lpszClassName: class,
            ..Default::default()
        });
        let (ex, style, over) = (WINDOW_EX_STYLE(0), WINDOW_STYLE(0), Some(HWND_MESSAGE));
        let Ok(h) = CreateWindowExW(ex, class, class, style, 0, 0, 0, 0, over, None, Some(me), None) else {
            return crate::config::log("nothing tells what is copied: no window");
        };
        if let Err(e) = AddClipboardFormatListener(h) {
            crate::config::log(&format!("nothing tells what is copied: {e}"));
        }
        WINDOW.store(h.0 as isize, Relaxed);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    }
}
/// The clipboard, open for us; it closes by itself. Another program may have it for a moment.
struct Open;
impl Open {
    fn new(h: HWND) -> Option<Self> {
        (0..20).find_map(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            unsafe { OpenClipboard(Some(h)) }.ok().map(|_| Self)
        })
    }
    fn get(&self, format: u32, most: usize) -> Option<Vec<u8>> {
        unsafe {
            IsClipboardFormatAvailable(format).ok()?;
            let m = HGLOBAL(GetClipboardData(format).ok()?.0);
            let n = GlobalSize(m);
            let at = GlobalLock(m) as *const u8;
            if at.is_null() {
                return None;
            }
            let v = (n <= most).then(|| std::slice::from_raw_parts(at, n).to_vec());
            let _ = GlobalUnlock(m);
            v
        }
    }
    fn set(&self, format: u32, what: &[u8]) -> bool {
        unsafe {
            let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, what.len()) else {
                return false;
            };
            let to = GlobalLock(m) as *mut u8;
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(what.as_ptr(), to, what.len());
                let _ = GlobalUnlock(m);
                // From here on it belongs to Windows.
                if SetClipboardData(format, Some(HANDLE(m.0))).is_ok() {
                    return true;
                }
            }
            let _ = GlobalFree(Some(m));
            false
        }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}
fn named(name: PCWSTR) -> u32 {
    unsafe { RegisterClipboardFormatW(name) }
}
/// What is on the clipboard, unless the program that copied it, such as one for passwords, wants it to be forgotten.
fn read(h: HWND) -> Option<Whole> {
    let c = Open::new(h)?;
    let secret = [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("Clipboard Viewer Ignore"),
    ];
    let there = |f: PCWSTR| unsafe { IsClipboardFormatAvailable(named(f)) }.is_ok();
    let may = c.get(named(w!("CanIncludeInClipboardHistory")), 64);
    if secret.into_iter().any(there) || may.is_some_and(|v| v.iter().take(4).all(|b| *b == 0)) {
        return None;
    }
    let text = c.get(UNICODE, TEXT).map(|v| words(&v)).unwrap_or_default();
    if !text.is_empty() {
        let more = |f| c.get(named(f), TEXT).unwrap_or_default();
        return Some(Whole {
            text,
            html: more(HTML),
            rtf: more(RTF),
            png: vec![],
        });
    }
    let png = c.get(named(PNG), ROOM / 2).filter(|v| v.starts_with(b"\x89PNG"));
    let dib = if png.is_none() { c.get(DIB, PICTURE) } else { None };
    // The others can have it back while this one is made smaller.
    drop(c);
    let png = png.or_else(|| to_png(&dib?)).filter(|p| p.len() <= ROOM / 2)?;
    Some(Whole {
        png,
        ..Default::default()
    })
}
fn write(h: HWND, what: &Whole) -> bool {
    let dib = to_dib(&what.png);
    let Some(c) = Open::new(h) else { return false };
    if unsafe { EmptyClipboard() }.is_err() {
        return false;
    }
    if let Some(d) = dib {
        c.set(named(PNG), &what.png);
        return c.set(DIB, &d);
    }
    for (format, v) in [(HTML, &what.html), (RTF, &what.rtf)] {
        if !v.is_empty() {
            c.set(named(format), v);
        }
    }
    let text: Vec<u8> = what.text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    c.set(UNICODE, &text)
}
/// Text as it is on the clipboard: up to the first zero.
fn words(v: &[u8]) -> String {
    let all = v.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    String::from_utf16_lossy(&all.take_while(|c| *c != 0).collect::<Vec<_>>())
}
fn to_png(dib: &[u8]) -> Option<Vec<u8>> {
    let d = BmpDecoder::new_without_file_header(Cursor::new(dib)).ok()?;
    let mut out = Cursor::new(vec![]);
    let i = image::DynamicImage::from_decoder(d).ok()?;
    i.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}
/// For programs that only take plain pictures: without anything see-through, on white.
fn to_dib(png: &[u8]) -> Option<Vec<u8>> {
    let i = image::load_from_memory(png).ok()?.into_rgba8();
    let mut v = Vec::with_capacity(40 + i.as_raw().len());
    v.extend(40u32.to_le_bytes());
    v.extend(i.width().to_le_bytes());
    v.extend(i.height().to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(32u16.to_le_bytes());
    v.extend([0; 24]);
    for row in i.rows().rev() {
        for p in row {
            let [r, g, b, a] = p.0.map(u32::from);
            let on = |c: u32| ((c * a + 255 * (255 - a)) / 255) as u8;
            v.extend([on(b), on(g), on(r), 255]);
        }
    }
    Some(v)
}
/// As much as fits, on few lines.
fn beginning(s: &str) -> String {
    let lines = s.lines().map(str::trim).filter(|l| !l.is_empty()).take(3);
    let s: Vec<String> = lines.map(|l| l.chars().take(160).collect()).collect();
    if s.is_empty() {
        "(only spaces)".into()
    } else {
        s.join("\n")
    }
}

fn file() -> PathBuf {
    crate::config::path().with_file_name("pins.dat")
}
/// Writes down what is pinned, or takes the file away when nothing is or nothing is to be saved.
fn save() {
    // One after the other, and each with what is pinned by then.
    static ONE: Mutex<()> = Mutex::new(());
    std::thread::spawn(|| {
        let _one = ONE.lock().unwrap();
        let mut v = all();
        v.retain(|c| c.pinned && KEEP.load(Relaxed));
        let f = file();
        if v.is_empty() {
            let _ = std::fs::remove_file(f);
            return;
        }
        let tmp = f.with_extension("tmp");
        let done = sealed(&packed(v.iter().map(|c| &*c.whole)), true)
            .is_some_and(|v| std::fs::write(&tmp, v).and_then(|_| std::fs::rename(&tmp, &f)).is_ok());
        if !done {
            crate::config::log("could not save what is pinned");
        }
    });
}
fn saved() -> Vec<Clip> {
    let all = std::fs::read(file()).ok().and_then(|v| sealed(&v, false));
    let all = all.map(|v| unpacked(&v)).unwrap_or_default();
    all.into_iter().map(|w| Clip::new(w, true)).collect()
}
/// Encrypted for this account on this PC, or back again.
fn sealed(what: &[u8], close: bool) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB {
        cbData: what.len().try_into().ok()?,
        pbData: what.as_ptr() as _,
    };
    let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let quiet = CRYPTPROTECT_UI_FORBIDDEN;
        if close {
            CryptProtectData(&from, None, None, None, None, quiet, &mut to).ok()?;
        } else {
            CryptUnprotectData(&from, None, None, None, None, quiet, &mut to).ok()?;
        }
        let v = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData as _)));
        Some(v)
    }
}
/// Four parts for each, and before every part how long it is.
fn packed<'a>(all: impl Iterator<Item = &'a Whole>) -> Vec<u8> {
    let mut v = vec![];
    for w in all {
        for part in [w.text.as_bytes(), &w.html, &w.rtf, &w.png] {
            v.extend((part.len() as u32).to_le_bytes());
            v.extend(part);
        }
    }
    v
}
fn unpacked(mut v: &[u8]) -> Vec<Whole> {
    let mut part = || {
        let (n, rest) = v.split_first_chunk::<4>()?;
        let (p, rest) = rest.split_at_checked(u32::from_le_bytes(*n) as usize)?;
        v = rest;
        Some(p.to_vec())
    };
    std::iter::from_fn(|| {
        Some(Whole {
            text: String::from_utf8(part()?).ok()?,
            html: part()?,
            rtf: part()?,
            png: part()?,
        })
    })
    .collect()
}

/// For the full test: the one that was pasted last.
#[cfg(feature = "offscreen")]
pub static PASTED: AtomicU64 = AtomicU64::new(0);
/// For the full test.
#[cfg(feature = "offscreen")]
pub fn as_if_new() {
    ALL.lock().unwrap().clear();
    ON.store(false, Relaxed);
    KEEP.store(false, Relaxed);
}
#[cfg(feature = "offscreen")]
pub fn on_disk() -> Option<usize> {
    std::fs::read(file()).ok().map(|_| saved().len())
}
#[cfg(feature = "offscreen")]
pub fn make_up() {
    let text = |t: String| Whole {
        text: t,
        ..Default::default()
    };
    let red = image::RgbaImage::from_pixel(420, 200, image::Rgba([255, 0, 0, 255]));
    let mut png = Cursor::new(vec![]);
    red.write_to(&mut png, image::ImageFormat::Png).unwrap();
    ALL.lock().unwrap().clear();
    for i in (0..9).rev() {
        remember(text(format!("Number {i}")));
    }
    remember(Whole {
        png: png.into_inner(),
        ..Default::default()
    });
    remember(text("Several\nlines of\ntext".into()));
    remember(text("The first thing that was copied".into()));
}

/// Things nobody copied, two of them pinned, for a picture.
#[cfg(all(test, not(feature = "offscreen")))]
pub fn examples() {
    let sky = image::RgbaImage::from_fn(420, 260, |x, y| {
        let (a, b) = (x as f32 / 420.0, y as f32 / 260.0);
        image::Rgba([
            (250.0 - 120.0 * b) as u8,
            (120.0 + 70.0 * a) as u8,
            (110.0 + 130.0 * b) as u8,
            255,
        ])
    });
    let mut png = Cursor::new(vec![]);
    sky.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let text = |t: &str, pinned| {
        let text = t.into();
        Clip::new(
            Whole {
                text,
                ..Default::default()
            },
            pinned,
        )
    };
    let picture = Whole {
        png: png.into_inner(),
        ..Default::default()
    };
    *ALL.lock().unwrap() = vec![
        text("See you at eight, in front of the library", false),
        Clip::new(picture, false),
        text("Milk, eggs, bread", false),
        text("12 Example Street\nSampletown", true),
        text("https://github.com/alternatefunction/mac-larp", true),
        text("Thanks, I'll have a look tomorrow!", false),
    ];
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(t: &str) -> Whole {
        Whole {
            text: t.into(),
            ..Default::default()
        }
    }
    #[test]
    fn long_texts_are_cut() {
        assert_eq!(beginning("  a \n\n b\nc\nd"), "a\nb\nc");
        assert_eq!(beginning(&"x".repeat(5000)).len(), 160);
        assert_eq!(beginning(" \n "), "(only spaces)");
        assert_eq!(words(&[65, 0, 66, 0, 0, 0, 67, 0]), "AB");
    }
    #[test]
    fn the_oldest_make_room_but_not_what_is_pinned() {
        let mut v: Vec<Clip> = (0..40).map(|i| Clip::new(text(&i.to_string()), i == 39)).collect();
        trim(&mut v);
        assert_eq!((v.len(), v[0].text.as_str(), v[25].text.as_str()), (26, "0", "39"));
        // One that is too large alone is kept until the next one.
        let large = || Clip::new(text(&"x".repeat(ROOM + 1)), false);
        let mut v = vec![large(), Clip::new(text("a"), false)];
        trim(&mut v);
        assert_eq!(v.len(), 1);
    }
    #[test]
    fn pictures_come_back_as_they_were() {
        let mut i = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]));
        i.put_pixel(0, 0, image::Rgba([200, 100, 50, 255]));
        let mut png = Cursor::new(vec![]);
        i.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let back = to_png(&to_dib(&png.into_inner()).unwrap()).unwrap();
        assert_eq!(image::load_from_memory(&back).unwrap().into_rgba8(), i);
        assert!(to_png(&[1, 2, 3]).is_none() && to_dib(&[]).is_none());
    }
    /// On the real clipboard, with a text nobody minds. Never says what else is there.
    #[test]
    #[ignore]
    fn what_is_copied_is_remembered_unless_it_is_secret() {
        std::thread::spawn(listen);
        let wait = || std::thread::sleep(std::time::Duration::from_millis(500));
        wait();
        let h = HWND(WINDOW.load(Relaxed) as _);
        let known = |t: &str| ALL.lock().unwrap().iter().filter(|c| c.whole.text == t).count();
        let one = Whole {
            html: b"<b>test</b>".to_vec(),
            ..text("mac larp pin test")
        };
        let set = |format: PCWSTR| {
            let c = Open::new(HWND::default()).unwrap();
            unsafe { EmptyClipboard() }.unwrap();
            let t: Vec<u8> = "mac larp secret\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
            c.set(named(format), &[0; 4]);
            c.set(UNICODE, &t);
        };
        for f in [
            w!("CanIncludeInClipboardHistory"),
            w!("ExcludeClipboardContentFromMonitorProcessing"),
        ] {
            set(f);
            wait();
            assert_eq!(known("mac larp secret"), 0);
        }
        // Twice the same is one.
        for _ in 0..2 {
            assert!(write(h, &one));
            wait();
            assert_eq!(known("mac larp pin test"), 1);
        }
        assert!(read(h).is_some_and(|w| w.html.starts_with(&one.html)));
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    #[test]
    fn what_is_saved_cant_be_read_but_comes_back() {
        let all = [
            Whole {
                html: b"<b>pinned words</b>".to_vec(),
                rtf: vec![7; 9],
                ..text("pinned words \u{1F355}")
            },
            Whole {
                png: vec![1, 2, 3],
                ..Default::default()
            },
        ];
        let v = packed(all.iter());
        let shut = sealed(&v, true).unwrap();
        assert!(!shut.windows(6).any(|w| w == b"pinned"));
        assert!(unpacked(&sealed(&shut, false).unwrap()) == all);
        // A file that was cut off or changed.
        assert!(sealed(&shut[..shut.len() - 9], false).is_none());
        assert_eq!(unpacked(&v[..v.len() - 1]).len(), 1);
    }
}
