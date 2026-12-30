// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The menu bar.
use crate::config::{BatteryLook, ClockClick, Hide, Surface, TextColor, TrayLook};
use crate::dock::Shared;
use crate::fade::{self, Fade};
use crate::glyph;
use crate::gpu::{self, GlassSurface, Gpu, Plate};
use crate::menu::{Act, Entry, Owner, item};
use crate::skin::{self, Skin};
use crate::win::{self, EXPLORER, Win};
use crate::worker;
use egui::{Align2, Color32, FontId, pos2, vec2};
use liquid_rust::{Glass, GlassId, Rect, Scene, Shape};
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

const WIN: u16 = 0x5B;

/// Every logo is this large, whatever the picture and the text size.
const LOGO: f32 = 15.0;

/// The first of the user's own menus, and the one that holds those there is no room for.
pub const OWN: usize = 2;
const REST: usize = usize::MAX;

/// Half the gap between two names on the left side, from the last letter of one to the first of the next.
const SIDES: f32 = 10.0;

/// The gap between any two things on the right side.
const APART: f32 = 15.0;

/// Puts the icons there are now in a new order, and leaves those of programs that aren't running
/// where they were among them.
pub fn reorder(old: &[String], now: &[String]) -> Vec<String> {
    let mut next = now.iter();
    let mut v: Vec<String> = old
        .iter()
        .filter_map(|n| {
            if now.contains(n) {
                next.next().cloned()
            } else {
                Some(n.clone())
            }
        })
        .collect();
    v.extend(next.cloned());
    v
}

/// From where to where a picture shows something, `0..=1`: many icons have empty edges.
fn seen(i: Option<&egui::ColorImage>) -> (f32, f32) {
    let Some(i) = i else { return (0.0, 1.0) };
    let w = i.width();
    let full = |x: &usize| i.pixels().iter().skip(*x).step_by(w).any(|p| p.a() > 60);
    match ((0..w).find(full), (0..w).rev().find(full)) {
        (Some(l), Some(r)) => (l as f32 / w as f32, (r + 1) as f32 / w as f32),
        _ => (0.0, 1.0),
    }
}

/// An icon in shades of white, to be painted in any color. What is light in it is solid and what is dark lets the
/// bar through, so its marks stay readable at this size.
fn mono(i: &egui::ColorImage) -> egui::ColorImage {
    let tone = |p: &Color32| (p.r() as f32 * 0.299 + p.g() as f32 * 0.587 + p.b() as f32 * 0.114) / p.a().max(1) as f32;
    let mut all: Vec<f32> = i.pixels().iter().filter(|p| p.a() > 180).map(tone).collect();
    all.sort_by(f32::total_cmp);
    let at = |f: f32| all.get((all.len() as f32 * f) as usize).copied().unwrap_or(1.0);
    let (lo, hi) = (at(0.05), at(0.95));
    let mut out = i.clone();
    for p in out.pixels_mut() {
        // One color all over: only its shape counts.
        let t = if hi - lo < 0.1 {
            1.0
        } else {
            let t = ((tone(p) - lo) / (hi - lo)).clamp(0.0, 1.0);
            0.3 + 0.7 * t * t * (3.0 - 2.0 * t)
        };
        *p = Color32::from_white_alpha((p.a() as f32 * t).round() as u8);
    }
    out
}

/// The battery with its tip, the same with a number in it, and what is between it and a number beside it.
const BATTERY: f32 = 24.0;
const BATTERY_WIDE: f32 = 29.0;
const BATTERY_GAP: f32 = 4.0;

/// The battery of macOS, its right edge and middle at `at`. With `number` the whole of it is filled, and that is cut in.
/// `ink` is the color of the bar's text and `back` what can be read on that.
fn battery(
    p: &egui::Painter,
    at: egui::Pos2,
    z: f32,
    (pct, charging): (u8, bool),
    number: Option<(&str, &FontId)>,
    (ink, back): (Color32, Color32),
) {
    let s = p.ctx().pixels_per_point();
    let snap = |v: f32| (v * s).round() / s;
    let (wide, high) = (if number.is_some() { BATTERY_WIDE } else { BATTERY } - 2.5, 12.0);
    let left = if number.is_some() { BATTERY_WIDE } else { BATTERY };
    let body = egui::Rect::from_min_size(
        pos2(snap(at.x - left * z), snap(at.y - high * z / 2.0)),
        vec2(snap(wide * z), snap(high * z)),
    );
    let full = (pct as f32 / 100.0).clamp(0.0, 1.0);
    let fill = if pct <= 20 && !charging {
        Color32::from_rgb(255, 69, 58)
    } else {
        ink
    };
    let part = |r: egui::Rect| {
        let mut r = r;
        r.max.x = r.left() + r.width() * full;
        p.with_clip_rect(r)
    };
    // The tip.
    let tip = egui::Rect::from_min_size(pos2(body.right() + 1.0 * z, at.y - 2.0 * z), vec2(1.5 * z, 4.0 * z));
    p.rect_filled(tip, 0.8 * z, ink.gamma_multiply(0.5));
    if number.is_some() {
        p.rect_filled(body, 3.6 * z, ink.gamma_multiply(0.5));
        part(body).rect_filled(body, 3.6 * z, fill);
    } else {
        p.rect_stroke(
            body,
            3.6 * z,
            (1.0 * z, ink.gamma_multiply(0.5)),
            egui::StrokeKind::Inside,
        );
        let inner = body.shrink(2.0 * z);
        part(inner).rect_filled(inner, 1.9 * z, fill);
    }
    let bolt = |c: egui::Pos2, k: f32, color: Color32, line: f32| {
        for v in [
            [(1.0, -5.0), (-3.0, 0.9), (0.5, 0.9)],
            [(-1.0, 5.0), (3.0, -0.9), (-0.5, -0.9)],
        ] {
            p.add(egui::Shape::convex_polygon(
                v.iter().map(|&(x, y)| c + vec2(x, y) * k).collect(),
                color,
                egui::Stroke::new(line, color),
            ));
        }
    };
    match number {
        Some((n, font)) => {
            let shift = if charging { 3.5 * z } else { 0.0 };
            // A hundred leaves no room for more.
            let bolted = charging && n.len() < 3;
            let c = body.center() - vec2(if bolted { shift } else { 0.0 }, 0.0);
            p.text(c, Align2::CENTER_CENTER, n, font.clone(), back);
            if bolted {
                bolt(pos2(body.right() - 6.0 * z, at.y), 0.72 * z, back, 0.0);
            }
        }
        // It stands out from the fill by a dark edge.
        None if charging => {
            bolt(body.center(), 0.86 * z, back, 1.3 * z);
            bolt(body.center(), 0.86 * z, ink, 0.0);
        }
        None => {}
    }
}

/// As much of a name as there is room for, with dots after the last letter and not after a space or a bracket.
fn cut(name: &str, room: f32, wide: impl Fn(&str) -> f32) -> String {
    if wide(name) <= room {
        return name.into();
    }
    let ends: Vec<usize> = name.char_indices().map(|c| c.0).collect();
    let with = |n: usize| {
        let all = |c: char| c.is_whitespace() || "([{-–—,.:&|/".contains(c);
        format!("{}…", name[..ends[n]].trim_end_matches(all))
    };
    let n = (1..ends.len()).rev().find(|&n| wide(&with(n)) <= room).unwrap_or(0);
    with(n)
}

/// The most the words of what is playing take: some 35 letters.
const SONG: f32 = 227.0;

/// How far hidden icon `k` of `n`, counted from the dots, is out at `spread`.
fn out(spread: f32, k: usize, n: usize) -> f32 {
    const LAG: f32 = 0.6;
    let t = (spread * (1.0 + LAG) - LAG * k as f32 / n.max(1) as f32).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// The speaker symbol for a volume.
pub fn speaker(v: f32, mute: bool) -> &'static str {
    if mute {
        "\u{E74F}"
    } else if v < 0.01 {
        "\u{E992}"
    } else if v < 0.34 {
        "\u{E993}"
    } else if v < 0.67 {
        "\u{E994}"
    } else {
        "\u{E995}"
    }
}

