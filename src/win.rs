// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Everything that talks to Windows: windows, apps, icons, app bars, status, input.
use egui::ColorImage;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

pub const EXPLORER: &str = "Microsoft.Windows.Explorer";

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub target: String,
}

/// A window that belongs to an app without being one of its own: see `is_piece`.
#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub hwnd: isize,
    /// Its place from the front, counted together with those of the apps.
    pub z: usize,
    pub frame: (i32, i32, i32, i32),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    pub app: String,
    pub name: String,
    /// 0 is frontmost.
    pub z: usize,
    /// Left, top, right and bottom on screen; None when minimized.
    pub frame: Option<(i32, i32, i32, i32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub battery: Option<(u8, bool)>,
    /// None offline, Some(true) Wi-Fi, Some(false) wired.
    pub network: Option<bool>,
    pub volume: Option<(f32, bool)>,
    /// The microphone is muted; None without one.
    pub mic: Option<bool>,
    pub trash_full: bool,
}

pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

fn take(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

// ------------------------------------------------------------------ apps

/// Whether a shortcut leads to something to read, such as a manual or a web page, and not to a program.
/// Games have internet shortcuts too, but theirs don't lead to the web; `text` is what is in such a file.
fn only_read(to: &str, text: impl Fn(&str) -> Option<String>) -> bool {
    const READ: [&str; 12] = [
        "pdf", "chm", "hlp", "htm", "html", "mht", "txt", "rtf", "md", "doc", "docx", "xps",
    ];
    let web = |s: &str| s.starts_with("http:") || s.starts_with("https:");
    let to = to.to_lowercase();
    match Path::new(&to).extension().and_then(|e| e.to_str()) {
        _ if web(&to) => true,
        Some("url") => text(&to).is_some_and(|t| {
            t.lines()
                .filter_map(|l| l.trim().to_lowercase().strip_prefix("url=").map(str::to_string))
                .any(|u| web(&u))
        }),
        Some(e) => READ.contains(&e),
        None => false,
    }
}

/// Every app the Start menu knows, Store apps included.
pub fn installed_apps() -> Vec<App> {
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else {
            return out;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return out;
        };
        loop {
            let mut one = [None];
            let mut n = 0;
            if items.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(item) = one[0].take() else { break };
            let (Ok(id), Ok(name)) = (
                item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING),
                item.GetDisplayName(SIGDN_NORMALDISPLAY),
            ) else {
                continue;
            };
            let target = item
                .cast::<IShellItem2>()
                .and_then(|i| i.GetString(&PKEY_Link_TargetParsingPath))
                .map(take)
                .unwrap_or_default();
            let (id, name) = (take(id), take(name));
            // Start also lists uninstallers, readmes and web links; they aren't apps.
            let page = |f: &str| std::fs::read(f).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
            if only_read(&id, page) || only_read(&target, page) || name.to_lowercase().contains("uninstall") {
                continue;
            }
            program_is(&id, &target, false);
            out.push(App { id, name, target });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// `id` as something the shell can parse.
fn shell_path(id: &str) -> String {
    if Path::new(id).is_absolute() && Path::new(id).exists() {
        id.into()
    } else {
        format!("shell:AppsFolder\\{id}")
    }
}

/// Test builds only say what they would do to other programs.
fn only_says(what: std::fmt::Arguments) -> bool {
    if AWAY != 0 {
        println!("would {what}");
    }
    AWAY != 0
}

pub fn launch(id: &str) {
    // Started like any other app, File Explorer would first come up a second time, only to have the first one open the
    // window. Its shortcut asks that one right away.
    if AWAY == 0 && id == EXPLORER && explorer_key() && !above_us(foreground()) {
        return send_keys(&[0x5B, 0x45]);
    }
    open(&shell_path(id));
}
/// Whether Win + E still opens File Explorer; it can be turned off.
fn explorer_key() -> bool {
    let off = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let gone = reg_string(off, w!("DisabledHotkeys")).is_some_and(|s| s.to_uppercase().contains('E'));
    let all = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer");
    !gone && !reg_on(all, w!("NoWinKeys"))
}

/// Opens a file, folder or URI without blocking the UI.
pub fn open(target: &str) {
    verb(target, "");
}

/// What Windows offers to do with an app, by the names it has for that itself. Takes a moment.
pub fn verbs(id: &str) -> Vec<String> {
    com_init();
    let read = || unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(shell_path(id)), None)?;
        let all: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
        let menu = CreatePopupMenu()?;
        let _ = all.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
        let mut v = vec![];
        for i in 0..GetMenuItemCount(Some(menu)).max(0) {
            let (n, mut name) = (GetMenuItemID(menu, i), [0u16; 80]);
            // Lines and submenus have no number.
            if (1..=0x7FFF).contains(&n)
                && all
                    .GetCommandString(
                        n as usize - 1,
                        GCS_VERBW,
                        None,
                        windows::core::PSTR(name.as_mut_ptr() as _),
                        80,
                    )
                    .is_ok()
            {
                let end = name.iter().position(|c| *c == 0).unwrap_or(80);
                v.push(String::from_utf16_lossy(&name[..end]).to_lowercase());
            }
        }
        let _ = DestroyMenu(menu);
        windows::core::Result::Ok(v)
    };
    read().unwrap_or_default()
}
/// The path under which Windows does something with an app.
pub fn app_path(id: &str) -> String {
    shell_path(id)
}

/// Does one of the things Windows' own menu offers for a file or app; "" opens it.
pub fn verb(target: &str, verb: &'static str) {
    if only_says(format_args!("{} {target}", if verb.is_empty() { "open" } else { verb })) {
        return;
    }
    let target = target.to_string();
    std::thread::spawn(move || unsafe {
        com_init();
        let ours = Opener::new();
        // Whatever opens may come to the front, also if another program does the opening.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let (file, name) = (HSTRING::from(target.as_str()), HSTRING::from(verb));
        if verb == "openas" && !is_admin() {
            let ask = OPENASINFO {
                pcszFile: PCWSTR(file.as_ptr()),
                pcszClass: PCWSTR::null(),
                oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
            };
            let _ = SHOpenWithDialog(Some(ours.0), &ask);
            return;
        }
        let properties = verb == "properties";
        // What is opened from here gets no more rights than it would have in Explorer.
        if is_admin() && !properties && verb != "runas" {
            if let Err(e) = open_as_user(&target, "", verb) {
                crate::config::log(&format!("could not open {target} without administrator rights: {e}"));
            }
            return;
        }
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC
                | if verb.is_empty() {
                    Default::default()
                } else {
                    SEE_MASK_INVOKEIDLIST
                },
            // The properties stay when this window goes.
            hwnd: if properties { HWND::default() } else { ours.0 },
            lpVerb: if verb.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(name.as_ptr())
            },
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if ShellExecuteExW(&mut info).is_err() {
            eprintln!("could not open {target}");
        }
        // The shell may still be handing the launch over on this apartment.
        let since = std::time::Instant::now();
        while since.elapsed().as_millis() < 2000 || properties && has_window(ours.0) {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    });
}

/// Runs what was typed as a command, from the user's own folder as Windows' Run does. It is written down nowhere.
pub fn run(line: crate::run::Line, admin: bool) {
    if only_says(format_args!("run {line:?}, as administrator: {admin}")) {
        return;
    }
    std::thread::spawn(move || unsafe {
        com_init();
        let ours = Opener::new();
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let failed = |e: windows::core::Error| crate::config::log(&format!("could not run a command: {e}"));
        // It gets no more rights than it would have from Run.
        if is_admin() && !admin {
            return open_as_user(&line.file, &line.args, "").unwrap_or_else(failed);
        }
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let [file, args, home] = [&line.file, &line.args, &home].map(|s| HSTRING::from(s.as_str()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            hwnd: ours.0,
            lpVerb: if admin { w!("runas") } else { PCWSTR::null() },
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            lpDirectory: PCWSTR(home.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Err(e) = ShellExecuteExW(&mut info) {
            failed(e);
        }
    });
}

/// Whether this thread shows a window besides this one.
fn has_window(but: HWND) -> bool {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let found = &mut *(l.0 as *mut (HWND, bool));
            found.1 |= h != found.0 && IsWindowVisible(h).as_bool();
            (!found.1).into()
        }
    }
    let mut found = (but, false);
    unsafe {
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    found.1
}

/// Windows only lets the program in front bring up new windows, and questions about administrator rights: for any other
/// they stay behind, or are just a button that blinks in the taskbar, which is hidden. So a window without a size is in
/// front while something opens, and what was there gets its place back if nothing came.
struct Opener(HWND, isize);
static OPENER: std::sync::Mutex<(isize, isize)> = std::sync::Mutex::new((0, 0));
impl Opener {
    fn new() -> Self {
        let (at, before) = (cursor(), foreground());
        let h = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("Static"),
                w!("mac larp opens something"),
                WS_POPUP | WS_VISIBLE,
                at.0,
                at.1,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap_or_default();
        if !h.is_invalid() {
            *OPENER.lock().unwrap() = (h.0 as isize, before_opener(before));
            take_keyboard(h.0 as isize);
        }
        Self(h, before)
    }
}
impl Drop for Opener {
    fn drop(&mut self) {
        if self.0.is_invalid() {
            return;
        }
        if foreground() == self.0.0 as isize {
            activate(before_opener(self.1));
        }
        unsafe {
            let _ = DestroyWindow(self.0);
        }
        let mut o = OPENER.lock().unwrap();
        if o.0 == self.0.0 as isize {
            *o = (0, 0);
        }
    }
}
/// The window that is really in front: what was there before, if this one is only there to open something.
pub fn before_opener(h: isize) -> isize {
    let o = *OPENER.lock().unwrap();
    if o.0 != 0 && o.0 == h { o.1 } else { h }
}

/// Windows' question whether a program may have administrator rights, while it is no more than a button in the taskbar.
pub fn is_uac(class: &str) -> bool {
    class.starts_with("$$$Secure UAP")
}
/// Brings that question up, unless it comes by itself or a game has the screen.
pub fn show_uac(h: isize) {
    if AWAY != 0 {
        return;
    }
    std::thread::spawn(move || {
        for wait in [250, 600, 1200] {
            std::thread::sleep(std::time::Duration::from_millis(wait));
            let front = foreground();
            if front == h || !exists(h) {
                return;
            }
            if !fullscreen(before_opener(front)) {
                activate(h);
            }
        }
    });
}

/// Name and target of a file dropped on the dock.
pub fn app_from_file(path: &Path) -> App {
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut id = path.to_string_lossy().into_owned();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
        unsafe {
            if let Ok(t) = SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(id.as_str()), None)
                .and_then(|i| i.GetString(&PKEY_Link_TargetParsingPath))
            {
                let t = take(t);
                if t.to_lowercase().ends_with(".exe") && Path::new(&t).exists() {
                    id = t;
                }
            }
        }
    }
    App {
        target: id.clone(),
        id,
        name,
    }
}

// ------------------------------------------------------------------ icons

fn bitmap_pixels(bmp: HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut b = BITMAP::default();
        if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as _)) == 0 {
            return None;
        }
        let (w, h) = (b.bmWidth, b.bmHeight.abs());
        let mut info = bitmap_info(w, h);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let n = GetDIBits(
            dc,
            bmp,
            0,
            h as u32,
            Some(px.as_mut_ptr() as _),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if n == 0 {
            return None;
        }
        px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        if px.chunks_exact(4).all(|p| p[3] == 0) {
            px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        Some((w as usize, h as usize, px))
    }
}

fn bitmap_info(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// 256 px icon, premultiplied.
/// The program that each app runs as, for those whose name doesn't say it.
static PROGRAMS: std::sync::Mutex<BTreeMap<String, String>> = std::sync::Mutex::new(BTreeMap::new());
/// Takes note of the program of an app.
fn program_is(id: &str, exe: &str, runs: bool) {
    if id == EXPLORER || Path::new(id).is_absolute() || !Path::new(exe).is_absolute() {
        return;
    }
    let mut all = PROGRAMS.lock().unwrap();
    // What it really runs as counts for more than what starts it.
    if runs || !all.contains_key(id) {
        all.insert(id.into(), exe.into());
    }
}
fn icon_program(id: &str) -> Option<PathBuf> {
    if Path::new(id).is_absolute() {
        return Some(id.into());
    }
    PROGRAMS.lock().unwrap().get(id).map(PathBuf::from)
}
/// The icon in its file. Apps out of the Store have pictures instead.
fn own_icon(id: &str, side: i32) -> Option<ColorImage> {
    icon_program(id)
        .filter(|_| !id.contains('!') || Path::new(id).is_absolute())
        .and_then(|p| file_icon(&p, side))
}
/// Is another one once the program of an app was replaced or moved.
pub fn icon_stamp(id: &str) -> Option<(PathBuf, std::time::SystemTime, u64)> {
    let p = icon_program(id)?;
    let m = std::fs::metadata(&p).ok()?;
    Some((p, m.modified().ok()?, m.len()))
}
/// The icon in a program's own file. Windows goes on handing out the old one after an update, even when told.
fn file_icon(exe: &Path, side: i32) -> Option<ColorImage> {
    use std::os::windows::ffi::OsStrExt;
    let mut name = [0u16; 260];
    let path: Vec<u16> = exe.as_os_str().encode_wide().collect();
    name.get_mut(..path.len())
        .filter(|n| n.len() < 260)?
        .copy_from_slice(&path);
    unsafe {
        let mut icon = [HICON::default()];
        PrivateExtractIconsW(&name, 0, side, side, Some(&mut icon), None, 0);
        if icon[0].is_invalid() {
            return None;
        }
        let mut ii = ICONINFO::default();
        let ok = GetIconInfo(icon[0], &mut ii);
        let _ = DestroyIcon(icon[0]);
        ok.ok()?;
        let r = bitmap_pixels(ii.hbmColor);
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DeleteObject(ii.hbmMask.into());
        let (w, h, px) = r?;
        Some(ColorImage::from_rgba_unmultiplied([w, h], &px))
    }
}
/// An app's icon as it is now. A shortcut may have one of its own, so for those Windows is asked; if that says the same
/// as before although the program is another one, `new_app_icon` knows better.
pub fn app_icon(id: &str) -> Option<ColorImage> {
    let shell = shell_icon(id);
    let side = shell.as_ref().map_or(256, |i| i.width() as i32);
    if shell.is_some() && !Path::new(id).is_absolute() {
        return shell;
    }
    own_icon(id, side).or(shell)
}
/// Tells one icon from another without keeping it: a large one takes a quarter of a megabyte.
pub fn mark_of(i: &ColorImage) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (i.width(), i.as_raw()).hash(&mut h);
    h.finish()
}
/// The same for a program that was just replaced; `old` is the mark of how it looked.
pub fn new_app_icon(id: &str, old: Option<u64>) -> Option<ColorImage> {
    let now = app_icon(id);
    if now.is_none() || now.as_ref().map(mark_of) != old {
        return now;
    }
    let side = now.as_ref().map_or(256, |i| i.width() as i32);
    own_icon(id, side).or(now)
}
fn shell_icon(id: &str) -> Option<ColorImage> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(shell_path(id)), None).ok()?;
        let get = |s: i32| {
            let bmp = f
                .GetImage(SIZE { cx: s, cy: s }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
                .ok()?;
            let r = bitmap_pixels(bmp);
            let _ = DeleteObject(bmp.into());
            r
        };
        let (mut w, mut h, mut px) = get(256)?;
        // Old programs have no large icon; Windows then puts the small one in the middle of an
        // empty 256 px square. Ask for the small one itself.
        let clear = |x: usize, y: usize| px[(y * w + x) * 4 + 3] < 40;
        if (w, h) == (256, 256)
            && (90..166).all(|i| [70, 80, 176, 186].iter().all(|&e| clear(i, e) && clear(e, i)))
            && let Some(small) = get(48)
        {
            (w, h, px) = small;
        }
        Some(ColorImage::from_rgba_premultiplied([w, h], &px))
    }
}

pub fn trash_icon(full: bool) -> Option<ColorImage> {
    unsafe {
        let mut info = SHSTOCKICONINFO {
            cbSize: size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        SHGetStockIconInfo(
            if full { SIID_RECYCLERFULL } else { SIID_RECYCLER },
            SHGSI_SYSICONINDEX,
            &mut info,
        )
        .ok()?;
        let list: windows::Win32::UI::Controls::IImageList = SHGetImageList(SHIL_JUMBO as i32).ok()?;
        let icon = list.GetIcon(info.iSysImageIndex, 1).ok()?;
        let mut ii = ICONINFO::default();
        let ok = GetIconInfo(icon, &mut ii);
        let _ = DestroyIcon(icon);
        ok.ok()?;
        let r = bitmap_pixels(ii.hbmColor);
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DeleteObject(ii.hbmMask.into());
        let (w, h, px) = r?;
        Some(ColorImage::from_rgba_unmultiplied([w, h], &px))
    }
}

// ------------------------------------------------------------------ windows

pub fn text(h: HWND) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

pub fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TOOLWINDOW) || (ex.contains(WS_EX_NOACTIVATE) && !ex.contains(WS_EX_APPWINDOW)) {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) && !ex.contains(WS_EX_APPWINDOW) {
            return false;
        }
        if GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        cloaked == 0 && !matches!(class(h).as_str(), "Progman" | "WorkerW")
    }
}

/// Every window of an app, minimized ones too.
pub fn app_windows() -> Vec<isize> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<isize>)).push(h.0 as isize) };
        true.into()
    }
    let mut all: Vec<isize> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all.retain(|&h| is_app_window(hwnd(h)));
    all
}
fn window_ids(h: HWND) -> (Option<String>, String) {
    unsafe {
        let mut id = SHGetPropertyStoreForWindow::<IPropertyStore>(h)
            .and_then(|s| s.GetValue(&PKEY_AppUserModel_ID))
            .ok()
            .map(|v| v.to_string())
            .filter(|s| !s.is_empty());
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let (own, exe) = program(pid);
        if id.is_none() {
            id = own;
        }
        (id, exe)
    }
}

pub fn program_of(h: isize) -> String {
    program(owner(h)).1
}
/// The app ID a process has of its own, if any, and its program file.
pub fn program(pid: u32) -> (Option<String>, String) {
    unsafe {
        let (mut id, mut exe) = (None, String::new());
        if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            if QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok() {
                exe = String::from_utf16_lossy(&b[..n as usize]);
            }
            let mut n = b.len() as u32;
            if GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr()))).is_ok() && n > 1 {
                id = Some(String::from_utf16_lossy(&b[..n as usize - 1]));
            }
            let _ = CloseHandle(p);
        }
        (id, exe)
    }
}

