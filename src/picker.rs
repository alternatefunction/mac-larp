// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Two panels, of which one is open at a time: emoji (Win + .), and what was copied lately (Win + V). They never take
//! the keyboard: the program one types in keeps it, so what is chosen goes right where the cursor is, one after the other if need
//! be.
use crate::clips::{self, Clip};
use crate::dock::Shared;
use crate::emoji::{self, GROUPS, Pen};
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::keys::Switch;
use crate::switch::beside;
use crate::win;
use egui::{Align2, Color32, Rect, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

const EMOJI: Vec2 = vec2(320.0, 444.0);
const CLIPS: Vec2 = vec2(EMOJI.x, 420.0);
const SIDE: f32 = 14.0;
/// The line at the top: what is typed, or the title and what clears the list. The list begins below it.
const FIELD: f32 = 32.0;
const HEAD: f32 = SIDE + FIELD + GAP;
/// Below the emoji: their groups.
const STRIP: f32 = 46.0;
/// The room of one emoji, how large it is in there, and how many are in a row.
const CELL: Vec2 = vec2((EMOJI.x - 2.0 * SIDE) / ROW as f32, 44.0);
const SIGN: f32 = 36.0;
const ROW: usize = 6;
/// One outline in the strip.
const MARK: f32 = 24.0;
const CLIP: f32 = 56.0;
const GAP: f32 = 6.0;
/// The headings of what is pinned and of the rest.
const HEADINGS: [&str; 2] = ["Pinned", "History"];
const TITLE: f32 = 28.0;
/// Between two groups of emoji.
const APART: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Emoji,
    Clips,
}
/// What the panel wants done.
#[derive(PartialEq, Debug)]
pub enum Ask {
    /// This text goes to the program in front.
    Type(String),
    /// What was copied, by its number, goes there.
    Paste(u64),
}

/// One thing to choose, and where it is in the list.
struct Cell {
    rect: Rect,
    /// The emoji, with its color of skin.
    emoji: Option<&'static str>,
}

pub struct Picker {
    pub float: Float,
    pub kind: Kind,
    typed: String,
    cells: Vec<Cell>,
    /// Where each group of emoji or part of the clipboard begins, and which one it is.
    parts: Vec<(f32, usize)>,
    tall: f32,
    scroll: f32,
    pick: usize,
    /// The panel shows which one that is only once there is a reason to.
    pointer: (i32, i32),
    clips: Vec<Clip>,
    /// Pictures of what was copied, by its id.
    art: HashMap<u64, TextureHandle>,
    pen: Option<Pen>,
    signs: HashMap<&'static str, TextureHandle>,
    /// The outlines in the strip.
    marks: Vec<TextureHandle>,
    /// More emoji than there was time for are in view.
    behind: bool,
}

/// Where emoji go: so many, from there down.
fn grid(n: usize, top: f32) -> Vec<Rect> {
    let place = |i: usize| {
        let at = vec2((i % ROW) as f32, (i / ROW) as f32) * CELL;
        Rect::from_min_size(pos2(0.0, top) + at, CELL)
    };
    (0..n).map(place).collect()
}

/// Where a panel of this size goes: right below the pointer or above it, or else beside it, and always all of it in
/// `room`. It stays `gap` away from the pointer and `edge` from the edges.
fn near(at: (i32, i32), (w, h): (i32, i32), room: (i32, i32, i32, i32), (gap, edge): (i32, i32)) -> (i32, i32) {
    let room = (room.0 + edge, room.1 + edge, room.2 - edge, room.3 - edge);
    let within = |v: i32, from: i32, to: i32| v.min(to).max(from);
    let x = within(at.0 - w / 4, room.0, room.2 - w);
    if at.1 + gap + h <= room.3 {
        return (x, (at.1 + gap).max(room.1));
    }
    if at.1 - gap - h >= room.1 {
        return (x, (at.1 - gap).min(room.3) - h);
    }
    // On a low screen there is room for it neither below nor above.
    let x = if at.0 + gap + w <= room.2 {
        at.0 + gap
    } else {
        at.0 - gap - w
    };
    (within(x, room.0, room.2 - w), within(at.1 - h / 2, room.1, room.3 - h))
}