/// `out` is how far a hidden tray icon has come out of the dots, `0..=1`.
struct Cell {
    rect: egui::Rect,
    text: String,
    font: FontId,
    what: What,
    out: f32,
}
#[derive(Clone, PartialEq)]
enum What {
    Menu(usize),
    Keys(&'static [u16]),
    Control,
    Wifi,
    Mic,
    Volume,
    Tray(usize),
    Dots,
    Search,
    Clock,
    Playing,
    /// How full it is, and whether it charges.
    Battery(u8, bool),
}
/// What a click on the bar asks for.
pub enum Press {
    Menu(usize, i32, i32),
    Keys(Vec<u16>),
    Control(i32, i32),
    Networks(i32, i32),
    /// Its middle, and where the player opens.
    Player(i32, i32),
    Dots,
    Mic,
    Volume,
    /// A page of the Control Center, and where that opens.
    Page(crate::control::Page, i32, i32),
    Search,
    Notes,
    Calendar,
}
/// A tray icon the pointer has taken hold of.
struct Held {
    key: (u32, u32),
    from: i32,
    now: i32,
    moved: bool,
    let_go: Option<Instant>,
}

/// How long the darker top takes to come up, in seconds.
const VEIL: f32 = 0.25;

pub struct Bar {
    pub window: Arc<Window>,
    pub hwnd: isize,
    /// Its live picture.
    place: worker::Glass,
    surface: GlassSurface,
    ctx: egui::Context,
    scene: Scene,
    glass: Option<GlassId>,
    cells: Vec<Cell>,
    /// Where the hour begins in the clock.
    hour: f32,
    pub rect: (i32, i32, i32, i32),
    scale: f32,
    reserved: bool,
    visible: bool,
    /// Brightness of the wallpaper behind the bar, `0..=1`.
    bright: f32,
    /// How much darker the top of the screen has to be for light text, `0..=1`.
    glare: f32,
    /// Where that is on its way to, and whether it comes from the moving wallpaper itself.
    glare_to: f32,
    glanced: bool,
    /// What it was the last time the moving wallpaper was seen: while it isn't, its still picture may be far off.
    last_seen: Option<f32>,
    pub fade: Fade,
    /// How bright the window or the app is that lies behind the bar has been seen.
    known: bool,
    /// Whether it may go on below the bar, and when that was looked up.
    long: (bool, Option<Instant>),
    /// A window or a game lies behind the bar, and the darker top is over that.
    over: bool,
    /// That is something that has the whole monitor: then it goes on below the bar as it does on the wallpaper.
    game: bool,
    /// The window of this monitor that was in front last; None is the desktop.
    focus: Option<Win>,
    /// What was in front of everything at the last look, and whether there has been a window yet.
    turned: Option<isize>,
    /// The window used last on any monitor, or 0 for the desktop.
    latest: Option<isize>,
    begun: bool,
    /// The window this bar names.
    front: Option<Win>,
    /// Shows the name of an app, or of the desktop.
    named: bool,
    /// How many of the user's own menus there is room for.
    fits: usize,
    /// The window that was named at the last look.
    before: isize,
    logo: Option<egui::TextureHandle>,
    /// Pictures of the tray icons, and the click before on one.
    icons: Vec<Option<(Arc<egui::ColorImage>, egui::TextureHandle, bool)>>,
    clicked: Option<((u32, u32), Instant)>,
    held: Option<Held>,
    /// What a click just made of the microphone, until Windows says the same.
    mic: Option<(bool, Instant)>,
    /// The same for the volume.
    loud: Option<(bool, Instant)>,
    /// What letting go now would lead to: the tray icons from the right, and whether the held one is hidden.
    plan: (Vec<String>, bool),
    /// The hidden tray icons show too.
    more: bool,
    /// How far they are out, `0..=1`; they come one after the other.
    spread: f32,
    /// The settings `logo` was made for.
    logo_for: Option<(String, bool, u32)>,
    last: (String, Option<usize>, Option<Owner>),
    /// 0 shown, 1 slid off the screen.
    hidden: f32,
    /// Windows were behind it the last time it looked.
    windowed: bool,
    waits: crate::dock::Waits,
    /// How far the darker top has come up, from 0 to 1.
    veil: f32,
    /// The app it lay over has come to the front and covers the darker top, which stays gone until the bar is out again.
    spent: bool,
    plain: worker::Plain,
    /// The glass has a live picture, which the still wallpaper never replaces.
    lively: bool,
    through: bool,
    /// The picture behind the glass was made for text of the other colour.
    stale: bool,
    /// Our Notification Center opens, not Windows'.
    pub center: bool,
    /// What the clock opens, with the left and with the right button.
    pub clicks: (ClockClick, ClockClick),
    /// Since when the pointer has been at the very top.
    edge: Option<Instant>,
    dirty: bool,
    /// Drawn for the coming refresh already.
    painted: bool,
    /// What was open then.
    menu: Option<Owner>,
}

/// What comes before the time in the clock's text.
fn before_hour(clock: &str) -> &str {
    let Some(colon) = clock.find(':') else { return clock };
    clock[..colon].trim_end_matches(|c: char| c.is_ascii_digit())
}

/// Text and symbols never get larger than the bar is high.
fn zoom(sh: &Shared) -> f32 {
    sh.cfg.text.size.min(sh.cfg.bar.height / 17.0)
}

/// Where the letters of a text begin and how wide they are, without the empty space fonts put around them, which
/// differs from letter to letter. On whole pixels, or the gaps between names would differ by one.
fn letters(ctx: &egui::Context, text: &str, font: &FontId) -> (f32, f32) {
    let g = ctx.fonts_mut(|f| f.layout_no_wrap(text.into(), font.clone(), Color32::WHITE));
    let (b, s) = (g.mesh_bounds, ctx.pixels_per_point());
    if !b.is_positive() {
        return (0.0, g.size().x);
    }
    (b.left(), (b.width() * s - 0.01).ceil() / s)
}
/// Whether these are all small letters. They reach less far up, and look too low where capitals would be in the middle.
fn all_small<'a>(mut texts: impl Iterator<Item = &'a str>) -> bool {
    let mut any = false;
    texts.all(|t| {
        any |= t.chars().any(char::is_lowercase);
        t.chars().all(|c| c.is_lowercase() || !c.is_alphanumeric())
    }) && any
}
/// How large the logo is, which never gets larger than the bar is high.
fn logo_size(sh: &Shared) -> f32 {
    sh.cfg.bar.logo_size.min((sh.cfg.bar.height - 4.0) / LOGO)
}

/// Whether a point is on a monitor whose own bar names its apps.
fn on_another(sh: &Shared, c: (i32, i32)) -> bool {
    sh.bars
        .iter()
        .any(|b| c.0 >= b.0 && c.0 < b.2 && c.1 >= b.1 && c.1 < b.3)
}

