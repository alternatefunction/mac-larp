// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The Control Center: a grid of glass tiles that switch and open things in Windows.
use crate::config::Control;
use crate::dock::{POP, Shared};
use crate::float::out;
use crate::gpu::{self, GlassSurface, Gpu, Plate};
use crate::links::{Ask, Kind, Links};
use crate::menu::{Act, Owner};
use crate::nearby::{self, Do, List, ease};
use crate::skin::Skin;
use crate::system::{Cmd, Media, Output, Repeat, State, faded, pretend};
use crate::win;
use egui::{Align2, Color32, FontId, Painter, TextureHandle, pos2, vec2};
use liquid_rust::{Glass, GlassId, Material, Rect, Scene, Shape};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::Window;

pub const CELL: f32 = 62.0;
pub const GAP: f32 = 12.0;
const MARGIN: f32 = 26.0;
const EDIT: f32 = 30.0;
const COLUMNS: usize = 4;
pub const WIDE: f32 = COLUMNS as f32 * (CELL + GAP) - GAP;
const WIN: u16 = 0x5B;

impl Control {
    pub const ALL: [Self; 28] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::Nearby,
        Self::Focus,
        Self::TaskView,
        Self::Cast,
        Self::Project,
        Self::Brightness,
        Self::Volume,
        Self::Dim,
        Self::Media,
        Self::Dark,
        Self::Mic,
        Self::Awake,
        Self::Calculator,
        Self::Clock,
        Self::Screenshot,
        Self::NightLight,
        Self::Hotspot,
        Self::Airplane,
        Self::Output,
        Self::Lock,
        Self::Sleep,
        Self::Desktop,
        Self::TaskManager,
        Self::Clipboard,
        Self::Power,
        Self::Settings,
    ];
    /// Name, symbol, and how many columns and rows it takes.
    pub fn info(&self) -> (&str, &'static str, (usize, usize)) {
        match self {
            Self::Wifi => ("Wi-Fi", "\u{E701}", (2, 1)),
            Self::Bluetooth => ("Bluetooth", "\u{E702}", (1, 1)),
            Self::Nearby => ("Nearby Sharing", "\u{E72D}", (1, 1)),
            Self::Focus => ("Do Not Disturb", "\u{E708}", (2, 1)),
            Self::TaskView => ("Task View", "\u{E7C4}", (1, 1)),
            Self::Cast => ("Cast", "\u{EC15}", (1, 1)),
            Self::Project => ("Project", "\u{EBC6}", (1, 1)),
            Self::Brightness => ("Display", "\u{E706}", (4, 1)),
            Self::Volume => ("Sound", "\u{E995}", (4, 1)),
            Self::Dim => ("Dim Display", "\u{EC8A}", (1, 1)),
            Self::Media => ("Now Playing", "\u{E8D6}", (2, 2)),
            Self::Dark => ("Dark Mode", "\u{E793}", (1, 1)),
            Self::Mic => ("Mute Microphone", "\u{F781}", (1, 1)),
            Self::Awake => ("Keep Awake", "\u{EC32}", (1, 1)),
            Self::Calculator => ("Calculator", "\u{E8EF}", (1, 1)),
            Self::Clock => ("Timer", "\u{E916}", (1, 1)),
            Self::Screenshot => ("Screenshot", "\u{E722}", (1, 1)),
            Self::NightLight => ("Night Light", "\u{F08C}", (1, 1)),
            Self::Hotspot => ("Mobile Hotspot", "\u{E88A}", (1, 1)),
            Self::Airplane => ("Airplane Mode", "\u{E709}", (1, 1)),
            Self::Output => ("Sound Output", "\u{E7F5}", (1, 1)),
            Self::Lock => ("Lock Screen", "\u{E72E}", (1, 1)),
            Self::Sleep => ("Sleep", "\u{E7E8}", (1, 1)),
            Self::Desktop => ("Show Desktop", "\u{E7F4}", (1, 1)),
            Self::TaskManager => ("Task Manager", "\u{E9D9}", (1, 1)),
            Self::Clipboard => ("Clipboard History", "\u{E77F}", (1, 1)),
            Self::Power => ("Power Mode", "\u{EC49}", (1, 1)),
            Self::Settings => ("Windows Settings", "\u{E713}", (1, 1)),
            Self::App(p) => (&p.name, "", (1, 1)),
        }
    }
    /// What a click does when it isn't a switch.
    fn opens(&self) -> Option<Act> {
        let open = |t: &str| Some(Act::Open(t.into()));
        let keys = |k: &[u16]| Some(Act::Keys(k.to_vec()));
        match self {
            Self::Wifi => open("ms-settings:network-wifi"),
            Self::Focus => open("ms-settings:notifications"),
            Self::Nearby => open("ms-settings:crossdevice"),
            Self::NightLight => open("ms-settings:nightlight"),
            Self::Hotspot => open("ms-settings:network-mobilehotspot"),
            Self::Airplane => open("ms-settings:network-airplanemode"),
            Self::Power => open("ms-settings:powersleep"),
            Self::Settings => open("ms-settings:"),
            Self::TaskView => keys(&[WIN, 0x09]),
            Self::Cast => keys(&[WIN, 0x4B]),
            Self::Project => open("ms-settings:display"),
            Self::Output => open("ms-settings:sound"),
            Self::Desktop => keys(&[WIN, 0x44]),
            Self::Clipboard => keys(&[WIN, 0x56]),
            Self::Calculator => open("calc.exe"),
            Self::Clock => Some(Act::Launch("Microsoft.WindowsAlarms_8wekyb3d8bbwe!App".into())),
            Self::Screenshot => open("ms-screenclip:"),
            Self::TaskManager => open("taskmgr.exe"),
            Self::Lock => Some(Act::Lock),
            Self::Sleep => Some(Act::Sleep),
            Self::App(p) => Some(Act::Launch(p.id.clone())),
            _ => None,
        }
    }
    /// Whether it is on, for switches.
    fn on(&self, s: &State, dark: bool) -> Option<bool> {
        match self {
            Self::Wifi => s.wifi,
            Self::Bluetooth => s.bluetooth,
            Self::Focus => s.focus,
            Self::Dim => s.brightness.map(|_| s.dim.is_some()),
            Self::Dark => Some(dark),
            Self::Mic => s.mic,
            Self::Awake => Some(s.awake),
            _ => None,
        }
    }
    fn switch(&self, on: bool) -> Option<Cmd> {
        match self {
            Self::Wifi => Some(Cmd::Wifi(on)),
            Self::Bluetooth => Some(Cmd::Bluetooth(on)),
            Self::Focus => Some(Cmd::Focus(on)),
            Self::Dark => Some(Cmd::Dark(on)),
            Self::Mic => Some(Cmd::Mic(on)),
            Self::Awake => Some(Cmd::Awake(on)),
            _ => None,
        }
    }
}

/// Puts every control in the first free place of the grid; gives column and row, and the rows used.
pub fn pack(items: &[Control]) -> (Vec<(usize, usize)>, usize) {
    let mut used: Vec<[bool; COLUMNS]> = vec![];
    let places = items
        .iter()
        .map(|c| {
            let (w, h) = c.info().2;
            let (mut x, mut y) = (0, 0);
            loop {
                while used.len() < y + h {
                    used.push([false; COLUMNS]);
                }
                if x + w <= COLUMNS && (y..y + h).all(|r| (x..x + w).all(|c| !used[r][c])) {
                    break;
                }
                x += 1;
                if x >= COLUMNS {
                    (x, y) = (0, y + 1);
                }
            }
            for r in &mut used[y..y + h] {
                r[x..x + w].fill(true);
            }
            (x, y)
        })
        .collect();
    while used.last().is_some_and(|r| !r.contains(&true)) {
        used.pop();
    }
    (places, used.len())
}

/// Where a control is drawn, measured from the corner of the grid.
pub fn spot(c: &Control, (x, y): (usize, usize)) -> egui::Rect {
    let ((w, h), step) = (c.info().2, CELL + GAP);
    egui::Rect::from_min_size(
        pos2(x as f32 * step, y as f32 * step),
        vec2(w as f32 * step - GAP, h as f32 * step - GAP),
    )
}
/// Where in the order a control has to go to end up nearest to a point.
pub fn nearest(items: &[Control], c: &Control, at: egui::Pos2) -> usize {
    let far = |k: usize| {
        let mut v = items.to_vec();
        v.insert(k, c.clone());
        spot(c, pack(&v).0[k]).center().distance_sq(at)
    };
    (0..=items.len())
        .map(|k| (k, far(k)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |k| k.0)
}

struct Tile {
    what: Control,
    rect: egui::Rect,
}

/// The full player lies on its side: cover on the left, everything else beside it.
const PLAYER: egui::Vec2 = vec2(384.0, 164.0);
/// Where the tiles start, so that they and the wider player share their right edge.
const LEFT: f32 = MARGIN + PLAYER.x - WIDE;
/// Left edge and width of what is beside the cover.
const BESIDE: (f32, f32) = (MARGIN + 164.0, 204.0);
/// Everything in the full player that can be clicked or dragged.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Source(usize),
    Cover,
    Seek,
    Shuffle,
    Previous,
    Play,
    Next,
    Repeat,
    Back,
}

fn parts(players: usize) -> Vec<(Part, egui::Rect)> {
    let (l, w) = BESIDE;
    let m = l + w / 2.0;
    let mid = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_center_size(pos2(x, MARGIN + y), vec2(w, h));
    let mut v = vec![
        (
            Part::Cover,
            egui::Rect::from_min_size(pos2(MARGIN + 16.0, MARGIN + 16.0), vec2(132.0, 132.0)),
        ),
        (Part::Seek, mid(m, 87.0, w, 14.0)),
        (Part::Shuffle, mid(m - 86.0, 135.0, 32.0, 32.0)),
        (Part::Previous, mid(m - 46.0, 135.0, 38.0, 38.0)),
        (Part::Play, mid(m, 135.0, 44.0, 44.0)),
        (Part::Next, mid(m + 46.0, 135.0, 38.0, 38.0)),
        (Part::Repeat, mid(m + 86.0, 135.0, 32.0, 32.0)),
        (
            Part::Back,
            mid(MARGIN + PLAYER.x / 2.0, PLAYER.y + GAP + EDIT / 2.0, 118.0, EDIT),
        ),
    ];
    let n = players.clamp(1, 3);
    let one = w / n as f32;
    v.extend((0..n).map(|i| {
        (
            Part::Source(i),
            egui::Rect::from_min_size(
                pos2(l + i as f32 * one, MARGIN + 13.0),
                vec2(one - if n > 1 { 4.0 } else { 0.0 }, 20.0),
            ),
        )
    }));
    v
}

