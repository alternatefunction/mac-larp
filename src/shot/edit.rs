// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The window for cropping a screenshot and drawing on it.
use super::marks::{self, Mark, What};
use super::screen::Picture;
use crate::gpu::{self, Gpu, UiSurface};
use crate::win;
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Event, Key, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2,
};
use egui::{pos2, vec2};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::Window;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Crop,
    Pen,
    Arrow,
    Box,
    Text,
    Blur,
}
const TOOLS: [(Tool, &str); 6] = [
    (Tool::Crop, "Crop"),
    (Tool::Pen, "Pen"),
    (Tool::Arrow, "Arrow"),
    (Tool::Box, "Box"),
    (Tool::Text, "Text"),
    (Tool::Blur, "Blur"),
];
const COLORS: [(u8, u8, u8); 6] = [
    (240, 60, 50),
    (250, 200, 40),
    (60, 190, 90),
    (40, 130, 250),
    (255, 255, 255),
    (20, 20, 20),
];
/// How thick lines are on a monitor of usual size, pixels.
const SIZES: [f32; 3] = [3.0, 5.0, 9.0];
/// Height of the row of tools, and the room around the picture.
const BAR: f32 = 56.0;
const AROUND: f32 = 20.0;
/// Below the picture, for the zoom, and how wide that is.
const FOOT: f32 = 40.0;
const SLIDER: f32 = 130.0;
/// So many pixels of the screen are the most for one of the picture.
const CLOSEST: f32 = 8.0;
/// The tools need this much room.
const LEAST: Vec2 = vec2(970.0, 420.0);
/// So close to an edge of the window that is what is held.
const EDGE: f32 = 7.0;

/// How it ended.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    Cancel,
    /// Copied, and saved too if that is asked for here.
    Done {
        save: bool,
    },
}

/// All that can be undone.
#[derive(Clone, Default, PartialEq)]
struct Work {
    marks: Vec<Mark>,
    crop: Option<Rect>,
}
/// What is held while cropping: the edges that move with the pointer.
#[derive(Clone, Copy)]
struct Grip {
    left: bool,
    top: bool,
    right: bool,
    bottom: bool,
    last: Pos2,
}

/// An edge or a corner of the window that is held: which way it goes, where the mouse was, and the window's place then.
#[derive(Clone, Copy)]
struct Pull {
    way: (i32, i32),
    from: (i32, i32),
    was: (i32, i32, i32, i32),
}
impl Pull {
    /// The window's place with the mouse here. The other edge stays where it is.
    fn to(&self, c: (i32, i32), least: (i32, i32)) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = self.was;
        let along = |way: i32, by: i32, at: i32, long: i32, least: i32| {
            let new = (long + way * by).max(least.min(long));
            (if way < 0 { at + long - new } else { at }, new)
        };
        let (x, w) = along(self.way.0, c.0 - self.from.0, x, w, least.0);
        let (y, h) = along(self.way.1, c.1 - self.from.1, y, h, least.1);
        (x, y, w, h)
    }
}

pub struct Editor {
    pub window: Arc<Window>,
    ctx: egui::Context,
    state: egui_winit::State,
    surface: UiSurface,
    picture: Picture,
    pub file: Option<PathBuf>,
    /// How large things were on the monitor it is from.
    z: f32,
    work: Work,
    past: Vec<Work>,
    future: Vec<Work>,
    pub tool: Tool,
    color: usize,
    size: usize,
    /// The mark that is being drawn, or the text that is being typed.
    now: Option<Mark>,
    typing: bool,
    /// Where the mouse went down.
    start: Pos2,
    grip: Option<Grip>,
    pull: Option<Pull>,
    /// Its place before it filled the screen.
    small: Option<(i32, i32, i32, i32)>,
    /// The picture as large as it is shown, and what it was made of: its size and what is blurred.
    shown: Option<(egui::TextureHandle, ([usize; 2], bool, Vec<Mark>))>,
    view: View,
    /// Pixels of the screen for one of the picture.
    close: f32,
    pub next: Instant,
    pub end: Option<End>,
    /// To be copied as it is now, while the window stays.
    pub copy: bool,
    /// When that was done the last time.
    copied: Option<Instant>,
}

/// How large the window is for a picture, points, in a room of this size.
fn fit(picture: Vec2, room: Vec2) -> Vec2 {
    let around = vec2(2.0 * AROUND, BAR + AROUND + FOOT);
    let most = (room * 0.86 - around).max(vec2(100.0, 100.0));
    let k = (most.x / picture.x).min(most.y / picture.y).min(1.0);
    (picture * k + around).max(LEAST).min(room)
}

