// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The dock: layout, magnification, input and drawing.
use crate::clear::BLEED;
use crate::config::{Config, DockCfg, Hide, Pin, Surface};
use crate::gpu::{self, GlassSurface, Gpu, Pane, Plate};
use crate::skin::Skin;
use crate::win::{self, App};
use crate::worker::{self, Icon, Live, Snapshot, TRASH, TRASH_FULL};
use egui::{Color32, TextureHandle, pos2, vec2};
use liquid_rust::{Glass, GlassId, Material, Rect, Scene, Shape, Spring};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use winit::window::Window;

/// What every surface needs to know.
pub struct Shared {
    pub cfg: Config,
    pub snap: Snapshot,
    pub apps: Vec<App>,
    /// None while loading or when an app has no icon.
    pub icons: HashMap<String, Option<Icon>>,
    pub worker: worker::Worker,
    /// Our settings window, or 0.
    pub settings: isize,
    /// Other monitors whose menu bar names the app in front when it is there.
    pub bars: Vec<worker::Area>,
    /// Switches things for the Control Center.
    pub system: std::sync::mpsc::Sender<crate::system::Cmd>,
    pub links: std::sync::mpsc::Sender<crate::links::Ask>,
    pub wallpaper: Option<Arc<image::RgbaImage>>,
    pub tray: Vec<crate::tray::Icon>,
    pub badges: Vec<Badge>,
    pub song: Option<Song>,
    /// The Windows key has brought out the menu bar and the dock, and they stay until it is pressed again.
    pub pinned: bool,
    /// When it was, so that they can slide away over a full-screen app too.
    pub leaves: Option<std::time::Instant>,
    /// They were out over a full-screen app, and one is on the way to another window since then. They stay for it.
    pub parting: Option<std::time::Instant>,
    /// An app fills a screen, and nothing may disturb it.
    pub quiet: bool,
    /// All windows are shown at once, and the desktop covers the real ones: glass has only that behind it.
    pub overview: bool,
}
/// What the menu bar says is playing.
#[derive(Clone, PartialEq)]
pub struct Song {
    pub text: String,
    pub playing: bool,
}
/// What a program shows on its button in the taskbar, such as the number of unread messages.
pub struct Badge {
    pub window: isize,
    pub app: String,
    pub art: Arc<egui::ColorImage>,
}
impl Shared {
    /// A full-screen app has the screen for itself.
    pub fn full(&self) -> bool {
        self.snap.fullscreen && !self.pinned
    }
    /// The bar and the dock are gone for it. They have a moment to slide away first; everything else goes at once.
    pub fn cleared(&self) -> bool {
        self.full() && self.leaves.is_none()
    }
    /// What the live picture behind glass at this place (left, top, width, height) has to show.
    pub fn behind(&self, skin: &Skin, r: (i32, i32, i32, i32)) -> Live {
        if !skin.sees() {
            return Live::Off;
        }
        self.seen(r)
    }
    /// The same whatever it is made of.
    pub fn seen(&self, r: (i32, i32, i32, i32)) -> Live {
        let a = (r.0, r.1, r.0 + r.2, r.1 + r.3);
        let w = self.through(a);
        if w.is_empty() {
            Live::Wallpaper(r)
        } else {
            Live::Windows(r, w)
        }
    }
    /// The windows glass here (left, top, right, bottom) shows, from the back to the front: those of the apps and our own settings.
    pub fn through(&self, a: worker::Area) -> Vec<worker::Place> {
        if self.overview {
            return vec![];
        }
        let mut w = self.snap.over_all(a);
        // The list of windows may be a moment older than the app that has the whole screen.
        if w.is_empty() && self.snap.fullscreen {
            let h = crate::search::in_front(self.snap.foreground);
            let whole = |f: &worker::Area| f.0 <= a.0 && f.1 <= a.1 && f.2 >= a.2 && f.3 >= a.3;
            w.extend(win::frame(h).filter(whole).map(|f| (h, f)));
        }
        let Some(f) = Some(self.settings).filter(|&h| h != 0).and_then(win::frame) else {
            return w;
        };
        if f.0 >= a.2 || f.2 <= a.0 || f.1 >= a.3 || f.3 <= a.1 {
            return w;
        }
        worker::among(w, (self.settings, f), &win::above(self.settings), a)
    }
    pub fn dark(&self) -> bool {
        match self.cfg.theme {
            crate::config::Theme::Auto => self.snap.dark,
            crate::config::Theme::Dark => true,
            crate::config::Theme::Light => false,
        }
    }
    pub fn icon(&mut self, id: &str) -> Option<&Icon> {
        if !self.icons.contains_key(id) {
            self.icons.insert(id.into(), None);
            self.worker.request_icon(id, self.cfg.dock.art());
        }
        self.icons[id].as_ref()
    }
    pub fn pins(&self) -> &[Pin] {
        self.cfg.pins.as_deref().unwrap_or_default()
    }
}

/// How fast the dock and the menu bar slide away and back.
const SLIDE: f32 = 21.0;
/// How fast right now: twice that out of the way of an app that has the whole screen.
pub fn slide(hide: bool, sh: &Shared) -> f32 {
    let quick = if hide && sh.snap.fullscreen { 2.0 } else { 1.0 };
    SLIDE * quick * sh.cfg.speed
}

#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    App {
        id: String,
        name: String,
        pinned: bool,
        running: bool,
    },
    Separator,
    Trash,
}
impl Item {
    fn key(&self) -> &str {
        match self {
            Item::App { id, .. } => id,
            Item::Trash => TRASH,
            Item::Separator => "",
        }
    }
}

pub enum Click {
    Open(Item),
    Menu(Item, (i32, i32)),
}

/// One hop of an icon, in seconds.
const HOP: f32 = 0.42;
/// An icon that jumps while its app starts.
struct Hop {
    from: Instant,
    until: Option<f32>,
}
/// When it may stop: at the end of the hop it is in, and never before the second one.
fn landing(t: f32) -> f32 {
    (t / HOP).ceil().max(2.0) * HOP
}

