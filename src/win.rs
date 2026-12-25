//! Everything that talks to Windows: windows, apps, icons, app bars, status, input.
use egui::ColorImage;
use std::ffi::c_void;
use std::path::Path;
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
            if id.starts_with("http") || name.to_lowercase().contains("uninstall") {
                continue;
            }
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
    open(&shell_path(id));
}

/// Opens a file, folder or URI without blocking the UI.
pub fn open(target: &str) {
    if only_says(format_args!("open {target}")) {
        return;
    }
    let target = target.to_string();
    std::thread::spawn(move || unsafe {
        com_init();
        let r = ShellExecuteW(
            None,
            PCWSTR::null(),
            &HSTRING::from(target.as_str()),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if r.0 as usize <= 32 {
            eprintln!("could not open {target}");
        }
        // The shell may still be handing the launch over on this apartment.
        std::thread::sleep(std::time::Duration::from_secs(2));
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
pub fn app_icon(id: &str) -> Option<ColorImage> {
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

fn text(h: HWND) -> String {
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
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TOOLWINDOW) || (ex.contains(WS_EX_NOACTIVATE) && !ex.contains(WS_EX_APPWINDOW)) {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) && !ex.contains(WS_EX_APPWINDOW) {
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
/// Every running program of that name.
fn pids_of(name: &str) -> Vec<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut v = vec![];
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return v;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(all, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(260);
            if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(name) {
                v.push(e.th32ProcessID);
            }
            more = Process32NextW(all, &mut e).is_ok();
        }
        let _ = CloseHandle(all);
    }
    v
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

pub fn list_windows(apps: &[App], known: &mut std::collections::HashMap<isize, App>) -> Vec<Win> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<isize>)).push(h.0 as isize) };
        true.into()
    }
    let mut all: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    let me = std::process::id();
    let mut out: Vec<Win> = all
        .into_iter()
        .filter(|&h| is_app_window(hwnd(h)))
        .filter(|&h| {
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd(h), Some(&mut pid));
            }
            pid != me
        })
        .enumerate()
        .map(|(z, h)| {
            let app = known.entry(h).or_insert_with(|| {
                let (id, exe) = window_ids(hwnd(h));
                resolve(id.as_deref(), &exe, apps)
            });
            Win {
                hwnd: h,
                title: text(hwnd(h)),
                app: app.id.clone(),
                name: app.name.clone(),
                z,
                frame: frame(h),
            }
        })
        .collect();
    known.retain(|h, _| out.iter().any(|w| w.hwnd == *h));
    // EnumWindows is in z-order, which changes with every click; the dock wants a stable order.
    out.sort_by_key(|w| w.hwnd);
    out
}

