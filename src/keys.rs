//! The Windows key and Alt + Tab, caught before Windows sees them, for our own Start menu and window switcher.
use crate::win;
use crate::worker::Event;
use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use winit::event_loop::EventLoopProxy;

/// What the window switcher is told to do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Switch {
    /// So many windows on.
    Step(isize),
    /// So many rows down.
    Row(isize),
    /// To the chosen window.
    Go,
    Cancel,
    /// Closes the chosen window.
    Close,
}

#[derive(PartialEq, Debug)]
enum Out {
    Pass,
    Swallow,
    /// The Windows key was let go, and nothing else was pressed meanwhile.
    Start,
    /// Ctrl + Esc, the other way to Windows' Start menu.
    CtrlEsc,
    Switch(Switch),
}

/// What is held down besides the key itself, and which parts are in use.
#[derive(Clone, Copy, Default)]
struct With {
    alt: bool,
    ctrl: bool,
    shift: bool,
    win: bool,
    /// The key itself was down already.
    again: bool,
    start: bool,
    switch: bool,
}

#[derive(Default)]
struct Keys {
    /// The Windows key is down, and whether it still is alone.
    alone: Option<bool>,
    switching: bool,
    /// Keys whose press Windows never saw, so it must not see them let go either.
    eaten: Vec<u16>,
}

fn is_alt(k: u16) -> bool {
    [VK_MENU.0, VK_LMENU.0, VK_RMENU.0].contains(&k)
}
fn is_win(k: u16) -> bool {
    [VK_LWIN.0, VK_RWIN.0].contains(&k)
}

impl Keys {
    fn look(&mut self, k: u16, down: bool, w: With) -> Out {
        if !down && let Some(i) = self.eaten.iter().position(|e| *e == k) {
            self.eaten.swap_remove(i);
            return Out::Swallow;
        }
        // Alt may be let go where we can't see it, such as on the lock screen.
        if self.switching && !w.alt && !is_alt(k) {
            self.switching = false;
        }
        if is_win(k) {
            if !down {
                return if self.alone.take() == Some(true) {
                    Out::Start
                } else {
                    Out::Pass
                };
            }
            if !w.again || self.alone.is_none() {
                self.alone = Some(w.start && !(w.alt || w.ctrl || w.shift || w.win));
            }
            return Out::Pass;
        }
        // Our own keys may come between two quick taps; they are nobody's shortcut.
        if down && self.alone.is_some() && ![NOTHING, STAND_IN, BETWEEN].contains(&k) {
            self.alone = Some(false);
        }
        if is_alt(k) {
            return if !down && std::mem::take(&mut self.switching) {
                Out::Switch(Switch::Go)
            } else {
                Out::Pass
            };
        }
        if !down {
            return Out::Pass;
        }
        if k == VK_ESCAPE.0 && w.start && w.ctrl && !(w.alt || w.shift || w.win) {
            // Held down it repeats.
            if self.eaten.contains(&k) {
                return Out::Swallow;
            }
            self.eaten.push(k);
            return Out::CtrlEsc;
        }
        if !self.switching {
            // Ctrl + Alt + Tab and Win + Tab stay what they are in Windows.
            if k != VK_TAB.0 || !w.switch || !w.alt || w.ctrl || w.win {
                return Out::Pass;
            }
            self.switching = true;
        }
        let silent = [VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CONTROL, VK_LCONTROL, VK_RCONTROL];
        if k == NOTHING || silent.contains(&VIRTUAL_KEY(k)) {
            return Out::Pass;
        }
        if !self.eaten.contains(&k) {
            self.eaten.push(k);
        }
        match VIRTUAL_KEY(k) {
            VK_TAB => Out::Switch(Switch::Step(if w.shift { -1 } else { 1 })),
            VK_RIGHT => Out::Switch(Switch::Step(1)),
            VK_LEFT => Out::Switch(Switch::Step(-1)),
            VK_DOWN => Out::Switch(Switch::Row(1)),
            VK_UP => Out::Switch(Switch::Row(-1)),
            VK_DELETE => Out::Switch(Switch::Close),
            VK_ESCAPE => {
                self.switching = false;
                Out::Switch(Switch::Cancel)
            }
            VK_RETURN | VK_SPACE => {
                self.switching = false;
                Out::Switch(Switch::Go)
            }
            _ => Out::Swallow,
        }
    }
}

