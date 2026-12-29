// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Catches what would maximize a window before the window hears of it: the click on its button and the double click on
//! its title bar. Windows then has nothing to animate, and `fill` lets the window glide to its new size instead.
//!
//! Some programs draw their own buttons and don't say which is which. The first click on such a button goes through;
//! once the window was maximized by it, the place is known and the next one is caught.
//!
//! A window that fills the screen gets its old size back when it is dragged by its title bar. Windows only does that
//! for windows it has maximized itself. So the press is held back until it is clear what it is: a click is passed on
//! as it was, and once the pointer moves the window gets its size first, and then a press of its own to be dragged by.
use crate::{config, fill, stage, win};
use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::*;

type At = (i32, i32);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Button,
    Title,
    /// Something else at the top of a window, maybe a button the program drew itself.
    Other,
}
/// What the pointer is on.
#[derive(Clone, Copy, Debug)]
struct Spot {
    h: isize,
    kind: Kind,
    at: At,
    /// How far from the right edge and the top of its window, in points.
    off: (f32, f32),
    /// Its window fills the screen or a part of it by our doing.
    full: bool,
}
#[derive(PartialEq, Debug)]
enum Do {
    Pass,
    Swallow,
    Zoom(isize),
    /// It was only a click: the press that was held back and its release follow now.
    Click,
    /// The window comes off, and is dragged from now on.
    Pull(isize, At),
}
#[derive(Default)]
struct Mouse {
    spot: Option<Spot>,
    /// The window whose button is held down, unless the press has done its work already.
    armed: Option<Option<isize>>,
    /// The press that is held back: on which window, and where.
    held: Option<(isize, At)>,
    /// The last click on a title bar.
    last: Option<(isize, At, Instant)>,
}
fn close(a: At, b: At, px: i32) -> bool {
    (a.0 - b.0).abs() <= px && (a.1 - b.1).abs() <= px
}
impl Mouse {
    /// `twice` is how quickly and how closely two clicks must follow each other to be a double click.
    fn down(&mut self, at: At, now: Instant, twice: (Duration, i32)) -> Do {
        // Not looked at yet: then it is none of our business.
        let Some(s) = self.spot.filter(|s| close(s.at, at, 6)) else {
            return Do::Pass;
        };
        let last = self.last.take();
        match s.kind {
            Kind::Button => {
                self.armed = Some(Some(s.h));
                Do::Swallow
            }
            Kind::Title if last.is_some_and(|(h, a, t)| h == s.h && close(a, at, twice.1) && now - t <= twice.0) => {
                self.armed = Some(None);
                Do::Zoom(s.h)
            }
            Kind::Title => {
                self.last = Some((s.h, at, now));
                if s.full {
                    self.held = Some((s.h, at));
                    return Do::Swallow;
                }
                Do::Pass
            }
            Kind::Other => Do::Pass,
        }
    }
    /// `far` is how far the pointer may move and it still counts as a click.
    fn moved(&mut self, at: At, far: i32) -> Do {
        match self.held {
            Some((h, from)) if !close(from, at, far) => {
                (self.held, self.last) = (None, None);
                Do::Pull(h, from)
            }
            _ => Do::Pass,
        }
    }
    fn up(&mut self, at: At) -> Do {
        if self.held.take().is_some() {
            return Do::Click;
        }
        match self.armed.take() {
            None => Do::Pass,
            // Let go somewhere else, it doesn't count.
            Some(Some(h))
                if self
                    .spot
                    .is_some_and(|s| s.h == h && s.kind == Kind::Button && close(s.at, at, 12)) =>
            {
                Do::Zoom(h)
            }
            Some(_) => Do::Swallow,
        }
    }
}