#[derive(Clone, Copy)]
enum Mark {
    Play,
    Pause,
    Next,
    Previous,
}
/// The filled playback symbols, `h` points tall. Windows' own are only outlines.
fn mark(p: &Painter, c: egui::Pos2, h: f32, what: Mark, ink: Color32) {
    // A triangle with round corners that points right (1) or left (-1).
    let triangle = |c: egui::Pos2, w: f32, h: f32, way: f32| {
        let r = h * 0.09;
        let (x, y) = (w / 2.0 - r, h / 2.0 - r);
        let corners = [vec2(-x, -y), vec2(x, 0.0), vec2(-x, y)];
        let edge = (0..36).map(|i| {
            let u = egui::Vec2::angled(i as f32 * std::f32::consts::TAU / 36.0);
            let v = corners
                .into_iter()
                .max_by(|a, b| a.dot(u).total_cmp(&b.dot(u)))
                .unwrap()
                + u * r;
            c + vec2(v.x * way, v.y)
        });
        // Mirrored points would run the wrong way round.
        let edge: Vec<_> = if way > 0.0 {
            edge.collect()
        } else {
            edge.rev().collect()
        };
        p.add(egui::Shape::convex_polygon(edge, ink, egui::Stroke::NONE));
    };
    let bar = |x: f32, w: f32, h: f32| {
        p.rect_filled(egui::Rect::from_center_size(c + vec2(x, 0.0), vec2(w, h)), w * 0.3, ink);
    };
    match what {
        // Its weight sits left of its middle.
        Mark::Play => triangle(c + vec2(h * 0.07, 0.0), h * 0.9, h, 1.0),
        Mark::Pause => {
            for x in [-0.25, 0.25] {
                bar(h * x, h * 0.29, h);
            }
        }
        Mark::Next | Mark::Previous => {
            let way = if matches!(what, Mark::Next) { 1.0 } else { -1.0 };
            triangle(c - vec2(way * h * 0.13, 0.0), h * 0.86, h, way);
            bar(way * h * 0.46, h * 0.18, h);
        }
    }
}

/// The last thing asked for of each kind. Windows and the players take a moment to follow, and a
/// reading from before would flip the button back and forth.
#[derive(Default)]
struct Wants(Vec<(Cmd, Instant)>);
impl Wants {
    fn ask(&mut self, c: Cmd) {
        // These lead to another song, so what was asked of the last one is over.
        if matches!(c, Cmd::Next | Cmd::Previous | Cmd::Player(_)) {
            self.0
                .retain(|w| !matches!(w.0, Cmd::Seek(_) | Cmd::Shuffle(_) | Cmd::Repeat(_) | Cmd::Play(_)));
        }
        self.0.retain(|w| !w.0.same(&c));
        self.0.push((c, Instant::now()));
    }
    fn settle(&mut self, s: &mut State, now: Instant) {
        self.0.retain(|(c, at)| {
            let (mut then, age) = (s.clone(), now.saturating_duration_since(*at).as_millis());
            pretend(&mut then, c);
            let mut there = then == *s;
            if let (Cmd::Seek(to), Some(m), Some(now)) = (c, &mut then.media, &s.media) {
                m.at = (*to, *at);
                there = m.position().abs_diff(now.position()) < Duration::from_secs(2);
            }
            // Some players only tell their position every five seconds.
            let limit = match c {
                Cmd::Wifi(_) | Cmd::Bluetooth(_) | Cmd::Seek(_) => 8000,
                _ => 3000,
            };
            // Players can waver for a moment even after agreeing.
            if age > limit || (age > 600 && there) {
                return false;
            }
            *s = then;
            true
        });
    }
}

/// The installed app or open window behind a player's id: its id, name and window.
fn app(sh: &Shared, id: &str) -> Option<(String, String, Option<isize>)> {
    let same = |a: &str| {
        a.eq_ignore_ascii_case(id)
            || std::path::Path::new(a)
                .file_name()
                .is_some_and(|f| f.eq_ignore_ascii_case(id))
    };
    sh.snap
        .windows
        .iter()
        .map(|w| (&w.app, &w.name, Some(w.hwnd)))
        .chain(sh.apps.iter().map(|a| (&a.id, &a.name, None)))
        .find(|a| same(a.0))
        .map(|a| (a.0.clone(), a.1.clone(), a.2))
}
/// The player whose sound the little bars follow.
fn who(sh: &Shared, id: &str) -> crate::beat::Who {
    let app = app(sh, id).and_then(|a| sh.apps.iter().find(|s| s.id.eq_ignore_ascii_case(&a.0)));
    crate::beat::Who {
        player: id.into(),
        app: app.cloned(),
    }
}
/// The name of a player's app, or the best guess from its id.
pub fn app_name(sh: &Shared, id: &str) -> String {
    app(sh, id).map_or_else(
        || {
            let n = id.rsplit(['!', '\\']).next().unwrap_or(id);
            let n = n.strip_suffix(".exe").unwrap_or(n);
            // Firefox only gives a number.
            if n.is_empty() || n.len() > 11 && n.chars().all(|c| c.is_ascii_hexdigit()) {
                "Media".into()
            } else {
                n.into()
            }
        },
        |a| a.1,
    )
}
/// What opens: the tiles, one of the lists, or the player by itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Show {
    Tiles,
    List(Kind),
    Player,
}
/// A list of things to choose one of, in place of the tiles.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    /// What the sound comes out of, with the volume above it.
    Sound,
    /// The microphones.
    Mic,
    /// How several displays are used.
    Project,
    /// Wireless displays.
    Cast,
    /// Power profiles.
    Power,
}
impl Page {
    /// Its title, and what is at its bottom.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Sound => ("Sound", "Sound Settings"),
            Self::Mic => ("Microphone", "Sound Settings"),
            Self::Project => ("Project", "Display Settings"),
            Self::Cast => ("Cast", "Open Windows' Cast Panel"),
            Self::Power => ("Power Mode", "Power Settings"),
        }
    }
    /// Where the bottom leads.
    fn settings(self) -> Option<Act> {
        match self {
            Self::Sound | Self::Mic => Control::Output.opens(),
            Self::Project => Control::Project.opens(),
            Self::Cast => Control::Cast.opens(),
            Self::Power => Control::Power.opens(),
        }
    }
    /// Asks for what it lists.
    fn asks(self) -> Cmd {
        match self {
            Self::Sound => Cmd::Outputs,
            Self::Mic => Cmd::Inputs,
            Self::Project => Cmd::Screens,
            Self::Cast => Cmd::Casts(true),
            Self::Power => Cmd::Powers,
        }
    }
    fn rows(self, s: &State) -> Vec<Output> {
        match self {
            Self::Sound => s.outputs.clone(),
            Self::Mic => s.inputs.clone(),
            Self::Cast => s.casts.clone(),
            Self::Power => s.power.clone(),
            Self::Project => win::Project::ALL
                .iter()
                .map(|p| {
                    let (name, glyph) = match p {
                        win::Project::First => ("PC Screen Only", "\u{E977}"),
                        win::Project::Same => ("Duplicate", "\u{E8C8}"),
                        win::Project::Extend => ("Extend", "\u{E89A}"),
                        win::Project::Second => ("Second Screen Only", "\u{E7F4}"),
                    };
                    Output {
                        id: name.into(),
                        name: name.into(),
                        glyph,
                        on: s.project == Some(*p),
                    }
                })
                .collect(),
        }
    }
    /// A line under the rows, where there is something to say.
    fn note(self, s: &State) -> Option<&'static str> {
        match self {
            Self::Sound if s.outputs.is_empty() => Some("Nothing here plays sound."),
            Self::Mic if s.inputs.is_empty() => Some("No microphone found."),
            Self::Project if s.screens < 2 => Some("Connect another display to choose."),
            Self::Power if s.power.is_empty() => Some("Windows has no power modes here."),
            Self::Cast if !s.casts.iter().any(|c| !c.on) => Some("Looking for wireless displays"),
            _ => None,
        }
    }
    /// Whether its rows can be chosen now.
    fn free(self, s: &State) -> bool {
        self != Self::Project || s.screens > 1
    }
    /// How many rows there is room for, with that line.
    fn lines(self, s: &State) -> usize {
        self.rows(s).len() + self.note(s).is_some() as usize
    }
}
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub struct Panel {
    pub window: Arc<Window>,
    hwnd: isize,
    surface: GlassSurface,
    ctx: egui::Context,
    scene: Scene,
    glass: Vec<GlassId>,
    skin: Skin,
    /// Where the glass is, and its corners.
    places: Vec<(egui::Rect, f32)>,
    tiles: Vec<Tile>,
    edit: egui::Rect,
    pub open: bool,
    closed: Option<Instant>,
    /// Closed, but still fading out for so many seconds.
    fading: Option<f32>,
    /// What it showed when it closed.
    showed: Show,
    /// The list or the player was opened from the menu bar, not from its tile.
    direct: bool,
    opened: Instant,
    rect: (i32, i32, i32, i32),
    /// Pixels per point, with the panel's own size in it.
    scale: f32,
    state: State,
    /// The slider being dragged, and when one last moved: older readings would make it jump.
    drag: Option<usize>,
    moved: Option<Instant>,
    glide: Option<Glide>,
    hover: Option<usize>,
    buttons: bool,
    wants: Wants,
    /// The full player shows instead of the tiles.
    player: bool,
    /// The networks or Bluetooth devices show instead of the tiles.
    list: Option<List>,
    /// The brightness of every display shows instead of the tiles.
    bright: bool,
    lamps: Vec<Lamp>,
    /// One of these shows instead, and when what it lists was last asked for.
    pub page: Option<Page>,
    asked: Instant,
    /// Glass of the page, and whether the panel has the keyboard for a password.
    card: egui::Rect,
    typing: bool,
    /// What was copied is being chosen from, for that password: a click there or Esc is not for this panel.
    pub covered: bool,
    over: Option<Part>,
    pressed: Option<Part>,
    /// Where the timeline is being dragged to, `0..=1`.
    pull: Option<f32>,
    /// What the timeline last showed, in quarter seconds.
    shown: u128,
    art: Option<(Arc<egui::ColorImage>, [TextureHandle; 2])>,
    beat: crate::beat::Beat,
    icons: HashMap<String, TextureHandle>,
    /// Colour of what is switched on: the one picked in Windows.
    dirty: bool,
}

/// The brightness slider on its way along with a display that dims or comes back.
struct Glide {
    from: f32,
    start: Instant,
    secs: f32,
}
impl Glide {
    fn at(&self, to: f32, now: Instant) -> f32 {
        faded(
            self.from,
            to,
            now.saturating_duration_since(self.start).as_secs_f32() / self.secs,
        )
    }
    fn over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start).as_secs_f32() >= self.secs
    }
}

/// The part of a slider tile that can be dragged.
fn track(r: egui::Rect) -> egui::Rangef {
    egui::Rangef::new(r.left() + 42.0, r.right() - 46.0)
}
/// The bar and knob of a slider; without the knob while nobody knows where it is.
fn slider(p: &Painter, x: egui::Rangef, y: f32, v: Option<f32>, ink: Color32, fade: f32) {
    let bar = |a: f32, b: f32| egui::Rect::from_min_max(pos2(a, y - 3.0), pos2(b, y + 3.0));
    p.rect_filled(bar(x.min, x.max), 3.0, ink.gamma_multiply(0.2));
    if let Some(v) = v {
        let at = x.min + x.span() * v;
        p.rect_filled(bar(x.min, at), 3.0, ink);
        p.circle_filled(pos2(at, y + 0.8), 9.0, Color32::from_black_alpha((40.0 * fade) as u8));
        p.circle_filled(pos2(at, y), 8.5, Color32::WHITE.gamma_multiply(fade));
    }
}

