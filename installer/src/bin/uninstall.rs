// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Removes mac larp: `uninstall.exe [--quiet]`. Settings stay unless their box is ticked.
#![windows_subsystem = "windows"]
use maclarp_setup::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
use windows::core::w;

fn main() {
    // Windows can't delete a running program, so a copy in the temporary folder does the work.
    if let Some(dir) = std::env::var_os("MACLARP_REMOVE") {
        return finish(remove(Path::new(&dir)), std::env::var_os("MACLARP_QUIET").is_some());
    }
    finish(Args::read().and_then(start), quiet());
}

fn start(args: Args) -> Result<()> {
    let me = std::env::current_exe().map_err(why("The folder is unknown"))?;
    let dir = me.parent().ok_or("The folder is unknown")?;
    if !dir.join(APP).exists() {
        return Err(format!("{NAME} isn't in this folder."));
    }
    let mut settings_too = false;
    if !args.quiet {
        let text = "The Windows taskbar and Windows' own notifications come back.";
        match ask(
            &format!("Remove {NAME}?"),
            text,
            "Remove",
            "Also delete my settings",
            false,
        ) {
            Some(t) => settings_too = t,
            None => return Ok(()),
        }
    }
    close_app(Some(dir))?;
    // Quitting gives Windows back what we changed. If it wasn't running it may have ended without doing so, and the notes
    // of what was there before are among its settings.
    give_back(&dir.join(APP));
    if settings_too {
        let s = settings()?;
        if s.exists() {
            std::fs::remove_dir_all(s).map_err(why("The settings can't be deleted"))?;
        }
    }
    let copy = std::env::temp_dir().join(format!("maclarp-uninstall-{}.exe", std::process::id()));
    std::fs::copy(&me, &copy).map_err(why("The uninstaller can't be copied"))?;
    let mut c = Command::new(copy);
    c.env("MACLARP_REMOVE", dir).current_dir(std::env::temp_dir());
    if args.quiet {
        c.env("MACLARP_QUIET", "1");
    }
    c.spawn().map_err(why("The uninstaller can't be started"))?;
    Ok(())
}

/// Has the app put everything in Windows back, for at most ten seconds.
fn give_back(app: &Path) {
    let Ok(mut c) = Command::new(app).arg("--restore").spawn() else {
        return;
    };
    for _ in 0..100 {
        if !matches!(c.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = c.kill();
}

/// Takes away only what the installer put there: the folder may hold other things.
fn remove(dir: &Path) -> Result<()> {
    for name in [APP, LICENSES, UNINSTALL] {
        let f = dir.join(name);
        // The program that started this one may not have ended yet.
        for _ in 0..50 {
            if !f.exists() || std::fs::remove_file(&f).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if f.exists() {
            return Err(format!("{} can't be deleted. Try again in a moment.", f.display()));
        }
    }
    let _ = std::fs::remove_dir(dir);
    // Entries of another copy are not ours to delete.
    let listed = read(LISTED, w!("InstallLocation")).map(PathBuf::from);
    if listed.is_none_or(|l| l == dir) {
        if let Ok(s) = shortcut() {
            let _ = std::fs::remove_file(s);
        }
        forget(RUN, w!("mac larp"));
        forget_task();
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, LISTED);
        }
    }
    Ok(())
}