/// The last click on something unknown, and where programs have their own buttons for this.
static CLICK: Mutex<Option<(isize, (f32, f32), Instant)>> = Mutex::new(None);
static LEARNED: Mutex<Vec<(String, Place)>> = Mutex::new(vec![]);
/// Where a button is: its middle, from the right edge and the top of its window, and how far it goes from there to
/// the sides and up and down.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
struct Place {
    at: (f32, f32),
    half: (f32, f32),
}
impl Place {
    /// All that is known is one point on it.
    fn around(at: (f32, f32)) -> Self {
        Self { at, half: (12.0, 14.0) }
    }
    fn has(&self, p: (f32, f32)) -> bool {
        (self.at.0 - p.0).abs() <= self.half.0 && (self.at.1 - p.1).abs() <= self.half.1
    }
}
/// Finds the maximize button among three that look as they do everywhere: a line, a square and a cross, evenly
/// spaced, in a picture of the right end of a title bar in shades of grey. `k` is how many pixels a point has.
fn three_buttons(px: &[u8], w: usize, k: f32) -> Option<Place> {
    let h = px.len() / w.max(1);
    let top = (3.0 * k) as usize;
    if h <= top + 8 {
        return None;
    }
    // The button under the pointer has a colour of its own, from top to bottom.
    let ink = |x: usize, y: usize| px[y * w + x].abs_diff(px[top * w + x]) > 45;
    // What stands together: left, right, top and bottom.
    let mut all: Vec<[usize; 4]> = vec![];
    let mut gap = usize::MAX;
    for x in 0..w {
        let rows: Vec<usize> = (top + 1..h).filter(|y| ink(x, *y)).collect();
        let (Some(a), Some(b)) = (rows.first(), rows.last()) else {
            gap = gap.saturating_add(1);
            continue;
        };
        match all.last_mut().filter(|_| gap <= 1) {
            Some(c) => *c = [c[0], x, c[2].min(*a), c[3].max(*b)],
            None => all.push([x, x, *a, *b]),
        }
        gap = 0;
    }
    let size = |c: &[usize; 4]| ((c[1] - c[0] + 1) as f32 / k, (c[3] - c[2] + 1) as f32 / k);
    let middle = |c: &[usize; 4]| ((c[0] + c[1] + 1) as f32 / 2.0 / k, (c[2] + c[3] + 1) as f32 / 2.0 / k);
    let usual = 6.0..=17.0;
    let [.., line, square, cross] = all.as_slice() else {
        return None;
    };
    let (a, b, c) = (size(line), size(square), size(cross));
    let (x, y, z) = (middle(line), middle(square), middle(cross));
    let (left, right) = (y.0 - x.0, z.0 - y.0);
    // There is nothing in the square but its edge, or that of a second one.
    let m = (2.5 * k) as usize;
    let inner = (square[0] + m..(square[1] + 1).saturating_sub(m))
        .flat_map(|x| (square[2] + m..(square[3] + 1).saturating_sub(m)).map(move |y| (x, y)));
    let (mut full, mut count) = (0, 0);
    for (x, y) in inner {
        count += 1;
        full += ink(x, y) as usize;
    }
    let fits = [a.0, b.0, b.1, c.0, c.1].iter().all(|v| usual.contains(v))
        && a.1 <= 3.5
        && (left - right).abs() <= 4.0
        && (26.0..=62.0).contains(&right)
        && (y.1 - z.1).abs() <= 3.0
        && (x.1 - y.1).abs() <= 8.0
        && count > 0
        && full * 5 <= count * 2;
    fits.then(|| Place {
        at: (w as f32 / k - y.0, y.1),
        // Not to the very end, where the next one starts.
        half: (right / 2.0 - 2.0, y.1.min(20.0)),
    })
}
/// Looks at the buttons of a window without asking it anything.
fn see_button(h: isize) -> Option<Place> {
    let f = win::frame(h)?;
    let k = win::spot_of(f).scale;
    let (w, tall) = (((160.0 * k) as i32).min(f.2 - f.0), ((46.0 * k) as i32).min(f.3 - f.1));
    if w < 60 || tall < 20 {
        return None;
    }
    let px = win::look_at(f.2 - w, f.1, w, tall)?;
    let grey: Vec<u8> = px
        .chunks_exact(4)
        .map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8)
        .collect();
    three_buttons(&grey, w as usize, k)
}
fn file() -> std::path::PathBuf {
    crate::config::path().with_file_name("buttons.json")
}
/// Remembered for good, or the first click after every start would look different.
fn learn(h: isize, place: Place) {
    let (exe, mut all) = (win::program_of(h), LEARNED.lock().unwrap());
    if exe.is_empty() || all.iter().any(|(e, o)| *e == exe && *o == place) {
        return;
    }
    config::detail(|| format!("the maximize button of {exe} is at {place:?}"));
    // The whole button is better than some points on it.
    all.retain(|(e, o)| *e != exe || !place.has(o.at));
    all.push((exe, place));
    // A program that was changed may leave places nobody needs any more.
    let much = all.len().saturating_sub(300);
    all.drain(..much);
    if win::AWAY == 0
        && let Ok(b) = serde_json::to_vec(&*all)
    {
        let _ = std::fs::write(file(), b);
    }
}
/// Asks what is under the pointer before it is clicked. On a thread of its own: some programs take their time.
fn ask(h: isize, at: At, off: (f32, f32)) {
    type Question = (isize, At, (f32, f32));
    static TO: std::sync::OnceLock<Mutex<std::sync::mpsc::SyncSender<Question>>> = std::sync::OnceLock::new();
    let to = TO.get_or_init(|| {
        let (to, all) = std::sync::mpsc::sync_channel::<Question>(1);
        std::thread::spawn(move || {
            let ui = crate::asks::Asks::new();
            let (mut last, mut seen) = (None, None::<(isize, Instant)>);
            while let Ok((h, at, off)) = all.recv() {
                let same = |l: &(isize, (f32, f32))| l.0 == h && (l.1.0 - off.0).abs() + (l.1.1 - off.1).abs() < 6.0;
                if seen.is_none_or(|(w, t)| w != h || t.elapsed() > Duration::from_millis(700)) {
                    seen = Some((h, Instant::now()));
                    if let Some(p) = see_button(h) {
                        learn(h, p);
                    }
                }
                if last.as_ref().is_some_and(same) || is_learned(h, off) {
                    continue;
                }
                last = Some((h, off));
                // These start to work for blind people when they are asked, and stay slow from then on.
                let slow = win::class(win::hwnd(h)).starts_with("Chrome_WidgetWin");
                if !slow && ui.as_ref().is_some_and(|u| u.maximizes(at)) {
                    learn(h, Place::around(off));
                }
            }
        });
        Mutex::new(to)
    });
    let _ = to.lock().unwrap().try_send((h, at, off));
}