/// How close the picture is, and which of its points is in the middle of the room for it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct View {
    /// Times what shows all of it.
    zoom: f32,
    middle: Pos2,
}
impl View {
    const ALL: Self = Self {
        zoom: 1.0,
        middle: Pos2::ZERO,
    };
    /// Points of the screen for one pixel of a picture of this size, all of it being in the room.
    fn least(whole: Vec2, room: Rect, dots: f32) -> f32 {
        (room.width() / whole.x).min(room.height() / whole.y).min(1.0 / dots)
    }
    /// The largest zoom.
    fn most(whole: Vec2, room: Rect, dots: f32) -> f32 {
        (CLOSEST / dots / Self::least(whole, room, dots)).max(1.0)
    }
    /// Keeps to what there is: no more empty room than needed.
    fn kept(self, whole: Vec2, room: Rect, dots: f32) -> Self {
        let zoom = self.zoom.clamp(1.0, Self::most(whole, room, dots));
        let half = room.size() / 2.0 / (Self::least(whole, room, dots) * zoom);
        let one = |v: f32, half: f32, all: f32| {
            if 2.0 * half >= all {
                all / 2.0
            } else {
                v.clamp(half, all - half)
            }
        };
        let middle = pos2(one(self.middle.x, half.x, whole.x), one(self.middle.y, half.y, whole.y));
        Self { zoom, middle }
    }
    /// This much closer, with what is at this point of the screen staying there.
    fn closer(self, by: f32, at: Pos2, whole: Vec2, room: Rect, dots: f32) -> Self {
        let k = Self::least(whole, room, dots) * self.zoom;
        let zoom = (self.zoom * by).clamp(1.0, Self::most(whole, room, dots));
        let off = at - room.center();
        let middle = self.middle + off / k - off / (k * zoom / self.zoom);
        Self { zoom, middle }.kept(whole, room, dots)
    }
}

impl Editor {
    /// `room` is the free part of the monitor, pixels, and `s` how large things are there. Also gives its place.
    pub fn place(picture: (u32, u32), room: (i32, i32, i32, i32), s: f32) -> (i32, i32, i32, i32) {
        let all = vec2((room.2 - room.0) as f32, (room.3 - room.1) as f32);
        let size = fit(vec2(picture.0 as f32, picture.1 as f32) / s, all / s) * s;
        let (w, h) = (size.x as i32, size.y as i32);
        let (x, y) = ((room.0 + room.2 - w) / 2, (room.1 + room.3 - h) / 2);
        (x, y, w, h)
    }
    pub fn new(gpu: &Gpu, window: Arc<Window>, picture: Picture, file: Option<PathBuf>, z: f32) -> Self {
        let ctx = gpu::context();
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let (w, h) = picture.size();
        Self {
            surface: UiSurface::new(gpu, window.clone(), false),
            window,
            ctx,
            state,
            picture: Picture {
                area: (0, 0, w as i32, h as i32),
                ..picture
            },
            file,
            z,
            work: Work::default(),
            past: vec![],
            future: vec![],
            tool: Tool::Pen,
            color: 0,
            size: 1,
            now: None,
            typing: false,
            start: Pos2::ZERO,
            grip: None,
            pull: None,
            small: None,
            shown: None,
            view: View::ALL,
            close: 1.0,
            next: Instant::now(),
            end: None,
            copy: false,
            copied: None,
        }
    }
    pub fn event(&mut self, e: &winit::event::WindowEvent) {
        if *e == winit::event::WindowEvent::CloseRequested {
            self.end = Some(End::Cancel);
        }
        let Some(e) = &win::pretend_event(&self.window, e) else {
            return;
        };
        if self.state.on_window_event(&self.window, e).repaint {
            self.next = Instant::now();
        }
    }
    /// What it became, once it is done.
    pub fn result(&self, gpu: &Gpu) -> Option<Picture> {
        marks::finished(gpu, &self.picture, &self.work.marks, self.work.crop)
    }
    fn whole(&self) -> Rect {
        let (w, h) = self.picture.size();
        Rect::from_min_size(pos2(0.0, 0.0), vec2(w as f32, h as f32))
    }
    /// Has to come before every change.
    fn remember(&mut self) {
        self.past.push(self.work.clone());
        self.future.clear();
    }
    fn undo(&mut self) {
        // What is only being typed goes first.
        if self.now.take().is_some() {
            self.typing = false;
        } else if let Some(w) = self.past.pop() {
            self.future.push(std::mem::replace(&mut self.work, w));
        }
    }
    fn redo(&mut self) {
        if let Some(w) = self.future.pop() {
            self.past.push(std::mem::replace(&mut self.work, w));
        }
    }
    /// What was drawn or typed counts from now on.
    fn settle(&mut self) {
        self.typing = false;
        if let Some(m) = self.now.take().filter(|m| !m.is_nothing()) {
            self.remember();
            self.work.marks.push(m);
        }
    }
    fn copy_now(&mut self) {
        self.settle();
        (self.copy, self.copied) = (true, Some(Instant::now()));
    }
    fn finish(&mut self, end: End) {
        self.settle();
        self.end = Some(end);
    }

