// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Maximized windows leave room at the sides and keep their round corners.
//!
//! Strips at both edges of the screen are reserved like those of the bar and the dock, so whatever maximizes a window
//! leaves them free. Windows gives maximized windows square corners, whatever one asks for. So right after a window
//! was maximized it becomes a normal one of the same size; maximizing it again brings its old size back.
use crate::tile::{self, Spot};
use crate::win::{self, Display, Edge};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

type Area = (i32, i32, i32, i32);

static ON: AtomicBool = AtomicBool::new(false);
/// It glides there instead of jumping.
static GLIDE: AtomicBool = AtomicBool::new(true);
static KNOWN: LazyLock<Mutex<HashMap<isize, Known>>> = LazyLock::new(Default::default);

#[derive(Clone, Copy, Default)]
struct Known {
    /// Where it was before, and what it has been given since; both as the window counts, with its invisible borders.
    before: Option<Area>,
    filled: Option<Area>,
    /// Which part of the free room that is.
    spot: Option<Spot>,
    /// When it was told to go there; it may take a moment.
    told: Option<Instant>,
    /// Where it was before it was dragged to an edge.
    own: Option<(Area, Instant)>,
    /// Somebody is at it.
    busy: bool,
    /// It can't be changed, as windows of programs with administrator rights can't. It stays maximized.
    fixed: bool,
    /// How often it was changed since `since`: some programs insist on being maximized.
    times: u8,
    since: Option<Instant>,
}

impl Known {
    /// It was told a moment ago, or is about to be, and may not be there yet.
    fn on_its_way(&self) -> bool {
        self.told.is_some_and(|t| t.elapsed() < Duration::from_millis(400))
    }
}

/// What becomes of a window that was just maximized.
#[derive(PartialEq, Debug)]
enum Turn {
    Fill,
    Back(Area),
}
fn near(a: Area, b: Area) -> bool {
    [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3]
        .iter()
        .all(|d| d.abs() <= 10)
}
/// `normal` is where it was until now, and `room` all there is for it.
fn turn(k: &Known, normal: Area, room: Area) -> Turn {
    if let (Some(before), Some(filled), None | Some(Spot::Fill)) = (k.before, k.filled, k.spot)
        && near(normal, filled)
    {
        return Turn::Back(before);
    }
    if near(normal, room) {
        // It already opened that large, and nobody knows of another size.
        let (w, h) = (room.2 - room.0, room.3 - room.1);
        return Turn::Back((room.0 + w / 8, room.1 + h / 10, room.2 - w / 8, room.3 - h / 10));
    }
    Turn::Fill
}

/// Whether it fills the screen because of us.
pub fn filled(h: isize) -> bool {
    spot(h) == Some(Spot::Fill)
}
/// Which part of the free room it has because of us.
pub fn spot(h: isize) -> Option<Spot> {
    let k = KNOWN.lock().unwrap().get(&h).copied()?;
    (near(k.filled?, area(h)) || k.on_its_way()).then_some(k.spot.unwrap_or(Spot::Fill))
}

/// What a window that was given its place needs to get its own size back, also after we were started again.
#[derive(serde::Serialize, serde::Deserialize)]
struct Note {
    window: isize,
    program: String,
    before: Area,
    filled: Area,
    spot: Spot,
}
fn notes() -> std::path::PathBuf {
    crate::config::path().with_file_name("windows.json")
}
/// Writes it down a moment later, once for many changes.
fn remember() {
    static WAITS: AtomicBool = AtomicBool::new(false);
    if win::AWAY != 0 || WAITS.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(1500));
        WAITS.store(false, Relaxed);
        let all: Vec<_> = KNOWN.lock().unwrap().iter().map(|(h, k)| (*h, *k)).collect();
        let all: Vec<Note> = all
            .into_iter()
            .filter(|(h, _)| win::exists(*h))
            .filter_map(|(h, k)| {
                Some(Note {
                    window: h,
                    program: win::program_of(h),
                    before: k.before?,
                    filled: k.filled?,
                    spot: k.spot.unwrap_or(Spot::Fill),
                })
            })
            .collect();
        if let Ok(b) = serde_json::to_vec(&all) {
            let _ = std::fs::write(notes(), b);
        }
    });
}
/// Reads what the last run wrote down. A window's number may belong to another one by now, so its program counts too.
pub fn recall() {
    let old = std::fs::read(notes()).ok();
    let old: Vec<Note> = old.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    for n in old {
        if !win::exists(n.window) || win::program_of(n.window) != n.program {
            continue;
        }
        KNOWN.lock().unwrap().entry(n.window).or_insert(Known {
            before: Some(n.before),
            filled: Some(n.filled),
            spot: Some(n.spot),
            ..Default::default()
        });
    }
}
/// Whether it can be pulled off its place: it was given one, or has all of the free room anyway.
pub fn comes_off(h: isize) -> bool {
    spot(h).is_some() || win::frame(h).is_some_and(|f| near(f, monitor(h).1))
}

