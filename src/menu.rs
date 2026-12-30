// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Pop-up glass menus, used by both the menu bar and the dock.
use crate::config::Surface;
use crate::dock::{POP, Shared};
use crate::float::out;
use crate::gpu::{self, GlassSurface, Gpu, Plate};
use crate::skin::Skin;
use crate::win;
use egui::{Align2, Color32, pos2, vec2};
use liquid_rust::{Glass, GlassId, Rect, Scene, Shape};
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open(String),
    /// What Windows' own menu does with a file or app: `runas`, `properties` or `openas`.
    Verb(String, &'static str),
    Copy(String),
    /// A command, and whether as administrator.
    Run(crate::run::Line, bool),
    Reveal(String),
    Launch(String),
    Activate(isize),
    Close(Vec<isize>),
    /// Quits the programs of these windows.
    Exit(Vec<isize>),
    /// Ends the programs, without asking them.
    Force(Vec<isize>),
    Minimize(Vec<isize>),
    Keys(Vec<u16>),
    Pin(String, String),
    Unpin(String),
    EmptyTrash,
    Settings,
    Controls,
    Search,
    /// The Control Center; without it the Notification Center.
    Center(bool),
    Lock,
    Sleep,
    Shutdown,
    Restart,
    Quit,
    /// Puts a window there on the monitor at this point.
    Beside(isize, crate::tile::Spot, (i32, i32)),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Line,
    Item {
        label: String,
        hint: std::borrow::Cow<'static, str>,
        act: Option<Act>,
        check: bool,
    },
    /// Opens beside this menu; what is in it is only made then.
    More {
        label: String,
        rows: Vec<crate::own::Row>,
    },
}

impl Entry {
    /// With Shift held, Quit doesn't take no for an answer.
    fn with(self, shift: bool) -> Self {
        match self {
            Self::Item {
                label,
                hint,
                act: Some(Act::Exit(v)),
                check,
            } if shift => Self::Item {
                label: format!("Force {label}"),
                hint,
                act: Some(Act::Force(v)),
                check,
            },
            e => e,
        }
    }
}

pub fn item(label: impl Into<String>, act: Act) -> Entry {
    Entry::Item {
        label: label.into(),
        hint: "".into(),
        act: Some(act),
        check: false,
    }
}
#[derive(Clone, PartialEq, Debug)]
pub enum Owner {
    Bar(usize),
    /// The menu beside another one, so many further in.
    Side(usize),
    Dock,
    Control,
    /// The networks, opened from their own symbol.
    Wifi,
    /// The player, opened from what the menu bar says is playing.
    Playing,
    Search,
    Notes,
}

pub enum Anchor {
    Below(i32, i32),
    Above(i32, i32),
    /// Beside a menu with these edges, its first entry at this height.
    Beside(i32, i32, i32),
}

const ROW: f32 = 25.0;
const LINE: f32 = 11.0;
const PAD: f32 = 6.0;
const MARGIN: f32 = 26.0;

pub struct Popup {
    pub window: Arc<Window>,
    pub hwnd: isize,
    surface: GlassSurface,
    ctx: egui::Context,
    scene: Scene,
    panel: Option<GlassId>,
    skin: Skin,
    pub entries: Vec<Entry>,
    pub owner: Option<Owner>,
    /// What closed last and when: the click that closes a menu must not reopen it.
    pub closed: Option<(Owner, Instant)>,
    opened: Instant,
    rect: (i32, i32, i32, i32),
    scale: f32,
    /// Text size; rows grow with it.
    zoom: f32,
    hover: Option<usize>,
    /// The keyboard chose last, and the pointer has not moved from here since.
    keyed: Option<(i32, i32)>,
    /// The menu beside it was closed with the keyboard.
    shut: bool,
    /// The entry whose menu is open beside this one.
    mark: Option<usize>,
    /// Closed, but still fading out for so many seconds.
    fading: Option<f32>,
    since: Instant,
    /// It was long enough on the entry it is on.
    waited: bool,
    shift: bool,
    buttons: bool,
    dirty: bool,
}

fn height(e: &Entry, zoom: f32) -> f32 {
    zoom * if *e == Entry::Line { LINE } else { ROW }
}
fn total(entries: &[Entry], zoom: f32) -> f32 {
    entries.iter().map(|e| height(e, zoom)).sum::<f32>() + 2.0 * PAD
}

