// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What installing and removing have in common: where things are, and closing the running app.
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, HSTRING, PCWSTR, PWSTR, w};

pub const NAME: &str = "mac larp";
pub const APP: &str = "maclarp.exe";
pub const UNINSTALL: &str = "uninstall.exe";
pub const LICENSES: &str = "LICENSES.txt";
/// What the app was called before; it can't run next to the new one.
const OLD_APP: &str = "wacslop.exe";
/// Where Windows lists installed programs, for this user only.
pub const LISTED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MacLarp");
/// The task that starts it at login, which the app makes itself (see its `login.rs`).
fn task_name() -> String {
    format!("mac larp ({})", std::env::var("USERNAME").unwrap_or_default())
}
fn task(what: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe")
        .args(what)
        .args(["/tn", &task_name()])
        // No window.
        .creation_flags(0x0800_0000)
        .output()
        .is_ok_and(|o| o.status.success())
}
pub fn has_task() -> bool {
    task(&["/query"])
}
/// Whether the task starts this program, so that an update can leave it: making one takes administrator rights.
pub fn task_starts(app: &Path) -> bool {
    use windows::Win32::System::{Com::*, TaskScheduler::*, Variant::VARIANT};
    use windows::core::BSTR;
    let none = VARIANT::default();
    let xml = || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        s.Connect(&none, &none, &none, &none)?;
        s.GetFolder(&BSTR::from("\\"))?.GetTask(&BSTR::from(task_name()))?.Xml()
    };
    xml().is_ok_and(|x| starts(&x.to_string(), app))
}
fn starts(xml: &str, app: &Path) -> bool {
    let app = app.to_string_lossy().replace('&', "&amp;");
    xml.to_lowercase()
        .contains(&format!("<command>{app}</command>").to_lowercase())
}
pub fn forget_task() {
    if has_task() {
        task(&["/delete", "/f"]);
    }
}
pub const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub type Result<T> = std::result::Result<T, String>;

/// Says what went wrong with something, for the user.
pub fn why<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

fn folder(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(why("A folder of Windows is missing"))?;
        let path = OsString::from_wide(p.as_wide());
        CoTaskMemFree(Some(p.0 as _));
        Ok(path.into())
    }
}
pub fn default_folder() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_LocalAppData)?.join("Programs").join(NAME))
}
pub fn shortcut() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_Programs)?.join(format!("{NAME}.lnk")))
}
pub fn settings() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_Profile)?.join(".maclarp"))
}

pub fn read(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut b = [0u16; 1024];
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
pub fn write(key: PCWSTR, name: PCWSTR, text: &str) -> Result<()> {
    let v: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let size = (v.len() * 2) as u32;
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(v.as_ptr() as _), size) }
        .ok()
        .map_err(why("The registry can't be written"))
}
pub fn write_number(key: PCWSTR, name: PCWSTR, n: u32) -> Result<()> {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&n as *const _ as _), 4) }
        .ok()
        .map_err(why("The registry can't be written"))
}
pub fn forget(key: PCWSTR, name: PCWSTR) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name);
    }
}