/// One display on the page with the brightness of each.
#[derive(Clone, PartialEq)]
struct Lamp {
    id: String,
    name: String,
    main: bool,
}
const LAMP: f32 = 62.0;
fn lamps(all: &[win::Display]) -> Vec<Lamp> {
    if all.is_empty() {
        return vec![Lamp {
            id: String::new(),
            name: "Display".into(),
            main: true,
        }];
    }
    all.iter()
        .enumerate()
        .map(|(i, d)| {
            // Two of the same kind are told apart by a number.
            let twins = all.iter().filter(|o| o.name == d.name).count();
            let n = all[..=i].iter().filter(|o| o.name == d.name).count();
            Lamp {
                id: d.id.clone(),
                name: if twins > 1 {
                    format!("{} ({n})", d.name)
                } else {
                    d.name.clone()
                },
                main: d.main,
            }
        })
        .collect()
}
/// How high the page is with so many displays.
fn page(n: usize) -> f32 {
    nearby::HEAD + n as f32 * LAMP + 6.0 + nearby::FOOT
}
/// Where the display `i` of `n` is on it; they move closer together when there is no room.
fn lamp(card: egui::Rect, i: usize, n: usize) -> egui::Rect {
    let high = ((card.height() - nearby::HEAD - 6.0 - nearby::FOOT) / n as f32).min(LAMP);
    egui::Rect::from_min_size(
        pos2(card.left(), card.top() + nearby::HEAD + i as f32 * high),
        vec2(card.width(), high),
    )
}
/// How high a page to choose from is with `n` rows; that of the sound has the volume above them.
fn choices(what: Page, n: usize) -> f32 {
    page((what == Page::Sound) as usize) + n.max(1) as f32 * ROW + 4.0
}
const ROW: f32 = 42.0;
/// Where the volume and the row `i` of `n` are on it.
fn loud(card: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(pos2(card.left(), card.top() + nearby::HEAD), vec2(card.width(), LAMP))
}
fn choice(what: Page, card: egui::Rect, i: usize, n: usize) -> egui::Rect {
    let r = loud(card);
    let top = 2.0 + if what == Page::Sound { r.bottom() } else { r.top() };
    let high = ((nearby::foot(card).top() - 6.0 - top) / n.max(1) as f32).min(ROW);
    egui::Rect::from_min_size(
        pos2(card.left() + 8.0, top + i as f32 * high),
        vec2(card.width() - 16.0, high),
    )
}
/// What the pointer is over on a page.
const BACK: usize = usize::MAX;
const FOOT: usize = usize::MAX - 1;

/// Where the round switch in a wide tile is.
fn knob(r: egui::Rect) -> egui::Pos2 {
    pos2(r.left() + CELL / 2.0, r.center().y)
}