impl Picker {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        let mut float = Float::new(gpu, window, hwnd);
        float.pace = 4.0;
        Self {
            float,
            kind: Kind::Emoji,
            typed: String::new(),
            cells: vec![],
            parts: vec![],
            marks: vec![],
            tall: 0.0,
            scroll: 0.0,
            pick: 0,
            pointer: (0, 0),
            clips: vec![],
            art: HashMap::new(),
            pen: None,
            signs: HashMap::new(),
            behind: false,
        }
    }
    /// Opens it at the pointer, makes way for the other one, or closes it.
    pub fn toggle(&mut self, gpu: &Gpu, sh: &Shared, kind: Kind) {
        if self.float.open && self.kind == kind {
            return self.close();
        }
        let size = if kind == Kind::Emoji { EMOJI } else { CLIPS };
        let at = win::cursor();
        let spot = win::spot_of((at.0, at.1, at.0, at.1));
        let s = spot.scale;
        let px = |v: f32| (v * s).round() as i32;
        let (x, y) = near(
            at,
            (px(size.x), px(size.y)),
            win::free_part(spot.rect),
            (px(14.0), px(6.0)),
        );
        self.float.scale = s;
        self.float.show(gpu, sh, (x, y), size, size);
        self.pointer = win::cursor();
        self.begin(sh, kind);
        self.draw(gpu);
        self.float.appear();
        win::stay_on_top(self.float.hwnd);
    }
    fn begin(&mut self, sh: &Shared, kind: Kind) {
        self.kind = kind;
        self.typed.clear();
        if kind == Kind::Clips {
            self.clips = clips::all();
        }
        self.lay(sh);
    }
    pub fn close(&mut self) {
        self.float.fade_out();
    }
    /// Something was copied, pinned or forgotten: the list is made anew, and what was chosen stays so.
    pub fn copied(&mut self, sh: &Shared) {
        if !self.float.open || self.kind != Kind::Clips {
            return;
        }
        let was = self.clips.get(self.pick).map(|c| c.id);
        self.clips = clips::all();
        let now = self.clips.iter().position(|c| Some(c.id) == was);
        self.pick = now.unwrap_or(self.pick);
        self.lay_out(sh);
    }
    fn lay(&mut self, sh: &Shared) {
        (self.pick, self.scroll, self.tall) = (0, 0.0, 0.0);
        self.lay_out(sh);
    }
    /// Puts everything in its place.
    fn lay_out(&mut self, sh: &Shared) {
        let cfg = &sh.cfg.emoji;
        self.cells.clear();
        self.parts.clear();
        let mut y = 0.0;
        if self.kind == Kind::Clips {
            for (i, c) in self.clips.iter().enumerate() {
                // The pinned ones come first, and each part has its heading.
                if i == 0 || self.clips[i - 1].pinned != c.pinned {
                    self.parts.push((y, usize::from(!c.pinned)));
                    y += TITLE;
                }
                let rect = Rect::from_min_size(pos2(0.0, y), vec2(CLIPS.x - 2.0 * SIDE, CLIP));
                self.cells.push(Cell { rect, emoji: None });
                y += CLIP + GAP;
            }
        } else {
            let mut add = |part: Option<usize>, all: Vec<&'static str>| {
                if all.is_empty() {
                    return;
                }
                self.parts.extend(part.map(|p| (y, p)));
                let places = grid(all.len(), y);
                y = places.last().map_or(y, |r| r.bottom()) + APART;
                let cells = places.into_iter().zip(all);
                self.cells.extend(cells.map(|(rect, e)| Cell { rect, emoji: Some(e) }));
            };
            let of = |e: &'static emojis::Emoji| emoji::toned(e, cfg.tone);
            if self.typed.trim().is_empty() {
                for (i, (group, _)) in GROUPS.iter().enumerate() {
                    let mine = emoji::all().iter().filter(|e| e.group() == *group);
                    add(Some(i), mine.map(|e| of(e)).collect());
                }
            } else {
                add(None, emoji::find(&self.typed).into_iter().map(of).collect());
            }
            y = (y - APART + GAP).max(0.0);
        }
        self.tall = y;
        self.pick = self.pick.min(self.cells.len().saturating_sub(1));
        self.scroll = self.scroll.clamp(0.0, self.furthest());
        self.float.dirty = true;
    }
    /// The part of the pane the list is in.
    fn list(&self) -> Rect {
        let p = self.float.pane();
        let below = if self.kind == Kind::Emoji { STRIP } else { SIDE };
        Rect::from_min_max(
            pos2(p.left() + SIDE, p.top() + HEAD),
            pos2(p.right() - SIDE, p.bottom() - below),
        )
    }
    fn furthest(&self) -> f32 {
        (self.tall - self.list().height()).max(0.0)
    }
    /// The strip at the bottom: where each group is in it, and its number.
    fn strip(&self) -> Vec<(Rect, usize)> {
        if self.kind != Kind::Emoji {
            return vec![];
        }
        let p = self.float.pane();
        let wide = (p.width() - 2.0 * 10.0) / GROUPS.len() as f32;
        let place = |n: usize| {
            let x = p.left() + 10.0 + n as f32 * wide;
            Rect::from_min_size(pos2(x, p.bottom() - STRIP), vec2(wide, STRIP))
        };
        (0..GROUPS.len()).map(|n| (place(n), n)).collect()
    }
    /// The group one is looking at.
    fn part(&self) -> Option<usize> {
        // The last ones never get to the top.
        let end = self.scroll > 0.0 && self.scroll >= self.furthest() - 1.0;
        let seen = |p: &&(f32, usize)| end || p.0 <= self.scroll + CELL.y / 2.0;
        self.parts.iter().rfind(seen).map(|p| p.1)
    }
    fn go_to(&mut self, sh: &Shared, part: usize) {
        self.typed.clear();
        self.lay(sh);
        let Some(y) = self.parts.iter().find(|p| p.1 == part).map(|p| p.0) else {
            return;
        };
        self.scroll = y.min(self.furthest());
        self.pick = self.cells.iter().position(|c| c.rect.top() >= y).unwrap_or(0);
    }
    /// What clears the list, at the top right.
    fn clears(&self) -> Option<Rect> {
        let p = self.float.pane();
        let at = pos2(p.right() - SIDE - 80.0, p.top() + SIDE + 1.0);
        self.clips
            .iter()
            .any(|c| !c.pinned)
            .then(|| Rect::from_min_size(at, vec2(80.0, FIELD - 2.0)))
    }
    /// The middle of the two round buttons of one: what pins it, and what forgets it.
    fn buttons(row: Rect) -> [egui::Pos2; 2] {
        [18.0, 43.0].map(|x| pos2(row.right() - x, row.center().y))
    }
    pub fn key(&mut self, sh: &Shared, what: Switch) -> Option<Ask> {
        if !self.float.open {
            return None;
        }
        let n = self.cells.len();
        match what {
            Switch::Cancel => self.close(),
            Switch::Go => return self.choose(),
            Switch::Close => self.forget(sh),
            Switch::Type(c) => self.write(sh, c),
            _ if n == 0 => {}
            Switch::Step(by) => self.pick = (self.pick as isize + by).clamp(0, n as isize - 1) as usize,
            Switch::Row(by) => {
                let all: Vec<Rect> = self.cells.iter().map(|c| c.rect).collect();
                self.pick = beside(&all, self.pick, by);
            }
        }
        self.reveal();
        self.float.dirty = true;
        None
    }
    fn write(&mut self, sh: &Shared, c: char) {
        if self.kind == Kind::Clips {
            return if c == '\t' {
                self.pin(sh)
            };
        }
        if c == '\u{8}' {
            self.typed.pop();
        } else if self.typed.len() < 40 && !(c == ' ' && self.typed.is_empty()) {
            self.typed.push(c);
        }
        self.lay(sh);
    }
    /// Scrolls just far enough to show what is chosen.
    fn reveal(&mut self) {
        let Some(r) = self.cells.get(self.pick).map(|c| c.rect) else {
            return;
        };
        let high = self.list().height();
        self.scroll = self
            .scroll
            .clamp((r.bottom() - high).max(0.0), r.top().max(0.0).max(r.bottom() - high))
            .min(self.furthest());
    }
    fn choose(&mut self) -> Option<Ask> {
        if self.kind == Kind::Clips {
            return Some(Ask::Paste(self.clips.get(self.pick)?.id));
        }
        let what = self.cells.get(self.pick)?.emoji?;
        Some(Ask::Type(what.into()))
    }
    fn forget(&mut self, sh: &Shared) {
        if let Some(c) = self.clips.get(self.pick).filter(|_| self.kind == Kind::Clips) {
            clips::forget(c.id);
            self.copied(sh);
        }
    }
    fn pin(&mut self, sh: &Shared) {
        if let Some(c) = self.clips.get(self.pick) {
            clips::pin(c.id);
            self.copied(sh);
        }
    }
    /// The one at this point of the pane.
    fn hit(&self, at: egui::Pos2) -> Option<usize> {
        let list = self.list();
        let p = (at - list.min + vec2(0.0, self.scroll)).to_pos2();
        list.contains(at)
            .then(|| self.cells.iter().position(|c| c.rect.contains(p)))
            .flatten()
    }
    pub fn click(&mut self, sh: &Shared, c: (i32, i32)) -> Option<Ask> {
        if !self.float.open {
            return None;
        }
        let at = self.float.at(c);
        if self.clears().is_some_and(|r| r.contains(at)) {
            // It stays open for what is left: the pinned ones.
            clips::clear();
            self.copied(sh);
            return None;
        }
        if let Some((_, part)) = self.strip().into_iter().find(|s| s.0.contains(at)) {
            self.go_to(sh, part);
            return None;
        }
        self.pick = self.hit(at)?;
        self.float.dirty = true;
        if self.kind == Kind::Clips {
            let to = self.list().min.to_vec2() - vec2(0.0, self.scroll);
            let near = Self::buttons(self.cells[self.pick].rect.translate(to)).map(|m| at.distance(m) < 12.5);
            match near {
                [true, _] => self.pin(sh),
                [_, true] => self.forget(sh),
                _ => return self.choose(),
            }
            return None;
        }
        self.choose()
    }
    pub fn wheel(&mut self, lines: f32) {
        self.scroll = (self.scroll - lines * 64.0).clamp(0.0, self.furthest());
        self.float.dirty = true;
    }
    /// True while anything moves.
    pub fn tick(&mut self, gpu: &Gpu, dt: f32, c: (i32, i32)) -> bool {
        if !self.float.open && !self.float.fading() {
            // What was copied is only in one place, and pictures take room.
            self.clips.clear();
            self.art.clear();
            self.signs.clear();
            self.marks.clear();
            self.pen = None;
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
                // The strip and what clears the list light up.
                self.float.dirty = true;
                self.pick = self.hit(self.float.at(c)).unwrap_or(self.pick);
            }
        }
        if self.float.step(dt) || self.float.dirty || self.behind {
            self.draw(gpu);
        }
        true
    }
    /// Draws the emoji in view that have no picture yet, as long as that doesn't take too long.
    fn ready(&mut self) {
        self.behind = false;
        if self.kind != Kind::Emoji {
            return;
        }
        let seen = Rect::from_min_size(pos2(0.0, self.scroll), self.list().size());
        if self.marks.is_empty() {
            self.pen = Pen::new().ok();
            let side = (MARK * self.float.scale).round() as usize;
            for (_, what) in GROUPS {
                let i = self.pen.as_ref().and_then(|p| p.draw(what, side, false).ok());
                let i = i.unwrap_or_else(|| egui::ColorImage::filled([1, 1], Color32::TRANSPARENT));
                self.marks
                    .push(self.float.ctx.load_texture(what, i, TextureOptions::LINEAR));
            }
        }
        let side = (SIGN * self.float.scale).round() as usize;
        let since = Instant::now();
        for c in &self.cells {
            let Some(what) = c.emoji else { continue };
            if !c.rect.intersects(seen) || self.signs.contains_key(what) {
                continue;
            }
            if since.elapsed().as_millis() >= 4 {
                self.behind = true;
                return;
            }
            let Some(i) = self.pen.as_ref().and_then(|p| p.draw(what, side, true).ok()) else {
                continue;
            };
            let t = self.float.ctx.load_texture(what, i, TextureOptions::LINEAR);
            self.signs.insert(what, t);
        }
    }
    fn draw(&mut self, gpu: &Gpu) {
        self.ready();
        for c in &self.clips {
            if let Some(a) = &c.art {
                let load = || self.float.ctx.load_texture("copied", a.clone(), TextureOptions::LINEAR);
                self.art.entry(c.id).or_insert_with(load);
            }
        }
        let (fade, ink, pane, list) = (self.float.fade(), self.float.ink(), self.float.pane(), self.list());
        let clears = self.clears();
        let (strip, part) = (self.strip(), self.part());
        let ink = ink.gamma_multiply(fade);
        let (faint, soft) = (ink.gamma_multiply(0.6), ink.gamma_multiply(0.14));
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let to = list.min.to_vec2() - vec2(0.0, self.scroll);
        let at = self.float.at(self.pointer);
        let Self {
            kind,
            typed,
            cells,
            parts,
            marks,
            pick,
            clips,
            art,
            signs,
            ..
        } = self;
        self.float.paint(gpu, |p| {
            if *kind == Kind::Emoji {
                let r = Rect::from_min_size(pane.min + Vec2::splat(SIDE), vec2(list.width(), FIELD));
                p.rect(
                    r,
                    FIELD / 2.0,
                    soft,
                    (1.0, ink.gamma_multiply(0.2)),
                    egui::StrokeKind::Inside,
                );
                let (x, y) = (r.left() + 17.0, r.center().y);
                p.text(pos2(x, y), Align2::CENTER_CENTER, "\u{E721}", gpu::icons(13.0), faint);
                let (text, dark) = if typed.is_empty() {
                    ("Search", faint)
                } else {
                    (typed.as_str(), ink)
                };
                // Of a long one the end is in view.
                let g = p.layout_no_wrap(text.into(), gpu::font(14.0), dark);
                let room = Rect::from_min_max(pos2(x + 15.0, r.top()), pos2(r.right() - 12.0, r.bottom()));
                let x = room.left().min(room.right() - g.size().x);
                p.with_clip_rect(room).galley(pos2(x, y - g.size().y / 2.0), g, dark);
                if cells.is_empty() {
                    p.text(
                        list.center(),
                        Align2::CENTER_CENTER,
                        "No emoji found",
                        gpu::font(13.5),
                        faint,
                    );
                }
                let y = pane.bottom() - STRIP;
                p.hline(pane.x_range(), y, (1.0, ink.gamma_multiply(0.12)));
                for (r, n) in &strip {
                    if part == Some(*n) || r.contains(at) {
                        let ink = ink.gamma_multiply(if part == Some(*n) { 0.26 } else { 0.1 });
                        p.circle_filled(r.center(), 14.0, ink);
                    }
                    if let Some(t) = marks.get(*n) {
                        p.image(
                            t.id(),
                            Rect::from_center_size(r.center(), Vec2::splat(MARK)),
                            whole,
                            ink,
                        );
                    }
                }
            } else {
                let title = pos2(list.left() + 2.0, pane.top() + SIDE + FIELD / 2.0);
                p.text(title, Align2::LEFT_CENTER, "Clipboard", gpu::font(13.0), ink);
                if let Some(r) = clears {
                    let near = r.contains(at);
                    if near {
                        p.rect_filled(r, r.height() / 2.0, soft);
                    }
                    let ink = if near { ink } else { faint };
                    p.text(r.center(), Align2::CENTER_CENTER, "Clear all", gpu::font(11.5), ink);
                }
                if clips.is_empty() {
                    let says = if clips::allowed() {
                        "Nothing was copied yet"
                    } else {
                        "The clipboard history isn't allowed on this PC"
                    };
                    p.text(pane.center(), Align2::CENTER_CENTER, says, gpu::font(12.0), faint);
                }
            }
            let p = &p.with_clip_rect(list.expand2(vec2(4.0, 0.0)));
            if *kind == Kind::Clips {
                for (y, n) in parts.iter() {
                    let at = pos2(list.left() + 2.0, to.y + y + TITLE / 2.0 - 2.0);
                    p.text(at, Align2::LEFT_CENTER, HEADINGS[*n], gpu::font(11.5), ink);
                }
            }
            for (i, c) in cells.iter().enumerate() {
                let r = c.rect.translate(to);
                if !r.intersects(list) {
                    continue;
                }
                if let Some(what) = c.emoji {
                    if i == *pick {
                        p.rect_filled(
                            Rect::from_center_size(r.center(), Vec2::splat(CELL.y)),
                            10.0,
                            ink.gamma_multiply(0.22),
                        );
                    }
                    if let Some(t) = signs.get(what) {
                        let r = Rect::from_center_size(r.center(), Vec2::splat(SIGN));
                        p.image(t.id(), r, whole, Color32::WHITE.gamma_multiply(fade));
                    }
                    continue;
                }
                p.rect_filled(r, 14.0, ink.gamma_multiply(if i == *pick { 0.24 } else { 0.1 }));
                let inner = r.shrink2(vec2(12.0, 8.0));
                if let Some(t) = art.get(&clips[i].id) {
                    let s = t.resolution_vec2();
                    let k = (inner.height() / s.y).min((inner.width() - 52.0) / s.x);
                    let r = Rect::from_min_size(pos2(inner.left(), inner.center().y - s.y * k / 2.0), s * k);
                    p.image(t.id(), r, whole, Color32::WHITE.gamma_multiply(fade));
                } else {
                    let mut job = egui::text::LayoutJob::simple(
                        clips[i].text.clone(),
                        gpu::font(12.0),
                        ink,
                        inner.width() - 52.0,
                    );
                    (job.wrap.max_rows, job.wrap.break_anywhere) = (3, false);
                    let g = p.layout_job(job);
                    p.galley(pos2(inner.left(), r.center().y - g.size().y / 2.0), g, ink);
                }
                let [pin, cross] = Self::buttons(r);
                let pinned = clips[i].pinned;
                if i == *pick {
                    let near = |m: egui::Pos2| at.distance(m) < 12.5;
                    p.circle_filled(pin, 10.5, ink.gamma_multiply(if near(pin) { 0.34 } else { 0.16 }));
                    p.circle_filled(cross, 10.5, crate::skin::cross(near(cross)).gamma_multiply(fade));
                    let white = Color32::WHITE.gamma_multiply(fade);
                    p.text(cross, Align2::CENTER_CENTER, "\u{E711}", gpu::icons(9.0), white);
                }
                if pinned || i == *pick {
                    let sign = if pinned { "\u{E841}" } else { "\u{E718}" };
                    p.text(pin, Align2::CENTER_CENTER, sign, gpu::icons(12.0), ink);
                }
            }
        });
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Picker {
    pub fn count(&self) -> usize {
        self.cells.len()
    }
    pub fn chosen(&self) -> Option<&'static str> {
        self.cells.get(self.pick)?.emoji
    }
    pub fn scrolled(&self) -> f32 {
        self.scroll
    }
    /// The middle of the one with this number on the screen, if it is in view.
    pub fn middle(&self, i: usize) -> Option<(i32, i32)> {
        let list = self.list();
        let r = self
            .cells
            .get(i)?
            .rect
            .translate(list.min.to_vec2() - vec2(0.0, self.scroll));
        let r = self.float.on_screen(list.contains(r.center()).then_some(r)?);
        Some(((r.0 + r.2) / 2, (r.1 + r.3) / 2))
    }
    /// A point of the row with this number, this far from its left side.
    pub fn row(&self, i: usize, part: f32) -> Option<(i32, i32)> {
        let to = self.list().min.to_vec2() - vec2(0.0, self.scroll);
        let r = self.float.on_screen(self.cells.get(i)?.rect.translate(to));
        Some((r.0 + ((r.2 - r.0) as f32 * part) as i32, (r.1 + r.3) / 2))
    }
    /// The middle of a group in the strip, and the one lit up.
    pub fn group(&self, n: usize) -> Option<(i32, i32)> {
        let r = self.strip().into_iter().find(|s| s.1 == n)?.0;
        let r = self.float.on_screen(r);
        Some(((r.0 + r.2) / 2, (r.1 + r.3) / 2))
    }
    pub fn lit(&self) -> Option<usize> {
        self.part()
    }
    /// The middle of the buttons of the first one: pin, and forget.
    pub fn first_buttons(&self) -> Option<[(i32, i32); 2]> {
        let (row, to) = (self.cells.first()?.rect, self.list().min.to_vec2());
        Some(Self::buttons(row.translate(to - vec2(0.0, self.scroll))).map(|m| {
            let r = self.float.on_screen(Rect::from_center_size(m, Vec2::ZERO));
            (r.0, r.1)
        }))
    }
    pub fn pins(&self) -> usize {
        self.clips.iter().filter(|c| c.pinned).count()
    }
    /// The middle of what clears the list.
    pub fn clearing(&self) -> Option<(i32, i32)> {
        let r = self.float.on_screen(self.clears()?);
        Some(((r.0 + r.2) / 2, (r.1 + r.3) / 2))
    }
}

