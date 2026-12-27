// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Previews of an app's windows over its dock icon.
use crate::dock::Shared;
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::menu::Act;
use crate::stage::{self, Thumb};
use crate::win::{self, Win};
use egui::{Align2, Color32, Rect, pos2, vec2};
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const TITLE: f32 = 26.0;

/// The dock icon under the pointer: its app, its middle and its top, px.
pub type Icon = (String, i32, i32);

pub struct Peek {
    pub float: Float,
    /// The pictures are on a window of their own, above the glass.
    stage: isize,
    icon: Option<Icon>,
    wins: Vec<Win>,
    thumbs: Vec<Option<Thumb>>,
    tiles: Vec<Rect>,
    /// What the pointer rests on, and since when.
    wait: Option<(String, Instant)>,
    left: Option<Instant>,
    hover: Option<(usize, bool)>,
}

/// Width of one preview so that `n` fit into `room`, and how many of them do.
fn fit(n: usize, want: f32, room: f32) -> (f32, usize) {
    let each = |n: usize| (room - 2.0 * PAD - (n as f32 - 1.0) * GAP) / n as f32;
    let mut k = n.max(1);
    while k > 1 && each(k) < 96.0 {
        k -= 1;
    }
    (want.min(each(k)), k)
}
/// The largest place of the shape `w` x `h` in the middle of `r`.
pub fn inside(r: Rect, (w, h): (i32, i32)) -> Rect {
    if w <= 0 || h <= 0 {
        return r;
    }
    let k = (r.width() / w as f32).min(r.height() / h as f32);
    Rect::from_center_size(r.center(), vec2(w as f32, h as f32) * k)
}