/// Steam's own program, when this one is the helper that has its windows.
fn steam(exe: &str) -> Option<String> {
    let p = Path::new(exe);
    if !p.file_name()?.eq_ignore_ascii_case("steamwebhelper.exe") {
        return None;
    }
    let bin = p
        .ancestors()
        .find(|d| d.file_name().is_some_and(|f| f.eq_ignore_ascii_case("bin")))?;
    Some(bin.parent()?.join("Steam.exe").to_string_lossy().into_owned())
}
/// Whether a window is still there.
pub fn exists(h: isize) -> bool {
    AWAY != 0 || unsafe { IsWindow(Some(hwnd(h))) }.as_bool()
}

/// Which app a window belongs to: its own ID, else the Start entry with the same program,
/// else the program itself.
pub fn resolve(id: Option<&str>, exe: &str, apps: &[App]) -> App {
    if let Some(a) = id.and_then(|id| apps.iter().find(|a| a.id.eq_ignore_ascii_case(id))) {
        return a.clone();
    }
    // Steam's windows belong to a helper of its own, steamwebhelper.exe, some folders below it.
    let steam = steam(exe);
    let exe = steam.as_deref().unwrap_or(exe);
    let name = Path::new(exe)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // Before targets: plenty of folder shortcuts in Start also "run" explorer.exe.
    if name.eq_ignore_ascii_case("explorer")
        && let Some(a) = apps.iter().find(|a| a.id == EXPLORER)
    {
        return a.clone();
    }
    if !exe.is_empty()
        && let Some(a) = apps.iter().find(|a| a.target.eq_ignore_ascii_case(exe))
    {
        return a.clone();
    }
    // Self-updating apps start through a launcher beside a versioned folder:
    // Discord\Update.exe runs Discord\app-1.0\Discord.exe.
    let low = exe.to_lowercase();
    let beside = |a: &&App| {
        a.name.eq_ignore_ascii_case(&name)
            && Path::new(&a.target.to_lowercase())
                .parent()
                .is_some_and(|d| d.components().count() > 3 && Path::new(&low).starts_with(d))
    };
    if let Some(a) = apps.iter().find(beside) {
        return a.clone();
    }
    App {
        id: exe.into(),
        name,
        target: exe.into(),
    }
}

/// Windows puts the next window in front when one closes. That must not be one of a test, which nobody sees.
#[cfg(feature = "offscreen")]
pub fn never_in_front(h: isize) {
    unsafe {
        let ex = GetWindowLongW(hwnd(h), GWL_EXSTYLE) | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as i32;
        SetWindowLongW(hwnd(h), GWL_EXSTYLE, ex);
    }
}
/// The desktop with the wallpaper, over the whole screen.
fn is_desktop(h: isize) -> bool {
    let h = hwnd(h);
    if !matches!(class(h).as_str(), "Progman" | "WorkerW") || !unsafe { IsWindowVisible(h) }.as_bool() {
        return false;
    }
    let (s, mut r) = (screen(), RECT::default());
    unsafe { GetWindowRect(h, &mut r) }.is_ok()
        && r.left <= s.left
        && r.top <= s.top
        && r.right >= s.right
        && r.bottom >= s.bottom
}
/// Those behind the desktop, of windows from front to back. Win + D minimizes what it can and puts the desktop in front
/// of the rest, such as games.
fn under_desktop(all: &[isize], desktop: impl Fn(isize) -> bool) -> Vec<isize> {
    let at = all.iter().position(|h| desktop(*h));
    at.map_or(vec![], |i| all[i + 1..].to_vec())
}

/// Whether glass shows a window that is no app's own: some build what they show from several, such as a start page that
/// lies over the main one. Not what anything can be seen through, or what is on top of everything.
pub fn is_piece(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if [WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_EX_NOREDIRECTIONBITMAP]
            .iter()
            .any(|f| ex.contains(*f))
        {
            return false;
        }
        if ex.contains(WS_EX_LAYERED) {
            let (mut alpha, mut how) = (0, LAYERED_WINDOW_ATTRIBUTES_FLAGS::default());
            let known = GetLayeredWindowAttributes(h, None, Some(&mut alpha), Some(&mut how)).is_ok();
            if !known || how.contains(LWA_COLORKEY) || how.contains(LWA_ALPHA) && alpha < 255 {
                return false;
            }
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        // Hints and the like aren't worth a picture of their own.
        cloaked == 0
            && frame(h.0 as isize).is_some_and(|f| f.2 - f.0 >= 100 && f.3 - f.1 >= 100)
            && !is_shell(h)
            && !matches!(class(h).as_str(), "Progman" | "WorkerW")
    }
}
/// Hides every window of ours at once.
pub fn hide_ours() {
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> BOOL {
        unsafe {
            let mut pid = 0;
            let its = GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != std::process::id() || !IsWindowVisible(h).as_bool() {
                return true.into();
            }
            // Those of other threads must not keep us waiting, and nobody would do it later for those of this one.
            let _ = if its == thread() {
                ShowWindow(h, SW_HIDE)
            } else {
                ShowWindowAsync(h, SW_HIDE)
            };
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(0));
    }
    next_picture();
}

/// The windows of apps.
#[cfg(test)]
pub fn list_windows(apps: &[App], known: &mut std::collections::HashMap<isize, App>) -> Vec<Win> {
    list_all(apps, known).0
}
/// The windows of apps, and what else is behind glass.
pub fn list_all(apps: &[App], known: &mut std::collections::HashMap<isize, App>) -> (Vec<Win>, Vec<Piece>) {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<isize>)).push(h.0 as isize) };
        true.into()
    }
    let mut all: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    let me = std::process::id();
    let under = if AWAY == 0 {
        under_desktop(&all, is_desktop)
    } else {
        vec![]
    };
    let foreign = |h: isize| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
        pid != me
    };
    let (apps_own, rest): (Vec<_>, Vec<_>) = all
        .into_iter()
        .enumerate()
        .filter(|w| unsafe { IsWindowVisible(hwnd(w.1)) }.as_bool() && foreign(w.1))
        .partition(|w| is_app_window(hwnd(w.1)));
    let pieces = rest
        .into_iter()
        .filter(|w| !under.contains(&w.1) && is_piece(hwnd(w.1)))
        .filter_map(|(z, h)| {
            Some(Piece {
                hwnd: h,
                z,
                frame: frame(h)?,
            })
        })
        .collect();
    let mut out: Vec<Win> = apps_own
        .into_iter()
        .map(|(z, h)| {
            let app = known.entry(h).or_insert_with(|| {
                let (id, exe) = window_ids(hwnd(h));
                let app = resolve(id.as_deref(), &exe, apps);
                program_is(&app.id, &exe, true);
                app
            });
            Win {
                hwnd: h,
                title: text(hwnd(h)),
                app: app.id.clone(),
                name: app.name.clone(),
                z,
                frame: if under.contains(&h) { None } else { frame(h) },
            }
        })
        .collect();
    known.retain(|h, _| out.iter().any(|w| w.hwnd == *h));
    // EnumWindows is in z-order, which changes with every click; the dock wants a stable order.
    out.sort_by_key(|w| w.hwnd);
    (out, pieces)
}

/// Something other than places has changed since this was last taken back.
pub static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Rings whenever a window opens, closes, moves or comes to the front. Never returns.
pub fn window_changes(ring: std::sync::mpsc::SyncSender<()>) {
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    thread_local! { static RING: std::cell::RefCell<Option<std::sync::mpsc::SyncSender<()>>> = const { std::cell::RefCell::new(None) }; }
    unsafe extern "system" fn heard(_: HWINEVENTHOOK, event: u32, h: HWND, object: i32, child: i32, _: u32, _: u32) {
        // Only whole windows: not carets, the pointer or things inside a window.
        if object != 0 || child != 0 || unsafe { GetAncestor(h, GA_ROOT) } != h {
            return;
        }
        // Many programs keep moving windows nobody sees.
        let places = event == EVENT_OBJECT_LOCATIONCHANGE;
        if places && !unsafe { IsWindowVisible(h) }.as_bool() {
            return;
        }
        if places {
            crate::live::moved();
        }
        if !places {
            CHANGED.store(true, std::sync::atomic::Ordering::Release);
        }
        if event == EVENT_SYSTEM_MINIMIZESTART {
            crate::stage::heard(h.0 as isize);
        }
        if event == EVENT_OBJECT_LOCATIONCHANGE || event == EVENT_OBJECT_SHOW {
            crate::fill::heard(h.0 as isize);
        }
        RING.with_borrow(|r| {
            if let Some(r) = r {
                let _ = r.try_send(());
            }
        });
    }
    RING.set(Some(ring));
    unsafe {
        for (from, to) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            let _ = SetWinEventHook(
                from,
                to,
                None,
                Some(heard),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

/// Every window that lies in front of this one.
pub fn above(h: isize) -> Vec<isize> {
    let (mut v, mut at) = (vec![], hwnd(h));
    // The order may change meanwhile, so it must not go on for ever.
    while v.len() < 2000 {
        match unsafe { GetWindow(at, GW_HWNDPREV) } {
            Ok(n) if !n.is_invalid() => {
                v.push(n.0 as isize);
                at = n;
            }
            _ => break,
        }
    }
    v
}
/// What is visible of a window, without the invisible borders Windows adds for resizing.
pub fn frame(h: isize) -> Option<(i32, i32, i32, i32)> {
    if is_minimized(h) {
        return None;
    }
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    Some((r.left - AWAY, r.top, r.right - AWAY, r.bottom))
}

pub fn week_starts_monday() -> bool {
    use windows::Win32::Globalization::*;
    let mut b = [0u16; 4];
    unsafe {
        GetLocaleInfoEx(windows::core::PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut b));
    }
    b[0] == b'0' as u16
}

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

/// A game or video covers the whole primary screen.
pub fn fullscreen(h: isize) -> bool {
    let m = screen();
    fills(h, (m.left, m.top, m.right, m.bottom))
}
/// It covers all of this monitor, and isn't just maximized.
pub fn fills(h: isize, m: (i32, i32, i32, i32)) -> bool {
    unsafe {
        let h = hwnd(h);
        // What we put over a screenshot is no app.
        if h.is_invalid()
            || is_ours(h.0 as isize)
            || matches!(
                class(h).as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "XamlExplorerHostIslandWindow"
                    | "Windows.UI.Core.CoreWindow"
                    | "ForegroundStaging"
            )
        {
            return false;
        }
        let caption = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32).contains(WS_CAPTION);
        // Nor is one that only fills the free part, which is all of the screen while the bar and the dock hide.
        if caption && (IsZoomed(h).as_bool() || crate::fill::filled(h.0 as isize)) {
            return false;
        }
        let mut r = RECT::default();
        // A maximized one leaves a line free for a taskbar that hides, and so isn't one of those.
        let whole = if caption || IsZoomed(h).as_bool() {
            covers
        } else {
            spans
        };
        GetWindowRect(h, &mut r).is_ok() && whole((r.left, r.top, r.right, r.bottom), m)
    }
}
fn covers(r: (i32, i32, i32, i32), m: (i32, i32, i32, i32)) -> bool {
    r.0 <= m.0 && r.1 <= m.1 && r.2 >= m.2 && r.3 >= m.3
}
/// It covers a monitor, or all but a line: many games stay one short, so that Windows goes on drawing over them.
pub fn spans(r: (i32, i32, i32, i32), m: (i32, i32, i32, i32)) -> bool {
    covers((r.0 - 1, r.1 - 1, r.2 + 1, r.3 + 1), m)
}

/// Quits the programs of these windows, like their own close button: some, such as Steam, stay in the tray then.
pub fn quit(windows: &[isize]) {
    if only_says(format_args!("quit {windows:?}")) {
        return;
    }
    for &h in windows {
        close(h);
    }
}

/// Has a window in front before keys are sent to it, or the desktop for 0.
pub fn bring_front(h: isize) {
    if AWAY != 0 {
        return;
    }
    let to = if h == 0 {
        if matches!(class(hwnd(foreground())).as_str(), "Progman" | "WorkerW") {
            return;
        }
        unsafe { GetShellWindow().0 as isize }
    } else {
        h
    };
    if foreground() == to {
        return;
    }
    activate(to);
    let t = std::time::Instant::now();
    while foreground() != to && t.elapsed().as_millis() < 200 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
pub fn activate(h: isize) {
    if h == 0 {
        return;
    }
    if only_says(format_args!("activate {h}")) {
        return;
    }
    CALLS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    to_front(h);
}
fn to_front(h: isize) {
    unsafe {
        let h = hwnd(h);
        // Windows of programs run as administrator can't be told to open. Put in front all the same they would get the
        // keyboard and stay minimized. Switching to them, as Alt+Tab does, opens them too.
        let refused = IsIconic(h).as_bool() && !come_back(h) && !ShowWindowAsync(h, SW_RESTORE).as_bool();
        if refused || !SetForegroundWindow(h).as_bool() {
            SwitchToThisWindow(h, true);
        }
    }
}
/// How many windows have been asked to come to the front; only the latest one still may.
static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// What to do about a window that was asked to come to the front.
#[derive(PartialEq, Debug)]
enum Front {
    /// It is there, or was.
    Done,
    /// Somebody has gone somewhere else since. It must not take the front from there.
    Late,
    Wait,
    Again,
}
/// A window that was asked to come to the front.
pub struct Call {
    h: isize,
    number: u64,
    /// What was in front then; None while that is one of our own windows, which only leaves.
    front: Option<isize>,
    /// The mouse button has been up since, so the next press is meant for something else.
    up: bool,
}
/// One of ours that is about to leave, or one of Windows' own that only comes up in between, like its switcher.
fn passes(front: isize) -> bool {
    is_ours(front) || is_shell(hwnd(front))
}
impl Call {
    pub fn new(h: isize) -> Self {
        let front = foreground();
        Self {
            h,
            number: CALLS.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1,
            front: (!passes(front)).then_some(front),
            up: false,
        }
    }
    fn look(&mut self, now: isize, newest: u64, down: bool, minimized: bool) -> Front {
        if now == self.h {
            return Front::Done;
        }
        if newest != self.number || down && self.up {
            return Front::Late;
        }
        self.up |= !down;
        if now != 0 && *self.front.get_or_insert(now) != now {
            Front::Late
        } else if minimized {
            Front::Wait
        } else {
            Front::Again
        }
    }
    fn now(&mut self) -> Front {
        let now = foreground();
        let now = if self.front.is_none() && passes(now) { 0 } else { now };
        let newest = CALLS.load(std::sync::atomic::Ordering::Acquire);
        self.look(now, newest, mouse_down(), is_minimized(self.h))
    }
    /// Brings it to the front and sees to it that it gets there: Windows may refuse when the click was a moment ago,
    /// and then the window stays behind the others. If somebody has gone somewhere else meanwhile, it only opens.
    pub fn bring(mut self) {
        let h = self.h;
        if h == 0 || only_says(format_args!("activate {h}")) {
            return;
        }
        if self.now() == Front::Late {
            if is_minimized(h) {
                show(h, SW_SHOWNOACTIVATE);
            }
            return;
        }
        to_front(h);
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            // A program that was asleep takes its time to come back.
            let mut tries = [30, 80, 160, 280, 480, 780, 1280, 1980].into_iter().peekable();
            while let Some(&next) = tries.peek() {
                // Looks often: it may come and be left again between two tries.
                std::thread::sleep(std::time::Duration::from_millis(8));
                let what = self.now();
                if matches!(what, Front::Done | Front::Late) || !exists(h) {
                    return;
                }
                if start.elapsed().as_millis() < next {
                    continue;
                }
                tries.next();
                if what == Front::Again {
                    // Whoever has pressed a key last may do it.
                    send_keys(&[0xFF]);
                    to_front(h);
                }
            }
            crate::config::log("a window did not come to the front");
        });
    }
}
/// Brings a window to the front, see `Call::bring`.
pub fn bring(h: isize) {
    Call::new(h).bring();
}
pub fn is_ours(h: isize) -> bool {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut p)) };
    p != 0 && p == std::process::id()
}
type Edges = (i32, i32, i32, i32);

/// Where a window of this size is all but out of sight and still belongs to its monitor: one row or column of it is
/// left there, and nothing on any other.
fn out_of_sight(own: Edges, size: (i32, i32), at: (i32, i32), all: &[Edges]) -> Option<(i32, i32)> {
    let (l, t, r, b) = own;
    [
        (at.0, b - 1),
        (r - 1, at.1),
        (l + 1 - size.0, at.1),
        (at.0, t + 1 - size.1),
    ]
    .into_iter()
    .find(|&(x, y)| {
        let on = |m: &Edges| x < m.2 && x + size.0 > m.0 && y < m.3 && y + size.1 > m.1;
        on(&own) && !all.iter().any(|m| *m != own && on(m))
    })
}
fn every_monitor() -> Vec<Edges> {
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
        unsafe {
            let r = *r;
            (*(l.0 as *mut Vec<Edges>)).push((r.left, r.top, r.right, r.bottom));
        }
        true.into()
    }
    let mut v = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// The smallest size a window of Chrome takes itself to have while it comes back: what is in its frame counts `by`