/// The room between two windows side by side, in points: as much as at the sides.
static ROOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
fn gap(scale: f32) -> i32 {
    (f32::from_bits(ROOM.load(Relaxed)) * scale).round() as i32
}
/// Where a part of the free room of the monitor at this point is.
pub fn place_at(at: (i32, i32), s: Spot) -> Area {
    let m = win::monitor_info(at);
    s.place(m.1, gap(m.2))
}
fn place_for(h: isize, s: Spot) -> Area {
    s.place(monitor(h).1, gap(win::scale_of(h)))
}

pub fn area(h: isize) -> Area {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(win::hwnd(h), &mut r) };
    (r.left, r.top, r.right, r.bottom)
}
/// The monitor of a window: all of it, and what the bar, the dock and the strips leave.
fn monitor(h: isize) -> (Area, Area) {
    let mut i = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GetMonitorInfoW(MonitorFromWindow(win::hwnd(h), MONITOR_DEFAULTTONEAREST), &mut i) };
    let of = |r: RECT| (r.left, r.top, r.right, r.bottom);
    (of(i.rcMonitor), of(i.rcWork))
}

/// Where a window goes when it is maximized or gets its old size back.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Way {
    /// What one sees of it, before and after.
    pub from: Area,
    pub to: Area,
    /// The same as the window counts, with its invisible borders.
    was: Area,
    set: Area,
    /// It goes to its part of the free room, not to a size of its own.
    pub grow: bool,
    /// Which part that is, and which it had.
    spot: Option<Spot>,
    had: Option<Spot>,
    /// Its own size and place, as the window counts.
    own: Area,
}
/// What is to become of a window.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Goal {
    /// All of the free room, or its own size if it has that already.
    Toggle,
    To(Spot),
    Back,
}
impl Way {
    pub fn back(self) -> Self {
        Self {
            from: self.to,
            to: self.from,
            was: self.set,
            set: self.was,
            grow: self.had.is_some(),
            spot: self.had,
            had: self.spot,
            own: self.own,
        }
    }
    /// It gets no smaller on its way.
    pub fn larger(&self) -> bool {
        let size = |a: Area| (a.2 - a.0, a.3 - a.1);
        let (a, b) = (size(self.from), size(self.to));
        self.grow && b.0 >= a.0 && b.1 >= a.1
    }
    pub fn fills(&self) -> bool {
        self.spot == Some(Spot::Fill)
    }
}
fn way_of(seen: Area, now: Area, work: Area, before: Option<Area>) -> Way {
    // The invisible borders are the same whatever its size is.
    let b = (now.0 - seen.0, now.1 - seen.1, now.2 - seen.2, now.3 - seen.3);
    let to = before.map_or(work, |o| (o.0 - b.0, o.1 - b.1, o.2 - b.2, o.3 - b.3));
    Way {
        from: seen,
        to,
        was: now,
        set: (to.0 + b.0, to.1 + b.1, to.2 + b.2, to.3 + b.3),
        grow: before.is_none(),
        spot: before.is_none().then_some(Spot::Fill),
        had: before.map(|_| Spot::Fill),
        own: before.unwrap_or(now),
    }
}
/// Which way it would go now, or None if that is up to Windows.
pub fn way(h: isize, goal: Goal) -> Option<Way> {
    if !can(h) {
        return None;
    }
    if goal != Goal::Toggle {
        return way_to(h, goal);
    }
    let known = KNOWN.lock().unwrap().get(&h).copied().unwrap_or_default();
    let (now, work) = (area(h), monitor(h).1);
    let seen = win::frame(h)?;
    let before = match (known.before, known.filled) {
        // From beside another window it gets all of the room first.
        (Some(_), Some(f)) if near(f, now) && known.spot.is_some_and(|s| s != Spot::Fill) => {
            return way_to(h, Goal::To(Spot::Fill));
        }
        (Some(b), Some(f)) if near(f, now) => Some(b),
        _ if near(seen, work) => match turn(&Known::default(), seen, work) {
            Turn::Back(b) => Some(b),
            Turn::Fill => None,
        },
        _ => None,
    };
    Some(way_of(seen, now, work, before))
}
fn way_to(h: isize, goal: Goal) -> Option<Way> {
    let k = KNOWN.lock().unwrap().get(&h).copied().unwrap_or_default();
    let (now, seen) = (area(h), win::frame(h)?);
    let there = k.filled.is_some_and(|f| near(f, now)) || k.on_its_way();
    let had = k.filled.filter(|_| there).map(|_| k.spot.unwrap_or(Spot::Fill));
    let own = match (k.before, k.own) {
        (Some(b), _) if there => b,
        (_, Some((o, t))) if t.elapsed() < Duration::from_secs(2) => o,
        _ => now,
    };
    let way = match goal {
        Goal::To(s) => way_of(seen, now, place_for(h, s), None),
        _ if had.is_none() => return None,
        _ => way_of(seen, now, monitor(h).1, Some(own)),
    };
    let spot = if let Goal::To(s) = goal { Some(s) } else { None };
    Some(Way { spot, had, own, ..way })
}
/// Notes where a window goes, so that the next key counts from there. It is told itself within this time.
pub fn plan(h: isize, w: &Way, within: Duration) {
    let mut all = KNOWN.lock().unwrap();
    let k = all.entry(h).or_default();
    (k.before, k.filled, k.spot) = if w.grow {
        (Some(w.own), Some(w.set), w.spot)
    } else {
        (None, None, None)
    };
    (k.told, k.own) = (Some(Instant::now() + within), None);
    drop(all);
    remember();
}
/// Gives it the size at the end of its way. Doesn't wait for the program.
pub fn arrive(h: isize, w: &Way) {
    plan(h, w, Duration::ZERO);
    let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
    let a = w.set;
    let _ = unsafe { SetWindowPos(win::hwnd(h), None, a.0, a.1, a.2 - a.0, a.3 - a.1, how) };
    if w.grow {
        std::thread::spawn(move || own_size(h, a));
    }
}
/// Terminals only take sizes that whole letters fit in. What such a window made of the size it was given is what
/// counts from then on, or it wouldn't be known as one that fills the screen.
fn own_size(h: isize, given: Area) {
    let (start, mut last) = (Instant::now(), (area(h), Instant::now()));
    while start.elapsed() < Duration::from_millis(1200) {
        std::thread::sleep(Duration::from_millis(20));
        let now = area(h);
        if now != last.0 {
            last = (now, Instant::now());
        }
        if last.1.elapsed() < Duration::from_millis(150) {
            continue;
        }
        let spot = KNOWN
            .lock()
            .unwrap()
            .get(&h)
            .filter(|k| k.filled == Some(given))
            .and_then(|k| k.spot);
        let now = match spot.and_then(|s| too_large(now, given, s)) {
            Some(to) => {
                place(h, to);
                area(h)
            }
            None if rounded(now, given) => now,
            None => continue,
        };
        if let Some(k) = KNOWN.lock().unwrap().get_mut(&h)
            && k.filled == Some(given)
        {
            k.filled = Some(now);
        }
        return;
    }
}
/// Some windows can't be as small as half a screen. Then they reach over their neighbour, not out of the screen.
fn too_large(now: Area, given: Area, s: Spot) -> Option<Area> {
    let (w, h) = (now.2 - now.0, now.3 - now.1);
    let (more, taller) = (w - (given.2 - given.0), h - (given.3 - given.1));
    if s == Spot::Fill || more.max(taller) <= 10 || (now.0 - given.0).abs() > 10 || (now.1 - given.1).abs() > 10 {
        return None;
    }
    let right = matches!(s, Spot::Right | Spot::TopRight | Spot::BottomRight);
    let bottom = matches!(s, Spot::BottomLeft | Spot::BottomRight);
    let x = if right { given.2 - w } else { given.0 };
    let y = if bottom { given.3 - h } else { given.1 };
    Some((x, y, x + w, y + h))
}
/// It has the size it was given, but for a letter or two.
fn rounded(now: Area, given: Area) -> bool {
    let less = |now: i32, given: i32| (-10..=60).contains(&(given - now));
    (now.0 - given.0).abs() <= 10
        && (now.1 - given.1).abs() <= 10
        && less(now.2 - now.0, given.2 - given.0)
        && less(now.3 - now.1, given.3 - given.1)
}
/// Maximizes a window or brings its old size back. False if Windows has to do it.
pub fn toggle(h: isize) -> bool {
    send(h, Goal::Toggle)
}
/// Lets a window go somewhere. False if Windows has to do it.
pub fn send(h: isize, goal: Goal) -> bool {
    let Some(w) = way(h, goal) else { return false };
    if !(GLIDE.load(Relaxed) && crate::stage::zoom(h, goal)) {
        arrive(h, &w);
    }
    true
}
/// It was dragged to an edge from where it was at first.
pub fn dropped(h: isize, s: Spot, first: Area) {
    {
        let mut all = KNOWN.lock().unwrap();
        let k = all.entry(h).or_default();
        // Dragged out of a tile without having come off, its own size is an older one.
        let older = k.before.filter(|_| k.filled.is_some_and(|f| near(f, first)));
        k.own = Some((older.unwrap_or(first), Instant::now()));
    }
    if send(h, Goal::To(s)) {
        tile::offer(h, s);
    }
}
/// The first place that is still free beside a window that goes there, and where that is.
pub fn free_beside(h: isize, s: Spot) -> Option<(Spot, Area)> {
    let (work, gap) = (monitor(h).1, gap(win::scale_of(h)));
    let others: Vec<(isize, Area)> = {
        let all = KNOWN.lock().unwrap();
        all.iter()
            .filter(|(o, k)| **o != h && k.spot.is_some_and(|s| s != Spot::Fill))
            .filter_map(|(o, k)| Some((*o, k.filled?)))
            .collect()
    };
    let taken: Vec<Area> = others
        .into_iter()
        .filter(|(o, f)| win::exists(*o) && !win::is_minimized(*o) && near(*f, area(*o)))
        .map(|o| o.1)
        .collect();
    free_of(s, work, gap, &taken)
}
fn free_of(s: Spot, work: Area, gap: i32, taken: &[Area]) -> Option<(Spot, Area)> {
    let over = |a: Area, b: Area| a.0.max(b.0) + 20 < a.2.min(b.2) && a.1.max(b.1) + 20 < a.3.min(b.3);
    s.rest()
        .iter()
        .map(|r| (*r, r.place(work, gap)))
        .find(|(_, a)| !taken.iter().any(|t| over(*a, *t)))
}
/// Tells a minimized window where it belongs beside another one before it is brought back, so that it goes straight
/// there. Returns what one will see of it, or None if it has to come back first.
pub fn ahead(h: isize, s: Spot, at: (i32, i32), seen: Option<Area>) -> Option<Area> {
    let w = win::hwnd(h);
    let (all, work) = monitor(h);
    if !(ON.load(Relaxed) && GLIDE.load(Relaxed))
        || !unsafe { IsIconic(w) }.as_bool()
        || work != win::monitor_info(at).1
        || KNOWN.lock().unwrap().get(&h).is_some_and(|k| k.fixed)
    {
        return None;
    }
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(w, &mut p) }.ok()?;
    if p.flags.contains(WPF_RESTORETOMAXIMIZED) {
        return None;
    }
    // Windows counts these from the corner of the room that bars leave.
    let (dx, dy, r) = (work.0 - all.0, work.1 - all.1, p.rcNormalPosition);
    let now = (r.left + dx, r.top + dy, r.right + dx, r.bottom + dy);
    let to = place_for(h, s);
    let set = with_borders(now, seen?, to)?;
    p.rcNormalPosition = RECT {
        left: set.0 - dx,
        top: set.1 - dy,
        right: set.2 - dx,
        bottom: set.3 - dy,
    };
    p.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
    p.flags = WPF_ASYNCWINDOWPLACEMENT;
    unsafe { SetWindowPlacement(w, &p) }.ok()?;
    let mut known = KNOWN.lock().unwrap();
    let k = known.entry(h).or_default();
    let own = k
        .before
        .filter(|_| k.filled.is_some_and(|f| near(f, now)))
        .unwrap_or(now);
    (k.before, k.filled, k.spot) = (Some(own), Some(set), Some(s));
    (k.told, k.own) = (Some(Instant::now()), None);
    Some(to)
}
/// A place with the invisible borders of a window around it. None if it was last seen somewhere else than it is.
fn with_borders(now: Area, seen: Area, to: Area) -> Option<Area> {
    let b = [seen.0 - now.0, seen.1 - now.1, now.2 - seen.2, now.3 - seen.3];
    b.iter()
        .all(|b| (0..=24).contains(b))
        .then_some((to.0 - b[0], to.1 - b[1], to.2 + b[2], to.3 + b[3]))
}
/// Puts a window that was chosen for a free place there, once it is open.
pub fn join(h: isize, s: Spot, at: (i32, i32)) {
    std::thread::spawn(move || {
        let t = Instant::now();
        while win::is_minimized(h) && t.elapsed() < Duration::from_millis(1000) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if win::is_maximized(h) {
            win::show(h, SW_RESTORE);
            std::thread::sleep(Duration::from_millis(60));
        }
        let (now, work) = (area(h), win::monitor_info(at).1);
        if monitor(h).1 != work {
            let (w, t) = (
                (now.2 - now.0).min(work.2 - work.0),
                (now.3 - now.1).min(work.3 - work.1),
            );
            place(h, (work.0, work.1, work.0 + w, work.1 + t));
        }
        if spot(h) == Some(s) {
            tile::offer(h, s);
            let given = KNOWN.lock().unwrap().get(&h).and_then(|k| k.filled);
            if let Some(g) = given {
                own_size(h, g);
            }
        } else {
            crate::stage::quick(h);
            if send(h, Goal::To(s)) {
                tile::offer(h, s);
            }
        }
    });
}
/// Where a window of this size goes when it is pulled off while the pointer is at `at` in its title bar: it stays
/// under the pointer, about as far along as before, and never with a button there that wasn't.
fn under_pointer(now: Area, (w, h): (i32, i32), at: (i32, i32)) -> Area {
    let (left, right) = (at.0 - now.0, now.2 - at.0);
    let along = (left as f32 / (now.2 - now.0).max(1) as f32 * w as f32) as i32;
    let x = along.max(left.min(w / 2)).min(w - right.min(w / 2));
    (at.0 - x, now.1, at.0 - x + w, now.1 + h)
}
/// Gives a window that fills the screen its old size under the pointer. False if that can't be done; otherwise it
/// has it when this returns, unless the program is slow.
pub fn pull_off(h: isize, at: (i32, i32)) -> bool {
    // Nobody may know its old size; then it gets a smaller one.
    let goal = if spot(h).is_some() {
        Goal::Back
    } else if comes_off(h) {
        Goal::Toggle
    } else {
        return false;
    };
    let Some(way) = way(h, goal) else {
        return false;
    };
    let size = (way.set.2 - way.set.0, way.set.3 - way.set.1);
    let to = under_pointer(area(h), size, at);
    arrive(h, &Way { set: to, ..way });
    // A terminal makes a size of its own out of it, so one that stays as it is counts, too.
    let (t, start) = (Instant::now(), way.was);
    let mut last = (start, t);
    while t.elapsed() < Duration::from_millis(500) {
        let now = area(h);
        if now != last.0 {
            last = (now, Instant::now());
        }
        if near(now, to) || (!near(now, start) && last.1.elapsed() > Duration::from_millis(30)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}
pub fn set_glide(on: bool) {
    GLIDE.store(on, Relaxed);
}
pub fn is_on() -> bool {
    ON.load(Relaxed)
}
/// Whether we can do it for this window: a usual one that isn't really maximized.
pub fn can(h: isize) -> bool {
    let w = win::hwnd(h);
    ON.load(Relaxed)
        && usual(w)
        && !unsafe { IsZoomed(w) }.as_bool()
        && !KNOWN.lock().unwrap().get(&h).is_some_and(|k| k.fixed)
}
fn usual(w: HWND) -> bool {
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32);
        !IsIconic(w).as_bool()
            && IsWindowVisible(w).as_bool()
            && style.contains(WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZEBOX)
            && GetAncestor(w, GA_ROOT) == w
    }
}
/// A usual window with a title bar that was maximized, not a game or a video that has the whole screen.
fn suits(h: isize) -> bool {
    let w = win::hwnd(h);
    unsafe { IsZoomed(w) }.as_bool() && usual(w)
}

