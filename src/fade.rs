// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Light text on a bright wallpaper: the screen gets darker towards its top. A window behind all others and up to
//! a few times as high as the bar shows the wallpaper that is there, darkened already. A see-through black one would do, if the graphics
//! card didn't mix those by itself on some PCs: the monitor then shows about half of what a screenshot does. There is
//! nothing to mix in a solid picture, so both show the same.
use crate::gpu::{self, Gpu, UiSurface};
use crate::win;
use egui::{Color32, ColorImage, TextureHandle, TextureOptions, pos2, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::Window;

/// How black it is at the very top.
pub const BLACK: f32 = 0.26;

/// How bright the brightest parts are, `0..=1`; a tenth of the picture may be brighter still.
pub fn glare(rgba: &[u8]) -> f32 {
    let mut count = [0usize; 256];
    for p in rgba.chunks_exact(4) {
        count[(p[0] as usize * 54 + p[1] as usize * 183 + p[2] as usize * 19) >> 8] += 1;
    }
    let mut left = rgba.len() / 40;
    for (i, n) in count.iter().enumerate().rev() {
        if *n > left {
            return i as f32 / 255.0;
        }
        left -= n;
    }
    0.0
}
/// How much of it a wallpaper needs, `0..=1`.
pub fn needed(glare: f32) -> f32 {
    ((glare - 0.45) / 0.35).clamp(0.0, 1.0)
}
/// How far down it goes, in heights of the bar, so softly that nobody sees where it ends.
pub const REACH: f32 = 5.0;
/// How black it is at a height, where 1 is the lower edge of the bar and `reach` is where it ends.
fn black(at: f32, reach: f32) -> f32 {
    let t = (at / reach).clamp(0.0, 1.0);
    // Without room below the bar it has to stay dark for longer, to be there behind the text.
    if reach <= 1.5 {
        let t = t.powf(2.2);
        return BLACK * (1.0 - t * t * (3.0 - 2.0 * t));
    }
    BLACK * (1.0 - t * t * t * (t * (6.0 * t - 15.0) + 10.0))
}
/// What is left of the wallpaper's light there. It never gets past black, however strong it is set.
fn left(at: f32, reach: f32, strength: f32) -> f32 {
    (1.0 - (strength * black(at, reach)).clamp(0.0, 1.0)).powf(0.75)
}
/// The wallpaper behind the bar, darkened. The bar is `high` pixels high and has slid up by `up`.
fn darkened(px: &[u8], (w, h): (usize, usize), high: f32, up: f32, strength: f32) -> ColorImage {
    let mut out = Vec::with_capacity(w * h);
    for (y, row) in px.chunks_exact(w * 4).take(h).enumerate() {
        let k = left((y as f32 + 0.5 + up) / high, h as f32 / high, strength);
        let to: [u8; 256] = std::array::from_fn(|c| (c as f32 * k + 0.5) as u8);
        out.extend(
            row.chunks_exact(4)
                .map(|p| Color32::from_rgb(to[p[0] as usize], to[p[1] as usize], to[p[2] as usize])),
        );
    }
    ColorImage::new([w, h], out)
}

/// What it lies next to where an app is behind the bar.
#[derive(Clone, Copy, PartialEq)]
pub enum Over {
    /// Right below the bar, and so over everything there.
    Below(isize),
    /// Right above that app, and below what is in front of it.
    Above(isize),
}

pub struct Fade {
    surface: UiSurface,
    hwnd: isize,
    ctx: egui::Context,
    picture: Option<TextureHandle>,
    /// Where the bar is, its height, how strong this is, and how far the bar has slid up.
    now: Option<((i32, i32, i32, i32), f32, f32, f32)>,
    over: Option<Over>,
    /// Whether Win + D has brought the desktop to the front, and when that was looked up.
    raised: (bool, Instant),
}
impl Fade {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        win::set_beneath(hwnd);
        Self {
            surface: UiSurface::new(gpu, window, true),
            hwnd,
            ctx: egui::Context::default(),
            picture: None,
            now: None,
            over: None,
            raised: (false, Instant::now()),
        }
    }
    /// Win + D brings the desktop in front of everything that lies behind the windows, this too.
    fn stay(&mut self) {
        let Some((bar, ..)) = self.now.filter(|_| self.over.is_none()) else {
            self.raised.0 = false;
            return;
        };
        if self.raised.1.elapsed() < Duration::from_millis(50) {
            return;
        }
        let front = win::raised_desktop();
        if let Some(d) = front.filter(|d| win::in_front(*d, self.hwnd)) {
            win::place_over(d, self.hwnd, bar);
        } else if front.is_none() && self.raised.0 {
            win::place_beneath(self.hwnd, bar.0, bar.1, bar.2, bar.3);
        }
        self.raised = (front.is_some(), Instant::now());
    }
    #[cfg(all(test, feature = "offscreen"))]
    pub fn window(&self) -> isize {
        self.hwnd
    }
    /// Its window and where that is, while it is there.
    pub fn place(&self) -> Option<crate::worker::Place> {
        let (x, y, w, h) = self.now?.0;
        Some((self.hwnd, (x, y, x + w, y + h)))
    }
    /// It lies right above an app, and not below the bar.
    pub fn above_app(&self) -> bool {
        self.now.is_some() && matches!(self.over, Some(Over::Above(_)))
    }
    pub fn hide(&mut self, gpu: &Gpu) {
        if self.now.take().is_some() {
            self.picture = None;
            self.surface.hide(gpu, &self.ctx, 1.0);
        }
    }
    /// `px` is the wallpaper at `bar`, which may go on below the bar, and `new` whether it is another one than the last time.
    /// Returns false when there was nothing to draw to; try again next tick.
    pub fn show(
        &mut self,
        gpu: &Gpu,
        bar: (i32, i32, i32, i32),
        scale: f32,
        high: f32,
        strength: f32,
        up: f32,
        px: Option<&[u8]>,
        new: bool,
        over: Option<Over>,
    ) -> bool {
        self.stay();
        let size = (bar.2 as usize, bar.3 as usize);
        let px = px.filter(|p| p.len() >= size.0 * size.1 * 4 && size.0 * size.1 > 0);
        let (Some(px), true) = (px, strength > 0.0) else {
            self.hide(gpu);
            return true;
        };
        let now = Some((bar, high * scale, strength, up * scale));
        if self.now == now && self.over == over && !new {
            return true;
        }
        if self.over != over || self.now.is_none_or(|n| n.0 != bar) {
            self.over = over;
            match over {
                Some(Over::Below(h)) => win::place_under(h, self.hwnd, bar),
                Some(Over::Above(h)) => win::place_over(h, self.hwnd, bar),
                None => win::place_beneath(self.hwnd, bar.0, bar.1, bar.2, bar.3),
            }
            self.surface.resize(gpu, bar.2 as u32, bar.3 as u32);
        }
        let img = darkened(px, size, high * scale, up * scale, strength);
        match &mut self.picture {
            // Setting all of it would make a new texture on the graphics card every time.
            Some(t) if t.resolution() == [size.0, size.1] => t.set_partial([0, 0], img, TextureOptions::NEAREST),
            Some(t) => t.set(img, TextureOptions::NEAREST),
            None => self.picture = Some(self.ctx.load_texture("top", img, TextureOptions::NEAREST)),
        }
        let id = self.picture.as_ref().map(|t| t.id());
        let whole = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(bar.2 as f32 / scale, bar.3 as f32 / scale));
        let out = gpu::paint_frame(&self.ctx, (bar.2 as u32, bar.3 as u32), scale, |p| {
            if let Some(id) = id {
                let all = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                p.image(id, whole, all, Color32::WHITE);
            }
        });
        if !self.surface.paint(gpu, &self.ctx, out, gpu::nothing) {
            return false;
        }
        if self.now.is_none() {
            self.surface.show(gpu);
        }
        self.now = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bright_wallpapers_get_darker() {
        let of = |v: &[(u8, usize)]| {
            let px: Vec<u8> = v.iter().flat_map(|(c, n)| [*c, *c, *c, 255].repeat(*n)).collect();
            needed(glare(&px))
        };
        assert_eq!(of(&[(40, 100)]), 0.0);
        assert_eq!(of(&[(250, 100)]), 1.0);
        // A few bright dots don't count, a bright quarter does.
        assert_eq!(of(&[(40, 95), (250, 5)]), 0.0);
        assert_eq!(of(&[(40, 75), (250, 25)]), 1.0);
    }
    #[test]
    fn it_only_gets_lighter_on_the_way_down_and_ends() {
        for reach in [1.0, REACH] {
            let v: Vec<f32> = (0..=100).map(|i| black(i as f32 / 100.0 * reach, reach)).collect();
            assert!(v.windows(2).all(|w| w[0] >= w[1]) && v[0] == BLACK && v[100] == 0.0);
            // Where the text is, nearly all of it is there.
            assert!(black(0.6, reach) > 0.7 * BLACK);
        }
        // Behind the whole bar if it may go on below.
        assert!(black(1.0, REACH) > 0.9 * BLACK);
        // As strong as the settings go it stays a picture.
        assert!((0.0..=1.0).contains(&left(0.0, 1.0, 0.8 / BLACK)) && left(0.0, 1.0, 0.0) == 1.0);
    }
    #[test]
    fn the_picture_is_solid_and_keeps_its_colours() {
        let px = [200u8, 100, 50, 0].repeat(4 * 30);
        let i = darkened(&px, (4, 30), 30.0, 0.0, 1.0);
        assert!(i.resolution() == [4, 30] && i.pixels().iter().all(|p| p.a() == 255));
        let (top, end) = (i.pixels()[0], i.pixels()[4 * 30 - 1]);
        assert!((150..170).contains(&top.r()) && end.r() > 195, "{top:?} {end:?}");
        assert!((top.r() as i32 - 2 * top.g() as i32).abs() <= 2);
        // The bar has slid away: nothing is dark any more.
        assert_eq!(darkened(&px, (4, 30), 30.0, 31.0, 1.0).pixels()[0].r(), 200);
    }
}