/// A window was maximized all the same. If somebody just clicked in it, that was its button.
pub fn maximized(h: isize) {
    let click = CLICK.lock().unwrap().take();
    if let Some((w, off, t)) = click
        && w == h
        && t.elapsed() < Duration::from_millis(700)
        && !is_learned(h, off)
    {
        learn(h, Place::around(off));
    }
}
fn is_learned(h: isize, off: (f32, f32)) -> bool {
    let all = LEARNED.lock().unwrap();
    all.iter().any(|(_, o)| o.has(off)) && {
        let exe = win::program_of(h);
        all.iter().any(|(e, o)| *e == exe && o.has(off))
    }
}

thread_local! { static MOUSE: RefCell<Mouse> = RefCell::default(); }

/// Marks what this sends itself.
const OURS: usize = 0x6D61_636C;
/// How far a window that comes off is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pull {
    No,
    /// It is getting its size; the button is still down.
    Coming,
    /// The button was let go before that.
    LetGo,
    /// Its own press is on the way.
    Pressed,
}
static PULL: Mutex<Pull> = Mutex::new(Pull::No);
impl Pull {
    /// The button is let go. True if nobody else may hear of it: the press never went out.
    fn up(&mut self) -> bool {
        let quiet = matches!(self, Pull::Coming | Pull::LetGo);
        *self = if quiet { Pull::LetGo } else { Pull::No };
        quiet
    }
    /// The window has its size. True if it may be pressed on now.
    fn ready(&mut self) -> bool {
        let go = *self == Pull::Coming;
        *self = if go { Pull::Pressed } else { Pull::No };
        go
    }
}
/// Sends presses and releases of the left button where the pointer is.
fn send(down: &[bool]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    // With the buttons swapped, Windows takes the right one for the left.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let flags = |d: bool| match (d, swapped) {
        (true, false) => MOUSEEVENTF_LEFTDOWN,
        (false, false) => MOUSEEVENTF_LEFTUP,
        (true, true) => MOUSEEVENTF_RIGHTDOWN,
        (false, true) => MOUSEEVENTF_RIGHTUP,
    };
    let all: Vec<INPUT> = down
        .iter()
        .map(|&d| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags(d),
                    dwExtraInfo: OURS,
                    ..Default::default()
                },
            },
        })
        .collect();
    unsafe {
        SendInput(&all, size_of::<INPUT>() as i32);
    }
}
/// Presses the left button at one place and has the pointer back where it was at once.
fn press_at(at: At) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let (all, swapped) = unsafe {
        let of = |i| GetSystemMetrics(i);
        (
            (
                of(SM_XVIRTUALSCREEN),
                of(SM_YVIRTUALSCREEN),
                of(SM_CXVIRTUALSCREEN),
                of(SM_CYVIRTUALSCREEN),
            ),
            of(SM_SWAPBUTTON) != 0,
        )
    };
    let down = if swapped {
        MOUSEEVENTF_RIGHTDOWN
    } else {
        MOUSEEVENTF_LEFTDOWN
    };
    let go = |to: At, more: MOUSE_EVENT_FLAGS| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: share(to.0 - all.0, all.2),
                dy: share(to.1 - all.1, all.3),
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | more,
                dwExtraInfo: OURS,
                ..Default::default()
            },
        },
    };
    let none = MOUSE_EVENT_FLAGS(0);
    let list = [go(at, none), go(at, down), go(win::cursor(), none)];
    unsafe {
        SendInput(&list, size_of::<INPUT>() as i32);
    }
}
/// A place on the screens the way Windows wants to be told of it: the middle of that dot, out of 65536.
fn share(at: i32, of: i32) -> i32 {
    (((at as i64 * 2 + 1) * 65536) / (of.max(1) as i64 * 2)) as i32
}
/// The place nearest to `x` in `from..to` that the window can be moved by.
fn holds(x: i32, from: i32, to: i32, by: impl Fn(i32) -> bool) -> Option<i32> {
    (0..=(to - from) / 12)
        .flat_map(|n| [x - n * 12, x + n * 12])
        .filter(|x| (from..to).contains(x))
        .find(|&x| by(x))
}
/// On a thread of its own: every movement of the mouse waits for the one that listens. `at` is where it was pressed.
fn pull(h: isize, at: At) {
    *PULL.lock().unwrap() = Pull::Coming;
    std::thread::spawn(move || {
        if win::foreground() != h {
            win::activate(h);
        }
        let t = Instant::now();
        fill::pull_off(h, at);
        // The pointer has gone on meanwhile, and with another size there may be a tab where the title bar was.
        let a = fill::area(h);
        let title = |x| stage::hit(h, (x, at.1)).is_some_and(|c| c.0 == HTCAPTION);
        let hold = holds(at.0, a.0, a.2, title);
        crate::config::detail(|| {
            format!(
                "pulled {h} off in {} ms, held at {hold:?} for {at:?}",
                t.elapsed().as_millis()
            )
        });
        let go = PULL.lock().unwrap().ready();
        if go {
            press_at((hold.unwrap_or(at.0), at.1));
            // Let go in the very moment the press went out, nobody would end the dragging.
            std::thread::sleep(Duration::from_millis(30));
            if *PULL.lock().unwrap() == Pull::No {
                send(&[false]);
            }
        }
    });
}