/// times as much, the scale of the wrong monitor over that of its own.
fn wrongly_least(least: (i32, i32), frame: (i32, i32), by: f32) -> (i32, i32) {
    let one = |l: i32, f: i32| f + ((l - f).max(0) as f32 * by).ceil() as i32;
    (one(least.0, frame.0), one(least.1, frame.1))
}
/// Chrome and what is made with it come back from minimized too large when the monitors have different scales: their
/// smallest size is then that of the monitor nearest to where Windows keeps minimized windows. Such a window comes
/// back out of sight, and is seen only where it was and as large as it was. False if it needs no help.
fn come_back(h: HWND) -> bool {
    if !class(h).starts_with("Chrome_WidgetWin_") {
        return false;
    }
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut m = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut least = MINMAXINFO::default();
    let edges = |r: RECT| (r.left, r.top, r.right, r.bottom);
    unsafe {
        if GetWindowPlacement(h, &mut p).is_err() || p.flags.contains(WPF_RESTORETOMAXIMIZED) {
            return false;
        }
        let r = p.rcNormalPosition;
        let size = (r.right - r.left, r.bottom - r.top);
        let answer = SendMessageTimeoutW(
            h,
            WM_GETMINMAXINFO,
            WPARAM(0),
            LPARAM(&mut least as *mut _ as isize),
            SMTO_ABORTIFHUNG,
            100,
            None,
        );
        let mut icon = RECT::default();
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()
            || GetWindowRect(h, &mut icon).is_err()
        {
            return false;
        }
        // It tells the smallest size for its own monitor and with the frame of an icon, and then takes the other.
        let scale = |r| spot_of(edges(r)).scale;
        let least = wrongly_least(
            (least.ptMinTrackSize.x, least.ptMinTrackSize.y),
            (icon.right - icon.left, icon.bottom - icon.top),
            scale(icon) / scale(m.rcMonitor),
        );
        if answer.0 == 0 || (size.0 >= least.0 && size.1 >= least.1) {
            return false;
        }
        // Windows counts these from the corner of the room that bars leave.
        let bars = (m.rcWork.left - m.rcMonitor.left, m.rcWork.top - m.rcMonitor.top);
        let at = (r.left + bars.0, r.top + bars.1);
        let large = (size.0.max(least.0), size.1.max(least.1));
        let Some(away) = out_of_sight(edges(m.rcMonitor), large, at, &every_monitor()) else {
            return false;
        };
        let calm = crate::stage::still_for(h.0 as isize);
        p.flags = WPF_ASYNCWINDOWPLACEMENT;
        p.showCmd = SW_RESTORE.0 as u32;
        p.rcNormalPosition = RECT {
            left: away.0 - bars.0,
            top: away.1 - bars.1,
            right: away.0 - bars.0 + size.0,
            bottom: away.1 - bars.1 + size.1,
        };
        if SetWindowPlacement(h, &p).is_err() {
            calm();
            return false;
        }
        let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
        let _ = SetWindowPos(h, None, at.0, at.1, size.0, size.1, how);
        // It must never be left out there.
        let h = h.0 as isize;
        std::thread::spawn(move || {
            for _ in 0..8 {
                std::thread::sleep(std::time::Duration::from_millis(60));
                let (h, mut r) = (hwnd(h), RECT::default());
                if !IsIconic(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && (r.left, r.top) == away {
                    let _ = SetWindowPos(h, None, at.0, at.1, size.0, size.1, how);
                }
            }
            calm();
        });
    }
    true
}
pub fn show(h: isize, cmd: SHOW_WINDOW_CMD) {
    if only_says(format_args!("show {h}: {}", cmd.0)) {
        return;
    }
    unsafe {
        let _ = ShowWindowAsync(hwnd(h), cmd);
    }
}
/// Whether Windows keeps us from changing a window, as with those of programs run as administrator. Asked with
/// something that changes nothing about a window that is there already.
pub fn is_out_of_reach(h: isize) -> bool {
    AWAY == 0 && unsafe { IsWindowVisible(hwnd(h)).as_bool() && !ShowWindowAsync(hwnd(h), SW_SHOWNA).as_bool() }
}
pub fn is_minimized(h: isize) -> bool {
    unsafe { IsIconic(hwnd(h)).as_bool() }
}
pub fn is_maximized(h: isize) -> bool {
    unsafe { IsZoomed(hwnd(h)).as_bool() }
}
/// Asks politely, like the close button: the app can still offer to save.
pub fn close(h: isize) {
    if only_says(format_args!("close {h}")) {
        return;
    }
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}
/// Which program a window is really of: Store apps' windows belong to a helper of Windows.
pub fn owner(h: isize) -> u32 {
    unsafe extern "system" fn each(c: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let found = &mut *(l.0 as *mut (u32, u32));
            let mut pid = 0;
            GetWindowThreadProcessId(c, Some(&mut pid));
            if pid != found.0 && class(c) == "Windows.UI.Core.CoreWindow" {
                found.1 = pid;
            }
            (found.1 == 0).into()
        }
    }
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd(h), Some(&mut pid));
    }
    if !Path::new(&program(pid).1)
        .file_name()
        .is_some_and(|f| f.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
    {
        return pid;
    }
    let mut found = (pid, 0);
    unsafe {
        let _ = EnumChildWindows(Some(hwnd(h)), Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    found.1
}
/// Ends the programs these windows belong to, whether they answer or not. Unsaved work is lost.
pub fn force_quit(windows: &[isize]) {
    if only_says(format_args!("force quit {windows:?}")) {
        return;
    }
    let mut done = vec![0, std::process::id()];
    let mut all: Vec<(isize, u32)> = windows.iter().map(|&h| (h, owner(h))).collect();
    // Steam quits by itself, which saves its things and ends its helpers too; closing its window wouldn't.
    if let Some(exe) = all.iter().find_map(|a| steam(&program(a.1).1)) {
        match std::process::Command::new(&exe).arg("-shutdown").spawn() {
            Ok(_) => all.retain(|a| steam(&program(a.1).1).is_none()),
            Err(e) => crate::config::log(&format!("couldn't quit Steam: {e}")),
        }
    }
    for (h, pid) in all {
        // File Explorer is also the desktop: only its windows go.
        let shell = Path::new(&program(pid).1)
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case("explorer.exe"));
        if pid == 0 || shell {
            close(h);
            continue;
        }
        if done.contains(&pid) {
            continue;
        }
        done.push(pid);
        let ended = unsafe {
            OpenProcess(PROCESS_TERMINATE, false, pid).and_then(|p| {
                let r = TerminateProcess(p, 1);
                let _ = CloseHandle(p);
                r
            })
        };
        // Programs run as administrator don't let us.
        if let Err(e) = ended {
            crate::config::log(&format!("couldn't force quit {}: {e}", program(pid).1));
            close(h);
        }
    }
}

/// Waits until keys can be sent to a window: it is in front, and neither a mouse button nor a key that would turn them
/// into another shortcut is held.
pub fn ready_for_keys(to: isize) {
    if to != 0 {
        bring_front(to);
    }
    let held = [VK_LBUTTON, VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN];
    let t = std::time::Instant::now();
    while held.iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0) && t.elapsed().as_millis() < 500 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
/// Presses a shortcut in whatever app has the keyboard.
pub fn send_keys(keys: &[u16]) {
    if only_says(format_args!("press {keys:X?}")) {
        return;
    }
    // It may be for a screenshot.
    stop_fading(None);
    let down = keys.iter().map(|&k| (k, true));
    let up = keys.iter().rev().map(|&k| (k, false));
    press_as(&down.chain(up).collect::<Vec<_>>(), true);
}
/// Types this into whatever app has the keyboard, on any keyboard and without the clipboard.
pub fn type_text(text: &str) {
    if only_says(format_args!("type {text}")) {
        return;
    }
    let key = |(unit, up): (u16, bool)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: unit,
                dwFlags: if up {
                    KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                } else {
                    KEYEVENTF_UNICODE
                },
                ..Default::default()
            },
        },
    };
    let all: Vec<INPUT> = text
        .encode_utf16()
        .flat_map(|u| [(u, false), (u, true)])
        .map(key)
        .collect();
    unsafe {
        SendInput(&all, size_of::<INPUT>() as i32);
    }
}
/// Keys going down (true) and up, with nothing in between.
pub fn press(keys: &[(u16, bool)]) {
    press_as(keys, false)
}
/// `real` ones also say where on the keyboard they are, as those of a keyboard do: some apps only go by that.
fn press_as(keys: &[(u16, bool)], real: bool) {
    let key = |&(k, down): &(u16, bool)| {
        let extended = matches!(k, 0x5B | 0x5C | 0x2D | 0x2E | 0x21..=0x28 | 0xB0..=0xB3);
        let mut f = KEYBD_EVENT_FLAGS(0);
        if !down {
            f |= KEYEVENTF_KEYUP;
        }
        if extended {
            f |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(k),
                    wScan: if real {
                        unsafe { MapVirtualKeyW(k as u32, MAPVK_VK_TO_VSC) as u16 }
                    } else {
                        0
                    },
                    dwFlags: f,
                    ..Default::default()
                },
            },
        }
    };
    let all: Vec<INPUT> = keys.iter().map(key).collect();
    unsafe {
        SendInput(&all, size_of::<INPUT>() as i32);
    }
}

// ------------------------------------------------------------------ our own windows

/// All displays together.
pub fn whole() -> (i32, i32, i32, i32) {
    let [x, y, w, h] = [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    .map(|m| unsafe { GetSystemMetrics(m) });
    (x, y, x + w.max(1), y + h.max(1))
}
/// Full test only: the size and scale of the display to be on, and where the pointer is.
#[cfg(feature = "offscreen")]
pub static DISPLAY: std::sync::Mutex<Option<(i32, i32, f64)>> = std::sync::Mutex::new(None);
#[cfg(feature = "offscreen")]
pub static POINTER: std::sync::Mutex<(i32, i32)> = std::sync::Mutex::new((-9000, -9000));
/// One of the monitors.
#[derive(Clone, PartialEq, Debug)]
pub struct Display {
    /// Stays the same when it is plugged in again.
    pub id: String,
    pub name: String,
    /// Left, top, right and bottom.
    pub rect: (i32, i32, i32, i32),
    pub main: bool,
    pub scale: f32,
    pub hz: f32,
}
impl Display {
    pub fn spot(&self) -> Spot {
        Spot {
            rect: self.rect,
            scale: self.scale,
            hz: self.hz,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub rect: (i32, i32, i32, i32),
    pub scale: f32,
    pub hz: f32,
}
thread_local! { static HERE: std::cell::Cell<Option<Spot>> = const { std::cell::Cell::new(None) }; }
/// From now on this monitor counts as "the screen" on this thread; None is the main one. Gives back the one before.
pub fn here(s: Option<Spot>) -> Option<Spot> {
    HERE.replace(s)
}

fn look(m: HMONITOR) -> (MONITORINFOEXW, Spot) {
    unsafe {
        let mut i = MONITORINFOEXW::default();
        i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let _ = GetMonitorInfoW(m, &mut i as *mut _ as _);
        let (mut x, mut y) = (96, 96);
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(
            m,
            windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI,
            &mut x,
            &mut y,
        );
        let r = i.monitorInfo.rcMonitor;
        (
            i,
            Spot {
                rect: (r.left, r.top, r.right, r.bottom),
                scale: x as f32 / 96.0,
                hz: rate(PCWSTR(i.szDevice.as_ptr())),
            },
        )
    }
}
/// The monitor most of this place is on.
/// What the menu bar, the dock and the like leave free on this monitor.
pub fn free_part(r: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let on = RECT {
        left: r.0,
        top: r.1,
        right: r.2,
        bottom: r.3,
    };
    let w = look(unsafe { MonitorFromRect(&on, MONITOR_DEFAULTTONEAREST) })
        .0
        .monitorInfo
        .rcWork;
    // Test displays aren't there.
    if w.left < r.0 || w.top < r.1 || w.right > r.2 || w.bottom > r.3 || w.right <= w.left || w.bottom <= w.top {
        return r;
    }
    (w.left, w.top, w.right, w.bottom)
}
pub fn spot_of(r: (i32, i32, i32, i32)) -> Spot {
    look(unsafe {
        MonitorFromRect(
            &RECT {
                left: r.0,
                top: r.1,
                right: r.2,
                bottom: r.3,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    })
    .1
}

/// What the maker calls each monitor, and what Windows knows it by, by the name of its output.
fn monitor_names() -> std::collections::HashMap<String, (String, String)> {
    use windows::Win32::Devices::Display::*;
    let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]);
    let mut out = std::collections::HashMap::new();
    unsafe {
        let (mut p, mut m) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut p, &mut m).is_err() {
            return out;
        }
        let (mut paths, mut modes) = (
            vec![DISPLAYCONFIG_PATH_INFO::default(); p as usize],
            vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize],
        );
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut p,
            paths.as_mut_ptr(),
            &mut m,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return out;
        }
        for x in &paths[..p as usize] {
            let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            s.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of_val(&s) as u32,
                adapterId: x.sourceInfo.adapterId,
                id: x.sourceInfo.id,
            };
            let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            t.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of_val(&t) as u32,
                adapterId: x.targetInfo.adapterId,
                id: x.targetInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut s.header) != 0 || DisplayConfigGetDeviceInfo(&mut t.header) != 0 {
                continue;
            }
            let mut name = text(&t.monitorFriendlyDeviceName);
            // Those of laptops have no name.
            let inside = [
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
            ];
            if name.is_empty() && inside.contains(&t.outputTechnology) {
                name = "Built-in Display".into();
            }
            out.insert(text(&s.viewGdiDeviceName), (name, text(&t.monitorDevicePath)));
        }
    }
    out
}
/// The ways to use several displays, as Win + P has them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Project {
    First,
    Same,
    Extend,
    Second,
}
impl Project {
    pub const ALL: [Self; 4] = [Self::First, Self::Same, Self::Extend, Self::Second];
    fn flag(self) -> windows::Win32::Devices::Display::SET_DISPLAY_CONFIG_FLAGS {
        use windows::Win32::Devices::Display::*;
        match self {
            Self::First => SDC_TOPOLOGY_INTERNAL,
            Self::Same => SDC_TOPOLOGY_CLONE,
            Self::Extend => SDC_TOPOLOGY_EXTEND,
            Self::Second => SDC_TOPOLOGY_EXTERNAL,
        }
    }
}
/// Every way from the graphics card to a display, and how they are used if Windows was asked for that.
fn paths(
    which: windows::Win32::Devices::Display::QUERY_DISPLAY_CONFIG_FLAGS,
) -> Option<(
    Vec<windows::Win32::Devices::Display::DISPLAYCONFIG_PATH_INFO>,
    Option<Project>,
)> {
    use windows::Win32::Devices::Display::*;
    let mut how = DISPLAYCONFIG_TOPOLOGY_ID::default();
    let asks = which == QDC_DATABASE_CURRENT;
    // A display may come between asking how many there are and asking for them.
    for _ in 0..3 {
        let (mut p, mut m) = (0, 0);
        unsafe { GetDisplayConfigBufferSizes(which, &mut p, &mut m) }
            .ok()
            .ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); p as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
        let to = asks.then_some(&mut how as *mut _);
        let e = unsafe { QueryDisplayConfig(which, &mut p, paths.as_mut_ptr(), &mut m, modes.as_mut_ptr(), to) };
        if e == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        e.ok().ok()?;
        paths.truncate(p as usize);
        let how = match how {
            DISPLAYCONFIG_TOPOLOGY_INTERNAL => Some(Project::First),
            DISPLAYCONFIG_TOPOLOGY_CLONE => Some(Project::Same),
            DISPLAYCONFIG_TOPOLOGY_EXTEND => Some(Project::Extend),
            DISPLAYCONFIG_TOPOLOGY_EXTERNAL => Some(Project::Second),
            _ => None,
        };
        return Some((paths, how));
    }
    None
}
/// How the displays are used, and how many are connected, whether they are used or not.
pub fn project() -> (Option<Project>, usize) {
    use windows::Win32::Devices::Display::*;
    let how = paths(QDC_DATABASE_CURRENT).and_then(|p| p.1);
    let there: std::collections::HashSet<_> = paths(QDC_ALL_PATHS)
        .map_or(vec![], |p| p.0)
        .iter()
        .map(|p| p.targetInfo)
        .filter(|t| t.targetAvailable.as_bool())
        .map(|t| (t.adapterId.HighPart, t.adapterId.LowPart, t.id))
        .collect();
    (how, there.len())
}
/// Uses the displays like this from now on. Windows remembers how they were arranged that way before.
pub fn set_project(p: Project) -> windows::core::Result<()> {
    use windows::Win32::Devices::Display::*;
    if AWAY != 0 {
        println!("would use the displays like this: {p:?}");
        return Ok(());
    }
    WIN32_ERROR(unsafe { SetDisplayConfig(None, None, SDC_APPLY | p.flag()) } as u32).ok()
}
/// Whether Windows could; changes nothing.
#[cfg(test)]
pub fn can_project(p: Project) -> bool {
    use windows::Win32::Devices::Display::*;
    unsafe { SetDisplayConfig(None, None, SDC_VALIDATE | p.flag()) == 0 }
}
/// The names of the wireless displays in use.
pub fn wireless() -> Vec<String> {
    use windows::Win32::Devices::Display::*;
    let all = paths(QDC_ONLY_ACTIVE_PATHS).map_or(vec![], |p| p.0);
    let names = all.iter().filter_map(|x| {
        let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        t.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: size_of_val(&t) as u32,
            adapterId: x.targetInfo.adapterId,
            id: x.targetInfo.id,
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut t.header) } != 0
            || t.outputTechnology != DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST
        {
            return None;
        }
        let n = &t.monitorFriendlyDeviceName;
        let n = String::from_utf16_lossy(&n[..n.iter().position(|&c| c == 0).unwrap_or(n.len())]);
        Some(if n.trim().is_empty() {
            "Wireless Display".into()
        } else {
            n
        })
    });
    names.collect()
}
/// Every monitor, the main one first and the others from left to right. `old` spares asking for their names again.
pub fn displays(old: &[Display]) -> Vec<Display> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        unsafe {
            (*(l.0 as *mut Vec<HMONITOR>)).push(m);
        }
        true.into()
    }
    let mut all: Vec<HMONITOR> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    let mut v: Vec<(String, Spot, bool)> = all
        .into_iter()
        .map(|m| {
            let (i, s) = look(m);
            (
                String::from_utf16_lossy(&i.szDevice[..i.szDevice.iter().position(|&c| c == 0).unwrap_or(32)]),
                s,
                i.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            )
        })
        .collect();
    v.sort_by_key(|(_, s, main)| (!main, s.rect.0, s.rect.1));
    if v.len() == old.len() && v.iter().zip(old).all(|(a, b)| a.1 == b.spot() && a.2 == b.main) {
        return old.to_vec();
    }
    let names = monitor_names();
    v.into_iter()
        .map(|(device, s, main)| {
            let (name, id) = names.get(&device).cloned().unwrap_or_default();
            Display {
                name: if name.is_empty() {
                    format!("Monitor {}", device.trim_start_matches(|c: char| !c.is_ascii_digit()))
                } else {
                    name
                },
                id: if id.is_empty() { device } else { id },
                rect: s.rect,
                main,
                scale: s.scale,
                hz: s.hz,
            }
        })
        .collect()
}
/// The picture Windows shows on one monitor; each may have its own.
pub fn wallpaper_of(rect: (i32, i32, i32, i32)) -> Option<String> {
    unsafe {
        let d: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
        for i in 0..d.GetMonitorDevicePathCount().ok()? {
            let Ok(id) = d.GetMonitorDevicePathAt(i) else {
                continue;
            };
            let p = PCWSTR(id.0);
            // Fails for monitors that aren't connected right now.
            let here = d
                .GetMonitorRECT(p)
                .is_ok_and(|r| (r.left, r.top, r.right, r.bottom) == rect);
            let path = here.then(|| d.GetWallpaper(p).ok().map(take)).flatten();
            CoTaskMemFree(Some(id.0 as _));
            if here {
                return path.filter(|p| !p.is_empty());
            }
        }
        None
    }
}

