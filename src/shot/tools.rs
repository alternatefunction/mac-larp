// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The toolbar Print Screen opens: what to take, whether to wait before that, and whether to save it. It also counts down.
use super::pick::{Area, Mode};
use super::screen::Picture;
use crate::dock::Shared;
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::win;
use egui::{Align2, Color32, Painter, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};
use std::sync::Arc;
use winit::window::Window;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Close,
    Mode(Mode),
    Wait,
    Save,
}
const HIGH: f32 = 44.0;
const PAD: f32 = 6.0;
/// Every button and its width; 0 is a line between them.
const ALL: [(Option<Hit>, f32); 8] = [
    (Some(Hit::Close), 30.0),
    (None, 0.0),
    (Some(Hit::Mode(Mode::Screen)), 40.0),
    (Some(Hit::Mode(Mode::Window)), 40.0),
    (Some(Hit::Mode(Mode::Area)), 40.0),
    (None, 0.0),
    (Some(Hit::Wait), 78.0),
    (Some(Hit::Save), 102.0),
];
/// How long can be waited, seconds.
const WAITS: [u8; 3] = [0, 5, 10];
/// The pane the seconds are counted down in.
const COUNT: Vec2 = vec2(64.0, 64.0);

/// It is dragged from here on, points; before that it is a click.
const DRAG: f32 = 4.0;

/// The left upper corner of something so large with its middle here, kept on the monitor.
fn within(on: Area, middle: (i32, i32), (w, h): (i32, i32)) -> (i32, i32) {
    let keep = |v: i32, from: i32, to: i32| v.min(to).max(from);
    (
        keep(middle.0 - w / 2, on.0, on.2 - w),
        keep(middle.1 - h / 2, on.1, on.3 - h),
    )
}

/// Where everything is, from the upper left corner of the pane, and how wide that is.
fn places() -> (Vec<(Option<Hit>, Rect)>, f32) {
    let mut x = PAD;
    let v = ALL.map(|(hit, w)| {
        let r = if hit.is_some() {
            Rect::from_min_size(pos2(x, PAD), vec2(w, HIGH - 2.0 * PAD))
        } else {
            Rect::from_min_size(pos2(x + 5.0, PAD + 4.0), vec2(1.0, HIGH - 2.0 * PAD - 8.0))
        };
        x += if hit.is_some() { w + 2.0 } else { 13.0 };
        (hit, r)
    });
    (v.into(), x - 2.0 + PAD)
}