/// Over an app that has the whole screen, the bar and the dock come out once there is a picture of it. A copy of the
/// screen wouldn't do: Windows may still have the desktop in it, with the bar and the dock as they were there.
#[derive(Default)]
pub struct Waits {
    since: Option<Instant>,
    came: bool,
}
impl Waits {
    /// Whether to stay away for now. `out` is that it is all gone and is to come out over such an app.
    pub fn hold(&mut self, out: bool) -> bool {
        if !out {
            *self = Self::default();
            return false;
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        !self.came && since.elapsed().as_millis() < 250
    }
    /// Whether it hasn't waited yet.
    pub fn begins(&self) -> bool {
        self.since.is_none()
    }
    /// The picture is there.
    pub fn came(&mut self) {
        self.came |= self.since.is_some();
    }
    /// It didn't come in time. By now that app is on the screen, so a copy of that has to do.
    pub fn late(&self) -> bool {
        self.since.is_some() && !self.came
    }
}

struct Drag {
    id: String,
    from: (f32, f32),
    moved: bool,
}

pub struct Dock {
    pub window: Arc<Window>,
    pub hwnd: isize,
    /// Its live picture.
    place: worker::Glass,
    surface: GlassSurface,
    ctx: egui::Context,
    scene: Scene,
    bar: GlassId,
    tip: Option<(GlassId, String)>,
    textures: HashMap<(String, usize), TextureHandle>,
    /// The pictures of the badges that are up.
    badges: Vec<(Arc<egui::ColorImage>, bool, egui::TextureHandle)>,
    /// Shapes of the glass under clear icons that have a background.
    shapes: HashMap<(String, usize), Option<wgpu::BindGroup>>,
    items: Vec<Item>,
    /// The keyboard is on the icon that the pointer seems to be on.
    pub led: bool,
    /// Window rectangle on screen, px.
    pub rect: (i32, i32, i32, i32),
    scale: f32,
    reserved: bool,
    /// How much of the screen it keeps free, px.
    thick: i32,
    through: bool,
    visible: bool,
    mag: f32,
    /// 0 shown, 1 slid off the screen by auto-hide.
    hidden: f32,
    /// Windows were behind it the last time it looked.
    windowed: bool,
    waits: Waits,
    plain: worker::Plain,
    /// The glass has a live picture, which the still wallpaper never replaces.
    lively: bool,
    mouse: (f32, f32),
    over: bool,
    slots: Vec<(f32, f32)>,
    /// What `slots` belong to, and how far each is still from its place after icons came or went. The same for both ends of the dock.
    keys: Vec<String>,
    at: Vec<(String, f32)>,
    shift: Vec<f32>,
    ends: [f32; 2],
    /// Apps that aren't pinned, in the order they came: since when their window is there, and when it was last seen.
    guests: Vec<Guest>,
    bounces: HashMap<String, Hop>,
    drag: Option<Drag>,
    dirty: bool,
    /// Drawn for the coming refresh already.
    painted: bool,
    /// Whether its menu was open then.
    menu: bool,
    /// Previews of an app's windows are open over it: it stays, without its name labels.
    pub peeking: bool,
}

/// Positions (centre, width) after magnification. The dock is stretched around the cursor like
/// rubber, always by the same amount in all: the point under the cursor stays under it, and icons
/// it doesn't reach hold perfectly still while it moves. (Sizing each icon by itself makes the
/// whole dock a little wider and narrower with every icon passed, which shakes those far away.)
pub fn layout(widths: &[f32], gap: f32, center: f32, mouse: f32, zoom: f32, range: f32) -> Vec<(f32, f32)> {
    use std::f32::consts::PI;
    let total: f32 = widths.iter().map(|w| w + gap).sum();
    let left = center - total / 2.0;
    let m = mouse.clamp(left, left + total.max(0.0));
    let icon = widths.iter().copied().fold(1.0, f32::max);
    // Averaged over an icon the stretch is a little less than at its peak; made up for, so that
    // the icon in the middle gets exactly as large as it should.
    let h = ((icon + gap) / 2.0 / range).min(1.0);
    let extra = (zoom - 1.0) * icon / (icon + gap) / (0.5 + (PI * h).sin() / (2.0 * PI * h));
    let to = |x: f32| {
        let d = ((x - m) / range).clamp(-1.0, 1.0);
        x + extra * range * (d / 2.0 + (PI * d).sin() / (2.0 * PI))
    };
    let mut x = left;
    widths
        .iter()
        .map(|w| {
            let (a, b) = (to(x), to(x + w + gap));
            x += w + gap;
            ((a + b) / 2.0, b - a - gap)
        })
        .collect()
}

const TIP_H: f32 = 28.0;

struct Guest {
    id: String,
    name: String,
    since: Instant,
    seen: Instant,
}
/// Windows that are only there for a moment don't get an icon, and one that is replaced by another doesn't lose it.
const SETTLE: f32 = 0.8;
impl Guest {
    fn shows(&self) -> bool {
        self.since.elapsed().as_secs_f32() >= SETTLE
    }
}
/// The two lines have names of their own, or each would slide in from the place of the other.
fn separator(next: Option<&Item>) -> &'static str {
    if next == Some(&Item::Trash) { "|bin" } else { "|apps" }
}
/// How far icons that were at `old` are from their new places. Those that weren't there move along with the one before them.
fn shifts(old: &[(String, f32)], new: &[(String, f32)]) -> Vec<f32> {
    let find = |k: &str| old.iter().find(|o| o.0 == k).map(|o| o.1);
    let first = new.iter().find_map(|n| find(&n.0).map(|x| x - n.1)).unwrap_or(0.0);
    let mut last = first;
    new.iter()
        .map(|(k, x)| {
            if let Some(o) = find(k) {
                last = o - x;
            }
            last
        })
        .collect()
}

