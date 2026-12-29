// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Tray icons for the menu bar. Programs send their icons to a window of class "Shell_TrayWnd",
//! which is the taskbar's. Ours has the same class and sits in front of it, so it hears of every
//! icon; everything is passed on, and the taskbar works on as if we weren't there.
use crate::win;
use crate::worker::Event;
use egui::ColorImage;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GdiFlush, SelectObject,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;
use winit::event_loop::EventLoopProxy;

#[derive(Clone, PartialEq)]
pub struct Icon {
    window: u32,
    number: u32,
    guid: Option<[u8; 16]>,
    /// The message it wants its clicks in, and how.
    message: u32,
    version: u32,
    hidden: bool,
    pub tip: String,
    /// The program's file name, to know it again after a restart; numbered if it has several icons.
    pub name: String,
    pub art: Option<Arc<ColorImage>>,
}
impl Icon {
    #[cfg(feature = "offscreen")]
    pub fn made_up(n: u32, name: &str, art: Option<Arc<ColorImage>>) -> Self {
        Self {
            window: n,
            number: n,
            guid: None,
            message: 0,
            version: 4,
            hidden: false,
            tip: name.into(),
            name: name.into(),
            art,
        }
    }
    pub fn key(&self) -> (u32, u32) {
        (self.window, self.number)
    }
    fn is(&self, o: &Icon) -> bool {
        if self.guid.is_some() && o.guid.is_some() {
            return self.guid == o.guid;
        }
        self.window != 0 && self.key() == o.key()
    }
}

/// What a program says about one icon.
struct Note {
    what: u32,
    flags: u32,
    icon: Icon,
    handle: u32,
    state: Option<bool>,
}
/// Reads `Shell_NotifyIcon`'s message: a signature, what to do, and a NOTIFYICONDATA as 32-bit
/// programs know it.
fn read(b: &[u8]) -> Option<Note> {
    let n = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    if n(0)? != 0x3475_3423 {
        return None;
    }
    let (what, flags) = (n(4)?, n(20)?);
    let tip: Vec<u16> = b
        .get(32..288)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let state = (flags & 8 != 0)
        .then(|| (n(288).unwrap_or(0) & n(292).unwrap_or(0) & 1, n(292).unwrap_or(0) & 1))
        .filter(|s| s.1 != 0)
        .map(|s| s.0 != 0);
    let guid = (flags & 0x20 != 0).then(|| b.get(944..960)?.try_into().ok()).flatten();
    Some(Note {
        what,
        flags,
        handle: n(28)?,
        state,
        icon: Icon {
            window: n(12)?,
            number: n(16)?,
            guid,
            message: n(24)?,
            version: n(808).unwrap_or(0),
            hidden: false,
            tip: String::from_utf16_lossy(&tip),
            name: String::new(),
            art: None,
        },
    })
}

/// Windows' own volume, network and power icons, which the menu bar draws itself.
fn system(guid: &Option<[u8; 16]>) -> bool {
    guid.is_some_and(|g| {
        (0x73..=0x83).contains(&g[0])
            && g[1..]
                == [
                    0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C,
                ]
    })
}

/// Takes a note into the list; `art` makes a picture of an icon handle. Says whether it changed.
fn take(all: &mut Vec<Icon>, n: Note, art: impl Fn(u32) -> Option<Arc<ColorImage>>) -> bool {
    if system(&n.icon.guid) {
        return false;
    }
    let at = all.iter().position(|i| i.is(&n.icon));
    match (n.what, at) {
        // A second "add" for one that is there comes from programs that think the taskbar restarted.
        (0 | 1, _) => {
            let new = at.is_none();
            // Only an "add" makes one: a change to an unknown icon may be a leftover.
            if new && (n.what == 1 && n.flags & 2 == 0 || n.icon.window == 0) {
                return false;
            }
            let mut i = at.map_or_else(
                || Icon {
                    message: 0,
                    version: 0,
                    tip: String::new(),
                    ..n.icon.clone()
                },
                |i| all[i].clone(),
            );
            // Private Internet Access and others only give the ID in their changes, and no window.
            if n.icon.window != 0 {
                (i.window, i.number) = n.icon.key();
            }
            if n.flags & 1 != 0 {
                i.message = n.icon.message;
            }
            if n.flags & 2 != 0 {
                let a = art(n.handle);
                if i.art.as_deref() != a.as_deref() {
                    i.art = a;
                }
            }
            if n.flags & 4 != 0 {
                i.tip = n.icon.tip;
            }
            if let Some(h) = n.state {
                i.hidden = h;
            }
            match at {
                Some(k) if all[k] == i => false,
                Some(k) => {
                    all[k] = i;
                    true
                }
                None => {
                    all.push(i);
                    true
                }
            }
        }
        (2, Some(k)) => {
            all.remove(k);
            true
        }
        (4, Some(k)) => std::mem::replace(&mut all[k].version, n.icon.version) != n.icon.version,
        _ => false,
    }
}

/// A picture of an icon, 32 px.
fn draw(handle: u32) -> Option<Arc<ColorImage>> {
    const N: usize = 32;
    if handle == 0 {
        return None;
    }
    // Drawn on black and on white: the difference is how see-through it is, whatever kind it is.
    let on = |back: u8| unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: N as i32,
                biHeight: -(N as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(b) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, b.into());
            std::ptr::write_bytes(bits as *mut u8, back, N * N * 4);
            let ok = DrawIconEx(
                dc,
                0,
                0,
                HICON(handle as i32 as isize as _),
                N as i32,
                N as i32,
                0,
                None,
                DI_NORMAL,
            )
            .is_ok();
            let _ = GdiFlush();
            if ok {
                out = Some(std::slice::from_raw_parts(bits as *const u8, N * N * 4).to_vec());
            }
            SelectObject(dc, old);
            let _ = DeleteObject(b.into());
        }
        let _ = DeleteDC(dc);
        out
    };
    let (black, white) = (on(0)?, on(255)?);
    let px: Vec<u8> = black
        .chunks_exact(4)
        .zip(white.chunks_exact(4))
        .flat_map(|(b, w)| {
            let a = 255 - (0..3).map(|i| w[i].saturating_sub(b[i])).min().unwrap();
            [b[2].min(a), b[1].min(a), b[0].min(a), a]
        })
        .collect();
    px.chunks_exact(4)
        .any(|p| p[3] > 0)
        .then(|| Arc::new(ColorImage::from_rgba_premultiplied([N, N], &px)))
}

