// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Running with administrator rights, for those who want it: only then does Windows let us see the keys that are
//! pressed while a program run as administrator is in front. Windows asks the user at every start. Nothing starts with
//! these rights unasked, because any program could put another file in place of ours, which is in the user's folder.
use crate::{config, login, notes::Note, win};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Tells a copy to wait until the one with this number has ended.
const AFTER: &str = "--after";
static WAITING: AtomicBool = AtomicBool::new(false);
static REFUSED: AtomicBool = AtomicBool::new(false);
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Windows is asking for permission.
pub fn waiting() -> bool {
    WAITING.load(Relaxed)
}
/// The answer was no; told once.
pub fn refused() -> bool {
    REFUSED.swap(false, Relaxed)
}
/// Another copy has started and waits for this one to end.
pub fn leaving() -> bool {
    LEAVING.load(Relaxed)
}
/// What the next copy is started with.
fn args(at_login: bool) -> String {
    let login = if at_login {
        format!("{} ", login::ARG)
    } else {
        String::new()
    };
    format!("{login}{AFTER} {}", std::process::id())
}
fn waits_for(args: &[String]) -> Option<u32> {
    let i = args.iter().position(|a| a == AFTER)?;
    args.get(i + 1)?.parse().ok()
}
/// The number of our own notification, which Windows doesn't know. The ones right around it belong to other cards.
pub const NOTE: u32 = u32::MAX - 7;
/// What to say about an app that is in front with more rights than we have: Windows keeps its keys from us.
pub fn note(id: &str, name: &str) -> Note {
    Note {
        id: NOTE,
        app: id.into(),
        name: "mac larp".into(),
        title: format!("{name} runs as administrator"),
        body: "Some shortcuts can't work while it is in front. Click to choose whether mac larp may run as administrator too."
            .into(),
        at: chrono::Local::now(),
    }
}
/// The same for a shortcut out of one of the user's own menus, which has just gone nowhere.
pub fn note_keys(id: &str, name: &str) -> Note {
    Note {
        title: "That shortcut can't reach this app".into(),
        body: format!("{name} runs as administrator, and mac larp doesn't. Click to choose whether it may."),
        ..note(id, name)
    }
}
/// Whether that is still to be said about an app.
pub fn untold(cfg: &config::Config, id: &str, window: isize) -> bool {
    !cfg.admin && cfg.notes.popups && !cfg.told.iter().any(|t| t == id) && win::can_be_admin() && win::above_us(window)
}
/// First of all at a start. True if a copy with administrator rights takes over.
pub fn takes_over(args: &[String]) -> bool {
    if win::AWAY != 0 {
        return false;
    }
    if let Some(pid) = waits_for(args) {
        win::wait_for(pid);
        return false;
    }
    // Started once more, it only opens the settings of the one that runs.
    if win::is_admin() || !win::can_be_admin() || win::runs_already() || !config::Config::load().admin {
        return false;
    }
    let yes = win::start_as_admin(&self::args(args.iter().any(|a| a == login::ARG)));
    if !yes {
        config::log("no permission to run as administrator, so it runs without");
    }
    yes
}
/// Switched by hand: another copy takes over, with the rights or without them.
pub fn set(on: bool) {
    if win::AWAY != 0 {
        return println!("would run as administrator: {on}");
    }
    if on == win::is_admin() || WAITING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let started = if on {
            win::start_as_admin(&args(false))
        } else {
            let exe = std::env::current_exe().unwrap_or_default();
            win::open_as_user(&exe.to_string_lossy(), &args(false), "").is_ok()
        };
        LEAVING.store(started, Relaxed);
        REFUSED.store(on && !started, Relaxed);
        WAITING.store(false, Relaxed);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_next_copy_waits_for_this_one() {
        for at_login in [false, true] {
            let all: Vec<String> = format!("maclarp.exe {}", args(at_login))
                .split(' ')
                .map(String::from)
                .collect();
            assert_eq!(waits_for(&all), Some(std::process::id()));
            assert_eq!(all[1] == login::ARG, at_login);
        }
        for none in [vec![], vec![AFTER.to_string()], vec![AFTER.into(), "x".into()]] {
            assert_eq!(waits_for(&none), None);
        }
    }
}