/// Something about this window's size changed.
pub fn heard(h: isize) {
    if win::AWAY != 0 || !ON.load(Relaxed) || !suits(h) {
        return;
    }
    crate::zoom::maximized(h);
    {
        let mut all = KNOWN.lock().unwrap();
        if all.len() > 200 {
            all.retain(|h, _| win::exists(*h));
        }
        let k = all.entry(h).or_default();
        if k.busy || k.fixed {
            return;
        }
        if k.since.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            (k.since, k.times) = (Some(Instant::now()), 0);
        }
        k.times += 1;
        if k.times > 6 {
            k.fixed = true;
            return;
        }
        k.busy = true;
    }
    crate::config::detail(|| format!("{} was maximized by itself, without gliding", win::program_of(h)));
    // A program that doesn't answer only holds up this thread.
    std::thread::spawn(move || {
        let done = change(h);
        let mut all = KNOWN.lock().unwrap();
        let k = all.entry(h).or_default();
        k.busy = false;
        match done {
            Some((before, filled)) => {
                (k.before, k.filled, k.spot) = (before, filled, filled.map(|_| Spot::Fill));
            }
            None => k.fixed = win::exists(h),
        }
        drop(all);
        remember();
    });
}

/// Gives it its new place. Returns where it was and what it was given, or None if it can't be changed.
fn change(h: isize) -> Option<(Option<Area>, Option<Area>)> {
    let w = win::hwnd(h);
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(w, &mut p) }.ok()?;
    let (whole, work) = monitor(h);
    // Windows counts these from the corner of the part that is free.
    let (dx, dy) = (work.0 - whole.0, work.1 - whole.1);
    let r = p.rcNormalPosition;
    let normal = (r.left + dx, r.top + dy, r.right + dx, r.bottom + dy);
    let known = KNOWN.lock().unwrap().get(&h).copied().unwrap_or_default();
    let turn = turn(&known, normal, work);
    let to = match turn {
        Turn::Back(b) => b,
        // Most windows have invisible borders of seven pixels at 100 %; what is wrong with that is put right below.
        Turn::Fill => {
            let b = (7 * unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(w) } as i32 + 48) / 96;
            (work.0 - b, work.1, work.2 + b, work.3 + b)
        }
    };
    p.showCmd = SW_SHOWNOACTIVATE.0 as u32;
    p.flags = WINDOWPLACEMENT_FLAGS(0);
    p.rcNormalPosition = RECT {
        left: to.0 - dx,
        top: to.1 - dy,
        right: to.2 - dx,
        bottom: to.3 - dy,
    };
    unsafe { SetWindowPlacement(w, &p) }.ok()?;
    if win::is_maximized(h) {
        return None;
    }
    if turn != Turn::Fill {
        return Some((None, None));
    }
    // Whatever its borders are, what one sees has to end where the free part does.
    for wait in [0, 40, 160] {
        std::thread::sleep(Duration::from_millis(wait));
        if win::is_maximized(h) || win::is_minimized(h) {
            break;
        }
        let (a, Some(f)) = (area(h), win::frame(h)) else {
            break;
        };
        let off = (work.0 - f.0, work.1 - f.1, work.2 - f.2, work.3 - f.3);
        // Somebody moved it meanwhile.
        if [off.0, off.1, off.2, off.3].iter().any(|d| d.abs() > 40) {
            break;
        }
        if off != (0, 0, 0, 0) {
            place(h, (a.0 + off.0, a.1 + off.1, a.2 + off.2, a.3 + off.3));
        }
    }
    // From beside another window its own size is still that from before.
    let own = known.before.filter(|_| known.filled.is_some_and(|f| near(f, normal)));
    Some((own.or(Some(normal)), Some(area(h))))
}
fn place(h: isize, a: Area) {
    let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let _ = unsafe { SetWindowPos(win::hwnd(h), None, a.0, a.1, a.2 - a.0, a.3 - a.1, how) };
}

