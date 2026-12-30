// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! A pane of glass that floats over everything else: the window, its glass and its fading in.
use crate::config::Surface;
use crate::dock::{POP, Shared};
use crate::gpu::{self, GlassSurface, Gpu, Plate};
use crate::skin::Skin;
use crate::win;
use egui::{Color32, pos2, vec2};
use liquid_rust::{Glass, GlassId, Rect, Scene, Shape, Spring};
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

pub const MARGIN: f32 = 26.0;

/// How long a pane takes to leave, and how much later the next one starts, in seconds.
const LEAVE: f32 = 0.34;
const NEXT: f32 = 0.045;
/// How long everything takes to fade out, in seconds.
const OUT: f32 = 0.13;
pub fn out() -> f32 {
    OUT / crate::skin::speed()
}
/// When a leaving pane is far enough away for others to take its place.
const CLEAR: f32 = 0.26;

/// How panes move to their places. It must not bounce: letters only move by whole pixels, so going a little too far
/// and back again makes them shake.
const GLIDE: Spring = Spring::new(0.45, 0.0);

/// Ends the slow last bit of the way, which would move the letters by one more pixel long after the rest.
fn land(scene: &mut Scene, g: GlassId, near: f32) {
    let (Some(now), Some(to)) = (scene.current_frame(g), scene.glass(g).map(|g| g.frame)) else {
        return;
    };
    let off = [now.x - to.x, now.y - to.y, now.width - to.width, now.height - to.height];
    if now != to && off.iter().all(|d| d.abs() < near) {
        scene.place(g, to);
    }
}

/// How far to the right a leaving pane is after `t` seconds: slow at first, then off the screen.
fn gone_by(t: f32, far: f32) -> f32 {
    let k = (t / LEAVE).clamp(0.0, 1.0);
    far * k * k * (1.6 - 0.6 * k)
}

/// A pane on its way out, from where it was.
struct Leaving {
    n: u32,
    glass: GlassId,
    from: egui::Rect,
    t: f32,
}

pub struct Float {
    pub window: Arc<Window>,
    pub hwnd: isize,
    pub ctx: egui::Context,
    pub scale: f32,
    pub open: bool,
    pub dirty: bool,
    /// How much faster than usual it appears.
    pub pace: f32,
    /// Its picture of what is behind it has come since it was opened.
    pub fed: bool,
    /// Of what is behind it only the desktop shows, and no windows.
    pub bare: bool,
    /// Shows what is behind it unchanged, and only once there is a live picture of that.
    clear: bool,
    /// How round the corners of glass are, points.
    round: f32,
    /// Nothing fades or glides.
    quick: bool,
    surface: GlassSurface,
    scene: Scene,
    panel: Option<GlassId>,
    /// Panes of a window that holds several, by their number.
    many: Vec<(u32, GlassId)>,
    leaving: Vec<Leaving>,
    glass: crate::config::GlassCfg,
    skin: Skin,
    opened: Instant,
    /// Closed, but still fading out for so many seconds.
    fading: Option<f32>,
    /// The window on the screen, px, and the pane in it, points.
    rect: (i32, i32, i32, i32),
    pane: egui::Rect,
}