    pub fn draw(&mut self, gpu: &Gpu, dark: bool, saves: bool) {
        let s = self.window.inner_size();
        if s.width == 0 || s.height == 0 {
            return;
        }
        self.surface.resize(gpu, s.width, s.height);
        let input = self.state.take_egui_input(&self.window);
        let ctx = self.ctx.clone();
        let out = ctx.run_ui(input, |ui| self.ui(ui, dark, saves));
        self.state
            .handle_platform_output(&self.window, out.platform_output.clone());
        let wait = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::from_secs(1), |v| v.repaint_delay);
        self.next = Instant::now() + wait.min(Duration::from_secs(1));
        if !self.surface.paint(gpu, &ctx, out, gpu::nothing) {
            self.next = Instant::now();
        }
    }
    fn ui(&mut self, ui: &mut Ui, dark: bool, saves: bool) {
        let full = ui.ctx().content_rect();
        let look = Look::new(dark);
        ui.painter().rect_filled(full, 0.0, look.ground);
        let bar = Rect::from_min_size(full.min, vec2(full.width(), BAR));
        // First, so that everything on it is above it.
        let grab = ui.interact(bar, ui.scope_id().with("bar"), Sense::click_and_drag());
        if grab.double_clicked() {
            self.fill();
        } else if grab.drag_started() && win::AWAY == 0 {
            self.small = None;
            let _ = self.window.drag_window();
        }
        self.keys(ui);
        self.bar(ui, bar, &look, saves);
        let room = Rect::from_min_max(
            pos2(full.left() + AROUND, bar.bottom() + AROUND),
            pos2(full.right() - AROUND, full.bottom() - FOOT),
        );
        self.closer(ui, room, &look);
        self.canvas(ui, room, &look);
        self.edges(ui, full);
    }
    /// Where the window is, pixels.
    pub fn at(&self) -> (i32, i32, i32, i32) {
        let (p, s) = (
            self.window.outer_position().unwrap_or_default(),
            self.window.outer_size(),
        );
        (p.x, p.y, s.width as i32, s.height as i32)
    }
    /// As large as the free part of the screen, or as it was before.
    fn fill(&mut self) {
        let h = crate::handle(&self.window);
        if let Some(r) = self.small.take() {
            return win::reshape(h, r);
        }
        let (x, y, w, ht) = self.at();
        let r = win::free_part(win::monitor_at((x - win::AWAY + w / 2, y + ht / 2)).0);
        self.small = Some((x, y, w, ht));
        win::reshape(h, (r.0 + win::AWAY, r.1, r.2 - r.0, r.3 - r.1));
    }
    /// The window has no frame of Windows', so it is made larger and smaller here.
    fn edges(&mut self, ui: &mut Ui, full: Rect) {
        let mid = full.shrink(EDGE);
        let span = |way: i32, a: f32, b: f32, c: f32, d: f32| match way {
            -1 => (a, b),
            0 => (b, c),
            _ => (c, d),
        };
        for (x, y) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (1, -1), (-1, 1)] {
            let (l, r) = span(x, full.left(), mid.left(), mid.right(), full.right());
            let (t, b) = span(y, full.top(), mid.top(), mid.bottom(), full.bottom());
            let area = Rect::from_min_max(pos2(l, t), pos2(r, b));
            let e = ui.interact(area, ui.scope_id().with(("edge", x, y)), Sense::drag());
            if e.drag_started() {
                self.small = None;
                self.pull = Some(Pull {
                    way: (x, y),
                    from: win::cursor(),
                    was: self.at(),
                });
            }
            if e.hovered() || e.dragged() {
                ui.ctx().set_cursor_icon(match (x, y) {
                    (0, _) => CursorIcon::ResizeVertical,
                    (_, 0) => CursorIcon::ResizeHorizontal,
                    _ if x == y => CursorIcon::ResizeNwSe,
                    _ => CursorIcon::ResizeNeSw,
                });
            }
        }
        let Some(p) = self.pull else { return };
        if !ui.input(|i| i.pointer.primary_down()) {
            self.pull = None;
            return;
        }
        let z = ui.ctx().pixels_per_point();
        let to = p.to(win::cursor(), ((LEAST.x * z) as i32, (LEAST.y * z) as i32));
        if to != self.at() {
            win::reshape(crate::handle(&self.window), to);
        }
    }
    /// The slider in the lower right corner, the wheel with Ctrl and without, and the middle button.
    fn closer(&mut self, ui: &mut Ui, room: Rect, look: &Look) {
        let (whole, dots) = (self.whole().size(), ui.ctx().pixels_per_point());
        let mid = room.bottom() + FOOT / 2.0;
        let word = Rect::from_center_size(pos2(room.right() - 22.0, mid), vec2(48.0, 24.0));
        let line = Rect::from_min_max(pos2(word.left() - 10.0 - SLIDER, mid), pos2(word.left() - 10.0, mid));
        let most = View::most(whole, room, dots);
        let bar = line.expand2(vec2(8.0, 11.0));
        let r = ui.interact(bar, ui.scope_id().with("zoom"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Zoom"));
        let mut v = self.view;
        if let Some(p) = r.interact_pointer_pos().filter(|_| r.is_pointer_button_down_on()) {
            // Every step along it is as much closer as the one before.
            v.zoom = most.powf(((p.x - line.left()) / line.width()).clamp(0.0, 1.0));
        }
        let (by, wheel, at, middle) = ui.input(|i| {
            let p = &i.pointer;
            let moved = if p.middle_down() { p.delta() } else { Vec2::ZERO };
            (i.zoom_delta(), i.smooth_scroll_delta(), p.hover_pos(), moved)
        });
        let k = View::least(whole, room, dots) * v.zoom;
        v.middle -= (wheel + middle) / k;
        v = v.kept(whole, room, dots);
        if by != 1.0 {
            v = v.closer(by, at.unwrap_or(room.center()), whole, room, dots);
        }
        if look.word_only(ui, word, &percent(v, whole, room, dots)) {
            v = View::ALL.kept(whole, room, dots);
        }
        if v != self.view {
            self.view = v;
            ui.ctx().request_repaint();
        }
        let far = if most > 1.0 { v.zoom.ln() / most.ln() } else { 0.0 };
        let knob = pos2(line.left() + line.width() * far, mid);
        let p = ui.painter();
        p.line_segment(
            [line.left_center(), line.right_center()],
            Stroke::new(3.0, look.over(40)),
        );
        let accent = crate::accent::on(look.dark);
        p.line_segment([line.left_center(), knob], Stroke::new(3.0, accent));
        let size = if r.hovered() || r.dragged() { 7.5 } else { 6.5 };
        p.circle(knob, size, Color32::WHITE, Stroke::new(1.0, look.faint));
    }
    fn keys(&mut self, ui: &Ui) {
        let events = ui.input(|i| i.events.clone());
        for e in events {
            match e {
                Event::Text(t) if self.typing => self.write(&t),
                Event::Paste(t) if self.typing => self.write(&t),
                Event::Copy if !self.typing => self.copy_now(),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers: m,
                    ..
                } => match key {
                    Key::Z if m.command && m.shift => self.redo(),
                    Key::Z if m.command => self.undo(),
                    Key::Y if m.command => self.redo(),
                    Key::Num0 if m.command => self.view = View::ALL,
                    Key::S if m.command => self.finish(End::Done { save: true }),
                    Key::Backspace if self.typing => {
                        if let Some(What::Text(_, t)) = self.now.as_mut().map(|n| &mut n.what) {
                            t.pop();
                        }
                    }
                    Key::Enter if self.typing => self.write("\n"),
                    Key::Escape if self.typing => self.settle(),
                    Key::Enter => self.finish(End::Done { save: false }),
                    Key::Escape => self.end = Some(End::Cancel),
                    _ => {}
                },
                _ => {}
            }
        }
    }
    fn write(&mut self, more: &str) {
        if let Some(What::Text(_, t)) = self.now.as_mut().map(|n| &mut n.what) {
            t.push_str(more);
        }
    }

    fn bar(&mut self, ui: &mut Ui, bar: Rect, look: &Look, saves: bool) {
        let mid = bar.center().y;
        let mut x = bar.left() + 14.0;
        let mut next = |w: f32, gap: f32| {
            let r = Rect::from_min_size(pos2(x, mid - 16.0), vec2(w, 32.0));
            x += w + gap;
            r
        };
        if look.word(ui, next(76.0, 16.0), "Cancel", false) {
            self.end = Some(End::Cancel);
        }
        for (tool, name) in TOOLS {
            let r = next(36.0, 4.0);
            if look.button(ui, r, name, self.tool == tool, true) {
                self.settle();
                self.tool = tool;
            }
            symbol(ui.painter(), tool, r.center(), look.ink);
        }
        next(0.0, 12.0);
        let accent = crate::accent::on(look.dark);
        for (i, (r, g, b)) in COLORS.into_iter().enumerate() {
            let (at, name) = (next(22.0, 2.0), ["Red", "Yellow", "Green", "Blue", "White", "Black"][i]);
            if look.button(ui, at, name, false, true) {
                self.color = i;
                self.recolor();
            }
            let p = ui.painter();
            p.circle(
                at.center(),
                7.5,
                Color32::from_rgb(r, g, b),
                Stroke::new(1.0, look.faint),
            );
            if self.color == i {
                p.circle_stroke(at.center(), 10.0, Stroke::new(1.5, accent));
            }
        }
        next(0.0, 12.0);
        for i in 0..SIZES.len() {
            let r = next(28.0, 2.0);
            if look.button(ui, r, ["Thin", "Medium", "Thick"][i], self.size == i, true) {
                self.size = i;
                self.recolor();
            }
            ui.painter().circle_filled(r.center(), 2.5 + 2.0 * i as f32, look.ink);
        }
        next(0.0, 12.0);
        let (back, on) = (!self.past.is_empty() || self.now.is_some(), !self.future.is_empty());
        for (glyph, name, can) in [("\u{E7A7}", "Undo", back), ("\u{E7A6}", "Redo", on)] {
            let r = next(32.0, 2.0);
            if look.button(ui, r, name, false, can) {
                if name == "Undo" { self.undo() } else { self.redo() }
            }
            let ink = if can { look.ink } else { look.faint };
            ui.painter()
                .text(r.center(), Align2::CENTER_CENTER, glyph, gpu::icons(15.0), ink);
        }
        // From the right.
        let done = Rect::from_min_size(pos2(bar.right() - 14.0 - 76.0, mid - 16.0), vec2(76.0, 32.0));
        if look.word(ui, done, "Done", true) {
            self.finish(End::Done { save: false });
        }
        // It says for a moment that it has.
        let said = Duration::from_millis(1500);
        let left = self.copied.and_then(|t| said.checked_sub(t.elapsed()));
        if let Some(left) = left {
            ui.ctx().request_repaint_after(left);
        }
        let word = if left.is_some() { "Copied" } else { "Copy" };
        if look.word(ui, done.translate(vec2(-84.0, 0.0)), word, false) {
            self.copy_now();
            ui.ctx().request_repaint();
        }
        if !saves && look.word(ui, done.translate(vec2(-168.0, 0.0)), "Save", false) {
            self.finish(End::Done { save: true });
        }
    }
    /// Text that is being typed takes on what is chosen meanwhile.
    fn recolor(&mut self) {
        let (color, size) = self.ink();
        if let Some(n) = &mut self.now {
            (n.color, n.size) = (color, size);
        }
    }
    fn ink(&self) -> (Color32, f32) {
        let (r, g, b) = COLORS[self.color];
        (Color32::from_rgb(r, g, b), SIZES[self.size] * self.z)
    }

    fn canvas(&mut self, ui: &mut Ui, room: Rect, look: &Look) {
        let (whole, dots) = (self.whole(), ui.ctx().pixels_per_point());
        let k = View::least(whole.size(), room, dots) * self.view.zoom;
        self.close = k * dots;
        let snap = |v: f32| (v * dots).round() / dots;
        let size = (whole.size() * k).max(Vec2::splat(1.0 / dots));
        let from = room.center() - self.view.middle.to_vec2() * k;
        let at = Rect::from_min_size(pos2(snap(from.x), snap(from.y)), vec2(snap(size.x), snap(size.y)));
        let to = |p: Pos2| at.min + p.to_vec2() * k;
        let back = |p: Pos2| ((p - at.min) / k).to_pos2();

        // The edges of the window are held for its size, not drawn from.
        let shows = Rect::from_min_max(
            room.min - Vec2::splat(AROUND),
            pos2(room.right() + AROUND, room.bottom()),
        );
        let area = shows.shrink2(vec2(EDGE, 0.0));
        let r = ui.interact(area, ui.scope_id().with("canvas"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "Screenshot"));
        if r.contains_pointer() {
            ui.ctx().set_cursor_icon(match self.tool {
                Tool::Text => egui::CursorIcon::Text,
                _ => egui::CursorIcon::Crosshair,
            });
        }
        let mouse = ui.input(|i| {
            let p = &i.pointer;
            (
                p.interact_pos(),
                p.primary_pressed(),
                p.primary_down(),
                p.primary_released(),
            )
        });
        if let (Some(p), pressed, down, up) = mouse {
            let on_it = r.contains_pointer() && area.contains(p);
            let p = back(p);
            if pressed && on_it {
                self.press(p, 9.0 / k);
            } else if down {
                self.moved(p);
            }
            if up {
                self.let_go();
            }
        }

        let p = ui.painter().with_clip_rect(shows);
        self.picture(&p, at, dots, look);
        let inside = p.with_clip_rect(at);
        for m in &self.work.marks {
            m.paint(&inside, to, k);
        }
        if let Some(n) = &self.now {
            if let What::Blur(r) = n.what {
                let r = Rect::from_min_max(to(r.min), to(r.max));
                inside.rect_filled(r, 0.0, Color32::from_gray(128).gamma_multiply(0.55));
            }
            n.paint(&inside, to, k);
            // It blinks, like everywhere.
            let (now, half) = (ui.input(|i| i.time), 0.53);
            if self.typing {
                if ((now / half) as u64).is_multiple_of(2)
                    && let Some(line) = n.caret(&inside, to, k)
                {
                    inside.line_segment(line, Stroke::new(1.5, n.color));
                }
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(half - now % half));
            }
        }
        if let Some(c) = self.work.crop.or((self.tool == Tool::Crop).then_some(whole)) {
            let c = Rect::from_min_max(to(c.min), to(c.max));
            frame(&p, at, c, self.tool == Tool::Crop);
        }
    }
    /// The picture itself, made exactly as large as it is on the screen, but never larger than it is.
    fn picture(&mut self, p: &Painter, at: Rect, dots: f32, look: &Look) {
        let size = [at.width(), at.height()].map(|v| (v * dots).round().max(1.0) as usize);
        let blurs: Vec<Mark> = self
            .work
            .marks
            .iter()
            .filter(|m| matches!(m.what, What::Blur(_)))
            .cloned()
            .collect();
        let own = self.picture.size();
        let large = size[0] > own.0 as usize;
        let size = if large { [own.0 as usize, own.1 as usize] } else { size };
        // Little larger, its pixels would be of different sizes; from twice on one is to see them.
        let soft = large && at.width() * dots < 2.0 * own.0 as f32;
        let of = (size, soft, blurs);
        if self.shown.as_ref().is_none_or(|s| s.1 != of) {
            let made = marks::blurred(&self.picture, &of.2);
            let img = scaled(made, size);
            let how = if soft {
                egui::TextureOptions::LINEAR
            } else {
                egui::TextureOptions::NEAREST
            };
            let tex = p.ctx().load_texture("screenshot", img, how);
            self.shown = Some((tex, of));
        }
        let Some((tex, _)) = &self.shown else { return };
        let (w, h) = self.picture.size();
        if self
            .picture
            .px
            .iter()
            .skip(3)
            .step_by((w * h / 997).max(1) as usize * 4)
            .any(|a| *a < 255)
        {
            squares(p, at, look);
        }
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.image(tex.id(), at, uv, Color32::WHITE);
        p.rect_stroke(at, 0.0, Stroke::new(1.0, look.line), StrokeKind::Outside);
    }

    /// `near` is how close to an edge counts as on it.
    fn press(&mut self, p: Pos2, near: f32) {
        let whole = self.whole();
        let (color, size) = self.ink();
        let typed = self.typing && self.now.as_ref().is_some_and(|n| !n.is_nothing());
        self.settle();
        let p = p.clamp(whole.min, whole.max);
        self.start = p;
        let one = Rect::from_min_max(p, p);
        let what = match self.tool {
            Tool::Crop => return self.grab(p, near),
            Tool::Pen => What::Pen(vec![p]),
            Tool::Arrow => What::Arrow(p, p),
            Tool::Box => What::Box(one),
            Tool::Blur => What::Blur(one),
            // The click that ends one text doesn't begin another.
            Tool::Text if typed => return,
            Tool::Text => {
                self.typing = true;
                What::Text(p - vec2(0.0, size * 2.7), String::new())
            }
        };
        self.now = Some(Mark { what, color, size });
    }
    fn grab(&mut self, p: Pos2, near: f32) {
        let whole = self.whole();
        let now = self.work.crop.unwrap_or(whole);
        self.remember();
        let on = |a: f32, b: f32| (a - b).abs() <= near;
        let (across, down) = (
            p.x >= now.left() - near && p.x <= now.right() + near,
            p.y >= now.top() - near && p.y <= now.bottom() + near,
        );
        let mut g = Grip {
            left: down && on(p.x, now.left()),
            top: across && on(p.y, now.top()),
            right: down && on(p.x, now.right()),
            bottom: across && on(p.y, now.bottom()),
            last: p,
        };
        let edge = g.left || g.top || g.right || g.bottom;
        if !edge && (now == whole || !now.contains(p)) {
            // A new one begins here.
            self.work.crop = Some(Rect::from_min_max(p, p));
            (g.right, g.bottom) = (true, true);
        }
        self.grip = Some(g);
    }
    fn moved(&mut self, p: Pos2) {
        let whole = self.whole();
        let p = p.clamp(whole.min, whole.max);
        if let Some(g) = &mut self.grip {
            let by = p - g.last;
            g.last = p;
            let mut c = self.work.crop.unwrap_or(whole);
            if !(g.left || g.top || g.right || g.bottom) {
                // All of it, and it stays inside.
                let low = whole.min - c.min;
                let high = whole.max - c.max;
                c = c.translate(by.clamp(low, high));
            }
            for (edge, at, held) in [
                (&mut c.min.x, p.x, g.left),
                (&mut c.max.x, p.x, g.right && !g.left),
                (&mut c.min.y, p.y, g.top),
                (&mut c.max.y, p.y, g.bottom && !g.top),
            ] {
                if held {
                    *edge = at;
                }
            }
            // Pulled over the other edge it goes on from there.
            if c.min.x > c.max.x {
                std::mem::swap(&mut c.min.x, &mut c.max.x);
                std::mem::swap(&mut g.left, &mut g.right);
            }
            if c.min.y > c.max.y {
                std::mem::swap(&mut c.min.y, &mut c.max.y);
                std::mem::swap(&mut g.top, &mut g.bottom);
            }
            self.work.crop = Some(c);
            return;
        }
        match self.now.as_mut().map(|n| &mut n.what) {
            Some(What::Pen(v)) if v.last().is_none_or(|l| l.distance(p) >= 1.0) => v.push(p),
            Some(What::Arrow(_, b)) => *b = p,
            Some(What::Box(r) | What::Blur(r)) => *r = Rect::from_two_pos(self.start, p),
            _ => {}
        }
    }
    fn let_go(&mut self) {
        if self.grip.take().is_some() {
            let (whole, c) = (self.whole(), self.work.crop);
            let small = c.is_some_and(|c| c.width() < 4.0 || c.height() < 4.0);
            if small || c.is_none() || c == Some(whole) {
                // Only a click, or all of it: then nothing is cut off.
                let before = self.past.last().and_then(|w| w.crop);
                self.work.crop = before.filter(|_| small);
            }
            if self.past.last() == Some(&self.work) {
                self.past.pop();
            }
        }
        if !self.typing {
            self.settle();
        }
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Editor {
    /// Draws with a tool along these points of the picture, or clicks there and types.
    pub fn draw_with(&mut self, tool: Tool, along: &[Pos2], text: &str) {
        self.tool = tool;
        self.press(along[0], 9.0);
        along[1..].iter().for_each(|p| self.moved(*p));
        self.let_go();
        if !text.is_empty() {
            self.write(text);
            self.settle();
        }
        self.next = Instant::now();
    }
    pub fn back(&mut self) {
        self.undo();
        self.next = Instant::now();
    }
    pub fn forth(&mut self) {
        self.redo();
        self.next = Instant::now();
    }
    /// Pixels of the screen for one of the picture.
    pub fn shows_at(&self) -> f32 {
        self.close
    }
    pub fn has_copied(&self) -> bool {
        self.copied.is_some() && !self.copy
    }
    pub fn count(&self) -> (usize, Option<Rect>) {
        (self.work.marks.len(), self.work.crop)
    }
}

/// The colours of the window.
struct Look {
    dark: bool,
    ground: Color32,
    ink: Color32,
    faint: Color32,
    line: Color32,
}
impl Look {
    fn new(dark: bool) -> Self {
        let g = |d: u8, l: u8| Color32::from_gray(if dark { d } else { l });
        Self {
            dark,
            ground: g(32, 243),
            ink: g(255, 26),
            faint: g(110, 165),
            line: g(60, 205),
        }
    }
    fn over(&self, a: u8) -> Color32 {
        if self.dark {
            Color32::from_white_alpha(a)
        } else {
            Color32::from_black_alpha(a)
        }
    }
    fn button(&self, ui: &mut Ui, r: Rect, name: &str, on: bool, can: bool) -> bool {
        let sense = if can { Sense::click() } else { Sense::hover() };
        let resp = ui.interact(r, ui.scope_id().with(name), sense).on_hover_text(name);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, can, on, name));
        let round = CornerRadius::same(7);
        if on {
            ui.painter().rect_filled(r, round, self.over(34));
        } else if can && (resp.hovered() || resp.has_focus()) {
            ui.painter().rect_filled(r, round, self.over(16));
        }
        resp.clicked()
    }
    /// Small words that can be clicked, without a button around them.
    fn word_only(&self, ui: &mut Ui, r: Rect, name: &str) -> bool {
        let resp = ui.interact(r, ui.scope_id().with("all"), Sense::click());
        let resp = resp.on_hover_text("Show all of it");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, 6.0, self.over(16));
        }
        let at = r.center();
        ui.painter()
            .text(at, Align2::CENTER_CENTER, name, gpu::font(12.0), self.ink);
        resp.clicked()
    }
    /// A button that says what it does; the main one is in the accent colour.
    fn word(&self, ui: &mut Ui, r: Rect, name: &str, main: bool) -> bool {
        let fill = if main { crate::accent::deep() } else { self.over(18) };
        ui.painter().rect_filled(r, 7.0, fill);
        let ink = if main { Color32::WHITE } else { self.ink };
        let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, 7.0, self.over(16));
        }
        ui.painter()
            .text(r.center(), Align2::CENTER_CENTER, name, gpu::font(14.0), ink);
        resp.clicked()
    }
}
/// The little picture on the button of a tool.
fn symbol(p: &Painter, t: Tool, c: Pos2, ink: Color32) {
    let line = Stroke::new(1.6, ink);
    let glyph = |g: &str| {
        p.text(c, Align2::CENTER_CENTER, g, gpu::icons(16.0), ink);
    };
    match t {
        Tool::Crop => glyph("\u{E7A8}"),
        Tool::Pen => glyph("\u{E70F}"),
        Tool::Arrow => {
            let (a, b) = (c + vec2(-6.0, 6.0), c + vec2(6.0, -6.0));
            p.line_segment([a, b], line);
            p.add(Shape::line(vec![b + vec2(-7.5, 0.0), b, b + vec2(0.0, 7.5)], line));
        }
        Tool::Box => {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(15.0, 12.0)),
                2.0,
                line,
                StrokeKind::Middle,
            );
        }
        Tool::Text => {
            p.text(c, Align2::CENTER_CENTER, "T", gpu::bold(17.0), ink);
        }
        Tool::Blur => {
            for n in 0..9 {
                let at = c + vec2((n % 3) as f32 - 1.0, (n / 3) as f32 - 1.0) * 5.0;
                let strong = if n % 2 == 0 { 1.0 } else { 0.45 };
                p.rect_filled(
                    Rect::from_center_size(at, vec2(4.6, 4.6)),
                    0.0,
                    ink.gamma_multiply(strong),
                );
            }
        }
    }
}
/// Darkens what is cut off; `held` also shows where it can be pulled.
fn frame(p: &Painter, all: Rect, c: Rect, held: bool) {
    let dark = Color32::from_black_alpha(if held { 140 } else { 190 });
    for r in [
        Rect::from_min_max(all.min, pos2(all.right(), c.top())),
        Rect::from_min_max(pos2(all.left(), c.bottom()), all.max),
        Rect::from_min_max(pos2(all.left(), c.top()), c.left_bottom()),
        Rect::from_min_max(c.right_top(), pos2(all.right(), c.bottom())),
    ] {
        p.rect_filled(r, 0.0, dark);
    }
    if !held {
        return;
    }
    p.rect_stroke(c, 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Outside);
    let (m, white) = (c.center(), Stroke::new(3.0, Color32::WHITE));
    let far = |v: f32| (v / 3.0).min(16.0);
    let (x, y) = (vec2(far(c.width()), 0.0), vec2(0.0, far(c.height())));
    for (at, to) in [
        (c.left_top(), [x, y]),
        (c.right_top(), [-x, y]),
        (c.left_bottom(), [x, -y]),
        (c.right_bottom(), [-x, -y]),
    ] {
        p.add(Shape::line(vec![at + to[0], at, at + to[1]], white));
    }
    for (at, d) in [
        (pos2(m.x, c.top()), x),
        (pos2(m.x, c.bottom()), x),
        (pos2(c.left(), m.y), y),
        (pos2(c.right(), m.y), y),
    ] {
        p.line_segment([at - d / 2.0, at + d / 2.0], white);
    }
}
/// What is see-through lies on small squares.
fn squares(p: &Painter, r: Rect, look: &Look) {
    const SIDE: f32 = 8.0;
    p.rect_filled(r, 0.0, look.over(10));
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let (cols, rows) = ((r.width() / SIDE).ceil() as i32, (r.height() / SIDE).ceil() as i32);
    for n in (0..cols * rows).filter(|n| (n % cols + n / cols) % 2 == 0) {
        let at = r.min + vec2((n % cols) as f32, (n / cols) as f32) * SIDE;
        p.rect_filled(Rect::from_min_size(at, Vec2::splat(SIDE)), 0.0, look.over(14));
    }
}
/// How large it is next to its own size.
fn percent(v: View, whole: Vec2, room: Rect, dots: f32) -> String {
    format!("{:.0}%", View::least(whole, room, dots) * v.zoom * dots * 100.0)
}
/// The picture at this size, for the screen.
pub fn scaled(p: Picture, size: [usize; 2]) -> egui::ColorImage {
    let (w, h) = p.size();
    let mut px = p.px;
    for c in px.chunks_exact_mut(4) {
        c.swap(0, 2);
        // Multiplied first, or the colour of what can't be seen would come into what can.
        let a = c[3] as u32;
        (0..3).for_each(|i| c[i] = (c[i] as u32 * a / 255) as u8);
    }
    let mut img = image::RgbaImage::from_raw(w, h, px).expect("a picture");
    let to = size.map(|v| v as u32);
    if [w, h] != to {
        img = image::imageops::resize(&img, to[0], to[1], image::imageops::FilterType::Triangle);
    }
    egui::ColorImage::from_rgba_premultiplied(size, &img)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zooming_in_keeps_what_is_under_the_pointer_and_no_edge_comes_loose() {
        let (whole, room) = (
            vec2(2000.0, 1000.0),
            Rect::from_min_size(pos2(20.0, 76.0), vec2(1000.0, 500.0)),
        );
        for dots in [1.0, 1.5] {
            let all = View::ALL.kept(whole, room, dots);
            assert_eq!((all.zoom, all.middle), (1.0, pos2(1000.0, 500.0)));
            let under = |v: View, p: Pos2| v.middle + (p - room.center()) / (View::least(whole, room, dots) * v.zoom);
            let p = pos2(400.0, 300.0);
            let near = all.closer(3.0, p, whole, room, dots);
            assert!((under(all, p) - under(near, p)).length() < 0.01 && near.zoom == 3.0);
            // As far to a side as one likes, the picture still fills the room.
            let far = View {
                middle: pos2(-900.0, 9000.0),
                ..near
            };
            let far = far.kept(whole, room, dots);
            assert!(under(far, room.min).x.abs() < 0.01 && (under(far, room.max).y - 1000.0).abs() < 0.01);
            // And back out all of it is in the middle again.
            assert_eq!(far.closer(0.01, p, whole, room, dots), all);
            let most = all.closer(999.0, p, whole, room, dots);
            assert_eq!(percent(most, whole, room, dots), "800%");
        }
        // A small one is never made larger by itself.
        assert_eq!(percent(View::ALL, vec2(50.0, 50.0), room, 1.0), "100%");
    }
    #[test]
    fn an_edge_moves_alone_and_stops_where_the_tools_need_the_room() {
        let of = |way| Pull {
            way,
            from: (0, 0),
            was: (100, 50, 1000, 600),
        };
        let least = (900, 420);
        assert_eq!(of((1, 1)).to((40, -30), least), (100, 50, 1040, 570));
        assert_eq!(of((-1, 0)).to((-40, 99), least), (60, 50, 1040, 600));
        assert_eq!(
            of((-1, -1)).to((500, 500), least),
            (200, 230, 900, 420),
            "the other corner moved"
        );
        assert_eq!(of((1, 0)).to((-500, 0), least), (100, 50, 900, 600));
        // On a small monitor it is less already. It doesn't jump.
        assert_eq!(of((1, 0)).to((-5, 0), (1200, 420)), (100, 50, 1000, 600));
    }
}
