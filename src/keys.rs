// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The Windows key and Alt + Tab, caught before Windows sees them, for our own Start menu and window switcher.
use crate::control::Page;
use crate::shot::Kind;
use crate::win;
use crate::worker::Event;
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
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
    /// A letter for the search of the panel that is open; also a space and Backspace.
    Type(char),
}

/// Shortcuts with the Windows key that are ours only where the settings say so.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Does {
    /// Win + Tab, every open window at once.
    Windows,
    /// Win + 1 to 0, the first to tenth app in the dock; with Shift another window of it.
    App(u8, bool),
    /// Win + Z, places for the window in front.
    Places,
    /// Win + V, what was copied lately.
    Clips,
    /// Win + . or ;, emoji.
    Emoji,
    /// Win + T, the keyboard goes to the dock.
    Dock,
    /// Win + B, the keyboard goes to the tray icons.
    Tray,
    /// Win + X, the menu of the logo.
    Logo,
    /// Win + comma, Windows' look at the desktop: nothing happens.
    Peek,
    /// Win + Shift + S and the shortcuts with Print Screen.
    Shot(crate::shot::Kind),
}
impl Does {
    /// The bit that says whether it is ours.
    pub const fn bit(self) -> u32 {
        match self {
            Self::Windows => 1,
            Self::App(..) => 2,
            Self::Places => 4,
            Self::Clips => 8,
            Self::Emoji => 16,
            Self::Dock => 32,
            Self::Tray => 64,
            Self::Logo => 128,
            Self::Peek => 256,
            Self::Shot(Kind::Area) => 512,
            Self::Shot(Kind::Tools) => 1024,
            Self::Shot(Kind::Front) => 2048,
            Self::Shot(Kind::Screen) => 4096,
        }
    }
    /// What the Windows key and this one do.
    fn of(k: u16, shift: bool) -> Option<Self> {
        if (VK_1.0..=VK_9.0).contains(&k) {
            return Some(Self::App((k - VK_1.0) as u8, shift));
        }
        Some(match VIRTUAL_KEY(k) {
            VK_0 => Self::App(9, shift),
            VK_S if shift => Self::Shot(Kind::Area),
            _ if shift => return None,
            VK_TAB => Self::Windows,
            VK_Z => Self::Places,
            VK_V => Self::Clips,
            VK_OEM_PERIOD | VK_OEM_1 => Self::Emoji,
            VK_T => Self::Dock,
            VK_B => Self::Tray,
            VK_X => Self::Logo,
            VK_OEM_COMMA => Self::Peek,
            _ => return None,
        })
    }
    /// What Print Screen does with these.
    fn print(w: &With) -> Option<Self> {
        if w.ctrl || w.shift {
            return None;
        }
        Some(Self::Shot(match (w.alt, w.win) {
            (false, false) => Kind::Tools,
            (true, false) => Kind::Front,
            (false, true) => Kind::Screen,
            (true, true) => return None,
        }))
    }
}

#[derive(PartialEq, Debug)]
enum Out {
    Pass,
    Swallow,
    /// The Windows key was let go, and nothing else was pressed meanwhile.
    Start,
    /// Ctrl + Esc, the other way to Windows' Start menu.
    CtrlEsc,
    /// Win + N, Windows' notifications.
    Notes,
    /// Win + A, Windows' quick settings.
    Control,
    /// Ctrl + Win + V, Win + P or Win + K, a page of them.
    Page(Page),
    Does(Does),
    /// Win + S or Win + Q, Windows' search: nothing happens.
    Search,
    Switch(Switch),
    Volume(crate::level::Key),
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
    notes: bool,
    control: bool,
    volume: bool,
    search: bool,
    /// The bits of what `Does` holds.
    ours: u32,
    /// Windows are offered for a free place.
    choose: bool,
    /// Letters go to the panel that is open.
    typing: bool,
    /// What was copied is shown: Delete forgets one, Tab pins it.
    copied: bool,
}