impl Float {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        let mut scene = Scene::new();
        scene.appearance.adapt_to_content = false;
        let (ctx, scale) = (gpu::mac_context(), win::scale(&window) as f32);
        Self {
            surface: GlassSurface::new(gpu, window.clone()).warm(gpu, &ctx, scale),
            window,
            hwnd,
            ctx,
            scale,
            open: false,
            dirty: true,
            pace: 1.0,
            fed: false,
            bare: false,
            clear: false,
            round: 18.0,
            quick: false,
            scene,
            panel: None,
            many: vec![],
            leaving: vec![],
            glass: Default::default(),
            skin: Skin::menus(&Default::default(), true),
            opened: Instant::now(),
            fading: None,
            rect: (0, 0, 1, 1),
            pane: egui::Rect::NOTHING,
        }
    }
    /// Makes it as clear as a window pane.
    pub fn cleared(mut self) -> Self {
        (self.clear, self.surface.exact) = (true, true);
        self
    }
    /// Gives it other corners than most panes have.
    pub fn rounded(mut self, round: f32) -> Self {
        self.round = round;
        self
    }
    /// Shows a pane at `x`, `y` (px); the window has room for one of `most` points.
    pub fn show(&mut self, gpu: &Gpu, sh: &Shared, at: (i32, i32), size: egui::Vec2, most: egui::Vec2) {
        self.show_many(gpu, sh, at, most);
        let made_of = if self.clear {
            Skin::clear()
        } else {
            self.skin.panel(&sh.cfg.glass)
        };
        self.pane = egui::Rect::from_min_size(pos2(MARGIN, MARGIN), size);
        self.panel = Some(
            self.scene.add(
                Glass::new(Rect::new(MARGIN, MARGIN, size.x, size.y))
                    .shape(Shape::Rounded(self.radius()))
                    .material(made_of),
            ),
        );
        // Glass comes slowly, but this one has to be solid from its first picture on.
        while self.clear && self.scene.update(0.1) {}
    }
    /// The same without any pane yet; `arrange` adds them.
    pub fn show_many(&mut self, gpu: &Gpu, sh: &Shared, (x, y): (i32, i32), most: egui::Vec2) {
        // Hidden first, so the picture of the screen behind it doesn't include itself.
        win::set_visible(self.hwnd, false);
        self.fading = None;
        // Fading out the last time, it let clicks through. What is only there to be seen lets them through again.
        win::let_through(self.hwnd, false);
        let s = self.scale;
        let m = (MARGIN * s).round() as i32;
        let (w, h) = (
            ((most.x + 2.0 * MARGIN) * s).ceil() as i32,
            ((most.y + 2.0 * MARGIN) * s).ceil() as i32,
        );
        self.rect = (x - m, y - m, w, h);
        self.surface.resize(gpu, w as u32, h as u32);
        self.fed = false;
        self.skin = if self.clear {
            Skin::CLEAR
        } else {
            Skin::menus(&sh.cfg, sh.dark())
        };
        if !self.clear {
            self.still(gpu);
        }
        for p in self
            .panel
            .take()
            .into_iter()
            .chain(self.many.drain(..).map(|p| p.1))
            .chain(self.leaving.drain(..).map(|p| p.glass))
        {
            self.scene.remove(p);
        }
        while self.scene.update(0.1) {}
        self.glass = sh.cfg.glass.clone();
        let a = &mut self.scene.appearance;
        (a.dark, a.transparency, a.reduce_motion) = (
            self.skin.dark,
            self.skin.transparency(&sh.cfg.glass),
            // Half transparent, a clear one would be mixed with what is behind it by the graphics card, which gets
            // it wrong. It shows the same as there is anyway; only what is drawn on it fades.
            sh.cfg.reduce_motion || self.clear,
        );
        self.quick = sh.cfg.reduce_motion;
        self.scene.set_light_angle(sh.cfg.glass.light_angle);
        (self.opened, self.open, self.dirty) = (Instant::now(), true, true);
    }
    /// Brings the panes to these places: new ones slide in from the right, missing ones fade. `snap` moves them at once, as scrolling does; `free` ones need not wait for those that leave.
    pub fn arrange(&mut self, to: &[(u32, egui::Rect)], snap: bool, free: bool) {
        if self.fading() {
            return;
        }
        // The rest waits, or its text would run through that of the ones that leave.
        let hold = !snap && !free && self.leaving.iter().any(|l| l.t < CLEAR);
        let scene = &mut self.scene;
        self.many.retain(|(n, g)| {
            let stays = to.iter().any(|t| t.0 == *n);
            if !stays {
                scene.remove(*g);
            }
            stays
        });
        if hold {
            return;
        }
        for (n, t) in to {
            let r = Rect::new(t.left(), t.top(), t.width(), t.height());
            if let Some((_, g)) = self.many.iter().find(|m| m.0 == *n) {
                if self.scene.glass(*g).is_some_and(|g| g.frame != r) {
                    if snap {
                        self.scene.place(*g, r);
                    } else {
                        self.scene.set_frame_with(*g, r, GLIDE);
                    }
                }
                continue;
            }
            let from = if snap || self.scene.appearance.reduce_motion {
                r
            } else {
                Rect::new(r.x + 60.0, r.y, r.width, r.height)
            };
            let g = self.scene.add(
                Glass::new(from)
                    .shape(Shape::Rounded(self.radius().min(r.height / 2.0)))
                    .material(self.skin.panel(&self.glass)),
            );
            self.scene.set_frame_with(g, r, GLIDE);
            self.many.push((*n, g));
        }
    }
    /// Sends these panes off the screen to the right, one shortly after the other.
    pub fn leave(&mut self, which: &[u32]) {
        for (k, n) in which.iter().enumerate() {
            let (Some(from), Some(i)) = (self.pane_of(*n), self.many.iter().position(|m| m.0 == *n)) else {
                continue;
            };
            let glass = self.many.remove(i).1;
            if self.scene.appearance.reduce_motion {
                self.scene.remove(glass);
                continue;
            }
            self.leaving.push(Leaving {
                n: *n,
                glass,
                from,
                t: -NEXT * k.min(7) as f32,
            });
            self.dirty = true;
        }
    }
    fn left_to(&self, l: &Leaving) -> egui::Rect {
        l.from.translate(vec2(
            gone_by(l.t, self.rect.2 as f32 / self.scale - l.from.left() + 8.0),
            0.0,
        ))
    }
    /// Where a leaving pane is right now; None once it is off the screen.
    pub fn leaving(&self, n: u32) -> Option<egui::Rect> {
        self.leaving.iter().find(|l| l.n == n).map(|l| self.left_to(l))
    }
    /// The lowest edge of what is still leaving and in the way.
    pub fn floor(&self) -> Option<f32> {
        self.leaving
            .iter()
            .filter(|l| l.t < 0.16)
            .map(|l| l.from.bottom())
            .max_by(f32::total_cmp)
    }
    pub fn any_leaving(&self) -> bool {
        !self.leaving.is_empty()
    }
    /// Where a pane is right now.
    pub fn pane_of(&self, n: u32) -> Option<egui::Rect> {
        self.many
            .iter()
            .find(|m| m.0 == n)
            .and_then(|m| self.scene.current_frame(m.1))
            .map(|f| egui::Rect::from_min_size(pos2(f.x, f.y), vec2(f.width, f.height)))
    }
    /// Whether any pane is there.
    pub fn over(&self, c: (i32, i32)) -> bool {
        let at = self.at(c);
        self.open
            && self
                .many
                .iter()
                .any(|m| self.pane_of(m.0).is_some_and(|r| r.contains(at)))
    }
    pub fn paint_many(
        &mut self,
        gpu: &Gpu,
        alpha: &std::collections::HashMap<u32, f32>,
        draw: impl FnMut(&egui::Painter),
    ) {
        let out = gpu::paint_frame(&self.ctx, self.surface.size(), self.scale, draw);
        let panes = self
            .many
            .iter()
            .filter_map(|m| Some((m.0, self.pane_of(m.0)?)))
            .chain(self.leaving.iter().map(|l| (l.n, self.left_to(l))));
        let plate: Vec<Plate> = panes
            .filter_map(|(n, r)| {
                Plate::new(
                    r,
                    self.radius().min(r.height() / 2.0),
                    self.skin,
                    alpha.get(&n).copied().unwrap_or(1.0),
                )
            })
            .collect();
        self.dirty = !self
            .surface
            .paint(gpu, &self.ctx, out, &self.scene, self.scale, &plate, &[]);
    }
    /// To be called once the first picture is drawn.
    pub fn appear(&self) {
        win::place(self.hwnd, self.rect.0, self.rect.1, self.rect.2, self.rect.3);
        win::set_visible(self.hwnd, true);
    }
    /// A picture of the screen, until there is a live one.
    pub fn still(&mut self, gpu: &Gpu) {
        let (x, y, w, h) = self.rect;
        let desktop = self.bare.then(|| win::grab_desktop(self.rect)).flatten();
        if let Some(px) = desktop.or_else(|| win::grab(x, y, w, h)) {
            self.backdrop(gpu, &px);
        }
    }
    fn backdrop(&mut self, gpu: &Gpu, px: &[u8]) {
        if self.clear {
            self.surface.set_backdrop(gpu, px);
        } else {
            self.surface
                .set_backdrop(gpu, &crate::worker::readable(px, self.skin.dark));
        }
    }
    /// Moves it so that its corner is here, over this picture of the screen; see `place` for how large that is.
    pub fn slide_to(&mut self, gpu: &Gpu, (x, y): (i32, i32), px: &[u8]) {
        (self.rect.0, self.rect.1) = (x, y);
        self.backdrop(gpu, px);
        win::place(self.hwnd, x, y, self.rect.2, self.rect.3);
        self.dirty = true;
    }
    /// The same right below a window of another program, so above all others.
    pub fn appear_below(&mut self, h: isize) {
        self.opened = Instant::now();
        win::place_below(h, self.hwnd, self.rect);
    }
    /// Gives back the memory of a large window until it is shown again.
    pub fn shrink(&mut self, gpu: &Gpu) {
        self.rect = (0, 0, 1, 1);
        self.surface.resize(gpu, 1, 1);
    }
    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            win::set_visible(self.hwnd, false);
            crate::stage::pane_left();
        }
    }
    /// Closes it, but lets it fade out; `step` and drawing go on until it is gone.
    pub fn fade_out(&mut self) {
        if !self.open {
            return;
        }
        if self.quick {
            return self.close();
        }
        (self.open, self.dirty, self.fading) = (false, true, Some(0.0));
        win::fades(self.hwnd);
        if self.clear {
            return;
        }
        if let Some(p) = self.panel {
            self.scene.remove(p);
        }
        for (_, g) in &self.many {
            self.scene.remove(*g);
        }
        for l in &self.leaving {
            self.scene.remove(l.glass);
        }
    }
    /// Closed for this long, it needs no memory for pictures.
    pub fn rest(&mut self, gpu: &Gpu, after: std::time::Duration) {
        if !win::is_shown(self.hwnd) {
            self.surface.rest(gpu, &self.ctx, self.scale, after);
        }
    }
    pub fn fading(&self) -> bool {
        self.fading.is_some()
    }
    pub fn live(&mut self, gpu: &Gpu, px: Option<&[u8]>, rect: (i32, i32, i32, i32)) {
        if let Some(px) = px
            && (self.open || self.fading())
            && rect == self.rect
        {
            self.backdrop(gpu, px);
            (self.dirty, self.fed) = (true, true);
        }
    }
    pub fn place(&self) -> (i32, i32, i32, i32) {
        self.rect
    }
    /// A point of the screen in points inside the window.
    pub fn at(&self, c: (i32, i32)) -> egui::Pos2 {
        pos2(
            (c.0 - self.rect.0) as f32 / self.scale,
            (c.1 - self.rect.1) as f32 / self.scale,
        )
    }
    /// The other way round, in px.
    pub fn on_screen(&self, r: egui::Rect) -> (i32, i32, i32, i32) {
        let f = |v: f32, o: i32| o + (v * self.scale).round() as i32;
        (
            f(r.min.x, self.rect.0),
            f(r.min.y, self.rect.1),
            f(r.max.x, self.rect.0),
            f(r.max.y, self.rect.1),
        )
    }
    pub fn pane(&self) -> egui::Rect {
        self.pane
    }
    pub fn ink(&self) -> Color32 {
        if self.skin.dark {
            Color32::WHITE
        } else {
            Color32::from_gray(20)
        }
    }
    pub fn fade(&self) -> f32 {
        if let Some(t) = self.fading {
            (1.0 - t / out()).clamp(0.0, 1.0)
        } else if self.quick {
            1.0
        } else {
            (self.opened.elapsed().as_secs_f32() / POP.duration * 2.0 * self.pace).clamp(0.0, 1.0)
        }
    }
    pub fn radius(&self) -> f32 {
        match self.skin.kind {
            _ if self.clear => crate::tile::ROUND,
            Surface::Acrylic => 8.0,
            _ => self.round,
        }
    }
    /// Moves the glass on; true while it isn't at rest.
    pub fn step(&mut self, dt: f32) -> bool {
        let going = self.any_leaving();
        if let Some(t) = &mut self.fading {
            *t += dt;
            if *t >= out() {
                self.fading = None;
                win::set_visible(self.hwnd, false);
                return false;
            }
            gpu::fade_away(&mut self.scene, dt, out());
            return true;
        }
        for l in &mut self.leaving {
            l.t += dt;
        }
        for l in &self.leaving {
            let r = self.left_to(l);
            self.scene
                .place(l.glass, Rect::new(r.left(), r.top(), r.width(), r.height()));
        }
        let scene = &mut self.scene;
        self.leaving.retain(|l| {
            if l.t >= LEAVE {
                scene.remove(l.glass);
            }
            l.t < LEAVE
        });
        let flows = gpu::flow(&mut self.scene, dt * self.pace);
        for (_, g) in &self.many {
            land(&mut self.scene, *g, 0.5 / self.scale);
        }
        flows || self.opened.elapsed().as_secs_f32() < 0.2 || going
    }
    pub fn paint(&mut self, gpu: &Gpu, draw: impl FnMut(&egui::Painter)) {
        // Gone or just going, it would be there in full once more: Windows takes a moment to hide it.
        if !self.open && !self.fading() {
            self.dirty = false;
            return;
        }
        let out = gpu::paint_frame(&self.ctx, self.surface.size(), self.scale, draw);
        let f = self
            .panel
            .and_then(|p| self.scene.current_frame(p))
            .unwrap_or(Rect::new(0.0, 0.0, 1.0, 1.0));
        let plate: Vec<Plate> = Plate::new(
            egui::Rect::from_min_size(pos2(f.x, f.y), vec2(f.width, f.height)),
            self.radius(),
            self.skin,
            self.fade(),
        )
        .into_iter()
        .collect();
        self.dirty = !self
            .surface
            .paint(gpu, &self.ctx, out, &self.scene, self.scale, &plate, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panes_come_to_rest_without_shaking() {
        for hz in [60.0, 144.0, 240.0] {
            let mut scene = Scene::new();
            let g = scene.add(Glass::new(Rect::new(160.0, 20.0, 160.0, 27.0)));
            scene.set_frame_with(g, Rect::new(100.0, 20.0, 160.0, 27.0), GLIDE);
            let mut at = vec![160.0];
            for _ in 0..(hz as usize) {
                gpu::flow(&mut scene, 1.0 / hz);
                land(&mut scene, g, 0.25);
                at.push(scene.current_frame(g).unwrap().x);
            }
            assert!(at.windows(2).all(|w| w[1] <= w[0]), "it goes back at {hz} Hz: {at:?}");
            assert_eq!(at.last(), Some(&100.0));
        }
    }
    #[test]
    fn a_closing_pane_is_gone_when_its_window_is() {
        for hz in [60.0, 144.0, 240.0] {
            for out in [0.09_f32, 0.13, 0.26] {
                let mut scene = Scene::new();
                let g = scene.add(Glass::new(Rect::new(0.0, 0.0, 160.0, 90.0)));
                while scene.update(0.1) {}
                scene.remove(g);
                (0..(out * hz).ceil() as usize).for_each(|_| gpu::fade_away(&mut scene, 1.0 / hz, out));
                assert!(scene.current_frame(g).is_none(), "still there after {out} s at {hz} Hz");
            }
        }
    }
    #[test]
    fn leaving_panes_speed_up_until_they_are_off_the_screen() {
        assert_eq!((gone_by(-0.1, 400.0), gone_by(0.0, 400.0)), (0.0, 0.0));
        assert!((gone_by(LEAVE, 400.0) - 400.0).abs() < 0.01 && (gone_by(9.0, 400.0) - 400.0).abs() < 0.01);
        let at: Vec<f32> = (0..=10).map(|i| gone_by(LEAVE * i as f32 / 10.0, 400.0)).collect();
        assert!(at.windows(2).all(|w| w[1] > w[0]) && at[5] < 200.0);
    }
}
