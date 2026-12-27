// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Installs mac larp for the current user: `maclarp-setup.exe [--quiet] [--no-start] [--no-login] [--dir FOLDER]`.
#![windows_subsystem = "windows"]
use maclarp_setup::*;
use std::path::Path;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, w};

const VERSION: &str = env!("CARGO_PKG_VERSION");
static FILES: [(&str, &[u8]); 3] = [
    (APP, include_bytes!(env!("MACLARP_APP"))),
    (UNINSTALL, include_bytes!(env!("MACLARP_UNINSTALL"))),
    (LICENSES, include_bytes!(env!("MACLARP_LICENSES"))),
];

fn main() {
    finish(Args::read().and_then(install), quiet());
}

fn install(args: Args) -> Result<()> {
    if FILES.iter().any(|f| f.1.is_empty()) {
        return Err("This installer is empty. Build it with tools\\build-installer.ps1.".into());
    }
    let build = windows_build();
    if build < 22000 {
        return Err(format!("{NAME} needs Windows 11."));
    }
    let before = read(LISTED, w!("DisplayVersion"));
    let old = read(LISTED, w!("InstallLocation")).map(Into::into);
    let dir = match args.dir.or(old) {
        Some(d) => d,
        None => default_folder()?,
    };
    // An update keeps what was chosen.
    let mut login = !args.no_login && (before.is_none() || read(RUN, w!("mac larp")).is_some() || has_task());
    if !args.quiet {
        let (title, button) = match &before {
            None => (format!("Install {NAME} {VERSION}?"), "Install"),
            Some(v) if v == VERSION => (format!("Install {NAME} {VERSION} again?"), "Install"),
            Some(v) => (format!("Update {NAME} {v} to {VERSION}?"), "Update"),
        };
        let text = "A macOS-style menu bar, dock, Start menu, window switcher and search. The Windows taskbar is \
                    hidden while it runs and comes back when you quit it.\n\nIt is installed for you only and needs \
                    no administrator rights.";
        match ask(&title, text, button, &format!("Open {NAME} at login"), login) {
            Some(l) => login = l,
            None => return Ok(()),
        }
    }
    close_app(args.no_start.then_some(dir.as_path()))?;
    std::fs::create_dir_all(&dir).map_err(why("The folder can't be made"))?;
    for (name, data) in FILES {
        put(&dir.join(name), data)?;
    }
    let app = dir.join(APP);
    link(&app)?;
    list(&dir)?;
    // Its task stays if it starts this very program, and then the list would start it twice.
    let task = login && task_starts(&app);
    if !task {
        forget_task();
    }
    if login && !task {
        write(RUN, w!("mac larp"), &format!("\"{}\"", app.display()))?;
    } else {
        forget(RUN, w!("mac larp"));
    }
    if !args.no_start {
        // Through Explorer, so that it never gets administrator rights from here.
        std::process::Command::new("explorer.exe")
            .arg(&app)
            .spawn()
            .map_err(why("It is installed, but can't be opened"))?;
    }
    Ok(())
}

fn windows_build() -> u32 {
    use windows::Win32::System::Registry::*;
    let mut b = [0u16; 32];
    let mut n = size_of_val(&b) as u32;
    let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let name = w!("CurrentBuildNumber");
    let to = Some(b.as_mut_ptr() as _);
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ, None, to, Some(&mut n)) };
    // If it can't be read, that is no reason to refuse.
    let text = String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1).min(32)]);
    if r.is_ok() {
        text.parse().unwrap_or(u32::MAX)
    } else {
        u32::MAX
    }
}

/// Writes a file beside the old one and swaps them, so that there is always a whole one.
fn put(to: &Path, data: &[u8]) -> Result<()> {
    let part = to.with_extension("part");
    std::fs::write(&part, data).map_err(why("A file can't be written"))?;
    // Virus scanners may still be looking at the old one.
    let mut last = None;
    for _ in 0..30 {
        match std::fs::rename(&part, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&part);
    Err(format!("{} can't be replaced: {}", to.display(), last.unwrap()))
}

/// The entry in Windows' Start menu.
fn link(app: &Path) -> Result<()> {
    let to = shortcut()?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let make = || -> windows::core::Result<()> {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&HSTRING::from(app.as_os_str()))?;
            l.SetDescription(w!("macOS-style menu bar, dock, Start menu and search"))?;
            l.cast::<IPersistFile>()?.Save(&HSTRING::from(to.as_os_str()), true)
        };
        make().map_err(why("The shortcut can't be made"))
    }
}

/// The entry in Settings > Apps > Installed apps.
fn list(dir: &Path) -> Result<()> {
    let (app, remove) = (dir.join(APP), dir.join(UNINSTALL));
    let size: usize = FILES.iter().map(|f| f.1.len()).sum();
    write(LISTED, w!("DisplayName"), NAME)?;
    write(LISTED, w!("DisplayVersion"), VERSION)?;
    write(LISTED, w!("Publisher"), NAME)?;
    write(LISTED, w!("DisplayIcon"), &app.display().to_string())?;
    write(LISTED, w!("InstallLocation"), &dir.display().to_string())?;
    write(LISTED, w!("UninstallString"), &format!("\"{}\"", remove.display()))?;
    write(
        LISTED,
        w!("QuietUninstallString"),
        &format!("\"{}\" --quiet", remove.display()),
    )?;
    write_number(LISTED, w!("EstimatedSize"), (size / 1024) as u32)?;
    write_number(LISTED, w!("NoModify"), 1)?;
    write_number(LISTED, w!("NoRepair"), 1)
}
