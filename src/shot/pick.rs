// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Choosing what is in the picture: an area that is dragged, a window or a whole screen that is pointed at. Everything here is in
//! pixels of the whole desktop.
use egui::epaint::RectShape;
use egui::{Color32, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, TextureId, pos2, vec2};
use std::sync::Arc;

/// Left, top, right and bottom.
pub type Area = (i32, i32, i32, i32);

/// A window that can be chosen, from the front to the back.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub window: isize,
    pub area: Area,
    /// How round its corners are.
    pub round: i32,
    pub shape: Shape,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// All of it.
    Whole,
    /// Clicks go through some of it, like the strip a dock lies in, so it has yet to be looked at what can be seen.
    Unknown,
    /// How solid every pixel of its area is.
    Drawn(Arc<Vec<u8>>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Space,
    Shift,
    Alt,
    Escape,
}

/// What is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Mode {
    #[default]
    Area,
    Window,
    Screen,
}

/// What came of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Area(Area),
    Window(Target, bool),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    from: (i32, i32),
    to: (i32, i32),
    /// The monitor it began on, which it doesn't leave.
    within: Area,
    /// Where the pointer was when Shift went down, and which direction is locked since then.
    shift: Option<((i32, i32), Option<Lock>)>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lock {
    /// Only the width changes.
    Wide,
    High,
}

pub struct Pick {
    pub at: (i32, i32),
    pub mode: Mode,
    pub targets: Vec<Target>,
    screens: Vec<Area>,
    drag: Option<Drag>,
    space: bool,
    alt: bool,
    shift: bool,
}

/// Less than this is a click, not an area.
const LEAST: i32 = 3;
/// How far the pointer goes before Shift knows which direction is meant.
const SURE: i32 = 3;

pub fn holds(a: Area, p: (i32, i32)) -> bool {
    p.0 >= a.0 && p.0 < a.2 && p.1 >= a.1 && p.1 < a.3
}
pub fn both(a: Area, b: Area) -> Option<Area> {
    let r = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    (r.0 < r.2 && r.1 < r.3).then_some(r)
}

/// The windows that cover something of this one.
pub fn in_front<'a>(all: &'a [Target], t: &'a Target) -> impl Iterator<Item = &'a Target> {
    all.iter()
        .take_while(move |o| *o != t)
        .filter(|o| o.shape != Shape::Unknown && both(o.area, t.area).is_some())
}