impl Dock {
    /// `monitor` is 0 for the main one.
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize, monitor: u8) -> Self {
        let mut scene = Scene::new();
        scene.appearance.adapt_to_content = false;
        let bar = scene.add(Glass::new(Rect::new(0.0, 0.0, 100.0, 60.0)).material(Material::clear_bar()));
        let ctx = gpu::context();
        Self {
            place: worker::Glass::Dock(monitor),
            surface: GlassSurface::new(gpu, window.clone()).warm(gpu, &ctx, win::scale(&window) as f32),
            scale: win::scale(&window) as f32,
            window,
            hwnd,
            ctx,
            scene,
            bar,
            tip: None,
            textures: HashMap::new(),
            badges: vec![],
            shapes: HashMap::new(),
            items: vec![],
            led: false,
            rect: (0, 0, 1, 1),
            reserved: false,
            thick: 0,
            through: false,
            visible: false,
            mag: 0.0,
            hidden: 0.0,
            windowed: false,
            waits: Default::default(),
            plain: Default::default(),
            lively: false,
            mouse: (0.0, 0.0),
            over: false,
            slots: vec![],
            keys: vec![],
            at: vec![],
            shift: vec![],
            ends: [0.0; 2],
            guests: vec![],
            bounces: HashMap::new(),
            drag: None,
            dirty: true,
            painted: false,
            menu: false,
            peeking: false,
        }
    }

    pub fn mark(&mut self) {
        self.dirty = true;
    }
    pub fn forget_icons(&mut self) {
        self.textures.clear();
        self.shapes.clear();
        self.dirty = true;
    }
    /// An app has another icon than before.
    pub fn new_icon(&mut self, id: &str) {
        self.textures.retain(|(k, _), _| k != id);
        self.shapes.retain(|(k, _), _| k != id);
        self.dirty = true;
    }
    pub fn bounce(&mut self, id: &str) {
        self.bounces.insert(
            id.into(),
            Hop {
                from: Instant::now(),
                until: None,
            },
        );
    }

    /// Sizes and places the window; call after any setting or screen change.
    pub fn arrange(&mut self, gpu: &Gpu, sh: &Shared) {
        self.scale = win::scale(&self.window) as f32;
        let s = win::screen();
        let d = &self.fit(&sh.cfg.dock, s.right - s.left);
        let on = d.enabled && !sh.cleared();
        if d.enabled {
            // The badges come from there.
            sh.worker.tray();
        }
        let bottom = if d.enabled && d.hide == Hide::Never {
            self.thick = self.thickness(d);
            win::reserve(self.hwnd, win::Edge::Bottom, self.thick, &mut self.reserved).bottom
        } else {
            win::unreserve(self.hwnd, &mut self.reserved);
            win::floor()
        };
        // Room for its full size: with many apps open it is squeezed, and it grows back as they close.
        let d = &sh.cfg.dock;
        let top_size = if d.magnify { d.magnified.max(d.icon) } else { d.icon };
        let h = ((d.gap + d.padding * 2.0 + top_size + TIP_H * sh.cfg.text.labels() + 40.0) * self.scale).ceil() as i32;
        let old = self.rect;
        self.rect = (s.left, bottom - h, s.right - s.left, h);
        win::place(self.hwnd, self.rect.0, self.rect.1, self.rect.2, self.rect.3);
        // A picture of the right size stays until the next one, or the glass would blink.
        if self.surface.resize(gpu, self.rect.2 as u32, self.rect.3 as u32) || self.rect != old {
            self.lively = false;
        }
        self.wallpaper(gpu, sh);
        self.style(sh);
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
        self.dirty = true;
    }

    /// It is there, but nobody sees it.
    pub fn unseen(&self, sh: &Shared) -> bool {
        sh.cfg.dock.enabled && (!self.visible || self.hidden > 0.5)
    }
    pub fn style(&mut self, sh: &Shared) {
        let (g, skin) = (&sh.cfg.glass, Skin::dock(&sh.cfg, sh.dark()));
        self.scene.appearance.dark = skin.dark;
        self.scene.appearance.transparency = skin.transparency(g);
        self.scene.appearance.reduce_motion = sh.cfg.reduce_motion;
        self.scene.set_light_angle(g.light_angle);
        self.scene.set_material(self.bar, skin.material(g));
        self.scene
            .set_shape(self.bar, Shape::Rounded(self.fit(&sh.cfg.dock, self.rect.2).radius));
        self.dirty = true;
    }

    /// The wallpaper is another one.
    pub fn wallpaper(&mut self, gpu: &Gpu, sh: &Shared) {
        if !self.lively {
            self.backdrop(gpu, sh);
        }
        sh.worker.again(self.place);
    }
    fn backdrop(&mut self, gpu: &Gpu, sh: &Shared) {
        let (x, y, ..) = self.rect;
        let (w, h) = self.surface.size();
        if let Some(img) = &sh.wallpaper {
            self.surface.set_backdrop(
                gpu,
                &worker::crop(img, x - sh.snap.screen.0, y - sh.snap.screen.1, w, h),
            );
        }
        self.dirty = true;
    }
    pub fn live(&mut self, gpu: &Gpu, sh: &Shared, px: Option<&[u8]>, rect: (i32, i32, i32, i32)) {
        let (r, x) = (self.rect, rect.0 - self.rect.0);
        let mine = (rect.1, rect.3) == (r.1, r.3) && x >= 0 && x + rect.2 <= r.2;
        if !mine {
            return;
        }
        if !self.windowed {
            self.plain.keep(px, rect);
        }
        self.lively = px.is_some();
        match px {
            Some(px) => {
                self.surface.set_part(gpu, px, x as u32, rect.2 as u32);
                self.waits.came();
                self.dirty = true;
            }
            None => self.backdrop(gpu, sh),
        }
    }

    pub fn refresh_items(&mut self, sh: &Shared) {
        let running = |id: &str| sh.snap.windows.iter().any(|w| w.app == id);
        let mut v: Vec<Item> = sh
            .pins()
            .iter()
            .map(|p| Item::App {
                id: p.id.clone(),
                name: p.name.clone(),
                pinned: true,
                running: running(&p.id),
            })
            .collect();
        if sh.cfg.dock.show_running {
            let (now, start) = (Instant::now(), self.items.is_empty());
            for w in &sh.snap.windows {
                if sh.pins().iter().any(|p| p.id == w.app) {
                    continue;
                }
                match self.guests.iter_mut().find(|g| g.id == w.app) {
                    Some(g) => g.seen = now,
                    // What is open when we start is there at once, and so is what was started from the dock.
                    None => self.guests.push(Guest {
                        id: w.app.clone(),
                        name: w.name.clone(),
                        since: if start || self.bounces.contains_key(&w.app) {
                            now.checked_sub(std::time::Duration::from_secs(2)).unwrap_or(now)
                        } else {
                            now
                        },
                        seen: now,
                    }),
                }
            }
            self.guests.retain(|g| {
                !sh.pins().iter().any(|p| p.id == g.id)
                    && g.seen.elapsed().as_secs_f32() < if g.shows() { SETTLE } else { 0.01 }
            });
            let mut extra: Vec<Item> = self
                .guests
                .iter()
                .filter(|g| g.shows())
                .map(|g| Item::App {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    pinned: false,
                    running: true,
                })
                .collect();
            if !extra.is_empty() && !v.is_empty() {
                v.push(Item::Separator);
            }
            v.append(&mut extra);
        }
        if sh.cfg.dock.show_trash {
            if !v.is_empty() {
                v.push(Item::Separator);
            }
            v.push(Item::Trash);
        }
        // Once its window is there, an icon still finishes its hop.
        for (id, h) in &mut self.bounces {
            if h.until.is_none() && running(id) {
                h.until = Some(landing(h.from.elapsed().as_secs_f32()));
            }
        }
        #[cfg(feature = "drive")]
        if v != self.items {
            println!(
                "DOCK {:?} now {:?}",
                self.items
                    .iter()
                    .map(|i| i.key().rsplit('\\').next().unwrap_or(""))
                    .collect::<Vec<_>>(),
                v.iter()
                    .map(|i| i.key().rsplit('\\').next().unwrap_or(""))
                    .collect::<Vec<_>>()
            );
        }
        if v != self.items {
            self.items = v;
            // Apps that are gone take their pictures with them.
            let items = &self.items;
            let here = |k: &str| k == TRASH || k == TRASH_FULL || items.iter().any(|i| i.key() == k);
            self.textures.retain(|(k, _), _| here(k));
            self.shapes.retain(|(k, _), _| here(k));
            self.dirty = true;
        }
    }

    fn hit(&self) -> Option<usize> {
        if !self.over {
            return None;
        }
        self.slots
            .iter()
            .position(|(c, w)| (self.mouse.0 - c).abs() <= w / 2.0 + 0.5)
            .filter(|&i| self.items.get(i).is_some_and(|i| *i != Item::Separator))
    }

    /// Everything in it but the lines, from the left.
    fn icons(&self) -> impl DoubleEndedIterator<Item = usize> {
        (0..self.items.len()).filter(|i| self.items[*i] != Item::Separator)
    }
    pub fn count(&self) -> usize {
        self.icons().count()
    }
    /// The one with this number, and where it is on the screen. The last one for any number beyond.
    pub fn nth(&self, n: usize) -> Option<(Item, (i32, i32))> {
        let i = self.icons().nth(n).or_else(|| self.icons().next_back())?;
        let x = self.rect.0 + (self.slots.get(i)?.0 * self.scale) as i32;
        Some((self.items[i].clone(), (x, self.rect.1 + self.rect.3 - 2)))
    }
    /// Above this point its menu opens.
    pub fn above(&self, (x, _): (i32, i32)) -> (i32, i32) {
        let top = self.scene.current_frame(self.bar).map_or(0.0, |r| r.y) - 4.0;
        (x, self.rect.1 + (top * self.scale) as i32)
    }

    /// The app with this number from the left, starting with 0.
    pub fn app(&self, n: usize) -> Option<&Item> {
        self.items.iter().filter(|i| matches!(i, Item::App { .. })).nth(n)
    }

    /// The open app under the pointer: its id and the middle and top of its icon on screen, px.
    pub fn pointed(&self) -> Option<(String, i32, i32)> {
        if self.drag.is_some() || self.hidden > 0.5 {
            return None;
        }
        let i = self.hit()?;
        let Item::App { id, running: true, .. } = &self.items[i] else {
            return None;
        };
        let top = self.scene.current_frame(self.bar).map_or(0.0, |r| r.y);
        Some((
            id.clone(),
            self.rect.0 + (self.slots[i].0 * self.scale) as i32,
            self.rect.1 + (top * self.scale) as i32,
        ))
    }
    /// Where the icon of an app is on screen while the dock is out; its middle for other apps.
    pub fn icon_of(&self, sh: &Shared, app: &str) -> (i32, i32, i32, i32) {
        let d = self.fit(&sh.cfg.dock, self.rect.2);
        let a = self.area(&d);
        let x = self
            .items
            .iter()
            .position(|i| i.key() == app)
            .and_then(|i| self.slots.get(i))
            .map_or((a.0 + a.2) / 2, |s| self.rect.0 + (s.0 * self.scale) as i32);
        let (half, y) = (
            (d.icon * self.scale / 2.0) as i32,
            a.1 + ((d.padding + d.icon / 2.0) * self.scale) as i32,
        );
        (x - half, y - half, x + half, y + half)
    }

    pub fn press(&mut self) {
        if let Some(i) = self.hit() {
            self.drag = Some(Drag {
                id: self.items[i].key().into(),
                from: self.mouse,
                moved: false,
            });
            self.dirty = true;
        }
    }

    pub fn release(&mut self, sh: &mut Shared) -> Option<Click> {
        let d = self.drag.take()?;
        self.dirty = true;
        // One that isn't pinned can't be moved, but letting go of it elsewhere is no click either.
        if !d.moved && self.away(sh) {
            return None;
        }
        if !d.moved {
            return self
                .hit()
                .filter(|&i| self.items[i].key() == d.id)
                .map(|i| Click::Open(self.items[i].clone()));
        }
        // Dropped well above the dock: take it out, as on macOS.
        if self.away(sh)
            && let Some(p) = &mut sh.cfg.pins
        {
            p.retain(|p| p.id != d.id);
        }
        None
    }

    pub fn menu(&mut self) -> Option<Click> {
        let i = self.hit();
        if i.is_none() && !self.over {
            return None;
        }
        let item = i.map_or(Item::Separator, |i| self.items[i].clone());
        let x = i.map_or(self.mouse.0, |i| self.slots[i].0);
        let top = self.scene.current_frame(self.bar).map_or(0.0, |r| r.y) - 4.0;
        Some(Click::Menu(
            item,
            (
                self.rect.0 + (x * self.scale) as i32,
                self.rect.1 + (top * self.scale) as i32,
            ),
        ))
    }

    fn thickness(&self, d: &DockCfg) -> i32 {
        ((d.icon + 2.0 * d.padding + 2.0 * d.gap) * self.scale).round() as i32
    }
    /// The dock's sizes, all smaller by the same share where it would be wider than the screen.
    fn fit(&self, d: &DockCfg, screen: i32) -> DockCfg {
        let wide = self.widths(d).iter().map(|w| w + d.spacing).sum::<f32>() + 2.0 * d.padding;
        // Magnified icons need room as well.
        let more = if d.magnify {
            2.7 * (d.magnified - d.icon).max(0.0)
        } else {
            0.0
        };
        // The lines between them stay as wide as they are.
        let lines = self.items.iter().filter(|i| **i == Item::Separator).count() as f32 * 5.0;
        let k = ((screen as f32 / self.scale - 24.0 - lines) / (wide - lines + more)).clamp(0.02, 1.0);
        let mut d = d.clone();
        for v in [
            &mut d.icon,
            &mut d.magnified,
            &mut d.spacing,
            &mut d.padding,
            &mut d.radius,
        ] {
            *v *= k;
        }
        d
    }

    fn widths(&self, d: &DockCfg) -> Vec<f32> {
        self.items
            .iter()
            .map(|i| if *i == Item::Separator { 5.0 } else { d.icon })
            .collect()
    }

    /// Where the dock is on screen while it isn't hidden: left, top, right, bottom.
    fn area(&self, d: &DockCfg) -> (i32, i32, i32, i32) {
        let wide = self.widths(d).iter().map(|w| w + d.spacing).sum::<f32>() - d.spacing + 2.0 * d.padding;
        let (x, y, w, h) = self.rect;
        let (half, tall) = (
            (wide * self.scale / 2.0) as i32,
            ((d.icon + 2.0 * d.padding + d.gap) * self.scale) as i32,
        );
        (x + w / 2 - half, y + h - tall, x + w / 2 + half, y + h)
    }

    fn away(&self, sh: &Shared) -> bool {
        self.scene
            .current_frame(self.bar)
            .is_some_and(|r| self.mouse.1 < r.y - sh.cfg.dock.icon * 0.5)
    }

    /// Advances and draws. Returns true while something is moving.
    /// Shows what has come since the last step, unless that would be a second picture for one refresh.
    pub fn late(&mut self, gpu: &Gpu, sh: &mut Shared, cursor: (i32, i32)) {
        if self.dirty && !self.painted {
            self.tick(gpu, sh, 0.0, cursor, self.menu);
        }
    }
    pub fn tick(&mut self, gpu: &Gpu, sh: &mut Shared, dt: f32, cursor: (i32, i32), menu_open: bool) -> bool {
        (self.painted, self.menu) = (false, menu_open);
        // Nothing has to be copied for a dock nobody sees, a game's frames least of all.
        if !self.visible {
            sh.worker.watch(self.place, Live::Off);
            return false;
        }
        // An app whose time has come, or whose window is gone for good.
        if self
            .guests
            .iter()
            .any(|g| g.shows() != self.items.iter().any(|i| i.key() == g.id) || g.seen.elapsed().as_secs_f32() > SETTLE)
        {
            self.refresh_items(sh);
        }
        let d = self.fit(&sh.cfg.dock, self.rect.2);
        if d.hide == Hide::Never && self.thickness(&d) != self.thick {
            self.arrange(gpu, sh);
        }
        let (w, h) = (self.rect.2 as f32 / self.scale, self.rect.3 as f32 / self.scale);
        let mouse = (
            (cursor.0 - self.rect.0) as f32 / self.scale,
            (cursor.1 - self.rect.1) as f32 / self.scale,
        );
        let still = sh.cfg.reduce_motion;
        let ts = sh.cfg.text.labels();
        let tip_h = TIP_H * ts;
        let ease = |v: &mut f32, to: f32, speed: f32| {
            let old = *v;
            *v = if still || (to - *v).abs() < 0.002 {
                to
            } else {
                *v + (to - *v) * (1.0 - (-dt * speed).exp())
            };
            *v != old
        };

        // The window is much larger than the dock; only the dock itself takes clicks.
        let bar = self
            .scene
            .current_frame(self.bar)
            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        let on_icon = self.over
            && self
                .slots
                .iter()
                .any(|(c, sw)| (mouse.0 - c).abs() < sw / 2.0 && mouse.1 > h - d.gap - d.padding - sw && mouse.1 < h);
        let on_bar = mouse.0 >= bar.x && mouse.0 <= bar.x + bar.width && mouse.1 >= bar.y && mouse.1 <= h + 1.0;
        let over = self.drag.is_some() || on_icon || on_bar;
        let moved = over != self.over || mouse != self.mouse && over;
        self.over = over;
        if over {
            self.mouse = mouse;
        }
        if self.through == over {
            self.through = !over;
            win::set_chrome(self.hwnd, self.through);
        }

        // Eight seconds is long enough for an app that never shows a window.
        let landed = self.bounces.len();
        self.bounces
            .retain(|_, h| h.from.elapsed().as_secs_f32() < h.until.unwrap_or(HOP * 19.0));
        self.dirty |= landed != self.bounces.len();
        // The window it opened may cover the dock; the icon lands first.
        let hopping = self
            .bounces
            .values()
            .any(|h| h.until.is_some() || h.from.elapsed().as_secs_f32() < 2.0 * HOP);

        let mut busy = false;
        let gone = self.hidden >= 1.0;
        // Another monitor may go on below.
        let bottom = self.rect.1 + self.rect.3;
        let edge = cursor.1 >= bottom - 2
            && cursor.1 < bottom.max(sh.snap.screen.3)
            && mouse.0 >= bar.x
            && mouse.0 <= bar.x + bar.width;
        let hide = match d.hide {
            Hide::Never => false,
            Hide::Covered => sh.snap.covers(self.area(&d)),
            Hide::Always => true,
        } && !over
            && !edge
            && !menu_open
            && !hopping
            && !self.peeking;
        let hide = !sh.pinned && (hide || sh.snap.fullscreen);
        let (skin, tip_skin) = (Skin::dock(&sh.cfg, sh.dark()), Skin::menus(&sh.cfg, sh.dark()));
        let needs = skin.sees();
        // The app may have the monitor in front, or behind the window that was just switched to.
        let whole = sh.snap.fullscreen || sh.snap.whole_behind(self.area(&d)).is_some();
        let waits = self.waits.hold(gone && !hide && whole && needs);
        busy |= waits || ease(&mut self.hidden, hide as u8 as f32, slide(hide, sh));
        if needs {
            // The glass bends a little of what is beside it too.
            let (a, m) = (self.area(&d), (12.0 * self.scale) as i32);
            let now = sh.through((a.0 - m, a.1 - m, a.2 + m, a.3));
            // It grows under the pointer; otherwise there is no need for what is far beside it.
            let seen = if d.magnify {
                self.rect
            } else {
                around(self.rect, (a.0, a.2), (150.0 * self.scale) as i32)
            };
            // Coming out over a window: until its live picture is there, the screen still shows it.
            if gone
                && self.hidden < 1.0
                && (!whole || self.waits.late())
                && !now.is_empty()
                && let Some(px) = win::grab(self.rect.0, self.rect.1, self.rect.2, self.rect.3)
            {
                self.surface.set_backdrop(gpu, &px);
            }
            // Nothing is behind it any more: without a fresh picture, the window that just left
            // would show in the glass for a moment, most of all while the dock slides back out.
            if self.hidden < 1.0 && now.is_empty() && (gone || self.windowed) {
                match self.plain.get(seen) {
                    Some(px) => {
                        self.surface
                            .set_part(gpu, px, (seen.0 - self.rect.0) as u32, seen.2 as u32);
                        self.dirty = true;
                    }
                    None if self.lively => {}
                    None => self.backdrop(gpu, sh),
                }
            }
            self.windowed = !now.is_empty();
            if self.windowed {
                self.plain.covered();
            }
            let want = if self.hidden >= 1.0 && !waits {
                Live::Off
            } else if now.is_empty() {
                Live::Wallpaper(seen)
            } else {
                Live::Windows(seen, now)
            };
            sh.worker.watch(self.place, want);
        } else {
            sh.worker.watch(self.place, Live::Off);
            self.windowed = false;
        }
        let zoomed = d.magnify && over && !menu_open && self.drag.as_ref().is_none_or(|d| !d.moved);
        busy |= ease(&mut self.mag, zoomed as u8 as f32, 18.0);

        // Dragging: swap the pin into the place it is held over.
        if let Some(g) = &mut self.drag {
            if !g.moved && (mouse.0 - g.from.0).hypot(mouse.1 - g.from.1) > 6.0 {
                g.moved = sh.cfg.pins.iter().flatten().any(|p| p.id == g.id);
            }
            if g.moved {
                let n = sh.pins().len();
                let to = self
                    .slots
                    .iter()
                    .take(n)
                    .filter(|(c, _)| *c < mouse.0)
                    .count()
                    .min(n.saturating_sub(1));
                let from = sh.pins().iter().position(|p| p.id == g.id);
                if let (Some(from), Some(p)) = (from, &mut sh.cfg.pins) {
                    // Only once past the neighbour's middle, or two icons would swap back and forth.
                    let past = if to > from {
                        true
                    } else {
                        self.slots[..from].iter().any(|(c, _)| mouse.0 < *c)
                    };
                    if past && to != from {
                        let x = p.remove(from);
                        p.insert(to, x);
                        self.refresh_items(sh);
                    }
                }
            }
        }
        let bouncing = !self.bounces.is_empty();
        busy |= self.shift.iter().chain(&self.ends).any(|v| *v != 0.0);
        if !(self.dirty || busy || moved || bouncing || self.drag.as_ref().is_some_and(|d| d.moved)) {
            // Springs may still be settling (labels fading, the bar resizing).
            if !gpu::flow(&mut self.scene, dt) {
                return false;
            }
            busy = true;
        } else {
            busy |= gpu::flow(&mut self.scene, dt);
        }

        let widths = self.widths(&d);
        let zoom = 1.0 + (d.magnified / d.icon - 1.0).max(0.0) * self.mag;
        self.slots = layout(
            &widths,
            d.spacing,
            w / 2.0,
            self.mouse.0,
            zoom,
            2.6 * (d.icon + d.spacing),
        );
        // Icons slide to their new places when others come or go.
        let keys: Vec<String> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| match it {
                Item::Separator => separator(self.items.get(i + 1)).into(),
                it => it.key().to_string(),
            })
            .collect();
        if keys != self.keys {
            let new: Vec<(String, f32)> = keys.iter().cloned().zip(self.slots.iter().map(|s| s.0)).collect();
            let quiet = still || self.at.is_empty() || self.hidden >= 1.0 || self.drag.is_some();
            let edges = |v: &[(String, f32)]| [v.first().map_or(0.0, |x| x.1), v.last().map_or(0.0, |x| x.1)];
            (self.shift, self.ends) = if quiet {
                (vec![0.0; keys.len()], [0.0; 2])
            } else {
                let (a, b) = (edges(&self.at), edges(&new));
                (shifts(&self.at, &new), [a[0] - b[0], a[1] - b[1]])
            };
            self.keys = keys;
        }
        let k = (-dt * 13.0).exp();
        for v in self.shift.iter_mut().chain(&mut self.ends) {
            *v = if v.abs() < 0.3 {
                0.0
            } else {
                busy = true;
                *v * k
            };
        }
        let whole = self.slots.clone();
        for (s, v) in self.slots.iter_mut().zip(&self.shift) {
            s.0 += v;
        }
        self.at = self.keys.iter().cloned().zip(self.slots.iter().map(|s| s.0)).collect();
        let slide = self.hidden * (d.icon + d.padding * 2.0 + d.gap + 12.0);
        let base = h - d.gap - d.padding + slide;
        let (l, r) = match (whole.first(), whole.last()) {
            (Some(a), Some(b)) => (a.0 - a.1 / 2.0 + self.ends[0], b.0 + b.1 / 2.0 + self.ends[1]),
            _ => (w / 2.0 - 40.0, w / 2.0 + 40.0),
        };
        let frame = Rect::new(
            l - d.padding,
            base - d.icon - d.padding,
            r - l + 2.0 * d.padding,
            d.icon + 2.0 * d.padding,
        );
        self.scene.place(self.bar, frame);

        // Name of the icon under the cursor, on its own drop of glass.
        let label = self
            .hit()
            .filter(|_| d.labels && !menu_open && !self.peeking && self.drag.as_ref().is_none_or(|d| !d.moved))
            .map(|i| {
                (
                    self.slots[i],
                    match &self.items[i] {
                        Item::App { name, .. } => name.clone(),
                        _ => "Recycle Bin".into(),
                    },
                )
            });
        match (&label, &mut self.tip) {
            (Some(((c, sw), text)), tip) => {
                let mut tw = 0.0;
                self.ctx.fonts_mut(|f| {
                    tw = f
                        .layout_no_wrap(text.clone(), gpu::font(13.5 * ts), Color32::WHITE)
                        .size()
                        .x
                });
                let f = Rect::new(
                    (c - tw / 2.0 - 12.0 * ts).min(w - tw - 24.0 * ts - 6.0).max(6.0),
                    base - sw - 12.0 - tip_h,
                    tw + 24.0 * ts,
                    tip_h,
                );
                match tip {
                    Some((id, t)) => {
                        *t = text.clone();
                        self.scene.place(*id, f);
                    }
                    None => {
                        let g = Glass::new(f)
                            .shape(Shape::Rounded(tip_h / 2.0))
                            .material(skin.material(&sh.cfg.glass))
                            .z(2);
                        *tip = Some((self.scene.add(g), text.clone()));
                    }
                }
            }
            (None, tip) => {
                if let Some((id, _)) = tip.take() {
                    self.scene.remove(id);
                    busy = true;
                }
            }
        }

        // Where every icon is right now, bounces and drags included.
        let snap = |v: f32| {
            if self.mag == 0.0 {
                (v * self.scale).round() / self.scale
            } else {
                v
            }
        };
        let rects: Vec<egui::Rect> = self
            .items
            .iter()
            .zip(&self.slots)
            .map(|(item, &(c, sw))| {
                let id = item.key();
                if self.drag.as_ref().is_some_and(|d| d.moved && d.id == id) {
                    return egui::Rect::from_center_size(
                        pos2(self.mouse.0, self.mouse.1.max(sw * 0.54 + 22.0 * ts.max(1.0))),
                        vec2(sw, sw) * 1.08,
                    );
                }
                let hop = self.bounces.get(id).map_or(0.0, |t| {
                    (t.from.elapsed().as_secs_f32() * std::f32::consts::PI / HOP)
                        .sin()
                        .abs()
                        * d.icon
                        * 0.42
                });
                egui::Rect::from_min_size(pos2(snap(c - sw / 2.0), snap(base - sw - hop)), vec2(sw, sw))
            })
            .collect();

        let led = self.hit().filter(|_| self.led);
        let clear = d.look.glass();
        // Textures for whatever size each icon has right now.
        let trash = if sh.snap.status.trash_full { TRASH_FULL } else { TRASH };
        let (mut draws, mut panes) = (vec![], vec![]);
        for (i, item) in self.items.iter().enumerate() {
            if *item == Item::Separator {
                continue;
            }
            let key = if *item == Item::Trash { trash } else { item.key() };
            // Clear artwork may reach past the icon's place.
            let bleed = if clear { BLEED } else { 1.0 };
            let px = self.slots[i].1 * self.scale * bleed;
            let level = if px <= 66.0 {
                0
            } else if px <= 132.0 {
                1
            } else {
                2
            };
            let tex = match self.textures.get(&(key.to_string(), level)) {
                Some(t) => Some(t.id()),
                None => sh.icon(key).map(|ic| ic.art[level].clone()).map(|img| {
                    let t = self.ctx.load_texture(key, img, egui::TextureOptions::LINEAR);
                    let id = t.id();
                    self.textures.insert((key.into(), level), t);
                    id
                }),
            };
            let shape = match self.shapes.get(&(key.to_string(), level)) {
                Some(s) => s.clone(),
                None => sh
                    .icon(key)
                    .map(|ic| ic.glass.as_ref().map(|g| self.surface.shape(gpu, &g[level])))
                    .and_then(|s| {
                        self.shapes.insert((key.into(), level), s.clone());
                        s
                    }),
            };
            if let Some(shape) = shape {
                let g = &sh.cfg.glass;
                let held = self.drag.as_ref().is_some_and(|d| d.id == item.key());
                // Without glass the artwork stands on a plain, see-through square.
                if skin.kind == Surface::Tinted {
                    panes.push(Pane {
                        shape,
                        rect: rects[i].scale_from_center(bleed),
                        bend: 0.0,
                        highlight: 0.0,
                        angle: 0.0,
                        opacity: if held { 0.1 } else { 0.18 },
                        blur: 0.0,
                        mixin: [1.0; 4],
                    });
                } else {
                    panes.push(Pane {
                        shape,
                        rect: rects[i].scale_from_center(bleed),
                        bend: rects[i].width() * 0.3 * g.refraction,
                        highlight: (g.specular * 2.6).min(1.0),
                        angle: g.light_angle,
                        opacity: if held { 0.6 } else { 1.0 },
                        blur: 2.0,
                        mixin: [0.0, 0.0, 0.0, d.look.shade()],
                    });
                }
            }
            draws.push((i, tex, bleed));
        }

        let scale = self.scale;
        let front = sh
            .snap
            .windows
            .iter()
            .find(|w| w.hwnd == sh.snap.foreground)
            .map(|w| w.app.as_str());
        let away = self.away(sh);
        self.badges
            .retain(|b| sh.badges.iter().any(|n| Arc::ptr_eq(&n.art, &b.0)));
        let mut badges = vec![];
        for (i, item) in self.items.iter().enumerate() {
            let Some(b) = sh.badges.iter().rev().find(|b| b.app == item.key()) else {
                continue;
            };
            let t = match self.badges.iter().find(|t| Arc::ptr_eq(&t.0, &b.art) && t.1 == clear) {
                Some(t) => t.2.id(),
                None => {
                    let t = self.ctx.load_texture(
                        "badge",
                        if clear {
                            Arc::new(plain_badge(&b.art))
                        } else {
                            b.art.clone()
                        },
                        egui::TextureOptions::LINEAR,
                    );
                    let id = t.id();
                    self.badges.push((b.art.clone(), clear, t));
                    id
                }
            };
            badges.push((i, t));
        }
        let ink = if skin.dark {
            Color32::WHITE
        } else {
            Color32::from_gray(25)
        };
        let out = gpu::paint_frame(&self.ctx, self.surface.size(), scale, |p| {
            for (i, item) in self.items.iter().enumerate() {
                if *item == Item::Separator {
                    p.line_segment(
                        [
                            pos2(self.slots[i].0, base - d.icon * 0.9),
                            pos2(self.slots[i].0, base - d.icon * 0.1),
                        ],
                        (1.0, ink.gamma_multiply(0.3)),
                    );
                }
            }
            for (i, tex, bleed) in &draws {
                let (c, sw) = self.slots[*i];
                let id = self.items[*i].key();
                let held = self.drag.as_ref().filter(|d| d.id == id);
                let dragging = held.is_some_and(|d| d.moved);
                let r = rects[*i];
                if led == Some(*i) {
                    p.rect_filled(r.expand(4.0), sw * 0.26, ink.gamma_multiply(0.24));
                }
                let tint = if dragging && away {
                    Color32::from_white_alpha(130)
                } else if held.is_some() && !dragging {
                    Color32::from_gray(150)
                } else {
                    Color32::WHITE
                } * d.colour();
                match tex {
                    Some(t) => {
                        p.image(
                            *t,
                            r.scale_from_center(*bleed),
                            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            tint,
                        );
                    }
                    None if clear => {}
                    None => {
                        p.rect_filled(r.shrink(sw * 0.03), sw * 0.23, ink.gamma_multiply(0.18));
                    }
                }
                if let Some((_, t)) = badges.iter().find(|b| b.0 == *i) {
                    // On the corner, as large as one can read.
                    let size = (r.width() * 0.4).max(16.0);
                    p.image(
                        *t,
                        egui::Rect::from_center_size(
                            r.right_top() + vec2(-r.width() * 0.1, r.width() * 0.1),
                            vec2(size, size),
                        ),
                        egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        if clear { d.colour() } else { Color32::WHITE },
                    );
                }
                if dragging && away {
                    p.text(
                        r.center_top() - vec2(0.0, 6.0),
                        egui::Align2::CENTER_BOTTOM,
                        "Remove",
                        gpu::bold(13.0 * ts),
                        Color32::WHITE,
                    );
                }
                if d.indicators && matches!(self.items[*i], Item::App { running: true, .. }) {
                    let a = if front == Some(id) { 0.95 } else { 0.5 };
                    p.circle_filled(pos2(c, base + d.padding * 0.5), 2.0, ink.gamma_multiply(a));
                }
            }
            if let Some((id, text)) = &self.tip
                && let Some(f) = self.scene.current_frame(*id)
            {
                p.text(
                    pos2(f.x + f.width / 2.0, f.y + f.height / 2.0 - 0.5),
                    egui::Align2::CENTER_CENTER,
                    text,
                    gpu::font(13.5 * ts),
                    if tip_skin.dark {
                        Color32::WHITE
                    } else {
                        Color32::from_gray(25)
                    },
                );
            }
        });
        let at = |f: &Rect| egui::Rect::from_min_size(pos2(f.x, f.y), vec2(f.width, f.height));
        let mut plates: Vec<Plate> = Plate::new(at(&frame), d.radius, skin, 1.0).into_iter().collect();
        if let Some(f) = self.tip.as_ref().and_then(|t| self.scene.current_frame(t.0)) {
            plates.extend(Plate::new(
                at(&f),
                if skin.kind == Surface::Acrylic {
                    6.0
                } else {
                    tip_h / 2.0
                },
                tip_skin,
                1.0,
            ));
        }
        let drawn = self
            .surface
            .paint(gpu, &self.ctx, out, &self.scene, scale, &plates, &panes);
        self.dirty = !drawn;
        self.painted = true;
        busy || moved || bouncing || self.drag.is_some() || self.tip.is_some() || !drawn
    }

    /// Close enough that the next move could land on the dock.
    pub fn near(&self, c: (i32, i32)) -> bool {
        self.visible
            && c.0 >= self.rect.0 - 60
            && c.0 < self.rect.0 + self.rect.2 + 60
            && c.1 >= self.rect.1
            && c.1 <= self.rect.1 + self.rect.3 + 60
    }
    pub fn close(&mut self) {
        win::unreserve(self.hwnd, &mut self.reserved);
    }
    /// Explorer started anew and knows nothing of our space.
    pub fn forgotten(&mut self) {
        self.reserved = false;
    }
}