#[derive(Default)]
struct Keys {
    /// The Windows key is down, and whether it still is alone.
    alone: Option<bool>,
    switching: bool,
    /// Windows' own switcher is up too, unseen, because the first Tab went past us. It must not switch as well.
    theirs: bool,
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
    /// Windows' own switcher came up. Returns whether ours has to begin now.
    fn theirs_came(&mut self) -> bool {
        self.theirs = true;
        !std::mem::replace(&mut self.switching, true)
    }
    fn look(&mut self, k: u16, down: bool, w: With) -> Out {
        let out = self.decide(k, down, w);
        // Seen going down it has to be seen going up as well, or it would stay down for every program: the last time it
        // was let go may never have been heard of, such as on the lock screen.
        if down && out == Out::Pass {
            self.eaten.retain(|e| *e != k);
        }
        out
    }
    /// A key is let go. Whether Windows must not hear of it, because it never saw it go down.
    fn let_go(&mut self, k: u16) -> bool {
        let at = self.eaten.iter().position(|e| *e == k);
        at.map(|i| self.eaten.swap_remove(i)).is_some()
    }
    fn decide(&mut self, k: u16, down: bool, w: With) -> Out {
        if !down && self.let_go(k) {
            return Out::Swallow;
        }
        // Alt may be let go where we can't see it, such as on the lock screen.
        if self.switching && !w.alt && !is_alt(k) {
            (self.switching, self.theirs) = (false, false);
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
        let volume = match VIRTUAL_KEY(k) {
            VK_VOLUME_UP => Some(crate::level::Key::Up),
            VK_VOLUME_DOWN => Some(crate::level::Key::Down),
            VK_VOLUME_MUTE => Some(crate::level::Key::Mute),
            _ => None,
        };
        if let Some(v) = volume.filter(|_| down && w.volume) {
            let held = self.eaten.contains(&k);
            if !held {
                self.eaten.push(k);
            }
            // Held down, the volume goes on, but silence doesn't come and go.
            return if held && v == crate::level::Key::Mute {
                Out::Swallow
            } else {
                Out::Volume(v)
            };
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
        if k == VK_SNAPSHOT.0
            && let Some(d) = Does::print(&w).filter(|d| w.ours & d.bit() != 0)
        {
            // Held down it repeats.
            if self.eaten.contains(&k) {
                return Out::Swallow;
            }
            self.eaten.push(k);
            return Out::Does(d);
        }
        let instead = match VIRTUAL_KEY(k) {
            VK_V if w.control && w.ctrl => Some(Out::Page(Page::Sound)),
            _ if w.ctrl => None,
            VK_N if w.notes => Some(Out::Notes),
            VK_A if w.control => Some(Out::Control),
            VK_P if w.control => Some(Out::Page(Page::Project)),
            VK_K if w.control => Some(Out::Page(Page::Cast)),
            VK_S | VK_Q if w.search => Some(Out::Search),
            _ => None,
        };
        let more = || Does::of(k, w.shift).filter(|d| !w.ctrl && w.ours & d.bit() != 0);
        let instead = instead.filter(|_| !w.shift).or_else(|| more().map(Out::Does));
        if let Some(out) = instead.filter(|_| w.win && !w.alt) {
            if self.eaten.contains(&k) {
                return Out::Swallow;
            }
            self.eaten.push(k);
            return out;
        }
        if w.choose && !(self.switching || w.alt || w.ctrl || w.shift && !w.typing || w.win) {
            let what = match VIRTUAL_KEY(k) {
                VK_RIGHT => Some(Switch::Step(1)),
                VK_LEFT => Some(Switch::Step(-1)),
                VK_DOWN => Some(Switch::Row(1)),
                VK_UP => Some(Switch::Row(-1)),
                VK_RETURN => Some(Switch::Go),
                VK_ESCAPE => Some(Switch::Cancel),
                VK_DELETE if w.copied => Some(Switch::Close),
                VK_TAB if w.copied => Some(Switch::Type('\t')),
                VK_BACK if w.typing => Some(Switch::Type('\u{8}')),
                VK_SPACE if w.typing => Some(Switch::Type(' ')),
                // The names are English, and these keys are the same letters on every keyboard.
                _ if w.typing && (VK_A.0..=VK_Z.0).contains(&k) => Some(Switch::Type((k as u8 + 32) as char)),
                _ if w.typing && (VK_0.0..=VK_9.0).contains(&k) => Some(Switch::Type(k as u8 as char)),
                _ => None,
            };
            if let Some(s) = what {
                if !self.eaten.contains(&k) {
                    self.eaten.push(k);
                }
                return Out::Switch(s);
            }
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
static NOTES: AtomicBool = AtomicBool::new(false);
static CONTROL: AtomicBool = AtomicBool::new(false);
thread_local! {
    // When Windows' quick settings and its notifications were hidden last: one opening is heard of more than once.
    static QUICK_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static CENTER_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}
/// Whether this is a new opening, and not the last one heard of again.
fn opened_anew(last: &Cell<Option<Instant>>, now: Instant) -> bool {
    let new = last
        .get()
        .is_none_or(|t| now.saturating_duration_since(t).as_millis() > 600);
    if new {
        last.set(Some(now));
    }
    new
}
/// The next Win + K is for Windows: only its own panel can connect to a wireless display.
static THEIRS: AtomicBool = AtomicBool::new(false);
pub fn let_cast() {
    THEIRS.store(true, Relaxed);
}
/// The page of the Control Center that the keys held down ask for.
fn page_held() -> Option<Page> {
    if held(VK_CONTROL) {
        return held(VK_V).then_some(Page::Sound);
    }
    [(VK_P, Page::Project), (VK_K, Page::Cast)]
        .into_iter()
        .find(|k| held(k.0))
        .map(|k| k.1)
}
static VOLUME: AtomicBool = AtomicBool::new(false);
static OURS_TOO: AtomicU32 = AtomicU32::new(0);
/// Which of the other shortcuts are ours.
pub fn ours(proxy: &EventLoopProxy<Event>, which: &[(Does, bool)]) {
    let bits = which.iter().filter(|w| w.1).map(|w| w.0.bit()).sum();
    OURS_TOO.store(bits, Relaxed);
    if bits != 0 {
        begin(proxy);
    }
}
static CHOOSE: AtomicBool = AtomicBool::new(false);
static TYPING: AtomicBool = AtomicBool::new(false);
static COPIED: AtomicBool = AtomicBool::new(false);
/// The arrows, Enter and Esc go to what is open: windows, places, emoji or what was copied. Letters go there as well
/// while `typing`, and Delete and Tab while `copied`.
pub fn choosing(on: bool, typing: bool, copied: bool) {
    CHOOSE.store(on, Relaxed);
    TYPING.store(typing, Relaxed);
    COPIED.store(copied, Relaxed);
}
/// Until when the next shortcut is only written down, in ms since `begin`; 0 is not at all. It always ends by itself, or
/// nobody could type any more.
static RECORD: AtomicU64 = AtomicU64::new(0);
pub const RECORDS: Duration = Duration::from_secs(8);
fn since_begin() -> u64 {
    static BEGIN: OnceLock<Instant> = OnceLock::new();
    BEGIN.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}
/// Takes the next shortcut, whatever it does otherwise: it is told as an event, and nothing else hears of it.
pub fn record(proxy: &EventLoopProxy<Event>) {
    if win::AWAY != 0 {
        return println!("would listen for a shortcut");
    }
    RECORD.store(since_begin() + RECORDS.as_millis() as u64, Relaxed);
    begin(proxy);
}
pub fn stop_recording() {
    RECORD.store(0, Relaxed);
}
/// The shortcut that is being recorded.
#[derive(Default)]
struct Recorder {
    /// Which recording this is, by when it ends.
    until: u64,
    with: Vec<u16>,
}
impl Recorder {
    fn begin(&mut self, until: u64) {
        if self.until != until {
            (self.until, self.with) = (until, vec![]);
        }
    }
    /// Something is told once a key other than Ctrl, Shift, Alt and the Windows key is down.
    fn look(&mut self, k: u16, down: bool) -> Option<Option<Vec<u16>>> {
        use crate::own::{ALT, CTRL, SHIFT, WIN, held_with};
        if let Some(m) = held_with(k) {
            self.with.retain(|w| *w != m);
            if down {
                self.with.push(m);
            }
            return None;
        }
        if !down {
            return None;
        }
        if k == VK_ESCAPE.0 && self.with.is_empty() {
            return Some(None);
        }
        let mut v: Vec<u16> = [CTRL, WIN, ALT, SHIFT]
            .into_iter()
            .filter(|m| self.with.contains(m))
            .collect();
        v.push(k);
        Some(Some(v))
    }
}
thread_local! { static RECORDER: RefCell<Recorder> = RefCell::default(); }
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
    static LATE: Cell<usize> = const { Cell::new(0) };
}
/// The shortcut could be had.
static OURS: AtomicBool = AtomicBool::new(false);

fn tell(e: Event) {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(e);
    }
}

thread_local! { static KEYS: RefCell<Keys> = RefCell::default(); }
thread_local! { static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) }; }
/// Puts us first in line for the keys, again and again: whoever came last hears of them first. Some games listen too and
/// then tell Windows to go on whatever we say, and both our menu and Windows' would open. Windows also leaves out for good
/// whoever was slow to answer a few times, without a word.
fn be_first() -> bool {
    let new = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) };
    let Ok(new) = new else { return HOOK.get().is_some() };
    // Only now, so that no key goes past.
    if let Some(old) = HOOK.replace(Some(new)) {
        unsafe {
            let _ = UnhookWindowsHookEx(old);
        }
    }
    true
}
/// Asks this thread to press a key once it has answered about the one it was asked for. Pressed in between it goes through
/// everybody who listens, Windows waits for all of them, and then no longer cares about the answer.
const PRESS: u32 = WM_APP + 1;
fn press_soon(k: u16) {
    unsafe {
        if PostThreadMessageW(GetCurrentThreadId(), PRESS, WPARAM(k as usize), LPARAM(0)).is_err() {
            win::press(&[(k, true), (k, false)]);
        }
    }
}
unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let since = Instant::now();
    let r = unsafe { answer(code, w, l) };
    let took = since.elapsed();
    if took > Duration::from_millis(50) {
        crate::config::detail(|| format!("slow: the answer about a key took {} ms", took.as_millis()));
    }
    r
}
unsafe fn answer(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let k = (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16;
            let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let until = RECORD.load(Relaxed);
            if until > 0 && since_begin() < until {
                // What was held the last time has long been let go.
                RECORDER.with_borrow_mut(|r| r.begin(until));
                if !down {
                    RECORDER.with_borrow_mut(|r| r.look(k, false));
                    // Held since before, Windows knows it is down.
                    return if KEYS.with_borrow_mut(|s| s.let_go(k)) {
                        LRESULT(1)
                    } else {
                        CallNextHookEx(None, code, w, l)
                    };
                }
                if let Some(keys) = RECORDER.with_borrow_mut(|r| r.look(k, true)) {
                    RECORD.store(0, Relaxed);
                    RECORDER.take();
                    tell(Event::Recorded(keys));
                }
                KEYS.with_borrow_mut(|s| {
                    if !s.eaten.contains(&k) {
                        s.eaten.push(k);
                    }
                });
                return LRESULT(1);
            }
            if is_win(k) {
                WIN_AT.store(since_begin(), Relaxed);
            }
            if CLOSES.load(Relaxed) && (is_win(k) || [VK_ESCAPE.0, VK_TAB.0].contains(&k)) {
                return CallNextHookEx(None, code, w, l);
            }
            let theirs = down && k == VK_K.0 && THEIRS.swap(false, Relaxed);
            if theirs {
                win::let_quick();
            }
            let with = With {
                alt: held(VK_MENU),
                ctrl: held(VK_CONTROL),
                shift: held(VK_SHIFT),
                // Not the key this is about.
                win: (held(VK_LWIN) && k != VK_LWIN.0) || (held(VK_RWIN) && k != VK_RWIN.0),
                again: held(VIRTUAL_KEY(k)),
                start: START.load(Relaxed),
                switch: SWITCH.load(Relaxed),
                notes: NOTES.load(Relaxed),
                control: CONTROL.load(Relaxed) && !theirs,
                volume: VOLUME.load(Relaxed),
                search: win::replaces_search(),
                ours: OURS_TOO.load(Relaxed),
                choose: CHOOSE.load(Relaxed),
                typing: TYPING.load(Relaxed),
                copied: COPIED.load(Relaxed),
            };
            // Never borrowed while keys are sent: those come through here as well.
            let (out, first) = KEYS.with_borrow_mut(|s| {
                let before = s.switching;
                (s.look(k, down, with), !before && s.switching)
            });
            match out {
                Out::Pass => {
                    // Whoever goes on typing doesn't want to choose.
                    let types =
                        (with.typing || with.copied) && (k == VK_PACKET.0 || crate::own::held_with(k).is_some());
                    if with.choose && down && k != NOTHING && !is_win(k) && !with.win && !types {
                        tell(Event::Switch(Switch::Cancel));
                    }
                }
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
                Out::Notes | Out::Control | Out::Page(_) | Out::Search | Out::Does(_) => {
                    // Windows never sees the letter, so it must not take the Windows key for a tap; and letting go of Alt
                    // would open the menu of the app in front.
                    if with.win || with.alt {
                        press_soon(BETWEEN);
                    }
                    match out {
                        Out::Notes => tell(Event::Center),
                        Out::Does(d) => {
                            if d == Does::Windows {
                                VIEW_AT.store(since_begin(), Relaxed);
                            }
                            tell(Event::Does(d));
                        }
                        Out::Control => tell(Event::Control(None)),
                        Out::Page(p) => tell(Event::Control(Some(p))),
                        _ => {}
                    }
                    return LRESULT(1);
                }
                Out::Volume(v) => {
                    if crate::level::press(v) {
                        return LRESULT(1);
                    }
                }
                Out::Switch(s) => {
                    // Without a key in between, letting go of Alt would open the menu of the app in front.
                    if first {
                        press_soon(NOTHING);
                    }
                    tell(Event::Switch(s));
                    let ends = matches!(s, Switch::Go | Switch::Cancel);
                    if ends && KEYS.with_borrow_mut(|k| std::mem::take(&mut k.theirs)) {
                        // Theirs has to give up before it hears that Alt was let go.
                        win::press(&[(VK_ESCAPE.0, true), (VK_ESCAPE.0, false)]);
                        if is_alt(k) {
                            win::press(&[(k, false)]);
                            return LRESULT(1);
                        }
                    }
                    if !is_alt(k) {
                        return LRESULT(1);
                    }
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Whether a key is down right now.
fn held(k: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(k.0 as i32) < 0 }
}
/// When the Windows key was last seen, and when Win + Tab last opened ours, in milliseconds since the start.
static WIN_AT: AtomicU64 = AtomicU64::new(0);
static VIEW_AT: AtomicU64 = AtomicU64::new(0);
/// Windows' own Win + Tab is being closed: the keys for that are not for us.
static CLOSES: AtomicBool = AtomicBool::new(false);
/// Whether `then` was less than this many milliseconds ago; 0 is never.
fn lately(then: u64, now: u64, ms: u64) -> bool {
    then > 0 && now.saturating_sub(then) < ms
}
/// Held or just let go. Where keys go past us only Windows can tell, and it remembers a press until it is asked.
fn win_was_down() -> bool {
    let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) != 0 };
    let (l, r) = (down(VK_LWIN), down(VK_RWIN));
    l || r || lately(WIN_AT.load(Relaxed), since_begin(), 700)
}
/// Where an app has the whole screen Tab may go past us, and Windows opens its own overview. Nobody gets to see that: it
/// is closed, and ours takes its place.
fn instead_of_theirs(h: isize) {
    if CLOSES.swap(true, Relaxed) {
        return;
    }
    win::unsee(h, true);
    // Letting go of the Windows key is no tap any more.
    KEYS.with_borrow_mut(|k| k.alone = None);
    let _ = std::thread::Builder::new().name("overview".into()).spawn(move || {
        let there = || win::class(HWND(win::foreground() as *mut _)) == win::SWITCHER;
        let wait = |ms: u64, on: bool| {
            let t = Instant::now();
            while there() != on && t.elapsed() < Duration::from_millis(ms) {
                std::thread::sleep(Duration::from_millis(4));
            }
            there() == on
        };
        // Before it is in front the key would go to the app.
        let came = wait(300, true);
        let mut how = "by itself";
        if came {
            how = "with Esc";
            win::press(&[(VK_ESCAPE.0, true), (VK_ESCAPE.0, false)]);
            if !wait(200, false) {
                how = "with Win + Tab";
                let tab = [(VK_TAB.0, true), (VK_TAB.0, false)];
                if held(VK_LWIN) || held(VK_RWIN) {
                    win::press(&tab);
                } else {
                    win::press(&[(VK_LWIN.0, true), tab[0], tab[1], (VK_LWIN.0, false)]);
                }
                wait(300, false);
            }
        }
        let gone = !there() && (came || !win::is_shown(h));
        CLOSES.store(false, Relaxed);
        if !gone {
            // Better seen than in the way where nobody can see it.
            win::unsee(h, false);
            return crate::config::log("Windows' own Win + Tab came up and does not close");
        }
        crate::config::detail(|| format!("Windows' own Win + Tab came up and was closed {how}"));
        // The key may have reached us all the same, and a second time would close ours again.
        if !lately(VIEW_AT.swap(since_begin(), Relaxed), since_begin(), 900) {
            tell(Event::Does(Does::Windows));
        }
    });
}
/// Windows' Start menu still opens where we can't see the keys, such as over a program with administrator rights.
/// It is closed at once, and ours takes its place.
unsafe extern "system" fn on_front(_: HWINEVENTHOOK, event: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != 0 {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        be_first();
    }
    let class = win::class(h);
    if event == EVENT_OBJECT_SHOW && win::is_uac(&class) {
        win::show_uac(h.0 as isize);
    }
    crate::level::shown(h, &class);
    // Where a program has the whole screen the first Tab may go past us, and Windows opens its own switcher.
    if class == win::SWITCHER {
        if SWITCH.load(Relaxed) && held(VK_MENU) && !held(VK_CONTROL) {
            win::unsee(h.0 as isize, true);
            if KEYS.with_borrow_mut(Keys::theirs_came) {
                crate::config::detail(|| "Windows' own Alt + Tab came up and was hidden".into());
                tell(Event::Switch(Switch::Step(if held(VK_SHIFT) { -1 } else { 1 })));
            }
        } else if CLOSES.load(Relaxed) {
            // It is on its way out.
        } else if win::is_shown(h.0 as isize) {
            let ours = OURS_TOO.load(Relaxed) & Does::Windows.bit() != 0;
            if ours && !held(VK_MENU) && win_was_down() {
                instead_of_theirs(h.0 as isize);
            } else {
                win::unsee(h.0 as isize, false);
            }
        }
        return;
    }
    // Opened by something else than the keys, or by keys that a program run as administrator kept from us.
    if class == win::QUICK && CONTROL.load(Relaxed) {
        if win::hide_quick() && QUICK_AT.with(|t| opened_anew(t, Instant::now())) {
            crate::config::detail(|| "Windows' quick settings came up and were hidden".into());
            tell(Event::Control(page_held()));
        }
        return;
    }
    if class != "Windows.UI.Core.CoreWindow" {
        return;
    }
    if win::notices_hidden() {
        win::hide_notices(true);
    }
    win::hide_search();
    if event == EVENT_SYSTEM_FOREGROUND && NOTES.load(Relaxed) && win::is_center(h) {
        win::unsee(h.0 as isize, true);
        // Told again and again, ours would open and close by turns.
        if CENTER_AT.with(|t| opened_anew(t, Instant::now())) {
            crate::config::detail(|| "Windows' notification center came up and was hidden".into());
            tell(Event::Center);
        }
        return;
    }
    if START.load(Relaxed) && win::is_start(h) {
        // Hidden, it can't be seen even while Windows takes it for open.
        win::hide_start(true);
        if event != EVENT_OBJECT_SHOW {
            tell(Event::OtherStart);
        }
    }
}

/// Which of them are ours from now on. The first call that wants any starts listening.
pub fn set(proxy: &EventLoopProxy<Event>, start: bool, switch: bool, notes: bool, control: bool, volume: bool) {
    if START.swap(start, Relaxed) != start && win::AWAY == 0 {
        win::hide_start(start);
    }
    if SWITCH.swap(switch, Relaxed) && !switch {
        win::give_switcher_back();
    }
    if NOTES.swap(notes, Relaxed) && !notes {
        win::hide_center(false);
    }
    if CONTROL.swap(control, Relaxed) && !control {
        win::give_quick_back();
    }
    VOLUME.store(volume, Relaxed);
    crate::level::set(proxy, volume);
    if start || switch || notes || control || volume {
        begin(proxy);
    }
}
/// Listens to the keyboard from now on. Test builds must not take the user's keys.
fn begin(proxy: &EventLoopProxy<Event>) {
    if win::AWAY != 0 || PROXY.get().is_some() {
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
        if !be_first() {
            return crate::config::log("the Windows key and Alt + Tab stay Windows' own");
        }
        let how = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        for e in [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED] {
            let _ = SetWinEventHook(e, e, None, Some(on_front), 0, 0, how);
        }
        let (mut m, again, mut n) = (MSG::default(), SetTimer(None, 0, 1000, None), 0u32);
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if m.message == PRESS {
                let k = m.wParam.0 as u16;
                win::press(&[(k, true), (k, false)]);
                continue;
            }
            if m.message == WM_TIMER && m.wParam.0 == again {
                n = n.wrapping_add(1);
                // A game begins to listen whenever it likes, not only when it comes to the front.
                if n % 10 == 0 || win::fullscreen(win::foreground()) {
                    be_first();
                }
                continue;
            }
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
        notes: true,
        control: true,
        volume: true,
        search: true,
        ours: u32::MAX,
        choose: false,
        typing: false,
        copied: false,
    };
    #[test]
    fn a_shortcut_is_written_down_as_it_is_pressed() {
        let mut r = Recorder::default();
        assert_eq!(r.look(VK_LSHIFT.0, true), None);
        assert_eq!(r.look(VK_RCONTROL.0, true), None);
        // Held down it repeats.
        assert_eq!(r.look(VK_RCONTROL.0, true), None);
        assert_eq!(r.look(VK_T.0, true), Some(Some(vec![VK_CONTROL.0, VK_SHIFT.0, VK_T.0])));
        let mut r = Recorder::default();
        r.look(VK_LWIN.0, true);
        r.look(VK_LWIN.0, false);
        assert_eq!(r.look(VK_F5.0, true), Some(Some(vec![VK_F5.0])));
        assert_eq!(Recorder::default().look(VK_ESCAPE.0, true), Some(None), "given up");
    }
    #[test]
    fn arrows_choose_only_while_windows_are_offered() {
        let (mut k, on) = (Keys::default(), With { choose: true, ..ON });
        for (key, does) in [
            (VK_RIGHT, Switch::Step(1)),
            (VK_UP, Switch::Row(-1)),
            (VK_RETURN, Switch::Go),
            (VK_ESCAPE, Switch::Cancel),
        ] {
            assert_eq!(k.look(key.0, true, ON), Out::Pass);
            assert_eq!(k.look(key.0, false, ON), Out::Pass);
            assert_eq!(k.look(key.0, true, on), Out::Switch(does));
            assert_eq!(k.look(key.0, false, on), Out::Swallow);
            // Shortcuts and everything else still go to the program.
            assert_eq!(k.look(key.0, true, With { win: true, ..on }), Out::Pass);
        }
        assert_eq!(k.look(VK_N.0, true, on), Out::Pass);
        assert_eq!(
            k.look(VK_TAB.0, true, With { alt: true, ..on }),
            Out::Switch(Switch::Step(1))
        );
    }
    #[test]
    fn only_what_was_just_now_counts() {
        assert!(lately(1000, 1500, 700) && !lately(1000, 1800, 700));
        assert!(!lately(0, 100, 700), "it never was");
    }
    const ALT: With = With { alt: true, ..ON };
    #[test]
    fn windows_own_switcher_only_starts_ours() {
        // The first Tab was never seen; from there on it is as if it had been.
        let mut k = Keys::default();
        assert!(k.theirs_came());
        assert!(!k.theirs_came(), "once is enough");
        assert_eq!(k.look(VK_TAB.0, true, ALT), Out::Switch(Switch::Step(1)));
        assert_eq!(k.look(VK_TAB.0, false, ALT), Out::Swallow);
        assert_eq!(k.look(VK_LMENU.0, false, ON), Out::Switch(Switch::Go));
        assert!(std::mem::take(&mut k.theirs));
        // What makes theirs give up isn't taken for ours.
        assert_eq!(k.look(VK_ESCAPE.0, true, ALT), Out::Pass);
        assert_eq!(k.look(VK_ESCAPE.0, false, ALT), Out::Pass);
        assert_eq!(k.look(VK_LMENU.0, false, ON), Out::Pass);
        // Alt was let go where nobody saw it.
        k.theirs_came();
        k.look(A, true, ON);
        assert!(!k.switching && !k.theirs);
    }
    #[test]
    fn volume_keys_are_ours_while_the_popup_is() {
        use crate::level::Key;
        let (mut k, up, mute) = (Keys::default(), VK_VOLUME_UP.0, VK_VOLUME_MUTE.0);
        // Held down it goes on; Windows hears of neither the press nor the release.
        assert_eq!(k.look(up, true, ON), Out::Volume(Key::Up));
        assert_eq!(k.look(up, true, ON), Out::Volume(Key::Up));
        assert_eq!(k.look(up, false, ON), Out::Swallow);
        assert_eq!(k.look(mute, true, ON), Out::Volume(Key::Mute));
        assert_eq!(k.look(mute, true, ON), Out::Swallow);
        assert_eq!(k.look(mute, false, ON), Out::Swallow);
        let off = With { volume: false, ..ON };
        assert_eq!((k.look(up, true, off), k.look(up, false, off)), (Out::Pass, Out::Pass));
    }

    #[test]
    fn windows_never_hears_of_its_own_search() {
        let (win, mut k) = (VK_LWIN.0, Keys::default());
        let held = With { win: true, ..ON };
        k.look(win, true, ON);
        // However often it is pressed while the Windows key stays down.
        for key in [VK_S.0, VK_S.0, VK_Q.0, VK_S.0] {
            assert_eq!(
                (k.look(key, true, held), k.look(key, true, held)),
                (Out::Search, Out::Swallow)
            );
            assert_eq!(k.look(key, false, held), Out::Swallow);
        }
        assert_eq!(k.look(win, false, ON), Out::Pass);
        // Win + Shift + S takes a picture of the screen, and typing is typing.
        let theirs = With {
            shift: true,
            ours: 0,
            ..held
        };
        for w in [ON, theirs, With { search: false, ..held }] {
            assert_eq!(k.look(VK_S.0, true, w), Out::Pass);
        }
    }

    #[test]
    fn letters_go_to_the_panel_only_while_it_is_open() {
        let w = With {
            choose: true,
            typing: true,
            ..ON
        };
        for (key, c) in [(VK_A, 'a'), (VK_Z, 'z'), (VK_7, '7'), (VK_SPACE, ' ')] {
            let mut k = Keys::default();
            assert_eq!(k.look(key.0, true, w), Out::Switch(Switch::Type(c)));
            assert_eq!(k.look(key.0, false, w), Out::Swallow);
            for w in [
                ON,
                With { typing: false, ..w },
                With { ctrl: true, ..w },
                With {
                    win: true,
                    ours: 0,
                    ..w
                },
            ] {
                if key != VK_A || !w.win {
                    assert_eq!(k.look(key.0, true, w), Out::Pass, "{c:?}");
                }
            }
        }
        let copied = With {
            typing: false,
            copied: true,
            ..w
        };
        assert_eq!(
            Keys::default().look(VK_DELETE.0, true, copied),
            Out::Switch(Switch::Close)
        );
        assert_eq!(Keys::default().look(VK_DELETE.0, true, w), Out::Pass);
        assert_eq!(Keys::default().look(VK_A.0, true, copied), Out::Pass);
        // What the panel itself writes goes through.
        assert_eq!(Keys::default().look(VK_PACKET.0, true, w), Out::Pass);
    }

    #[test]
    fn print_screen_takes_what_goes_with_it() {
        let all = [Kind::Tools, Kind::Front, Kind::Screen].map(Does::Shot);
        let ours = all.iter().map(|d| d.bit()).sum();
        let of = |alt, win| With {
            alt,
            win,
            ours,
            ..With::default()
        };
        for (w, does) in [of(false, false), of(true, false), of(false, true)]
            .into_iter()
            .zip(all)
        {
            let mut k = Keys::default();
            assert_eq!(k.look(VK_SNAPSHOT.0, true, w), Out::Does(does));
            assert_eq!(k.look(VK_SNAPSHOT.0, true, w), Out::Swallow);
            assert_eq!(k.look(VK_SNAPSHOT.0, false, w), Out::Swallow);
            let theirs = With {
                ours: ours & !does.bit(),
                ..w
            };
            assert_eq!(k.look(VK_SNAPSHOT.0, true, theirs), Out::Pass, "{does:?} is off");
        }
        // Game Bar's stays its own.
        assert_eq!(Keys::default().look(VK_SNAPSHOT.0, true, of(true, true)), Out::Pass);
    }
    #[test]
    fn our_shortcuts_go_back_to_windows_when_they_are_off() {
        let held = With { win: true, ..ON };
        let shift = With { shift: true, ..held };
        for (key, w, does) in [
            (VK_TAB, held, Does::Windows),
            (VK_1, held, Does::App(0, false)),
            (VK_9, shift, Does::App(8, true)),
            (VK_0, held, Does::App(9, false)),
            (VK_Z, held, Does::Places),
            (VK_V, held, Does::Clips),
            (VK_OEM_PERIOD, held, Does::Emoji),
            (VK_T, held, Does::Dock),
            (VK_B, held, Does::Tray),
            (VK_X, held, Does::Logo),
            (VK_OEM_COMMA, held, Does::Peek),
            (VK_S, shift, Does::Shot(Kind::Area)),
        ] {
            let mut k = Keys::default();
            // Held down it counts once.
            assert_eq!(k.look(key.0, true, w), Out::Does(does));
            assert_eq!(k.look(key.0, true, w), Out::Swallow);
            assert_eq!(k.look(key.0, false, w), Out::Swallow);
            let off = With { ours: !does.bit(), ..w };
            for w in [
                ON,
                off,
                With {
                    ctrl: true,
                    control: false,
                    ..w
                },
                With {
                    alt: true,
                    win: true,
                    switch: false,
                    ..ON
                },
            ] {
                assert_eq!(k.look(key.0, true, w), Out::Pass, "{does:?}");
            }
        }
        for key in [VK_TAB, VK_Z] {
            assert_eq!(Keys::default().look(key.0, true, shift), Out::Pass);
        }
    }

    #[test]
    fn windows_and_n_opens_the_notification_center() {
        let (win, n, mut k) = (VK_LWIN.0, VK_N.0, Keys::default());
        let held = With { win: true, ..ON };
        k.look(win, true, ON);
        assert_eq!(
            (k.look(n, true, held), k.look(n, true, held)),
            (Out::Notes, Out::Swallow)
        );
        assert_eq!(
            (k.look(n, false, held), k.look(win, false, ON)),
            (Out::Swallow, Out::Pass)
        );
        // Typed, with more keys, or not wanted, it is left alone.
        for w in [ON, With { shift: true, ..held }, With { notes: false, ..held }] {
            assert_eq!(k.look(n, true, w), Out::Pass);
        }
    }

    #[test]
    fn windows_and_a_opens_the_control_center() {
        let (win, a, mut k) = (VK_LWIN.0, VK_A.0, Keys::default());
        let held = With { win: true, ..ON };
        k.look(win, true, ON);
        assert_eq!(
            (k.look(a, true, held), k.look(a, true, held)),
            (Out::Control, Out::Swallow)
        );
        assert_eq!(
            (k.look(a, false, held), k.look(win, false, ON)),
            (Out::Swallow, Out::Pass)
        );
        for w in [ON, With { ctrl: true, ..held }, With { control: false, ..held }] {
            assert_eq!(k.look(a, true, w), Out::Pass);
        }
    }

    #[test]
    fn control_windows_and_v_opens_the_sound() {
        let (win, v, mut k) = (VK_LWIN.0, VK_V.0, Keys::default());
        let held = With {
            win: true,
            ctrl: true,
            ..ON
        };
        k.look(win, true, With { ctrl: true, ..ON });
        assert_eq!(
            (k.look(v, true, held), k.look(v, true, held)),
            (Out::Page(Page::Sound), Out::Swallow)
        );
        assert_eq!(
            (k.look(v, false, held), k.look(win, false, ON)),
            (Out::Swallow, Out::Pass)
        );
        // Pasting, and the clipboard's history.
        for w in [
            ON,
            With { ctrl: true, ..ON },
            With {
                win: true,
                ours: 0,
                ..ON
            },
            With { control: false, ..held },
        ] {
            assert_eq!(k.look(v, true, w), Out::Pass);
        }
    }

    #[test]
    fn no_key_stays_down() {
        let (win, held) = (VK_LWIN.0, With { win: true, ..ON });
        // The A of Win + A is let go where nobody hears of it. Typed later, it goes down and up.
        let mut k = Keys::default();
        k.look(win, true, ON);
        assert_eq!(k.look(VK_A.0, true, held), Out::Control);
        assert_eq!(
            (k.look(VK_A.0, true, ON), k.look(VK_A.0, false, ON)),
            (Out::Pass, Out::Pass)
        );
        // Ctrl alone while a shortcut is recorded, and then nothing.
        k.eaten.push(VK_LCONTROL.0);
        assert!(k.let_go(VK_LCONTROL.0) && !k.let_go(VK_LCONTROL.0));
        let mut r = Recorder::default();
        r.begin(1);
        r.look(VK_LCONTROL.0, true);
        r.begin(1);
        assert_eq!(r.with, [VK_CONTROL.0]);
        r.begin(2);
        assert_eq!(r.look(VK_T.0, true), Some(Some(vec![VK_T.0])));
    }
    #[test]
    fn windows_and_p_or_k_opens_a_page() {
        let (win, held) = (VK_LWIN.0, With { win: true, ..ON });
        for (key, page) in [(VK_P.0, Page::Project), (VK_K.0, Page::Cast)] {
            let mut k = Keys::default();
            k.look(win, true, ON);
            assert_eq!(
                (k.look(key, true, held), k.look(key, true, held)),
                (Out::Page(page), Out::Swallow)
            );
            assert_eq!(
                (k.look(key, false, held), k.look(win, false, ON)),
                (Out::Swallow, Out::Pass)
            );
            // Typing, printing, other shortcuts, and the one time it is meant for Windows.
            for w in [
                ON,
                With { ctrl: true, ..ON },
                With { ctrl: true, ..held },
                With { shift: true, ..held },
                With { control: false, ..held },
            ] {
                assert_eq!((k.look(key, true, w), k.look(key, false, w)), (Out::Pass, Out::Pass));
            }
        }
    }
    #[test]
    fn a_panel_of_windows_counts_once_each_time_it_opens() {
        let (last, start) = (Cell::new(None), Instant::now());
        let at = |ms| opened_anew(&last, start + Duration::from_millis(ms));
        assert_eq!((at(0), at(30), at(500)), (true, false, false));
        assert_eq!((at(900), at(1000)), (true, false));
    }

    #[test]
    fn only_the_windows_key_alone_opens_start() {
        let (win, e, mut k) = (VK_LWIN.0, VK_E.0, Keys::default());
        assert_eq!((k.look(win, true, ON), k.look(win, false, ON)), (Out::Pass, Out::Start));
        // Held down it repeats.
        k.look(win, true, ON);
        for _ in 0..5 {
            assert_eq!(k.look(win, true, With { again: true, ..ON }), Out::Pass);
        }
        assert_eq!(k.look(win, false, ON), Out::Start);
        // Win + E is Windows' own, also when the Windows key goes on repeating.
        k.look(win, true, ON);
        assert_eq!(k.look(e, true, With { win: true, ..ON }), Out::Pass);
        k.look(win, true, With { again: true, ..ON });
        assert_eq!((k.look(e, false, ON), k.look(win, false, ON)), (Out::Pass, Out::Pass));
        // Its release was lost on the lock screen: the next press counts again.
        k.look(win, true, ON);
        k.look(e, true, With { win: true, ..ON });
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