impl Panel {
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
            glass: vec![],
            skin: Skin::menus(&Default::default(), true),
            places: vec![],
            tiles: vec![],
            edit: egui::Rect::NOTHING,
            open: false,
            closed: None,
            fading: None,
            showed: Show::Tiles,
            direct: false,
            beat: Default::default(),
            opened: Instant::now(),
            rect: (0, 0, 1, 1),
            scale: 1.0,
            state: State::default(),
            drag: None,
            moved: None,
            glide: None,
            hover: None,
            buttons: false,
            wants: Wants::default(),
            player: false,
            list: None,
            bright: false,
            page: None,
            asked: Instant::now(),
            lamps: lamps(&[]),
            card: egui::Rect::NOTHING,
            typing: false,
            covered: false,
            over: None,
            pressed: None,
            pull: None,
            shown: 0,
            art: None,
            icons: HashMap::new(),
            dirty: false,
        }
    }
    pub fn forget_icons(&mut self) {
        self.icons.clear();
        self.dirty = true;
    }
    /// An app has another icon than before.
    pub fn new_icon(&mut self, id: &str) {
        self.icons.remove(id);
        self.dirty = true;
    }
    pub fn mark(&mut self) {
        self.dirty = true;
    }
    /// The next click is on another monitor, so it isn't the one that closed it.
    pub fn elsewhere(&mut self) {
        self.closed = None;
    }

    /// What it shows now.
    fn shows(&self) -> Show {
        match &self.list {
            Some(l) => Show::List(l.kind),
            None if self.player && self.direct => Show::Player,
            None => Show::Tiles,
        }
    }
    /// Opens under the menu bar's icon, whose right edge is at `right`, or closes. The player opens around `right`.
    pub fn toggle(&mut self, gpu: &Gpu, sh: &mut Shared, right: i32, top: i32, show: Show) {
        let (mut showed, alone) = (self.shows(), show == Show::Player);
        if self.open && showed != show && (alone || showed == Show::Player) {
            // It belongs somewhere else.
            self.close(sh);
            (self.closed, showed) = (None, show);
        }
        if self.open {
            if let Show::List(k) = show
                && showed != show
            {
                self.show_list(sh, k);
                self.direct = true;
                return;
            }
            return self.close(sh);
        }
        // The same click has just closed it; only one that asks for something else opens it again.
        if self.closed.is_some_and(|t| t.elapsed().as_millis() < 250)
            && (self.showed == show || show == Show::Tiles && self.showed != Show::Player)
        {
            return;
        }
        win::set_visible(self.hwnd, false);
        if self.fading.take().is_some() {
            win::let_through(self.hwnd, false);
        }
        let (scr, dpi) = (win::screen(), win::scale(&self.window) as f32);
        let (places, rows) = pack(&sh.cfg.control.items);
        let tall = rows as f32 * (CELL + GAP) + EDIT;
        // Shrinks rather than running off the screen.
        let room = (scr.bottom - top) as f32 / dpi - 20.0;
        // Room for the full player, so that changing over doesn't move the window.
        let has = |c: &Control| sh.cfg.control.items.contains(c);
        let high = if alone {
            PLAYER.y
        } else if has(&Control::Media) {
            tall.max(PLAYER.y + GAP + EDIT)
        } else {
            tall
        };
        // And for a list one can work with.
        let high = if !alone && (show != Show::Tiles || has(&Control::Wifi) || has(&Control::Bluetooth)) {
            high.max(340.0)
        } else {
            high
        };
        self.lamps = lamps(&sh.snap.displays);
        let high = if !alone && has(&Control::Brightness) {
            high.max(page(self.lamps.len()) + GAP + EDIT)
        } else {
            high
        };
        // The keys for the pages open them without any tile.
        let high = if !alone {
            high.max(choices(Page::Sound, self.state.outputs.len().max(6)) + GAP + EDIT)
        } else {
            high
        };
        let s = dpi * sh.cfg.popups.min(room / high);
        self.scale = s;
        let at = |p: &(usize, usize), (w, h): (usize, usize)| {
            egui::Rect::from_min_size(
                pos2(LEFT + p.0 as f32 * (CELL + GAP), MARGIN + p.1 as f32 * (CELL + GAP)),
                vec2(w as f32 * (CELL + GAP) - GAP, h as f32 * (CELL + GAP) - GAP),
            )
        };
        self.tiles = sh
            .cfg
            .control
            .items
            .iter()
            .zip(&places)
            .map(|(c, p)| Tile {
                what: c.clone(),
                rect: at(p, c.info().2),
            })
            .collect();
        self.edit =
            egui::Rect::from_center_size(pos2(LEFT + WIDE / 2.0, MARGIN + tall - EDIT / 2.0), vec2(118.0, EDIT));
        let (w, h, m) = (
            ((PLAYER.x + 2.0 * MARGIN) * s).ceil() as i32,
            ((high + 2.0 * MARGIN) * s).ceil() as i32,
            (MARGIN * s) as i32,
        );
        let x = if alone { right - w / 2 } else { right - w + m }
            .min(scr.right - w + m - (10.0 * dpi) as i32)
            .max(scr.left - m);
        self.rect = (x, top - m, w, h);
        self.surface.resize(gpu, w as u32, h as u32);
        self.skin = Skin::menus(&sh.cfg, sh.dark());
        if let Some(px) = win::grab(x, top - m, w, h) {
            self.surface
                .set_backdrop(gpu, &crate::worker::readable(&px, self.skin.dark));
        }
        self.scene.appearance.dark = self.skin.dark;
        self.scene.appearance.transparency = self.skin.transparency(&sh.cfg.glass);
        self.scene.appearance.reduce_motion = sh.cfg.reduce_motion;
        self.scene.set_light_angle(sh.cfg.glass.light_angle);
        (self.list, self.bright, self.page, self.opened) = (None, false, None, Instant::now());
        self.direct = alone;
        if let Show::List(k) = show {
            self.show_list(sh, k);
            self.direct = true;
        } else {
            self.fill(sh, alone);
        }
        (self.open, self.hover, self.drag, self.buttons) = (true, None, None, win::mouse_down());
        let _ = sh.system.send(Cmd::Watch(true));
        let _ = sh.system.send(Cmd::Outputs);
        if has(&Control::Power) {
            let _ = sh.system.send(Cmd::Powers);
        }
        self.draw(gpu, sh);
        win::place(self.hwnd, x, self.rect.1, w, h);
        win::set_visible(self.hwnd, true);
    }

    /// Lays the glass for the tiles or for the full player.
    fn fill(&mut self, sh: &Shared, player: bool) {
        for g in self.glass.drain(..) {
            self.scene.remove(g);
        }
        while self.scene.update(0.1) {}
        let mut m = self.skin.panel(&sh.cfg.glass);
        self.places.clear();
        if !sh.cfg.control.edge {
            m = Material {
                specular: 0.0,
                rim: 0.0,
                rim_shade: 0.0,
                hairline: 0.0,
                edge: 0.0,
                ..m
            };
        }
        let card = egui::Rect::from_min_size(pos2(MARGIN, MARGIN), PLAYER);
        if let Some(high) = self.tall() {
            self.card = egui::Rect::from_min_size(pos2(LEFT, MARGIN), vec2(WIDE, high));
        }
        let all: Vec<_> = if self.paged() {
            vec![self.card, self.back()]
        } else if player && self.direct {
            vec![card]
        } else if player {
            vec![card, parts(1).iter().find(|p| p.0 == Part::Back).unwrap().1]
        } else {
            self.tiles.iter().map(|t| t.rect).chain([self.edit]).collect()
        };
        for r in all {
            let shape = if r.height() > CELL {
                Shape::Rounded(24.0)
            } else if r.width() > CELL * 3.0 {
                Shape::Rounded(22.0)
            } else {
                Shape::Capsule
            };
            self.places.push((
                r,
                match shape {
                    Shape::Rounded(r) => r,
                    _ => r.size().min_elem() / 2.0,
                },
            ));
            self.glass.push(
                self.scene.add(
                    Glass::new(Rect::new(r.left(), r.top(), r.width(), r.height()))
                        .shape(shape)
                        .material(m),
                ),
            );
        }
        (self.player, self.opened, self.over, self.pressed, self.pull, self.dirty) =
            (player, Instant::now(), None, None, None, true);
    }

    /// A list or the displays show, with a way back to the tiles.
    fn paged(&self) -> bool {
        self.list.is_some() || self.bright || self.page.is_some()
    }
    /// How high the glass of that page is meant to be.
    fn tall(&self) -> Option<f32> {
        let most = self.rect.3 as f32 / self.scale - 2.0 * MARGIN - GAP - EDIT;
        let high = match &self.list {
            Some(l) => l.high(self.radio(l.kind)),
            None if self.bright => page(self.lamps.len()),
            None => {
                let what = self.page?;
                choices(what, what.lines(&self.state))
            }
        };
        Some(high.clamp(150.0, most))
    }
    /// How bright a display is as its slider shows it.
    fn bright_of(&self, l: &Lamp) -> Option<f32> {
        if l.main {
            self.lit()
        } else {
            self.state.others.get(&l.id).copied()
        }
    }
    fn show_bright(&mut self, sh: &Shared) {
        (self.bright, self.direct) = (true, false);
        let _ = sh.system.send(Cmd::Others);
        self.fill(sh, false);
    }

    pub fn show_page(&mut self, sh: &Shared, what: Page) {
        self.leave(sh);
        (self.page, self.direct, self.asked) = (Some(what), false, Instant::now());
        let _ = sh.system.send(what.asks());
        self.fill(sh, false);
    }
    /// Nobody looks for wireless displays any more.
    fn leave(&self, sh: &Shared) {
        if self.page == Some(Page::Cast) {
            let _ = sh.system.send(Cmd::Casts(false));
        }
    }
    /// The row of a page that is there.
    fn row(&self, p: egui::Pos2) -> Option<usize> {
        let what = self.page.filter(|w| w.free(&self.state))?;
        let n = what.lines(&self.state);
        (0..what.rows(&self.state).len()).find(|&i| choice(what, self.card, i, n).contains(p))
    }
    /// Uses what is in a row of a page.
    fn choose(&mut self, sh: &Shared, what: Page, i: usize) -> Option<Act> {
        let o = what.rows(&self.state).into_iter().nth(i)?;
        let c = match what {
            // Only Windows itself can connect to one, or end it.
            Page::Cast => return self.leads(sh, what),
            _ if o.on => return None,
            Page::Sound => Cmd::Output(o.id),
            Page::Mic => Cmd::Input(o.id),
            Page::Project => Cmd::Project(*win::Project::ALL.get(i)?),
            Page::Power => Cmd::Power(o.id),
        };
        self.ask(sh, c);
        None
    }
    /// Goes where the bottom of a page leads.
    fn leads(&mut self, sh: &Shared, what: Page) -> Option<Act> {
        let act = self.finish(sh, what.settings());
        if act.is_some() && what == Page::Cast {
            crate::keys::let_cast();
        }
        act
    }

    /// Which symbol in the menu bar it belongs to while it is open.
    pub fn owner(&self) -> Option<Owner> {
        self.open.then_some(match self.shows() {
            Show::List(_) if self.direct => Owner::Wifi,
            Show::Player => Owner::Playing,
            _ => Owner::Control,
        })
    }
    pub fn close(&mut self, sh: &Shared) {
        if !self.open {
            return;
        }
        (self.open, self.closed, self.drag, self.showed) = (false, Some(Instant::now()), None, self.shows());
        // The list stays in view while it fades.
        if self.list.is_some() {
            let _ = sh.links.send(Ask::Look(None));
        }
        self.leave(sh);
        self.keyboard();
        let _ = sh.system.send(Cmd::Watch(false));
        (self.hover, self.over, self.pressed, self.pull) = (None, None, None, None);
        if self.scene.appearance.reduce_motion {
            (self.list, self.bright, self.page) = (None, false, None);
            return win::set_visible(self.hwnd, false);
        }
        self.fading = Some(0.0);
        win::fades(self.hwnd);
        for g in self.glass.drain(..) {
            self.scene.remove(g);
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
            && (self.open || self.fading())
            && rect == self.rect
        {
            self.surface
                .set_backdrop(gpu, &crate::worker::readable(px, self.scene.appearance.dark));
            self.dirty = true;
        }
    }

    pub fn update(&mut self, mut s: State) {
        if self.moved.is_some_and(|t| t.elapsed().as_millis() < 900) {
            (s.brightness, s.volume) = (self.state.brightness, self.state.volume);
            s.others.clone_from(&self.state.others);
        }
        self.wants.settle(&mut s, Instant::now());
        self.dirty |= s != self.state;
        self.state = s;
    }

    /// Whether it is on; None if this PC has none. Right after opening, that may only not be known yet.
    fn radio(&self, k: Kind) -> Option<bool> {
        let on = if k == Kind::Wifi {
            self.state.wifi
        } else {
            self.state.bluetooth
        };
        on.or((self.opened.elapsed().as_secs() < 3).then_some(true))
    }
    /// Back from the list to the tiles.
    fn back(&self) -> egui::Rect {
        egui::Rect::from_center_size(
            pos2(self.card.center().x, self.card.bottom() + GAP + EDIT / 2.0),
            vec2(118.0, EDIT),
        )
    }
    pub fn links(&mut self, l: Links) {
        if let Some(v) = &mut self.list
            && self.open
            && v.links != l
        {
            v.update(l);
            self.dirty = true;
        }
    }
    pub fn wheel(&mut self, lines: f32) {
        if let Some(l) = &mut self.list {
            l.wheel(lines);
            self.dirty = true;
        }
    }
    /// Takes the keyboard only while there is something to type.
    fn keyboard(&mut self) {
        let want = self.open && self.list.as_ref().is_some_and(|l| l.typing());
        if want == self.typing {
            return;
        }
        self.typing = want;
        if want {
            win::set_typing(self.hwnd);
            if win::AWAY == 0 {
                win::take_keyboard(self.hwnd);
            }
        } else {
            win::set_chrome(self.hwnd, false);
        }
    }
    /// Whether a password is typed here.
    pub fn takes_text(&self) -> bool {
        self.open && self.typing
    }
    pub fn insert(&mut self, text: &str) {
        if let Some(l) = self.list.as_mut().filter(|l| l.typing()) {
            l.insert(text);
            self.dirty = true;
        }
    }
    pub fn key(&mut self, sh: &Shared, e: &winit::event::KeyEvent) -> Option<Act> {
        use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
        let l = self.list.as_mut().filter(|l| l.typing() && e.state.is_pressed())?;
        self.dirty = true;
        match &e.logical_key {
            Key::Named(NamedKey::Enter) => {
                let d = l.enter();
                return self.make(sh, d);
            }
            Key::Named(NamedKey::Backspace) => l.back(),
            _ if win::ctrl_down() && !win::alt_down() => {
                if e.physical_key == PhysicalKey::Code(KeyCode::KeyV) {
                    l.insert(&win::clipboard());
                }
            }
            _ => {
                if let Some(t) = &e.text {
                    l.insert(t);
                }
            }
        }
        None
    }
    /// Does what the list asks for.
    fn make(&mut self, sh: &Shared, d: Option<Do>) -> Option<Act> {
        self.dirty = true;
        match d? {
            Do::Switch(k, on) => {
                self.ask(
                    sh,
                    if k == Kind::Wifi {
                        Cmd::Wifi(on)
                    } else {
                        Cmd::Bluetooth(on)
                    },
                );
                // Found again once it is back on.
                if let Some(l) = &mut self.list {
                    l.links = Links::default();
                }
            }
            Do::Ask(a) => {
                let _ = sh.links.send(a);
            }
            Do::Settings(k) => {
                return self.finish(
                    sh,
                    Some(Act::Open(
                        if k == Kind::Wifi {
                            "ms-settings:network-wifi"
                        } else {
                            "ms-settings:bluetooth"
                        }
                        .into(),
                    )),
                );
            }
        }
        None
    }
    fn show_list(&mut self, sh: &Shared, k: Kind) {
        (self.list, self.direct) = (Some(List::new(k)), false);
        let _ = sh.links.send(Ask::Look(Some(k)));
        self.fill(sh, false);
    }

    pub fn place(&self) -> (i32, i32, i32, i32) {
        self.rect
    }
    fn at(&self, c: (i32, i32)) -> egui::Pos2 {
        pos2(
            (c.0 - self.rect.0) as f32 / self.scale,
            (c.1 - self.rect.1) as f32 / self.scale,
        )
    }
    /// The tile under a point; the last number is the edit button.
    fn hit(&self, p: egui::Pos2) -> Option<usize> {
        self.tiles
            .iter()
            .map(|t| t.rect)
            .chain([self.edit])
            .position(|r| r.contains(p))
    }

    /// Follows the pointer with the slider that is held.
    fn slide(&mut self, sh: &Shared, x: f32) {
        let Some(i) = self.drag else {
            return;
        };
        if self.bright {
            return self.slide_lamp(sh, i, x);
        }
        let (volume, r) = if self.page.is_some() {
            (true, track(loud(self.card)))
        } else {
            (self.tiles[i].what == Control::Volume, track(self.tiles[i].rect))
        };
        let v = ((x - r.min) / r.span()).clamp(0.0, 1.0);
        if !volume {
            self.glide = None;
        }
        let now = if volume {
            self.state.volume.map(|v| v.0)
        } else {
            self.state.brightness
        };
        if now.is_none_or(|n| (n - v).abs() < 0.004) {
            return;
        }
        let c = if volume {
            self.state.volume = Some((v, false));
            Cmd::Volume(v)
        } else {
            self.state.brightness = Some(v);
            Cmd::Brightness(v)
        };
        let _ = sh.system.send(c);
        (self.moved, self.dirty) = (Some(Instant::now()), true);
    }

    fn slide_lamp(&mut self, sh: &Shared, i: usize, x: f32) {
        let Some(l) = self.lamps.get(i).cloned() else {
            return;
        };
        let r = track(lamp(self.card, i, self.lamps.len()));
        let v = ((x - r.min) / r.span()).clamp(0.0, 1.0);
        if l.main {
            self.glide = None;
        }
        if self.bright_of(&l).is_none_or(|n| (n - v).abs() < 0.004) {
            return;
        }
        let c = if l.main {
            Cmd::Brightness(v)
        } else {
            Cmd::Other(l.id, v)
        };
        pretend(&mut self.state, &c);
        let _ = sh.system.send(c);
        (self.moved, self.dirty) = (Some(Instant::now()), true);
    }

    /// The brightness as the slider shows it.
    fn lit(&self) -> Option<f32> {
        self.state
            .brightness
            .map(|to| self.glide.as_ref().map_or(to, |g| g.at(to, Instant::now())))
    }
    /// Shows the result at once and sends the command.
    fn ask(&mut self, sh: &Shared, c: Cmd) {
        let lit = self.lit();
        pretend(&mut self.state, &c);
        // Exactly as long as the display takes; with no time set, both jump.
        if let Cmd::Dim(_, secs) = c
            && !self.scene.appearance.reduce_motion
        {
            self.glide = lit.filter(|_| secs > 0.0).map(|from| Glide {
                from,
                start: Instant::now(),
                secs,
            });
        }
        self.wants.ask(c.clone());
        let _ = sh.system.send(c);
        self.dirty = true;
    }

    fn part(&self, p: egui::Pos2) -> Option<Part> {
        parts(self.state.media.as_ref().map_or(1, |m| m.players.len()))
            .into_iter()
            .find(|r| r.1.contains(p) && !(self.direct && r.0 == Part::Back))
            .map(|r| r.0)
    }
    /// Follows the pointer with the player's timeline.
    fn drag_part(&mut self, x: f32) {
        let Some(part) = self.pressed.filter(|p| matches!(p, Part::Seek)) else {
            return;
        };
        let r = parts(1).into_iter().find(|p| p.0 == part).unwrap().1;
        let v = ((x - r.left()) / r.width()).clamp(0.0, 1.0);
        if self.state.media.as_ref().is_some_and(|m| m.seek) {
            self.dirty |= self.pull != Some(v);
            self.pull = Some(v);
        }
    }
    /// The timeline was let go: only now does the player jump.
    fn drop_part(&mut self, sh: &Shared) {
        if let Some(v) = self.pull.take()
            && let Some(m) = &self.state.media
        {
            let to = m.length.mul_f32(v);
            self.ask(sh, Cmd::Seek(to));
        }
    }
    fn click_part(&mut self, sh: &Shared, part: Part) -> Option<Act> {
        if part == Part::Back {
            self.fill(sh, false);
            return None;
        }
        let m = self.state.media.as_ref()?;
        let c = match part {
            Part::Play => Cmd::Play(!m.playing),
            Part::Next if m.next => Cmd::Next,
            Part::Previous if m.previous => Cmd::Previous,
            Part::Shuffle => Cmd::Shuffle(!m.shuffle?),
            Part::Repeat => Cmd::Repeat(match m.repeat? {
                Repeat::Off => Repeat::All,
                Repeat::All => Repeat::One,
                Repeat::One => Repeat::Off,
            }),
            Part::Source(i) if m.players.len() > 1 => Cmd::Player(m.players.get(i).filter(|p| **p != m.id)?.clone()),
            Part::Source(_) | Part::Cover => {
                let (id, _, win) = app(sh, &m.id)?;
                return self.finish(sh, Some(win.map_or(Act::Launch(id), Act::Activate)));
            }
            _ => return None,
        };
        self.ask(sh, c);
        None
    }

    pub fn press(&mut self, sh: &Shared, c: (i32, i32)) {
        let p = self.at(c);
        if self.list.is_some() || !self.open {
            return;
        }
        if self.bright {
            let n = self.lamps.len();
            self.drag = (0..n).find(|&i| {
                let r = lamp(self.card, i, n);
                r.contains(p) && track(r).expand(8.0).contains(p.x) && self.bright_of(&self.lamps[i]).is_some()
            });
            return self.slide(sh, p.x);
        }
        if let Some(what) = self.page {
            let r = loud(self.card);
            let on = what == Page::Sound
                && r.contains(p)
                && track(r).expand(8.0).contains(p.x)
                && self.state.volume.is_some();
            self.drag = on.then_some(0);
            return self.slide(sh, p.x);
        }
        if self.player {
            self.pressed = self.part(p);
            return self.drag_part(p.x);
        }
        let Some(i) = self.hit(p).filter(|&i| i < self.tiles.len()) else {
            return;
        };
        let t = &self.tiles[i];
        let held = match t.what {
            Control::Volume => self.state.volume.is_some(),
            Control::Brightness => self.state.brightness.is_some(),
            _ => false,
        };
        if held && track(t.rect).expand(8.0).contains(p.x) {
            self.drag = Some(i);
            self.slide(sh, p.x);
        }
    }

    pub fn release(&mut self, sh: &Shared, c: (i32, i32)) -> Option<Act> {
        if self.drag.take().is_some() || !self.open {
            return None;
        }
        let p = self.at(c);
        if self.bright {
            if self.back().contains(p) {
                self.bright = false;
                self.fill(sh, false);
            } else if nearby::foot(self.card).contains(p) {
                return self.finish(sh, Some(Act::Open("ms-settings:display".into())));
            }
            return None;
        }
        if let Some(what) = self.page {
            if self.back().contains(p) {
                self.leave(sh);
                self.page = None;
                self.fill(sh, false);
            } else if nearby::foot(self.card).contains(p) {
                return self.leads(sh, what);
            } else if let Some(i) = self.row(p) {
                return self.choose(sh, what, i);
            } else if what == Page::Sound && loud(self.card).contains(p) && p.x < track(loud(self.card)).min {
                let c = Cmd::Mute(!self.state.volume?.1);
                self.ask(sh, c);
            }
            return None;
        }
        if let Some(l) = &self.list {
            if self.back().contains(p) {
                self.list = None;
                let _ = sh.links.send(Ask::Look(None));
                self.fill(sh, false);
                return None;
            }
            let (on, card) = (self.radio(l.kind), self.card);
            let d = self.list.as_mut()?.click(card, on, p);
            return self.make(sh, d);
        }
        if self.player {
            self.drag_part(p.x);
            self.drop_part(sh);
            // A click counts where it started.
            let part = self.pressed.take().filter(|x| self.part(p) == Some(*x))?;
            return self.click_part(sh, part);
        }
        let i = self.hit(p)?;
        let Some(t) = self.tiles.get(i) else {
            self.close(sh);
            return Some(Act::Controls);
        };
        let (what, r) = (t.what.clone(), t.rect);
        let wide = what.info().2 == (2, 1);
        self.dirty = true;
        let cmd = match what {
            Control::Media => {
                if p.y < r.center().y + 12.0 {
                    self.direct = false;
                    self.fill(sh, true);
                    return None;
                }
                let on = self.state.media.as_ref()?.playing;
                Some(match (p.x - r.center().x) / 26.0 {
                    d if d < -0.5 => Cmd::Previous,
                    d if d > 0.5 => Cmd::Next,
                    _ => Cmd::Play(!on),
                })
            }
            Control::Volume if p.x < track(r).min => self.state.volume.map(|v| Cmd::Mute(!v.1)),
            Control::Volume if p.x > track(r).max + 8.0 => {
                self.show_page(sh, Page::Sound);
                return None;
            }
            Control::Volume => return None,
            // The next one; its symbol and its name change with it.
            Control::Power if !self.state.power.is_empty() => crate::power::next(&self.state.power).map(Cmd::Power),
            Control::Output | Control::Project | Control::Cast => {
                let page = match what {
                    Control::Output => Page::Sound,
                    Control::Project => Page::Project,
                    _ => Page::Cast,
                };
                self.show_page(sh, page);
                return None;
            }
            Control::Brightness => {
                if p.x > track(r).max + 8.0 {
                    self.show_bright(sh);
                }
                return None;
            }
            Control::Dim => {
                self.state.brightness?;
                Some(Cmd::Dim(
                    if self.state.dim.is_some() {
                        None
                    } else {
                        Some(sh.cfg.control.dim as f32 / 100.0)
                    },
                    if self.state.dim.is_some() {
                        sh.cfg.control.dim_out
                    } else {
                        sh.cfg.control.dim_in
                    },
                ))
            }
            // Its symbol switches it, the rest with the arrow opens the networks.
            Control::Wifi if self.state.wifi.is_some() && p.distance(knob(r)) >= CELL / 2.0 => {
                self.show_list(sh, Kind::Wifi);
                return None;
            }
            _ if !wide || p.distance(knob(r)) < CELL / 2.0 => {
                what.on(&self.state, sh.snap.dark).and_then(|on| what.switch(!on))
            }
            _ => None,
        };
        if let Some(c) = cmd {
            self.ask(sh, c);
            return None;
        }
        self.finish(sh, what.opens())
    }
    /// A right click on Bluetooth lists the devices, one on the microphone all there are, and one on the power mode
    /// all of those.
    pub fn right(&mut self, sh: &Shared, c: (i32, i32)) -> Option<Act> {
        if self.player || self.paged() || !self.open {
            return None;
        }
        let what = self.tiles.get(self.hit(self.at(c))?)?.what.clone();
        if what == Control::Bluetooth && self.state.bluetooth.is_some() {
            self.show_list(sh, Kind::Bluetooth);
            return None;
        }
        let list = match what {
            Control::Mic => Some(Page::Mic),
            Control::Power => Some(Page::Power),
            _ => None,
        };
        if let Some(p) = list {
            self.show_page(sh, p);
            return None;
        }
        let page = match what {
            Control::Bluetooth => "ms-settings:bluetooth",
            _ => return None,
        };
        self.finish(sh, Some(Act::Open(page.into())))
    }
    fn finish(&mut self, sh: &Shared, act: Option<Act>) -> Option<Act> {
        if act.is_some() {
            self.close(sh);
        }
        // Test builds only say what they would open.
        if win::AWAY != 0 {
            println!("would open {act:?}");
            return None;
        }
        act
    }

    pub fn tick(&mut self, gpu: &Gpu, sh: &mut Shared, dt: f32, c: (i32, i32)) -> bool {
        if let Some(t) = &mut self.fading {
            *t += dt;
            if *t >= out() {
                (self.fading, self.list, self.bright, self.page) = (None, None, false, None);
                win::set_visible(self.hwnd, false);
                win::let_through(self.hwnd, false);
                return false;
            }
            gpu::fade_away(&mut self.scene, dt, out());
            self.draw(gpu, sh);
            return true;
        }
        if !self.open {
            return false;
        }
        let (down, p) = (win::mouse_down(), self.at(c));
        // Between the tiles still counts as inside.
        let inside = if self.paged() {
            self.card.union(self.back())
        } else {
            egui::Rect::from_min_max(
                pos2(if self.player { MARGIN } else { LEFT }, MARGIN),
                pos2(
                    MARGIN + PLAYER.x,
                    if self.player && self.direct {
                        MARGIN + PLAYER.y
                    } else if self.player {
                        MARGIN + PLAYER.y + GAP + EDIT
                    } else {
                        self.edit.bottom()
                    },
                ),
            )
        }
        .contains(p);
        let left = (down && !self.buttons && !inside) || win::escape_down();
        if left && !self.covered || sh.full() {
            self.close(sh);
            return false;
        }
        self.buttons = down;
        if !down {
            self.drag = None;
            self.drop_part(sh);
        } else {
            self.drag_part(p.x);
        }
        self.slide(sh, p.x);
        let on = self.list.as_ref().and_then(|l| self.radio(l.kind));
        let (mut flowing, still) = (false, self.scene.appearance.reduce_motion);
        if let Some(l) = &mut self.list {
            self.dirty |= l.hover(self.card, on, p);
            flowing = l.flow(on, dt, still);
        }
        let known = lamps(&sh.snap.displays);
        if known != self.lamps {
            // Another display counts under the pointer now.
            (self.lamps, self.dirty) = (known, true);
            if self.bright {
                self.drag = None;
                let _ = sh.system.send(Cmd::Others);
            }
        }
        // Something may be plugged in meanwhile.
        if let Some(what) = self.page
            && self.asked.elapsed() > Duration::from_secs(1)
        {
            self.asked = Instant::now();
            let _ = sh.system.send(what.asks());
        }
        if let Some(high) = self.tall() {
            // Grows and shrinks with what it lists. The same glass stays: new glass would appear all over again.
            let old = self.card.height();
            if high != old {
                self.card.max.y = self.card.min.y + if still { high } else { ease(old, high, dt) };
                for (i, r) in [self.card, self.back()].into_iter().enumerate() {
                    self.places[i].0 = r;
                    self.scene
                        .place(self.glass[i], Rect::new(r.left(), r.top(), r.width(), r.height()));
                }
                flowing = true;
            }
            self.dirty |= flowing;
            self.keyboard();
        }
        let hover = if self.paged() {
            let foot = (self.bright || self.page.is_some()) && nearby::foot(self.card).contains(p);
            let back = self.back().contains(p).then_some(BACK);
            back.or(foot.then_some(FOOT)).or(self.row(p))
        } else {
            self.hit(p).filter(|_| !self.player)
        };
        let over = self.part(p).filter(|_| self.player);
        self.dirty |= over != self.over;
        self.over = over;
        let shown = self
            .state
            .media
            .as_ref()
            .filter(|_| self.player)
            .map_or(0, |m| m.position().as_millis() / 250);
        self.dirty |= shown != self.shown;
        self.shown = shown;
        self.dirty |= hover != self.hover;
        self.hover = hover;
        if let Some(g) = &self.glide {
            (flowing, self.dirty) = (true, true);
            if g.over(Instant::now()) {
                self.glide = None;
            }
        }
        if self.player && self.open {
            let media = self.state.media.as_ref().filter(|m| m.playing);
            let who = || media.map(|m| who(sh, &m.id));
            flowing |= self.beat.step(who, sh.cfg.reduce_motion, Instant::now());
        }
        let moving = gpu::flow(&mut self.scene, dt) || flowing || self.opened.elapsed().as_secs_f32() < 0.2;
        if moving || self.dirty {
            self.draw(gpu, sh);
        }
        moving || self.dirty
    }

    fn draw(&mut self, gpu: &Gpu, sh: &mut Shared) {
        let (dark, system_dark) = (self.skin.dark, sh.snap.dark);
        for t in &self.tiles {
            if let Control::App(a) = &t.what
                && !self.icons.contains_key(&a.id)
                && let Some(i) = sh.icon(&a.id)
            {
                self.icons.insert(
                    a.id.clone(),
                    self.ctx
                        .load_texture(&a.id, i.art[1].clone(), egui::TextureOptions::LINEAR),
                );
            }
        }
        let cover = self.state.media.as_ref().and_then(|m| m.art.clone());
        if self.art.as_ref().map(|a| Arc::as_ptr(&a.0)) != cover.as_ref().map(|c| Arc::as_ptr(&c[0])) {
            self.art = cover.map(|c| {
                let t = c
                    .clone()
                    .map(|a| self.ctx.load_texture("cover", a, egui::TextureOptions::LINEAR));
                (c[0].clone(), t)
            });
        }
        let ink = if dark { Color32::WHITE } else { Color32::from_gray(20) };
        let fade = if let Some(t) = self.fading {
            (1.0 - t / out()).clamp(0.0, 1.0)
        } else if self.scene.appearance.reduce_motion {
            1.0
        } else {
            (self.opened.elapsed().as_secs_f32() / POP.duration * 2.0).clamp(0.0, 1.0)
        };
        let ink = ink.gamma_multiply(fade);
        let (faint, uv) = (
            ink.gamma_multiply(0.62),
            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        );
        let names: Vec<String> = self
            .state
            .media
            .iter()
            .flat_map(|m| &m.players)
            .map(|id| app_name(sh, id))
            .collect();
        let title = match &self.state.media {
            Some(m) if m.title.trim().is_empty() => app_name(sh, &m.id),
            Some(m) => m.title.clone(),
            None => "Not Playing".into(),
        };
        let accent = crate::accent::deep();
        let (s, lit) = (&self.state, self.lit());
        let out = gpu::paint_frame(&self.ctx, self.surface.size(), self.scale, |p| {
            if let Some(l) = &self.list {
                l.draw(p, self.card, self.radio(l.kind), (ink, accent), fade);
                return back(p, self.back(), self.hover.is_some(), ink);
            }
            if self.bright {
                nearby::frame(
                    p,
                    self.card,
                    "Displays",
                    "Display Settings",
                    self.hover == Some(FOOT),
                    ink,
                );
                for (i, l) in self.lamps.iter().enumerate() {
                    let r = lamp(self.card, i, self.lamps.len());
                    let v = self.bright_of(l);
                    let much = v.map(|v| format!("{:.0}%", v * 100.0));
                    let ends = [("\u{E706}", 14.0), ("\u{E706}", 18.0)];
                    level(p, r, (&l.name, much), ends, v, (ink, faint), fade);
                }
                return back(p, self.back(), self.hover == Some(BACK), ink);
            }
            if let Some(what) = self.page {
                let (title, below) = what.words();
                nearby::frame(p, self.card, title, below, self.hover == Some(FOOT), ink);
                if what == Page::Sound {
                    let (v, muted) = s.volume.unwrap_or_default();
                    let much = s.volume.map(|_| {
                        if muted {
                            "Muted".into()
                        } else {
                            format!("{:.0}%", v * 100.0)
                        }
                    });
                    let ends = [(crate::bar::speaker(v, muted), 14.0), ("\u{E995}", 16.0)];
                    let v = s.volume.map(|_| if muted { 0.0 } else { v });
                    level(p, loud(self.card), ("Volume", much), ends, v, (ink, faint), fade);
                }
                let (rows, n) = (what.rows(s), what.lines(s));
                let shade = if what.free(s) { ink } else { ink.gamma_multiply(0.4) };
                for (i, o) in rows.iter().enumerate() {
                    let r = choice(what, self.card, i, n);
                    if self.hover == Some(i) {
                        p.rect_filled(r, 9.0, ink.gamma_multiply(0.1));
                    }
                    let (at, size) = (pos2(r.left() + 24.0, r.center().y), (r.height() / 2.0 - 5.0).min(14.0));
                    let (under, over) = if o.on {
                        (accent.gamma_multiply(fade), Color32::WHITE.gamma_multiply(fade))
                    } else {
                        (shade.gamma_multiply(0.14), shade)
                    };
                    p.circle_filled(at, size, under);
                    p.text(at, Align2::CENTER_CENTER, o.glyph, gpu::icons(size), over);
                    let font = if o.on { gpu::bold(12.5) } else { gpu::font(12.5) };
                    let x = r.left() + 46.0;
                    text(p, pos2(x, r.center().y), &o.name, font, shade, r.right() - x - 10.0);
                }
                if let Some(note) = what.note(s) {
                    let r = choice(what, self.card, rows.len(), n);
                    let at = pos2(r.left() + 10.0, r.center().y);
                    text(p, at, note, gpu::font(12.5), faint, r.width() - 20.0);
                }
                return back(p, self.back(), self.hover == Some(BACK), ink);
            }
            if self.player {
                return player(
                    p,
                    s,
                    (&names, &title, self.direct),
                    &self.beat,
                    self.art.as_ref().map(|a| &a.1[1]),
                    self.over.filter(|_| self.pressed.is_none()).or(self.pressed),
                    self.pull,
                    (ink, accent),
                    fade,
                );
            }
            for (i, t) in self.tiles.iter().enumerate() {
                let (r, (name, glyph, size)) = (t.rect, t.what.info());
                let power = s.power.iter().find(|o| o.on && t.what == Control::Power);
                let glyph = power.map_or(glyph, |o| o.glyph);
                let m = r.center();
                let on = t.what.on(s, system_dark);
                let hot = self.hover == Some(i);
                match t.what {
                    Control::Media => {
                        let cover = egui::Rect::from_min_size(r.min + vec2(14.0, 14.0), vec2(38.0, 38.0));
                        if let Some((_, a)) = &self.art {
                            p.add(
                                egui::epaint::RectShape::filled(cover, 8.0, Color32::WHITE.gamma_multiply(fade))
                                    .with_texture(a[0].id(), uv),
                            );
                        } else {
                            p.rect_filled(cover, 8.0, ink.gamma_multiply(0.14));
                            p.text(cover.center(), Align2::CENTER_CENTER, glyph, gpu::icons(17.0), faint);
                        }
                        let artist = s.media.as_ref().map_or("", |m| &m.artist);
                        text(
                            p,
                            pos2(r.left() + 14.0, r.top() + 63.0),
                            &title,
                            gpu::bold(12.5),
                            ink,
                            r.width() - 26.0,
                        );
                        text(
                            p,
                            pos2(r.left() + 14.0, r.top() + 79.0),
                            artist,
                            gpu::font(11.5),
                            faint,
                            r.width() - 26.0,
                        );
                        let playing = s.media.as_ref().is_some_and(|m| m.playing);
                        for (dx, g, size) in [
                            (-38.0, Mark::Previous, 12.0),
                            (0.0, if playing { Mark::Pause } else { Mark::Play }, 17.0),
                            (38.0, Mark::Next, 12.0),
                        ] {
                            mark(
                                p,
                                pos2(m.x + dx, r.bottom() - 25.0),
                                size,
                                g,
                                if s.media.is_some() { ink } else { faint },
                            );
                        }
                    }
                    Control::Brightness | Control::Volume => {
                        let sound = t.what == Control::Volume;
                        let v = if sound {
                            s.volume.map(|v| if v.1 { 0.0 } else { v.0 })
                        } else {
                            lit
                        };
                        let ink = if v.is_some() { ink } else { faint };
                        p.text(r.min + vec2(16.0, 9.0), Align2::LEFT_TOP, name, gpu::bold(12.5), ink);
                        let (y, x) = (r.bottom() - 19.0, track(r));
                        let muted = sound && s.volume.is_some_and(|v| v.1);
                        p.text(
                            pos2(r.left() + 24.0, y),
                            Align2::CENTER_CENTER,
                            if sound {
                                s.volume.map_or(glyph, |v| crate::bar::speaker(v.0, v.1))
                            } else {
                                glyph
                            },
                            gpu::icons(14.0),
                            ink,
                        );
                        if let Some(v) = v
                            && (hot || self.drag == Some(i))
                        {
                            p.text(
                                pos2(r.right() - 16.0, r.top() + 10.0),
                                Align2::RIGHT_TOP,
                                if muted {
                                    "Muted".into()
                                } else {
                                    format!("{:.0}%", v * 100.0)
                                },
                                gpu::font(11.0),
                                ink,
                            );
                        }
                        if v.is_none() {
                            p.text(
                                pos2(x.min, y),
                                Align2::LEFT_CENTER,
                                "Not available on this display",
                                gpu::font(11.5),
                                faint,
                            );
                        }
                        if let Some(v) = v {
                            slider(p, x, y, Some(v), ink, fade);
                        }
                        p.text(
                            pos2(r.right() - 23.0, y),
                            Align2::CENTER_CENTER,
                            if sound { "\u{E7F5}" } else { "\u{E706}" },
                            gpu::icons(if sound { 16.0 } else { 18.0 }),
                            if hot { ink } else { faint },
                        );
                    }
                    _ if size == (2, 1) => {
                        let (k, on) = (knob(r), on == Some(true));
                        p.circle_filled(
                            k,
                            20.0,
                            if on {
                                Color32::WHITE.gamma_multiply(fade)
                            } else {
                                ink.gamma_multiply(if hot { 0.16 + crate::skin::marks().pointed } else { 0.16 })
                            },
                        );
                        crate::glyph::icon(p, k, glyph, 18.0, if on { accent.gamma_multiply(fade) } else { ink });
                        let below = match t.what {
                            Control::Wifi if on => s.network.as_deref().unwrap_or("Not connected"),
                            _ if on => "On",
                            _ => "Off",
                        };
                        let more = t.what == Control::Wifi && s.wifi.is_some();
                        let (x, w) = (k.x + 27.0, r.right() - k.x - if more { 50.0 } else { 37.0 });
                        if more {
                            p.text(
                                pos2(r.right() - 16.0, m.y),
                                Align2::CENTER_CENTER,
                                "\u{E76C}",
                                gpu::icons(9.0),
                                if hot { ink } else { faint },
                            );
                        }
                        text(
                            p,
                            pos2(x, m.y - 8.0),
                            if t.what == Control::Focus { "Focus" } else { name },
                            gpu::bold(12.5),
                            ink,
                            w,
                        );
                        text(p, pos2(x, m.y + 8.0), below, gpu::font(11.5), faint, w);
                    }
                    _ => {
                        let on = on == Some(true);
                        if on {
                            p.circle_filled(m, CELL / 2.0, Color32::WHITE.gamma_multiply(fade));
                        } else if hot {
                            p.circle_filled(m, CELL / 2.0, ink.gamma_multiply(crate::skin::marks().pointed));
                        }
                        if let Control::App(a) = &t.what {
                            if let Some(i) = self.icons.get(&a.id) {
                                p.image(
                                    i.id(),
                                    egui::Rect::from_center_size(m, vec2(40.0, 40.0)),
                                    uv,
                                    sh.cfg.dock.colour().gamma_multiply(fade),
                                );
                            }
                        } else {
                            crate::glyph::icon(p, m, glyph, 22.0, if on { accent.gamma_multiply(fade) } else { ink });
                        }
                    }
                }
            }
            if self.hover == Some(self.tiles.len()) {
                p.rect_filled(self.edit, EDIT / 2.0, ink.gamma_multiply(crate::skin::marks().pointed));
            }
            p.text(
                self.edit.center(),
                Align2::CENTER_CENTER,
                "Edit Controls",
                gpu::font(12.5),
                ink,
            );
            // Round tiles have no room for a name, so it shows while pointing at one.
            if let Some(t) = self.hover.and_then(|i| self.tiles.get(i))
                && t.what.info().2 == (1, 1)
            {
                let power = s.power.iter().find(|o| o.on && t.what == Control::Power);
                let g = p.layout_no_wrap(
                    power.map_or(t.what.info().0, |o| &o.name).into(),
                    gpu::font(11.5),
                    if dark { Color32::WHITE } else { Color32::from_gray(20) },
                );
                let half = g.size().x / 2.0 + 8.0;
                let c = pos2(
                    t.rect.center().x.clamp(LEFT + half - 8.0, LEFT + WIDE - half + 8.0),
                    t.rect.bottom() + 7.0,
                );
                let b = egui::Rect::from_center_size(c, vec2(half * 2.0, 19.0));
                p.rect_filled(
                    b,
                    6.0,
                    if dark {
                        Color32::from_gray(45)
                    } else {
                        Color32::from_gray(245)
                    },
                );
                p.galley(c - g.size() / 2.0, g, ink);
            }
        });
        let plates: Vec<Plate> = self
            .places
            .iter()
            .filter_map(|(r, c)| Plate::new(*r, *c, self.skin, fade))
            .collect();
        self.dirty = !self
            .surface
            .paint(gpu, &self.ctx, out, &self.scene, self.scale, &plates, &[]);
    }
}