/// The main monitor, or the one that counts on this thread.
pub fn screen() -> RECT {
    if let Some(s) = HERE.get() {
        return RECT {
            left: s.rect.0,
            top: s.rect.1,
            right: s.rect.2,
            bottom: s.rect.3,
        };
    }
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut i = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(m, &mut i);
        #[cfg(feature = "drive")]
        if let Some((w, h)) = std::env::var("MACLARP_SCREEN").ok().and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?))
        }) {
            return RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
        }
        #[cfg(feature = "offscreen")]
        if let Some((w, h, _)) = *DISPLAY.lock().unwrap() {
            return RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
        }
        i.rcMonitor
    }
}
/// How much larger than usual things are drawn on the screen this window is for.
pub fn scale(w: &winit::window::Window) -> f64 {
    // A window that is still on another monitor has the scale of that one.
    if let Some(s) = HERE.get() {
        return s.scale as f64;
    }
    #[cfg(feature = "drive")]
    if let Some(s) = std::env::var("MACLARP_SCALE").ok().and_then(|v| v.parse().ok()) {
        return s;
    }
    #[cfg(feature = "offscreen")]
    if let Some((.., s)) = *DISPLAY.lock().unwrap() {
        return s;
    }
    // Menus and panels may still be on the monitor they were last opened on.
    let (mut x, mut y) = (0, 0);
    match unsafe {
        windows::Win32::UI::HiDpi::GetDpiForMonitor(
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
            windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI,
            &mut x,
            &mut y,
        )
    } {
        Ok(()) if x > 0 => x as f64 / 96.0,
        _ => w.scale_factor(),
    }
}
/// The monitor this window is on, with its scale, which the window itself may not have been told.
pub fn spot_under(w: &winit::window::Window) -> Spot {
    if AWAY != 0 {
        let r = screen();
        return Spot {
            rect: (r.left, r.top, r.right, r.bottom),
            scale: scale(w) as f32,
            hz: refresh_rate(),
        };
    }
    let h = hwnd(crate::handle(w));
    look(unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }).1
}
/// Pictures a second the main monitor shows, or the one that counts on this thread.
pub fn refresh_rate() -> f32 {
    HERE.get().map_or_else(|| rate(PCWSTR::null()), |s| s.hz)
}
fn rate(device: PCWSTR) -> f32 {
    let mut m = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // 0 and 1 stand for "whatever the hardware does".
    if unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut m) }.as_bool() && m.dmDisplayFrequency > 1 {
        m.dmDisplayFrequency as f32
    } else {
        60.0
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Power {
    Mains,
    Battery,
    Saver,
}
pub fn power() -> Power {
    let mut p = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut p) }.is_err() {
        return Power::Mains;
    }
    if p.SystemStatusFlag == 1 {
        Power::Saver
    } else if p.ACLineStatus == 0 {
        Power::Battery
    } else {
        Power::Mains
    }
}

/// Test builds only (`--features drive`): a pretend mouse, read as "x y pressed" from a file.
#[cfg(feature = "drive")]
fn pretend() -> Option<(i32, i32, bool)> {
    let s = std::fs::read_to_string(std::env::var_os("MACLARP_DRIVE")?).ok()?;
    let v: Vec<i32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if let [x, y, d] = v[..] {
        Some((x, y, d != 0))
    } else {
        None
    }
}
#[cfg(not(feature = "drive"))]
fn pretend() -> Option<(i32, i32, bool)> {
    None
}

/// Where the mouse was at the event being handled.
pub fn clicked_at() -> (i32, i32) {
    if AWAY != 0 {
        return cursor();
    }
    let p = unsafe { GetMessagePos() };
    (p as u16 as i16 as i32, (p >> 16) as u16 as i16 as i32)
}
/// The file names of all running programs, in lower case.
pub fn processes() -> Vec<(u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = vec![];
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut p = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(all, &mut p).is_ok();
        while ok {
            out.push((
                p.th32ProcessID,
                String::from_utf16_lossy(p.szExeFile.split(|&c| c == 0).next().unwrap_or_default()).to_lowercase(),
            ));
            ok = Process32NextW(all, &mut p).is_ok();
        }
        let _ = CloseHandle(all);
    }
    out
}
pub fn cursor() -> (i32, i32) {
    #[cfg(feature = "offscreen")]
    return *POINTER.lock().unwrap();
    #[allow(unreachable_code)]
    if let Some((x, y, _)) = pretend() {
        return (x, y);
    }
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}
pub fn mouse_down() -> bool {
    if cfg!(feature = "offscreen") {
        return false;
    }
    if let Some((_, _, d)) = pretend() {
        return d;
    }
    unsafe {
        [VK_LBUTTON, VK_RBUTTON]
            .iter()
            .any(|k| GetAsyncKeyState(k.0 as i32) as u16 & 0x8000 != 0)
    }
}
pub fn ctrl_down() -> bool {
    unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 }
}
pub fn alt_down() -> bool {
    unsafe { GetKeyState(VK_MENU.0 as i32) < 0 }
}
/// Right now, whichever program has the keyboard.
pub fn alt_held() -> bool {
    unsafe { GetAsyncKeyState(VK_MENU.0 as i32) < 0 }
}
/// The text on the clipboard, for pasting a password.
pub fn clipboard() -> String {
    use windows::Win32::System::{DataExchange::*, Memory::*};
    unsafe {
        if OpenClipboard(None).is_err() {
            return String::new();
        }
        let text = GetClipboardData(13).ok().and_then(|h| {
            let h = HGLOBAL(h.0);
            let (p, most) = (GlobalLock(h) as *const u16, GlobalSize(h) / 2);
            if p.is_null() {
                return None;
            }
            let all = std::slice::from_raw_parts(p, most.min(4096));
            let s = String::from_utf16_lossy(&all[..all.iter().position(|c| *c == 0).unwrap_or(all.len())]);
            let _ = GlobalUnlock(h);
            Some(s)
        });
        let _ = CloseClipboard();
        text.unwrap_or_default()
    }
}
/// Puts a text on the clipboard.
pub fn copy_text(text: &str) {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::{DataExchange::*, Memory::*};
    if only_says(format_args!("copy {text}")) {
        return;
    }
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
                let _ = GlobalUnlock(h);
            }
            // From here on it belongs to the clipboard.
            if p.is_null() || SetClipboardData(13, Some(HANDLE(h.0))).is_err() {
                let _ = GlobalFree(Some(h));
            }
        }
        let _ = CloseClipboard();
    }
}
pub fn shift_down() -> bool {
    #[cfg(feature = "drive")]
    if let Some(f) = std::env::var_os("MACLARP_DRIVE") {
        return Path::new(&f).with_extension("shift").exists();
    }
    unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000 != 0 }
}
pub fn escape_down() -> bool {
    if cfg!(feature = "offscreen") {
        return false;
    }
    unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000 != 0 }
}

/// The pretend mouse never really enters a window, so Windows reports the real one there.
#[cfg(feature = "drive")]
pub fn pretend_event(w: &winit::window::Window, e: &winit::event::WindowEvent) -> Option<winit::event::WindowEvent> {
    use winit::event::WindowEvent as E;
    Some(match e {
        E::CursorLeft { .. } => return None,
        E::CursorMoved { device_id, .. } => {
            let (c, o) = (cursor(), w.outer_position().unwrap_or_default());
            E::CursorMoved {
                device_id: *device_id,
                position: winit::dpi::PhysicalPosition::new((c.0 + AWAY - o.x) as f64, (c.1 - o.y) as f64),
            }
        }
        e => e.clone(),
    })
}
#[cfg(not(feature = "drive"))]
pub fn pretend_event(_: &winit::window::Window, e: &winit::event::WindowEvent) -> Option<winit::event::WindowEvent> {
    Some(e.clone())
}

/// Like `set_chrome`, for a window that is typed into.
pub fn set_typing(h: isize) {
    unsafe {
        SetWindowLongPtrW(
            hwnd(h),
            GWL_EXSTYLE,
            (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP).0 as isize,
        );
    }
}
/// Puts one of our own windows above everything an ordinary program can show, also what came after it.
pub fn stay_on_top(h: isize) {
    if AWAY == 0 {
        unsafe {
            let _ = SetWindowPos(
                hwnd(h),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }
}
/// Waits until Windows has put together what the screen shows next.
pub fn next_picture() {
    if AWAY == 0 {
        let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
    }
}
/// Gives the keyboard to one of our own windows.
pub fn take_keyboard(h: isize) {
    // A window that was still on its way to the front must not take it back.
    CALLS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    // Without a key in between, letting go of Alt would open the menu of the app in front.
    send_keys(&[0xFF]);
    unsafe {
        if !SetForegroundWindow(hwnd(h)).as_bool() {
            SwitchToThisWindow(hwnd(h), true);
        }
    }
}
pub fn thread() -> u32 {
    unsafe { GetCurrentThreadId() }
}
pub fn end_thread(id: u32) {
    unsafe {
        let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0));
    }
}
/// Asks for a shortcut on this thread; false if another program has it.
pub fn take_hotkey(k: crate::config::Hotkey) -> bool {
    use crate::config::Hotkey::*;
    let m = match k {
        AltSpace => MOD_ALT,
        CtrlSpace => MOD_CONTROL,
        CtrlAltSpace => MOD_CONTROL | MOD_ALT,
        WinAltSpace => MOD_WIN | MOD_ALT,
    };
    unsafe { RegisterHotKey(None, 1, m | MOD_NOREPEAT, VK_SPACE.0 as u32) }.is_ok()
}
/// Calls `f` on every press until it says no or the thread is ended.
pub fn wait_hotkey(f: impl Fn() -> bool) {
    unsafe {
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if m.message == WM_HOTKEY && !f() {
                break;
            }
        }
        let _ = UnregisterHotKey(None, 1);
    }
}
/// Win + Down and Win + Up, for the animation into the dock.
#[derive(Default)]
struct Arrows {
    /// Down or Up was caught and is still held.
    held: Option<u16>,
    /// The window we minimized, and when.
    last: Option<(isize, std::time::Instant)>,
}
#[derive(PartialEq, Debug)]
enum Arrow {
    Pass,
    Swallow,
    Lower(isize),
    Raise(isize),
}
impl Arrows {
    /// `lone` is the Windows key without Ctrl, Alt or Shift. `plain` gives the window in front if Down would minimize it:
    /// a maximized or snapped one only changes its place, which is left to Windows. `down` tells whether a window is minimized.
    fn look(
        &mut self,
        key: u16,
        press: bool,
        lone: bool,
        plain: impl Fn() -> Option<isize>,
        down: impl Fn(isize) -> bool,
    ) -> Arrow {
        if self.held == Some(key) {
            if !press {
                self.held = None;
            }
            return Arrow::Swallow;
        }
        if !press || !lone {
            return Arrow::Pass;
        }
        if key == VK_DOWN.0 {
            let Some(h) = plain() else { return Arrow::Pass };
            (self.held, self.last) = (Some(key), Some((h, std::time::Instant::now())));
            return Arrow::Lower(h);
        }
        // Up right after it brings the window back, as Windows does.
        match self.last.take() {
            Some((h, t)) if key == VK_UP.0 && t.elapsed().as_secs() < 3 && down(h) => {
                self.held = Some(key);
                Arrow::Raise(h)
            }
            _ => Arrow::Pass,
        }
    }
}
/// Sends a window where an arrow leads. False if that is up to somebody else.
fn arrow_moves(h: isize, key: u16) -> bool {
    use crate::{fill, tile};
    let key = match VIRTUAL_KEY(key) {
        VK_LEFT => tile::Arrow::Left,
        VK_RIGHT => tile::Arrow::Right,
        VK_UP => tile::Arrow::Up,
        _ => tile::Arrow::Down,
    };
    let now = fill::spot(h);
    match tile::step(now, key) {
        tile::Step::To(s) if now == Some(s) => true,
        tile::Step::To(s) => {
            let goes = fill::send(h, fill::Goal::To(s));
            if goes {
                tile::offer(h, s);
            }
            goes
        }
        tile::Step::Back => {
            // Nothing is free beside it any more.
            tile::offer(h, tile::Spot::Fill);
            fill::send(h, fill::Goal::Back)
        }
        tile::Step::Minimize => false,
    }
}
/// The window that is being moved or resized with the mouse right now.
pub fn in_hand() -> Option<isize> {
    // What somebody drags on the real screen is nothing to a test.
    if AWAY != 0 {
        return None;
    }
    // The frame around one of Windows' own apps belongs to another thread than what is in it.
    held_by(0).or_else(|| held_by(unsafe { GetWindowThreadProcessId(GetForegroundWindow(), None) }))
}
/// Whether it is this one, whatever is in front.
pub fn is_in_hand(h: isize) -> bool {
    held_by(unsafe { GetWindowThreadProcessId(hwnd(h), None) }) == Some(h)
}
fn held_by(thread: u32) -> Option<isize> {
    let mut i = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(thread, &mut i) }.ok()?;
    i.flags
        .contains(GUI_INMOVESIZE)
        .then(|| unsafe { GetAncestor(i.hwndMoveSize, GA_ROOT) }.0 as isize)
}
pub fn left_down() -> bool {
    unsafe {
        // With the buttons swapped, this one still tells of the real ones.
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        GetAsyncKeyState(if swapped { VK_RBUTTON } else { VK_LBUTTON }.0 as i32) < 0
    }
}
/// The monitor at a point: all of it, what is free, and its scale.
pub fn monitor_info(at: (i32, i32)) -> ((i32, i32, i32, i32), (i32, i32, i32, i32), f32) {
    let mut i = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let of = |r: RECT| (r.left, r.top, r.right, r.bottom);
    let scale = unsafe {
        let m = MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut x, mut y) = (96, 96);
        let kind = windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI;
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(m, kind, &mut x, &mut y);
        x as f32 / 96.0
    };
    (of(i.rcMonitor), of(i.rcWork), scale)
}
pub fn monitor_at(at: (i32, i32)) -> ((i32, i32, i32, i32), f32) {
    let m = monitor_info(at);
    (m.0, m.2)
}
pub fn has_monitor(at: (i32, i32)) -> bool {
    !unsafe { MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONULL) }.is_invalid()
}
pub fn scale_of(h: isize) -> f32 {
    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd(h)) }.max(96) as f32 / 96.0
}

/// Windows' own Snap is off because of us.
static UNSNAPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn snap_is_on() -> bool {
    let mut on = windows::core::BOOL(0);
    let how = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    let _ = unsafe { SystemParametersInfoW(SPI_GETWINARRANGING, 0, Some(&mut on as *mut _ as *mut c_void), how) };
    on.as_bool()
}
fn set_snap(on: bool) {
    // Only until the user signs out: what is saved in Windows' settings stays as it is.
    let how = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    let _ = unsafe { SystemParametersInfoW(SPI_SETWINARRANGING, on as u32, Some(on as usize as *mut c_void), how) };
}
/// Our tiles take the place of Windows' Snap while `off`.
pub fn keep_snap_off(off: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    if AWAY != 0 {
        return;
    }
    if !off {
        if UNSNAPPED.swap(false, Relaxed) {
            give_snap_back();
        }
    } else if snap_is_on() {
        static ONCE: [std::sync::Once; 2] = [std::sync::Once::new(), std::sync::Once::new()];
        set_snap(false);
        UNSNAPPED.store(true, Relaxed);
        let still = snap_is_on();
        ONCE[still as usize].call_once(|| {
            crate::config::log(if still {
                "Windows' Snap can't be switched off"
            } else {
                "Windows' Snap is off while our tiles are on"
            })
        });
    }
}
/// As it is saved in Windows' settings. The helper calls this too, in case nobody else could.
pub fn give_snap_back() {
    let saved = reg_string(w!("Control Panel\\Desktop"), w!("WindowArrangementActive"));
    if AWAY == 0 && saved.as_deref() != Some("0") && !snap_is_on() {
        set_snap(true);
    }
}
/// Windows' shadow behind windows is off because of us.
static UNSHADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn shadow_is_on() -> bool {
    let mut on = windows::core::BOOL(1);
    let how = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    let _ = unsafe { SystemParametersInfoW(SPI_GETDROPSHADOW, 0, Some(&mut on as *mut _ as *mut c_void), how) };
    on.as_bool()
}
fn set_shadow(on: bool) {
    // Only until the user signs out, as with Snap.
    let how = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    let _ = unsafe { SystemParametersInfoW(SPI_SETDROPSHADOW, 0, Some(on as usize as *mut c_void), how) };
}
/// Whether windows have a shadow of Windows' own.
pub fn shaded() -> bool {
    !UNSHADED.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn keep_shadow_off(off: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    if AWAY != 0 {
        return;
    }
    if !off {
        if UNSHADED.swap(false, Relaxed) {
            give_shadow_back();
        }
    } else {
        // Windows sets it anew when something else in its visual effects is changed.
        if shadow_is_on() {
            set_shadow(false);
        }
        UNSHADED.store(!shadow_is_on(), Relaxed);
    }
}
/// As it is saved in Windows' settings. The helper calls this too, in case nobody else could.
pub fn give_shadow_back() {
    let (mut v, mut n) = ([0u8; 16], 16u32);
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\Desktop"),
            w!("UserPreferencesMask"),
            RRF_RT_REG_BINARY,
            None,
            Some(v.as_mut_ptr() as _),
            Some(&mut n),
        )
    };
    let saved = read.is_err() || v[2] & 4 != 0;
    if AWAY == 0 && saved && !shadow_is_on() {
        set_shadow(true);
    }
}
/// The window in front, if Windows would minimize it for Win + Down.
fn plain_window() -> Option<isize> {
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let buttons = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32).contains(WS_MINIMIZEBOX);
        let plain = !h.is_invalid()
            && pid != std::process::id()
            && buttons
            && is_app_window(h)
            && !IsIconic(h).as_bool()
            && !IsZoomed(h).as_bool()
            && !IsWindowArranged(h).as_bool();
        plain.then_some(h.0 as isize)
    }
}
/// Minimizes with Win + Down into the dock for as long as the program runs. Never returns.
pub fn catch_arrows() {
    thread_local! { static ARROWS: std::cell::RefCell<Arrows> = std::cell::RefCell::default(); }
    unsafe extern "system" fn on(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            let k = if code == HC_ACTION as i32 {
                (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16
            } else {
                0
            };
            if [VK_DOWN.0, VK_UP.0, VK_LEFT.0, VK_RIGHT.0].contains(&k) && crate::stage::is_on() {
                let on = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
                let lone = (on(VK_LWIN) || on(VK_RWIN)) && !on(VK_CONTROL) && !on(VK_MENU) && !on(VK_SHIFT);
                let press = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                use std::sync::atomic::Ordering::Relaxed;
                // They maximize the window in front, put it beside another and give it its old size back.
                static ZOOMED: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
                if ZOOMED.load(Relaxed) == k {
                    if !press {
                        ZOOMED.store(0, Relaxed);
                    }
                    return LRESULT(1);
                }
                let what = ARROWS.with_borrow_mut(|a| {
                    a.look(
                        k,
                        press,
                        lone,
                        || {
                            let key = crate::tile::Arrow::Down;
                            plain_window().filter(|h| {
                                crate::tile::step(crate::fill::spot(*h), key) == crate::tile::Step::Minimize
                            })
                        },
                        is_minimized,
                    )
                });
                if what == Arrow::Pass
                    && press
                    && lone
                    && (crate::tile::how().is_some_and(|h| h.keys) || [VK_UP.0, VK_DOWN.0].contains(&k))
                    && let Some(h) = plain_window()
                    && arrow_moves(h, k)
                {
                    ZOOMED.store(k, Relaxed);
                    send_keys(&[0xFF]);
                    return LRESULT(1);
                }
                match what {
                    Arrow::Lower(h) => crate::stage::lower(h),
                    Arrow::Raise(h) => crate::stage::raise(h),
                    _ => {}
                }
                // Without a key in between, letting go of the Windows key would open the Start menu.
                if matches!(what, Arrow::Lower(_) | Arrow::Raise(_)) {
                    send_keys(&[0xFF]);
                }
                if what != Arrow::Pass {
                    return LRESULT(1);
                }
            }
            CallNextHookEx(None, code, w, l)
        }
    }
    unsafe {
        // Every key waits for this thread, so it must not wait behind busy programs.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(on), None, 0).is_err() {
            return crate::config::log("Win + Down keeps Windows' own animation");
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {}
    }
}
#[cfg(test)]
mod arrows {
    use super::*;
    #[test]
    fn only_the_down_that_minimizes_is_ours() {
        let (down, up, left) = (VK_DOWN.0, VK_UP.0, VK_LEFT.0);
        let (none, some) = (|| None::<isize>, || Some(7isize));
        let mut a = Arrows::default();
        // Maximized or snapped, without the Windows key or with another one: Windows' own.
        for k in [down, up, left] {
            for press in [true, false] {
                assert_eq!(a.look(k, press, true, none, |_| false), Arrow::Pass);
                assert_eq!(a.look(k, press, false, some, |_| true), Arrow::Pass);
            }
        }
        for k in [up, left] {
            assert_eq!(a.look(k, true, true, some, |_| true), Arrow::Pass);
        }
        // Held down it minimizes one window, not all of them one after the other.
        assert_eq!(a.look(down, true, true, some, |_| false), Arrow::Lower(7));
        for _ in 0..5 {
            assert_eq!(a.look(down, true, true, || Some(8), |_| true), Arrow::Swallow);
        }
        assert_eq!(a.look(down, false, false, some, |_| true), Arrow::Swallow);
        // Up brings it back, once.
        assert_eq!(a.look(up, true, true, some, |h| h == 7), Arrow::Raise(7));
        assert_eq!(a.look(up, false, true, some, |_| false), Arrow::Swallow);
        assert_eq!(a.look(up, true, true, some, |_| true), Arrow::Pass);
        // Anything else in between and Up is Windows' again.
        assert_eq!(a.look(down, true, true, some, |_| false), Arrow::Lower(7));
        a.look(down, false, true, some, |_| true);
        assert_eq!(a.look(left, true, true, some, |_| true), Arrow::Pass);
        assert_eq!(a.look(up, true, true, some, |_| true), Arrow::Pass);
    }
}
/// Processor time this program has used so far.
#[cfg(test)]
pub fn cpu_time() -> std::time::Duration {
    let mut t = [FILETIME::default(); 4];
    let [a, b, k, u] = &mut t;
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), a, b, k, u);
    }
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    std::time::Duration::from_nanos((n(t[2]) + n(t[3])) * 100)
}
pub fn own_folders() -> Vec<std::path::PathBuf> {
    [
        FOLDERID_Desktop,
        FOLDERID_Documents,
        FOLDERID_Downloads,
        FOLDERID_Pictures,
        FOLDERID_Music,
        FOLDERID_Videos,
    ]
    .iter()
    .filter_map(|f| unsafe { SHGetKnownFolderPath(f, KF_FLAG_DEFAULT, None) }.ok())
    .map(|p| take(p).into())
    .collect()
}
/// Shows a file in its folder.
pub fn reveal(path: &str) {
    if only_says(format_args!("show {path} in its folder")) {
        return;
    }
    let _ = std::process::Command::new("explorer.exe")
        .arg("/select,")
        .arg(path)
        .spawn();
}