fn file_of(pid: u32) -> Option<PathBuf> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        ok.then(|| OsString::from_wide(&b[..n as usize]).into())
    }
}
/// The app's processes in this session; with `only`, those started from that folder.
fn running(only: Option<&Path>) -> Vec<u32> {
    let mut v = vec![];
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return v;
        };
        let session = |pid| {
            let mut s = u32::MAX;
            ProcessIdToSessionId(pid, &mut s).ok().map(|_| s)
        };
        let here = session(std::process::id());
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(all, &mut e).is_ok();
        while more {
            let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&e.szExeFile[..end]).to_lowercase();
            let pid = e.th32ProcessID;
            let from = || file_of(pid).and_then(|f| f.parent().map(Path::to_path_buf));
            if [APP, OLD_APP].contains(&name.as_str())
                && session(pid) == here
                && only.is_none_or(|o| from().is_some_and(|f| same(&f, o)))
            {
                v.push(pid);
            }
            more = Process32NextW(all, &mut e).is_ok();
        }
        let _ = CloseHandle(all);
    }
    v
}
/// Whether two paths are the same folder.
pub fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Asks the app to quit and waits for it: only then does it bring the taskbar and Windows' popups back itself.
pub fn close_app(only: Option<&Path>) -> Result<()> {
    unsafe extern "system" fn ask(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if (*(l.0 as *const Vec<u32>)).contains(&pid) {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    let start = Instant::now();
    let mut asked: Option<Instant> = None;
    loop {
        let pids = running(only);
        if pids.is_empty() {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(20) {
            return Err(format!(
                "{NAME} is still running. Quit it from its menu, then try again."
            ));
        }
        // Its settings window may take the first request for itself.
        if asked.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            asked = Some(Instant::now());
            unsafe {
                let _ = EnumWindows(Some(ask), LPARAM(&pids as *const _ as isize));
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A question with a box to tick. None if it was cancelled, else whether the box is ticked.
pub fn ask(title: &str, text: &str, button: &str, tick: &str, ticked: bool) -> Option<bool> {
    let [name, title, text, button, tick] = [NAME, title, text, button, tick].map(HSTRING::from);
    let buttons = [TASKDIALOG_BUTTON {
        nButtonID: 100,
        pszButtonText: PCWSTR(button.as_ptr()),
    }];
    let mut flags = TDF_ALLOW_DIALOG_CANCELLATION;
    if ticked {
        flags |= TDF_VERIFICATION_FLAG_CHECKED;
    }
    unsafe {
        let me = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let c = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hInstance: me.into(),
            dwFlags: flags,
            dwCommonButtons: TDCBF_CANCEL_BUTTON,
            pszWindowTitle: PCWSTR(name.as_ptr()),
            Anonymous1: TASKDIALOGCONFIG_0 {
                // The icon of this program itself.
                pszMainIcon: PCWSTR(std::ptr::without_provenance(1)),
            },
            pszMainInstruction: PCWSTR(title.as_ptr()),
            pszContent: PCWSTR(text.as_ptr()),
            cButtons: 1,
            pButtons: buttons.as_ptr(),
            nDefaultButton: 100,
            pszVerificationText: PCWSTR(tick.as_ptr()),
            ..Default::default()
        };
        let (mut chosen, mut on) = (0, BOOL(0));
        TaskDialogIndirect(&c, Some(&mut chosen), None, Some(&mut on)).ok()?;
        (chosen == 100).then(|| on.as_bool())
    }
}

/// The end of either program: says what went wrong, unless nobody is to be bothered.
pub fn finish(r: Result<()>, quiet: bool) {
    let Err(e) = r else { return };
    eprintln!("{e}");
    if !quiet {
        unsafe {
            MessageBoxW(None, &HSTRING::from(e), &HSTRING::from(NAME), MB_ICONWARNING);
        }
    }
    std::process::exit(1);
}

/// Whether nobody is to be bothered, even if the other options are wrong.
pub fn quiet() -> bool {
    std::env::args_os().any(|a| a == "--quiet")
}

/// What was asked for on the command line.
#[derive(Default)]
pub struct Args {
    /// `--quiet`: asks and shows nothing.
    pub quiet: bool,
    /// `--no-start`: doesn't open the app afterwards, and leaves one running from elsewhere alone.
    pub no_start: bool,
    /// `--no-login`: doesn't have it opened at login.
    pub no_login: bool,
    /// `--dir FOLDER`
    pub dir: Option<PathBuf>,
}
impl Args {
    pub fn read() -> Result<Self> {
        let mut a = Self::default();
        let mut v = std::env::args_os().skip(1);
        while let Some(x) = v.next() {
            match x.to_str() {
                Some("--quiet") => a.quiet = true,
                Some("--no-start") => a.no_start = true,
                Some("--no-login") => a.no_login = true,
                Some("--dir") => {
                    let d = v.next().map(PathBuf::from).filter(|d| d.is_absolute());
                    a.dir = Some(d.ok_or("--dir needs a full path")?);
                }
                _ => return Err(format!("Unknown option: {}", x.to_string_lossy())),
            }
        }
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_task_for_another_program_is_not_kept() {
        let xml = r"<Exec><Command>C:\Tom &amp; Co\maclarp.exe</Command><Arguments>--login</Arguments></Exec>";
        assert!(starts(xml, Path::new(r"c:\tom & co\MacLarp.exe")));
        assert!(!starts(xml, Path::new(r"C:\maclarp.exe")));
    }
}