/// The button back to the tiles.
fn back(p: &Painter, r: egui::Rect, hot: bool, ink: Color32) {
    if hot {
        p.rect_filled(r, EDIT / 2.0, ink.gamma_multiply(crate::skin::marks().pointed));
    }
    p.text(
        r.center() + vec2(-37.0, 0.5),
        Align2::CENTER_CENTER,
        "\u{E76B}",
        gpu::icons(10.0),
        ink,
    );
    p.text(
        r.center() + vec2(6.0, 0.0),
        Align2::CENTER_CENTER,
        "All Controls",
        gpu::font(12.5),
        ink,
    );
}

/// The full player. `over` is what the pointer is on or holds; `alone`, there are no tiles to go back to.
fn player(
    p: &Painter,
    s: &State,
    (names, title, alone): (&[String], &str, bool),
    beat: &crate::beat::Beat,
    art: Option<&TextureHandle>,
    over: Option<Part>,
    pull: Option<f32>,
    (ink, accent): (Color32, Color32),
    fade: f32,
) {
    let faint = ink.gamma_multiply(0.62);
    let m: Option<&Media> = s.media.as_ref();
    let line = |r: egui::Rect, v: f32, ink: Color32, big: bool| {
        let (y, h, at) = (r.center().y, if big { 3.5 } else { 2.5 }, r.left() + r.width() * v);
        p.rect_filled(
            egui::Rect::from_x_y_ranges(r.x_range(), y - h..=y + h),
            h,
            ink.gamma_multiply(0.2),
        );
        p.rect_filled(egui::Rect::from_x_y_ranges(r.left()..=at, y - h..=y + h), h, ink);
        if big {
            p.circle_filled(pos2(at, y), 7.0, Color32::WHITE.gamma_multiply(fade));
        }
    };
    for (part, r) in parts(names.len()) {
        let (c, hot) = (r.center(), over == Some(part));
        let button = |g: &str, size: f32, can: bool, on: bool| {
            if on {
                p.circle_filled(c, r.width() / 2.0 - 3.0, Color32::WHITE.gamma_multiply(fade));
            } else if hot && can {
                p.circle_filled(
                    c,
                    r.width() / 2.0 - 1.0,
                    ink.gamma_multiply(crate::skin::marks().pointed),
                );
            }
            p.text(
                c,
                Align2::CENTER_CENTER,
                g,
                gpu::icons(size),
                if on {
                    accent.gamma_multiply(fade)
                } else if can {
                    ink
                } else {
                    ink.gamma_multiply(0.3)
                },
            );
        };
        let filled = |g: Mark, size: f32, can: bool| {
            if hot && can {
                p.circle_filled(
                    c,
                    r.width() / 2.0 - 1.0,
                    ink.gamma_multiply(crate::skin::marks().pointed),
                );
            }
            mark(p, c, size, g, if can { ink } else { ink.gamma_multiply(0.3) });
        };
        match part {
            Part::Source(i) => {
                if let Some(name) = names.get(i) {
                    let (many, on) = (names.len() > 1, m.is_some_and(|m| m.players.get(i) == Some(&m.id)));
                    if many {
                        p.rect_filled(
                            r,
                            10.0,
                            ink.gamma_multiply(if on {
                                0.07 + crate::skin::marks().open
                            } else if hot {
                                0.07 + crate::skin::marks().pointed
                            } else {
                                0.07
                            }),
                        );
                    }
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        name.clone(),
                        if on && many { gpu::bold(11.5) } else { gpu::font(11.5) },
                        if on && many { ink } else { faint },
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - if many { 14.0 } else { 0.0 });
                    let g = p.layout_job(job);
                    // Alone it is a line of text like the ones under it.
                    p.galley(
                        if many {
                            c - g.size() / 2.0
                        } else {
                            pos2(r.left(), c.y - g.size().y / 2.0)
                        },
                        g,
                        ink,
                    );
                }
            }
            Part::Cover => {
                if let Some(a) = art {
                    p.add(
                        egui::epaint::RectShape::filled(r, 14.0, Color32::WHITE.gamma_multiply(fade))
                            .with_texture(a.id(), egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))),
                    );
                } else {
                    p.rect_filled(r, 14.0, ink.gamma_multiply(0.1));
                    p.text(c, Align2::CENTER_CENTER, "\u{EC4F}", gpu::icons(52.0), faint);
                }
            }
            Part::Seek => {
                let known = m.filter(|m| !m.length.is_zero());
                let v = pull.unwrap_or(known.map_or(0.0, |m| m.position().as_secs_f32() / m.length.as_secs_f32()));
                line(
                    r,
                    v,
                    if known.is_some() { ink } else { faint },
                    pull.is_some() || (hot && m.is_some_and(|m| m.seek)),
                );
                if let Some(m) = known {
                    let at = m.length.mul_f32(v);
                    p.text(
                        pos2(r.left(), r.bottom() + 1.0),
                        Align2::LEFT_TOP,
                        clock(at),
                        gpu::font(11.0),
                        faint,
                    );
                    p.text(
                        pos2(r.right(), r.bottom() + 1.0),
                        Align2::RIGHT_TOP,
                        format!(
                            "-{}",
                            clock(Duration::from_secs(m.length.as_secs().saturating_sub(at.as_secs())))
                        ),
                        gpu::font(11.0),
                        faint,
                    );
                }
            }
            Part::Shuffle => button(
                "\u{E8B1}",
                15.0,
                m.is_some_and(|m| m.shuffle.is_some()),
                m.is_some_and(|m| m.shuffle == Some(true)),
            ),
            Part::Previous => filled(Mark::Previous, 15.0, m.is_some_and(|m| m.previous)),
            Part::Play => filled(
                if m.is_some_and(|m| m.playing) {
                    Mark::Pause
                } else {
                    Mark::Play
                },
                22.0,
                m.is_some(),
            ),
            Part::Next => filled(Mark::Next, 15.0, m.is_some_and(|m| m.next)),
            Part::Repeat => {
                let r = m.and_then(|m| m.repeat);
                button(
                    if r == Some(Repeat::One) { "\u{E8ED}" } else { "\u{E8EE}" },
                    15.0,
                    r.is_some(),
                    matches!(r, Some(Repeat::All | Repeat::One)),
                );
            }
            Part::Back if alone => {}
            Part::Back => {
                back(p, r, hot, ink);
            }
        }
    }
    let room = BESIDE.1 - if m.is_some() { 36.0 } else { 0.0 };
    if m.is_some() {
        let at = pos2(BESIDE.0 + BESIDE.1, MARGIN + 56.0);
        beat.draw(p, at, crate::beat::colour(accent, ink).gamma_multiply(fade));
    }
    text(p, pos2(BESIDE.0, MARGIN + 47.0), title, gpu::bold(15.0), ink, room);
    text(
        p,
        pos2(BESIDE.0, MARGIN + 66.0),
        m.map_or("", |m| &m.artist),
        gpu::font(12.5),
        faint,
        room,
    );
}

