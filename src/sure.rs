// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Asks whether the computer is really to shut down or start again, in the middle of the screen.
use crate::dock::Shared;
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::win;
use egui::{Align2, Color32, Rect, pos2, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};
use winit::window::Window;

/// Laid out like the question macOS asks before it shuts down; all in points.
const SIZE: egui::Vec2 = vec2(267.0, 250.0);
/// Around the text, and around the buttons.
const TEXT: f32 = 21.0;
const PAD: f32 = 16.0;
const ICON: f32 = 62.0;
const BUTTON: f32 = 28.0;
/// How far down the question is, and what happens otherwise.
const QUESTION: f32 = 100.0;
const WARNING: f32 = 141.0;
/// So long it waits for an answer.
const LONG: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Shutdown,
    Restart,
}
impl What {
    /// Its symbol, the question, what will happen and the button.
    fn words(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Shutdown => (
                "\u{E7E8}",
                "Are you sure you want to shut down your computer now?",
                "shut down",
                "Shut Down",
            ),
            Self::Restart => (
                "\u{E777}",
                "Are you sure you want to restart your computer now?",
                "restart",
                "Restart",
            ),
        }
    }
}

pub struct Sure {
    pub float: Float,
    what: What,
    /// What the pointer is on: 0 cancels, 1 does it.
    hover: Option<usize>,
    /// The one Enter presses; marked once the keyboard was used to choose.
    chosen: usize,
    marked: bool,
    since: Instant,
    /// When it last looked at the time, and the seconds it showed.
    seen: (Instant, u64),
    /// Has asked for the keyboard a second time.
    again: bool,
    down: bool,
}
/// The two buttons, side by side at the bottom of the pane.
fn buttons(pane: Rect) -> [Rect; 2] {
    let wide = (pane.width() - 2.0 * PAD - 8.0) / 2.0;
    [0.0, wide + 8.0].map(|x| {
        let at = pos2(pane.left() + PAD + x, pane.bottom() - PAD - BUTTON);
        Rect::from_min_size(at, vec2(wide, BUTTON))
    })
}
impl Sure {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        Self {
            // The corners follow those of the buttons in them.
            float: Float::new(gpu, window, hwnd).rounded(PAD + BUTTON / 2.0),
            what: What::Shutdown,
            hover: None,
            chosen: 1,
            marked: false,
            since: Instant::now(),
            seen: (Instant::now(), 0),
            again: false,
            down: false,
        }
    }
    pub fn ask(&mut self, gpu: &Gpu, sh: &Shared, what: What) {
        (self.what, self.hover, self.chosen) = (what, None, 1);
        (self.since, self.again, self.down) = (Instant::now(), false, win::mouse_down());
        self.marked = false;
        self.seen = (self.since, self.left());
        let (scale, s) = (win::scale(&self.float.window) as f32, win::screen());
        self.float.scale = scale;
        let (w, h) = ((SIZE.x * scale) as i32, (SIZE.y * scale) as i32);
        // A little above the middle, where the eye expects it.
        let at = (
            (s.left + s.right - w) / 2,
            s.top + ((s.bottom - s.top - h) as f32 * 0.42) as i32,
        );
        self.float.show(gpu, sh, at, SIZE, SIZE);
        self.draw(gpu);
        win::set_typing(self.float.hwnd);
        self.float.appear();
        if win::AWAY == 0 {
            win::take_keyboard(self.float.hwnd);
        }
    }
    pub fn close(&mut self) {
        if self.float.open {
            // It is out of the way already, and lets go of the keyboard.
            win::set_chrome(self.float.hwnd, true);
            self.float.fade_out();
        }
    }
    fn hit(&self, c: (i32, i32)) -> Option<usize> {
        let at = self.float.at(c);
        let b = buttons(self.float.pane());
        b.iter().position(|b| self.float.open && b.contains(at))
    }
    /// The seconds left to answer.
    fn left(&self) -> u64 {
        LONG.saturating_sub(self.since.elapsed()).as_secs_f32().ceil() as u64
    }
    /// What happens because nobody answered in time.
    pub fn unanswered(&mut self) -> Option<What> {
        if !self.float.open {
            return None;
        }
        let gap = self.seen.0.elapsed();
        self.seen.0 = Instant::now();
        // The computer was asleep, or this program stood still: nobody could have answered.
        if gap > Duration::from_secs(5) {
            self.close();
            return None;
        }
        (self.left() == 0).then(|| {
            self.close();
            self.what
        })
    }
    fn press(&mut self, i: usize) -> Option<What> {
        self.close();
        (i == 1).then_some(self.what)
    }
    /// What was agreed to.
    pub fn click(&mut self, c: (i32, i32)) -> Option<What> {
        let i = self.hit(c)?;
        self.press(i)
    }
    pub fn key(&mut self, e: &KeyEvent) -> Option<What> {
        // Enter may still be held from the search.
        if !self.float.open || !e.state.is_pressed() || e.repeat {
            return None;
        }
        match &e.logical_key {
            Key::Named(NamedKey::Enter | NamedKey::Space) => return self.press(self.chosen),
            Key::Named(NamedKey::Escape) => self.close(),
            Key::Named(NamedKey::Tab) => self.chosen = 1 - self.chosen,
            Key::Named(NamedKey::ArrowLeft) => self.chosen = 0,
            Key::Named(NamedKey::ArrowRight) => self.chosen = 1,
            _ => return None,
        }
        (self.marked, self.float.dirty) = (true, true);
        None
    }
    /// True while anything moves.
    pub fn tick(&mut self, gpu: &Gpu, dt: f32, c: (i32, i32)) -> bool {
        if !self.float.open && !self.float.fading() {
            return false;
        }
        if self.float.open {
            let hover = self.hit(c);
            self.float.dirty |= hover != self.hover;
            self.hover = hover;
            let left = self.left();
            self.float.dirty |= left != self.seen.1;
            self.seen.1 = left;
            let down = win::mouse_down();
            let r = self.float.on_screen(self.float.pane());
            let beside = !(r.0..r.2).contains(&c.0) || !(r.1..r.3).contains(&c.1);
            if win::escape_down() || down && !self.down && beside {
                self.close();
            }
            self.down = down;
            // The search gives the keyboard back to the app before once it is gone, which may come after us.
            if !self.again && self.since.elapsed() > Duration::from_millis(300) {
                self.again = true;
                if win::AWAY == 0 && self.float.open && win::foreground() != self.float.hwnd {
                    win::take_keyboard(self.float.hwnd);
                }
            }
        }
        if self.float.step(dt) || self.float.dirty {
            self.draw(gpu);
        }
        true
    }
    fn draw(&mut self, gpu: &Gpu) {
        let (fade, ink, pane) = (self.float.fade(), self.float.ink(), self.float.pane());
        let (glyph, question, does, yes) = self.what.words();
        let (hover, chosen, marked, left) = (self.hover, self.chosen, self.marked, self.left());
        let accent = crate::accent::deep();
        let text = format!(
            "If you do nothing, the computer will {does} automatically in {left}\u{a0}second{}.",
            if left == 1 { "" } else { "s" }
        );
        self.float.paint(gpu, |p| {
            let pale = |a: f32| ink.gamma_multiply(a * fade);
            let white = Color32::WHITE.gamma_multiply(fade);
            let ring = egui::Stroke::new(1.5, pale(0.55));
            let from = pane.min + vec2(TEXT, TEXT);
            let round = from + vec2(ICON, ICON) / 2.0;
            p.circle_filled(round, ICON / 2.0, Color32::from_gray(150).gamma_multiply(fade));
            p.text(round, Align2::CENTER_CENTER, glyph, gpu::icons(ICON * 0.56), white);
            for (y, t, font, a) in [
                (QUESTION, question.to_string(), gpu::bold(13.5), 0.95),
                (WARNING, text.clone(), gpu::font(13.0), 0.85),
            ] {
                let t = p.layout(t, font, pale(a), pane.width() - 2.0 * TEXT);
                p.galley(pos2(from.x, pane.top() + y), t, ink);
            }
            for (i, (b, t)) in buttons(pane).into_iter().zip(["Cancel", yes]).enumerate() {
                let (back, front) = if i == 1 {
                    (accent.gamma_multiply(fade), white)
                } else {
                    (pale(0.1), pale(0.9))
                };
                let round = BUTTON / 2.0;
                p.rect_filled(b, round, back);
                if hover == Some(i) {
                    p.rect_filled(b, round, pale(0.1));
                }
                if marked && chosen == i {
                    p.rect_stroke(b, round, ring, egui::StrokeKind::Inside);
                }
                p.text(b.center(), Align2::CENTER_CENTER, t, gpu::font(13.0), front);
            }
        });
    }
    /// The middle of a button on screen.
    #[cfg(feature = "offscreen")]
    pub fn button(&self, i: usize) -> (i32, i32) {
        let r = self.float.on_screen(buttons(self.float.pane())[i]);
        ((r.0 + r.2) / 2, (r.1 + r.3) / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_buttons_are_apart_and_below_the_text() {
        let pane = Rect::from_min_size(pos2(26.0, 26.0), SIZE);
        let [a, b] = buttons(pane);
        assert!(pane.contains_rect(a) && pane.contains_rect(b) && !a.intersects(b));
        // Three lines of what will happen fit above them.
        assert!(a.top() > pane.top() + WARNING + 3.0 * 17.0);
    }
}