/// Tells the taps of the Windows key apart. One tap may be heard of twice or more: from the key itself, and from
/// Windows' own Start menu that opened all the same.
#[derive(Default)]
pub struct Taps {
    /// The last tap, and whether the key itself told of it.
    last: Option<(Instant, bool)>,
}
impl Taps {
    /// Whether this is a new tap; `key` if the key itself tells of it.
    pub fn new_one(&mut self, now: Instant, key: bool) -> bool {
        const SAME: Duration = Duration::from_millis(300);
        let same = self
            .last
            .is_some_and(|(t, k)| now.saturating_duration_since(t) < SAME && !(key && k));
        if !same {
            self.last = Some((now, key));
        }
        !same
    }
}

static START: AtomicBool = AtomicBool::new(false);
static SWITCH: AtomicBool = AtomicBool::new(false);
static PROXY: OnceLock<EventLoopProxy<Event>> = OnceLock::new();
/// A key no keyboard has. Win + this is a shortcut of ours, because a real shortcut may bring its window to the
/// front; it also keeps Windows' Start menu closed.
const STAND_IN: u16 = 0x97;
/// Means nothing to any program, and so may come between two keys.
const NOTHING: u16 = 0xFF;
/// The same, but Windows does take it for a key pressed with the Windows key, and so leaves its Start menu closed.
const BETWEEN: u16 = 0xE8;
thread_local! {
    /// Runs while a tap waits for the shortcut that goes with it.
    static LATE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// The shortcut could be had.
static OURS: AtomicBool = AtomicBool::new(false);

fn tell(e: Event) {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(e);
    }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    thread_local! { static KEYS: RefCell<Keys> = RefCell::default(); }
    unsafe {
        if code == HC_ACTION as i32 {
            let k = (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16;
            let on = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
            let with = With {
                alt: on(VK_MENU),
                ctrl: on(VK_CONTROL),
                shift: on(VK_SHIFT),
                // Not the key this is about.
                win: (on(VK_LWIN) && k != VK_LWIN.0) || (on(VK_RWIN) && k != VK_RWIN.0),
                again: on(VIRTUAL_KEY(k)),
                start: START.load(Relaxed),
                switch: SWITCH.load(Relaxed),
            };
            let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            // Never borrowed while keys are sent: those come through here as well.
            let (out, first) = KEYS.with_borrow_mut(|s| {
                let before = s.switching;
                (s.look(k, down, with), !before && s.switching)
            });
            match out {
                Out::Pass => {}
                Out::Swallow => return LRESULT(1),
                Out::Start => {
                    // Windows gets the release after a key in between, in exactly this order.
                    win::press(&[
                        (STAND_IN, true),
                        (STAND_IN, false),
                        (BETWEEN, true),
                        (BETWEEN, false),
                        (k, false),
                    ]);
                    if OURS.load(Relaxed) {
                        // Should the shortcut not come, the key counts all the same.
                        LATE.set(SetTimer(None, 0, 50, None));
                    } else {
                        tell(Event::Start);
                    }
                    return LRESULT(1);
                }
                Out::CtrlEsc => {
                    tell(Event::Start);
                    return LRESULT(1);
                }
                Out::Switch(s) => {
                    // Without a key in between, letting go of Alt would open the menu of the app in front.
                    if first {
                        win::press(&[(NOTHING, true), (NOTHING, false)]);
                    }
                    tell(Event::Switch(s));
                    if !is_alt(k) {
                        return LRESULT(1);
                    }
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Windows' Start menu still opens where we can't see the keys, such as over a program with administrator rights.
/// It is closed at once, and ours takes its place.
unsafe extern "system" fn on_front(_: HWINEVENTHOOK, event: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != 0 || !START.load(Relaxed) || win::class(h) != "Windows.UI.Core.CoreWindow" {
        return;
    }
    if win::is_start(h) {
        // Hidden, it can't be seen even while Windows takes it for open.
        win::hide_start(true);
        if event != EVENT_OBJECT_SHOW {
            tell(Event::OtherStart);
        }
    }
}

/// Which of the two are ours from now on. The first call that wants any starts listening.
pub fn set(proxy: &EventLoopProxy<Event>, start: bool, switch: bool) {
    if START.swap(start, Relaxed) != start && win::AWAY == 0 {
        win::hide_start(start);
    }
    SWITCH.store(switch, Relaxed);
    // Test builds must not take the user's keys.
    if win::AWAY != 0 || !(start || switch) || PROXY.get().is_some() {
        return;
    }
    let _ = PROXY.set(proxy.clone());
    let _ = std::thread::Builder::new().name("keys".into()).spawn(listen);
}

/// Whether Alt + Tab is ours right now.
#[cfg(feature = "offscreen")]
pub fn switches() -> bool {
    SWITCH.load(Relaxed)
}

fn listen() {
    unsafe {
        // Every key waits for this thread, so it must not wait behind busy programs.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        OURS.store(
            RegisterHotKey(None, 1, MOD_WIN | MOD_NOREPEAT, STAND_IN as u32).is_ok(),
            Relaxed,
        );
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).is_err() {
            return crate::config::log("the Windows key and Alt + Tab stay Windows' own");
        }
        let how = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        for e in [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED] {
            let _ = SetWinEventHook(e, e, None, Some(on_front), 0, 0, how);
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let late = LATE.get();
            if m.message == WM_HOTKEY || (m.message == WM_TIMER && late != 0 && m.wParam.0 == late) {
                if late != 0 {
                    let _ = KillTimer(None, LATE.take());
                }
                tell(Event::Start);
            }
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: u16 = b'A' as u16;
    const ON: With = With {
        alt: false,
        ctrl: false,
        shift: false,
        win: false,
        again: false,
        start: true,
        switch: true,
    };
    const ALT: With = With { alt: true, ..ON };

    #[test]
    fn only_the_windows_key_alone_opens_start() {
        let (win, mut k) = (VK_LWIN.0, Keys::default());
        assert_eq!((k.look(win, true, ON), k.look(win, false, ON)), (Out::Pass, Out::Start));
        // Held down it repeats.
        k.look(win, true, ON);
        for _ in 0..5 {
            assert_eq!(k.look(win, true, With { again: true, ..ON }), Out::Pass);
        }
        assert_eq!(k.look(win, false, ON), Out::Start);
        // Win + A is Windows' own, also when the Windows key goes on repeating.
        k.look(win, true, ON);
        assert_eq!(k.look(A, true, With { win: true, ..ON }), Out::Pass);
        k.look(win, true, With { again: true, ..ON });
        assert_eq!((k.look(A, false, ON), k.look(win, false, ON)), (Out::Pass, Out::Pass));
        // Its release was lost on the lock screen: the next press counts again.
        k.look(win, true, ON);
        k.look(A, true, With { win: true, ..ON });
        k.look(win, true, ON);
        assert_eq!(k.look(win, false, ON), Out::Start);
        // A quick second tap, while our menu is still asking for the keyboard.
        k.look(win, true, ON);
        for key in [NOTHING, STAND_IN, BETWEEN] {
            let w = With { win: true, ..ON };
            assert_eq!((k.look(key, true, w), k.look(key, false, w)), (Out::Pass, Out::Pass));
        }
        assert_eq!(k.look(win, false, ON), Out::Start);
        // Shift + Win, and switched off.
        k.look(win, true, With { shift: true, ..ON });
        assert_eq!(k.look(win, false, ON), Out::Pass);
        k.look(win, true, With { start: false, ..ON });
        assert_eq!(k.look(win, false, ON), Out::Pass);
    }
    #[test]
    fn one_tap_counts_once_however_it_is_heard_of() {
        let (start, mut t) = (Instant::now(), Taps::default());
        let mut at = |ms, key| t.new_one(start + Duration::from_millis(ms), key);
        // The key, and Windows' Start menu twice for the same tap.
        assert_eq!((at(0, true), at(20, false), at(60, false)), (true, false, false));
        // Quick taps all count when the key tells of them.
        assert_eq!((at(130, true), at(150, false), at(260, true)), (true, false, true));
        // Over a program with administrator rights only Windows' Start menu does.
        assert_eq!((at(900, false), at(930, false), at(1500, false)), (true, false, true));
        assert!(!at(1520, true), "the same tap, the other way round");
    }
    #[test]
    fn ctrl_esc_opens_start_but_not_task_manager() {
        let (esc, ctrl) = (VK_ESCAPE.0, With { ctrl: true, ..ON });
        let mut k = Keys::default();
        assert_eq!(
            (k.look(esc, true, ctrl), k.look(esc, true, ctrl)),
            (Out::CtrlEsc, Out::Swallow)
        );
        assert_eq!(k.look(esc, false, ON), Out::Swallow);
        for w in [ON, ALT, With { shift: true, ..ctrl }, With { start: false, ..ctrl }] {
            assert_eq!((k.look(esc, true, w), k.look(esc, false, w)), (Out::Pass, Out::Pass));
        }
    }
    #[test]
    fn alt_tab_goes_through_the_windows_until_alt_is_let_go() {
        let (tab, alt, mut k) = (VK_TAB.0, VK_LMENU.0, Keys::default());
        assert_eq!(k.look(alt, true, ON), Out::Pass);
        assert_eq!(k.look(tab, true, ALT), Out::Switch(Switch::Step(1)));
        assert_eq!(k.look(tab, false, ALT), Out::Swallow);
        assert_eq!(
            k.look(tab, true, With { shift: true, ..ALT }),
            Out::Switch(Switch::Step(-1))
        );
        assert_eq!(k.look(VK_DOWN.0, true, ALT), Out::Switch(Switch::Row(1)));
        assert_eq!(k.look(NOTHING, true, ALT), Out::Pass, "our own key gets through");
        // No letter reaches the app behind.
        assert_eq!(
            (k.look(A, true, ALT), k.look(A, false, ALT)),
            (Out::Swallow, Out::Swallow)
        );
        assert_eq!(k.look(alt, false, ALT), Out::Switch(Switch::Go));
        // Let go after Alt, the keys Windows never saw stay unseen.
        assert_eq!(
            (k.look(tab, false, ON), k.look(VK_DOWN.0, false, ON)),
            (Out::Swallow, Out::Swallow)
        );
        assert_eq!((k.look(tab, true, ON), k.look(tab, false, ON)), (Out::Pass, Out::Pass));
        // Esc ends it, and Alt means nothing afterwards.
        k.look(tab, true, ALT);
        assert_eq!(k.look(VK_ESCAPE.0, true, ALT), Out::Switch(Switch::Cancel));
        assert_eq!(k.look(alt, false, ALT), Out::Pass);
    }
    #[test]
    fn other_shortcuts_with_tab_are_left_to_windows() {
        for w in [
            With { ctrl: true, ..ALT },
            With { win: true, ..ALT },
            With { switch: false, ..ALT },
            ON,
        ] {
            let mut k = Keys::default();
            assert_eq!(
                (k.look(VK_TAB.0, true, w), k.look(VK_TAB.0, false, w)),
                (Out::Pass, Out::Pass)
            );
        }
        // Alt was let go where nobody saw it: typing goes on as usual.
        let mut k = Keys::default();
        k.look(VK_TAB.0, true, ALT);
        assert_eq!(k.look(A, true, ON), Out::Pass);
    }
}