/// Makes a window chrome: always on top, not in Alt+Tab, and never takes the keyboard away.
/// `through` lets clicks pass to whatever is underneath.
pub fn set_chrome(h: isize, through: bool) {
    unsafe {
        let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        if through {
            ex |= WS_EX_TRANSPARENT | WS_EX_LAYERED;
        }
        // What takes files goes on doing so.
        let old = GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) & WS_EX_ACCEPTFILES.0 as isize;
        SetWindowLongPtrW(hwnd(h), GWL_EXSTYLE, ex.0 as isize | old);
    }
}
/// Takes files that are dropped onto a window. With administrator rights the usual way is closed to programs without
/// them, such as Explorer, but this older one can be opened: https://learn.microsoft.com/windows/win32/shell/wm-dropfiles
pub fn take_drops(h: isize, tell: impl Fn(PathBuf) + 'static) {
    type Tell = Box<dyn Fn(PathBuf)>;
    unsafe extern "system" fn hear(h: HWND, m: u32, a: WPARAM, b: LPARAM, _: usize, tell: usize) -> LRESULT {
        unsafe {
            match m {
                WM_DROPFILES => {
                    let drop = HDROP(a.0 as _);
                    let files: Vec<PathBuf> = (0..DragQueryFileW(drop, u32::MAX, None))
                        .map(|i| {
                            let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                            let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                            String::from_utf16_lossy(&name[..n]).into()
                        })
                        .collect();
                    DragFinish(drop);
                    files.into_iter().for_each(&*(tell as *const Tell));
                    return LRESULT(0);
                }
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(h, Some(hear), 1);
                    drop(Box::from_raw(tell as *mut Tell));
                }
                _ => {}
            }
            DefSubclassProc(h, m, a, b)
        }
    }
    // Windows sends the names along with this one, which has no name in its documentation.
    const WM_COPYGLOBALDATA: u32 = 0x49;
    unsafe {
        let tell: Box<Tell> = Box::new(Box::new(tell));
        let tell = Box::into_raw(tell);
        if !SetWindowSubclass(hwnd(h), Some(hear), 1, tell as usize).as_bool() {
            return drop(Box::from_raw(tell));
        }
        for m in [WM_DROPFILES, WM_COPYDATA, WM_COPYGLOBALDATA] {
            let _ = ChangeWindowMessageFilterEx(hwnd(h), m, MSGFLT_ALLOW, None);
        }
        DragAcceptFiles(hwnd(h), true);
    }
}
/// A click on this window leaves the keyboard where it is. Windows sees to that by itself only as long as another
/// program has it: from one of our own windows a click would take it.
pub fn leave_keyboard(h: isize) {
    unsafe extern "system" fn hear(h: HWND, m: u32, a: WPARAM, b: LPARAM, _: usize, _: usize) -> LRESULT {
        unsafe {
            match m {
                WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(h, Some(hear), 3);
                }
                _ => {}
            }
            DefSubclassProc(h, m, a, b)
        }
    }
    let _ = unsafe { SetWindowSubclass(hwnd(h), Some(hear), 3, 0) };
}
/// Alt by itself opens the menu of a window, which would then get the next key.
pub fn no_menu(h: isize) {
    unsafe extern "system" fn hear(h: HWND, m: u32, a: WPARAM, b: LPARAM, _: usize, _: usize) -> LRESULT {
        unsafe {
            match m {
                WM_SYSCOMMAND if a.0 as u32 & 0xFFF0 == SC_KEYMENU => return LRESULT(0),
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(h, Some(hear), 4);
                }
                _ => {}
            }
            DefSubclassProc(h, m, a, b)
        }
    }
    let _ = unsafe { SetWindowSubclass(hwnd(h), Some(hear), 4, 0) };
}
/// Leaves this window out of every picture of the screen.
pub fn not_in_pictures(h: isize) {
    if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd(h), WDA_EXCLUDEFROMCAPTURE) } {
        crate::config::log(&format!("a window can't be left out of pictures: {e}"));
    }
}
/// Lets the user drop a file somewhere, for as long as the mouse is held; `h` is the window it is dragged from. Whether
/// somebody took it.
pub fn drag_file(h: isize, file: &Path) -> bool {
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_NONE};
    if AWAY != 0 {
        println!("would drag a file");
        return true;
    }
    let done = unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(file), None)
            .and_then(|i| i.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
            .and_then(|d| SHDoDragDrop(Some(hwnd(h)), &d, None, DROPEFFECT_COPY))
    };
    match done {
        Ok(effect) => effect != DROPEFFECT_NONE,
        Err(e) => {
            crate::config::log(&format!("nothing can be dragged: {e}"));
            false
        }
    }
}
/// Whether that is so.
#[cfg(feature = "offscreen")]
pub fn leaves_keyboard(h: isize) -> bool {
    let r = unsafe { SendMessageW(hwnd(h), WM_MOUSEACTIVATE, None, None) };
    r.0 == MA_NOACTIVATE as isize
}
/// A window that is nothing but black, on no monitor yet; clicks pass through it.
pub fn solid(name: &str) -> isize {
    use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    unsafe extern "system" fn quiet(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    unsafe {
        let me = GetModuleHandleW(None).unwrap_or_default().into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(quiet),
            hInstance: me,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: windows::core::w!("maclarpSolid"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let ex = WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let far = -32000;
        let Ok(h) = CreateWindowExW(
            ex,
            windows::core::w!("maclarpSolid"),
            &windows::core::HSTRING::from(name),
            WS_POPUP,
            far,
            far,
            8,
            8,
            None,
            None,
            Some(me),
            None,
        ) else {
            return 0;
        };
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        // One that isn't shown would have nothing to show elsewhere either.
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        h.0 as isize
    }
}
pub fn destroy(h: isize) {
    unsafe {
        let _ = DestroyWindow(hwnd(h));
    }
}
/// Lets clicks pass to whatever is underneath, and changes nothing else about the window.
pub fn let_through(h: isize, on: bool) {
    let bits = (WS_EX_TRANSPARENT | WS_EX_LAYERED).0 as isize;
    unsafe {
        let old = GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE);
        let new = if on { old | bits } else { old & !bits };
        if new != old {
            SetWindowLongPtrW(hwnd(h), GWL_EXSTYLE, new);
        }
    }
}
/// Test builds keep their windows this far off the screen, out of everyone's way.
pub const AWAY: i32 = if cfg!(any(feature = "drive", feature = "offscreen")) {
    20000
} else {
    0
};
pub fn place(h: isize, x: i32, y: i32, w: i32, ht: i32) {
    place_at(HWND_TOPMOST, h, x, y, w, ht)
}
/// Another place and size for one of our own windows, wherever it is among the others.
pub fn reshape(h: isize, (x, y, w, ht): (i32, i32, i32, i32)) {
    let _ = unsafe { SetWindowPos(hwnd(h), None, x, y, w, ht, SWP_NOZORDER | SWP_NOACTIVATE) };
}
/// Puts one of our own windows right below another one, whether it is shown or not.
/// Below everything else of ours there, too, such as a notification that is just showing.
pub fn place_under(above: isize, h: isize, (x, y, w, ht): (i32, i32, i32, i32)) {
    let (mut last, mut at) = (hwnd(above), hwnd(above));
    for _ in 0..500 {
        let Ok(n) = (unsafe { GetWindow(at, GW_HWNDNEXT) }) else {
            break;
        };
        let on_top = unsafe { GetWindowLongW(n, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
        if n.is_invalid() || !on_top {
            break;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(n, Some(&mut pid)) };
        if pid == std::process::id() {
            if n != hwnd(h) {
                last = n;
            }
        } else if frame(n.0 as isize)
            .filter(|_| is_shown(n.0 as isize))
            .is_some_and(|f| f.0 <= x && f.1 <= y && f.2 >= x + w && f.3 >= y + ht)
        {
            // This may be what it has to be over.
            break;
        }
        at = n;
    }
    place_at(last, h, x, y, w, ht);
}
/// Puts one of our own windows right above that of an app, and so below whatever is in front of that.
pub fn place_over(app: isize, h: isize, (x, y, w, ht): (i32, i32, i32, i32)) {
    let mut before = unsafe { GetWindow(hwnd(app), GW_HWNDPREV) }.unwrap_or_default();
    if before == hwnd(h) {
        before = unsafe { GetWindow(before, GW_HWNDPREV) }.unwrap_or_default();
    }
    let top = |w: HWND| unsafe { GetWindowLongW(w, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
    // Behind one that is always on top it would be so as well, and cover what is in front of the app.
    let order = if before.is_invalid() || top(before) && !top(hwnd(app)) {
        HWND_NOTOPMOST
    } else {
        before
    };
    place_at(order, h, x, y, w, ht);
}
/// Shows it right below another window.
pub fn place_below(above: isize, h: isize, (x, y, w, ht): (i32, i32, i32, i32)) {
    // That one may be gone, or a test's.
    let order = if AWAY == 0 && exists(above) {
        hwnd(above)
    } else {
        HWND_TOPMOST
    };
    set_visible(h, false);
    place_at(order, h, x, y, w, ht);
    set_visible(h, true);
}
pub fn place_beneath(h: isize, x: i32, y: i32, w: i32, ht: i32) {
    place_at(HWND_BOTTOM, h, x, y, w, ht)
}
fn place_at(order: HWND, h: isize, x: i32, y: i32, w: i32, ht: i32) {
    // On its way to a monitor of another scale a window is made another size; the second time it is there already.
    for _ in 0..2 {
        let mut r = RECT::default();
        unsafe {
            let _ = SetWindowPos(
                hwnd(h),
                Some(order),
                x + AWAY,
                y,
                w,
                ht,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
            if GetWindowRect(hwnd(h), &mut r).is_err()
                || (r.left, r.top, r.right, r.bottom) == (x + AWAY, y, x + AWAY + w, y + ht)
            {
                return;
            }
        }
    }
}
/// Panels that are closed but still fade out: they must be in no picture of the screen.
static FADING: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(vec![]);
/// A panel starts to fade out: it is out of the way already, so clicks go to what is behind it.
pub fn fades(h: isize) {
    let_through(h, true);
    let mut v = FADING.lock().unwrap();
    v.retain(|&x| x != h);
    v.push(h);
}
/// Takes those at once that are still fading, all or the ones in an area (left, top, width, height).
fn stop_fading(area: Option<(i32, i32, i32, i32)>) {
    let all = FADING.lock().unwrap().clone();
    for h in all {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd(h), &mut r) };
        if area.is_none_or(|(x, y, w, t)| r.left < x + w && r.right > x && r.top < y + t && r.bottom > y) {
            set_visible(h, false);
        }
    }
}
/// Whether a window is drawn straight by the graphics card and may be see-through, as all of our glass is.
pub fn is_glass(h: isize) -> bool {
    WINDOW_EX_STYLE(unsafe { GetWindowLongW(hwnd(h), GWL_EXSTYLE) } as u32).contains(WS_EX_NOREDIRECTIONBITMAP)
}
/// Whether clicks pass to whatever is underneath.
#[cfg(feature = "offscreen")]
pub fn lets_through(h: isize) -> bool {
    WINDOW_EX_STYLE(unsafe { GetWindowLongW(hwnd(h), GWL_EXSTYLE) } as u32).contains(WS_EX_TRANSPARENT)
}
pub fn is_shown(h: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(h)) }.as_bool()
}
pub fn set_visible(h: isize, on: bool) {
    FADING.lock().unwrap().retain(|&x| x != h);
    unsafe {
        let _ = ShowWindow(hwnd(h), if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

fn bar_data(h: isize) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd(h),
        ..Default::default()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}
impl Edge {
    /// The outermost `size` px of this rectangle.
    fn strip(self, mut r: RECT, size: i32) -> RECT {
        match self {
            Edge::Top => r.bottom = r.top + size,
            Edge::Bottom => r.top = r.bottom - size,
            Edge::Left => r.right = r.left + size,
            Edge::Right => r.left = r.right - size,
        }
        r
    }
}
/// A window nobody sees, for a strip of the screen to belong to.
pub fn strip() -> Option<isize> {
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("Static"),
            w!("mac larp keeps this free"),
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
    }
    .ok()
    .map(|h| h.0 as isize)
}
/// Reserves `size` px at an edge so maximized windows stay clear; returns the strip.
pub fn reserve(h: isize, edge: Edge, size: i32, registered: &mut bool) -> RECT {
    /// What was asked for, on which screen, and what else was free there after that; and what came of it.
    type Asked = ((Edge, i32, RECT, RECT), RECT);
    static ASKED: std::sync::Mutex<BTreeMap<isize, Asked>> = std::sync::Mutex::new(BTreeMap::new());
    if AWAY != 0 {
        return edge.strip(screen(), size);
    }
    // Explorer takes up to a tenth of a second for it and has every program look at the screen anew, so it is only
    // asked for what is new.
    let ask = || (edge, size, screen(), free());
    if *registered
        && let Some(a) = ASKED.lock().unwrap().get(&h)
        && a.0 == ask()
    {
        return a.1;
    }
    let got = unsafe {
        let mut d = bar_data(h);
        if !*registered {
            *registered = SHAppBarMessage(ABM_NEW, &mut d) != 0;
        }
        d.uEdge = match edge {
            Edge::Top => ABE_TOP,
            Edge::Bottom => ABE_BOTTOM,
            Edge::Left => ABE_LEFT,
            Edge::Right => ABE_RIGHT,
        };
        d.rc = edge.strip(screen(), size);
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        d.rc = edge.strip(d.rc, size);
        SHAppBarMessage(ABM_SETPOS, &mut d);
        d.rc
    };
    ASKED.lock().unwrap().insert(h, (ask(), got));
    got
}
/// What programs may use of the screen, as Windows sees it.
fn free() -> RECT {
    let mut i = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let s = screen();
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromRect(&s, MONITOR_DEFAULTTONEAREST), &mut i);
    }
    i.rcWork
}
pub fn unreserve(h: isize, registered: &mut bool) {
    if std::mem::take(registered) {
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut bar_data(h));
        }
    }
}

/// Screen y the dock may reach down to when it reserves nothing.
pub fn floor() -> i32 {
    unsafe {
        let s = screen();
        let mut r = RECT::default();
        // Every monitor may have one.
        let on = |t: &HWND| {
            let mut r = RECT::default();
            GetWindowRect(*t, &mut r).is_ok()
                && r.left < s.right
                && r.right > s.left
                && r.top < s.bottom
                && r.bottom > s.top
        };
        let Some(t) = taskbars().into_iter().find(on) else {
            return s.bottom;
        };
        let auto = SHAppBarMessage(ABM_GETSTATE, &mut bar_data(0)) as u32 & ABS_AUTOHIDE != 0;
        if !IsWindowVisible(t).as_bool()
            || auto
            || GetWindowRect(t, &mut r).is_err()
            || r.top < s.top + (s.bottom - s.top) / 2
        {
            s.bottom
        } else {
            r.top
        }
    }
}

/// Windows' accent colour.
pub fn accent() -> Option<[u8; 3]> {
    let (mut c, mut n) = (0u32, 4u32);
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut c as *mut _ as _),
            Some(&mut n),
        )
    }
    .is_ok()
    .then(|| {
        let [r, g, b, _] = c.to_le_bytes();
        [r, g, b]
    })
}