/// A slider with its name and value above it, and a symbol at each end.
fn level(
    p: &Painter,
    r: egui::Rect,
    (name, much): (&str, Option<String>),
    ends: [(&str, f32); 2],
    v: Option<f32>,
    (ink, faint): (Color32, Color32),
    fade: f32,
) {
    let (up, y) = (r.center().y - 15.0, r.center().y + 11.0);
    text(
        p,
        pos2(r.left() + 18.0, up),
        name,
        gpu::bold(12.5),
        ink,
        r.width() - 84.0,
    );
    if let Some(much) = much {
        let at = pos2(r.right() - 16.0, up);
        p.text(at, Align2::RIGHT_CENTER, much, gpu::font(11.0), faint);
    }
    let places = [(r.left() + 24.0, ink), (r.right() - 23.0, faint)];
    for ((glyph, size), (x, c)) in ends.into_iter().zip(places) {
        p.text(pos2(x, y), Align2::CENTER_CENTER, glyph, gpu::icons(size), c);
    }
    slider(p, track(r), y, v, ink, fade);
}

/// One line, left at `at.x` and centred on `at.y`, cut off with dots when it is too long.
fn text(p: &Painter, at: egui::Pos2, s: &str, font: FontId, c: Color32, width: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(s.into(), font, c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let g = p.layout_job(job);
    p.galley(at - vec2(0.0, g.size().y / 2.0), g, c);
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Panel {
    /// As if a network that wants a password was clicked.
    pub fn wants_password(&mut self) {
        self.list = Some(List::one_with_password());
        self.dirty = true;
    }
    pub fn password(&self) -> Option<&str> {
        self.list.as_ref().map(|l| l.typed())
    }
    pub fn spots(&self) -> Vec<(Control, (i32, i32))> {
        self.tiles
            .iter()
            .map(|t| {
                (
                    t.what.clone(),
                    self.on_screen(if t.what.info().2 == (2, 1) {
                        knob(t.rect)
                    } else {
                        t.rect.center()
                    }),
                )
            })
            .collect()
    }
    /// Where a place on it is on the screen.
    fn on_screen(&self, p: egui::Pos2) -> (i32, i32) {
        (
            self.rect.0 + (p.x * self.scale) as i32,
            self.rect.1 + (p.y * self.scale) as i32,
        )
    }
    /// The sun that opens the page of the displays, the sliders on it, and its way back; each slider in its middle.
    pub fn suns(&self) -> (Option<(i32, i32)>, Vec<(i32, i32)>, (i32, i32)) {
        let sun = self.tiles.iter().find(|t| t.what == Control::Brightness);
        let n = if self.bright { self.lamps.len() } else { 0 };
        let all = (0..n).map(|i| {
            let r = lamp(self.card, i, n);
            self.on_screen(pos2(track(r).center(), r.center().y + 11.0))
        });
        (
            sun.map(|t| self.on_screen(pos2(t.rect.right() - 23.0, t.rect.bottom() - 19.0))),
            all.collect(),
            self.on_screen(self.back().center()),
        )
    }
    /// What opens a page, the middle of each row on it, the middle of its volume and of its bottom, and its way back.
    pub fn choices(&self, what: Page) -> ((i32, i32), Vec<(i32, i32)>, [(i32, i32); 3]) {
        let tile = |c| self.tiles.iter().find(|t| t.what == c).expect("its tile").rect;
        let from = match what {
            Page::Sound => tile(Control::Volume).max - vec2(23.0, 19.0),
            Page::Mic => tile(Control::Mic).center(),
            Page::Project => tile(Control::Project).center(),
            Page::Cast => tile(Control::Cast).center(),
            Page::Power => tile(Control::Power).center(),
        };
        let (n, r) = (what.lines(&self.state), loud(self.card));
        let rows = if self.page == Some(what) {
            what.rows(&self.state).len()
        } else {
            0
        };
        (
            self.on_screen(from),
            (0..rows)
                .map(|i| self.on_screen(choice(what, self.card, i, n).center()))
                .collect(),
            [
                pos2(track(r).center(), r.center().y + 11.0),
                nearby::foot(self.card).center(),
                self.back().center(),
            ]
            .map(|p| self.on_screen(p)),
        )
    }
    pub fn window_id(&self) -> isize {
        self.hwnd
    }
    pub fn known(&self) -> &State {
        &self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_control_lands_where_it_is_dropped() {
        use Control::*;
        let v = [Wifi, Media, Bluetooth, Nearby, Focus];
        assert_eq!(nearest(&v, &Dark, pos2(20.0, 20.0)), 0);
        assert_eq!(nearest(&[], &Dark, pos2(900.0, 900.0)), 0);
        // Under everything else, from the left.
        assert_eq!(nearest(&v, &Volume, pos2(140.0, 180.0 + 74.0)), v.len());
        // Every free or taken cell a small one is dropped on is where it ends up.
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2)] {
            let at = spot(&Dark, (x, y)).center();
            let k = nearest(&v, &Dark, at);
            let mut w = v.to_vec();
            w.insert(k, Dark);
            assert!(spot(&Dark, pack(&w).0[k]).center().distance(at) < 80.0, "{x},{y}");
        }
    }
    #[test]
    fn the_default_grid_is_full_and_nothing_overlaps() {
        let d = crate::config::ControlCfg::default().items;
        let (p, rows) = pack(&d);
        assert_eq!(rows, 6);
        assert_eq!(
            d.iter()
                .map(|c| {
                    let (w, h) = c.info().2;
                    w * h
                })
                .sum::<usize>(),
            rows * COLUMNS
        );
        assert_eq!((p[0], p[1]), ((0, 0), (2, 0)));
        let (p, rows) = pack(&Control::ALL);
        let mut seen = std::collections::HashSet::new();
        for (c, p) in Control::ALL.iter().zip(&p) {
            let (w, h) = c.info().2;
            for y in 0..h {
                for x in 0..w {
                    assert!(p.0 + x < COLUMNS && p.1 + y < rows && seen.insert((p.0 + x, p.1 + y)));
                }
            }
        }
        assert_eq!(pack(&[]).1, 0);
    }
    fn song(playing: bool) -> State {
        State {
            media: Some(Media {
                title: "Song".into(),
                artist: "Band".into(),
                song: true,
                wide: None,
                playing,
                art: None,
                id: "a".into(),
                players: vec!["a".into(), "b".into()],
                length: Duration::from_secs(200),
                at: (Duration::from_secs(10), Instant::now()),
                seek: true,
                next: true,
                previous: true,
                shuffle: Some(false),
                repeat: Some(Repeat::Off),
                looks: 0,
                seen: 0,
                album: String::new(),
            }),
            ..Default::default()
        }
    }
    #[test]
    fn a_button_changes_once_even_when_old_readings_follow() {
        let (mut w, t) = (Wants::default(), Instant::now());
        w.ask(Cmd::Play(false));
        w.ask(Cmd::Wifi(false));
        let ms = |n| t + Duration::from_millis(n);
        // Old, new, and one more old reading from a player that wavers: always paused.
        for (at, playing) in [(50, true), (250, false), (450, true), (900, false)] {
            let mut s = State {
                wifi: Some(true),
                ..song(playing)
            };
            w.settle(&mut s, ms(at));
            assert!(!s.media.unwrap().playing && s.wifi == Some(false), "at {at}");
        }
        // A jump along the timeline stays put until the player reports it.
        w.ask(Cmd::Seek(Duration::from_secs(90)));
        let (mut s, t2) = (song(false), Instant::now());
        w.settle(&mut s, t2 + Duration::from_millis(4000));
        assert_eq!(s.media.as_ref().unwrap().position().as_secs(), 90);
        w.settle(&mut s, t2 + Duration::from_millis(4200));
        assert!(!w.0.iter().any(|w| matches!(w.0, Cmd::Seek(_))));
        // Agreed on, so starting it from elsewhere shows again; Wi-Fi never followed and is given up.
        let mut s = State {
            wifi: Some(true),
            ..song(true)
        };
        w.settle(&mut s, ms(1200));
        assert!(s.media.unwrap().playing);
        let mut s = State {
            wifi: Some(true),
            ..Default::default()
        };
        w.settle(&mut s, ms(9000));
        assert!(s.wifi == Some(true) && w.0.is_empty());
    }
    #[test]
    fn the_brightness_slider_glides_with_the_display() {
        let start = Instant::now();
        let g = Glide {
            from: 0.8,
            start,
            secs: 0.5,
        };
        let v: Vec<f32> = (0..=10)
            .map(|i| g.at(0.3, start + Duration::from_millis(i * 50)))
            .collect();
        assert!(
            v[0] == 0.8 && (v[10] - 0.3).abs() < 1e-4 && v.windows(2).all(|w| w[1] < w[0]),
            "{v:?}"
        );
        assert!(!g.over(start + Duration::from_millis(400)) && g.over(start + Duration::from_millis(500)));
        // Late frames stay at the end.
        assert!((g.at(0.3, start + Duration::from_secs(9)) - 0.3).abs() < 1e-4);
    }
    #[test]
    fn every_display_has_a_slider_with_a_name_of_its_own() {
        let one = |id: &str, name: &str, main| win::Display {
            id: id.into(),
            name: name.into(),
            rect: (0, 0, 1920, 1080),
            main,
            scale: 1.0,
            hz: 60.0,
        };
        let all = [one("a", "DELL", true), one("b", "LG", false), one("c", "DELL", false)];
        let names: Vec<_> = lamps(&all).into_iter().map(|l| l.name).collect();
        assert_eq!(names, ["DELL (1)", "LG", "DELL (2)"]);
        assert!(lamps(&[]).len() == 1 && lamps(&[])[0].main);
        // They stay above the way to the settings, also where there is little room.
        for (n, high) in [(1, page(1)), (3, page(3)), (5, 300.0)] {
            let card = egui::Rect::from_min_size(pos2(LEFT, MARGIN), vec2(WIDE, high));
            for i in 0..n {
                let r = lamp(card, i, n);
                assert!(
                    card.contains_rect(r) && r.bottom() <= nearby::foot(card).top(),
                    "{i} of {n}"
                );
                assert!(i == 0 || r.top() >= lamp(card, i - 1, n).bottom() - 0.01);
            }
        }
    }
    #[test]
    fn the_rows_of_a_page_stay_between_its_top_and_its_bottom() {
        for what in [Page::Sound, Page::Mic, Page::Project, Page::Cast, Page::Power] {
            for (n, high) in [(1, 150.0), (4, choices(what, 4)), (12, 300.0)] {
                let card = egui::Rect::from_min_size(pos2(LEFT, MARGIN), vec2(WIDE, high.max(choices(what, 1))));
                let top = if what == Page::Sound {
                    loud(card).bottom()
                } else {
                    loud(card).top()
                };
                for i in 0..n {
                    let r = choice(what, card, i, n);
                    assert!(
                        r.top() >= top && r.bottom() <= nearby::foot(card).top(),
                        "{what:?} {i} of {n}"
                    );
                    assert!(i == 0 || r.top() >= choice(what, card, i - 1, n).bottom() - 0.01);
                }
            }
        }
    }
    #[test]
    fn displays_can_only_be_chosen_when_there_are_several() {
        let mut s = State {
            project: Some(win::Project::First),
            screens: 1,
            ..Default::default()
        };
        assert!(!Page::Project.free(&s) && Page::Project.note(&s).is_some());
        s.screens = 2;
        assert!(Page::Project.free(&s) && Page::Project.note(&s).is_none());
        pretend(&mut s, &Cmd::Project(win::Project::Extend));
        let on: Vec<_> = Page::Project.rows(&s).iter().map(|o| o.on).collect();
        assert_eq!(on, [false, false, true, false]);
        // Whoever has none is told so; the others can always be chosen.
        for p in [Page::Sound, Page::Mic, Page::Cast, Page::Power] {
            assert!(p.free(&s) && p.note(&s).is_some() && p.lines(&s) == 1);
        }
    }
    #[test]
    fn the_timeline_counts_on_and_stops_with_the_song() {
        let mut s = song(true);
        s.media.as_mut().unwrap().at.1 -= Duration::from_secs(5);
        pretend(&mut s, &Cmd::Play(false));
        assert_eq!(s.media.as_ref().unwrap().position().as_secs(), 15);
        pretend(&mut s, &Cmd::Seek(Duration::from_secs(500)));
        assert_eq!(s.media.as_ref().unwrap().position().as_secs(), 200);
        assert_eq!(
            (clock(Duration::from_secs(65)), clock(Duration::from_secs(3725))),
            ("1:05".into(), "1:02:05".into())
        );
    }
    #[test]
    fn nothing_in_the_player_overlaps() {
        for n in 0..5 {
            let v = parts(n);
            let all = egui::Rect::from_min_size(pos2(MARGIN, MARGIN), PLAYER + vec2(0.0, GAP + EDIT));
            for (i, a) in v.iter().enumerate() {
                assert!(all.contains_rect(a.1), "{a:?}");
                for b in &v[i + 1..] {
                    assert!(!a.1.shrink(0.5).intersects(b.1.shrink(0.5)), "{a:?} {b:?}");
                }
            }
        }
    }
    #[test]
    fn every_control_does_something() {
        let s = State {
            wifi: Some(false),
            bluetooth: Some(false),
            focus: Some(false),
            mic: Some(false),
            ..Default::default()
        };
        for c in Control::ALL {
            assert!(
                c.opens().is_some()
                    || c.on(&s, false).is_some()
                    || matches!(c, Control::Brightness | Control::Dim | Control::Volume | Control::Media),
                "{c:?}"
            );
        }
        let text = serde_json::to_string(&crate::config::ControlCfg::default()).unwrap();
        assert_eq!(
            serde_json::from_str::<crate::config::ControlCfg>(&text).unwrap(),
            crate::config::ControlCfg::default()
        );
    }
}