/// Which icon: its window, its number there, and the ID it may have instead.
type Id = (u32, u32, Option<[u8; 16]>);
/// What the menu bar has, for the thread that compares it with the taskbar.
static HAVE: std::sync::Mutex<Vec<Id>> = std::sync::Mutex::new(vec![]);

struct Tray {
    all: Vec<Icon>,
    leaving: Vec<(Note, Instant)>,
    send: Box<dyn Fn(Vec<Icon>)>,
}
thread_local! { static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) }; }
impl Tray {
    /// Some programs take their icon away and put it back when clicked, and the second half may only
    /// reach the taskbar. So one that is taken away stays until the taskbar has been asked about it.
    fn hear(&mut self, n: Note) {
        self.leaving.retain(|(l, _)| !l.icon.is(&n.icon));
        if n.what == 2 {
            if self.all.iter().any(|i| i.is(&n.icon)) {
                self.leaving.push((n, Instant::now()));
            }
            return;
        }
        if take(&mut self.all, n, draw) {
            self.tell();
        }
    }
    fn tell(&mut self) {
        *HAVE.lock().unwrap() = self.all.iter().map(|i| (i.window, i.number, i.guid)).collect();
        for i in &mut self.all {
            if !i.name.is_empty() {
                continue;
            }
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(HWND(i.window as i32 as isize as _), Some(&mut pid));
            }
            i.name = std::path::Path::new(&win::program(pid).1)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            // Some programs don't say who they are.
            if i.name.is_empty() {
                i.name = win::class(HWND(i.window as i32 as isize as _)).to_lowercase();
            }
        }
        learn(&self.all);
        (self.send)(numbered(
            self.all
                .iter()
                .filter(|i| !i.hidden && i.art.is_some())
                .cloned()
                .collect(),
        ));
    }
}
/// The second icon of a program becomes "name 2", and so on.
fn numbered(mut v: Vec<Icon>) -> Vec<Icon> {
    let mut seen = std::collections::HashMap::new();
    for i in &mut v {
        let n = seen.entry(i.name.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            i.name = format!("{} {n}", i.name);
        }
    }
    v
}