/// The real taskbar. Our tray icons and other programs have windows of the same class.
pub fn taskbar() -> Option<HWND> {
    static LAST: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    use std::sync::atomic::Ordering::Relaxed;
    let explorers = |h: HWND| {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
        }
        class(h) == "Shell_TrayWnd"
            && Path::new(&program(pid).1)
                .file_name()
                .is_some_and(|f| f.eq_ignore_ascii_case("explorer.exe"))
    };
    let last = hwnd(LAST.load(Relaxed));
    if !last.is_invalid() && class(last) == "Shell_TrayWnd" {
        return Some(last);
    }
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("Shell_TrayWnd"), None) } {
        if explorers(h) {
            LAST.store(h.0 as isize, Relaxed);
            return Some(h);
        }
        prev = Some(h);
    }
    None
}
fn taskbars() -> Vec<HWND> {
    let mut v = Vec::new();
    unsafe {
        if let Some(h) = taskbar() {
            v.push(h);
        }
        let mut prev = None;
        while let Ok(h) = FindWindowExW(None, prev, w!("Shell_SecondaryTrayWnd"), None) {
            v.push(h);
            prev = Some(h);
        }
    }
    v
}
pub fn taskbar_autohide() -> bool {
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut bar_data(0)) as u32 & ABS_AUTOHIDE != 0 }
}
fn taskbar_state(auto: bool) {
    unsafe {
        let mut d = bar_data(taskbar().map_or(0, |h| h.0 as isize));
        d.lParam = LPARAM(if auto { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP } as isize);
        SHAppBarMessage(ABM_SETSTATE, &mut d);
    }
}
/// The program of one of Windows' own windows, in small letters. They stay for as long as Windows runs and are looked
/// through a few times a second, and it takes longest to ask for that.
fn core_program(h: HWND) -> String {
    static KNOWN: std::sync::Mutex<BTreeMap<isize, (u32, String)>> = std::sync::Mutex::new(BTreeMap::new());
    let (id, mut pid) = (h.0 as isize, 0);
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if let Some(k) = KNOWN.lock().unwrap().get(&id)
        && k.0 == pid
    {
        return k.1.clone();
    }
    let p = program_of(id).to_lowercase();
    let mut known = KNOWN.lock().unwrap();
    // Those that are gone don't pile up.
    if known.len() > 200 {
        known.clear();
    }
    if !p.is_empty() {
        known.insert(id, (pid, p.clone()));
    }
    p
}
/// Whether this is the window of Windows' own Start menu.
pub fn is_start(h: HWND) -> bool {
    class(h) == "Windows.UI.Core.CoreWindow" && core_program(h).ends_with("\\startmenuexperiencehost.exe")
}
/// Windows' Start menu or taskbar, or the search that takes the keyboard whenever the Start menu opens.
pub fn is_shell(h: HWND) -> bool {
    let c = class(h);
    c == "Shell_TrayWnd"
        || c == SWITCHER
        || c == "ForegroundStaging"
        || c == "Windows.UI.Core.CoreWindow" && opens_with_start(&core_program(h))
}
/// The class of the window that Windows' own Alt + Tab is in, and its Win + Tab.
pub const SWITCHER: &str = "XamlExplorerHostIslandWindow";
/// Makes a window of Windows' own invisible, or gives it back. It keeps the keyboard, so that we see the keys while it is up.
pub fn unsee(h: isize, hide: bool) {
    if AWAY != 0 {
        return;
    }
    let (w, bit) = (hwnd(h), WS_EX_LAYERED.0 as isize);
    unsafe {
        let old = GetWindowLongPtrW(w, GWL_EXSTYLE);
        if hide {
            if old & bit == 0 {
                SetWindowLongPtrW(w, GWL_EXSTYLE, old | bit);
            }
            let _ = SetLayeredWindowAttributes(w, COLORREF(0), 0, LWA_ALPHA);
        } else if old & bit != 0 {
            let _ = SetLayeredWindowAttributes(w, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(w, GWL_EXSTYLE, old & !bit);
        }
    }
}
/// Also when mac larp ended without tidying up.
pub fn give_switcher_back() {
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("XamlExplorerHostIslandWindow"), None) } {
        prev = Some(h);
        unsee(h.0 as isize, false);
    }
}
/// Windows' own search stays hidden like its Start menu, because ours takes its place.
static SEARCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn replaces_search() -> bool {
    SEARCH.load(std::sync::atomic::Ordering::Relaxed)
}
/// How many kinds of devices tell us of everything they do. With the keyboard among them our own shortcuts are deaf.
#[cfg(feature = "offscreen")]
pub fn raw_devices() -> u32 {
    use windows::Win32::UI::Input::{GetRegisteredRawInputDevices, RAWINPUTDEVICE};
    let mut n = 0;
    unsafe { GetRegisteredRawInputDevices(None, &mut n, size_of::<RAWINPUTDEVICE>() as u32) };
    n
}
/// Whether ours does from now on.
pub fn replace_search(on: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    if AWAY != 0 || SEARCH.load(Relaxed) == on {
        return;
    }
    SEARCH.store(on, Relaxed);
    if on {
        hide_search();
    } else {
        give_search_back();
    }
}
/// Also when mac larp ended without tidying up, so whoever calls this needn't have hidden it.
pub fn give_search_back() {
    if AWAY == 0 {
        SEARCH.store(false, std::sync::atomic::Ordering::Relaxed);
        crate::guard::settle();
        each_core(|h| {
            if is_search(h) && !unsafe { IsWindowVisible(h) }.as_bool() {
                let _ = unsafe { ShowWindowAsync(h, SW_SHOWNOACTIVATE) };
            }
        });
    }
}
/// Hides it if it is to stay hidden; it may have come up again.
pub fn hide_search() {
    if AWAY == 0 && SEARCH.load(std::sync::atomic::Ordering::Relaxed) {
        each_core(|h| {
            if is_search(h) && unsafe { IsWindowVisible(h) }.as_bool() {
                let _ = unsafe { ShowWindowAsync(h, SW_HIDE) };
            }
        });
    }
}
/// Windows' quick settings, in every language.
pub const QUICK: &str = "ControlCenterWindow";
/// Since when they may show all the same, because something was asked for that only they have.
static QUICK_OK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
fn quick() -> Option<HWND> {
    unsafe { FindWindowW(w!("ControlCenterWindow"), None) }
        .ok()
        .filter(|_| AWAY == 0)
}
/// Hides them if they are there, because our Control Center takes their place, and says whether they were. They are
/// made invisible in advance, so that nothing can be seen of them before that.
pub fn hide_quick() -> bool {
    let Some(h) = quick() else { return false };
    let there = unsafe { IsWindowVisible(h) }.as_bool();
    let mut ok = QUICK_OK.lock().unwrap();
    if let Some(t) = *ok {
        if there || t.elapsed().as_secs() < 3 {
            return false;
        }
        *ok = None;
    }
    unsee(h.0 as isize, true);
    if there {
        let _ = unsafe { ShowWindowAsync(h, SW_HIDE) };
    }
    there
}
/// Connecting to a wireless display is in there, too. Windows only makes their window when it is wanted, so it
/// needn't be there yet.
pub fn let_quick() {
    if AWAY == 0 {
        *QUICK_OK.lock().unwrap() = Some(std::time::Instant::now());
        give_quick_back();
    }
}
pub fn give_quick_back() {
    if let Some(h) = quick() {
        unsee(h.0 as isize, false);
    }
}
/// Whether this is Windows' own notification center, with its calendar.
pub fn is_center(h: HWND) -> bool {
    !shows_notices(h)
        && class(h) == "Windows.UI.Core.CoreWindow"
        && core_program(h).ends_with("\\shellexperiencehost.exe")
}
/// Makes it invisible in advance, because ours takes its place, or gives it back.
pub fn hide_center(hide: bool) {
    if AWAY == 0 {
        each_core(|h| {
            if is_center(h) {
                unsee(h.0 as isize, hide);
            }
        });
    }
}
pub fn is_search(h: HWND) -> bool {
    class(h) == "Windows.UI.Core.CoreWindow" && opens_with_start(&core_program(h)) && !is_start(h)
}
/// Every window of the kind that the parts of Windows itself have.
fn each_core(mut f: impl FnMut(HWND)) {
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("Windows.UI.Core.CoreWindow"), None) } {
        prev = Some(h);
        f(h);
    }
}
fn opens_with_start(program: &str) -> bool {
    let p = program.to_lowercase();
    ["startmenuexperiencehost.exe", "searchhost.exe", "searchapp.exe"]
        .iter()
        .any(|n| p.rsplit('\\').next() == Some(n))
}
/// Hides the window of Windows' Start menu like the taskbar, or gives it back. It is there all the time, only out
/// of view, and Windows doesn't show it again by itself.
pub fn hide_start(hide: bool) {
    if AWAY != 0 {
        return;
    }
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("Windows.UI.Core.CoreWindow"), None) } {
        prev = Some(h);
        if unsafe { IsWindowVisible(h) }.as_bool() == hide && is_start(h) {
            // It may be asleep, so nobody waits for it.
            let _ = unsafe { ShowWindowAsync(h, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
        }
    }
}
/// The window that shows Windows' notifications, once it was asked to hide.
static NOTICES: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// Whether to ask it to hide: once is enough, for it may be asleep, and what it is asked then waits until it wakes.
/// Only if it can be seen all the same it is asked again.
fn ask_to_hide(visible: bool, asked: bool, cloaked: bool) -> bool {
    visible && !(asked && cloaked)
}
/// Whether that window is to stay hidden.
pub fn notices_hidden() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    NOTICES.load(Relaxed) != 0
}
/// Whether new notifications come up in it, if it is one of Windows' own. Its name is in the language of Windows, but
/// with nothing to show it has a width and no height.
fn shows_notices(h: HWND) -> bool {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(h, &mut r) };
    h.0 as isize == NOTICES.load(std::sync::atomic::Ordering::Relaxed)
        || text(h) == "New notification"
        || r.right - r.left > 100 && r.bottom == r.top
}
/// Hides the window Windows shows its notifications in, or gives it back. Like the Start menu's it is there all the
/// time, out of view.
pub fn hide_notices(hide: bool) {
    if AWAY != 0 {
        return;
    }
    use std::sync::atomic::Ordering::Relaxed;
    let known = NOTICES.load(Relaxed);
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("Windows.UI.Core.CoreWindow"), None) } {
        prev = Some(h);
        let (id, visible) = (h.0 as isize, unsafe { IsWindowVisible(h) }.as_bool());
        let notices = shows_notices(h);
        let ask = if hide {
            let mut cloaked = 0u32;
            let _ = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4) };
            notices && ask_to_hide(visible, id == known, cloaked != 0)
        } else {
            // Also while it can still be seen: it may not have heard yet that it was to hide.
            notices || !visible
        };
        if ask && program_of(id).to_lowercase().ends_with("\\shellexperiencehost.exe") {
            let _ = unsafe { ShowWindowAsync(h, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
            if hide {
                NOTICES.store(id, Relaxed);
            }
        }
    }
    if !hide {
        NOTICES.store(0, Relaxed);
    }
}
#[cfg(test)]
#[test]
fn a_sleeping_window_is_asked_to_hide_once() {
    // Out of view: once, and never again while it sleeps or has gone.
    assert!(ask_to_hide(true, false, true));
    assert!(!ask_to_hide(true, true, true) && !ask_to_hide(false, true, true));
    // Windows shows it all the same.
    assert!(ask_to_hide(true, true, false));
}
pub fn hide_taskbar(first: bool) {
    // Auto-hide gives its strip of the screen back; hiding alone would leave a gap.
    if first {
        taskbar_state(true);
    }
    for h in taskbars() {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
    }
}
/// Where it is written down whether the taskbar hid by itself before us. Windows saves that setting, so when the PC is
/// switched off while we run, ours would be taken for the user's own the next time.
fn taskbar_note() -> PathBuf {
    crate::config::path().with_file_name("taskbar.txt")
}
fn was_theirs(now: bool, note: Option<&str>) -> bool {
    // If it is off by now, the user or we have put it back since.
    now && note.map(str::trim) != Some("0")
}
/// Whether the taskbar hides by itself because the user wants it to.
pub fn users_autohide() -> bool {
    let note = std::fs::read_to_string(taskbar_note()).ok();
    was_theirs(taskbar_autohide(), note.as_deref())
}
pub fn note_autohide(auto: bool) {
    if AWAY == 0 {
        let _ = std::fs::write(taskbar_note(), if auto { "1" } else { "0" });
    }
}
#[cfg(test)]
#[test]
fn our_hidden_taskbar_is_not_taken_for_the_users() {
    assert!(was_theirs(true, None) && was_theirs(true, Some("1")));
    assert!(!was_theirs(true, Some("0\n")) && !was_theirs(false, Some("1")) && !was_theirs(false, None));
}
/// Calls this when the user signs out or the PC is switched off, as programs just end then.
pub fn at_sign_out(h: isize, f: fn()) {
    unsafe extern "system" fn hear(h: HWND, m: u32, a: WPARAM, b: LPARAM, _: usize, f: usize) -> LRESULT {
        unsafe {
            if m == WM_ENDSESSION && a.0 != 0 {
                std::mem::transmute::<usize, fn()>(f)();
            }
            DefSubclassProc(h, m, a, b)
        }
    }
    let _ = unsafe { SetWindowSubclass(hwnd(h), Some(hear), 2, f as usize) };
}
pub fn restore_taskbar(was_auto: bool) {
    for h in taskbars() {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
    taskbar_state(was_auto);
    let _ = std::fs::remove_file(taskbar_note());
}

/// Waits for a program to end, however it ends; gives its exit code.
pub fn wait_for(pid: u32) -> Option<u32> {
    unsafe {
        let p = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        WaitForSingleObject(p, INFINITE);
        let mut code = 0;
        let ok = GetExitCodeProcess(p, &mut code).is_ok();
        let _ = CloseHandle(p);
        ok.then_some(code)
    }
}
/// Whether a program with this exit code crashed: a panic in Rust, or an error Windows stopped it for.
/// End Task and closing it are neither.
pub fn crashed(code: u32) -> bool {
    code == 101 || (0xC000_0000..0xD000_0000).contains(&code) && code != 0xC000_013A
}

// ------------------------------------------------------------------ pixels behind us

/// Lets `draw` fill a picture and returns it as RGBA with alpha 0.
pub fn picture(w: i32, h: i32, draw: impl FnOnce(HDC) -> bool) -> Option<Vec<u8>> {
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(screen), &bitmap_info(w, h), DIB_RGB_COLORS, &mut bits, None, 0);
        let mut out = None;
        if let Ok(bmp) = bmp {
            let old = SelectObject(dc, bmp.into());
            if draw(dc) {
                let _ = GdiFlush();
                let mut v = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
                v.chunks_exact_mut(4).for_each(|p| {
                    p.swap(0, 2);
                    p[3] = 0;
                });
                out = Some(v);
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}
fn copy(from: Option<HWND>, x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u8>> {
    picture(w, h, |dc| unsafe {
        let src = GetDC(from);
        let ok = BitBlt(dc, 0, 0, w, h, Some(src), x, y, SRCCOPY).is_ok();
        ReleaseDC(from, src);
        ok
    })
}
/// The same as `grab`, for a look at an app and not for something of ours to appear on it.
pub fn look_at(x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u8>> {
    copy(None, x, y, w, h)
}
/// The part of Windows that was asked to close, and when.
static SHELL: std::sync::Mutex<Option<(isize, std::time::Instant)>> = std::sync::Mutex::new(None);
/// The Start menu, the search, the quick settings or the notifications of Windows, if they are open.
pub fn shell_open() -> Option<isize> {
    let f = foreground();
    (f != 0
        && [
            "startmenuexperiencehost.exe",
            "searchhost.exe",
            "searchapp.exe",
            "shellexperiencehost.exe",
            "shellhost.exe",
        ]
        .iter()
        .any(|n| program_of(f).to_lowercase().ends_with(n)))
    .then_some(f)
}
/// Closes them. They lie over every ordinary window, so a menu of ours would open behind them.
/// Esc, because Windows often ignores a program that asks for another window in front; the app before gets the keyboard back by itself.
pub fn close_shell() {
    if AWAY != 0 {
        return;
    }
    let Some(f) = shell_open() else { return };
    send_keys(&[VK_ESCAPE.0]);
    *SHELL.lock().unwrap() = Some((f, std::time::Instant::now()));
}
/// Waits for the rest of its way out, so that it isn't in the picture behind our menu.
fn shell_gone() {
    let Some((h, since)) = SHELL.lock().unwrap().take() else {
        return;
    };
    while since.elapsed().as_millis() < 300 {
        let mut away = 0u32;
        let known =
            unsafe { DwmGetWindowAttribute(hwnd(h), DWMWA_CLOAKED, &mut away as *mut _ as *mut c_void, 4) }.is_ok();
        // The screen itself is one picture behind.
        if !known || away != 0 || !unsafe { IsWindowVisible(hwnd(h)) }.as_bool() {
            unsafe {
                let _ = DwmFlush();
                let _ = DwmFlush();
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    // With something typed into it, the first Esc only clears that.
    if shell_open() == Some(h) {
        send_keys(&[VK_ESCAPE.0]);
    }
}
#[cfg(test)]
mod shell {
    use super::*;
    /// Opens the real Start menu for a moment.
    #[test]
    #[ignore = "shows the Start menu"]
    fn start_makes_room() {
        let before = foreground();
        assert!(shell_open().is_none(), "Start is open already");
        unsafe {
            let _ = PostMessageW(taskbar(), WM_SYSCOMMAND, WPARAM(SC_TASKLIST as usize), LPARAM(0));
        }
        let t = std::time::Instant::now();
        while foreground() == before && t.elapsed().as_millis() < 1500 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        let start = foreground();
        assert_ne!(start, before, "Start didn't open");
        let t = std::time::Instant::now();
        close_shell();
        let asked = t.elapsed().as_millis();
        shell_gone();
        let waited = t.elapsed().as_millis();
        let gone = || {
            let mut away = 0u32;
            let _ = unsafe { DwmGetWindowAttribute(hwnd(start), DWMWA_CLOAKED, &mut away as *mut _ as *mut c_void, 4) };
            away != 0
        };
        while !(gone() && foreground() == before) && t.elapsed().as_millis() < 1500 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        println!(
            "{}: asked in {asked} ms, a menu waits {waited} ms, gone after {} ms",
            program_of(start),
            t.elapsed().as_millis()
        );
        assert!(waited - asked < 290 && t.elapsed().as_millis() < 500);
        // With an ordinary app in front nothing happens.
        close_shell();
        assert!(SHELL.lock().unwrap().is_none() && foreground() == before);
    }
}
/// Copies a rectangle of the screen.
pub fn grab(x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u8>> {
    if cfg!(feature = "offscreen") {
        return Some(checks(x, y, w, h));
    }
    shell_gone();
    stop_fading(Some((x, y, w, h)));
    let _t = crate::clock::timed("screen copy");
    crate::clock::hold();
    copy(None, x, y, w, h)
}

/// A made-up picture of the screen, always the same: coloured squares, light and dark.
pub fn checks(x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    (y..y + h)
        .flat_map(|j| {
            (x..x + w).flat_map(move |i| {
                let (a, b) = (i.div_euclid(24), j.div_euclid(24));
                let k = (a * 7 + b * 13).rem_euclid(5) as u8 * 45;
                [k + 30, 200 - k, (a * 40).rem_euclid(200) as u8, 0]
            })
        })
        .collect()
}

/// The part of a window that is in `area` of the screen (left, top, width and height), whatever else covers it, and
/// where that is: left, top, right and bottom.
pub fn window_part(window: isize, (x, y, w, h): (i32, i32, i32, i32)) -> Option<((i32, i32, i32, i32), Vec<u8>)> {
    let win = hwnd(window);
    let mut r = RECT::default();
    unsafe { GetWindowRect(win, &mut r) }.ok()?;
    (r.left, r.right) = (r.left - AWAY, r.right - AWAY);
    let seen = frame(window).unwrap_or((r.left, r.top, r.right, r.bottom));
    let (l, t, right, b) = (seen.0.max(x), seen.1.max(y), seen.2.min(x + w), seen.3.min(y + h));
    if l >= right || t >= b {
        return None;
    }
    // 2: as composed by Windows, which also works for programs that draw with the GPU.
    let wide = r.right - r.left;
    let px = picture(wide, r.bottom - r.top, |dc| unsafe {
        PrintWindow(win, dc, PRINT_WINDOW_FLAGS(2)).as_bool()
    })?;
    let n = (right - l) as usize * 4;
    let part: Vec<u8> = (t..b)
        .flat_map(|j| &px[(((j - r.top) * wide + l - r.left) * 4) as usize..][..n])
        .copied()
        .collect();
    // Windows that refuse to be copied come out black.
    part.iter().any(|&c| c != 0).then_some(((l, t, right, b), part))
}
/// Lays such a part over `out`, a picture of `area`, as far as it is in it.
pub fn lay_part(out: &mut [u8], area: (i32, i32, i32, i32), at: (i32, i32, i32, i32), part: &[u8]) {
    let (l, r) = (at.0.max(area.0), at.2.min(area.0 + area.2));
    if l >= r {
        return;
    }
    let n = (r - l) as usize * 4;
    for y in at.1.max(area.1)..at.3.min(area.1 + area.3) {
        let from = (((y - at.1) * (at.2 - at.0) + l - at.0) * 4) as usize;
        let to = (((y - area.1) * area.2 + l - area.0) * 4) as usize;
        out[to..to + n].copy_from_slice(&part[from..from + n]);
    }
}
/// Draws a window into `out`, a picture of `area`, whatever else covers it.
pub fn paint_window(window: isize, out: &mut [u8], area: (i32, i32, i32, i32)) -> bool {
    window_part(window, area)
        .map(|(at, px)| lay_part(out, area, at, &px))
        .is_some()
}

/// Whether the desktop has no icons, by its own menu. Something solid may lie over the wallpaper then.
pub fn no_icons() -> bool {
    if AWAY != 0 {
        return true;
    }
    use windows::core::w;
    let (mut v, mut n) = (0u32, 4u32);
    let done = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
            w!("HideIcons"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        )
    };
    done.is_ok() && v != 0
}
/// Whether window `a` lies in front of window `b`.
pub fn in_front(a: isize, b: isize) -> bool {
    above(b).contains(&a)
}
/// The desktop's window while Win + D has it in front of other programs' windows.
pub fn raised_desktop() -> Option<isize> {
    if AWAY != 0 {
        return None;
    }
    let is = |h: isize| {
        unsafe { IsWindowVisible(hwnd(h)) }.as_bool() && matches!(class(hwnd(h)).as_str(), "Progman" | "WorkerW")
    };
    let (d, _) = desktop()?;
    // Older versions of Windows raise another of its windows than the one with the wallpaper.
    let top = above(d).into_iter().rfind(|h| is(*h)).unwrap_or(d);
    // Normally nothing but the desktop's own windows lies below it.
    let mut at = hwnd(top);
    for _ in 0..2000 {
        at = unsafe { GetWindow(at, GW_HWNDNEXT) }.ok().filter(|n| !n.is_invalid())?;
        if unsafe { IsWindowVisible(at) }.as_bool() && !is(at.0 as isize) {
            return Some(top);
        }
    }
    None
}
/// All windows that make up the desktop there, from the back to the front, and where they are. Older versions of Windows
/// have one for the wallpaper and another one for the icons.
pub fn desktops(at: (i32, i32, i32, i32)) -> Vec<(isize, (i32, i32, i32, i32))> {
    let Some((d, _)) = desktop() else { return vec![] };
    let mut below = vec![];
    let mut next = hwnd(d);
    while let Ok(n) = unsafe { GetWindow(next, GW_HWNDNEXT) }
        && !n.is_invalid()
        && below.len() < 2000
    {
        below.push(n.0 as isize);
        next = n;
    }
    let all = below.into_iter().rev().chain([d]).chain(above(d));
    all.filter(|h| {
        unsafe { IsWindowVisible(hwnd(*h)) }.as_bool() && matches!(class(hwnd(*h)).as_str(), "Progman" | "WorkerW")
    })
    .filter_map(|h| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd(h), &mut r) }.ok()?;
        let r = (r.left, r.top, r.right, r.bottom);
        (r.0 < at.2 && r.2 > at.0 && r.1 < at.3 && r.3 > at.1).then_some((h, r))
    })
    .collect()
}
/// The desktop itself, with the wallpaper and its icons, and where it is.
pub fn desktop() -> Option<(isize, (i32, i32, i32, i32))> {
    let mut r = RECT::default();
    let h = unsafe { FindWindowW(windows::core::w!("Progman"), None) }.ok()?;
    unsafe { GetWindowRect(h, &mut r) }.ok()?;
    Some((h.0 as isize, (r.left, r.top, r.right, r.bottom)))
}

/// The window of a program that draws a moving wallpaper, such as Wallpaper Engine or Lively.
/// They put it among the desktop's own windows.
pub fn moving_wallpaper() -> Option<isize> {
    unsafe extern "system" fn child(h: HWND, l: LPARAM) -> BOOL {
        let mut r = RECT::default();
        let s = screen();
        let covers = unsafe { IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() }
            && r.left <= s.left
            && r.top <= s.top
            && r.right >= s.right
            && r.bottom >= s.bottom;
        if !covers || matches!(class(h).as_str(), "WorkerW" | "SHELLDLL_DefView" | "SysListView32") {
            return true.into();
        }
        unsafe { *(l.0 as *mut isize) = h.0 as isize };
        false.into()
    }
    unsafe extern "system" fn top(h: HWND, l: LPARAM) -> BOOL {
        if matches!(class(h).as_str(), "Progman" | "WorkerW") {
            unsafe {
                let _ = EnumChildWindows(Some(h), Some(child), l);
            }
        }
        unsafe { *(l.0 as *mut isize) == 0 }.into()
    }
    let mut found = 0isize;
    unsafe {
        let _ = EnumWindows(Some(top), LPARAM(&mut found as *mut _ as isize));
    }
    (found != 0).then_some(found)
}
/// Copies part of the screen from that window, so nothing that lies over it is in the picture.
pub fn grab_wallpaper(window: isize, area: (i32, i32, i32, i32)) -> Option<Vec<u8>> {
    let _t = crate::clock::timed("wallpaper copy");
    let mut r = RECT::default();
    let h = hwnd(window);
    unsafe {
        GetWindowRect(h, &mut r).ok()?;
    }
    if let Some(v) = copy(Some(h), area.0 - r.left, area.1 - r.top, area.2, area.3)
        && v.iter().any(|&c| c != 0)
    {
        return Some(v);
    }
    // Drawn by the GPU without a copy that others can read: ask Windows for the whole desktop.
    let mut v = vec![0; (area.2 * area.3 * 4) as usize];
    let desk = unsafe { GetParent(h) }.map_or(window, |p| p.0 as isize);
    paint_window(desk, &mut v, area).then_some(v)
}

/// The same of the desktop, whatever windows are there.
pub fn grab_desktop((x, y, w, h): (i32, i32, i32, i32)) -> Option<Vec<u8>> {
    if cfg!(feature = "offscreen") {
        return Some(checks(x, y, w, h));
    }
    grab_wallpaper(desktop()?.0, (x, y, w, h))
}

pub fn wallpaper_path() -> String {
    let mut b = [0u16; 520];
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            b.len() as u32,
            Some(b.as_mut_ptr() as _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)])
}
/// Whether a number in the settings of this user is there and isn't 0.
fn reg_on(key: PCWSTR, name: PCWSTR) -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        )
    };
    read.is_ok() && v != 0
}