/// A badge for icons in one colour: what is coloured in it is solid, and the white around it or the number in it lets
/// the icon through. Without any colour it goes by how bright it is.
fn plain_badge(i: &egui::ColorImage) -> egui::ColorImage {
    let seen = |p: &&Color32| p.a() > 40;
    let of = |p: &Color32| {
        let (hi, lo) = (p.r().max(p.g()).max(p.b()) as f32, p.r().min(p.g()).min(p.b()) as f32);
        ((hi - lo) / hi.max(1.0), hi / p.a().max(1) as f32)
    };
    let (all, coloured) = i
        .pixels()
        .iter()
        .filter(seen)
        .fold((0, 0), |(n, c), p| (n + 1, c + (of(p).0 > 0.4) as usize));
    let colour = coloured * 10 > all;
    let mut out = i.clone();
    for p in out.pixels_mut() {
        let (full, bright) = of(p);
        let k = if colour { (full / 0.5).min(1.0) } else { bright.min(1.0) };
        *p = Color32::from_white_alpha((p.a() as f32 * (0.15 + 0.85 * k)).round() as u8);
    }
    out
}

/// The part of the dock's window that its glass can show: from side to side of the dock and `more` beyond, in
/// large steps, so it stays the same while the dock changes a little.
fn around(all: (i32, i32, i32, i32), (left, right): (i32, i32), more: i32) -> (i32, i32, i32, i32) {
    const STEP: i32 = 64;
    let l = ((left - more - all.0).max(0) / STEP * STEP).min(all.2);
    let r = ((right + more - all.0 + STEP - 1) / STEP * STEP).clamp(l, all.2);
    (all.0 + l, all.1, r - l, all.3)
}