unsafe extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COPYDATA if b.0 != 0 => {
                let d = &*(b.0 as *const COPYDATASTRUCT);
                let note = (d.dwData == 1 && !d.lpData.is_null())
                    .then(|| read(std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize)))
                    .flatten();
                let mut r = 0usize;
                if let Some(t) = win::taskbar()
                    && !(d.dwData == 0 && ours(t, a, d, &mut r))
                {
                    SendMessageTimeoutW(t, m, a, b, SMTO_ABORTIFHUNG, 2000, Some(&mut r));
                }
                if let Some(n) = note {
                    // The taskbar has icons from before we came and turns a second "add" down.
                    if n.what == 0 {
                        r = 1;
                    }
                    TRAY.with(|t| {
                        if let Ok(mut t) = t.try_borrow_mut()
                            && let Some(t) = &mut *t
                        {
                            t.hear(n);
                        }
                    });
                }
                LRESULT(r as isize)
            }
            WM_TIMER if a.0 == QUICK => {
                front(h);
                if QUICK_UNTIL.get().is_none_or(|t| std::time::Instant::now() > t) {
                    let _ = KillTimer(Some(h), QUICK);
                }
                LRESULT(0)
            }
            WM_TIMER if a.0 == AGAIN => {
                let _ = KillTimer(Some(h), AGAIN);
                front(h);
                ask();
                LRESULT(0)
            }
            WM_TIMER if a.0 == REPORT => {
                let _ = KillTimer(Some(h), REPORT);
                TRAY.with(|t| {
                    if let Ok(t) = t.try_borrow()
                        && let Some(t) = &*t
                    {
                        crate::config::log(&format!(
                            "tray icons: {}",
                            t.all.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(", ")
                        ));
                    }
                });
                LRESULT(0)
            }
            // Programs send their icons now, some only after seconds, and the taskbar tends to jump ahead of us just then.
            _ if m == created() => {
                QUICK_UNTIL.set(Some(std::time::Instant::now() + std::time::Duration::from_secs(15)));
                SetTimer(Some(h), QUICK, 10, None);
                front(h);
                LRESULT(0)
            }
            WM_TIMER => {
                TRAY.with(|t| {
                    if let Ok(mut t) = t.try_borrow_mut()
                        && let Some(t) = &mut *t
                    {
                        let n = t.all.len();
                        t.all
                            .retain(|i| IsWindow(Some(HWND(i.window as i32 as isize as _))).as_bool());
                        if t.all.len() != n {
                            t.tell();
                        }
                    }
                });
                settle();
                let new = std::mem::take(&mut *ADOPT.lock().unwrap());
                if !new.is_empty() {
                    TRAY.with(|t| {
                        if let Ok(mut t) = t.try_borrow_mut()
                            && let Some(t) = &mut *t
                        {
                            for i in new {
                                if !t.all.iter().any(|a| a.is(&i)) {
                                    t.all.push(i);
                                }
                            }
                            t.tell();
                        }
                    });
                }
                front(h);
                LRESULT(0)
            }
            // Meant for the taskbar.
            _ if m == WM_COMMAND || (WM_USER..0xC000).contains(&m) => {
                let mut r = 0usize;
                if let Some(t) = win::taskbar() {
                    // Who waits for an answer gets the taskbar's: whether notifications are welcome is asked this way,
                    // and Discord sends none without a yes.
                    if InSendMessageEx(None) & (ISMEX_SEND | ISMEX_REPLIED) == ISMEX_SEND {
                        SendMessageTimeoutW(t, m, a, b, SMTO_ABORTIFHUNG, 2000, Some(&mut r));
                    } else {
                        let _ = PostMessageW(Some(t), m, a, b);
                    }
                }
                LRESULT(r as isize)
            }
            _ => DefWindowProcW(h, m, a, b),
        }
    }
}
/// Icons that were taken away a moment ago: gone, or back without us hearing of it?
fn settle() {
    let due: Vec<Note> = TRAY.with(|t| {
        t.try_borrow_mut()
            .ok()
            .and_then(|mut t| {
                t.as_mut().map(|t| {
                    t.leaving
                        .extract_if(.., |l| l.1.elapsed() > Duration::from_millis(300))
                        .map(|l| l.0)
                        .collect()
                })
            })
            .unwrap_or_default()
    });
    for n in due {
        // Its window as we know it; the note may have come without one.
        let Some(at) = TRAY.with(|t| {
            t.try_borrow()
                .ok()
                .and_then(|t| t.as_ref().and_then(|t| t.all.iter().find(|i| i.is(&n.icon)).cloned()))
        }) else {
            continue;
        };
        // The question goes through our own window, so nothing may be borrowed here.
        if unsafe { IsWindow(Some(HWND(at.window as i32 as isize as _))) }.as_bool()
            && known((at.window, at.number, at.guid))
        {
            ask_one(win::owner(at.window as i32 as isize));
            continue;
        }
        TRAY.with(|t| {
            if let Ok(mut t) = t.try_borrow_mut()
                && let Some(t) = &mut *t
                && take(&mut t.all, n, draw)
            {
                t.tell();
            }
        });
    }
}
/// Whether the taskbar has this icon.
fn known((window, number, guid): Id) -> bool {
    use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
    let mut i = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        ..Default::default()
    };
    // One with an ID of its own is known by that alone.
    match guid {
        Some(g) => i.guidItem = unsafe { std::mem::transmute::<[u8; 16], windows::core::GUID>(g) },
        None => {
            i.hWnd = HWND(window as i32 as isize as _);
            i.uID = number;
        }
    }
    unsafe { Shell_NotifyIconGetRect(&i) }.is_ok()
}
/// Where programs want their clicks, by file name and number: some never send their icon a second
/// time, and with this and the picture Windows keeps, mac larp can restart without losing them.
type Learned = std::collections::BTreeMap<String, (u32, u32, String)>;
fn learned_file() -> std::path::PathBuf {
    crate::config::path().with_file_name("tray.json")
}
fn learned() -> &'static std::sync::Mutex<Learned> {
    static L: std::sync::OnceLock<std::sync::Mutex<Learned>> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        std::sync::Mutex::new(
            std::fs::read(learned_file())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default(),
        )
    })
}
fn learn(all: &[Icon]) {
    if cfg!(test) {
        return;
    }
    let mut l = learned().lock().unwrap();
    let mut new = false;
    // Those with an ID of their own do answer, and their window can't be found by it.
    for i in all
        .iter()
        .filter(|i| i.guid.is_none() && i.message != 0 && i.name.ends_with(".exe"))
    {
        let (key, now) = (format!("{} {}", i.name, i.number), (i.message, i.version));
        // Tips change all the time, so they are only kept along with the rest.
        if l.get(&key).is_none_or(|o| (o.0, o.1) != now) {
            l.insert(key, (now.0, now.1, i.tip.clone()));
            new = true;
        }
    }
    if new && let Ok(b) = serde_json::to_vec_pretty(&*l) {
        let _ = std::fs::write(learned_file(), b);
    }
}
/// Icons put together from what is known of them, on their way to the thread that has the others.
static ADOPT: std::sync::Mutex<Vec<Icon>> = std::sync::Mutex::new(vec![]);
fn adopt(exe: &str, window: u32, number: u32, png: &[u8]) -> bool {
    let Some((message, version, tip)) = learned().lock().unwrap().get(&format!("{exe} {number}")).cloned() else {
        return false;
    };
    let Some(art) = picture(png) else {
        return false;
    };
    ADOPT.lock().unwrap().push(Icon {
        window,
        number,
        guid: None,
        message,
        version,
        hidden: false,
        tip,
        name: exe.into(),
        art: Some(art),
    });
    true
}
/// The picture Windows keeps of an icon, 32 px like the others.
fn picture(png: &[u8]) -> Option<Arc<ColorImage>> {
    let p = image::load_from_memory(png)
        .ok()?
        .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    Some(Arc::new(ColorImage::from_rgba_unmultiplied([32, 32], &p)))
}
/// Pictures of the icons there have been on this machine, for tests.
#[cfg(test)]
pub fn pictures() -> Vec<(String, Arc<ColorImage>)> {
    remembered()
        .into_iter()
        .filter_map(|r| Some((r.0, picture(&r.3)?)))
        .collect()
}
/// Every window that is there, with its process.
fn windows() -> Vec<(u32, isize)> {
    unsafe extern "system" fn add(h: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe {
            (*(l.0 as *mut Vec<(u32, isize)>)).push((win::owner(h.0 as isize), h.0 as isize));
        }
        true.into()
    }
    let mut v = vec![];
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize));
        // Icons may also belong to windows that only take messages.
        // From one to the next: finding each anew starts at the first one every time.
        let mut next = FindWindowExW(Some(HWND_MESSAGE), None, None, None);
        // They may come and go meanwhile, so it must not go on for ever.
        for _ in 0..20_000 {
            let Ok(h) = next else { break };
            v.push((win::owner(h.0 as isize), h.0 as isize));
            next = GetWindow(h, GW_HWNDNEXT);
        }
    }
    v
}
/// Has one program send its icon again, without troubling the others.
fn ask_one(pid: u32) {
    if pid == 0 {
        return;
    }
    for (p, h) in windows() {
        if p == pid {
            unsafe {
                let _ = SendNotifyMessageW(win::hwnd(h), created(), WPARAM(0), LPARAM(0));
            }
        }
    }
}
fn guid(s: &str) -> Option<[u8; 16]> {
    let hex: String = s.chars().filter(char::is_ascii_hexdigit).collect();
    if hex.len() != 32 {
        return None;
    }
    Some(unsafe {
        std::mem::transmute::<windows::core::GUID, [u8; 16]>(windows::core::GUID::from_u128(
            u128::from_str_radix(&hex, 16).ok()?,
        ))
    })
}
/// Every program that ever had an icon, as Windows remembers them for its own settings: file name, number, ID and picture.
fn remembered() -> Vec<(String, u32, Option<[u8; 16]>, Vec<u8>)> {
    use windows::Win32::System::Registry::*;
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    let mut out = vec![];
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\NotifyIconSettings"),
            None,
            KEY_READ,
            &mut root,
        )
        .is_err()
        {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(root, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            let sub = HSTRING::from_wide(&name[..n as usize]);
            let text = |v: PCWSTR| {
                let mut b = [0u16; 1024];
                let mut n = size_of_val(&b) as u32;
                let r = RegGetValueW(
                    root,
                    &sub,
                    v,
                    RRF_RT_REG_SZ,
                    None,
                    Some(b.as_mut_ptr() as _),
                    Some(&mut n),
                );
                if r.is_ok() {
                    String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)])
                } else {
                    String::new()
                }
            };
            let (mut number, mut size) = (0u32, 4u32);
            let _ = RegGetValueW(
                root,
                &sub,
                w!("UID"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut number as *mut _ as _),
                Some(&mut size),
            );
            let exe = text(w!("ExecutablePath"))
                .rsplit('\\')
                .next()
                .unwrap_or_default()
                .to_lowercase();
            // Explorer's are Windows' own.
            if !exe.is_empty() && exe != "explorer.exe" {
                let mut size = 0u32;
                let mut png = vec![];
                if RegGetValueW(
                    root,
                    &sub,
                    w!("IconSnapshot"),
                    RRF_RT_REG_BINARY,
                    None,
                    None,
                    Some(&mut size),
                )
                .is_ok()
                    && size < 1 << 20
                {
                    png = vec![0; size as usize];
                    if RegGetValueW(
                        root,
                        &sub,
                        w!("IconSnapshot"),
                        RRF_RT_REG_BINARY,
                        None,
                        Some(png.as_mut_ptr() as _),
                        Some(&mut size),
                    )
                    .is_err()
                    {
                        png.clear();
                    }
                }
                out.push((exe, number, guid(&text(w!("IconGuid"))), png));
            }
        }
        let _ = RegCloseKey(root);
    }
    out
}
/// What `remembered` gives, read anew only when Windows has written something there.
#[derive(Default)]
struct Memory {
    /// The key, and what is signalled when it changes; None where that can't be had.
    watch: Option<(
        windows::Win32::System::Registry::HKEY,
        windows::Win32::Foundation::HANDLE,
    )>,
    known: Option<Vec<(String, u32, Option<[u8; 16]>, Vec<u8>)>>,
}
impl Memory {
    fn new() -> Self {
        use windows::Win32::System::{Registry::*, Threading::CreateEventW};
        let mut key = HKEY::default();
        let path = w!("Control Panel\\NotifyIconSettings");
        let watch = unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, path, None, KEY_READ, &mut key)
                .ok()
                .and_then(|_| CreateEventW(None, false, false, None))
        };
        let mut m = Self {
            watch: watch.ok().map(|e| (key, e)),
            known: None,
        };
        m.listen();
        m
    }
    /// Windows says it once, so it has to be asked again each time.
    fn listen(&mut self) {
        use windows::Win32::System::Registry::*;
        let what = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        self.watch = self
            .watch
            .filter(|(key, e)| unsafe { RegNotifyChangeKeyValue(*key, true, what, Some(*e), true) }.is_ok());
    }
    /// Whether it had to be read.
    fn look(&mut self) -> bool {
        use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
        let new = self
            .watch
            .is_none_or(|(_, e)| unsafe { WaitForSingleObject(e, 0) } == WAIT_OBJECT_0);
        if new {
            // First of all, or a change while it is read would be missed.
            self.listen();
        }
        if new || self.known.is_none() {
            self.known = Some(remembered());
            return true;
        }
        false
    }
}
/// How long to wait after asking a program for the `n`th time.
fn pause(n: u32) -> Duration {
    if n > 8 {
        return Duration::MAX;
    }
    Duration::from_secs((1u64 << (n - 1).min(6)).min(60))
}
/// Compares the menu bar with the taskbar for as long as the program runs, and asks for what is missing.
fn compare(ours: isize) {
    let mut asked: std::collections::HashMap<(u32, Id), (u32, Instant, bool)> = Default::default();
    let (mut memory, mut running, mut have, mut round) = (Memory::new(), vec![], vec![], 0u32);
    loop {
        std::thread::sleep(Duration::from_millis(700));
        let now = HAVE.lock().unwrap().clone();
        let new = memory.look() | (now != have);
        have = now;
        // An icon that comes the usual way is news already; this is for those that don't.
        round = round.wrapping_add(1);
        if new || round.is_multiple_of(3) {
            running = win::processes();
        }
        asked.retain(|k, _| running.iter().any(|p| p.0 == k.0));
        let mut all = None;
        for (exe, number, guid, png) in memory.known.iter().flatten() {
            let (number, guid) = (*number, *guid);
            for (pid, _) in running.iter().filter(|p| p.1 == *exe) {
                if guid.is_some() && have.iter().any(|h| h.2 == guid) {
                    break;
                }
                // Looking is not free either, for a program without an icon.
                let key = (*pid, (0, number, guid));
                if asked.get(&key).is_some_and(|(n, t, _)| t.elapsed() < pause(*n)) {
                    continue;
                }
                // Its icon is there. Only for one that lacks it, all windows have to be looked through.
                let is_there = |h: &Id| h.1 == number && win::owner(h.0 as i32 as isize) == *pid;
                if guid.is_none() && have.iter().any(is_there) {
                    asked.remove(&key);
                    continue;
                }
                let mut at = None;
                let found = match guid {
                    Some(_) => known((0, 0, guid)),
                    None => {
                        let mine: Vec<u32> = all
                            .get_or_insert_with(windows)
                            .iter()
                            .filter(|w| w.0 == *pid)
                            .map(|w| w.1 as u32)
                            .collect();
                        at = mine.into_iter().find(|&w| known((w, number, None)));
                        at.is_some()
                    }
                };
                // A program without an icon may get one at any time, so that is looked at every few seconds.
                let n = asked.get(&key).filter(|a| a.2 == found).map_or(0, |a| a.0) + 1;
                asked.insert(key, (if found { n } else { n.min(4) }, Instant::now(), found));
                if !found {
                    continue;
                }
                // It was asked twice and says nothing.
                if n > 2
                    && let Some(w) = at
                    && adopt(exe, w, number, png)
                {
                    crate::config::log(&format!(
                        "{exe} does not send its tray icon again; using the one Windows keeps"
                    ));
                    continue;
                }
                if n <= 3 {
                    crate::config::log(&format!(
                        "the taskbar has an icon of {exe} that the menu bar lacks; asking for it"
                    ));
                }
                // Ours goes to the front first, and stays there for the answer.
                unsafe {
                    SendMessageTimeoutW(
                        win::hwnd(ours),
                        created(),
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG,
                        1000,
                        None,
                    );
                }
                ask_one(*pid);
            }
        }
        // One that has arrived is asked for at once if it ever goes missing again.
        asked.retain(|k, _| k.1.2.is_none() || !have.iter().any(|h| h.2 == k.1.2));
    }
}