// ------------------------------------------------------------------ registry and status

/// Whether there is such a key.
pub fn has_key(root: HKEY, key: &HSTRING) -> bool {
    let mut k = HKEY::default();
    unsafe {
        let there = RegOpenKeyExW(root, key, None, KEY_READ, &mut k).is_ok();
        if there {
            let _ = RegCloseKey(k);
        }
        there
    }
}
/// Whether some program opens addresses that begin with this.
pub fn has_scheme(scheme: &str) -> bool {
    let known = |name| unsafe {
        let done = RegGetValueW(
            HKEY_CLASSES_ROOT,
            &HSTRING::from(scheme),
            name,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        );
        done.is_ok()
    };
    known(w!("URL Protocol"))
}
pub fn reg_string(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut b = [0u16; 512];
    let mut n = size_of_val(&b) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(b.as_mut_ptr() as _),
            Some(&mut n),
        )
        .ok()
        .ok()?;
    }
    Some(String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}
pub fn system_dark() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        );
    }
    v == 0
}

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// What Windows' list of startup apps has for us.
pub fn in_startup_list() -> Option<String> {
    reg_string(RUN, w!("mac larp"))
}
/// The number Windows knows a user by.
pub fn sid(user: &str) -> windows::core::Result<String> {
    use windows::Win32::Security::{Authorization::ConvertSidToStringSidW, LookupAccountNameW, PSID, SID_NAME_USE};
    let user = HSTRING::from(user);
    let (mut id, mut n) = ([0u64; 16], 128u32);
    let (mut domain, mut m, mut kind) = ([0u16; 256], 256u32, SID_NAME_USE(0));
    let id = PSID(id.as_mut_ptr() as _);
    let mut text = windows::core::PWSTR::null();
    unsafe {
        let to = Some(windows::core::PWSTR(domain.as_mut_ptr()));
        LookupAccountNameW(None, &user, Some(id), &mut n, to, &mut m, &mut kind)?;
        ConvertSidToStringSidW(id, &mut text)?;
        let s = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.0 as _)));
        Ok(s?)
    }
}
/// Runs another copy of this program with administrator rights, which Windows asks the user for, and waits for it.
pub fn run_as_admin(args: &str) {
    com_init();
    let exe = HSTRING::from(std::env::current_exe().unwrap_or_default().as_path());
    let args = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        hwnd: unsafe { GetForegroundWindow() },
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_ok() && !info.hProcess.is_invalid() {
            WaitForSingleObject(info.hProcess, 30_000);
            let _ = CloseHandle(info.hProcess);
        }
    }
}
/// Starts another copy of this program with administrator rights, if the user allows it.
pub fn start_as_admin(args: &str) -> bool {
    com_init();
    let exe = HSTRING::from(std::env::current_exe().unwrap_or_default().as_path());
    let args = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        hwnd: unsafe { GetForegroundWindow() },
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.is_ok()
}
/// Something about the rights this program runs with.
fn rights<T: Default>(what: windows::Win32::Security::TOKEN_INFORMATION_CLASS) -> Option<T> {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY};
    let (mut t, mut v, mut n) = (HANDLE::default(), T::default(), 0);
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).ok()?;
        let r = GetTokenInformation(t, what, Some(&mut v as *mut _ as _), size_of::<T>() as u32, &mut n);
        let _ = CloseHandle(t);
        r.ok().map(|_| v)
    }
}
/// Whether this program has administrator rights.
pub fn is_admin() -> bool {
    use windows::Win32::Security::{TOKEN_ELEVATION, TokenElevation};
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| rights::<TOKEN_ELEVATION>(TokenElevation).is_some_and(|e| e.TokenIsElevated != 0))
}
/// Whether the program of a window has administrator rights and we don't.
pub fn above_us(h: isize) -> bool {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    if is_admin() {
        return false;
    }
    let (mut t, mut e, mut n) = (HANDLE::default(), TOKEN_ELEVATION::default(), 0);
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, owner(h)) else {
            return false;
        };
        let token = OpenProcessToken(p, TOKEN_QUERY, &mut t);
        let _ = CloseHandle(p);
        if let Err(e) = token {
            // Windows doesn't even let us ask.
            return e.code() == ERROR_ACCESS_DENIED.to_hresult();
        }
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        let r = GetTokenInformation(t, TokenElevation, Some(&mut e as *mut _ as _), size, &mut n);
        let _ = CloseHandle(t);
        r.is_ok() && e.TokenIsElevated != 0
    }
}
/// Whether this very user can have them. Anybody else's would come with the settings and the folders of somebody else.
pub fn can_be_admin() -> bool {
    use windows::Win32::Security::{TOKEN_ELEVATION_TYPE, TokenElevationType, TokenElevationTypeLimited};
    static CAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CAN.get_or_init(|| {
        is_admin() || rights::<TOKEN_ELEVATION_TYPE>(TokenElevationType).is_some_and(|t| t == TokenElevationTypeLimited)
    })
}
/// Has Explorer open something, which has no administrator rights, so that it gets none from us.
pub fn open_as_user(file: &str, args: &str, verb: &str) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, IDispatch, IServiceProvider};
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;
    com_init();
    let text = |s: &str| VARIANT::from(BSTR::from(s));
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let (none, mut h) = (VARIANT::default(), 0);
        let desktop = all.FindWindowSW(&none, &none, SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let view: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch2 = view.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        shell.ShellExecute(
            &BSTR::from(file),
            &text(args),
            &none,
            &text(verb),
            &VARIANT::from(SW_SHOWNORMAL.0),
        )
    }
}
/// With administrator rights Windows keeps from us what ordinary programs send. These do no harm: that Explorer has
/// started anew, and the installer's request to quit.
pub fn hear_everybody() {
    if is_admin() {
        unsafe {
            let _ = ChangeWindowMessageFilter(WM_CLOSE, MSGFLT_ADD);
            let _ = ChangeWindowMessageFilter(RegisterWindowMessageW(w!("TaskbarCreated")), MSGFLT_ADD);
        }
    }
}
/// Back to usual, after a start with more priority.
pub fn usual_priority() {
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
    }
}
/// Login items from when the app had another name would start a file that is gone.
pub fn rename_login_item() {
    for old in [w!("GlassDock"), w!("wacslop")] {
        if reg_string(RUN, old).is_some() {
            unsafe {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, old);
            }
            list_at_startup(true);
        }
    }
}
pub fn list_at_startup(on: bool) {
    if AWAY != 0 {
        return;
    }
    unsafe {
        let r = if on {
            let exe = std::env::current_exe().unwrap_or_default();
            let v: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                w!("mac larp"),
                REG_SZ.0,
                Some(v.as_ptr() as _),
                (v.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("mac larp"))
        };
        if r.is_err() {
            eprintln!("could not change the login item: {r:?}");
        }
    }
}

pub fn status() -> Status {
    unsafe {
        let mut s = Status::default();
        let mut p = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut p).is_ok() && p.BatteryFlag & 128 == 0 && p.BatteryLifePercent <= 100 {
            s.battery = Some((p.BatteryLifePercent, p.ACLineStatus == 1));
        }
        let mut i = 0;
        // The interface that would carry traffic to the internet; nothing is sent.
        if GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut i) == 0 {
            let mut row = MIB_IF_ROW2 {
                InterfaceIndex: i,
                ..Default::default()
            };
            if GetIfEntry2(&mut row).is_ok() {
                s.network = Some(row.Type == 71);
            }
        }
        s.volume = (|| -> windows::core::Result<(f32, bool)> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let v: IAudioEndpointVolume = e
                .GetDefaultAudioEndpoint(eRender, eMultimedia)?
                .Activate(CLSCTX_ALL, None)?;
            Ok((v.GetMasterVolumeLevelScalar()?, v.GetMute()?.as_bool()))
        })()
        .ok();
        s.mic = crate::system::mic();
        let mut q = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        s.trash_full = SHQueryRecycleBinW(None, &mut q).is_ok() && { q.i64NumItems } > 0;
        s
    }
}

/// A file as Windows has it in its memory, for as long as this program runs.
pub fn whole_file(path: &Path) -> Option<&'static [u8]> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY};
    let file = std::fs::File::open(path).ok()?;
    let long = file.metadata().ok()?.len() as usize;
    unsafe {
        let map = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).ok()?;
        let at = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
        // What is mapped stays without it.
        let _ = CloseHandle(map);
        (!at.Value.is_null()).then(|| std::slice::from_raw_parts(at.Value as *const u8, long))
    }
}
/// How much memory this process has for itself, in KB; for tests that look for leaks.
#[cfg(test)]
pub fn memory() -> usize {
    use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let n = size_of_val(&m) as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as _, n) }.unwrap();
    m.PrivateUsage / 1024
}

/// Asks for a picture file with the usual Windows dialog; waits for the answer.
pub fn pick_picture(owner: isize) -> Option<String> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        d.SetTitle(w!("Choose a logo")).ok()?;
        d.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Pictures"),
            pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp;*.webp;*.ico"),
        }])
        .ok()?;
        d.Show(Some(hwnd(owner))).ok()?;
        d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take)
    }
}
/// What the settings ask a file for.
#[derive(Clone, PartialEq, Debug)]
pub enum Ask {
    File,
    Folder,
    /// The folder for screenshots.
    Shots,
    /// Menus from somebody else.
    Import,
    /// Where to put a preset, under this name.
    Export(String),
}
/// Asks for a file or a folder with the usual Windows dialog; waits for the answer.
pub fn ask_file(owner: isize, ask: &Ask) -> Option<String> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    let kind = [COMDLG_FILTERSPEC {
        pszName: w!("mac larp menus"),
        pszSpec: w!("*.json"),
    }];
    unsafe {
        let d: IFileDialog = if let Ask::Export(name) = ask {
            let d: IFileDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
            let name: String = name
                .chars()
                .map(|c| {
                    if c.is_control() || "\\/:*?\"<>|".contains(c) {
                        '-'
                    } else {
                        c
                    }
                })
                .collect();
            d.SetFileName(&HSTRING::from(name.trim())).ok()?;
            d.SetDefaultExtension(w!("json")).ok()?;
            d
        } else {
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?
        };
        match ask {
            // A shortcut stands for itself, with all that is set in it.
            Ask::File => d.SetOptions(d.GetOptions().ok()? | FOS_NODEREFERENCELINKS).ok()?,
            Ask::Folder | Ask::Shots => d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS).ok()?,
            Ask::Import | Ask::Export(_) => d.SetFileTypes(&kind).ok()?,
        }
        d.Show(Some(hwnd(owner))).ok()?;
        d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take)
    }
}
pub fn complain(owner: isize, text: &str) {
    unsafe {
        MessageBoxW(Some(hwnd(owner)), &HSTRING::from(text), w!("mac larp"), MB_ICONWARNING);
    }
}