/// Spring used for menus and other small surfaces.
pub const POP: Spring = Spring::new(0.25, 0.0);

/// For the full test.
#[cfg(feature = "offscreen")]
impl Dock {
    pub fn look(&self) -> (f32, f32, bool, egui::Rect) {
        let f = self.scene.current_frame(self.bar).unwrap();
        (
            self.hidden,
            self.mag,
            self.visible,
            egui::Rect::from_min_size(pos2(f.x, f.y), vec2(f.width, f.height)) * self.scale,
        )
    }
    pub fn window_rect(&self) -> (i32, i32, i32, i32) {
        self.rect
    }
    pub fn spots(&self) -> Vec<(String, i32, i32)> {
        self.items
            .iter()
            .zip(&self.slots)
            .map(|(i, s)| {
                (
                    i.key().to_string(),
                    self.rect.0 + (s.0 * self.scale) as i32,
                    self.rect.1 + self.rect.3 - (20.0 * self.scale) as i32,
                )
            })
            .collect()
    }
    pub fn hopping(&self) -> usize {
        self.bounces.len()
    }
}

#[cfg(test)]
mod tests {
    use super::{HOP, around, landing, layout, plain_badge, shifts};
    use egui::Color32;
    #[test]
    fn a_badge_becomes_one_colour() {
        let of = |c: &[Color32]| {
            let i = egui::ColorImage::new([c.len(), 1], c.to_vec());
            plain_badge(&i).pixels().to_vec()
        };
        // A red dot with a white ring, and nothing around it.
        let v = of(&[Color32::from_rgb(240, 40, 50), Color32::WHITE, Color32::TRANSPARENT]);
        assert!(v[0].a() > 240 && (20..90).contains(&v[1].a()) && v[2].a() == 0, "{v:?}");
        assert!(v.iter().all(|p| p.r() == p.g() && p.g() == p.b()));
        // Black and white alone.
        let v = of(&[Color32::WHITE, Color32::BLACK]);
        assert!(v[0].a() == 255 && v[1].a() < 60, "{v:?}");
    }
    #[test]
    fn only_what_the_glass_can_show_is_looked_at() {
        let all = (1920, 958, 1920, 122);
        let r = around(all, (2600, 3160), 150);
        assert!(
            r.0 <= 2450 && r.0 + r.2 >= 3310 && r.2 < 1100 && (r.1, r.3) == (958, 122),
            "{r:?}"
        );
        assert_eq!(r, around(all, (2598, 3162), 150), "a little wider");
        assert_eq!(around(all, (1930, 3830), 150), all);
        assert_eq!(around(all, (1000, 5000), 150), all);
    }
    #[test]
    fn icons_slide_from_where_they_were() {
        let v = |s: &[(&str, f32)]| s.iter().map(|x| (x.0.to_string(), x.1)).collect::<Vec<_>>();
        assert_eq!(
            shifts(
                &v(&[("a", 10.0), ("b", 20.0)]),
                &v(&[("a", 5.0), ("new", 15.0), ("b", 25.0)])
            ),
            [5.0, 5.0, -5.0]
        );
        assert_eq!(
            shifts(
                &v(&[("a", 10.0), ("gone", 20.0), ("b", 30.0)]),
                &v(&[("a", 15.0), ("b", 25.0)])
            ),
            [-5.0, 5.0]
        );
        assert_eq!(shifts(&[], &v(&[("a", 5.0)])), [0.0]);
    }
    #[test]
    fn a_bounce_always_ends_on_the_ground() {
        assert_eq!(landing(0.05), 2.0 * HOP, "a fast app still gets two whole hops");
        for t in [0.3, 0.9, 1.3, 4.0f32] {
            let l = landing(t);
            assert!(l >= t && l - t <= 2.0 * HOP && (l * std::f32::consts::PI / HOP).sin().abs() < 1e-3);
        }
    }
    const W: [f32; 5] = [50.0, 50.0, 5.0, 50.0, 50.0];
    #[test]
    fn at_rest_it_is_centred_whatever_the_mouse_does() {
        for m in [-900.0, 480.0, 5000.0] {
            let l = layout(&W, 8.0, 500.0, m, 1.0, 150.0);
            assert!(
                (l[2].0 - 500.0).abs() < 0.01 && (l[0].0 - (500.0 - 122.5 + 29.0)).abs() < 0.01,
                "{l:?}"
            );
        }
    }
    #[test]
    fn icons_out_of_reach_hold_still() {
        // Nineteen icons, a line and one more, as large as the settings allow.
        let mut w = vec![30.0; 21];
        w[19] = 5.0;
        let mut last: Option<Vec<(f32, f32)>> = None;
        for step in 0..800 {
            let l = layout(&w, 11.7, 960.0, 760.0 + step as f32 / 2.0, 97.0 / 30.0, 2.6 * 41.7);
            if let Some(o) = &last {
                for i in [0, 20] {
                    assert!(
                        (l[i].0 - o[i].0).abs() < 0.001 && (l[i].1 - o[i].1).abs() < 0.001,
                        "icon {i} at step {step}"
                    );
                }
                // Those in reach only ever go one way.
                assert!(l.iter().zip(o).all(|(a, b)| a.0 <= b.0 + 0.001), "step {step}");
            }
            last = Some(l);
        }
    }
    #[test]
    fn the_icon_under_the_cursor_stays_there_and_none_overlap() {
        let rest = layout(&W, 8.0, 500.0, 0.0, 1.0, 150.0);
        for (i, (c, w)) in rest.iter().enumerate() {
            for m in [c - w * 0.4, *c, c + w * 0.4] {
                let l = layout(&W, 8.0, 500.0, m, 2.0, 150.0);
                assert!(
                    (l[i].0 - m).abs() <= l[i].1 / 2.0 + 4.0,
                    "icon {i} left the cursor: {l:?}"
                );
                for p in l.windows(2) {
                    assert!(((p[1].0 - p[1].1 / 2.0) - (p[0].0 + p[0].1 / 2.0) - 8.0).abs() < 0.01);
                }
            }
        }
        assert!((layout(&W, 8.0, 500.0, rest[1].0, 2.0, 150.0)[1].1 - 100.0).abs() < 0.01);
    }
}
