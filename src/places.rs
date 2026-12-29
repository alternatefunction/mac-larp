// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Win + Z: small pictures of the screen in halves and quarters, to choose where the window in front goes.
use crate::dock::Shared;
use crate::fill::{self, Goal};
use crate::float::Float;
use crate::gpu::Gpu;
use crate::keys::Switch;
use crate::switch::beside;
use crate::tile::{self, Spot};
use crate::win;
use egui::{Rect, Vec2, pos2, vec2};
use std::sync::Arc;
use winit::window::Window;

/// What one screen is parted into; every place is in one of them.
const PARTS: [&[Spot]; 3] = [
    &[Spot::Fill],
    &[Spot::Left, Spot::Right],
    &[Spot::TopLeft, Spot::TopRight, Spot::BottomLeft, Spot::BottomRight],
];
/// One small screen, points.
const SCREEN: Vec2 = vec2(112.0, 66.0);
const PAD: f32 = 16.0;
const GAP: f32 = 14.0;

/// Where every place is in the pane.
fn spots() -> Vec<(Spot, Rect)> {
    let mut v = vec![];
    for (i, parts) in PARTS.iter().enumerate() {
        let at = vec2(PAD + i as f32 * (SCREEN.x + GAP), PAD);
        // Ten times as fine, so that nothing is lost to whole numbers.
        let whole = (0, 0, (SCREEN.x * 10.0) as i32, (SCREEN.y * 10.0) as i32);
        for s in *parts {
            let r = s.place(whole, 40);
            let p = |x: i32, y: i32| pos2(x as f32, y as f32) / 10.0 + at;
            v.push((*s, Rect::from_min_max(p(r.0, r.1), p(r.2, r.3))));
        }
    }
    v
}
fn size() -> Vec2 {
    let n = PARTS.len() as f32;
    vec2(n * SCREEN.x + (n - 1.0) * GAP, SCREEN.y) + Vec2::splat(2.0 * PAD)
}