impl Pick {
    pub fn new(at: (i32, i32), mode: Mode, screens: Vec<Area>, targets: Vec<Target>) -> Self {
        Self {
            at,
            mode,
            targets,
            screens,
            drag: None,
            space: false,
            alt: false,
            shift: false,
        }
    }
    /// What would be in the picture now.
    pub fn area(&self) -> Option<Area> {
        let d = self.drag?;
        let r = if self.alt {
            // From the middle outwards.
            let (w, h) = ((d.to.0 - d.from.0).abs(), (d.to.1 - d.from.1).abs());
            (d.from.0 - w, d.from.1 - h, d.from.0 + w, d.from.1 + h)
        } else {
            let (a, b) = (d.from, d.to);
            (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
        };
        both(r, d.within)
    }
    /// The window that is pointed at.
    pub fn target(&self) -> Option<&Target> {
        self.targets
            .iter()
            .find(|t| t.shape != Shape::Unknown && holds(t.area, self.at))
            .filter(|_| self.mode == Mode::Window)
    }
    /// The monitor the pointer is on.
    fn screen(&self) -> Option<Area> {
        self.screens.iter().copied().find(|s| holds(*s, self.at))
    }
    /// Now it is known what can be seen of a window; nothing at all, maybe.
    pub fn known(&mut self, window: isize, t: Option<Target>) {
        let at = self
            .targets
            .iter()
            .position(|o| o.window == window && o.shape == Shape::Unknown);
        match (at, t) {
            (Some(i), Some(t)) => self.targets[i] = t,
            (Some(i), None) => {
                self.targets.remove(i);
            }
            _ => {}
        }
    }
    pub fn moved(&mut self, to: (i32, i32)) {
        let by = (to.0 - self.at.0, to.1 - self.at.1);
        self.at = to;
        let Some(d) = &mut self.drag else { return };
        if self.space {
            // All of it moves, but stays on its monitor.
            let r = (
                d.from.0.min(d.to.0),
                d.from.1.min(d.to.1),
                d.from.0.max(d.to.0),
                d.from.1.max(d.to.1),
            );
            let keep = |by: i32, lo: i32, hi: i32, a: i32, b: i32| by.clamp((lo - a).min(0), (hi - b).max(0));
            let x = keep(by.0, d.within.0, d.within.2, r.0, r.2);
            let y = keep(by.1, d.within.1, d.within.3, r.1, r.3);
            d.from = (d.from.0 + x, d.from.1 + y);
            d.to = (d.to.0 + x, d.to.1 + y);
            return;
        }
        let end = (to.0.clamp(d.within.0, d.within.2), to.1.clamp(d.within.1, d.within.3));
        if let Some((since, lock)) = &mut d.shift {
            let (x, y) = ((to.0 - since.0).abs(), (to.1 - since.1).abs());
            if lock.is_none() && x.max(y) >= SURE {
                *lock = Some(if x >= y { Lock::Wide } else { Lock::High });
            }
            match lock {
                Some(Lock::Wide) => d.to.0 = end.0,
                Some(Lock::High) => d.to.1 = end.1,
                None => {}
            }
        } else {
            d.to = end;
        }
    }
    pub fn pressed(&mut self) {
        if self.mode != Mode::Area {
            return;
        }
        if let Some(within) = self.screen() {
            let shift = self.shift.then_some((self.at, None));
            let (from, to) = (self.at, self.at);
            self.drag = Some(Drag {
                from,
                to,
                within,
                shift,
            });
        }
    }
    pub fn released(&mut self) -> Option<Done> {
        match self.mode {
            Mode::Window => return self.target().cloned().map(|t| Done::Window(t, !self.alt)),
            Mode::Screen => return self.screen().map(Done::Area),
            Mode::Area => {}
        }
        let area = self.area();
        self.drag = None;
        // A click by mistake is no picture; it goes on.
        area.filter(|a| a.2 - a.0 >= LEAST && a.3 - a.1 >= LEAST)
            .map(Done::Area)
    }
    pub fn key(&mut self, k: Key, down: bool) -> Option<Done> {
        match k {
            Key::Escape if down => return Some(Done::Cancelled),
            Key::Escape => {}
            // While dragging it moves the area, otherwise it changes between areas and windows.
            Key::Space => {
                if down && !self.space && self.drag.is_none() {
                    self.mode = if self.mode == Mode::Window {
                        Mode::Area
                    } else {
                        Mode::Window
                    };
                } else {
                    self.space = down && self.drag.is_some();
                    self.anew();
                }
            }
            Key::Shift => {
                if self.shift != down {
                    self.shift = down;
                    self.anew();
                }
            }
            Key::Alt => self.alt = down,
        }
        None
    }
    /// Shift counts from here on; without it the corner is at the pointer again.
    fn anew(&mut self) {
        let (at, on, space) = (self.at, self.shift, self.space);
        let Some(d) = &mut self.drag else { return };
        d.shift = on.then_some((at, None));
        if !on && !space {
            self.moved(at);
        }
    }

    /// Draws what one monitor shows on top of its picture, which is `still`. `z` is how large things are there,
    /// and `accent` the colour of what is pointed at.
    pub fn paint(&self, p: &Painter, still: Option<TextureId>, screen: Area, z: f32, accent: Color32) {
        let spot = |x: i32, y: i32| pos2((x - screen.0) as f32, (y - screen.1) as f32);
        let rect = |a: Area| Rect::from_min_max(spot(a.0, a.1), spot(a.2, a.3));
        if let Some(t) = self.target() {
            let r = rect(t.area);
            p.rect_filled(r, t.round as f32, accent.gamma_multiply(0.33));
            // What lies in front of it is not part of it, and looks as before.
            let Some(still) = still else { return };
            let size = rect(screen).size();
            for f in in_front(&self.targets, t) {
                let r = rect(f.area);
                let uv = Rect::from_min_max((r.min.to_vec2() / size).to_pos2(), (r.max.to_vec2() / size).to_pos2());
                p.add(RectShape::filled(r, f.round as f32, Color32::WHITE).with_texture(still, uv));
            }
            return;
        }
        match self.mode {
            Mode::Window => return,
            Mode::Screen => {
                if holds(screen, self.at) {
                    let r = rect(screen);
                    p.rect_filled(r, 0.0, accent.gamma_multiply(0.12));
                    p.rect_stroke(r, 0.0, Stroke::new(4.0 * z, accent), StrokeKind::Inside);
                }
                return;
            }
            Mode::Area => {}
        }
        if let Some(a) = self.area() {
            let r = rect(a);
            p.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(120, 120, 120, 46));
            let line = z.round().max(1.0);
            p.rect_stroke(
                r,
                0.0,
                Stroke::new(line, Color32::from_white_alpha(235)),
                StrokeKind::Outside,
            );
        }
        if holds(screen, self.at) {
            // The place of the pointer, or how large the area is.
            let (a, b) = match self.area() {
                Some(a) => (a.2 - a.0, a.3 - a.1),
                None => (self.at.0 - screen.0, self.at.1 - screen.1),
            };
            let size = rect(screen).size();
            numbers(p, spot(self.at.0, self.at.1), size, (a, b), z);
        }
    }
}