#[cfg(all(test, not(feature = "offscreen")))]
pub mod tests {
    use super::*;
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::platform::windows::EventLoopBuilderExtWindows;
    use winit::window::WindowId;

    #[test]
    fn it_opens_near_the_pointer_and_all_of_it_is_to_be_seen() {
        // A usual screen, a low one, and one to the left of the main one.
        for room in [(0, 30, 1920, 1010), (0, 30, 1280, 600), (-1920, 0, 0, 1080)] {
            for (w, h) in [(320, 420), (320, 520)] {
                for y in (room.1 - 40..=room.3 + 70).step_by(10) {
                    for x in (room.0..=room.2).step_by(10) {
                        let (l, t) = near((x, y), (w, h), room, (14, 6));
                        let whole = l >= room.0 + 6 && t >= room.1 + 6 && l + w <= room.2 - 6 && t + h <= room.3 - 6;
                        assert!(whole, "{room:?}: {l}, {t} for {x}, {y}");
                        // How far the pointer is from its nearest edge, and that it isn't on it.
                        let off = |v: i32, from: i32, to: i32| (from - v).max(v - to).max(0);
                        let (dx, dy) = (off(x, l, l + w), off(y, t, t + h));
                        assert!((1..=90).contains(&dx.max(dy)), "{room:?}: {l}, {t} for {x}, {y}");
                    }
                }
            }
        }
    }
    /// What is on the screen now goes to the file that PICTURE names.
    pub fn picture() {
        let s = win::screen();
        let (w, h) = (s.right - s.left, s.bottom - s.top);
        let mut px = win::grab(s.left, s.top, w, h).unwrap();
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        let i = image::RgbaImage::from_raw(w as u32, h as u32, px).unwrap();
        i.save(std::env::var("PICTURE").unwrap()).unwrap();
    }
    /// Nothing of this PC but its settings.
    pub fn shared(
        cfg: crate::config::Config,
        proxy: winit::event_loop::EventLoopProxy<crate::worker::Event>,
    ) -> Shared {
        Shared {
            cfg,
            snap: crate::worker::Snapshot {
                dark: true,
                ..Default::default()
            },
            apps: vec![],
            icons: Default::default(),
            worker: crate::worker::Worker::quiet(proxy),
            settings: 0,
            windows: vec![],
            system: std::sync::mpsc::channel().0,
            links: std::sync::mpsc::channel().0,
            wallpaper: None,
            tray: vec![],
            song: None,
            pinned: false,
            leaves: None,
            overview: false,
            parting: None,
            quiet: false,
            bars: vec![],
        }
    }

