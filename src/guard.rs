// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Keeps those parts of Windows away that ours take the place of. Explorer brings them back whenever it feels like it,
//! so somebody has to look a few times a second. Explorer also takes its time to answer now and then, which is why that
//! isn't the thread that draws.
use crate::win;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::*};
use std::sync::{Mutex, Once, TryLockError};
use std::time::{Duration, Instant};

pub const TASKBAR: u32 = 1;
pub const START: u32 = 2;
pub const QUICK: u32 = 4;
pub const CENTER: u32 = 8;
pub const SHADOW: u32 = 16;
pub const SNAP: u32 = 32;

/// What is to stay away.
static AWAY: AtomicU32 = AtomicU32::new(0);
static OVER: AtomicBool = AtomicBool::new(false);
/// Held while it looks.
static BUSY: Mutex<()> = Mutex::new(());
/// The window of Windows' taskbar, as it was last seen.
static SHELL: AtomicIsize = AtomicIsize::new(0);

/// Says what is to stay away from now on. Whoever wants something back calls this first and then gives it back.
pub fn keep(what: u32) {
    if win::AWAY != 0 {
        return;
    }
    static ONCE: Once = Once::new();
    let before = AWAY.swap(what, AcqRel);
    ONCE.call_once(|| {
        crate::worker::lasting("guard", run);
    });
    if before & !what != 0 {
        settle();
    }
}
/// These are wanted back.
pub fn let_go(what: u32) {
    if AWAY.fetch_and(!what, AcqRel) & what != 0 {
        settle();
    }
}
/// All of it is wanted back for good: Windows signs out.
pub fn stop() {
    OVER.store(true, Release);
    settle();
}
/// Waits for a look that is under way, which may still hide what was wanted a moment ago. When Explorer hangs, nobody
/// can give anything back anyway.
pub fn settle() {
    let from = Instant::now();
    while matches!(BUSY.try_lock(), Err(TryLockError::WouldBlock)) && from.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(Duration::from_millis(1));
    }
}
/// Windows' taskbar; 0 while there is none. Another one than before means that Explorer was started anew.
pub fn shell() -> isize {
    SHELL.load(Acquire)
}

fn run() {
    loop {
        {
            let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
            if OVER.load(Acquire) {
                return;
            }
            let _t = crate::clock::timed("Windows' own parts");
            look(AWAY.load(Acquire));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
fn look(what: u32) {
    let on = |w| what & w != 0;
    SHELL.store(win::taskbar().map_or(0, |h| h.0 as isize), Release);
    if on(TASKBAR) {
        win::hide_taskbar(false);
    }
    if on(START) {
        win::hide_start(true);
    }
    win::hide_search();
    if on(QUICK) {
        win::hide_quick();
    }
    if on(CENTER) {
        win::hide_center(true);
    }
    win::keep_shadow_off(on(SHADOW));
    win::keep_snap_off(on(SNAP));
}