pub struct Places {
    pub float: Float,
    /// The window it is about.
    of: isize,
    spots: Vec<(Spot, Rect)>,
    pick: usize,
    pointer: (i32, i32),
}
impl Places {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        let mut float = Float::new(gpu, window, hwnd);
        float.pace = 4.0;
        Self {
            float,
            of: 0,
            spots: vec![],
            pick: 0,
            pointer: (0, 0),
        }
    }
    /// Opens below the upper edge of the window, or closes again.
    pub fn toggle(&mut self, gpu: &Gpu, sh: &Shared, h: isize) {
        if self.float.open {
            return self.close();
        }
        // Test windows have no places.
        if win::AWAY == 0 && fill::way(h, Goal::To(Spot::Left)).is_none() {
            return;
        }
        let known = sh.snap.windows.iter().find(|w| w.hwnd == h).and_then(|w| w.frame);
        let on = if win::AWAY == 0 {
            fill::area(h)
        } else {
            known.unwrap_or(sh.snap.screen)
        };
        let spot = win::spot_of(on);
        let (s, room) = (spot.scale, win::free_part(spot.rect));
        let (w, tall) = ((size().x * s) as i32, (size().y * s) as i32);
        let low = |v: i32, from: i32, to: i32| v.clamp(from, to.max(from));
        let at = (
            low((on.0 + on.2 - w) / 2, room.0, room.2 - w),
            low(on.1 + (44.0 * s) as i32, room.1, room.3 - tall),
        );
        self.float.scale = s;
        self.float.show(gpu, sh, at, size(), size());
        let from = self.float.pane().min.to_vec2();
        self.spots = spots().into_iter().map(|(s, r)| (s, r.translate(from))).collect();
        // It starts with the place the window has.
        let now = fill::spot(h);
        self.pick = self.spots.iter().position(|s| Some(s.0) == now).unwrap_or(1);
        (self.of, self.pointer) = (h, win::cursor());
        self.draw(gpu);
        self.float.appear();
        win::stay_on_top(self.float.hwnd);
    }
    pub fn close(&mut self) {
        self.float.fade_out();
    }
    pub fn key(&mut self, what: Switch) {
        if !self.float.open {
            return;
        }
        match what {
            Switch::Cancel | Switch::Close => self.close(),
            Switch::Type(_) => {}
            Switch::Go => self.go(),
            Switch::Step(by) => self.pick = (self.pick as isize + by).rem_euclid(self.spots.len() as isize) as usize,
            Switch::Row(by) => {
                // Only within the same small screen.
                let of = |i: usize| PARTS.iter().position(|p| p.contains(&self.spots[i].0));
                let mine: Vec<usize> = (0..self.spots.len()).filter(|i| of(*i) == of(self.pick)).collect();
                let rects: Vec<Rect> = mine.iter().map(|i| self.spots[*i].1).collect();
                let at = mine.iter().position(|i| *i == self.pick).unwrap_or(0);
                self.pick = mine[beside(&rects, at, by)];
            }
        }
        self.float.dirty = true;
    }
    fn go(&mut self) {
        let (h, spot) = (self.of, self.spots[self.pick].0);
        self.close();
        if win::AWAY != 0 {
            return println!("would send {h} to {spot:?}");
        }
        // Moving somebody else's window can take a moment.
        std::thread::spawn(move || {
            if fill::send(h, Goal::To(spot)) {
                tile::offer(h, spot);
            }
        });
    }
    fn hit(&self, c: (i32, i32)) -> Option<usize> {
        let at = self.float.at(c);
        self.spots.iter().position(|s| s.1.expand(2.0).contains(at))
    }
    pub fn click(&mut self, c: (i32, i32)) {
        if self.float.open
            && let Some(i) = self.hit(c)
        {
            self.pick = i;
            self.go();
        }
    }
    /// True while anything moves.
    pub fn tick(&mut self, gpu: &Gpu, dt: f32, c: (i32, i32)) -> bool {
        if !self.float.open && !self.float.fading() {
            return false;
        }
        if self.float.open {
            let pane = self.float.on_screen(self.float.pane());
            let off = c.0 < pane.0 || c.0 >= pane.2 || c.1 < pane.1 || c.1 >= pane.3;
            if off && win::mouse_down() {
                self.close();
            }
            if c != self.pointer {
                self.pointer = c;
                if let Some(i) = self.hit(c).filter(|i| *i != self.pick) {
                    self.pick = i;
                    self.float.dirty = true;
                }
            }
        }
        if self.float.step(dt) || self.float.dirty {
            self.draw(gpu);
        }
        true
    }
    fn draw(&mut self, gpu: &Gpu) {
        let (fade, ink, pick) = (self.float.fade(), self.float.ink(), self.pick);
        let spots = &self.spots;
        self.float.paint(gpu, |p| {
            for (i, (_, r)) in spots.iter().enumerate() {
                let strong = if i == pick { 0.75 } else { 0.22 };
                p.rect_filled(*r, 5.0, ink.gamma_multiply(strong * fade));
            }
        });
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Places {
    pub fn chosen(&self) -> Spot {
        self.spots[self.pick].0
    }
    /// The middle of a place on the screen.
    pub fn middle(&self, s: Spot) -> (i32, i32) {
        let r = self.spots.iter().find(|x| x.0 == s).unwrap().1;
        let r = self.float.on_screen(r);
        ((r.0 + r.2) / 2, (r.1 + r.3) / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_place_is_there_once_and_inside_the_pane() {
        let all = spots();
        assert_eq!(all.len(), 7);
        let pane = Rect::from_min_size(pos2(0.0, 0.0), size()).shrink(PAD - 0.1);
        for (i, (s, r)) in all.iter().enumerate() {
            assert!(
                pane.contains_rect(*r) && r.width() > 40.0 && r.height() > 25.0,
                "{s:?}: {r:?}"
            );
            for (o, q) in &all[i + 1..] {
                assert!(s != o && !r.intersects(*q), "{s:?} and {o:?}");
            }
        }
    }
}