/// Windows shows its own "are you sure" for this.
pub fn empty_trash() {
    if only_says(format_args!("empty the bin")) {
        return;
    }
    std::thread::spawn(|| unsafe {
        com_init();
        let _ = SHEmptyRecycleBinW(None, None, 0);
    });
}
/// The user has agreed already. Without a delay Windows doesn't force anything, so programs with unsaved work can still
/// stop it.
pub fn power_off(restart: bool) {
    if only_says(format_args!("{}", if restart { "restart" } else { "shut down" })) {
        return;
    }
    use std::os::windows::process::CommandExt;
    let root = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    // Ready for a fast start, as with Windows' own Shut Down.
    let how: &[&str] = if restart { &["/r"] } else { &["/s", "/hybrid"] };
    let r = std::process::Command::new(format!("{root}\\System32\\shutdown.exe"))
        .args(how)
        .args(["/t", "0"])
        // Without a console window.
        .creation_flags(0x0800_0000)
        .spawn();
    if let Err(e) = r {
        crate::config::log(&format!("shut down or restart: {e}"));
    }
}
pub fn sleep() {
    if only_says(format_args!("sleep")) {
        return;
    }
    std::thread::spawn(|| unsafe {
        SetSuspendState(false, false, false);
    });
}
pub fn lock() {
    if only_says(format_args!("lock")) {
        return;
    }
    unsafe {
        let _ = windows::Win32::System::Shutdown::LockWorkStation();
    }
}

const INSTANCE: PCWSTR = if AWAY == 0 {
    w!("Local\\maclarp.OpenSettings")
} else {
    w!("Local\\maclarp.Test")
};
/// Whether another copy runs, with whatever rights.
pub fn runs_already() -> bool {
    unsafe {
        match OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, INSTANCE) {
            Ok(e) => {
                let _ = CloseHandle(e);
                true
            }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}
/// First instance gets a handle that fires when someone starts the app again.
pub fn single_instance() -> Option<isize> {
    use windows::Win32::Security::{Authorization::*, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    unsafe {
        // One started without administrator rights can still tell one that has them.
        let mut who = PSECURITY_DESCRIPTOR::default();
        let all = w!("D:(A;;GA;;;AU)(A;;GA;;;BA)S:(ML;;NW;;;ME)");
        let _ = ConvertStringSecurityDescriptorToSecurityDescriptorW(all, SDDL_REVISION_1, &mut who, None);
        let may = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: who.0,
            bInheritHandle: false.into(),
        };
        let e = CreateEventW(is_admin().then_some(&may as *const _), false, false, INSTANCE).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = SetEvent(e);
            return None;
        }
        Some(e.0 as isize)
    }
}
pub fn signalled(event: isize) -> bool {
    unsafe { WaitForSingleObject(HANDLE(event as _), 0) == WAIT_OBJECT_0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_game_may_be_one_line_short() {
        let m = (0, 0, 1920, 1080);
        assert!(spans(m, m) && spans((0, 0, 1920, 1079), m) && spans((-8, -8, 1928, 1088), m));
        assert!(!spans((0, 0, 1920, 1078), m) && !spans((0, 40, 1920, 1080), m) && !covers((0, 0, 1920, 1079), m));
        // On a monitor to the left as well.
        assert!(spans((-2560, 0, 0, 1439), (-2560, 0, 0, 1440)) && !spans(m, (-2560, 0, 0, 1440)));
    }
    #[test]
    fn a_program_that_was_replaced_has_its_new_icon() {
        com_init();
        let dir = std::env::temp_dir().join(format!("maclarp-icon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("a program.exe");
        let id = to.to_string_lossy().into_owned();
        let root = std::env::var("SystemRoot").unwrap();
        let [one, two] = [format!("{root}\\System32\\charmap.exe"), format!("{root}\\regedit.exe")];
        std::fs::copy(&one, &to).unwrap();
        let (first, was) = (app_icon(&id).unwrap(), icon_stamp(&id));
        std::fs::copy(&two, &to).unwrap();
        let (then, now) = (app_icon(&id).unwrap(), icon_stamp(&id));
        let should = app_icon(&two).unwrap();
        let told = new_app_icon(&id, Some(mark_of(&first))).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(mark_of(&first) != mark_of(&then) && mark_of(&told) == mark_of(&should));
        assert!(was.is_some() && was != now);
        assert!(first.as_raw() != then.as_raw() && then.as_raw() == should.as_raw());
    }
    #[test]
    fn the_search_belongs_to_the_start_menu() {
        let at = |n: &str| opens_with_start(&format!(r"C:\Windows\SystemApps\Some_cw5n1h2txyewy\{n}"));
        assert!(at("SearchHost.exe") && at("StartMenuExperienceHost.exe"));
        assert!(!at("ShellExperienceHost.exe") && !at("MySearchHost.exe") && !opens_with_start(""));
    }
    #[test]
    fn a_whole_file_is_what_it_says() {
        let me = std::env::current_exe().unwrap();
        assert!(whole_file(&me).unwrap() == std::fs::read(&me).unwrap());
        assert!(whole_file(Path::new(r"C:\no\such file")).is_none());
    }
    #[test]
    fn dropped_files_are_told() {
        use std::{cell::RefCell, rc::Rc};
        use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
        let got = Rc::new(RefCell::new(vec![]));
        let names = [r"C:\a b\é.lnk", r"D:\c.exe"];
        unsafe {
            let h = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                9,
                9,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let to = got.clone();
            take_drops(h.0 as isize, move |p| to.borrow_mut().push(p));
            set_chrome(h.0 as isize, false);
            assert!(GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_ACCEPTFILES.0 as isize != 0);
            // The way Explorer packs them: where the names start, and that they are wide.
            let mut data = vec![20u32, 0, 0, 0, 1];
            let mut text: Vec<u16> = names
                .iter()
                .flat_map(|n| n.encode_utf16().chain([0]))
                .chain([0])
                .collect();
            text.resize(text.len().next_multiple_of(2), 0);
            data.extend(text.chunks(2).map(|c| c[0] as u32 | (c[1] as u32) << 16));
            let m = GlobalAlloc(GMEM_MOVEABLE, data.len() * 4).unwrap();
            std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(m) as *mut u32, data.len());
            let _ = GlobalUnlock(m);
            SendMessageW(h, WM_DROPFILES, Some(WPARAM(m.0 as usize)), None);
            DestroyWindow(h).unwrap();
        }
        assert_eq!(*got.borrow(), names.map(PathBuf::from));
        // The window let go of its side.
        assert_eq!(Rc::strong_count(&got), 1);
    }
    /// Explorer writes a file for us, by a program without a window.
    #[test]
    #[ignore]
    fn explorer_opens_things_for_us() {
        println!("ADMIN is {}, can be {}", is_admin(), can_be_admin());
        let to = std::env::temp_dir().join(format!("maclarp-asked-{}.txt", std::process::id()));
        let script = format!("//B //E:JScript \"{}\"", to.with_extension("js").display());
        let write = format!(
            "new ActiveXObject('Scripting.FileSystemObject').CreateTextFile({:?}).Close()",
            to.to_string_lossy()
        );
        std::fs::write(to.with_extension("js"), write).unwrap();
        open_as_user("wscript.exe", &script, "").unwrap();
        let there = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            to.exists()
        });
        let _ = (std::fs::remove_file(&to), std::fs::remove_file(to.with_extension("js")));
        assert!(there);
        println!("ADMIN opened by Explorer");
    }
    #[test]
    fn what_the_desktop_covers_is_gone() {
        // Usually it is behind everything.
        assert!(under_desktop(&[1, 2, 9], |h| h == 9).is_empty());
        // After Win + D only what stays on top is still there.
        assert_eq!(under_desktop(&[1, 9, 2, 3], |h| h == 9), [2, 3]);
        assert!(under_desktop(&[1, 2], |_| false).is_empty());
    }
    #[test]
    #[ignore]
    fn force_quit_ends_a_program() {
        let mut c = std::process::Command::new("charmap.exe").spawn().unwrap();
        let mut mine = None;
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            mine = list_windows(&[], &mut Default::default())
                .into_iter()
                .find(|w| owner(w.hwnd) == c.id());
            if mine.is_some() {
                break;
            }
        }
        let w = mine.expect("its window");
        assert!(c.try_wait().unwrap().is_none());
        force_quit(&[w.hwnd]);
        std::thread::sleep(std::time::Duration::from_millis(400));
        println!("FORCE ended: {:?}", c.try_wait().unwrap());
        // Only looks at who owns which window.
        for w in list_windows(&[], &mut Default::default()) {
            println!(
                "FORCE owner of {} is {}",
                w.app,
                Path::new(&program(owner(w.hwnd)).1)
                    .file_name()
                    .unwrap_or_default()
                    .display()
            );
        }
    }
    #[test]
    fn manuals_and_web_links_are_no_apps() {
        let file = |f: &str| {
            Some(
                if f.contains("game") {
                    "[InternetShortcut]\r\nURL=steam://rungameid/730\r\n"
                } else {
                    "[InternetShortcut]\nURL=https://a.b/\n"
                }
                .into(),
            )
        };
        for (to, read) in [
            (
                r"C:\Program Files (x86)\MSI Afterburner\SDK\Doc\Localization reference.PDF",
                true,
            ),
            (r"{6D809377-6AF0-444B-8957-A3773F02200E}\7-Zip\7-zip.chm", true),
            ("https://nodejs.org/", true),
            (r"C:\VLC\Documentation.url", true),
            (r"C:\a game.url", false),
            ("steam://rungameid/730", false),
            (r"C:\WINDOWS\system32\services.msc", false),
            (r"C:\Steam\steam.exe", false),
            ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", false),
            ("Chrome", false),
            ("com.squirrel.Discord.Discord", false),
            ("", false),
        ] {
            assert_eq!(only_read(to, file), read, "{to}");
        }
    }
    #[test]
    fn windows_resolve_to_the_right_app() {
        let app = |id: &str, target: &str| App {
            id: id.into(),
            name: id.into(),
            target: target.into(),
        };
        let apps = [
            app("Chrome", r"C:\c\chrome.exe"),
            app("Chrome._crx_mail", ""),
            app("Code", r"C:\code\Code.exe"),
        ];
        assert_eq!(
            resolve(Some("chrome._CRX_mail"), r"C:\c\chrome.exe", &apps).id,
            "Chrome._crx_mail"
        );
        assert_eq!(resolve(None, r"c:\code\code.EXE", &apps).id, "Code");
        let more = [
            app("Kit", r"C:\Windows\explorer.exe"),
            app(EXPLORER, ""),
            App {
                id: "sq".into(),
                name: "Discord".into(),
                target: r"C:\Users\a\AppData\Local\Discord\Update.exe".into(),
            },
        ];
        assert_eq!(resolve(None, r"C:\Windows\explorer.exe", &more).id, EXPLORER);
        assert_eq!(
            resolve(
                Some("x"),
                r"C:\Users\a\AppData\Local\Discord\app-1.0\Discord.exe",
                &more
            )
            .id,
            "sq"
        );
        let web = r"C:\Program Files (x86)\Steam\bin\cef\cef.win64\steamwebhelper.exe";
        assert_eq!(
            resolve(None, web, &[app("Valve", r"C:\Program Files (x86)\Steam\steam.exe")]).id,
            "Valve"
        );
        assert_eq!(resolve(None, web, &apps).name, "Steam");
        let other = resolve(Some("unknown"), r"C:\x\Tool.exe", &apps);
        assert_eq!((other.id.as_str(), other.name.as_str()), (r"C:\x\Tool.exe", "Tool"));
    }
    /// What the live backdrop would bend, saved for a look at it.
    #[test]
    #[ignore]
    fn copies_the_wallpaper_and_windows() {
        let area = (0, 955, 1920, 125);
        let save = |n: &str, v: &[u8]| {
            image::save_buffer(
                format!("{}/{n}.png", std::env::var("OUT").unwrap()),
                &v.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>(),
                1920,
                125,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap()
        };
        let t = std::time::Instant::now();
        let w = moving_wallpaper().map(|w| (class(hwnd(w)), grab_wallpaper(w, area)));
        println!(
            "wallpaper: {:?} in {:?}",
            w.as_ref().map(|w| (&w.0, w.1.is_some())),
            t.elapsed()
        );
        if let Some((_, Some(v))) = w {
            save("behind-wallpaper", &v);
        }
        let mut all = list_windows(&[], &mut Default::default());
        all.sort_by_key(|w| w.z);
        for (i, w) in all
            .iter()
            .filter(|w| w.frame.is_some_and(|f| f.3 > 955 && f.1 < 1080))
            .take(4)
            .enumerate()
        {
            let mut v = vec![0; 1920 * 125 * 4];
            let t = std::time::Instant::now();
            println!(
                "window {i} {:?}: {} in {:?}",
                w.frame,
                paint_window(w.hwnd, &mut v, area),
                t.elapsed()
            );
            save(&format!("behind-window-{i}"), &v);
        }
    }
    #[test]
    fn reads_this_machine() {
        com_init();
        let apps = installed_apps();
        assert!(
            apps.iter().any(|a| a.id == EXPLORER),
            "File Explorer is always installed"
        );
        assert_eq!(app_icon(EXPLORER).unwrap().resolution(), [256, 256]);
        assert!(trash_icon(false).is_some());
        let s = screen();
        assert_eq!(grab(0, 0, 8, 4).unwrap().len(), 128);
        assert!(s.right > 0 && floor() <= s.bottom);
    }
    #[test]
    fn chromes_wrong_size_is_known_before() {
        assert_eq!(wrongly_least((780, 648), (160, 28), 1.5), (1090, 958));
        assert_eq!(wrongly_least((780, 648), (160, 28), 1.0), (780, 648));
    }
    #[test]
    fn a_window_that_was_called_comes_to_the_front() {
        // 7 is wanted, 3 was in front.
        let call = |front| Call {
            h: 7,
            number: 4,
            front,
            up: false,
        };
        let look = |now, minimized| call(Some(3)).look(now, 4, false, minimized);
        assert_eq!(look(7, false), Front::Done);
        assert_eq!(look(3, true), Front::Wait, "still on its way");
        assert_eq!(look(3, false), Front::Again, "it came back behind the others");
        assert_eq!(look(0, false), Front::Again, "nobody is in front");
        // Our own menu was in front: whatever comes after it is where it started from.
        let mut c = call(None);
        assert_eq!(c.look(0, 4, false, false), Front::Again);
        assert_eq!(c.look(3, 4, false, false), Front::Again);
        assert_eq!(c.look(5, 4, false, false), Front::Late);
    }
    #[test]
    fn a_window_never_takes_the_front_from_where_somebody_went() {
        let call = || Call {
            h: 7,
            number: 4,
            front: Some(3),
            up: false,
        };
        assert_eq!(
            call().look(5, 4, false, false),
            Front::Late,
            "another window was chosen"
        );
        assert_eq!(
            call().look(3, 5, false, false),
            Front::Late,
            "another one was asked for since"
        );
        // The click it was asked with may still go on; the next one is meant for something else.
        let mut c = call();
        assert_eq!(c.look(3, 4, true, false), Front::Again);
        assert_eq!(c.look(3, 4, false, false), Front::Again);
        assert_eq!(c.look(3, 4, true, false), Front::Late);
    }
    #[test]
    fn out_of_sight_is_on_no_other_monitor() {
        let main = (0, 0, 1920, 1080);
        let (size, at) = ((1090, 958), (486, 107));
        let left = (-2880, 0, 0, 1800);
        assert_eq!(out_of_sight(main, size, at, &[main, left]), Some((486, 1079)));
        // One below, then one to the right as well, then all around.
        let (below, right, above) = ((0, 1080, 1920, 2160), (1920, 0, 3840, 1080), (0, -1080, 1920, 0));
        assert_eq!(out_of_sight(main, size, at, &[main, below]), Some((1919, 107)));
        assert_eq!(out_of_sight(main, size, at, &[main, below, right]), Some((-1089, 107)));
        assert_eq!(
            out_of_sight(main, size, at, &[main, below, right, left]),
            Some((486, -957))
        );
        assert_eq!(out_of_sight(main, size, at, &[main, below, right, left, above]), None);
    }
    /// Only looks at what is open.
    #[test]
    #[ignore]
    fn listing_windows_is_quick() {
        let mut known = Default::default();
        list_windows(&[], &mut known);
        let t = std::time::Instant::now();
        for _ in 0..200 {
            list_windows(&[], &mut known);
        }
        println!("COST listing {:?}", t.elapsed() / 200);
        let v = list_windows(&[], &mut known);
        let t = std::time::Instant::now();
        for _ in 0..200 {
            for w in &v {
                std::hint::black_box(frame(w.hwnd));
            }
        }
        println!("COST places of {} {:?}", v.len(), t.elapsed() / 200);
    }
    /// HWND=…: minimizes a window and brings it back, and says its sizes.
    #[test]
    #[ignore]
    fn comes_back_in_its_size() {
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
        // As the app itself is.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }.unwrap();
        let h: isize = std::env::var("HWND").unwrap().parse().unwrap();
        let size = || {
            let mut r = RECT::default();
            unsafe { GetWindowRect(hwnd(h), &mut r) }.unwrap();
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        };
        let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
        for _ in 0..3 {
            let before = size();
            show(h, SW_MINIMIZE);
            wait(700);
            assert!(is_minimized(h));
            activate(h);
            let (t, mut seen) = (std::time::Instant::now(), vec![]);
            while t.elapsed().as_millis() < 1000 {
                let now = size();
                if !is_minimized(h) && seen.last().is_none_or(|(_, s)| *s != now) {
                    seen.push((t.elapsed().as_millis(), now));
                }
                wait(1);
            }
            println!("{before:?} came back {seen:?}");
            // In sight it has one size only.
            let all = every_monitor();
            let seen_at = |r: &(i32, i32, i32, i32)| {
                all.iter()
                    .any(|m| r.0 + 8 < m.2 && r.1 + 8 < m.3 && r.0 + r.2 > m.0 + 8 && r.1 + r.3 > m.1 + 8)
            };
            assert!(seen.iter().filter(|s| seen_at(&s.1)).all(|s| s.1 == before));
            assert_eq!(size(), before);
        }
    }
}