impl Bar {
    /// `monitor` is 0 for the main one.
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize, monitor: u8, fade: Fade) -> Self {
        let mut scene = Scene::new();
        scene.appearance.adapt_to_content = false;
        let ctx = gpu::mac_context();
        Self {
            known: false,
            long: Default::default(),
            over: false,
            game: false,
            place: worker::Glass::Bar(monitor),
            focus: None,
            turned: None,
            latest: None,
            begun: false,
            named: monitor == 0,
            fits: 0,
            center: true,
            clicks: (ClockClick::Notes, ClockClick::Calendar),
            stale: false,
            surface: GlassSurface::new(gpu, window.clone()).warm(gpu, &ctx, win::scale(&window) as f32),
            window,
            hwnd,
            ctx,
            scene,
            glass: None,
            cells: vec![],
            hour: 0.0,
            rect: (0, 0, 1, 1),
            scale: 1.0,
            reserved: false,
            visible: false,
            bright: 0.0,
            glare: 0.0,
            glare_to: 0.0,
            glanced: false,
            last_seen: None,
            fade,
            front: None,
            before: 0,
            logo: None,
            icons: vec![],
            clicked: None,
            held: None,
            mic: None,
            loud: None,
            plan: Default::default(),
            more: false,
            spread: 0.0,
            logo_for: None,
            last: Default::default(),
            hidden: 0.0,
            windowed: false,
            waits: Default::default(),
            veil: 0.0,
            spent: false,
            plain: Default::default(),
            lively: false,
            through: false,
            edge: None,
            dirty: true,
            painted: false,
            menu: None,
        }
    }
    /// The dark top behind it.
    pub fn dark_top(&self) -> Option<crate::worker::Place> {
        self.fade.place().filter(|_| !self.over)
    }
    pub fn mark(&mut self) {
        self.dirty = true;
    }

    /// Windows doesn't always tell when the scale in its settings is another one.
    pub fn rescaled(&self) -> bool {
        self.scale != win::scale(&self.window) as f32
    }
    pub fn arrange(&mut self, gpu: &Gpu, sh: &Shared) {
        self.scale = win::scale(&self.window) as f32;
        let on = sh.cfg.bar.enabled && !sh.cleared();
        if sh.cfg.bar.enabled && sh.cfg.bar.tray {
            sh.worker.tray();
        }
        let h = (sh.cfg.bar.height * self.scale).round() as i32;
        let s = win::screen();
        let top = if sh.cfg.bar.enabled && sh.cfg.bar.hide == Hide::Never {
            win::reserve(self.hwnd, win::Edge::Top, h, &mut self.reserved).top
        } else {
            win::unreserve(self.hwnd, &mut self.reserved);
            s.top
        };
        let old = self.rect;
        self.rect = (s.left, top, s.right - s.left, h);
        win::place(self.hwnd, self.rect.0, self.rect.1, self.rect.2, self.rect.3);
        let sees = Skin::bar(&sh.cfg, sh.dark()).sees();
        if self.surface.resize(gpu, self.rect.2 as u32, self.rect.3 as u32) || self.rect != old || !sees {
            self.lively = false;
        }
        self.wallpaper(gpu, sh);
        self.style(sh);
        let want = sh.cfg.bar.logo.clone().map(|p| {
            (
                p,
                sh.cfg.bar.logo_white,
                (LOGO * logo_size(sh) * self.scale).round() as u32,
            )
        });
        if want != self.logo_for {
            self.logo = want
                .as_ref()
                .and_then(|(p, white, px)| worker::logo(p, *white, *px))
                .map(|i| self.ctx.load_texture("logo", i, egui::TextureOptions::LINEAR));
            self.logo_for = want;
        }
        if on != self.visible {
            self.visible = on;
            // It always slides in, and what it looked like the last time must not flash up before.
            if on {
                self.hidden = 1.0;
                self.surface.ui.show_empty(gpu, &self.ctx, self.scale);
            } else {
                self.surface.ui.hide(gpu, &self.ctx, self.scale);
            }
        }
        if !on {
            self.fade.hide();
        }
        self.dirty = true;
    }

    /// Glass down to `bottom`, wider than the screen so only its lower edge shows.
    fn slab(wide: f32, bottom: f32) -> Rect {
        Rect::new(-40.0, -40.0, wide + 80.0, bottom + 40.0)
    }

    pub fn style(&mut self, sh: &Shared) {
        let skin = Skin::bar(&sh.cfg, sh.dark());
        // What is behind text is made for its colour.
        self.stale |= std::mem::replace(&mut self.scene.appearance.dark, skin.dark) != skin.dark;
        self.scene.appearance.transparency = skin.transparency(&sh.cfg.glass);
        self.scene.set_light_angle(sh.cfg.glass.light_angle);
        let f = Self::slab(self.rect.2 as f32 / self.scale, sh.cfg.bar.height);
        match (skin.sees(), self.glass) {
            (true, None) => {
                self.glass = Some(
                    self.scene.add(
                        Glass::new(f)
                            .shape(Shape::Rounded(1.0))
                            .material(skin.material(&sh.cfg.glass)),
                    ),
                )
            }
            (true, Some(g)) => {
                self.scene.place(g, f);
                self.scene.set_material(g, skin.material(&sh.cfg.glass));
            }
            (false, Some(g)) => {
                self.scene.remove(g);
                self.glass = None;
            }
            _ => {}
        }
        self.dirty = true;
    }

    /// The wallpaper is another one.
    pub fn wallpaper(&mut self, gpu: &Gpu, sh: &Shared) {
        if !self.lively {
            self.backdrop(gpu, sh);
        }
        sh.worker.again(self.place);
        sh.worker.again(self.above());
    }
    /// How bright the wallpaper is behind it.
    fn measure(&mut self, px: &[u8]) {
        let sum: u64 = px
            .chunks_exact(4)
            .map(|p| p[0] as u64 * 54 + p[1] as u64 * 183 + p[2] as u64 * 19)
            .sum();
        let (glare, bright) = (
            fade::needed(fade::glare(px)),
            (sum / (px.len() as u64 / 4).max(1) / 256) as f32 / 255.0,
        );
        // Where it moves a little nothing may flicker.
        if (glare - self.glare_to).abs() > 0.06 || glare == 0.0 || glare == 1.0 {
            self.glare_to = glare;
        }
        if (bright - self.bright).abs() > 0.06 {
            self.bright = bright;
            // The main one speaks for all.
            if self.main() {
                skin::set_ground(bright);
            }
            self.dirty = true;
        }
    }
    #[cfg(all(test, feature = "offscreen"))]
    pub fn dimmed(&self) -> f32 {
        self.glare
    }
    /// What is drawn right on the wallpaper goes by how bright that is.
    fn glances(sh: &Shared) -> bool {
        sh.cfg.bar.surface == Surface::Clear
            && match sh.cfg.bar.text {
                TextColor::Auto => true,
                TextColor::Light => sh.cfg.bar.shade > 0.0,
                TextColor::Dark => false,
            }
    }
    fn backdrop(&mut self, gpu: &Gpu, sh: &Shared) {
        let Some(img) = &sh.wallpaper else { return };
        let (w, h) = self.surface.size();
        let px = worker::crop(
            img,
            self.rect.0 - sh.snap.screen.0,
            self.rect.1 - sh.snap.screen.1,
            w,
            h,
        );
        // The still picture of a moving wallpaper comes late, or not at all.
        if !self.glanced && !self.over {
            match self.last_seen {
                Some(g) => self.glare_to = g,
                None => self.measure(&px),
            }
        }
        self.surface
            .set_backdrop(gpu, &worker::readable(&px, self.scene.appearance.dark));
        self.dirty = true;
    }

    /// A picture of the window or the app behind the bar, only to know how bright that is.
    pub fn top(&mut self, px: worker::Picture, rect: (i32, i32, i32, i32)) {
        if rect != self.strip() {
            return;
        }
        let Some(px) = px else { return };
        // What the text stands on is what counts.
        let own = (self.rect.2 * self.rect.3 * 4) as usize;
        self.measure(&px[..own.min(px.len())]);
        (self.glanced, self.known) = (true, true);
        self.waits.came();
        if self.hidden >= 1.0 {
            self.glare = self.glare_to;
        }
    }
    /// Where it is on the desktop, while all of it is out.
    pub fn seen(&self) -> Option<crate::worker::Area> {
        let r = self.rect;
        (self.visible && self.hidden == 0.0).then_some((r.0, r.1, r.0 + r.2, r.1 + r.3))
    }
    /// Where the darker top is.
    pub fn strip(&self) -> (i32, i32, i32, i32) {
        let r = self.rect;
        let long = (r.3 as f32 * fade::REACH) as i32;
        (
            r.0,
            r.1,
            r.2,
            if self.long.0 && !self.over || self.game {
                long
            } else {
                r.3
            },
        )
    }
    fn above(&self) -> worker::Glass {
        match self.place {
            worker::Glass::Bar(n) => worker::Glass::Top(n),
            p => p,
        }
    }

    pub fn live(&mut self, gpu: &Gpu, sh: &Shared, px: Option<&[u8]>, rect: (i32, i32, i32, i32)) {
        if rect == self.rect && Self::glances(sh) {
            self.glanced = px.is_some();
            self.last_seen = None;
            match px {
                Some(px) => {
                    self.measure(px);
                    self.last_seen = (!self.over).then_some(self.glare_to);
                }
                None => self.backdrop(gpu, sh),
            }
            return;
        }
        if rect != self.rect || !Skin::bar(&sh.cfg, sh.dark()).sees() {
            return;
        }
        if !self.windowed {
            self.plain.keep(px, rect);
        }
        self.lively = px.is_some();
        match px {
            Some(px) => {
                self.waits.came();
                self.surface
                    .set_backdrop(gpu, &worker::readable(px, self.scene.appearance.dark));
                self.dirty = true;
            }
            None => self.backdrop(gpu, sh),
        }
    }

    /// Whether it is the one of the main monitor.
    fn main(&self) -> bool {
        self.place == worker::Glass::Bar(0)
    }
    pub fn app(&self) -> isize {
        self.front.as_ref().map_or(0, |w| w.hwnd)
    }
    /// The window used last, on whichever monitor it is, or 0 for the desktop. Gone or minimized, it is the one named here.
    pub fn latest(&self, sh: &Shared) -> isize {
        let there = |h: isize| sh.snap.windows.iter().any(|w| w.hwnd == h && w.frame.is_some());
        self.latest
            .filter(|&h| h == 0 || there(h))
            .unwrap_or_else(|| self.app())
    }
    /// Remembers the window that was in front on this monitor last; our own windows and the taskbar never count.
    pub fn refresh(&mut self, sh: &Shared) {
        let main = self.main();
        let at = |f| Some(sh.snap.home(f)).filter(|h| sh.bars.contains(h));
        // What is on no other monitor with a bar belongs to the main one.
        let mine = |w: &Win| {
            w.frame.is_some_and(|f| {
                if main {
                    at(f).is_none()
                } else {
                    at(f) == Some(sh.snap.screen)
                }
            })
        };
        let top = || sh.snap.windows.iter().filter(|w| mine(w)).min_by_key(|w| w.z).cloned();
        let fg = sh.snap.foreground;
        let turned = self.turned.replace(fg) != Some(fg);
        let (f, now) = (
            sh.snap.windows.iter().find(|w| w.hwnd == fg),
            self.focus
                .as_ref()
                .map(|o| (o.hwnd, sh.snap.windows.iter().find(|w| w.hwnd == o.hwnd))),
        );
        let desktop = turned && matches!(win::class(win::hwnd(fg)).as_str(), "Progman" | "WorkerW");
        if f.is_some() || desktop {
            self.latest = Some(if desktop { 0 } else { fg });
        }
        match (f, now) {
            (Some(f), _) if mine(f) => self.focus = Some(f.clone()),
            // It is closing, and Windows hasn't said yet what comes to the front.
            (None, Some((h, None))) if h == fg && fg != 0 => return,
            // A click on the desktop shows its menus, but not when it was that of another monitor.
            _ if main && desktop && !on_another(sh, win::cursor()) => self.focus = None,
            // Still there, or minimized with nothing else in front yet.
            (_, Some((h, Some(w)))) if mine(w) || w.frame.is_none() && (h == fg || top().is_none()) => {
                self.focus = Some(w.clone())
            }
            // Closed, minimized or moved to another monitor: what is left here takes its place.
            (_, Some(_)) => self.focus = top(),
            // The desktop stays until a window is used; at the start whatever is there counts.
            (_, None) => {
                if !main || !std::mem::replace(&mut self.begun, true) {
                    self.focus = top();
                }
            }
        }
        self.begun |= !sh.snap.windows.is_empty();
        // With every window of the main monitor minimized its bar is that of the desktop.
        self.front = self
            .focus
            .clone()
            .filter(|w| !main || w.frame.is_some() || top().is_some());
        self.named = main || sh.bars.contains(&sh.snap.screen) && self.front.is_some();
        let h = self.front.as_ref().map_or(0, |w| w.hwnd);
        if std::mem::replace(&mut self.before, h) != h {
            crate::config::detail(|| {
                let w = self.front.as_ref();
                format!("in front: {}", w.map_or("the desktop", |w| w.app.as_str()))
            });
        }
        self.dirty = true;
    }

    pub fn hit(&self, c: (i32, i32)) -> Option<usize> {
        let p = pos2(
            (c.0 - self.rect.0) as f32 / self.scale,
            (c.1 - self.rect.1) as f32 / self.scale,
        );
        (self.visible && self.hidden < 0.5)
            .then(|| self.cells.iter().position(|c| c.out > 0.7 && c.rect.contains(p)))
            .flatten()
    }
    pub fn press(&self, c: (i32, i32)) -> Option<Press> {
        let cell = &self.cells[self.hit(c)?];
        let (x, below) = (
            |x: f32| self.rect.0 + (x * self.scale) as i32,
            self.rect.1 + self.rect.3 + (4.0 * self.scale) as i32,
        );
        Some(match cell.what {
            What::Menu(i) => Press::Menu(i, x(cell.rect.left()), below),
            // Ours takes the place of Windows' quick settings.
            What::Battery(..) | What::Keys(&[WIN, 0x41]) if self.cells.iter().any(|c| c.what == What::Control) => {
                let (x, y) = self.under_control(cell);
                Press::Control(x, y)
            }
            What::Battery(..) => Press::Keys(vec![WIN, 0x41]),
            What::Keys(k) => Press::Keys(k.to_vec()),
            What::Tray(_) => return None,
            What::Dots => Press::Dots,
            What::Mic => Press::Mic,
            What::Volume => Press::Volume,
            What::Search => Press::Search,
            What::Playing => Press::Player(x(cell.rect.center().x), self.under_control(cell).1),
            What::Clock => return self.clock_opens(self.clicks.0),
            What::Control => {
                let (x, y) = self.under_control(cell);
                Press::Control(x, y)
            }
            // In the same place.
            What::Wifi => {
                let (x, y) = self.under_control(cell);
                Press::Networks(x, y)
            }
        })
    }
    /// Where the Control Center opens: its right edge and its top.
    fn under_control(&self, or: &Cell) -> (i32, i32) {
        let at = self.cells.iter().find(|c| c.what == What::Control).unwrap_or(or);
        self.under(at.rect.right())
    }
    fn under(&self, right: f32) -> (i32, i32) {
        (
            self.rect.0 + (right * self.scale) as i32,
            self.rect.1 + self.rect.3 + (4.0 * self.scale) as i32 * 2,
        )
    }
    /// The same for a key, which has no place of its own: without its icon at the end of the bar.
    pub fn control_place(&self) -> (i32, i32) {
        let at = self.cells.iter().find(|c| c.what == What::Control);
        self.under(at.map_or(self.rect.2 as f32 / self.scale - 8.0, |c| c.rect.right()))
    }

    /// Where the hour begins in the clock: the popup for the volume reaches that far.
    pub fn hour_left(&self) -> Option<i32> {
        self.cells.iter().find(|c| c.what == What::Clock)?;
        Some(self.rect.0 + (self.hour * self.scale) as i32)
    }

    /// Whether a point is on what is playing.
    pub fn on_song(&self, c: (i32, i32)) -> bool {
        self.hit(c).is_some_and(|i| self.cells[i].what == What::Playing)
    }
    /// What a right click opens. Windows' own panels never do: ours take their place.
    pub fn right(&self, c: (i32, i32)) -> Option<Press> {
        let cell = &self.cells[self.hit(c)?];
        let page = |p| {
            let (x, y) = self.under_control(cell);
            Some(Press::Page(p, x, y))
        };
        match cell.what {
            What::Control => self.press(c),
            What::Mic => page(crate::control::Page::Mic),
            What::Volume => page(crate::control::Page::Sound),
            What::Clock => self.clock_opens(self.clicks.1),
            _ => None,
        }
    }
    fn clock_opens(&self, opens: ClockClick) -> Option<Press> {
        match opens {
            ClockClick::Notes if !self.center => Some(Press::Keys(vec![WIN, 0x4E])),
            ClockClick::Notes => Some(Press::Notes),
            ClockClick::Calendar => Some(Press::Calendar),
            ClockClick::Nothing => None,
        }
    }

    /// The tray icons one sees, from the left, and the button for the others.
    fn in_tray(&self) -> Vec<&Cell> {
        let is = |c: &&Cell| c.out > 0.7 && matches!(c.what, What::Tray(_) | What::Dots);
        let mut all: Vec<&Cell> = self.cells.iter().filter(is).collect();
        all.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
        all
    }
    pub fn tray_count(&self) -> usize {
        self.in_tray().len()
    }
    /// Where the one with this number is, and whether that is the button. The last one for any number beyond.
    pub fn nth(&self, n: usize) -> Option<((i32, i32), bool)> {
        let all = self.in_tray();
        let c = all.get(n.min(all.len().checked_sub(1)?))?;
        let m = c.rect.center() * self.scale;
        let at = (self.rect.0 + m.x as i32, self.rect.1 + m.y as i32);
        Some((at, c.what == What::Dots))
    }
    /// Where the menu of the logo opens.
    pub fn logo_place(&self) -> Option<(i32, i32)> {
        let c = self.cells.iter().find(|c| c.what == What::Menu(0))?;
        let below = self.rect.1 + self.rect.3 + (4.0 * self.scale) as i32;
        Some((self.rect.0 + (c.rect.left() * self.scale) as i32, below))
    }

    /// The tray icon under a point.
    pub fn tray(&self, c: (i32, i32)) -> Option<usize> {
        match self.cells[self.hit(c)?].what {
            What::Tray(i) => Some(i),
            _ => None,
        }
    }
    /// Whether the microphone is muted.
    pub fn muted(&self, sh: &Shared) -> Option<bool> {
        sh.snap.status.mic.map(|m| self.mic.map_or(m, |c| c.0))
    }
    /// A click on the microphone: what it is to become.
    pub fn switch_mic(&mut self, sh: &Shared) -> Option<bool> {
        let to = !self.muted(sh)?;
        self.mic = Some((to, Instant::now()));
        self.dirty = true;
        Some(to)
    }
    /// The same for the volume: how loud it is, and whether it is muted.
    pub fn volume(&self, sh: &Shared) -> Option<(f32, bool)> {
        let (v, mute) = sh.snap.status.volume?;
        Some((v, self.loud.map_or(mute, |c| c.0)))
    }
    pub fn switch_volume(&mut self, sh: &Shared) -> Option<bool> {
        let to = !self.volume(sh)?.1;
        self.loud = Some((to, Instant::now()));
        self.dirty = true;
        Some(to)
    }
    pub fn dots(&mut self) {
        self.more = !self.more;
        self.dirty = true;
    }
    /// The left button went down on a tray icon.
    pub fn hold(&mut self, key: (u32, u32), c: (i32, i32)) {
        self.held = Some(Held {
            key,
            from: c.0,
            now: c.0,
            moved: false,
            let_go: None,
        });
    }
    /// The left button went up: the icon that was held, and for one that was dragged the new order
    /// and whether it is hidden now.
    pub fn let_go(&mut self) -> Option<((u32, u32), Option<(Vec<String>, bool)>)> {
        let h = self.held.take()?;
        self.dirty = true;
        Some((h.key, h.moved.then(|| std::mem::take(&mut self.plan))))
    }
    pub fn click(&mut self, i: &crate::tray::Icon, right: bool, c: (i32, i32)) {
        crate::tray::click(i, right, c, &mut self.clicked);
    }

    pub fn menu(&self, i: usize, sh: &Shared) -> Vec<Entry> {
        let app = self.front.as_ref();
        let (id, name) = app.map_or((EXPLORER.to_string(), "File Explorer".to_string()), |w| {
            (w.app.clone(), w.name.clone())
        });
        let mine: Vec<&Win> = sh.snap.windows.iter().filter(|w| w.app == id).collect();
        let all: Vec<isize> = mine.iter().map(|w| w.hwnd).collect();
        let open = |l: &str, t: &str| item(l, Act::Open(t.into()));
        match i {
            0 => vec![
                open("About This PC", "ms-settings:about"),
                Entry::Line,
                open("System Settings", "ms-settings:"),
                open("Microsoft Store", "ms-windows-store:"),
                Entry::Line,
                open("Task Manager", "taskmgr.exe"),
                Entry::More {
                    label: "Windows Tools".into(),
                    rows: crate::own::tools(),
                },
                Entry::Line,
                item("Sleep", Act::Sleep),
                item("Restart", Act::Restart),
                item("Shut Down", Act::Shutdown),
                item("Lock Screen", Act::Lock),
                Entry::Line,
                item("mac larp settings", Act::Settings),
                item("quit mac larp", Act::Quit),
            ],
            1 => match app {
                Some(_) => vec![
                    item(format!("Hide {name}"), Act::Minimize(all.clone())),
                    Entry::Line,
                    item(format!("Quit {name}"), Act::Exit(all)),
                ],
                None => vec![
                    item("New Explorer Window", Act::Launch(id)),
                    open("Recycle Bin", "shell:RecycleBinFolder"),
                ],
            },
            REST => sh.cfg.own.from(self.fits),
            n => sh.cfg.own.menu(n - OWN),
        }
    }

    fn clock(sh: &Shared) -> String {
        let b = &sh.cfg.bar;
        let f = format!(
            "{}{}{}{}",
            if b.date { "%a %b %-d  " } else { "" },
            if b.clock_24h { "%H:%M" } else { "%-I:%M" },
            if b.seconds { ":%S" } else { "" },
            if b.clock_24h { "" } else { " %p" }
        );
        chrono::Local::now().format(&f).to_string()
    }

    /// Left of everything else, as wide as there is room for: right edge `x`, and the menus end at `menus`.
    fn lay_song(&mut self, sh: &Shared, x: f32, menus: f32, open: bool) {
        let b = &sh.cfg.bar;
        let Some(s) = sh
            .song
            .as_ref()
            .filter(|s| b.playing && (s.playing || b.paused || open))
        else {
            return;
        };
        let (z, h) = (zoom(sh), b.height);
        let font = gpu::font(13.0 * z);
        let words = |t: &str| {
            self.ctx
                .fonts_mut(|f| f.layout_no_wrap(t.into(), font.clone(), Color32::WHITE).size().x)
        };
        let aside = APART * z;
        let room = (x - menus - 12.0).min(aside + SONG * z * b.song);
        // A few letters say nothing.
        if room < aside + 50.0 * z {
            return;
        }
        let text = cut(&s.text, room - aside - 1.0, words);
        let wide = (aside + words(&text).ceil() + 1.0).min(room);
        self.cells.push(Cell {
            rect: egui::Rect::from_min_size(pos2(x - wide, 0.0), vec2(wide, h)),
            text,
            font,
            what: What::Playing,
            out: 1.0,
        });
    }

    /// The user's own menus, from `x` to `end` at most, on the monitor chosen for them. Those there is no room for are together in one more.
    fn lay_own(&mut self, sh: &Shared, mut x: f32, end: f32) {
        self.fits = 0;
        let here = match crate::screens::for_menus(&sh.cfg, &sh.snap.displays) {
            Some(d) => !self.main() && d.rect == sh.snap.screen,
            None => self.main(),
        };
        if !here {
            return;
        }
        let names = sh.cfg.own.names();
        let (z, h) = (zoom(sh), sh.cfg.bar.height);
        let font = gpu::font(13.5 * z);
        let ctx = self.ctx.clone();
        let words = |t: &str| ctx.fonts_mut(|f| f.layout_no_wrap(t.into(), font.clone(), Color32::WHITE).size().x);
        let names: Vec<(String, f32)> = names
            .into_iter()
            .map(|n| {
                let n = cut(&n, 220.0 * z, words);
                let wide = letters(&ctx, &n, &font).1 + 2.0 * SIDES;
                (n, wide)
            })
            .collect();
        const MORE: &str = "\u{BB}";
        let more = letters(&ctx, MORE, &font).1 + 2.0 * SIDES;
        let all: f32 = names.iter().map(|n| n.1).sum();
        let last = if x + all <= end { end } else { end - more };
        let mut cells = vec![];
        for (i, (name, wide)) in names.iter().enumerate() {
            if x + wide > last {
                if x + more <= end {
                    cells.push((MORE.to_string(), x, more, REST));
                }
                break;
            }
            cells.push((name.clone(), x, *wide, OWN + i));
            x += wide;
            self.fits = i + 1;
        }
        self.cells.extend(cells.into_iter().map(|(text, x, wide, i)| Cell {
            rect: egui::Rect::from_min_size(pos2(x, 0.0), vec2(wide, h)),
            text,
            font: font.clone(),
            what: What::Menu(i),
            out: 1.0,
        }));
    }

    /// The name of the app in front.
    fn title(&self, lowercase: bool) -> String {
        let name = self.front.as_ref().map_or("Desktop", |f| &f.name);
        if lowercase { name.to_lowercase() } else { name.into() }
    }
    fn lay(&mut self, sh: &Shared, clock: &str, player: bool) {
        let (w, h) = (self.rect.2 as f32 / self.scale, sh.cfg.bar.height);
        let z = zoom(sh);
        let mut left = vec![(String::new(), gpu::font(13.5 * z), What::Menu(0))];
        if self.named {
            left.push((self.title(sh.cfg.bar.lowercase), gpu::bold(13.5 * z), What::Menu(1)));
        }
        let (b, s) = (&sh.cfg.bar, &sh.snap.status);
        let mut right = vec![(clock.to_string(), gpu::font(13.5 * z), What::Clock)];
        if sh.cfg.control.enabled {
            right.push(("Control Center".into(), gpu::icons(15.0 * z), What::Control));
        }
        let (muted, volume) = (self.muted(sh), self.volume(sh));
        let mut icon = |t: &str, what: What| right.push((t.into(), gpu::icons(15.0 * z), what));
        let quick = || What::Keys(&[WIN, 0x41]);
        if b.search {
            icon(
                "\u{E721}",
                if sh.cfg.search.enabled {
                    What::Search
                } else {
                    What::Keys(&[WIN, 0x53])
                },
            );
        }
        if b.network {
            icon(
                match s.network {
                    Some(true) => "\u{E701}",
                    Some(false) => "\u{E839}",
                    None => "\u{F384}",
                },
                if sh.cfg.control.enabled { What::Wifi } else { quick() },
            );
        }
        if b.mic
            && let Some(m) = muted
        {
            icon(if m { "\u{F781}" } else { "\u{E720}" }, What::Mic);
        }
        if b.volume
            && let Some((v, mute)) = volume
        {
            icon(speaker(v, mute), What::Volume);
        }
        if b.battery
            && let Some((pct, ac)) = s.battery
        {
            right.push((
                match b.battery_look {
                    BatteryLook::Hidden => String::new(),
                    BatteryLook::Inside => pct.to_string(),
                    BatteryLook::Beside => format!("{pct}%"),
                },
                if b.battery_look == BatteryLook::Inside {
                    gpu::bold(10.0 * z)
                } else {
                    gpu::font(12.5 * z)
                },
                What::Battery(pct, ac),
            ));
        }
        let ctx = self.ctx.clone();
        let size =
            |t: &str, f: &FontId| ctx.fonts_mut(|x| x.layout_no_wrap(t.into(), f.clone(), Color32::WHITE).size().x);
        let before = std::mem::take(&mut self.cells);
        let mut x = 8.0;
        for (text, font, what) in left {
            let cw = if text.is_empty() {
                // The space beside it stays the same.
                34.0 + LOGO * (logo_size(sh) - 1.0)
            } else {
                letters(&ctx, &text, &font).1 + 2.0 * SIDES
            };
            // The right half belongs to the clock and the icons.
            if x + cw > w * 0.62 {
                break;
            }
            self.cells.push(Cell {
                rect: egui::Rect::from_min_size(pos2(x, 0.0), vec2(cw, h)),
                text,
                font,
                what,
                out: 1.0,
            });
            x += cw;
        }
        self.lay_own(sh, x, w * 0.62);
        let mut x = w - 8.0;
        for (text, font, what) in right {
            let cw = if what == What::Control {
                14.0 * z
            } else if let What::Battery(..) = what {
                match b.battery_look {
                    BatteryLook::Beside => size(&text, &font) + (BATTERY_GAP + BATTERY) * z,
                    BatteryLook::Inside => BATTERY_WIDE * z,
                    BatteryLook::Hidden => BATTERY * z,
                }
            } else if let Some(k) = glyph::width(&text) {
                k * font.size
            } else {
                size(&text, &font)
            } + APART * z;
            x -= cw;
            if what == What::Clock {
                self.hour = x + APART * z / 2.0 + size(before_hour(&text), &font);
            }
            self.cells.push(Cell {
                rect: egui::Rect::from_min_size(pos2(x, 0.0), vec2(cw, h)),
                text,
                font,
                what,
                out: 1.0,
            });
        }
        let menus = self
            .cells
            .iter()
            .filter(|c| matches!(c.what, What::Menu(_)))
            .map(|c| c.rect.right())
            .fold(0.0, f32::max);
        if !b.tray {
            return self.lay_song(sh, x, menus, player);
        }
        // The newest go left, and those that would run into the menus stay out.
        let hidden = |i: &usize| b.tray_hidden.contains(&sh.tray[*i].name);
        let mut all: Vec<usize> = (0..sh.tray.len()).collect();
        all.sort_by_key(|&i| {
            b.tray_order
                .iter()
                .position(|n| *n == sh.tray[i].name)
                .unwrap_or(usize::MAX)
        });
        let (mut away, mut shown): (Vec<usize>, Vec<usize>) = all.into_iter().partition(hidden);
        if let Some(h) = self.held.as_ref().filter(|h| h.moved)
            && let Some(it) = sh.tray.iter().position(|t| t.key() == h.key)
        {
            // Others make room once the pointer is past their middle; hidden ones are left of the dots.
            let at = (h.now - self.rect.0) as f32 / self.scale;
            let right_of = |w: &What| {
                before
                    .iter()
                    .find(|c| c.what == *w)
                    .is_some_and(|c| c.rect.center().x > at)
            };
            let hide = right_of(&What::Dots);
            away.retain(|&i| i != it);
            shown.retain(|&i| i != it);
            let to = if hide { &mut away } else { &mut shown };
            to.insert(to.iter().filter(|&&i| right_of(&What::Tray(i))).count(), it);
            self.plan = (
                shown.iter().chain(&away).map(|&i| sh.tray[i].name.clone()).collect(),
                hide,
            );
        }
        let mut order: Vec<What> = shown.into_iter().map(What::Tray).collect();
        if !sh.tray.is_empty() {
            order.push(What::Dots);
        }
        let (first, count) = (order.len(), away.len());
        if self.spread > 0.0 {
            order.extend(away.into_iter().map(What::Tray));
        }
        // Where the icons end, while the hidden ones are on their way as well.
        let (mut dots, mut still, mut edge) = (x, x, x);
        for (n, what) in order.into_iter().enumerate() {
            // The dots are narrower than their symbol says.
            let wide = match what {
                What::Tray(i) => {
                    let (l, r) = seen(sh.tray[i].art.as_deref());
                    16.0 * (r - l)
                }
                _ => 12.0,
            };
            let cw = (wide + APART) * z;
            x -= cw;
            if x < menus + 12.0 {
                break;
            }
            if n < first {
                (still, edge) = (x, x);
            }
            let text = if what == What::Dots { "\u{E712}" } else { "Tray" };
            if what == What::Dots {
                dots = x + cw / 2.0;
            }
            // On its way it is somewhere between the dots and its place.
            let out = if n < first {
                1.0
            } else {
                out(self.spread, n - first, count)
            };
            let at = dots + (x + cw / 2.0 - dots) * out;
            edge = edge.min(still + (x - still) * out);
            self.cells.push(Cell {
                rect: egui::Rect::from_min_size(pos2(at - cw / 2.0, 0.0), vec2(cw, h)),
                text: text.into(),
                font: gpu::icons(15.0 * z),
                what,
                out,
            });
        }
        // Always right beside them, so that all of it moves as one.
        self.lay_song(sh, edge, menus, player);
        let old = std::mem::take(&mut self.icons);
        // One without a picture keeps its place, or all after it would show their neighbour's.
        let plain = sh.cfg.bar.tray_look != TrayLook::Original;
        self.icons = sh
            .tray
            .iter()
            .map(|i| {
                i.art.clone().map(|a| {
                    let t = old
                        .iter()
                        .flatten()
                        .find(|o| Arc::ptr_eq(&o.0, &a) && o.2 == plain)
                        .map(|o| o.1.clone())
                        .unwrap_or_else(|| {
                            self.ctx.load_texture(
                                "tray",
                                if plain { Arc::new(mono(&a)) } else { a.clone() },
                                egui::TextureOptions {
                                    mipmap_mode: None,
                                    ..egui::TextureOptions::LINEAR
                                },
                            )
                        });
                    (a, t, plain)
                })
            })
            .collect();
    }

    /// Where the tray icons end, and where what is playing does.
    #[cfg(feature = "offscreen")]
    pub fn beside(&self) -> Option<(f32, f32)> {
        let song = self.cells.iter().find(|c| c.what == What::Playing)?;
        let icons = self
            .cells
            .iter()
            .filter(|c| matches!(c.what, What::Tray(_) | What::Dots));
        Some((icons.map(|c| c.rect.left()).fold(f32::MAX, f32::min), song.rect.right()))
    }
    /// It is there, but nobody sees it.
    pub fn unseen(&self, sh: &Shared) -> bool {
        sh.cfg.bar.enabled && (!self.visible || self.hidden > 0.5)
    }
    /// Shows what has come since the last step, unless that would be a second picture for one refresh.
    pub fn late(&mut self, gpu: &Gpu, sh: &Shared, c: (i32, i32)) {
        if self.dirty && !self.painted {
            self.tick(gpu, sh, 0.0, c, self.menu.clone());
        }
    }
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: (i32, i32), open: Option<Owner>) -> bool {
        (self.painted, self.menu) = (false, open.clone());
        if !self.visible {
            sh.worker.watch(self.place, worker::Live::Off);
            sh.worker.watch(self.above(), worker::Live::Off);
            return false;
        }
        if std::mem::take(&mut self.stale) {
            self.wallpaper(gpu, sh);
        }
        let (gone, (x, y, w, h)) = (self.hidden >= 1.0, self.rect);
        let covered =
            (sh.cfg.bar.hide != Hide::Never || sh.pinned || sh.snap.fullscreen) && sh.snap.covers((x, y, x + w, y + h));
        let on = c.0 >= x && c.0 < x + w;
        // Once it is on its way out it stays as long as the pointer is on it. Bringing it out takes
        // a moment at the very top, or it would get in the way of the buttons of a window there.
        let over = on && self.hidden < 1.0 && c.1 >= y && c.1 < y + h;
        // Another monitor may go on above.
        self.edge = if on && c.1 <= y && c.1 >= sh.snap.screen.1.min(y) {
            self.edge.or_else(|| Some(Instant::now()))
        } else {
            None
        };
        let edge = self.edge.is_some_and(|t| t.elapsed().as_millis() >= 200);
        let hide = (covered || sh.cfg.bar.hide == Hide::Always)
            && !over
            && !edge
            && self.held.is_none()
            && !matches!(
                open,
                Some(Owner::Bar(_) | Owner::Control | Owner::Wifi | Owner::Playing | Owner::Notes)
            );
        let hide = !sh.pinned && (hide || sh.snap.fullscreen);
        // Whatever it is that lies behind it, light text gets the same darker top as on the wallpaper. Not when the bar
        // is only on its way out: over a game that just came back that would be a flicker.
        let lit = sh.cfg.bar.text == TextColor::Light && sh.cfg.bar.surface == Surface::Clear && sh.cfg.bar.shade > 0.0;
        // Nor for a window that is only dragged into it: the wallpaper's own would break off.
        let dark_over = lit && covered && (self.over || !hide && win::in_hand().is_none());
        // An app that has the whole monitor may lie behind the one in front; what is in front stays as it is.
        let behind = sh
            .snap
            .whole_behind((x, y, x + w, y + h))
            .filter(|_| lit && !sh.snap.fullscreen && !hide && !sh.overview);
        let dark_over = dark_over || behind.is_some();
        let game = dark_over && (sh.snap.fullscreen || behind.is_some());
        if (dark_over, game) != (self.over, self.game) {
            (self.over, self.game, self.known) = (dark_over, game, false);
            if let Some(g) = self.last_seen.filter(|_| !dark_over) {
                self.glare_to = g;
            }
            self.fade.hide();
        }
        let to = hide as u8 as f32;
        let sliding = self.hidden != to;
        let skin = Skin::bar(&sh.cfg, sh.dark());
        let needs = lit || skin.sees();
        // The app may have the monitor in front, or behind the window that was just switched to.
        let whole = sh.snap.fullscreen || behind.is_some();
        let out = gone && !hide && whole && needs;
        if out && self.waits.begins() {
            // From the last time it was out, and long over.
            self.known = false;
        }
        let waits = self.waits.hold(out);
        self.hidden = if waits {
            1.0
        } else if sh.cfg.reduce_motion || (to - self.hidden).abs() < 0.002 {
            to
        } else {
            self.hidden + (to - self.hidden) * (1.0 - (-dt * crate::dock::slide(hide, sh)).exp())
        };
        let want = if self.hidden >= 1.0 && !waits {
            worker::Live::Off
        } else if Self::glances(sh) && (!covered || dark_over) {
            // The pictures of what else is behind it tell that too.
            if dark_over {
                worker::Live::Off
            } else {
                worker::Live::Glance(self.rect)
            }
        } else {
            sh.behind(&skin, self.rect)
        };
        self.glanced &= dark_over || matches!(want, worker::Live::Glance(_));
        let old = self.glare;
        self.glare = if sh.cfg.reduce_motion || (self.glare_to - old).abs() < 0.01 {
            self.glare_to
        } else {
            old + (self.glare_to - old) * (1.0 - (-dt * 9.0).exp())
        };
        let dimming = self.glare != old;
        // Coming out over a window: the screen still shows exactly what will be behind it.
        if gone
            && self.hidden < 1.0
            && (!whole || self.waits.late())
            && matches!(want, worker::Live::Windows(..))
            && let Some(px) = win::grab(x, y, w, h)
        {
            self.surface
                .set_backdrop(gpu, &worker::readable(&px, self.scene.appearance.dark));
        }
        // Nothing is there any more: don't start with the window that just left.
        if (gone || self.windowed) && matches!(want, worker::Live::Wallpaper(_)) {
            match self.plain.get(self.rect) {
                Some(px) => {
                    self.surface
                        .set_backdrop(gpu, &worker::readable(px, self.scene.appearance.dark));
                    self.dirty = true;
                }
                None if self.lively => {}
                None => self.backdrop(gpu, sh),
            }
        }
        self.windowed = matches!(want, worker::Live::Windows(..));
        if self.windowed {
            self.plain.covered();
        }
        sh.worker.watch(self.place, want);
        if self.through != (self.hidden >= 0.5) {
            self.through = !self.through;
            win::set_chrome(self.hwnd, self.through);
        }

        if let Some(h) = &mut self.held {
            if c.0 != h.now {
                h.now = c.0;
                h.moved |= (c.0 - h.from).abs() as f32 > 5.0 * self.scale;
                self.dirty |= h.moved;
            }
            // The button went up without us hearing of it.
            h.let_go = if win::mouse_down() {
                None
            } else {
                h.let_go.or_else(|| Some(Instant::now()))
            };
            if h.let_go.is_some_and(|t| t.elapsed().as_millis() > 600) {
                self.held = None;
                self.dirty = true;
            }
        }
        // Windows is asked twice a second; an answer from before the click must not flip it back.
        let told = |c: Option<(bool, Instant)>, now: Option<bool>| {
            c.is_some_and(|(m, t)| t.elapsed().as_millis() > 300 && now == Some(m) || t.elapsed().as_millis() > 4500)
        };
        if told(self.mic, sh.snap.status.mic) {
            (self.mic, self.dirty) = (None, true);
        }
        if told(self.loud, sh.snap.status.volume.map(|v| v.1)) {
            (self.loud, self.dirty) = (None, true);
        }
        // On the way out over an app that has the screen for itself again, the darker top is the first to go: put back
        // over it, or kept until the very last bit, it would only flicker there.
        let leaves = hide && sh.snap.fullscreen;
        self.spent = leaves && (self.spent || self.fade.above_app());
        let ends = self.spent || leaves && self.hidden > 0.9;
        // Light text that was chosen has to be readable on a bright wallpaper.
        let shade = if !ends
            && sh.cfg.bar.text == TextColor::Light
            && sh.cfg.bar.surface == Surface::Clear
            && (!covered || dark_over)
        {
            self.glare * (1.0 - self.hidden) * sh.cfg.bar.shade / fade::BLACK
        } else {
            0.0
        };
        let slid = self.hidden * (sh.cfg.bar.height + 2.0);
        if self.long.1.is_none_or(|t| t.elapsed().as_secs() >= 3) {
            self.long = (win::no_icons(), Some(Instant::now()));
        }
        let strip = self.strip();
        sh.worker.watch(
            self.above(),
            if let Some(app) = behind {
                worker::Live::Windows(strip, vec![app])
            } else if dark_over && (self.hidden < 1.0 || waits) {
                sh.seen(strip)
            } else {
                worker::Live::Off
            },
        );
        // Coming out over a window: the screen still shows exactly what will be behind it. Not over an app that has the
        // whole screen, where a copy may be old: there the app's own picture tells how bright it is.
        if dark_over
            && behind.is_none()
            && gone
            && !sh.snap.fullscreen
            && self.hidden < 1.0
            && let Some(px) = win::grab(x, y, w, h)
        {
            self.measure(&px);
            (self.glare, self.known) = (self.glare_to, true);
        }
        // It comes and goes softly, not from one picture to the next.
        let there = shade > 0.0 && (self.known || !dark_over);
        let veil = self.veil;
        self.veil = if !there {
            0.0
        } else if sh.cfg.reduce_motion {
            1.0
        } else {
            (self.veil + dt * sh.cfg.speed / VEIL).min(1.0)
        };
        let veiling = self.veil != veil;
        let soft = self.veil * self.veil * (3.0 - 2.0 * self.veil);
        // On a dark top the text needs no shadow. That goes as the top comes, or the text would seem to jump.
        let under = 1.0 - (shade * soft / 0.1).min(1.0);
        let behind_it = if let Some(app) = behind {
            vec![app]
        } else if dark_over {
            sh.snap
                .over_all((strip.0, strip.1, strip.0 + strip.2, strip.1 + strip.3))
        } else {
            vec![]
        };
        self.fade.show(
            strip,
            self.scale,
            sh.cfg.bar.height,
            shade * soft,
            slid,
            behind
                .map(|b| fade::Over::Above(b.0))
                .or(dark_over.then_some(fade::Over::Below(self.hwnd))),
            &behind_it,
        );
        let now = (Self::clock(sh), self.hit(c), open);
        let to = self.more as u8 as f32;
        let spreading = self.spread != to;
        if spreading {
            self.spread = if sh.cfg.reduce_motion {
                to
            } else {
                (self.spread + (to - self.spread).signum() * dt / 0.32).clamp(0.0, 1.0)
            };
        }
        let moving = gpu::flow(&mut self.scene, dt) || sliding || spreading || dimming || veiling;
        if !(self.dirty || moving || now != self.last) {
            return false;
        }
        // By whole pixels: text and symbols are put on those one by one, and would settle one after the other.
        let up = vec2(0.0, -(slid * self.scale).round() / self.scale);
        if let Some(g) = self.glass {
            self.scene
                .place(g, Self::slab(self.rect.2 as f32 / self.scale, sh.cfg.bar.height + up.y));
        }
        self.lay(sh, &now.0, now.2 == Some(Owner::Playing));
        // Without glass the text would be lost over a window, so it gets something to stand on.
        let clear = sh.cfg.bar.surface == Surface::Clear;
        // Over a full-screen app it is only a guest, and as clear as ever.
        let solid = covered && clear && !lit && !sh.snap.fullscreen;
        let dark_text = match (sh.cfg.bar.text, skin.kind) {
            (TextColor::Light, _) => false,
            (TextColor::Dark, _) => true,
            (_, Surface::Clear) if !solid => self.bright > 0.59,
            (_, Surface::Tinted) => self.bright + (skin::brightness(skin.rgb) - self.bright) * skin.strength > 0.59,
            _ => !skin.dark,
        };
        let ink = if dark_text {
            Color32::from_gray(15)
        } else {
            Color32::WHITE
        };
        // The icon being dragged, where it is, and whether it would be hidden there.
        let drag = self.held.as_ref().filter(|h| h.moved).and_then(|h| {
            Some((
                sh.tray.iter().position(|t| t.key() == h.key)?,
                (h.now - self.rect.0) as f32 / self.scale,
                self.plan.1,
            ))
        });
        let paint = match sh.cfg.bar.tray_look {
            TrayLook::Mono => ink,
            TrayLook::Tint => {
                let [r, g, b] = sh.cfg.bar.tray_rgb;
                Color32::from_rgb(r, g, b)
            }
            TrayLook::Original => Color32::WHITE,
        };
        // `solid` is how much of it shows, `0..=1`.
        let tray = |p: &egui::Painter, i: usize, m: egui::Pos2, solid: f32, size: f32| {
            let tint = paint.gamma_multiply(solid);
            let s = self.scale;
            let (snap, side) = (|v: f32| (v * s).round() / s, (16.0 * zoom(sh) * s).round() / s * size);
            let snap = |v: f32| if size < 1.0 { v } else { snap(v) };
            // Until its picture is there, any app's symbol.
            let Some(Some((a, t, _))) = self.icons.get(i) else {
                p.text(m, egui::Align2::CENTER_CENTER, "\u{ECAA}", gpu::icons(side * 0.9), tint);
                return;
            };
            let (l, r) = seen(Some(a));
            p.image(
                t.id(),
                egui::Rect::from_min_size(
                    pos2(snap(m.x - side * (l + r) / 2.0), snap(m.y - side / 2.0)),
                    vec2(side, side),
                ),
                egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                tint,
            );
        };
        let names = self.cells.iter().filter(|c| matches!(c.what, What::Menu(_)));
        let small = all_small(names.map(|c| c.text.as_str()));
        let out = gpu::paint_frame(&self.ctx, self.surface.size(), self.scale, |p| {
            if solid {
                p.rect_filled(
                    egui::Rect::from_min_size(
                        pos2(0.0, up.y),
                        vec2(self.rect.2 as f32 / self.scale, sh.cfg.bar.height),
                    ),
                    0.0,
                    if dark_text {
                        Color32::from_gray(243)
                    } else {
                        Color32::from_gray(28)
                    }
                    .gamma_multiply(0.94),
                );
            }
            for (i, c) in self.cells.iter().enumerate() {
                let rect = c.rect.translate(up);
                let opened = matches!((&c.what, &now.2), (What::Menu(a), Some(Owner::Bar(b))) if a == b)
                    || (c.what == What::Control && now.2 == Some(Owner::Control))
                    || (c.what == What::Wifi && now.2 == Some(Owner::Wifi))
                    || (c.what == What::Search && now.2 == Some(Owner::Search))
                    || (c.what == What::Clock && now.2 == Some(Owner::Notes))
                    || (c.what == What::Playing && now.2 == Some(Owner::Playing));
                let target = c.what == What::Dots && (self.more || drag.is_some_and(|d| d.2));
                let opened = opened || target;
                if opened || now.1 == Some(i) && drag.is_none() {
                    p.rect_filled(
                        rect.shrink2(vec2(1.0, 2.5)),
                        7.0,
                        ink.gamma_multiply(if opened {
                            crate::skin::marks().bar_open
                        } else {
                            crate::skin::marks().bar_pointed
                        }),
                    );
                }
                let m = rect.center();
                if c.text.is_empty() && matches!(c.what, What::Menu(_)) {
                    // On whole pixels, or a picture this small turns blurry.
                    let (s, z) = (self.scale, logo_size(sh));
                    let snap = |v: f32| (v * s).round() / s;
                    if let Some(t) = &self.logo {
                        let side = (LOGO * z * s).round() / s;
                        let r = egui::Rect::from_min_size(
                            pos2(snap(m.x - side / 2.0), snap(m.y - side / 2.0)),
                            vec2(side, side),
                        );
                        p.image(
                            t.id(),
                            r,
                            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            if sh.cfg.bar.logo_white { ink } else { Color32::WHITE },
                        );
                    } else {
                        // The Windows 11 logo.
                        let (tile, gap) = (snap(6.5 * z), snap(z).max(1.0 / s));
                        let at = pos2(snap(m.x - tile - gap / 2.0), snap(m.y - tile - gap / 2.0));
                        for (i, j) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                            p.rect_filled(
                                egui::Rect::from_min_size(at + vec2(i, j) * (tile + gap), vec2(tile, tile)),
                                0.0,
                                ink,
                            );
                        }
                    }
                } else if let What::Tray(i) = c.what {
                    if drag.is_none_or(|d| d.0 != i) {
                        tray(p, i, m, c.out, 0.5 + 0.5 * c.out);
                    }
                } else if let What::Battery(pct, charging) = c.what {
                    let (z, right) = (zoom(sh), rect.right() - APART * zoom(sh) / 2.0);
                    let back = if dark_text {
                        Color32::WHITE
                    } else {
                        Color32::from_gray(20)
                    };
                    let look = sh.cfg.bar.battery_look;
                    if look == BatteryLook::Beside {
                        let write = |down: f32, color: Color32| {
                            let at = pos2(right - (BATTERY + BATTERY_GAP) * z, m.y + down);
                            p.text(at, Align2::RIGHT_CENTER, &c.text, c.font.clone(), color);
                        };
                        if !dark_text && clear && !solid && under > 0.0 {
                            write(0.8, Color32::from_black_alpha((90.0 * under) as u8));
                        }
                        write(0.0, ink);
                    }
                    let number = (look == BatteryLook::Inside).then_some((c.text.as_str(), &c.font));
                    battery(p, pos2(right, m.y), z, (pct, charging), number, (ink, back));
                } else if c.what == What::Playing {
                    let z = zoom(sh);
                    // Paused, it steps back a little, at once; any fainter it is lost on a bright wallpaper.
                    let on = match sh.song.as_ref().is_some_and(|s| s.playing) {
                        true => 1.0,
                        false => 0.94 - 0.09 * under,
                    };
                    let room = rect.width() - APART * z;
                    let write = |down: f32, color: Color32| {
                        let mut job = egui::text::LayoutJob::simple_singleline(c.text.clone(), c.font.clone(), color);
                        job.wrap = egui::text::TextWrapping::truncate_at_width(room + 1.0);
                        let g = p.layout_job(job);
                        p.galley(
                            pos2(rect.left() + APART * z / 2.0, m.y - g.size().y / 2.0 + down),
                            g,
                            color,
                        );
                    };
                    if !dark_text && clear && !solid && under > 0.0 {
                        write(0.8, Color32::from_black_alpha((90.0 * under) as u8));
                    }
                    write(0.0, ink.gamma_multiply(on));
                } else if c.what == What::Control {
                    // Two switches, one on and one off.
                    let z = zoom(sh);
                    for (y, on) in [(-3.9, true), (3.9, false)] {
                        let r = egui::Rect::from_center_size(m + vec2(0.0, y * z), vec2(14.0, 6.0) * z);
                        let (k, line) = (
                            pos2(if on { r.right() - 3.0 * z } else { r.left() + 3.0 * z }, r.center().y),
                            1.2 * z,
                        );
                        p.rect_stroke(r, 3.0 * z, (line, ink), egui::StrokeKind::Inside);
                        p.circle_filled(k, 3.0 * z, ink);
                    }
                } else {
                    let write = |at: egui::Pos2, color| {
                        if matches!(c.what, What::Menu(_)) {
                            let s = self.scale;
                            let up = if small {
                                (0.07 * c.font.size * s).round() / s
                            } else {
                                0.0
                            };
                            let g = p.layout_no_wrap(c.text.clone(), c.font.clone(), color);
                            let x = ((rect.left() + SIDES) * s).round() / s - letters(&self.ctx, &c.text, &c.font).0;
                            p.galley(pos2(x, at.y - g.size().y / 2.0 - up), g, color)
                        } else if glyph::width(&c.text).is_some() {
                            glyph::icon(p, at, &c.text, c.font.size, color)
                        } else {
                            p.text(at, Align2::CENTER_CENTER, &c.text, c.font.clone(), color);
                        }
                    };
                    if !dark_text && clear && !solid && under > 0.0 {
                        write(m + vec2(0.0, 0.8), Color32::from_black_alpha((90.0 * under) as u8));
                    }
                    write(m, ink);
                }
            }
            if let Some((i, x, hide)) = drag {
                tray(
                    p,
                    i,
                    pos2(x, sh.cfg.bar.height / 2.0 + up.y),
                    if hide { 0.51 } else { 1.0 },
                    1.0,
                );
            }
        });
        self.last = now;
        let slab = Self::slab(self.rect.2 as f32 / self.scale, sh.cfg.bar.height + up.y);
        let plate: Vec<Plate> = Plate::new(
            egui::Rect::from_min_size(pos2(slab.x, slab.y), vec2(slab.width, slab.height)),
            0.0,
            skin,
            1.0,
        )
        .into_iter()
        .collect();
        self.painted = true;
        self.dirty = !self
            .surface
            .paint(gpu, &self.ctx, out, &self.scene, self.scale, &plate, &[]);
        moving || self.dirty
    }
    pub fn close(&mut self) {
        win::unreserve(self.hwnd, &mut self.reserved);
    }
    /// Explorer started anew and knows nothing of our space.
    pub fn forgotten(&mut self) {
        self.reserved = false;
        // The new desktop may lie over it.
        self.fade.hide();
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Bar {
    /// How far it is hidden, whether it is there at all, and its window.
    pub fn look(&self) -> (f32, bool, (i32, i32, i32, i32)) {
        (self.hidden, self.visible, self.rect)
    }
    /// Where the letters of each name on the left side begin and end, in pixels.
    pub fn names_at(&self) -> Vec<(f32, f32)> {
        let names = self.cells.iter().filter(|c| matches!(c.what, What::Menu(1..)));
        let at = |c: &Cell| {
            let x = c.rect.left() + SIDES;
            (
                x * self.scale,
                (x + letters(&self.ctx, &c.text, &c.font).1) * self.scale,
            )
        };
        names.map(at).collect()
    }
    /// What is on it, and the middle of each on the screen.
    pub fn titles(&self) -> Vec<String> {
        if self.named {
            vec![self.front.as_ref().map_or("Desktop".into(), |f| f.name.clone())]
        } else {
            vec![]
        }
    }
    /// The user's own menus in it, and where they are.
    pub fn menus_there(&self) -> Vec<(String, i32, i32)> {
        let own = |c: &&Cell| matches!(c.what, What::Menu(OWN..));
        self.cells
            .iter()
            .filter(own)
            .map(|c| {
                let m = c.rect.center() * self.scale;
                (c.text.clone(), self.rect.0 + m.x as i32, self.rect.1 + m.y as i32)
            })
            .collect()
    }
    pub fn things(&self) -> Vec<(String, i32, i32)> {
        self.cells
            .iter()
            .filter(|c| c.out > 0.7)
            .map(|c| {
                let name = match c.what {
                    What::Menu(0) => "logo",
                    What::Menu(1) => "app",
                    What::Menu(_) => "menu",
                    What::Keys(_) => "keys",
                    What::Control => "control",
                    What::Wifi => "wifi",
                    What::Mic => "mic",
                    What::Volume => "volume",
                    What::Tray(_) => "tray",
                    What::Dots => "dots",
                    What::Search => "search",
                    What::Clock => "clock",
                    What::Playing => "playing",
                    What::Battery(..) => "battery",
                };
                (
                    name.to_string(),
                    self.rect.0 + (c.rect.center().x * self.scale) as i32,
                    self.rect.1 + (c.rect.center().y * self.scale) as i32,
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_small_letters_are_moved_up() {
        let is = |t: &[&str]| all_small(t.iter().copied());
        assert!(is(&["", "google chrome", "essentials", "\u{BB}"]) && is(&["\u{E9}t\u{E9}"]));
        assert!(!is(&["google chrome", "Essentials"]) && !is(&["7-zip"]) && !is(&["\u{BB}"]) && !is(&[]));
        // Neither small nor capital.
        assert!(!is(&["\u{8A2D}\u{5B9A}"]));
    }
    #[test]
    fn a_name_is_as_wide_as_its_letters() {
        let ctx = gpu::mac_context();
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        for t in ["google chrome", "essentials", "Websites", "jf"] {
            let (font, wide) = (gpu::font(13.5), letters(&ctx, t, &gpu::font(13.5)).1);
            let all = ctx.fonts_mut(|f| f.layout_no_wrap(t.into(), font, Color32::WHITE).size().x);
            assert!(wide.fract() == 0.0 && (wide - all).abs() < 4.0, "{t}: {wide} of {all}");
        }
    }
    #[test]
    fn long_names_end_after_a_letter() {
        let cut = |name: &str, room: usize| super::cut(name, room as f32, |t| t.chars().count() as f32);
        let name = "USHER – DJ Got Us Fallin' In Love (feat. Pitbull)";
        for room in 34..=36 {
            assert_eq!(cut(name, room), "USHER – DJ Got Us Fallin' In Love…");
        }
        assert_eq!(cut(name, 33), "USHER – DJ Got Us Fallin' In Lov…");
        assert_eq!(cut(name, 49), name);
        assert_eq!(cut("日本語の曲名", 4), "日本語…");
        assert_eq!((cut("Some", 0).as_str(), cut("", 0).as_str()), ("…", ""));
    }
    #[test]
    fn tray_icons_in_one_color_keep_their_marks() {
        let (dark, light, none) = (
            egui::Color32::from_rgb(20, 40, 120),
            egui::Color32::from_rgb(240, 240, 250),
            egui::Color32::TRANSPARENT,
        );
        let icon = |f: &dyn Fn(usize, usize) -> egui::Color32| {
            egui::ColorImage::new([32, 32], (0..1024).map(|i| f(i % 32, i / 32)).collect())
        };
        let marks = super::mono(&icon(&|x, y| {
            if x < 4 {
                none
            } else if (12..20).contains(&x) && y > 8 {
                light
            } else {
                dark
            }
        }));
        let at = |i: &egui::ColorImage, x: usize| i.pixels()[16 * 32 + x];
        assert!(
            marks
                .pixels()
                .iter()
                .all(|p| p.r() == p.a() && p.g() == p.a() && p.b() == p.a()),
            "no color is left"
        );
        assert!(
            at(&marks, 1).a() == 0 && at(&marks, 15).a() > 240 && (60..110).contains(&at(&marks, 26).a()),
            "{:?}",
            (at(&marks, 15), at(&marks, 26))
        );
        // Of one color, however dark: a plain solid shape.
        assert!(
            super::mono(&icon(&|x, _| if x < 16 { dark } else { none }))
                .pixels()
                .iter()
                .enumerate()
                .all(|(i, p)| p.a() == if i % 32 < 16 { 255 } else { 0 })
        );
    }
    /// Saves what the icons of some programs look like; opens nothing.
    #[test]
    #[ignore = "makes a picture to look at"]
    fn mono_sheet() {
        const ACROSS: u32 = 16;
        let mut out = image::RgbaImage::from_pixel(ACROSS * 72, 900, image::Rgba([28, 32, 38, 255]));
        for (k, (name, c)) in crate::tray::pictures()
            .into_iter()
            .take(ACROSS as usize * 4)
            .enumerate()
        {
            let (k, m) = (k as u32, super::mono(&c));
            println!("{k} {name}");
            for (row, (pic, tint)) in [(&*c, [255u32; 3]), (&m, [255; 3]), (&m, [120, 180, 255])]
                .into_iter()
                .enumerate()
            {
                for y in 0..64u32 {
                    for x in 0..64u32 {
                        let p = pic.pixels()[(y / 2 * 32 + x / 2) as usize];
                        let o = out.get_pixel_mut(k % ACROSS * 72 + 4 + x, k / ACROSS * 225 + row as u32 * 72 + 4 + y);
                        for (n, v) in [p.r(), p.g(), p.b()].into_iter().enumerate() {
                            o.0[n] =
                                (v as u32 * tint[n] / 255 + o.0[n] as u32 * (255 - p.a() as u32) / 255).min(255) as u8;
                        }
                    }
                }
            }
        }
        out.save(std::env::var("SHEET").unwrap()).unwrap();
    }
    use super::*;
    #[test]
    fn a_new_order_keeps_the_place_of_programs_that_are_closed() {
        let v = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(reorder(&v("a closed b c"), &v("c a b")), v("c closed a b"));
        assert_eq!(reorder(&[], &v("b a")), v("b a"));
        assert_eq!(reorder(&v("a"), &v("new a")), v("new a"));
    }
    #[test]
    fn empty_edges_of_an_icon_do_not_count() {
        let mut px = vec![Color32::TRANSPARENT; 64];
        for y in 2..5 {
            for x in 2..6 {
                px[y * 8 + x] = Color32::WHITE;
            }
        }
        assert_eq!(seen(Some(&egui::ColorImage::new([8, 8], px))), (0.25, 0.75));
        assert_eq!(
            seen(Some(&egui::ColorImage::filled([8, 8], Color32::TRANSPARENT))),
            (0.0, 1.0)
        );
    }
    #[test]
    fn hidden_icons_come_out_one_after_the_other() {
        for n in 1..9 {
            assert!(
                (0..n).all(|k| out(0.0, k, n) == 0.0 && out(1.0, k, n) == 1.0),
                "all in, then all out"
            );
            assert!((1..n).all(|k| out(0.4, k, n) < out(0.4, k - 1, n)), "the nearest first");
        }
    }
}