/// Our own questions about screen space. Windows takes us for the taskbar and leaves the answer
/// in our own memory, where the taskbar can't write; so it gets a copy it can. Says whether it did.
unsafe fn ours(taskbar: HWND, from: WPARAM, d: &COPYDATASTRUCT, r: &mut usize) -> bool {
    use windows::Win32::UI::Shell::{SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared};
    const DATA: usize = 40;
    unsafe {
        if d.cbData != 64 || d.lpData.is_null() {
            return false;
        }
        let mut b = [0u8; 64];
        b.copy_from_slice(std::slice::from_raw_parts(d.lpData as *const u8, 64));
        // Memory shared with another program has a small handle here; ours is a plain address.
        let at = usize::from_le_bytes(b[48..56].try_into().unwrap());
        if at <= u32::MAX as usize || u32::from_le_bytes(b[56..60].try_into().unwrap()) != std::process::id() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(taskbar, Some(&mut pid));
        let here = SHLockShared(HANDLE(at as _), std::process::id());
        if here.is_null() {
            return false;
        }
        let there = SHAllocShared(Some(here), DATA as u32, pid);
        let mut done = false;
        if !there.is_invalid() {
            b[48..56].copy_from_slice(&(there.0 as usize).to_le_bytes());
            b[56..60].copy_from_slice(&pid.to_le_bytes());
            let copy = COPYDATASTRUCT {
                dwData: 0,
                cbData: 64,
                lpData: b.as_mut_ptr() as _,
            };
            SendMessageTimeoutW(
                taskbar,
                WM_COPYDATA,
                from,
                LPARAM(&copy as *const _ as isize),
                SMTO_ABORTIFHUNG,
                2000,
                Some(r),
            );
            let answer = SHLockShared(there, pid);
            if !answer.is_null() {
                std::ptr::copy_nonoverlapping(answer as *const u8, here as *mut u8, DATA);
                let _ = SHUnlockShared(answer);
                done = true;
            }
            let _ = SHFreeShared(there, pid);
        }
        let _ = SHUnlockShared(here);
        done
    }
}
/// Programs find the first window of that class, so ours has to stay before the taskbar's. They
/// also ask it where the taskbar is, so it has the same place, though nobody sees it.
fn front(h: HWND) {
    unsafe {
        let (mut a, mut b) = (RECT::default(), RECT::default());
        let _ = (
            win::taskbar().map(|t| GetWindowRect(t, &mut a)),
            GetWindowRect(h, &mut b),
        );
        if a != b || FindWindowW(w!("Shell_TrayWnd"), None).is_ok_and(|f| f != h) {
            let _ = SetWindowPos(
                h,
                Some(HWND_TOPMOST),
                a.left,
                a.top,
                a.right - a.left,
                a.bottom - a.top,
                SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
        }
    }
}

const QUICK: usize = 2;
const AGAIN: usize = 3;
const REPORT: usize = 4;
thread_local! { static QUICK_UNTIL: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) }; }
/// What the taskbar says when it starts: everyone sends their icons again.
fn created() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}
fn ask() {
    unsafe {
        let _ = SendNotifyMessageW(HWND_BROADCAST, created(), WPARAM(0), LPARAM(0));
    }
}