impl Peek {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        let mut float = Float::new(gpu, window, hwnd);
        float.pace = 4.0;
        Self {
            float,
            stage: stage::window(),
            icon: None,
            wins: vec![],
            thumbs: vec![],
            tiles: vec![],
            wait: None,
            left: None,
            hover: None,
        }
    }
    pub fn close(&mut self) {
        if !self.float.open {
            return;
        }
        self.float.fade_out();
        (self.icon, self.left, self.hover) = (None, None, None);
        if !self.float.fading() {
            self.gone();
        }
    }
    /// The pictures go last, when all else has faded.
    fn gone(&mut self) {
        self.thumbs.clear();
        win::set_visible(self.stage, false);
        win::let_through(self.float.hwnd, false);
    }
    fn fade(&mut self, gpu: &Gpu, dt: f32) -> bool {
        if !self.float.fading() {
            return false;
        }
        self.float.step(dt);
        if self.float.fading() {
            self.draw(gpu);
        } else {
            self.gone();
        }
        true
    }
    fn windows(sh: &Shared, app: &str) -> Vec<Win> {
        sh.snap.windows.iter().filter(|w| w.app == app).cloned().collect()
    }

    /// Width of a preview, and how many of `n` there are.
    fn count(&self, sh: &Shared, n: usize) -> (f32, usize) {
        let s = win::screen();
        fit(
            n,
            210.0 * sh.cfg.dock.peek_size,
            (s.right - s.left) as f32 / self.float.scale - 24.0,
        )
    }
    fn show(&mut self, gpu: &Gpu, sh: &Shared, icon: Icon) {
        self.close();
        self.gone();
        self.wins = Self::windows(sh, &icon.0);
        // Its last window may have closed just now.
        if self.wins.is_empty() {
            self.tiles.clear();
            return;
        }
        self.float.scale = win::scale(&self.float.window) as f32;
        let (s, scr) = (self.float.scale, win::screen());
        let (w, n) = self.count(sh, self.wins.len());
        self.wins.truncate(n);
        let tile = vec2(w, TITLE + w * 0.62);
        let size = vec2(2.0 * PAD + n as f32 * (w + GAP) - GAP, 2.0 * PAD + tile.y);
        let edge = (8.0 * s) as i32;
        let (pw, ph) = ((size.x * s) as i32, (size.y * s) as i32);
        let x = (icon.1 - pw / 2).min(scr.right - pw - edge).max(scr.left + edge);
        self.float
            .show(gpu, sh, (x, icon.2 - ph - (12.0 * s) as i32), size, size);
        let from = self.float.pane().min + vec2(PAD, PAD);
        self.tiles = (0..n)
            .map(|i| Rect::from_min_size(from + vec2(i as f32 * (w + GAP), 0.0), tile))
            .collect();
        stage::cover(self.stage);
        self.thumbs = self.wins.iter().map(|w| Thumb::new(self.stage, w.hwnd)).collect();
        self.icon = Some(icon);
        self.draw(gpu);
        self.float.appear();
        stage::cover(self.stage);
    }

    /// The preview under the pointer, and whether it is on its close button.
    fn hit(&self, c: (i32, i32)) -> Option<(usize, bool)> {
        if !self.float.open {
            return None;
        }
        let at = self.float.at(c);
        self.tiles
            .iter()
            .position(|t| t.contains(at))
            .map(|i| (i, cross(self.tiles[i]).expand(3.0).contains(at)))
    }
    pub fn click(&mut self, c: (i32, i32)) -> Option<Act> {
        let (i, shut) = self.hit(c)?;
        let h = self.wins[i].hwnd;
        // Closing keeps the others in view; the list follows once the window is gone.
        if shut {
            return Some(Act::Close(vec![h]));
        }
        self.close();
        Some(Act::Activate(h))
    }

    /// `icon` is the open app under the pointer. True while something moves.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, icon: Option<Icon>, c: (i32, i32), blocked: bool) -> bool {
        if blocked || !sh.cfg.dock.peek || sh.full() {
            self.close();
            self.wait = None;
            return self.fade(gpu, dt);
        }
        // Between the icon and the previews the pointer is on neither.
        let near = self.float.open && {
            let (r, p) = (
                self.float.on_screen(self.float.pane()),
                self.icon.as_ref().map_or(0, |i| i.2),
            );
            c.0 >= r.0 && c.0 <= r.2 && c.1 >= r.1 && c.1 <= p + 4
        };
        match &icon {
            Some(i) if self.wait.as_ref().is_none_or(|w| w.0 != i.0) => self.wait = Some((i.0.clone(), Instant::now())),
            None => self.wait = None,
            _ => {}
        }
        if let Some(i) = icon {
            self.left = None;
            let other = self.icon.as_ref().is_none_or(|o| o.0 != i.0);
            let rested = self.wait.as_ref().is_some_and(|w| {
                w.1.elapsed().as_secs_f32() >= if self.float.open { 0.03 } else { sh.cfg.dock.peek_delay }
            });
            if other && rested && !win::mouse_down() {
                self.show(gpu, sh, i);
            }
        } else if near {
            self.left = None;
        } else if self.float.open && self.left.get_or_insert_with(Instant::now).elapsed().as_millis() > 130 {
            self.close();
        }
        if !self.float.open {
            return self.fade(gpu, dt) || self.wait.is_some();
        }

        let now = Self::windows(sh, &self.icon.as_ref().map(|i| i.0.clone()).unwrap_or_default());
        if now.is_empty() {
            self.close();
            return true;
        }
        let same = |a: &[Win], b: &[Win]| a.iter().zip(b).all(|(a, b)| a.hwnd == b.hwnd);
        // Only so many fit; asking for more of them would open it anew for ever.
        if (!same(&self.wins, &now) || self.wins.len() != self.count(sh, now.len()).1)
            && let Some(i) = self.icon.clone()
        {
            self.show(gpu, sh, i);
        }
        for (a, b) in self.wins.iter_mut().zip(now) {
            if a.title != b.title {
                a.title = b.title;
                self.float.dirty = true;
            }
        }
        let hover = self.hit(c);
        self.float.dirty |= hover != self.hover;
        self.hover = hover;
        let moving = self.float.step(dt);
        if moving || self.float.dirty {
            self.draw(gpu);
        }
        moving || self.float.dirty
    }

    fn draw(&mut self, gpu: &Gpu) {
        let (fade, ink, scr) = (self.float.fade(), self.float.ink(), win::screen());
        for (t, r) in self.thumbs.iter().zip(&self.tiles) {
            let Some(t) = t else { continue };
            let r = self.float.on_screen(inside(picture(*r), t.size()));
            t.put((r.0 - scr.left, r.1 - scr.top, r.2 - scr.left, r.3 - scr.top), fade);
        }
        let (tiles, wins, thumbs, hover) = (&self.tiles, &self.wins, &self.thumbs, self.hover);
        self.float.paint(gpu, |p| {
            for (i, (r, win)) in tiles.iter().zip(wins).enumerate() {
                let on = hover.is_some_and(|h| h.0 == i);
                p.rect_filled(
                    r.expand(4.0),
                    9.0,
                    ink.gamma_multiply(if on { crate::skin::marks().pointed } else { 0.0 } * fade),
                );
                // On its way out the pictures may be gone already.
                if thumbs.get(i).is_some_and(|t| t.is_none()) {
                    p.rect_filled(picture(*r), 4.0, ink.gamma_multiply(0.1 * fade));
                }
                let mut job = egui::text::LayoutJob::simple_singleline(
                    win.title.clone(),
                    gpu::font(12.0),
                    ink.gamma_multiply(fade),
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - if on { 26.0 } else { 8.0 });
                let g = p.layout_job(job);
                p.galley(pos2(r.left() + 4.0, r.top() + 10.0 - g.size().y / 2.0), g, ink);
                if on {
                    let (x, hot) = (cross(*r), hover == Some((i, true)));
                    if hot {
                        p.circle_filled(x.center(), 10.0, Color32::from_rgb(232, 60, 50));
                    }
                    p.text(
                        x.center(),
                        Align2::CENTER_CENTER,
                        "\u{E711}",
                        gpu::icons(9.0),
                        if hot { Color32::WHITE } else { ink.gamma_multiply(fade) },
                    );
                }
            }
        });
    }
}
fn picture(tile: Rect) -> Rect {
    Rect::from_min_max(tile.min + vec2(0.0, TITLE), tile.max)
}
fn cross(tile: Rect) -> Rect {
    Rect::from_center_size(pos2(tile.right() - 10.0, tile.top() + 10.0), vec2(18.0, 18.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_shrink_before_any_is_left_out() {
        assert_eq!(fit(2, 210.0, 1900.0), (210.0, 2));
        let (w, n) = fit(12, 210.0, 1900.0);
        assert!(n == 12 && (96.0..210.0).contains(&w));
        let (w, n) = fit(60, 210.0, 1900.0);
        assert!(n < 60 && w >= 96.0 && 2.0 * PAD + n as f32 * (w + GAP) - GAP <= 1900.5);
        assert_eq!(
            inside(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0)), (100, 100)),
            Rect::from_min_size(pos2(50.0, 0.0), vec2(100.0, 100.0))
        );
    }
}