impl Popup {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        let mut scene = Scene::new();
        scene.appearance.adapt_to_content = false;
        let ctx = gpu::mac_context();
        Self {
            surface: GlassSurface::new(gpu, window.clone()).warm(gpu, &ctx, win::scale(&window) as f32),
            window,
            hwnd,
            ctx,
            scene,
            panel: None,
            skin: Skin::menus(&Default::default(), true),
            entries: vec![],
            owner: None,
            closed: None,
            opened: Instant::now(),
            rect: (0, 0, 1, 1),
            scale: 1.0,
            zoom: 1.0,
            hover: None,
            keyed: None,
            shut: false,
            mark: None,
            fading: None,
            since: Instant::now(),
            waited: false,
            shift: false,
            buttons: false,
            dirty: false,
        }
    }

    pub fn open(&mut self, gpu: &Gpu, sh: &Shared, owner: Owner, anchor: Anchor, entries: Vec<Entry>) {
        if entries.is_empty() {
            return;
        }
        // Hidden first, so the picture of the screen behind it doesn't include the last menu.
        win::set_visible(self.hwnd, false);
        if self.fading.take().is_some() {
            win::let_through(self.hwnd, false);
        }
        self.scale = win::scale(&self.window) as f32;
        let s = self.scale;
        let scr = win::screen();
        // Shrinks rather than running off the screen.
        let room = (scr.bottom - scr.top) as f32 / s - 24.0;
        let z = sh.cfg.text.size * (room / total(&entries, sh.cfg.text.size)).min(1.0);
        self.zoom = z;
        let mut wide: f32 = 170.0 * z;
        for e in entries.iter().cloned().map(|e| e.with(true)) {
            // An arrow takes the room of a letter or two.
            let words = match &e {
                Entry::Item { label, hint, .. } => Some((label, hint.as_ref())),
                Entry::More { label, .. } => Some((label, ">")),
                Entry::Line => None,
            };
            if let Some((label, hint)) = words {
                let w = self.ctx.fonts_mut(|f| {
                    f.layout_no_wrap(label.clone(), gpu::font(13.5 * z), Color32::WHITE)
                        .size()
                        .x
                        + if hint.is_empty() {
                            0.0
                        } else {
                            30.0 * z
                                + f.layout_no_wrap(hint.to_string(), gpu::font(12.5 * z), Color32::WHITE)
                                    .size()
                                    .x
                        }
                });
                wide = wide.max(w + 2.0 * PAD + 34.0 * z);
            }
        }
        let wide = wide.min(380.0 * z).min((scr.right - scr.left) as f32 / s - 24.0);
        let tall = total(&entries, z);
        let (w, h, m) = (
            ((wide + 2.0 * MARGIN) * s).ceil() as i32,
            ((tall + 2.0 * MARGIN) * s).ceil() as i32,
            (MARGIN * s) as i32,
        );
        let (x, y) = match anchor {
            Anchor::Below(x, y) => (x - m, y - m),
            Anchor::Above(x, y) => (x - w / 2, y - h + m),
            // To the left where there is no room on the right.
            Anchor::Beside(l, r, y) => (
                if r + w - 2 * m > scr.right { l - w + m } else { r - m },
                y - m - (PAD * s) as i32,
            ),
        };
        let edge = m - (6.0 * s) as i32;
        let x = x.min(scr.right - w + edge).max(scr.left - edge);
        let y = y.min(scr.bottom - h + edge).max(scr.top - edge);
        self.rect = (x, y, w, h);
        self.surface.resize(gpu, w as u32, h as u32);
        self.skin = Skin::menus(&sh.cfg, sh.dark());
        if let Some(px) = win::grab(x, y, w, h) {
            self.surface
                .set_backdrop(gpu, &crate::worker::readable(&px, self.skin.dark));
        }
        if let Some(p) = self.panel.take() {
            self.scene.remove(p);
        }
        while self.scene.update(0.1) {}
        self.scene.appearance.dark = self.skin.dark;
        self.scene.appearance.transparency = self.skin.transparency(&sh.cfg.glass);
        self.scene.set_light_angle(sh.cfg.glass.light_angle);
        self.scene.appearance.reduce_motion = sh.cfg.reduce_motion;
        self.panel = Some(
            self.scene.add(
                Glass::new(Rect::new(MARGIN, MARGIN, wide, tall))
                    .shape(Shape::Rounded(self.radius()))
                    .material(self.skin.panel(&sh.cfg.glass)),
            ),
        );
        self.entries = entries;
        self.owner = Some(owner);
        self.opened = Instant::now();
        (self.hover, self.mark, self.keyed, self.shut) = (None, None, None, false);
        self.shift = win::shift_down();
        self.buttons = win::mouse_down();
        self.dirty = true;
        self.draw(gpu);
        win::place(self.hwnd, x, y, w, h);
        win::set_visible(self.hwnd, true);
    }

    pub fn close(&mut self) {
        if let Some(o) = self.owner.take() {
            self.closed = Some((o, Instant::now()));
            if self.scene.appearance.reduce_motion {
                return win::set_visible(self.hwnd, false);
            }
            (self.fading, self.mark) = (Some(0.0), None);
            win::fades(self.hwnd);
            if let Some(p) = self.panel.take() {
                self.scene.remove(p);
            }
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

    /// A new picture of what is behind it.
    pub fn live(&mut self, gpu: &Gpu, px: Option<&[u8]>, rect: (i32, i32, i32, i32)) {
        if let Some(px) = px
            && (self.owner.is_some() || self.fading())
            && rect == self.rect
        {
            self.surface
                .set_backdrop(gpu, &crate::worker::readable(px, self.scene.appearance.dark));
            self.dirty = true;
        }
    }

    pub fn just_closed(&self, o: &Owner) -> bool {
        self.closed
            .as_ref()
            .is_some_and(|(c, t)| c == o && t.elapsed().as_millis() < 250)
    }

    pub fn place(&self) -> (i32, i32, i32, i32) {
        self.rect
    }
    fn at(&self, c: (i32, i32)) -> (f32, f32) {
        (
            (c.0 - self.rect.0) as f32 / self.scale - MARGIN,
            (c.1 - self.rect.1) as f32 / self.scale - MARGIN,
        )
    }
    pub fn inside(&self, c: (i32, i32)) -> bool {
        let (x, y) = self.at(c);
        x >= 0.0
            && y >= 0.0
            && x <= self.rect.2 as f32 / self.scale - 2.0 * MARGIN
            && y <= self.rect.3 as f32 / self.scale - 2.0 * MARGIN
    }
    fn row(&self, c: (i32, i32)) -> Option<usize> {
        if !self.inside(c) {
            return None;
        }
        let mut y = self.at(c).1 - PAD;
        for (i, e) in self.entries.iter().enumerate() {
            let h = height(e, self.zoom);
            if y >= 0.0 && y < h {
                return matches!(e, Entry::Item { act: Some(_), .. } | Entry::More { .. }).then_some(i);
            }
            y -= h;
        }
        None
    }

    pub fn click(&mut self, c: (i32, i32)) -> Option<Act> {
        let i = self.row(c)?;
        if matches!(self.entries[i], Entry::More { .. }) {
            // A click doesn't wait for it to open.
            (self.hover, self.waited) = (Some(i), true);
            return None;
        }
        let Entry::Item { act, .. } = self.entries[i].clone().with(win::shift_down()) else {
            return None;
        };
        self.close();
        act
    }

    /// What is to be open beside this menu from now on, and from which entry; Some(None) is nothing.
    pub fn beside(&self) -> Option<Option<(usize, Anchor, Vec<Entry>)>> {
        if self.shut {
            return None;
        }
        let i = self.hover.filter(|i| self.mark != Some(*i))?;
        // The way to a menu that is open may lead across other entries.
        let wait = if self.mark.is_some() { 220 } else { 110 };
        if !self.waited && self.since.elapsed().as_millis() < wait {
            return None;
        }
        let Entry::More { rows, .. } = &self.entries[i] else {
            return self.mark.is_some().then_some(None);
        };
        let y = MARGIN + PAD + self.entries[..i].iter().map(|e| height(e, self.zoom)).sum::<f32>();
        let px = |v: f32| (v * self.scale) as i32;
        Some(Some((
            i,
            Anchor::Beside(
                self.rect.0 + px(MARGIN + 3.0),
                self.rect.0 + self.rect.2 - px(MARGIN + 3.0),
                self.rect.1 + px(y),
            ),
            crate::own::entries(rows),
        )))
    }
    /// The middle of an entry, on the screen.
    #[cfg(feature = "offscreen")]
    pub fn spot(&self, name: &str) -> Option<(i32, i32)> {
        let i = self
            .entries
            .iter()
            .position(|e| matches!(e, Entry::Item { label, .. } | Entry::More { label, .. } if label == name))?;
        let y: f32 = self.entries[..i].iter().map(|e| height(e, self.zoom)).sum();
        let (x, y) = (
            MARGIN + 40.0,
            MARGIN + PAD + y + height(&self.entries[i], self.zoom) / 2.0,
        );
        Some((
            self.rect.0 + (x * self.scale) as i32,
            self.rect.1 + (y * self.scale) as i32,
        ))
    }
    /// So many entries on, over lines and what can't be chosen.
    pub fn step(&mut self, by: isize) {
        let can = |e: &Entry| matches!(e, Entry::Item { act: Some(_), .. } | Entry::More { .. });
        let all: Vec<usize> = (0..self.entries.len()).filter(|i| can(&self.entries[*i])).collect();
        if all.is_empty() {
            return;
        }
        let n = all.len() as isize;
        let to = match self.hover.and_then(|h| all.iter().position(|i| *i == h)) {
            Some(at) => (at as isize + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        };
        (self.hover, self.keyed) = (Some(all[to as usize]), Some(win::cursor()));
        (self.since, self.waited, self.shut, self.dirty) = (Instant::now(), false, false, true);
    }
    /// Does what is chosen, or opens the menu beside it.
    pub fn go(&mut self) -> Option<Act> {
        let i = self.hover?;
        match self.entries[i].clone().with(win::shift_down()) {
            Entry::Item { act, .. } => {
                self.close();
                act
            }
            Entry::More { .. } => {
                (self.waited, self.shut) = (true, false);
                None
            }
            Entry::Line => None,
        }
    }
    /// Whether another menu opens beside what is chosen.
    pub fn leads_on(&self) -> bool {
        self.hover
            .is_some_and(|i| matches!(self.entries[i], Entry::More { .. }))
    }
    /// Closes the menu beside it, but goes on with this one.
    pub fn back(&mut self) {
        (self.hover, self.keyed) = (self.mark.or(self.hover), Some(win::cursor()));
        (self.mark, self.shut, self.dirty) = (None, true, true);
    }
    pub fn mark(&self) -> Option<usize> {
        self.mark
    }
    pub fn set_mark(&mut self, m: Option<usize>) {
        self.dirty |= self.mark != m;
        self.mark = m;
    }

    /// `other` is whether the pointer is on another menu that belongs with this one.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: (i32, i32), other: bool) -> bool {
        if let Some(t) = &mut self.fading {
            *t += dt;
            if *t >= out() {
                self.fading = None;
                win::set_visible(self.hwnd, false);
                win::let_through(self.hwnd, false);
                return false;
            }
            gpu::fade_away(&mut self.scene, dt, out());
            self.draw(gpu);
            return true;
        }
        if self.owner.is_none() {
            return false;
        }
        let down = win::mouse_down();
        if (down && !self.buttons && !self.inside(c) && !other) || win::escape_down() || sh.full() {
            self.close();
            return false;
        }
        self.buttons = down;
        self.keyed.take_if(|at| *at != c);
        let hover = match self.keyed {
            Some(_) => self.hover,
            None if other => None,
            None => self.row(c),
        };
        if hover != self.hover {
            (self.since, self.waited) = (Instant::now(), false);
        }
        self.dirty |= hover != self.hover;
        self.shut &= hover == self.hover;
        self.hover = hover;
        let shift = win::shift_down();
        self.dirty |= shift != self.shift;
        self.shift = shift;
        // The dot that tells of a new version is alive.
        let dot = !sh.cfg.reduce_motion && self.tells();
        let moving = gpu::flow(&mut self.scene, dt) || dot || self.opened.elapsed().as_secs_f32() < 0.2;
        if moving || self.dirty {
            self.draw(gpu);
        }
        moving || self.dirty
    }

    /// Windows' own menus have tighter corners than the glass ones.
    fn radius(&self) -> f32 {
        if self.skin.kind == Surface::Acrylic { 8.0 } else { 14.0 }
    }
    /// The settings are in it, and there is a new version to be had there.
    fn tells(&self) -> bool {
        crate::update::found()
            && self.entries.iter().any(|e| {
                matches!(
                    e,
                    Entry::Item {
                        act: Some(Act::Settings),
                        ..
                    }
                )
            })
    }
    fn draw(&mut self, gpu: &Gpu) {
        let ink = if self.skin.dark {
            Color32::WHITE
        } else {
            Color32::from_gray(20)
        };
        let fade = if let Some(t) = self.fading {
            (1.0 - t / out()).clamp(0.0, 1.0)
        } else if self.scene.appearance.reduce_motion {
            1.0
        } else {
            (self.opened.elapsed().as_secs_f32() / POP.duration * 2.0).clamp(0.0, 1.0)
        };
        let wide = self.rect.2 as f32 / self.scale - 2.0 * MARGIN;
        let z = self.zoom;
        let out = gpu::paint_frame(&self.ctx, self.surface.size(), self.scale, |p| {
            let mut y = MARGIN + PAD;
            for (i, e) in self.entries.iter().enumerate() {
                let e = &e.clone().with(self.shift);
                let r = egui::Rect::from_min_size(pos2(MARGIN + PAD, y), vec2(wide - 2.0 * PAD, height(e, z)));
                y += height(e, z);
                if let Entry::More { label, .. } = e {
                    let hot = self.hover == Some(i) || self.hover.is_none() && self.mark == Some(i);
                    if hot {
                        p.rect_filled(
                            r,
                            (8.0 * z).min(10.0),
                            crate::accent::deep().gamma_multiply(crate::skin::feel().menu * fade),
                        );
                    }
                    let c = if hot { Color32::WHITE } else { ink }.gamma_multiply(fade);
                    let mut job = egui::text::LayoutJob::simple_singleline(label.clone(), gpu::font(13.5 * z), c);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 44.0 * z);
                    let g = p.layout_job(job);
                    p.galley(pos2(r.left() + 19.0 * z, r.center().y - g.size().y / 2.0), g, c);
                    p.text(
                        pos2(r.right() - 12.0 * z, r.center().y),
                        Align2::CENTER_CENTER,
                        "\u{E76C}",
                        gpu::icons(9.0 * z),
                        c,
                    );
                    continue;
                }
                let Entry::Item {
                    label,
                    hint,
                    act,
                    check,
                } = e
                else {
                    p.line_segment(
                        [r.left_center() + vec2(10.0, 0.0), r.right_center() - vec2(10.0, 0.0)],
                        (1.0, ink.gamma_multiply(0.18 * fade)),
                    );
                    continue;
                };
                let hot = self.hover == Some(i);
                if hot {
                    p.rect_filled(
                        r,
                        (8.0 * z).min(10.0),
                        crate::accent::deep().gamma_multiply(crate::skin::feel().menu * fade),
                    );
                }
                let c = if hot {
                    Color32::WHITE.gamma_multiply(fade)
                } else {
                    ink.gamma_multiply(if act.is_some() { fade } else { 0.4 * fade })
                };
                if *check {
                    p.text(
                        pos2(r.left() + 10.0 * z, r.center().y),
                        Align2::CENTER_CENTER,
                        "\u{E73E}",
                        gpu::icons(9.5 * z),
                        c,
                    );
                }
                let mut job = egui::text::LayoutJob::simple_singleline(label.clone(), gpu::font(13.5 * z), c);
                job.wrap = egui::text::TextWrapping::truncate_at_width(
                    r.width()
                        - 28.0 * z
                        - if hint.is_empty() {
                            0.0
                        } else {
                            14.0 * z + p.layout_no_wrap(hint.to_string(), gpu::font(12.5 * z), c).size().x
                        },
                );
                let g = p.layout_job(job);
                p.galley(pos2(r.left() + 19.0 * z, r.center().y - g.size().y / 2.0), g, c);
                if *act == Some(Act::Settings) && crate::update::found() {
                    let still = self.scene.appearance.reduce_motion;
                    crate::update::dot(
                        p,
                        pos2(r.right() - 13.0 * z, r.center().y),
                        z,
                        if hot {
                            Color32::WHITE
                        } else {
                            crate::accent::on(self.skin.dark)
                        }
                        .gamma_multiply(fade),
                        (!still).then(|| self.opened.elapsed().as_secs_f32()),
                    );
                }
                if !hint.is_empty() {
                    p.text(
                        pos2(r.right() - 9.0 * z, r.center().y),
                        Align2::RIGHT_CENTER,
                        hint.as_ref(),
                        gpu::font(12.5 * z),
                        c.gamma_multiply(0.6),
                    );
                }
            }
        });
        let tall = self.rect.3 as f32 / self.scale - 2.0 * MARGIN;
        let plate: Vec<Plate> = Plate::new(
            egui::Rect::from_min_size(pos2(MARGIN, MARGIN), vec2(wide, tall)),
            self.radius(),
            self.skin,
            fade,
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
    fn shift_turns_quit_into_force_quit() {
        assert_eq!(
            item("Quit", Act::Exit(vec![1, 2])).with(true),
            item("Force Quit", Act::Force(vec![1, 2]))
        );
        assert_eq!(
            item("Quit Notes", Act::Exit(vec![1])).with(true),
            item("Force Quit Notes", Act::Force(vec![1]))
        );
        for e in [
            item("quit mac larp", Act::Quit),
            item("Close Window", Act::Close(vec![1])),
            Entry::Line,
        ] {
            assert_eq!(e.clone().with(true), e);
        }
        assert_eq!(
            item("Quit", Act::Exit(vec![1])).with(false),
            item("Quit", Act::Exit(vec![1]))
        );
    }
}