    /// Both panels on the real screen, for a picture.
    struct Show {
        sh: Shared,
        gpu: Option<Gpu>,
        both: Vec<Picker>,
        since: Instant,
        last: Instant,
    }
    impl ApplicationHandler<crate::worker::Event> for Show {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            let gpu = Gpu::new();
            let (s, k) = (win::screen(), win::spot_of((0, 0, 10, 10)).scale);
            let middle = ((s.left + s.right) / 2, (s.top + s.bottom) / 2);
            let gap = 40.0;
            let left = middle.0 - ((EMOJI.x + CLIPS.x + gap) / 2.0 * k) as i32;
            let right = left + ((EMOJI.x + gap) * k) as i32;
            for (kind, size, x) in [(Kind::Emoji, EMOJI, left), (Kind::Clips, CLIPS, right)] {
                let (w, h) = crate::chrome(el, "mac larp Emoji and Clipboard", false);
                let mut p = Picker::new(&gpu, w, h);
                p.float.scale = k;
                let at = (x, middle.1 - (size.y / 2.0 * k) as i32);
                p.float.show(&gpu, &self.sh, at, size, size);
                p.begin(&self.sh, kind);
                p.draw(&gpu);
                p.float.appear();
                win::stay_on_top(h);
                self.both.push(p);
            }
            self.gpu = Some(gpu);
            el.set_control_flow(ControlFlow::Poll);
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            let dt = self.last.elapsed().as_secs_f32();
            self.last = Instant::now();
            for p in &mut self.both {
                // The pointer is somewhere else.
                p.tick(self.gpu.as_ref().unwrap(), dt, (0, 0));
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
            if self.since.elapsed().as_secs() >= 4 {
                picture();
                el.exit();
            }
        }
    }
    /// Shows both for four seconds with things nobody copied, and writes a picture of the screen to PICTURE.
    #[test]
    #[ignore]
    fn both_on_the_screen() {
        assert!(
            std::env::var_os("MACLARP_CONFIG").is_some(),
            "not with the real settings"
        );
        let mut b = EventLoop::<crate::worker::Event>::with_user_event();
        let el = b.with_any_thread(true).build().unwrap();
        let cfg = crate::config::Config::load();
        clips::examples();
        let sh = shared(cfg, el.create_proxy());
        let mut show = Show {
            sh,
            gpu: None,
            both: vec![],
            since: Instant::now(),
            last: Instant::now(),
        };
        el.run_app(&mut show).unwrap();
    }
}