/// Two small numbers under each other beside the crosshair, readable on anything.
fn numbers(p: &Painter, at: Pos2, screen: egui::Vec2, n: (i32, i32), z: f32) {
    let font = FontId::proportional(10.0 * z);
    let line = |n: i32, c| p.layout_no_wrap(n.to_string(), font.clone(), c);
    let (w, h) = {
        let (a, b) = (line(n.0, Color32::BLACK).size(), line(n.1, Color32::BLACK).size());
        (a.x.max(b.x), a.y)
    };
    let mut o = at + vec2(10.0, 8.0) * z;
    // At the right and lower edge there is room only on the other side.
    if o.x + w > screen.x - 2.0 * z {
        o.x = at.x - 10.0 * z - w;
    }
    if o.y + 2.0 * h > screen.y - 2.0 * z {
        o.y = at.y - 8.0 * z - 2.0 * h;
    }
    for (i, n) in [n.0, n.1].into_iter().enumerate() {
        let o = o + vec2(0.0, i as f32 * h * 0.92);
        for (x, y) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let c = Color32::from_black_alpha(150);
            p.galley(o + vec2(x as f32, y as f32) * z.max(1.0), line(n, c), c);
        }
        p.galley(o, line(n, Color32::WHITE), Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LEFT: Area = (-1920, 0, 0, 1080);
    const MAIN: Area = (0, 0, 2560, 1440);
    fn pick(at: (i32, i32)) -> Pick {
        let t = |window, area| Target {
            window,
            area,
            round: 8,
            shape: Shape::Whole,
        };
        let all = vec![t(1, (100, 100, 500, 400)), t(2, (300, 200, 900, 800)), t(3, MAIN)];
        Pick::new(at, Mode::Area, vec![MAIN, LEFT], all)
    }
    fn drag(from: (i32, i32), to: (i32, i32)) -> Pick {
        let mut p = pick(from);
        p.pressed();
        p.moved(to);
        p
    }
    #[test]
    fn an_area_in_any_direction() {
        for (a, b) in [((10, 20), (110, 70)), ((110, 70), (10, 20)), ((110, 20), (10, 70))] {
            assert_eq!(drag(a, b).released(), Some(Done::Area((10, 20, 110, 70))));
        }
    }
    #[test]
    fn a_click_is_no_picture() {
        let mut p = drag((10, 10), (11, 40));
        assert_eq!(p.released(), None);
        assert!(p.drag.is_none());
        assert_eq!(p.key(Key::Escape, true), Some(Done::Cancelled));
    }
    #[test]
    fn it_stays_on_its_monitor() {
        assert_eq!(drag((100, 100), (-50, 2000)).area(), Some((0, 100, 100, 1440)));
        assert_eq!(drag((-100, 100), (50, 200)).area(), Some((-100, 100, 0, 200)));
        assert_eq!(drag((100, 100), (9000, 9000)).area(), Some((100, 100, 2560, 1440)));
    }
    #[test]
    fn space_moves_it() {
        let mut p = drag((100, 100), (200, 150));
        p.key(Key::Space, true);
        p.moved((250, 250));
        assert_eq!(p.area(), Some((150, 200, 250, 250)));
        // Windows repeats keys that are held.
        p.key(Key::Space, true);
        assert_eq!(p.mode, Mode::Area);
        p.moved((-900, 250));
        assert_eq!(
            p.area(),
            Some((0, 200, 100, 250)),
            "stays on the monitor, as large as it was"
        );
        p.key(Key::Space, false);
        p.moved((300, 300));
        assert_eq!(p.area(), Some((0, 200, 300, 300)));
        assert_eq!(p.mode, Mode::Area);
    }
    #[test]
    fn alt_grows_it_from_the_middle() {
        let mut p = drag((500, 500), (550, 520));
        p.key(Key::Alt, true);
        assert_eq!(p.area(), Some((450, 480, 550, 520)));
        p.key(Key::Alt, false);
        assert_eq!(p.area(), Some((500, 500, 550, 520)));
    }
    #[test]
    fn shift_locks_a_direction() {
        let mut p = drag((100, 100), (200, 200));
        p.key(Key::Shift, true);
        p.moved((260, 210));
        p.moved((300, 400));
        assert_eq!(p.area(), Some((100, 100, 300, 200)), "only wider");
        p.key(Key::Shift, false);
        assert_eq!(p.area(), Some((100, 100, 300, 400)), "at the pointer again");
        p.key(Key::Shift, true);
        p.moved((305, 500));
        assert_eq!(p.area(), Some((100, 100, 300, 500)), "only higher");
    }
    #[test]
    fn space_changes_to_windows_and_back() {
        let mut p = pick((350, 250));
        assert!(p.target().is_none());
        p.key(Key::Space, true);
        p.key(Key::Space, false);
        assert_eq!(p.target().unwrap().window, 1, "the one in front");
        p.moved((600, 600));
        assert_eq!(p.target().unwrap().window, 2);
        p.key(Key::Alt, true);
        p.pressed();
        assert!(
            matches!(p.released(), Some(Done::Window(t, false)) if t.window == 2),
            "Alt leaves out the shadow"
        );
        p.key(Key::Space, true);
        assert_eq!(p.mode, Mode::Area);
    }
    #[test]
    fn a_dock_counts_once_it_is_known() {
        let mut p = pick((400, 1400));
        p.key(Key::Space, true);
        let strip = Target {
            window: 9,
            area: (0, 1300, 2560, 1440),
            round: 0,
            shape: Shape::Unknown,
        };
        p.targets.insert(0, strip.clone());
        assert_eq!(p.target().unwrap().window, 3, "what is under the strip");
        assert_eq!(in_front(&p.targets, &p.targets[3]).count(), 2);
        let dock = Target {
            area: (300, 1350, 2000, 1430),
            shape: Shape::Drawn(Default::default()),
            ..strip.clone()
        };
        p.known(9, Some(dock));
        assert_eq!(p.target().unwrap().window, 9);
        p.moved((100, 1400));
        assert_eq!(p.target().unwrap().window, 3, "beside the dock");
        p.targets[0] = strip;
        p.known(9, None);
        assert_eq!(p.targets.len(), 3);
    }
    #[test]
    fn a_click_takes_the_whole_screen() {
        let mut p = pick((-5, 30));
        p.mode = Mode::Screen;
        p.pressed();
        assert_eq!(p.released(), Some(Done::Area(LEFT)));
    }
}