pub struct Tools {
    pub float: Float,
    pub mode: Mode,
    /// Seconds between choosing and taking it.
    pub wait: u8,
    over: Option<Hit>,
    /// What is left of them, while that is all there is to see.
    left: Option<u32>,
    saves: bool,
    /// The monitor it is on.
    on: Area,
    /// Where the user has put its middle, as shares of the monitor.
    put: Option<(f32, f32)>,
    /// Where the button went down, how far from there its window begins, and whether it is on its way.
    held: Option<((i32, i32), (i32, i32), bool)>,
}
impl Tools {
    pub fn new(gpu: &Gpu, (window, hwnd): (Arc<Window>, isize)) -> Self {
        win::leave_keyboard(hwnd);
        win::not_in_pictures(hwnd);
        let mut float = Float::new(gpu, window, hwnd);
        float.pace = 3.0;
        Self {
            float,
            mode: Mode::Area,
            wait: 0,
            over: None,
            left: None,
            saves: false,
            on: (0, 0, 1, 1),
            put: None,
            held: None,
        }
    }
    pub fn open(&mut self, gpu: &Gpu, sh: &Shared, on: (Area, f32)) {
        (self.left, self.over, self.saves) = (None, None, sh.cfg.shots.save);
        self.show(gpu, sh, on, vec2(places().1, HIGH));
    }
    /// Shows the seconds that are left.
    pub fn count(&mut self, gpu: &Gpu, sh: &Shared, on: (Area, f32), left: u32) {
        let new = self.left.is_none() || !self.float.open;
        if self.left.replace(left) == Some(left) && !new {
            return;
        }
        if new {
            self.show(gpu, sh, on, COUNT);
        }
        self.float.dirty = true;
    }
    fn show(&mut self, gpu: &Gpu, sh: &Shared, (on, z): (Area, f32), size: Vec2) {
        self.float.scale = z;
        let (w, h) = ((size.x * z) as i32, (size.y * z) as i32);
        // Above the place of the dock, or where it was put.
        let middle = match self.put {
            Some((x, y)) => (
                on.0 + ((on.2 - on.0) as f32 * x) as i32,
                on.1 + ((on.3 - on.1) as f32 * y) as i32,
            ),
            None => ((on.0 + on.2) / 2, on.3 - (110.0 * z) as i32 - h / 2),
        };
        (self.on, self.held) = (on, None);
        self.float.show(gpu, sh, within(on, middle, (w, h)), size, size);
        self.draw(gpu);
        self.float.appear();
        win::stay_on_top(self.float.hwnd);
    }
    /// At once, for what comes next must not have to wait for it.
    pub fn close(&mut self) {
        self.float.close();
        (self.left, self.held) = (None, None);
    }
    fn hit(&self, c: (i32, i32)) -> Option<Hit> {
        if !self.float.open || self.left.is_some() {
            return None;
        }
        let at = self.float.at(c) - self.float.pane().min.to_vec2();
        places().0.iter().find(|p| p.1.contains(at)).and_then(|p| p.0)
    }
    pub fn press(&mut self, c: (i32, i32)) {
        let r = self.float.place();
        let on_it = self.float.open && self.left.is_none() && self.float.pane().contains(self.float.at(c));
        self.held = on_it.then_some((c, (r.0 - c.0, r.1 - c.1), false));
    }
    /// The button is up again: whether that was a click.
    pub fn release(&mut self) -> bool {
        self.held.take().is_some_and(|h| !h.2)
    }
    /// It goes along with the mouse while it is held, over this picture of the screen.
    pub fn drag(&mut self, gpu: &Gpu, c: (i32, i32), screen: &Picture) {
        let Some((from, off, moves)) = &mut self.held else {
            return;
        };
        let far = (((c.0 - from.0).pow(2) + (c.1 - from.1).pow(2)) as f32).sqrt();
        if !*moves && far < DRAG * self.float.scale {
            return;
        }
        *moves = true;
        let (r, on) = (self.float.place(), self.on);
        let p = self.float.on_screen(self.float.pane());
        let (w, h) = (p.2 - p.0, p.3 - p.1);
        let (dx, dy) = (p.0 - r.0, p.1 - r.1);
        let middle = (c.0 + off.0 + dx + w / 2, c.1 + off.1 + dy + h / 2);
        let at = within(on, middle, (w, h));
        let to = (at.0 - dx, at.1 - dy);
        if to != (r.0, r.1) {
            let px = screen.behind((to.0, to.1, to.0 + r.2, to.1 + r.3));
            self.float.slide_to(gpu, to, &px);
            self.put = Some((
                (at.0 + w / 2 - on.0) as f32 / (on.2 - on.0) as f32,
                (at.1 + h / 2 - on.1) as f32 / (on.3 - on.1) as f32,
            ));
        }
    }
    /// A click; the settings may be another way after it.
    pub fn click(&mut self, sh: &mut Shared, c: (i32, i32)) -> Option<Hit> {
        let hit = self.hit(c)?;
        match hit {
            Hit::Mode(m) => self.mode = m,
            Hit::Wait => {
                let at = WAITS.iter().position(|w| *w == self.wait).unwrap_or(0);
                self.wait = WAITS[(at + 1) % WAITS.len()];
            }
            Hit::Save => {
                sh.cfg.shots.save ^= true;
                self.saves = sh.cfg.shots.save;
            }
            Hit::Close => {}
        }
        self.float.dirty = true;
        Some(hit)
    }
    pub fn tick(&mut self, gpu: &Gpu, dt: f32, c: (i32, i32)) -> bool {
        if !self.float.open && !self.float.fading() {
            return false;
        }
        let over = self.hit(c);
        if over != std::mem::replace(&mut self.over, over) {
            self.float.dirty = true;
        }
        if self.float.step(dt) || self.float.dirty {
            self.draw(gpu);
        }
        true
    }
    fn draw(&mut self, gpu: &Gpu) {
        let (from, fade, ink) = (self.float.pane(), self.float.fade(), self.float.ink());
        let (mode, wait, over, left, saves) = (self.mode, self.wait, self.over, self.left, self.saves);
        self.float.paint(gpu, |p| {
            let ink = ink.gamma_multiply(fade);
            if let Some(n) = left {
                let size = gpu::font(32.0);
                p.text(from.center(), Align2::CENTER_CENTER, n, size, ink);
                return;
            }
            for (hit, r) in places().0 {
                let r = r.translate(from.min.to_vec2());
                let Some(hit) = hit else {
                    p.rect_filled(r, 0.0, ink.gamma_multiply(0.22));
                    continue;
                };
                let on = hit == Hit::Mode(mode);
                if on || over == Some(hit) {
                    p.rect_filled(r, 8.0, ink.gamma_multiply(if on { 0.24 } else { 0.12 }));
                }
                let text = |t: &str| {
                    p.text(r.center(), Align2::CENTER_CENTER, t, gpu::font(12.0), ink);
                };
                match hit {
                    Hit::Close => {
                        p.text(r.center(), Align2::CENTER_CENTER, "\u{E711}", gpu::icons(10.5), ink);
                    }
                    Hit::Mode(m) => symbol(p, m, r, ink),
                    Hit::Wait if wait == 0 => text("No timer"),
                    Hit::Wait => text(&format!("{wait} seconds")),
                    Hit::Save => text(if saves { "Copy and save" } else { "Copy only" }),
                }
            }
        });
    }
}
/// A screen, a window or a dashed frame.
fn symbol(p: &Painter, m: Mode, r: Rect, ink: Color32) {
    let line = Stroke::new(1.5, ink);
    let r = Rect::from_center_size(r.center(), vec2(20.0, 14.0));
    match m {
        Mode::Screen => {
            p.rect(r, 2.5, ink.gamma_multiply(0.35), line, StrokeKind::Middle);
        }
        Mode::Window => {
            p.rect_stroke(r, 2.5, line, StrokeKind::Middle);
            p.line_segment([r.left_top() + vec2(0.0, 4.5), r.right_top() + vec2(0.0, 4.5)], line);
        }
        Mode::Area => {
            let c = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            p.extend(egui::Shape::dashed_line(&c, line, 3.4, 2.6));
        }
    }
}
/// For the full test.
#[cfg(feature = "offscreen")]
impl Tools {
    pub fn middle(&self, hit: Hit) -> (i32, i32) {
        let r = places().0.iter().find(|p| p.0 == Some(hit)).unwrap().1;
        let r = self.float.on_screen(r.translate(self.float.pane().min.to_vec2()));
        ((r.0 + r.2) / 2, (r.1 + r.3) / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_stays_on_its_monitor() {
        let on = (1920, 0, 3840, 1080);
        assert_eq!(within(on, (2880, 900), (400, 44)), (2680, 878));
        assert_eq!(within(on, (0, -50), (400, 44)), (1920, 0));
        assert_eq!(within(on, (9000, 9000), (400, 44)), (3440, 1036));
    }
    #[test]
    fn the_buttons_lie_beside_each_other() {
        let (v, wide) = places();
        assert!(v.windows(2).all(|p| p[0].1.right() < p[1].1.left()));
        assert!((v.last().unwrap().1.right() + PAD - wide).abs() < 0.01);
    }
}