/// Every window that is maximized right now.
fn all_now() {
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> windows::core::BOOL {
        heard(h.0 as isize);
        true.into()
    }
    let _ = unsafe { EnumWindows(Some(each), LPARAM(0)) };
}
/// The free part of the screen changed: what filled it before fills it again.
fn fit() {
    std::thread::spawn(|| {
        // Windows tells everybody about the new size first.
        std::thread::sleep(Duration::from_millis(300));
        let all: Vec<(isize, Area, Spot)> = KNOWN
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(h, k)| Some((*h, k.filled?, k.spot.unwrap_or(Spot::Fill))))
            .collect();
        for (h, f, s) in all {
            if !win::exists(h) || win::is_minimized(h) || win::is_maximized(h) || !near(f, area(h)) {
                continue;
            }
            let (a, Some(v), work) = (area(h), win::frame(h), place_for(h, s)) else {
                continue;
            };
            place(
                h,
                (
                    a.0 + work.0 - v.0,
                    a.1 + work.1 - v.1,
                    a.2 + work.2 - v.2,
                    a.3 + work.3 - v.3,
                ),
            );
            if let Some(k) = KNOWN.lock().unwrap().get_mut(&h) {
                k.filled = Some(area(h));
            }
        }
    });
}

/// The strips at the sides, two for each monitor.
#[derive(Default)]
pub struct Sides {
    now: Vec<(Area, i32)>,
    strips: Vec<(isize, bool)>,
}
impl Sides {
    /// Called now and then; does something only when something changed. `room` is what is left free, in points.
    pub fn keep(&mut self, on: bool, tiles: Option<crate::config::TilingCfg>, room: f32, on_these: &[&Display]) {
        if win::AWAY != 0 {
            return;
        }
        let gap = room.to_bits();
        let other = ROOM.swap(gap, Relaxed) != gap && !self.now.is_empty();
        tile::set(tiles.filter(|_| on));
        let want: Vec<(Area, i32)> = if on {
            on_these
                .iter()
                .map(|d| (d.rect, (room * d.scale).round() as i32))
                .collect()
        } else {
            vec![]
        };
        let was = ON.swap(on, Relaxed);
        if want != self.now {
            self.close();
            for (d, (_, px)) in on_these.iter().zip(&want) {
                if *px == 0 {
                    continue;
                }
                let before = win::here(Some(d.spot()));
                for edge in [Edge::Left, Edge::Right] {
                    let Some(h) = win::strip() else { continue };
                    let mut registered = false;
                    win::reserve(h, edge, *px, &mut registered);
                    self.strips.push((h, registered));
                }
                win::here(before);
            }
            self.now = want;
            fit();
        } else if other {
            fit();
        }
        if on && !was {
            crate::zoom::start();
            all_now();
        }
    }
    pub fn close(&mut self) {
        for (h, mut registered) in self.strips.drain(..) {
            win::unreserve(h, &mut registered);
            let _ = unsafe { DestroyWindow(win::hwnd(h)) };
        }
        self.now.clear();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_keeps_its_borders_on_its_way_out_of_the_dock() {
        let to = (10, 40, 950, 1000);
        let at = |seen| super::with_borders((93, 100, 907, 707), seen, to);
        assert_eq!(at((100, 100, 900, 700)), Some((3, 40, 957, 1007)));
        assert_eq!(at((93, 100, 907, 707)), Some(to));
        // Where it was last seen isn't where it is: then nothing is known about them.
        assert_eq!(at((300, 100, 900, 700)), None);
        assert_eq!(at((80, 100, 900, 700)), None);
    }
    use super::*;
    #[test]
    fn only_free_places_are_offered() {
        let work = (5, 30, 1915, 1020);
        let of = |s: Spot| s.place(work, 5);
        let free = |s, taken: &[Spot]| {
            let t: Vec<Area> = taken.iter().map(|t| of(*t)).collect();
            free_of(s, work, 5, &t).map(|f| f.0)
        };
        assert_eq!(free(Spot::Left, &[]), Some(Spot::Right));
        assert_eq!(free(Spot::Left, &[Spot::Right]), None);
        assert_eq!(free(Spot::Left, &[Spot::TopRight]), None);
        assert_eq!(free(Spot::Fill, &[]), None);
        assert_eq!(free(Spot::TopLeft, &[]), Some(Spot::BottomLeft));
        assert_eq!(free(Spot::BottomLeft, &[Spot::TopLeft]), Some(Spot::Right));
        assert_eq!(free(Spot::TopLeft, &[Spot::BottomLeft, Spot::Right]), None);
        // What another one used to have doesn't count, only that there is one there now.
        assert_eq!(free(Spot::Right, &[Spot::Right]), Some(Spot::Left));
    }
    #[test]
    fn maximizing_twice_brings_the_old_size_back() {
        let room = (5, 30, 1915, 1020);
        let old = (200, 100, 1200, 800);
        let mut k = Known::default();
        assert_eq!(turn(&k, old, room), Turn::Fill);
        (k.before, k.filled) = (Some(old), Some((-2, 30, 1922, 1027)));
        assert_eq!(turn(&k, (-2, 30, 1922, 1027), room), Turn::Back(old));
        // Moved or resized since, it fills the screen again.
        assert_eq!(turn(&k, (300, 200, 1300, 900), room), Turn::Fill);
        // One that opened that large still gets smaller, and stays on its monitor.
        let Turn::Back(b) = turn(&Known::default(), (-2, 30, 1922, 1027), room) else {
            panic!("it can't get smaller")
        };
        assert!(b.0 > room.0 && b.1 > room.1 && b.2 < room.2 && b.3 < room.3);
    }
    #[test]
    fn what_cannot_be_that_small_stays_on_the_screen() {
        let given = (960, 30, 1915, 1020);
        assert_eq!(
            too_large((960, 30, 2160, 1020), given, Spot::Right),
            Some((715, 30, 1915, 1020))
        );
        let left = (5, 30, 955, 1020);
        assert_eq!(
            too_large((5, 30, 1205, 1020), left, Spot::Left),
            Some((5, 30, 1205, 1020))
        );
        assert_eq!(too_large(given, given, Spot::Right), None);
        // Somewhere else by now.
        assert_eq!(too_large((400, 30, 1600, 1020), given, Spot::Right), None);
    }
    #[test]
    fn a_terminal_may_round_its_size() {
        let given = (-2, 30, 1922, 1027);
        for (now, yes) in [
            (given, true),
            ((-2, 30, 1912, 1009), true),
            // Not there yet, moved, or another size altogether.
            ((200, 100, 1200, 800), false),
            ((100, 30, 2012, 1009), false),
            ((-2, 30, 1700, 1009), false),
        ] {
            assert_eq!(rounded(now, given), yes, "{now:?}");
        }
    }
    #[test]
    fn a_window_that_is_pulled_off_stays_under_the_pointer() {
        let (now, size) = ((-2, 30, 1922, 1028), (900, 600));
        for x in [0, 40, 300, 960, 1500, 1770, 1900] {
            let r = under_pointer(now, size, (x, 44));
            assert!(
                (r.2 - r.0, r.3 - r.1) == size && r.1 == 30 && r.0 <= x && x < r.2,
                "{x}: {r:?}"
            );
            // As far from the buttons as before, or in the middle.
            assert!(
                r.2 - x >= (now.2 - x).min(450) && x - r.0 >= (x - now.0).min(450),
                "{x}: {r:?}"
            );
        }
        assert_eq!(under_pointer(now, size, (960, 44)).0, 510);
    }
    #[test]
    fn there_and_back_is_the_same_way() {
        let (seen, now) = ((207, 100, 1093, 693), (200, 100, 1100, 700));
        let w = way_of(seen, now, (5, 30, 1915, 1020), None);
        assert_eq!((w.to, w.set, w.grow), ((5, 30, 1915, 1020), (-2, 30, 1922, 1027), true));
        let b = way_of(w.to, w.set, (5, 30, 1915, 1020), Some(now));
        assert_eq!(b, Way { had: b.had, ..w.back() });
        assert!(w.larger() && !b.larger());
        assert_eq!((b.to, b.set), (seen, now));
    }
    /// On a desktop of its own that is never shown.
    #[test]
    #[ignore]
    fn a_real_window_fills_the_room_and_comes_back() {
        use windows::Win32::System::StationsAndDesktops::*;
        use windows::core::w;
        std::thread::spawn(|| unsafe {
            let d = CreateDesktopW(
                w!("mac larp test"),
                None,
                None,
                DESKTOP_CONTROL_FLAGS(0),
                GENERIC_ALL.0,
                None,
            )
            .unwrap();
            SetThreadDesktop(d).unwrap();
            let w = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("Static"),
                w!("test"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                200,
                100,
                900,
                600,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let h = w.0 as isize;
            let first = area(h);
            for round in 0..3 {
                let _ = ShowWindow(w, SW_MAXIMIZE);
                assert!(suits(h));
                let (before, filled) = change(h).expect("it can be changed");
                let work = monitor(h).1;
                println!(
                    "{round}: was {before:?}, given {filled:?}, free {work:?}, now {:?}",
                    area(h)
                );
                assert!(!win::is_maximized(h) && before == Some(first) && near(area(h), work));
                KNOWN.lock().unwrap().insert(
                    h,
                    Known {
                        before,
                        filled,
                        ..Default::default()
                    },
                );
                assert!(super::filled(h));
                // Even where nothing is reserved it isn't a full-screen app.
                assert!(!win::fills(h, monitor(h).1));
                let _ = ShowWindow(w, SW_MAXIMIZE);
                assert_eq!(change(h), Some((None, None)));
                assert!(
                    !win::is_maximized(h) && area(h) == first,
                    "{:?}, not {first:?}",
                    area(h)
                );
                KNOWN.lock().unwrap().remove(&h);
            }
            // And without being maximized at all.
            ON.store(true, Relaxed);
            for _ in 0..3 {
                let there = way(h, Goal::Toggle).unwrap();
                assert!(there.grow);
                arrive(h, &there);
                assert!(super::filled(h) && near(win::frame(h).unwrap(), monitor(h).1));
                let back = way(h, Goal::Toggle).unwrap();
                assert_eq!(back, there.back());
                arrive(h, &back);
                assert_eq!(area(h), first);
            }
            // Side by side, from one part to the next, and back to what it was at first.
            for round in 0..2 {
                for s in [Spot::Left, Spot::TopLeft, Spot::BottomRight, Spot::Fill, Spot::Right] {
                    let w = way(h, Goal::To(s)).unwrap();
                    arrive(h, &w);
                    assert!(
                        super::spot(h) == Some(s) && near(win::frame(h).unwrap(), place_for(h, s)),
                        "{s:?}"
                    );
                }
                // Maximized from there it gets all of the room, and only then its own size.
                if round == 1 {
                    let w = way(h, Goal::Toggle).unwrap();
                    arrive(h, &w);
                    assert!(super::filled(h));
                }
                let w = way(h, Goal::Back).unwrap();
                arrive(h, &w);
                assert_eq!((area(h), super::spot(h)), (first, None));
                assert_eq!(way(h, Goal::Back), None);
            }
            // Told its place while it is minimized it comes back right there, and later to its own size.
            GLIDE.store(true, Relaxed);
            for s in [Spot::Left, Spot::BottomRight] {
                let seen = win::frame(h);
                let _ = ShowWindow(w, SW_MINIMIZE);
                assert_eq!(ahead(h, s, (300, 300), None), None);
                let to = ahead(h, s, (300, 300), seen).expect("it can be told");
                assert!(IsIconic(w).as_bool(), "it stays minimized");
                let _ = ShowWindow(w, SW_RESTORE);
                assert!(
                    super::spot(h) == Some(s) && near(win::frame(h).unwrap(), to) && to == place_for(h, s),
                    "{s:?}: {:?}, not {to:?}",
                    win::frame(h)
                );
                // Once more from there: its own size is still the first.
                let seen = win::frame(h);
                let _ = ShowWindow(w, SW_MINIMIZE);
                ahead(h, Spot::Right, (300, 300), seen).expect("it can be told again");
                let _ = ShowWindow(w, SW_RESTORE);
                let back = way(h, Goal::Back).unwrap();
                arrive(h, &back);
                assert_eq!((area(h), super::spot(h)), (first, None));
            }
            // Dragged to an edge it goes back to where it was before that.
            place(h, (0, 80, 900, 680));
            KNOWN.lock().unwrap().entry(h).or_default().own = Some((first, Instant::now()));
            let go = way(h, Goal::To(Spot::Left)).unwrap();
            arrive(h, &go);
            let go = way(h, Goal::Back).unwrap();
            arrive(h, &go);
            assert_eq!(area(h), first);
            // One that made itself smaller than it was told is still known, and comes back.
            let there = way(h, Goal::Toggle).unwrap();
            arrive(h, &there);
            let a = there.set;
            place(h, (a.0, a.1, a.2 - 14, a.3 - 19));
            assert!(!super::filled(h));
            std::thread::sleep(Duration::from_millis(500));
            assert!(super::filled(h));
            let back = way(h, Goal::Toggle).unwrap();
            assert!(!back.grow);
            arrive(h, &back);
            assert_eq!(area(h), first);
            ON.store(false, Relaxed);
            let _ = DestroyWindow(w);
        })
        .join()
        .unwrap();
    }
}
