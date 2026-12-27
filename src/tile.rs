// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Windows side by side: where each one goes, with the same room around it as a maximized one.
//!
//! Windows' own Snap puts them right at the edges and knows nothing of that room, so it is off meanwhile.

use crate::Shared;
use crate::config::TilingCfg;
use crate::float::Float;
use crate::gpu::Gpu;
use crate::worker::Event;
use crate::{fill, win};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

/// Left, top, right, bottom on the screen, px.
pub type Area = (i32, i32, i32, i32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spot {
    Fill,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}
/// What an arrow does with the window in front.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    To(Spot),
    /// Its old size and place.
    Back,
    Minimize,
}
use Spot::*;

impl Spot {
    /// Its part of what the bar, the dock and the strips leave free. `gap` is what stays between two.
    pub fn place(self, (l, t, r, b): Area, gap: i32) -> Area {
        // What is left over goes to the right and the bottom, so two halves and their gap are exactly all of it.
        let (w, h) = ((r - l - gap) / 2, (b - t - gap) / 2);
        let (x, y) = (l + w + gap, t + h + gap);
        match self {
            Fill => (l, t, r, b),
            Left => (l, t, l + w, b),
            Right => (x, t, r, b),
            TopLeft => (l, t, l + w, t + h),
            TopRight => (x, t, r, t + h),
            BottomLeft => (l, y, l + w, b),
            BottomRight => (x, y, r, b),
        }
    }
    /// Where a window goes that is let go of with the pointer here. `whole` is the monitor. The rest tells whether
    /// there is another monitor beyond the left, the right and the upper edge: it must stay easy to get there.
    pub fn at(
        (x, y): (i32, i32),
        (l, t, r, b): Area,
        scale: f32,
        (before, after, above): (bool, bool, bool),
    ) -> Option<Self> {
        let px = |v: f32| (v * scale) as i32;
        if x < l || x >= r || y < t || y >= b {
            return None;
        }
        let edge = |other: bool| if other { px(4.0) } else { px(12.0) };
        let (left, right) = (x < l + edge(before), x >= r - edge(after));
        // A corner is easier to hit when it is longer along the side than it is deep.
        let (top, bottom) = (y < t + (b - t) / 5, y >= b - (b - t) / 5);
        match (left, right) {
            (true, _) if top => Some(TopLeft),
            (true, _) if bottom => Some(BottomLeft),
            (true, _) => Some(Left),
            (_, true) if top => Some(TopRight),
            (_, true) if bottom => Some(BottomRight),
            (_, true) => Some(Right),
            // All of the menu bar, but for another monitor above.
            _ => (y < t + px(if above { 4.0 } else { 26.0 })).then_some(Fill),
        }
    }
    /// The free places beside it, for the windows to choose next.
    pub fn rest(self) -> &'static [Self] {
        match self {
            Fill => &[],
            Left => &[Right],
            Right => &[Left],
            TopLeft => &[BottomLeft, Right],
            TopRight => &[BottomRight, Left],
            BottomLeft => &[TopLeft, Right],
            BottomRight => &[TopRight, Left],
        }
    }
}
/// The same keys as Windows' Snap has, from where the window is now.
pub fn step(now: Option<Spot>, key: Arrow) -> Step {
    use Step::*;
    match (now, key) {
        (None | Some(Fill), Arrow::Left) => To(Left),
        (None | Some(Fill), Arrow::Right) => To(Right),
        (None, Arrow::Up) => To(Fill),
        (None, Arrow::Down) => Minimize,
        (Some(Fill), Arrow::Up) => To(Fill),
        (Some(Fill), Arrow::Down) => Back,
        (Some(Left), Arrow::Left) => To(Left),
        (Some(Right), Arrow::Right) => To(Right),
        // Back to the middle, on the way to the other side.
        (Some(Left), Arrow::Right) | (Some(Right), Arrow::Left) => Back,
        (Some(Left), Arrow::Up) => To(TopLeft),
        (Some(Left), Arrow::Down) => To(BottomLeft),
        (Some(Right), Arrow::Up) => To(TopRight),
        (Some(Right), Arrow::Down) => To(BottomRight),
        (Some(TopLeft | TopRight), Arrow::Up) => To(Fill),
        (Some(TopLeft), Arrow::Down) => To(Left),
        (Some(TopRight), Arrow::Down) => To(Right),
        (Some(BottomLeft), Arrow::Up) => To(Left),
        (Some(BottomRight), Arrow::Up) => To(Right),
        (Some(BottomLeft | BottomRight), Arrow::Down) => Minimize,
        (Some(TopLeft | TopRight), Arrow::Left) => To(TopLeft),
        (Some(TopLeft | TopRight), Arrow::Right) => To(TopRight),
        (Some(BottomLeft | BottomRight), Arrow::Left) => To(BottomLeft),
        (Some(BottomLeft | BottomRight), Arrow::Right) => To(BottomRight),
    }
}

