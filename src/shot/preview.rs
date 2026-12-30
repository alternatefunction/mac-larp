// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The small picture in the corner after a screenshot. A click opens it for drawing, and it can be dragged into an app.
use super::Taken;
use crate::dock::Shared;
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::win;
use egui::{Align2, Color32, CornerRadius, Rect, Vec2, pos2, vec2};
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

/// The largest it gets, and the glass around it, points.
const MOST: Vec2 = vec2(208.0, 150.0);
const LEAST: f32 = 56.0;
const EDGE: f32 = 6.0;
/// From the edges of the screen.
const AWAY: f32 = 16.0;
/// How far the mouse goes before it is a drag, points.
const DRAG: f32 = 5.0;

/// What one wants with it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wish {
    Edit,
    Drag,
    Close,
}

pub struct Preview {
    pub float: Float,
    taken: Option<(Arc<Taken>, egui::TextureHandle)>,
    size: Vec2,
    /// It lies over a full-screen app.
    pub full: bool,
    since: Instant,
    pressed: Option<(i32, i32)>,
    over: bool,
}
/// How large a picture of so many pixels is shown, points.
fn size(px: (u32, u32), z: f32) -> Vec2 {
    let s = vec2(px.0 as f32, px.1 as f32) / z;
    let k = (MOST.x / s.x).min(MOST.y / s.y).min(1.0);
    // A thin strip gets more room than it needs.
    (s * k).max(Vec2::splat(LEAST))
}
/// Where a picture lies in a room of another shape.
fn within(px: (u32, u32), r: Rect, z: f32) -> Rect {
    let s = vec2(px.0 as f32, px.1 as f32) / z;
    let k = (r.width() / s.x).min(r.height() / s.y).min(1.0);
    Rect::from_center_size(r.center(), s * k)
}
impl Preview {
    pub fn new(gpu: &Gpu, (window, hwnd): (Arc<Window>, isize)) -> Self {
        win::leave_keyboard(hwnd);
        win::not_in_pictures(hwnd);
        Self {
            float: Float::new(gpu, window, hwnd).rounded(12.0),
            taken: None,
            size: Vec2::ZERO,
            full: false,
            since: Instant::now(),
            pressed: None,
            over: false,
        }
    }
    pub fn taken(&self) -> Option<Arc<Taken>> {
        self.taken.as_ref().map(|t| t.0.clone())
    }
    /// In the lower right corner, above `floor`, which is the upper edge of the dock.
    pub fn open(&mut self, gpu: &Gpu, sh: &Shared, t: Arc<Taken>, floor: Option<i32>, full: bool) {
        let (screen, z) = t.on;
        self.size = size(t.size, z);
        let pane = self.size + Vec2::splat(2.0 * EDGE);
        let free = if full { screen } else { win::free_part(screen) };
        let low = floor.map_or(free.3, |f| f.min(free.3));
        let at = (
            free.2 - ((pane.x + AWAY) * z) as i32,
            low - ((pane.y + AWAY) * z) as i32,
        );
        self.float.scale = z;
        self.float.show(gpu, sh, at, pane, pane);
        let img = egui::ColorImage::clone(&t.small);
        let tex = self
            .float
            .ctx
            .load_texture("screenshot", img, egui::TextureOptions::LINEAR);
        self.taken = Some((t, tex));
        (self.full, self.since) = (full, Instant::now());
        (self.pressed, self.over) = (None, false);
        self.draw(gpu);
        self.float.appear();
        win::stay_on_top(self.float.hwnd);
    }
    pub fn close(&mut self) {
        self.float.fade_out();
        self.pressed = None;
    }
    /// How large its small picture has to be, pixels.
    pub fn pixels(px: (u32, u32), z: f32) -> [usize; 2] {
        let r = within(px, Rect::from_min_size(pos2(0.0, 0.0), size(px, z)), z);
        [r.width(), r.height()].map(|v| (v * z).round().max(1.0) as usize)
    }
    fn cross(&self) -> Rect {
        Rect::from_center_size(self.float.pane().min + Vec2::splat(EDGE + 13.0), vec2(20.0, 20.0))
    }
    pub fn press(&mut self, c: (i32, i32)) {
        self.pressed = self.float.open.then_some(c);
    }
    pub fn release(&mut self, c: (i32, i32)) -> Option<Wish> {
        self.pressed.take()?;
        let at = self.float.at(c);
        if !self.float.pane().contains(at) {
            return None;
        }
        Some(if self.cross().contains(at) {
            Wish::Close
        } else {
            Wish::Edit
        })
    }
    /// The mouse went far enough with the button down.
    pub fn moved(&mut self, c: (i32, i32)) -> Option<Wish> {
        let p = self.pressed?;
        let far = (((c.0 - p.0).pow(2) + (c.1 - p.1).pow(2)) as f32).sqrt();
        (far >= DRAG * self.float.scale).then(|| {
            self.pressed = None;
            Wish::Drag
        })
    }
    /// `seconds` is how long it stays by itself; 0 is until a click.
    pub fn tick(&mut self, gpu: &Gpu, dt: f32, c: (i32, i32), seconds: u8) -> bool {
        if !self.float.open && !self.float.fading() {
            self.taken = None;
            return false;
        }
        let over = self.float.open && self.float.pane().contains(self.float.at(c));
        if over != std::mem::replace(&mut self.over, over) {
            self.float.dirty = true;
        }
        if over || self.pressed.is_some() {
            self.since = Instant::now();
        }
        if seconds > 0 && self.float.open && self.since.elapsed().as_secs() >= seconds as u64 {
            self.close();
        }
        let moves = self.float.step(dt);
        if moves || self.float.dirty {
            self.draw(gpu);
        }
        // It may stay for hours, and costs nothing meanwhile.
        moves || self.float.dirty
    }
    fn draw(&mut self, gpu: &Gpu) {
        let Some((t, tex)) = &self.taken else { return };
        let (id, px, z) = (tex.id(), t.size, t.on.1);
        let (pane, fade, over, cross) = (self.float.pane(), self.float.fade(), self.over, self.cross());
        self.float.paint(gpu, |p| {
            let r = within(px, pane.shrink(EDGE), z);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let shape = egui::epaint::RectShape::filled(r, CornerRadius::same(7), Color32::WHITE.gamma_multiply(fade));
            p.add(shape.with_texture(id, uv));
            if over {
                let c = cross.center();
                p.circle_filled(c, 10.0, Color32::from_black_alpha(170).gamma_multiply(fade));
                let white = Color32::WHITE.gamma_multiply(fade);
                p.text(c, Align2::CENTER_CENTER, "\u{E711}", gpu::icons(9.0), white);
            }
        });
    }
}
/// For the full test.
#[cfg(feature = "offscreen")]
impl Preview {
    pub fn place(&self) -> (i32, i32, i32, i32) {
        self.float.on_screen(self.float.pane())
    }
    pub fn cross_at(&self) -> (i32, i32) {
        let r = self.float.on_screen(self.cross());
        ((r.0 + r.2) / 2, (r.1 + r.3) / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_picture_fits_and_keeps_its_shape() {
        for px in [(1920, 1080), (3840, 2160), (12, 9), (3000, 8), (6, 2000), (900, 900)] {
            for z in [1.0, 1.5, 2.0] {
                let s = size(px, z);
                assert!(
                    s.x <= MOST.x && s.y <= MOST.y && s.x >= LEAST && s.y >= LEAST,
                    "{px:?}: {s:?}"
                );
                let r = within(px, Rect::from_min_size(pos2(0.0, 0.0), s), z);
                let shape = (r.width() / r.height()) / (px.0 as f32 / px.1 as f32);
                assert!((shape - 1.0).abs() < 0.01 && r.width() <= s.x + 0.01 && r.height() <= s.y + 0.01);
                assert!(r.width() * z <= px.0 as f32 + 0.01, "never larger than it is");
            }
        }
    }
}