/// Rings whenever a window opens, closes, moves or comes to the front. Never returns.
pub fn window_changes(ring: std::sync::mpsc::SyncSender<()>) {
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    thread_local! { static RING: std::cell::RefCell<Option<std::sync::mpsc::SyncSender<()>>> = const { std::cell::RefCell::new(None) }; }
    unsafe extern "system" fn heard(_: HWINEVENTHOOK, event: u32, h: HWND, object: i32, child: i32, _: u32, _: u32) {
        // Only whole windows: not carets, the pointer or things inside a window.
        if object != 0 || child != 0 || unsafe { GetAncestor(h, GA_ROOT) } != h {
            return;
        }
        if event == EVENT_SYSTEM_MINIMIZESTART {
            crate::stage::heard(h.0 as isize);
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
        if h.is_invalid()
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
        if caption && IsZoomed(h).as_bool() {
            return false;
        }
        let mut r = RECT::default();
        GetWindowRect(h, &mut r).is_ok() && r.left <= m.0 && r.top <= m.1 && r.right >= m.2 && r.bottom >= m.3
    }
}

/// Quits the programs of these windows. Closing Steam's window would leave it running, so that one gets the Exit of its tray menu.
pub fn quit(windows: &[isize]) {
    if only_says(format_args!("quit {windows:?}")) {
        return;
    }
    let mut told = false;
    for &h in windows {
        match steam(&program(owner(h)).1) {
            Some(_) if told => {}
            Some(exe) => {
                told = true;
                if let Err(e) = std::process::Command::new(&exe).arg("-shutdown").spawn() {
                    crate::config::log(&format!("couldn't quit Steam: {e}"));
                    close(h);
                }
            }
            None => close(h),
        }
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
    unsafe {
        let h = hwnd(h);
        if IsIconic(h).as_bool() && !come_back(h) {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() {
            SwitchToThisWindow(h, true);
        }
    }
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
    // All of Steam, itself first: it would start its helpers again.
    if let Some(&(h, _)) = all.iter().find(|a| steam(&program(a.1).1).is_some()) {
        all.splice(
            0..0,
            ["steam.exe", "steamwebhelper.exe"]
                .iter()
                .flat_map(|n| pids_of(n))
                .map(|p| (h, p))
                .collect::<Vec<_>>(),
        );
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

/// Runs an entry of a window's own menu.
pub fn command(h: isize, msg: u32, w: usize, l: isize) {
    if only_says(format_args!("run entry {w} of a menu")) {
        return;
    }
    unsafe {
        let _ = PostMessageW(
            Some(hwnd(h)),
            msg,
            windows::Win32::Foundation::WPARAM(w),
            windows::Win32::Foundation::LPARAM(l),
        );
    }
}

/// Presses a shortcut in whatever app has the keyboard.
pub fn send_keys(keys: &[u16]) {
    if only_says(format_args!("press {keys:X?}")) {
        return;
    }
    let down = keys.iter().map(|&k| (k, true));
    let up = keys.iter().rev().map(|&k| (k, false));
    press(&down.chain(up).collect::<Vec<_>>());
}
/// Keys going down (true) and up, with nothing in between.
pub fn press(keys: &[(u16, bool)]) {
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
            out.insert(
                text(&s.viewGdiDeviceName),
                (text(&t.monitorFriendlyDeviceName), text(&t.monitorDevicePath)),
            );
        }
    }
    out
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
            let Ok(id) = d.GetMonitorDevicePathAt(i) else { continue };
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
/// Gives the keyboard to one of our own windows.
pub fn take_keyboard(h: isize) {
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
    // Windows keeps this one for itself (the keyboard language), so it is caught before Windows sees it.
    if k == WinSpace {
        return catch_win_space();
    }
    let m = match k {
        WinSpace => MOD_WIN,
        AltSpace => MOD_ALT,
        CtrlSpace => MOD_CONTROL,
        CtrlAltSpace => MOD_CONTROL | MOD_ALT,
        WinAltSpace => MOD_WIN | MOD_ALT,
    };
    unsafe { RegisterHotKey(None, 1, m | MOD_NOREPEAT, VK_SPACE.0 as u32) }.is_ok()
}
/// A key no keyboard has. Win + this stands in for Win + Space: a real shortcut may bring its window to the front,
/// and it keeps the Start menu from opening when Win is let go.
const STAND_IN: u16 = 0xE8;
thread_local! { static HOOK: std::cell::Cell<Option<HHOOK>> = const { std::cell::Cell::new(None) }; static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[derive(PartialEq, Debug)]
enum Space {
    Pass,
    Swallow,
    Open,
}
/// What happens to a press or release of Space; `held` is a press that was caught and is still down.
fn space_key(down: bool, win: bool, others: bool, held: &mut bool) -> Space {
    if *held {
        *held = down;
        return Space::Swallow;
    }
    if down && win && !others {
        *held = true;
        return Space::Open;
    }
    Space::Pass
}
unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode == VK_SPACE.0 as u32 {
            let on = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
            let mut held = HELD.get();
            let what = space_key(
                matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN),
                on(VK_LWIN) || on(VK_RWIN),
                on(VK_CONTROL) || on(VK_MENU) || on(VK_SHIFT),
                &mut held,
            );
            HELD.set(held);
            if what == Space::Open {
                send_keys(&[STAND_IN]);
            }
            if what != Space::Pass {
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}
fn catch_win_space() -> bool {
    unsafe {
        if RegisterHotKey(None, 1, MOD_WIN | MOD_NOREPEAT, STAND_IN as u32).is_err() {
            return false;
        }
        // Every key waits for this thread, so it must not wait behind busy programs.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        match SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) {
            Ok(h) => {
                HOOK.set(Some(h));
                true
            }
            Err(_) => {
                let _ = UnregisterHotKey(None, 1);
                false
            }
        }
    }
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
        if let Some(h) = HOOK.take() {
            let _ = UnhookWindowsHookEx(h);
        }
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
                let what = ARROWS.with_borrow_mut(|a| {
                    a.look(
                        k,
                        matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN),
                        lone,
                        plain_window,
                        is_minimized,
                    )
                });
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
#[cfg(test)]
mod win_space {
    use super::*;
    /// Windows lets the program have the keys, and gets them back afterwards. Presses nothing.
    #[test]
    #[ignore = "takes Win + Space for a moment"]
    fn windows_gives_it() {
        for _ in 0..2 {
            assert!(catch_win_space());
            end_thread(thread());
            wait_hotkey(|| true);
            assert!(HOOK.get().is_none());
        }
    }
    #[test]
    fn only_win_and_space_alone_opens() {
        let mut held = false;
        assert_eq!(space_key(true, false, false, &mut held), Space::Pass);
        assert_eq!(space_key(false, false, false, &mut held), Space::Pass);
        assert_eq!(space_key(true, true, true, &mut held), Space::Pass);
        assert_eq!(space_key(true, true, false, &mut held), Space::Open);
        // Held down, also after Win is let go: opens once and types nothing.
        assert_eq!(space_key(true, true, false, &mut held), Space::Swallow);
        assert_eq!(space_key(true, false, false, &mut held), Space::Swallow);
        assert_eq!(space_key(false, false, false, &mut held), Space::Swallow);
        assert_eq!(space_key(true, false, false, &mut held), Space::Pass);
        assert_eq!(space_key(true, true, false, &mut held), Space::Open);
    }
}
/// Desktop, Documents and so on, wherever they are.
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
        SetWindowLongPtrW(hwnd(h), GWL_EXSTYLE, ex.0 as isize);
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
    // On its way to a monitor of another scale a window is made another size; the second time it is there already.
    for _ in 0..2 {
        let mut r = RECT::default();
        unsafe {
            let _ = SetWindowPos(
                hwnd(h),
                Some(HWND_TOPMOST),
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
pub fn set_visible(h: isize, on: bool) {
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

/// Reserves `size` px at the top or bottom so maximized windows stay clear; returns the strip.
pub fn reserve(h: isize, top: bool, size: i32, registered: &mut bool) -> RECT {
    if AWAY != 0 {
        let mut r = screen();
        if top {
            r.bottom = r.top + size
        } else {
            r.top = r.bottom - size
        }
        return r;
    }
    unsafe {
        let mut d = bar_data(h);
        if !*registered {
            *registered = SHAppBarMessage(ABM_NEW, &mut d) != 0;
        }
        d.uEdge = if top { ABE_TOP } else { ABE_BOTTOM };
        d.rc = screen();
        if top {
            d.rc.bottom = d.rc.top + size
        } else {
            d.rc.top = d.rc.bottom - size
        }
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        if top {
            d.rc.bottom = d.rc.top + size
        } else {
            d.rc.top = d.rc.bottom - size
        }
        SHAppBarMessage(ABM_SETPOS, &mut d);
        d.rc
    }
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

/// Windows' accent colour, dark enough to be seen on white.
pub fn accent() -> egui::Color32 {
    let (mut c, mut n) = (0u32, 4u32);
    let ok = unsafe {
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
    .is_ok();
    if !ok {
        return egui::Color32::from_rgb(0, 120, 212);
    }
    let [r, g, b, _] = c.to_le_bytes();
    on_white(r, g, b)
}
/// The accent colour the way Windows' own controls show it: light on dark, dark on light.
pub fn accent_on(dark: bool) -> egui::Color32 {
    let (mut c, mut n) = (0u32, 4u32);
    let ok = unsafe {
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
    .is_ok();
    let [r, g, b, _] = if ok { c.to_le_bytes() } else { [0, 120, 212, 255] };
    if !dark {
        return on_white(r, g, b);
    }
    let light = (r as f32 * 0.3 + g as f32 * 0.59 + b as f32 * 0.11) / 255.0;
    let k = ((0.62 - light) / (1.0 - light).max(0.01)).clamp(0.0, 1.0);
    let up = |c: u8| (c as f32 + (255.0 - c as f32) * k) as u8;
    egui::Color32::from_rgb(up(r), up(g), up(b))
}
fn on_white(r: u8, g: u8, b: u8) -> egui::Color32 {
    let light = (r as f32 * 0.3 + g as f32 * 0.59 + b as f32 * 0.11) / 255.0;
    let k = (0.55 / light.max(0.01)).min(1.0);
    egui::Color32::from_rgb((r as f32 * k) as u8, (g as f32 * k) as u8, (b as f32 * k) as u8)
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
/// Whether this is the window of Windows' own Start menu.
pub fn is_start(h: HWND) -> bool {
    class(h) == "Windows.UI.Core.CoreWindow"
        && program_of(h.0 as isize)
            .to_lowercase()
            .ends_with("\\startmenuexperiencehost.exe")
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
pub fn restore_taskbar(was_auto: bool) {
    for h in taskbars() {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
    taskbar_state(was_auto);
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
fn picture(w: i32, h: i32, draw: impl FnOnce(HDC) -> bool) -> Option<Vec<u8>> {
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

/// Draws a window into `out`, a picture of the screen from `x`, `y`, whatever else covers it.
pub fn paint_window(window: isize, out: &mut [u8], (x, y, w, h): (i32, i32, i32, i32)) -> bool {
    let win = hwnd(window);
    let mut r = RECT::default();
    if unsafe { GetWindowRect(win, &mut r) }.is_err() {
        return false;
    }
    (r.left, r.right) = (r.left - AWAY, r.right - AWAY);
    let seen = frame(window).unwrap_or((r.left, r.top, r.right, r.bottom));
    let (l, t, right, b) = (seen.0.max(x), seen.1.max(y), seen.2.min(x + w), seen.3.min(y + h));
    if l >= right || t >= b {
        return false;
    }
    // 2: as composed by Windows, which also works for programs that draw with the GPU.
    let wide = r.right - r.left;
    let Some(px) = picture(wide, r.bottom - r.top, |dc| unsafe {
        PrintWindow(win, dc, PRINT_WINDOW_FLAGS(2)).as_bool()
    }) else {
        return false;
    };
    let n = (right - l) as usize * 4;
    let rows = || {
        (t..b).map(|j| {
            (
                (((j - r.top) * wide + l - r.left) * 4) as usize,
                (((j - y) * w + l - x) * 4) as usize,
            )
        })
    };
    // Windows that refuse to be copied come out black.
    if rows().all(|(from, _)| px[from..from + n].iter().all(|&c| c == 0)) {
        return false;
    }
    for (from, to) in rows() {
        out[to..to + n].copy_from_slice(&px[from..from + n]);
    }
    true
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

// ------------------------------------------------------------------ registry and status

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
pub fn starts_at_login() -> bool {
    reg_string(RUN, w!("mac larp")).is_some()
}
/// Login items from when the app had another name would start a file that is gone.
pub fn rename_login_item() {
    for old in [w!("GlassDock"), w!("wacslop")] {
        if reg_string(RUN, old).is_some() {
            unsafe {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, old);
            }
            set_start_at_login(true);
        }
    }
}
pub fn set_start_at_login(on: bool) {
    if only_says(format_args!("open at login: {on}")) {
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
pub fn complain(owner: isize, text: &str) {
    unsafe {
        MessageBoxW(Some(hwnd(owner)), &HSTRING::from(text), w!("mac larp"), MB_ICONWARNING);
    }
}

/// Windows shows its own "are you sure" for both of these.
pub fn empty_trash() {
    if only_says(format_args!("empty the bin")) {
        return;
    }
    std::thread::spawn(|| unsafe {
        com_init();
        let _ = SHEmptyRecycleBinW(None, None, 0);
    });
}
pub fn shutdown_dialog() {
    if only_says(format_args!("shut down")) {
        return;
    }
    std::thread::spawn(|| unsafe {
        com_init();
        if let Ok(s) = CoCreateInstance::<_, IShellDispatch>(&Shell, None, CLSCTX_ALL) {
            let _ = s.ShutdownWindows();
        }
    });
}
/// Asks first. Programs with unsaved work can still stop it.
pub fn restart() {
    if only_says(format_args!("restart")) {
        return;
    }
    std::thread::spawn(|| unsafe {
        let text = w!("Do you want to restart your computer now?");
        let how = MB_OKCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND;
        if MessageBoxW(None, text, w!("Restart"), how) == IDOK {
            use std::os::windows::process::CommandExt;
            let root = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
            let r = std::process::Command::new(format!("{root}\\System32\\shutdown.exe"))
                .args(["/r", "/t", "0"])
                // Without a console window.
                .creation_flags(0x0800_0000)
                .spawn();
            if let Err(e) = r {
                crate::config::log(&format!("restart: {e}"));
            }
        }
    });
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

/// First instance gets a handle that fires when someone starts the app again.
pub fn single_instance() -> Option<isize> {
    unsafe {
        let name = if AWAY == 0 {
            w!("Local\\maclarp.OpenSettings")
        } else {
            w!("Local\\maclarp.Test")
        };
        let e = CreateEventW(None, false, false, name).ok()?;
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
    /// Starts Character Map and ends it again; only that one.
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