static HOW: Mutex<Option<TilingCfg>> = Mutex::new(None);
/// None turns it off.
pub fn set(how: Option<TilingCfg>) {
    *HOW.lock().unwrap() = how;
}
pub fn how() -> Option<TilingCfg> {
    *HOW.lock().unwrap()
}
/// What is left of a place when some of them are turned off.
fn wanted(s: Spot, c: &TilingCfg) -> Option<Spot> {
    match s {
        Fill => c.top.then_some(Fill),
        TopLeft | BottomLeft if !c.corners => Some(Left),
        TopRight | BottomRight if !c.corners => Some(Right),
        _ => Some(s),
    }
}

/// A window on its way through the hands of the user.
#[derive(Default)]
pub struct Drag {
    /// Which one, and where it was at first.
    now: Option<(isize, Area)>,
    /// It can't be placed, or that was given up with Esc.
    not: bool,
    /// Since when nobody holds it though the button seems to be down.
    lost: Option<Instant>,
    spot: Option<Spot>,
    /// When a picture of it was last asked for.
    ready: Option<Instant>,
}
/// Whether it was moved, or None if it is made larger or smaller: then the edges across from the pointer stay where
/// they are. One that moves may get another size as well, as a terminal does that was just pulled off.
fn moved(from: Area, now: Area) -> Option<bool> {
    let same = |a: i32, b: i32| (a - b).abs() <= 2;
    let sized = !same(from.2 - from.0, now.2 - now.0) || !same(from.3 - from.1, now.3 - now.1);
    let holds = (same(from.0, now.0) || same(from.2, now.2)) && (same(from.1, now.1) || same(from.3, now.3));
    (!(sized && holds)).then_some((from.0, from.1) != (now.0, now.1))
}
/// Whether its upper edge was pushed up against the menu bar. `was` is where that was at first, and `free` where the room
/// below the bar begins.
fn pushed_up(top: i32, was: i32, free: i32, scale: f32) -> bool {
    top < free && top <= was - (4.0 * scale) as i32
}
impl Drag {
    /// Called again and again while the button is down, and once after that.
    pub fn look(&mut self, down: bool, at: (i32, i32)) {
        let Some(how) = how().filter(|h| h.drag) else {
            return self.end();
        };
        let Some((h, from)) = self.now else {
            if down && let Some(h) = win::in_hand() {
                (self.now, self.not) = (Some((h, fill::area(h))), !fill::can(h));
            }
            return;
        };
        if !down {
            let spot = self.spot;
            // The window glides over a picture of the screen, and the pane must not be in that.
            AT_ONCE.store(spot.is_some(), Relaxed);
            self.end();
            if let Some(s) = spot {
                // Until its program knows that the button is up it still follows the pointer.
                std::thread::spawn(move || {
                    let t = Instant::now();
                    while (win::in_hand() == Some(h) || SHOWN.load(Relaxed)) && t.elapsed().as_millis() < 300 {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    for _ in 0..3 {
                        let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
                    }
                    fill::dropped(h, s, from);
                });
            }
            return;
        }
        if !self.not {
            if win::is_in_hand(h) {
                self.lost = None;
            } else if self.lost.get_or_insert_with(Instant::now).elapsed().as_millis() < 80 {
                // Let go of in this very moment: the button is seen to be up with the next look.
                return;
            } else {
                // Esc ends it while the button is still down.
                self.not = true;
            }
        }
        let (whole, scale) = win::monitor_at(at);
        if !self.not && self.spot.is_none() {
            // Not yet, or not at all.
            if moved(from, fill::area(h)) != Some(true) {
                return;
            }
        }
        let next = (
            win::has_monitor((whole.0 - 2, at.1)),
            win::has_monitor((whole.2 + 1, at.1)),
            win::has_monitor((at.0, whole.1 - 2)),
        );
        let up = || !next.2 && pushed_up(fill::area(h).1, from.1, win::monitor_info(at).1.1, scale);
        let spot = Spot::at(at, whole, scale, next)
            .or_else(|| up().then_some(Fill))
            .filter(|_| !self.not)
            .and_then(|s| wanted(s, &how));
        if spot.is_some() && self.ready.is_none_or(|t| t.elapsed().as_millis() > 300) {
            // Its picture is there when it is let go of.
            self.ready = Some(Instant::now());
            crate::stage::soon(h);
        }
        if spot != self.spot {
            self.spot = spot;
            show(spot.map(|s| (fill::place_at(at, s), h)));
        }
    }
    fn end(&mut self) {
        if self.spot.is_some() {
            show(None);
        }
        *self = Self::default();
    }
}

/// Where the window would go, and the window itself; `Event::Tile` brings it to the main loop.
pub type Hint = Option<(Area, isize)>;
static PROXY: OnceLock<EventLoopProxy<Event>> = OnceLock::new();
/// Who shows the hints.
pub fn tell(proxy: &EventLoopProxy<Event>) {
    let _ = PROXY.set(proxy.clone());
}
/// Offers the other windows for what this one leaves free.
pub fn offer(h: isize, s: Spot) {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(Event::Beside(h, s));
    }
}
/// Shows where a window goes if it is let go of now.
fn show(to: Hint) {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(Event::Tile(to));
    }
}