fn listen(send: Box<dyn Fn(Vec<Icon>)>, announce: bool) -> windows::core::Result<HWND> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: w!("Shell_TrayWnd"),
            ..Default::default()
        };
        RegisterClassW(&class);
        TRAY.set(Some(Tray {
            all: vec![],
            leaving: vec![],
            send,
        }));
        // Never shown; it only has to be found.
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("Shell_TrayWnd"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )?;
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        front(h);
        SetTimer(Some(h), 1, 250, None);
        if announce {
            ask();
            // Once more, for any that were sent while the taskbar was ahead of us.
            SetTimer(Some(h), AGAIN, 2500, None);
            if !cfg!(test) {
                SetTimer(Some(h), REPORT, 21000, None);
            }
        }
        Ok(h)
    }
}

/// Badges travel in this message: the window, and the picture or nothing.
const BADGE: u32 = WM_USER + 0x4F;
type Badges = Box<dyn Fn(isize, String, Option<Arc<ColorImage>>)>;
thread_local! { static BADGES: RefCell<Option<Badges>> = const { RefCell::new(None) }; }

/// Programs ask the taskbar's window for the one with the buttons, and send that their badges. Ours has one too.
fn buttons(tray: HWND, send: Badges) -> windows::core::Result<()> {
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on_button),
            lpszClassName: w!("maclarp buttons"),
            ..Default::default()
        });
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("maclarp buttons"),
            None,
            WS_CHILD,
            0,
            0,
            0,
            0,
            Some(tray),
            None,
            None,
            None,
        )?;
        BADGES.set(Some(send));
        SetPropW(tray, w!("TaskbandHWND"), Some(HANDLE(h.0)))
    }
}
/// Whether the taskbar can make sense of a message that comes from us. Some hold an address in the memory of the
/// one they were sent to, which it can't read there.
fn passes(m: u32, b: isize) -> bool {
    static HOOK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    matches!(
        m.wrapping_sub(WM_USER),
        0x4F | 0x32 | 0x3C | 0x40 | 0x41 | 0x43 | 0x44 | 0x47 | 0x48
    ) || (m == WM_USER + 0x55 && b == 0)
        || m == *HOOK.get_or_init(|| unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) })
}
unsafe extern "system" fn on_button(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        if m == BADGE {
            let window = a.0 as isize;
            let art = draw(b.0 as u32);
            BADGES.with_borrow(|f| {
                if let Some(f) = f {
                    f(window, win::program_of(window), art);
                }
            });
        }
        if passes(m, b.0) {
            let mut r = 0usize;
            if let Some(t) = win::taskbar() {
                let to = HWND(GetPropW(t, w!("TaskbandHWND")).0);
                if !to.is_invalid() {
                    SendMessageTimeoutW(to, m, a, b, SMTO_ABORTIFHUNG, 2000, Some(&mut r));
                }
            }
            return LRESULT(r as isize);
        }
        DefWindowProcW(h, m, a, b)
    }
}

