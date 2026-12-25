//! Pop-up glass menus, used by both the menu bar and the dock.
use crate::config::Surface;
use crate::dock::{POP, Shared};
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
    Reveal(String),
    Launch(String),
    Activate(isize),
    Close(Vec<isize>),
    /// Quits the programs of these windows.
    Exit(Vec<isize>),
    /// Ends the programs, without asking them.
    Force(Vec<isize>),
    Minimize(Vec<isize>),
    Zoom(isize),
    Keys(Vec<u16>),
    Pin(String, String),
    Unpin(String),
    EmptyTrash,
    Settings,
    Controls,
    Lock,
    Sleep,
    Shutdown,
    Restart,
    Quit,
    /// A message to a window that runs an entry of its own menu.
    Command(isize, u32, usize, isize),
    /// An entry of a menu the app draws itself, by its place.
    Choose(isize, Vec<usize>),
    /// A button or page of an app, by its name.
    Pick(isize, String),
    /// A command of an Office program, and its shortcut.
    Office(isize, crate::office::Kind, &'static str, &'static str),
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
    /// Opens to the side.
    More {
        label: String,
        items: Vec<Entry>,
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
pub fn keys(label: &str, hint: &'static str, k: &[u16]) -> Entry {
    Entry::Item {
        label: label.into(),
        hint: hint.into(),
        act: Some(Act::Keys(k.to_vec())),
        check: false,
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Owner {
    Bar(usize),
    Dock,
    Control,
    /// The networks, opened from their own symbol.
    Wifi,
    Search,
    Notes,
    /// Beside another menu, from this entry.
    Side(usize),
}

pub enum Anchor {
    Below(i32, i32),
    Above(i32, i32),
    /// Between these edges of the menu it belongs to, at this height.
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
    entries: Vec<Entry>,
    pub owner: Option<Owner>,
    /// What closed last and when: the click that closes a menu must not reopen it.
    pub closed: Option<(Owner, Instant)>,
    opened: Instant,
    rect: (i32, i32, i32, i32),
    scale: f32,
    /// Text size; rows grow with it.
    zoom: f32,
    hover: Option<usize>,
    /// The entry whose menu is open beside this one.
    pub mark: Option<usize>,
    since: Instant,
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
            mark: None,
            since: Instant::now(),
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
        self.scale = win::scale(&self.window) as f32;
        let s = self.scale;
        let scr = win::screen();
        // Shrinks rather than running off the screen.
        let room = (scr.bottom - scr.top) as f32 / s - 24.0;
        let z = sh.cfg.text.menus * (room / total(&entries, sh.cfg.text.menus)).min(1.0);
        self.zoom = z;
        let mut wide: f32 = 170.0 * z;
        for e in entries.iter().cloned().map(|e| e.with(true)) {
            let e = if let Entry::More { label, .. } = e {
                Entry::Item {
                    label,
                    hint: ">".into(),
                    act: None,
                    check: false,
                }
            } else {
                e
            };
            if let Entry::Item { label, hint, .. } = &e {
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
            while self.scene.update(0.1) {}
        }
        self.scene.appearance.dark = self.skin.dark;
        self.scene.appearance.transparency = self.skin.transparency(&sh.cfg.glass);
        self.scene.set_light_angle(sh.cfg.glass.light_angle);
        self.scene.appearance.reduce_motion = sh.cfg.reduce_motion;
        self.panel = Some(
            self.scene.add(
                Glass::new(Rect::new(MARGIN, MARGIN, wide, tall))
                    .shape(Shape::Rounded(self.radius()))
                    .material(self.skin.material(&sh.cfg.glass)),
            ),
        );
        self.entries = entries;
        self.owner = Some(owner);
        self.opened = Instant::now();
        (self.hover, self.mark) = (None, None);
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
            win::set_visible(self.hwnd, false);
        }
    }

    /// A new picture of what is behind it.
    pub fn live(&mut self, gpu: &Gpu, px: Option<&[u8]>, rect: (i32, i32, i32, i32)) {
        if let Some(px) = px
            && self.owner.is_some()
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
        let Some(Entry::Item { act, .. }) = self.row(c).map(|i| self.entries[i].clone().with(win::shift_down())) else {
            return None;
        };
        self.close();
        act
    }

    /// What should be open beside this menu: Some(None) means nothing.
    pub fn beside(&self) -> Option<Option<(usize, Anchor, Vec<Entry>)>> {
        // A moment, so that the way there may lead across other entries.
        let i = self.hover?;
        if self.mark == Some(i) || self.since.elapsed().as_millis() < 120 {
            return None;
        }
        let Entry::More { items, .. } = &self.entries[i] else {
            return self.mark.is_some().then_some(None);
        };
        let y = MARGIN + PAD + self.entries[..i].iter().map(|e| height(e, self.zoom)).sum::<f32>();
        let f = |v: f32| (v * self.scale) as i32;
        Some(Some((
            i,
            Anchor::Beside(
                self.rect.0 + f(MARGIN + 3.0),
                self.rect.0 + self.rect.2 - f(MARGIN + 3.0),
                self.rect.1 + f(y),
            ),
            items.clone(),
        )))
    }
    pub fn set_mark(&mut self, m: Option<usize>) {
        self.dirty |= self.mark != m;
        self.mark = m;
    }

    /// `other` is whether the pointer is on the menu that belongs to this one.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: (i32, i32), other: bool) -> bool {
        if self.owner.is_none() {
            return false;
        }
        let down = win::mouse_down();
        if (down && !self.buttons && !self.inside(c) && !other) || win::escape_down() || sh.snap.fullscreen {
            self.close();
            return false;
        }
        self.buttons = down;
        let hover = if other { None } else { self.row(c) };
        if hover != self.hover {
            self.since = Instant::now();
        }
        self.dirty |= hover != self.hover;
        self.hover = hover;
        let shift = win::shift_down();
        self.dirty |= shift != self.shift;
        self.shift = shift;
        let moving = gpu::flow(&mut self.scene, dt) || self.opened.elapsed().as_secs_f32() < 0.2;
        if moving || self.dirty {
            self.draw(gpu);
        }
        moving || self.dirty
    }

    /// Windows' own menus have tighter corners than the glass ones.
    fn radius(&self) -> f32 {
        if self.skin.kind == Surface::Acrylic { 8.0 } else { 14.0 }
    }
    fn draw(&mut self, gpu: &Gpu) {
        let ink = if self.skin.dark {
            Color32::WHITE
        } else {
            Color32::from_gray(20)
        };
        let fade = if self.scene.appearance.reduce_motion {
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
                            Color32::from_rgb(10, 116, 240).gamma_multiply(fade),
                        );
                    }
                    let c = if hot { Color32::WHITE } else { ink.gamma_multiply(fade) };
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
                        Color32::from_rgb(10, 116, 240).gamma_multiply(fade),
                    );
                }
                let c = if hot {
                    Color32::WHITE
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