/// The pane is on the screen, and is to go without fading.
static SHOWN: AtomicBool = AtomicBool::new(false);
static AT_ONCE: AtomicBool = AtomicBool::new(false);
/// How round the corners of the pane are, points.
pub const ROUND: f32 = 9.0;
/// How light the pane is, and how strong the line around it, which is there on the darkest one too.
pub fn tone(brightness: f32) -> (u8, f32) {
    let b = brightness.clamp(0.0, 1.0);
    ((b * 255.0).round() as u8, 0.1 + 0.44 * b)
}
/// A light pane where the window would go. It holds a live picture of what is behind it: one that is only half
/// see-through may look different on the monitor than in a screenshot (see `fade`).
pub struct Preview {
    pub float: Float,
    now: Hint,
    /// Opened then, but not to be seen before it has its picture: a still one would have the dragged window in it.
    waits: Option<Instant>,
    opacity: f32,
    brightness: f32,
}
impl Preview {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        Self {
            float: Float::new(gpu, window, hwnd).cleared(),
            now: None,
            waits: None,
            opacity: 0.0,
            brightness: 0.5,
        }
    }
    /// The window that is dragged. It isn't behind the pane.
    pub fn dragged(&self) -> isize {
        self.now.map_or(0, |n| n.1)
    }
    pub fn show(&mut self, gpu: &Gpu, sh: &Shared, to: Hint) {
        let Some((a, _)) = to else {
            return if self.waits.take().is_some() | AT_ONCE.swap(false, Relaxed) {
                self.float.close();
                SHOWN.store(false, Relaxed);
            } else {
                self.float.fade_out()
            };
        };
        if self.float.open && self.now == to {
            return;
        }
        (self.now, self.opacity) = (to, sh.cfg.tiling.opacity.clamp(0.0, 1.0));
        self.brightness = sh.cfg.tiling.brightness;
        let k = win::spot_of(a).scale;
        (self.float.scale, self.float.pace) = (k, 2.0);
        let size = egui::vec2((a.2 - a.0) as f32 / k, (a.3 - a.1) as f32 / k);
        self.float.show(gpu, sh, (a.0, a.1), size, size);
        self.waits = Some(Instant::now());
    }
    /// True while anything moves.
    pub fn tick(&mut self, gpu: &Gpu, dt: f32) -> bool {
        if !self.float.open && !self.float.fading() {
            SHOWN.store(false, Relaxed);
            if self.now.take().is_some() {
                // As large as the screen it would keep a lot of memory for nothing.
                self.float.shrink(gpu);
            }
            return false;
        }
        if let Some(t) = self.waits {
            if !self.float.fed {
                if t.elapsed().as_millis() < 250 {
                    return true;
                }
                self.float.still(gpu);
            }
            self.waits = None;
            self.draw(gpu);
            win::let_through(self.float.hwnd, true);
            self.float.appear_below(self.dragged());
            SHOWN.store(true, Relaxed);
        }
        if self.float.step(dt) || self.float.dirty {
            self.draw(gpu);
        }
        true
    }
    fn draw(&mut self, gpu: &Gpu) {
        let (pane, fade, opacity) = (self.float.pane(), self.float.fade(), self.opacity);
        let (grey, line) = tone(self.brightness);
        self.float.paint(gpu, |p| {
            let light = |c, a: f32| egui::Color32::from_gray(c).gamma_multiply(a * fade);
            p.rect_filled(pane, ROUND, light(grey, opacity));
            let edge = egui::Stroke::new(1.5, light(225, line));
            p.rect_stroke(pane, ROUND, edge, egui::StrokeKind::Inside);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: [Spot; 7] = [Fill, Left, Right, TopLeft, TopRight, BottomLeft, BottomRight];
    #[test]
    fn tiles_fill_the_room_with_the_same_gap_everywhere() {
        for work in [(5, 30, 1915, 1021), (2565, 31, 5110, 1380), (-1915, 0, -6, 1033)] {
            for gap in [0, 5, 12] {
                let of = |s: Spot| s.place(work, gap);
                assert_eq!(of(Fill), work);
                assert_eq!((of(Left).0, of(Right).2), (work.0, work.2));
                assert_eq!(of(Right).0 - of(Left).2, gap);
                assert_eq!(of(BottomLeft).1 - of(TopLeft).3, gap);
                assert_eq!((of(TopRight).1, of(BottomRight).3), (work.1, work.3));
                assert!(((of(Left).2 - of(Left).0) - (of(Right).2 - of(Right).0)).abs() <= 1);
                // A window and what is left beside it never lie over each other.
                for s in ALL {
                    for o in s.rest() {
                        let (a, b) = (of(s), of(*o));
                        assert!(a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1, "{s:?} {o:?}");
                    }
                }
            }
        }
    }
    #[test]
    fn edges_and_corners_mean_what_they_are() {
        let whole = (0, 0, 1920, 1080);
        let at = |p| Spot::at(p, whole, 1.0, (false, false, false));
        for (p, want) in [
            ((0, 500), Some(Left)),
            ((1919, 500), Some(Right)),
            ((0, 10), Some(TopLeft)),
            ((1919, 1079), Some(BottomRight)),
            ((960, 0), Some(Fill)),
            ((960, 25), Some(Fill)),
            ((300, 12), Some(Fill)),
            ((960, 40), None),
            // The dock is there.
            ((960, 1079), None),
            ((400, 500), None),
            ((-5, 500), None),
        ] {
            assert_eq!(at(p), want, "{p:?}");
        }
        // On the way to the monitor beside it.
        assert_eq!(Spot::at((1912, 500), whole, 1.0, (false, true, false)), None);
        assert_eq!(Spot::at((1918, 500), whole, 1.0, (false, true, false)), Some(Right));
    }
    #[test]
    fn arrows_lead_everywhere_and_back() {
        let go = |mut now: Option<Spot>, keys: &[Arrow]| {
            for k in keys {
                now = match step(now, *k) {
                    Step::To(s) => Some(s),
                    Step::Back => None,
                    Step::Minimize => panic!("minimized at {now:?}"),
                };
            }
            now
        };
        use Arrow as A;
        assert_eq!(go(None, &[A::Left]), Some(Left));
        assert_eq!(go(None, &[A::Left, A::Right]), None);
        assert_eq!(go(None, &[A::Right, A::Up]), Some(TopRight));
        assert_eq!(go(None, &[A::Right, A::Up, A::Left, A::Down]), Some(Left));
        assert_eq!(go(None, &[A::Up, A::Down]), None);
        assert_eq!(step(None, A::Down), Step::Minimize);
    }
    #[test]
    fn places_can_be_turned_off() {
        let all = TilingCfg::default();
        for s in ALL {
            assert_eq!(wanted(s, &all), Some(s));
        }
        let few = TilingCfg {
            top: false,
            corners: false,
            ..all
        };
        assert_eq!(wanted(Fill, &few), None);
        assert_eq!(
            (wanted(TopLeft, &few), wanted(BottomRight, &few)),
            (Some(Left), Some(Right))
        );
    }
    #[test]
    fn only_a_moved_window_is_placed() {
        let a = (100, 100, 900, 700);
        assert_eq!(moved(a, a), Some(false));
        assert_eq!(moved(a, (0, 90, 800, 690)), Some(true));
        assert_eq!(moved(a, (100, 100, 1000, 700)), None);
        assert_eq!(moved(a, (50, 100, 900, 700)), None);
        assert_eq!(moved(a, (40, 50, 900, 700)), None);
        // It got a letter shorter on its way, or came to a monitor of another scale.
        assert_eq!(moved(a, (110, 60, 905, 650)), Some(true));
        assert_eq!(moved(a, (2000, 100, 3200, 1000)), Some(true));
    }
    #[test]
    fn a_window_pushed_into_the_menu_bar_is_maximized() {
        // The bar ends at 30.
        assert!(pushed_up(29, 200, 30, 1.0) && pushed_up(-40, 30, 30, 1.0));
        // Right below it is a place like any other, and one that was just pulled off starts there.
        assert!(!pushed_up(30, 200, 30, 1.0) && !pushed_up(28, 30, 30, 1.0) && pushed_up(26, 30, 30, 1.0));
        // One that was that high before has to go up, not only to the side.
        assert!(!pushed_up(1, 1, 30, 1.0) && pushed_up(-11, 1, 30, 1.0));
        assert!(!pushed_up(54, 60, 60, 2.0) && pushed_up(52, 60, 60, 2.0));
    }
}