/// Runs for as long as the program does; the icons come as events. Starts only once.
pub fn start(proxy: EventLoopProxy<Event>) {
    static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ONCE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let badges = proxy.clone();
    crate::worker::lasting("tray", move || {
        match listen(
            Box::new(move |v| {
                let _ = proxy.send_event(Event::Tray(v));
            }),
            true,
        ) {
            Ok(h) => {
                let send = move |w, exe, art| {
                    let _ = badges.send_event(Event::Badge(w, exe, art));
                };
                if let Err(e) = buttons(h, Box::new(send)) {
                    crate::config::log(&format!("no badges: {e}"));
                }
                let h = h.0 as isize;
                crate::worker::lasting("tray check", move || compare(h));
            }
            Err(e) => {
                crate::config::log(&format!("no tray icons: {e}"));
                return;
            }
        }
        let mut m = MSG::default();
        while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
            unsafe {
                DispatchMessageW(&m);
            }
        }
    });
}

/// The messages a click leads to: `(wParam, lParam)`.
fn messages(i: &Icon, right: bool, double: bool, (x, y): (i32, i32)) -> Vec<(usize, isize)> {
    let events: &[u32] = match (right, i.version >= 3) {
        (true, false) => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
        (true, true) => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
        (false, _) if double => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        (false, false) => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
        // The last one is NIN_SELECT.
        (false, true) => &[WM_LBUTTONDOWN, WM_LBUTTONUP, WM_USER],
    };
    events
        .iter()
        .map(|&e| {
            if i.version >= 4 {
                (
                    ((y as u32 & 0xFFFF) << 16 | x as u32 & 0xFFFF) as usize,
                    ((i.number & 0xFFFF) << 16 | e) as isize,
                )
            } else {
                (i.number as usize, e as isize)
            }
        })
        .collect()
}
/// Passes a click on to the program. `last` is the click before, for double clicks.
pub fn click(i: &Icon, right: bool, at: (i32, i32), last: &mut Option<((u32, u32), std::time::Instant)>) {
    let double = !right
        && last.is_some_and(|(k, t)| k == i.key() && t.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128);
    *last = (!right && !double).then(|| (i.key(), std::time::Instant::now()));
    let v = messages(i, right, double, at);
    if win::AWAY != 0 {
        println!(
            "would click a tray icon: right {right}, double {double}, {} messages",
            v.len()
        );
        return;
    }
    if i.message == 0 {
        // Windows Security only ever says where its clicks go when it first starts.
        if i.name.starts_with("securityhealth") {
            win::open("windowsdefender:");
        }
        return;
    }
    let h = HWND(i.window as i32 as isize as _);
    unsafe {
        // Its menu or window may come to the front.
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        for (a, b) in v {
            let _ = SendNotifyMessageW(h, i.message, WPARAM(a), LPARAM(b));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(what: u32, flags: u32, number: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 1484];
        for (at, v) in [
            (0, 0x3475_3423),
            (4, what),
            (8, 956),
            (12, 0x1234),
            (16, number),
            (20, flags),
            (24, 0x8001),
            (28, 77),
            (808, 4),
        ] {
            b[at..at + 4].copy_from_slice(&u32::to_le_bytes(v));
        }
        for (i, c) in tip.encode_utf16().enumerate() {
            b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }
    #[test]
    #[ignore]
    fn what_is_remembered_is_read_once() {
        let mut m = Memory::new();
        assert!(m.look() && m.watch.is_some());
        assert!(m.known.as_ref() == Some(&remembered()));
        let t = Instant::now();
        let again = (0..100).filter(|_| m.look()).count();
        println!(
            "MEMORY read {again} times more in 100 looks, {:?} each",
            t.elapsed() / 100
        );
        assert!(again < 3);
    }
    #[test]
    fn icons_come_change_and_go() {
        let art = |h: u32| (h != 0).then(|| Arc::new(ColorImage::filled([1, 1], egui::Color32::RED)));
        let mut v = vec![];
        let mut say = |b: Vec<u8>| {
            let c = take(&mut v, read(&b).unwrap(), art);
            (c, v.clone())
        };
        assert!(say(note(0, 7, 1, "Mail")).0);
        assert!(!say(note(0, 7, 1, "Mail")).0, "a second add changes nothing");
        assert!(say(note(1, 4, 1, "Mail, 2 new")).0);
        assert!(!say(note(1, 4, 9, "Nobody")).0);
        let (told, all) = say(note(4, 0, 1, ""));
        assert!(told, "the menu bar has to know which clicks it wants");
        assert_eq!(
            (all.len(), all[0].tip.as_str(), all[0].version, all[0].message),
            (1, "Mail, 2 new", 4, 0x8001)
        );
        assert!(all[0].art.is_some());
        // Hidden: flag 8, state and mask 1.
        let mut h = note(1, 8, 1, "");
        (h[288], h[292]) = (1, 1);
        assert!(say(h).1[0].hidden);
        assert!(say(note(2, 0, 1, "")).1.is_empty());
        assert!(read(&[1, 2, 3]).is_none());
        let mut own = note(0, 0x27, 3, "Volume");
        own[944..960].copy_from_slice(&[
            0x73, 0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C,
        ]);
        assert!(!say(own).0);
    }
    #[test]
    fn icons_of_one_program_have_their_own_names() {
        let i = |name: &str| Icon {
            name: name.into(),
            ..read(&note(0, 7, 5, "")).unwrap().icon
        };
        assert_eq!(
            numbered(vec![i("a.exe"), i("b.exe"), i("a.exe")])
                .iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>(),
            ["a.exe", "b.exe", "a.exe 2"]
        );
    }
    #[test]
    fn clicks_speak_the_icons_version() {
        let i = |version| Icon {
            version,
            ..read(&note(0, 7, 5, "")).unwrap().icon
        };
        assert_eq!(messages(&i(0), false, false, (9, 9)), [(5, 0x201), (5, 0x202)]);
        assert_eq!(
            messages(&i(4), true, false, (100, 20)),
            [
                (20 << 16 | 100, 5 << 16 | 0x204),
                (20 << 16 | 100, 5 << 16 | 0x205),
                (20 << 16 | 100, 5 << 16 | 0x7B)
            ]
        );
        assert_eq!(messages(&i(0), false, true, (0, 0))[0], (5, 0x203));
    }
    /// For real: an icon of our own goes through us to the taskbar, and so do questions to it.
    #[test]
    #[ignore]
    fn the_taskbar_still_hears_everything() {
        use windows::Win32::UI::Shell::*;
        let ask = || unsafe {
            let mut d = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                ..Default::default()
            };
            (
                SHAppBarMessage(ABM_GETSTATE, &mut d),
                SHAppBarMessage(ABM_GETTASKBARPOS, &mut d),
                d.rc.left,
                d.rc.top,
                d.rc.right,
                d.rc.bottom,
            )
        };
        let before = ask();
        let (tx, rx) = std::sync::mpsc::channel();
        let (ready, go) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let h = listen(
                Box::new(move |v| {
                    let _ = tx.send(v);
                }),
                false,
            )
            .unwrap();
            ready.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
                unsafe {
                    DispatchMessageW(&m);
                }
            }
        });
        let ours = go.recv().unwrap();
        unsafe {
            assert_eq!(
                FindWindowW(w!("Shell_TrayWnd"), None).unwrap().0 as isize,
                ours,
                "ours comes first"
            );
            assert!(win::taskbar().is_some_and(|t| t.0 as isize != ours));
            static HEARD: std::sync::Mutex<Vec<(usize, isize)>> = std::sync::Mutex::new(vec![]);
            extern "system" fn program(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
                if m == 0x8001 {
                    HEARD.lock().unwrap().push((a.0, b.0));
                }
                unsafe { DefWindowProcW(h, m, a, b) }
            }
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(program),
                lpszClassName: w!("maclarpTrayTest"),
                ..Default::default()
            });
            let h = CreateWindowExW(
                Default::default(),
                w!("maclarpTrayTest"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut d = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: h,
                uID: 7,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: 0x8001,
                hIcon: LoadIconW(None, IDI_INFORMATION).unwrap(),
                ..Default::default()
            };
            for (i, c) in "mac larp test".encode_utf16().enumerate() {
                d.szTip[i] = c;
            }
            assert!(Shell_NotifyIconW(NIM_ADD, &d).as_bool());
            let v = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
            let i = v.iter().find(|i| i.tip == "mac larp test").expect("our icon");
            let mut last = None;
            click(i, false, (5, 5), &mut last);
            click(i, false, (5, 5), &mut last);
            click(i, true, (5, 5), &mut last);
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            assert_eq!(
                *HEARD.lock().unwrap(),
                [(7, 0x201), (7, 0x202), (7, 0x203), (7, 0x202), (7, 0x204), (7, 0x205)]
            );
            let solid = i.art.as_ref().unwrap().pixels().iter().filter(|p| p.a() > 200).count();
            let place = Shell_NotifyIconGetRect(&NOTIFYICONIDENTIFIER {
                cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: h,
                uID: 7,
                ..Default::default()
            });
            println!(
                "icon heard, {solid} of 1024 pixels solid; the taskbar knows it: {}",
                place.is_ok()
            );
            assert!(Shell_NotifyIconW(NIM_DELETE, &d).as_bool() && (300..1024).contains(&solid));
            println!("taskbar before {before:?}, through us {:?}", ask());
            assert_eq!(before, ask());
            // The strip the menu bar and the dock ask for.
            let mut d = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: h,
                uEdge: ABE_TOP,
                rc: RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 28,
                },
                ..Default::default()
            };
            assert!(SHAppBarMessage(ABM_NEW, &mut d) != 0);
            SHAppBarMessage(ABM_QUERYPOS, &mut d);
            println!("offered {:?}", d.rc);
            assert!(d.rc.right == 1920 && d.rc.top > 0);
            SHAppBarMessage(ABM_REMOVE, &mut d);
        }
    }
    /// Right-clicks every real tray icon once and says which programs answer with a menu.
    #[test]
    #[ignore]
    fn every_menu_opens() {
        use std::time::Duration;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            listen(
                Box::new(move |v| {
                    let _ = tx.send(v);
                }),
                true,
            )
            .unwrap();
            let mut m = MSG::default();
            while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
                unsafe {
                    DispatchMessageW(&m);
                }
            }
        });
        // Steam takes its time. ONLY limits it to one program.
        let only = std::env::var("ONLY").unwrap_or_default();
        let (t, mut all) = (std::time::Instant::now(), vec![]);
        while t.elapsed() < Duration::from_secs(if only.is_empty() { 10 } else { 60 })
            && (only.is_empty() || !all.iter().any(|i: &Icon| i.name == only))
        {
            if let Ok(v) = rx.recv_timeout(Duration::from_millis(200)) {
                all = v;
            }
        }
        all.retain(|i| only.is_empty() || i.name == only);
        println!("{} icons after {:?}", all.len(), t.elapsed());
        unsafe extern "system" fn add(h: HWND, l: LPARAM) -> windows::core::BOOL {
            unsafe {
                if IsWindowVisible(h).as_bool() {
                    (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
                }
            }
            true.into()
        }
        let windows = || {
            let mut v: Vec<isize> = vec![];
            unsafe {
                let _ = EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize));
            }
            v
        };
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        // Input of our own is what lets us hand the front to another program.
        let nudge = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_MOVE,
                    ..Default::default()
                },
            },
        };
        for i in &all {
            let before = windows();
            unsafe {
                SendInput(&[nudge], size_of::<INPUT>() as i32);
            }
            let h = HWND(i.window as i32 as isize as _);
            unsafe {
                SetLastError(WIN32_ERROR(0));
            }
            let sent = unsafe { SendNotifyMessageW(h, WM_NULL, WPARAM(0), LPARAM(0)) }.is_ok();
            click(i, true, (1200, 40), &mut None);
            let mut new = vec![];
            for _ in 0..12 {
                std::thread::sleep(Duration::from_millis(100));
                new = windows().into_iter().filter(|w| !before.contains(w)).collect();
                if !new.is_empty() {
                    break;
                }
            }
            let what: Vec<String> = new
                .iter()
                .map(|&w| {
                    let mut r = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(win::hwnd(w), &mut r);
                    }
                    format!(
                        "{} {},{} {}x{}",
                        win::class(win::hwnd(w)),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top
                    )
                })
                .collect();
            println!(
                "{:28} v{} message {:X} reachable {sent}  {}",
                i.name,
                i.version,
                i.message,
                if what.is_empty() {
                    "NO MENU".into()
                } else {
                    what.join(" | ")
                }
            );
            unsafe {
                let _ = PostMessageW(Some(h), WM_CANCELMODE, WPARAM(0), LPARAM(0));
                for w in &new {
                    if win::class(win::hwnd(*w)) == "#32768" {
                        let _ = PostMessageW(Some(win::hwnd(*w)), WM_KEYDOWN, WPARAM(0x1B), LPARAM(0));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(150));
            win::activate(front);
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    /// As Private Internet Access does it, on every click too.
    #[test]
    fn changes_without_a_window_leave_it_where_it_is() {
        let art = |h: u32| (h != 0).then(|| Arc::new(ColorImage::filled([1, 1], egui::Color32::RED)));
        let with = |what: u32, flags: u32, window: u32, id: u8| {
            let mut b = note(what, flags | 0x20, 0, "PIA");
            b[12..16].copy_from_slice(&window.to_le_bytes());
            b[944..960].fill(id);
            read(&b).unwrap()
        };
        let mut v = vec![];
        assert!(take(&mut v, with(0, 3, 0x1234, 7), art));
        take(&mut v, with(4, 3, 0x1234, 7), art);
        take(&mut v, with(1, 2, 0, 7), art);
        take(&mut v, with(1, 0x90, 0, 7), art);
        assert_eq!(
            (v.len(), v[0].key(), v[0].message),
            (1, (0x1234, 0), 0x8001),
            "still there, and clicks still reach it"
        );
        // Another one of the same window has its own ID, and nothing comes from an unknown one without a window.
        assert!(take(&mut v, with(0, 3, 0x1234, 8), art));
        assert!(!take(&mut v, with(1, 2, 0, 9), art));
        assert_eq!(v.len(), 2);
        assert!(take(&mut v, with(2, 0, 0, 7), art));
        assert_eq!((v.len(), v[0].guid), (1, Some([8; 16])));
    }
    /// For real: a program takes its icon away and puts it back, but only the taskbar hears the second half.
    /// Asks and sends as other programs do. Nothing of it can be seen.
    #[test]
    #[ignore = "stands in for the taskbar for a moment"]
    fn questions_are_answered_and_badges_arrive() {
        use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
        use windows::Win32::UI::Shell::{ITaskbarList3, SHQueryUserNotificationState, TaskbarList};
        let (tx, rx) = std::sync::mpsc::channel();
        let h = listen(Box::new(|_| {}), false).unwrap();
        buttons(
            h,
            Box::new(move |w, exe, art| tx.send((w, exe, art.is_some())).unwrap()),
        )
        .unwrap();
        let ours = h.0 as isize;
        let other = std::thread::spawn(move || unsafe {
            win::com_init();
            let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_ALL).unwrap();
            list.HrInit().unwrap();
            let icon = LoadIconW(None, IDI_WARNING).unwrap();
            let h = win::hwnd(ours);
            list.SetOverlayIcon(h, icon, w!("3 unread")).unwrap();
            list.SetOverlayIcon(h, HICON::default(), None).unwrap();
            SHQueryUserNotificationState().unwrap().0
        });
        let mut m = MSG::default();
        while !other.is_finished() {
            // A running mac larp wants that place too.
            front(h);
            unsafe {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let state = other.join().unwrap();
        unsafe { DestroyWindow(h).unwrap() };
        let got: Vec<_> = rx.try_iter().collect();
        println!("state {state}, badges {got:?}");
        assert!((1..=7).contains(&state), "no answer: {state}");
        assert_eq!(
            got.iter().map(|g| (g.0, g.2)).collect::<Vec<_>>(),
            [(ours, true), (ours, false)]
        );
    }
    #[test]
    #[ignore]
    fn one_put_back_behind_our_back_stays() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (ready, go) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let h = listen(
                Box::new(move |v| {
                    let _ = tx.send(v);
                }),
                false,
            )
            .unwrap();
            ready.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
                unsafe {
                    DispatchMessageW(&m);
                }
            }
        });
        let ours = win::hwnd(go.recv().unwrap());
        unsafe extern "system" fn program(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, a, b) }
        }
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(program),
                lpszClassName: w!("maclarpTrayBack"),
                ..Default::default()
            });
            let h = CreateWindowExW(
                Default::default(),
                w!("maclarpTrayBack"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let icon = LoadIconW(None, IDI_INFORMATION).unwrap().0 as usize as u32;
            let say = |to: HWND, what: u32| {
                let mut b = note(what, 7, 9, "mac larp back");
                b[12..16].copy_from_slice(&(h.0 as usize as u32).to_le_bytes());
                b[28..32].copy_from_slice(&icon.to_le_bytes());
                let d = COPYDATASTRUCT {
                    dwData: 1,
                    cbData: b.len() as u32,
                    lpData: b.as_mut_ptr() as _,
                };
                SendMessageW(
                    to,
                    WM_COPYDATA,
                    Some(WPARAM(h.0 as usize)),
                    Some(LPARAM(&d as *const _ as isize)),
                )
                .0
            };
            let id = (h.0 as usize as u32, 9, None);
            let there = || {
                rx.try_iter()
                    .last()
                    .map(|v: Vec<Icon>| v.iter().any(|i| i.tip == "mac larp back"))
            };
            say(ours, 0);
            assert_eq!((there(), known(id)), (Some(true), true));
            say(ours, 2);
            say(win::taskbar().unwrap(), 0);
            std::thread::sleep(Duration::from_millis(1000));
            let kept = (there(), known(id));
            // And one that is really gone goes.
            say(ours, 2);
            std::thread::sleep(Duration::from_millis(1000));
            assert_eq!((kept, there(), known(id)), ((None, true), Some(false), false));
        }
    }
    #[test]
    fn ids_are_read_as_windows_keeps_them() {
        assert_eq!(
            guid("{7820AE73-23E3-4229-82C1-E41CB67D5B9C}"),
            Some([
                0x73, 0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C
            ])
        );
        assert_eq!((guid(""), guid("{12}")), (None, None));
    }
    #[test]
    fn asks_less_and_less_often() {
        let waits: Vec<u64> = (1..=8).map(|n| pause(n).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(pause(9), Duration::MAX, "some never answer");
    }
}