fn look(at: At) -> Option<Spot> {
    let h = unsafe { GetAncestor(WindowFromPoint(POINT { x: at.0, y: at.1 }), GA_ROOT) }.0 as isize;
    if h == 0 || !fill::can(h) {
        return None;
    }
    let (code, right, down) = stage::hit(h, at)?;
    let kind = match code {
        HTMAXBUTTON => Kind::Button,
        HTCAPTION => Kind::Title,
        HTCLIENT if is_learned(h, (right, down)) => Kind::Button,
        _ => Kind::Other,
    };
    if kind == Kind::Button {
        stage::soon(h);
    } else if code == HTCLIENT && right < 150.0 {
        if down < 45.0 {
            ask(h, at, (right, down));
        }
        // Should this be its button, Windows' own animation must not play either.
        stage::calm(h, 250);
    }
    Some(Spot {
        h,
        kind,
        at,
        off: (right, down),
        full: kind == Kind::Title && fill::comes_off(h),
    })
}

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let m = w.0 as u32;
        let ours = code == HC_ACTION as i32 && (*(l.0 as *const MSLLHOOKSTRUCT)).dwExtraInfo == OURS;
        if code == HC_ACTION as i32 && !ours && matches!(m, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE) {
            let p = (*(l.0 as *const MSLLHOOKSTRUCT)).pt;
            if m == WM_LBUTTONUP && PULL.lock().unwrap().up() {
                return LRESULT(1);
            }
            let at = (p.x, p.y);
            // Taken out while in use: asking a window something may let the next click in here.
            let what = MOUSE.with(|s| {
                let Ok(mut s) = s.try_borrow_mut() else {
                    return Do::Pass;
                };
                if m == WM_LBUTTONUP {
                    return s.up(at);
                }
                if m == WM_MOUSEMOVE {
                    return s.moved(at, GetSystemMetrics(SM_CXDRAG).max(4));
                }
                let twice = (
                    Duration::from_millis(GetDoubleClickTime() as u64),
                    GetSystemMetrics(SM_CXDOUBLECLK).max(4),
                );
                let what = s.down(at, Instant::now(), twice);
                // It is maximized when the button is let go: until then its picture can be there.
                if let Some(o) = s.spot.filter(|o| what == Do::Swallow && o.kind == Kind::Button) {
                    stage::soon(o.h);
                }
                if let Some(o) = s.spot.filter(|_| what == Do::Pass) {
                    match o.kind {
                        Kind::Other => *CLICK.lock().unwrap() = Some((o.h, o.off, Instant::now())),
                        // Perhaps the first of two.
                        _ => stage::soon(o.h),
                    }
                }
                what
            });
            match what {
                Do::Pass => {}
                Do::Swallow => return LRESULT(1),
                Do::Click => {
                    // Not from in here: it would wait for itself.
                    std::thread::spawn(|| send(&[true, false]));
                    return LRESULT(1);
                }
                Do::Pull(h, from) => pull(h, from),
                Do::Zoom(h) => {
                    if GetForegroundWindow().0 as isize != h {
                        win::activate(h);
                    }
                    fill::toggle(h);
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Listens for as long as the program runs. The mouse is only listened to while it is at the top of a window.
pub fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if win::AWAY != 0 {
        return;
    }
    ONCE.call_once(|| {
        if let Some(v) = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            *LEARNED.lock().unwrap() = v;
        }
        fill::recall();
        let _ = std::thread::Builder::new().name("zoom".into()).spawn(run);
    });
}
fn run() {
    let mut hook: Option<HHOOK> = None;
    let mut before = (At::default(), Instant::now());
    let mut drag = crate::tile::Drag::default();
    unsafe {
        // Clicks wait for this thread while it listens.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        loop {
            MsgWaitForMultipleObjects(None, false, if fill::is_on() { 12 } else { 250 }, QS_ALLINPUT);
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let at = (p.x, p.y);
            let down = win::left_down();
            drag.look(down, at);
            // Something is being dragged.
            if down
                || MOUSE.with_borrow(|s| s.held.is_some())
                || matches!(*PULL.lock().unwrap(), Pull::Coming | Pull::Pressed)
            {
                continue;
            }
            // Where nothing moves, windows needn't be asked all the time.
            if at == before.0 && before.1.elapsed() < Duration::from_millis(60) {
                continue;
            }
            before = (at, Instant::now());
            let spot = if fill::is_on() { look(at) } else { None };
            let held = MOUSE.with_borrow_mut(|s| {
                s.spot = spot;
                s.armed.is_some()
            });
            if spot.is_some() && hook.is_none() {
                hook = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0).ok();
            } else if spot.is_none()
                && !held
                && let Some(h) = hook.take()
            {
                let _ = UnhookWindowsHookEx(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_that_comes_off_is_held_by_its_title_bar() {
        // Where it was pressed, if that is still title bar, or else the nearest place that is.
        assert_eq!(holds(300, 0, 900, |_| true), Some(300));
        assert_eq!(holds(300, 0, 900, |x| x > 340), Some(348));
        assert_eq!(holds(300, 0, 900, |x| x < 290), Some(288));
        assert_eq!(holds(300, 0, 900, |_| false), None);
        // Windows makes the same dot of it again, on any size of all screens together.
        for of in [1366, 1920, 3840, 5760] {
            for at in [0, 1, 777, of - 1] {
                assert_eq!(share(at, of) as i64 * of as i64 / 65536, at as i64, "{at} of {of}");
            }
        }
    }
    const TWICE: (Duration, i32) = (Duration::from_millis(500), 4);
    fn on(kind: Kind) -> Mouse {
        Mouse {
            spot: Some(Spot {
                h: 7,
                kind,
                at: (100, 10),
                off: (60.0, 10.0),
                full: false,
            }),
            ..Default::default()
        }
    }
    #[test]
    fn its_button_counts_when_let_go_on_it() {
        let (mut m, t) = (on(Kind::Button), Instant::now());
        assert_eq!(m.down((101, 10), t, TWICE), Do::Swallow);
        assert_eq!(m.up((103, 11)), Do::Zoom(7));
        assert_eq!(m.up((103, 11)), Do::Pass);
        // Let go elsewhere, the window still hears nothing of it.
        assert_eq!(m.down((101, 10), t, TWICE), Do::Swallow);
        m.spot = None;
        assert_eq!(m.up((400, 300)), Do::Swallow);
    }
    #[test]
    fn a_title_bar_needs_two_quick_clicks_in_one_place() {
        let (mut m, t) = (on(Kind::Title), Instant::now());
        let ms = |n| t + Duration::from_millis(n);
        assert_eq!((m.down((100, 10), t, TWICE), m.up((100, 10))), (Do::Pass, Do::Pass));
        assert_eq!(m.down((101, 10), ms(200), TWICE), Do::Zoom(7));
        assert_eq!(m.up((101, 10)), Do::Swallow);
        // A third click is a first one again, and too late or too far away is none.
        assert_eq!(m.down((101, 10), ms(300), TWICE), Do::Pass);
        assert_eq!(m.down((101, 10), ms(900), TWICE), Do::Pass);
        assert_eq!(m.down((106, 10), ms(1000), TWICE), Do::Pass);
    }
    #[test]
    fn a_full_window_comes_off_when_it_is_dragged() {
        let t = Instant::now();
        let full = || {
            let mut m = on(Kind::Title);
            m.spot.as_mut().unwrap().full = true;
            m
        };
        // A click stays a click, and two are still a double click.
        let mut m = full();
        assert_eq!(m.down((100, 10), t, TWICE), Do::Swallow);
        assert_eq!((m.moved((102, 11), 4), m.up((102, 11))), (Do::Pass, Do::Click));
        assert_eq!(m.down((101, 10), t + Duration::from_millis(200), TWICE), Do::Zoom(7));
        assert_eq!(m.up((101, 10)), Do::Swallow);
        // Once it is off the rest is up to Windows.
        let mut m = full();
        assert_eq!(m.down((100, 10), t, TWICE), Do::Swallow);
        assert_eq!(
            (m.moved((100, 18), 4), m.moved((100, 30), 4)),
            (Do::Pull(7, (100, 10)), Do::Pass)
        );
        assert_eq!(m.up((100, 30)), Do::Pass);
        // Any other window is dragged as ever.
        let mut m = on(Kind::Title);
        assert_eq!(
            (m.down((100, 10), t, TWICE), m.moved((100, 40), 4)),
            (Do::Pass, Do::Pass)
        );
    }
    #[test]
    fn a_button_that_is_let_go_never_stays_down() {
        // In time: the press goes out, and the release after it.
        let mut p = Pull::Coming;
        assert!(p.ready() && p == Pull::Pressed && !p.up() && p == Pull::No);
        // Too early: neither of them.
        let mut p = Pull::Coming;
        assert!(p.up() && !p.ready() && p == Pull::No);
        assert!(!p.up() && p == Pull::No);
    }
    #[test]
    fn everything_else_is_left_alone() {
        let t = Instant::now();
        let mut m = on(Kind::Other);
        assert_eq!((m.down((100, 10), t, TWICE), m.up((100, 10))), (Do::Pass, Do::Pass));
        // The pointer has moved on since it was looked at.
        assert_eq!(on(Kind::Button).down((130, 10), t, TWICE), Do::Pass);
        let p = Place::around((42.0, 12.0));
        assert!(p.has((46.0, 18.0)) && !p.has((70.0, 12.0)));
    }
    /// The right end of a title bar with a line, a square and a cross, drawn `k` times as large.
    fn title(k: usize, apart: usize, hover: bool, what: &str) -> (Vec<u8>, usize) {
        let (w, h) = (160 * k, 46 * k);
        let mut px = vec![24u8; w * h];
        let mut dot = |x: usize, y: usize, v: u8| {
            for i in 0..k * k {
                px[(y * k + i / k) * w + x * k + i % k] = v;
            }
        };
        let at = |n: usize| (155 - apart / 2).saturating_sub(n * apart);
        if hover {
            (at(1) + 5 - apart / 2..at(1) + 5 + apart / 2).for_each(|x| (0..32).for_each(|y| dot(x, y, 60)));
        }
        for (n, c) in what.chars().rev().enumerate() {
            for (i, j) in (0..100).map(|i| (i % 10, i / 10)) {
                let on = match c {
                    '-' => j == 5,
                    'o' => i == 0 || i == 9 || j == 0 || j == 9,
                    // Two squares, one behind the other.
                    '8' => {
                        (j == 2 || j == 9 || i == 0 || i == 7) && i < 8 && j > 1 || (j == 0 || i == 9) && i > 1 && j < 8
                    }
                    'x' => i == j || i + j == 9,
                    '#' => true,
                    _ => false,
                };
                if on {
                    dot(at(n) + i, 11 + j, 230);
                }
            }
        }
        (px, w)
    }
    /// PICTURE=…: grey dots of the right end of a title bar, WIDE of them in a row.
    #[test]
    #[ignore]
    fn see() {
        let px = std::fs::read(std::env::var("PICTURE").unwrap()).unwrap();
        let w = std::env::var("WIDE").unwrap().parse().unwrap();
        println!("SEEN {:?}", three_buttons(&px, w, 1.0));
    }
    #[test]
    fn the_whole_button_is_known_before_the_first_click() {
        for k in [1, 2] {
            for (apart, hover) in [(46, false), (46, true), (36, true)] {
                for what in ["-ox", "-8x", "#-ox"] {
                    let (px, w) = title(k, apart, hover, what);
                    let p = three_buttons(&px, w, k as f32);
                    let p = p.unwrap_or_else(|| panic!("{what}, {apart} apart, {k} times as large"));
                    let mid = apart as f32 * 1.5;
                    for (x, yes) in [(0.0, true), (0.4, true), (-0.4, true), (0.6, false), (-0.6, false)] {
                        assert_eq!(p.has((mid + x * apart as f32, 16.0)), yes, "{x}: {p:?}");
                    }
                }
            }
        }
        // Anything else is none.
        for what in ["", "ox", "xox", "-#x", "-xo-", "oox", "-o"] {
            let (px, w) = title(1, 46, false, what);
            assert_eq!(three_buttons(&px, w, 1.0), None, "{what}");
        }
    }
}
