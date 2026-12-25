//! The search that opens over everything, like Spotlight: apps, windows, files, settings, sums.
use crate::config::{Hotkey, SearchCfg, Surface};
use crate::dock::Shared;
use crate::gpu::{self, GlassSurface, Gpu, Plate};
use crate::icons::{self, Icons};
use crate::index::Found;
use crate::menu::Act;
use crate::skin::Skin;
use crate::start::{self, Home};
use crate::win::{self, App, Win};
use crate::worker::{Event, Icon};
use egui::{Align2, Color32, Key, Modifiers, Sense, pos2, vec2};
use liquid_rust::{Glass, GlassId, Rect, Scene, Shape};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{
    AtomicBool, AtomicU32,
    Ordering::{Relaxed, SeqCst},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

/// How well a name fits a search in lower case, 0 being best; None when a word of it is missing.
pub fn rank(name: &str, q: &str) -> Option<u8> {
    rank_lower(&name.to_lowercase(), q)
}
pub fn rank_lower(n: &str, q: &str) -> Option<u8> {
    if !q.split_whitespace().all(|w| n.contains(w)) {
        return None;
    }
    let q = q.trim();
    Some(if n.starts_with(q) {
        0
    } else if n.split([' ', '-', '.', '(', '_']).any(|w| w.starts_with(q)) {
        1
    } else {
        2
    })
}

// ------------------------------------------------------------------ sums

/// What a sum comes to; None for anything that isn't one.
pub fn sum(s: &str) -> Option<String> {
    let s: String = s
        .trim()
        .trim_end_matches('=')
        .replace(['×', '·'], "*")
        .replace('÷', "/")
        .replace('−', "-")
        .replace(',', "")
        .to_lowercase();
    // A number alone isn't a question, and neither is a date or a name with a dash.
    if !s.contains(|c: char| c.is_ascii_digit()) || !s.contains(['+', '-', '*', '/', '^', '%', '(']) {
        return None;
    }
    if date(&s) {
        return None;
    }
    let mut p = Parser {
        s: s.as_bytes(),
        at: 0,
        deep: 0,
    };
    let v = p.add()?;
    p.space();
    if p.at != p.s.len() || !v.is_finite() {
        return None;
    }
    let v = if v.abs() < 1e15 { (v * 1e10).round() / 1e10 } else { v };
    Some(if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-6) {
        format!("{v:e}")
    } else {
        format!("{}", if v == 0.0 { 0.0 } else { v })
    })
}
/// "2024-12-25" or "25/12/2024".
fn date(s: &str) -> bool {
    ['-', '/'].into_iter().any(|by| {
        let v: Vec<&str> = s.split(by).collect();
        let year = |t: &str| t.len() == 4 && t.parse().is_ok_and(|y: u32| (1900..2100).contains(&y));
        let small = |t: &str| t.len() <= 2 && t.parse().is_ok_and(|d: u32| (1..=31).contains(&d));
        v.len() == 3 && small(v[1]) && (year(v[0]) && small(v[2]) || small(v[0]) && year(v[2]))
    })
}
struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    deep: u32,
}
impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let hit = self.s.get(self.at) == Some(&c);
        self.at += hit as usize;
        hit
    }
    fn add(&mut self) -> Option<f64> {
        let mut v = self.mul()?;
        loop {
            let up = if self.eat(b'+') {
                1.0
            } else if self.eat(b'-') {
                -1.0
            } else {
                return Some(v);
            };
            let from = self.at;
            let w = self.mul()?;
            // "80 + 10%" adds a tenth of the 80, as a pocket calculator does.
            let part = self.s[from..self.at].trim_ascii_end().ends_with(b"%");
            v += up * if part { v * w } else { w };
        }
    }
    fn mul(&mut self) -> Option<f64> {
        let mut v = self.sign()?;
        loop {
            if self.eat(b'*') {
                v *= self.sign()?;
            } else if self.eat(b'/') {
                v /= self.sign()?;
            } else {
                return Some(v);
            }
        }
    }
    fn sign(&mut self) -> Option<f64> {
        self.deep += 1;
        if self.deep > 60 {
            return None;
        }
        let v = if self.eat(b'-') {
            Some(-self.sign()?)
        } else if self.eat(b'+') {
            self.sign()
        } else {
            self.power()
        };
        self.deep -= 1;
        v
    }
    fn power(&mut self) -> Option<f64> {
        let v = self.value()?;
        if self.eat(b'^') {
            return Some(v.powf(self.sign()?));
        }
        Some(v)
    }
    fn value(&mut self) -> Option<f64> {
        self.space();
        let rest = std::str::from_utf8(&self.s[self.at..]).ok()?;
        let mut v = if rest.starts_with("sqrt") {
            self.at += 4;
            self.inner()?.sqrt()
        } else if rest.starts_with("pi") {
            self.at += 2;
            std::f64::consts::PI
        } else if rest.starts_with('(') {
            self.inner()?
        } else {
            let n = rest
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rest.len());
            self.at += n;
            rest[..n].parse().ok()?
        };
        while self.eat(b'%') {
            v /= 100.0;
        }
        Some(v)
    }
    fn inner(&mut self) -> Option<f64> {
        if !self.eat(b'(') {
            return None;
        }
        let v = self.add()?;
        self.eat(b')').then_some(v)
    }
}

// ------------------------------------------------------------------ apps

static READING: AtomicBool = AtomicBool::new(false);
/// The installed apps as they were a moment ago, for the thread that follows windows.
static APPS: Mutex<Option<Vec<App>>> = Mutex::new(None);
pub fn new_apps() -> Option<Vec<App>> {
    APPS.lock().unwrap().take()
}
/// Reads the names of apps again. What was known before is shown until then.
fn refresh() {
    if READING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        win::com_init();
        let v = win::installed_apps();
        *APPS.lock().unwrap() = Some(v);
        READING.store(false, Relaxed);
    });
}

// ------------------------------------------------------------------ the shortcut

static KEYS: AtomicU32 = AtomicU32::new(0);
/// Which choice of a shortcut is the newest; older ones that are still trying give up.
static TURN: AtomicU32 = AtomicU32::new(0);
static TAKEN: AtomicBool = AtomicBool::new(false);
/// How often the search makes sure that it is above everything.
const RAISE: Duration = Duration::from_millis(80);
/// How long another window must have the keyboard before the search closes.
const LOST: Duration = Duration::from_millis(60);
/// How long it takes to fade out, in seconds.
const OUT: f32 = 0.18;
/// The window the search opened over, and when it closed again.
static OVER: Mutex<(isize, Option<Instant>)> = Mutex::new((0, None));
/// The window that is really in front: a game under the search still counts, until it has the keyboard back.
pub fn in_front(foreground: isize) -> isize {
    let o = *OVER.lock().unwrap();
    if o.0 != 0 && o.1.is_none_or(|t| t.elapsed().as_millis() < 500) {
        o.0
    } else {
        foreground
    }
}
/// Another program has the shortcut.
pub fn taken() -> bool {
    TAKEN.load(Relaxed)
}
/// Uses this shortcut from now on, or none.
pub fn shortcut(proxy: &EventLoopProxy<Event>, key: Option<Hotkey>) {
    // Test builds must not take the user's keys.
    if win::AWAY != 0 {
        return;
    }
    let turn = TURN.fetch_add(1, SeqCst) + 1;
    let old = KEYS.swap(0, SeqCst);
    if old != 0 {
        win::end_thread(old);
    }
    TAKEN.store(false, Relaxed);
    let Some(key) = key else { return };
    let proxy = proxy.clone();
    std::thread::spawn(move || {
        // The thread before may still be letting go of the same keys.
        let mut on = false;
        let newest = || TURN.load(SeqCst) == turn;
        for _ in 0..20 {
            if !newest() {
                return;
            }
            on = win::take_hotkey(key);
            if on {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !newest() {
            return;
        }
        TAKEN.store(!on, Relaxed);
        if !on {
            return crate::config::log("the search shortcut is used by another program");
        }
        KEYS.store(win::thread(), SeqCst);
        // Another one was chosen just now and couldn't find this thread yet.
        if !newest() {
            return;
        }
        win::wait_hotkey(|| newest() && proxy.send_event(Event::Search).is_ok());
    });
}

// ------------------------------------------------------------------ what can be found

#[derive(Clone, PartialEq, Debug)]
enum Hit {
    App(String, String),
    Window(isize, String, String),
    Sum(String, String),
    Page(&'static str, &'static str),
    Do(&'static str, &'static str, Act),
    File(PathBuf, bool),
    Web(String),
}
impl Hit {
    fn name(&self) -> String {
        match self {
            Hit::App(_, n) | Hit::Window(_, n, _) => n.clone(),
            Hit::Sum(_, v) => v.clone(),
            Hit::Page(n, _) | Hit::Do(n, ..) => n.to_string(),
            Hit::File(p, _) => p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Hit::Web(q) => format!("Search Google for \u{201C}{q}\u{201D}"),
        }
    }
    fn kind(&self) -> String {
        match self {
            Hit::App(..) => "App".into(),
            Hit::Window(..) => "Open window".into(),
            Hit::Sum(q, _) => format!("{q} ="),
            Hit::Page(..) => "Windows settings".into(),
            Hit::Do(..) => "Command".into(),
            Hit::File(p, _) => p
                .parent()
                .and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Hit::Web(_) => String::new(),
        }
    }
    /// Where its picture comes from, or a symbol instead of one.
    fn picture(&self) -> Result<String, &'static str> {
        match self {
            Hit::App(id, _) | Hit::Window(_, _, id) => Ok(id.clone()),
            Hit::File(p, _) => Ok(p.to_string_lossy().into_owned()),
            Hit::Sum(..) => Err("\u{E8EF}"),
            Hit::Page(..) => Err("\u{E713}"),
            Hit::Do(_, g, _) => Err(g),
            Hit::Web(_) => Err("\u{E774}"),
        }
    }
}

const PAGES: &[(&str, &str, &str)] = &[
    (
        "Display",
        "ms-settings:display",
        "screen resolution brightness monitor scale",
    ),
    ("Night light", "ms-settings:nightlight", "blue warm"),
    ("Sound", "ms-settings:sound", "audio volume speaker microphone output"),
    ("Notifications", "ms-settings:notifications", "do not disturb focus"),
    ("Power & battery", "ms-settings:powersleep", "sleep energy"),
    ("Storage", "ms-settings:storagesense", "disk space clean"),
    ("Multitasking", "ms-settings:multitasking", "snap desktops"),
    ("About this PC", "ms-settings:about", "system info version specs"),
    ("Bluetooth & devices", "ms-settings:bluetooth", "pair headphones"),
    ("Printers & scanners", "ms-settings:printers", ""),
    ("Mouse", "ms-settings:mousetouchpad", "pointer scroll"),
    ("Touchpad", "ms-settings:devices-touchpad", ""),
    ("Typing", "ms-settings:typing", "keyboard autocorrect"),
    ("Wi-Fi", "ms-settings:network-wifi", "wireless internet"),
    ("Ethernet", "ms-settings:network-ethernet", "lan internet"),
    ("VPN", "ms-settings:network-vpn", ""),
    ("Mobile hotspot", "ms-settings:network-mobilehotspot", ""),
    ("Airplane mode", "ms-settings:network-airplanemode", ""),
    ("Proxy", "ms-settings:network-proxy", ""),
    (
        "Background",
        "ms-settings:personalization-background",
        "wallpaper desktop",
    ),
    ("Colors", "ms-settings:colors", "dark mode light accent theme"),
    ("Themes", "ms-settings:themes", ""),
    ("Lock screen", "ms-settings:lockscreen", ""),
    ("Start", "ms-settings:personalization-start", "menu"),
    ("Taskbar", "ms-settings:taskbar", ""),
    ("Fonts", "ms-settings:fonts", ""),
    (
        "Installed apps",
        "ms-settings:appsfeatures",
        "uninstall remove programs",
    ),
    ("Default apps", "ms-settings:defaultapps", "browser open with"),
    ("Startup apps", "ms-settings:startupapps", "login autostart boot"),
    ("Your info", "ms-settings:yourinfo", "account"),
    ("Sign-in options", "ms-settings:signinoptions", "password pin hello"),
    ("Date & time", "ms-settings:dateandtime", "clock zone"),
    ("Language & region", "ms-settings:regionlanguage", "keyboard layout"),
    ("Game Mode", "ms-settings:gaming-gamemode", ""),
    (
        "Accessibility",
        "ms-settings:easeofaccess",
        "narrator magnifier contrast",
    ),
    ("Privacy & security", "ms-settings:privacy", "permissions"),
    ("Windows Update", "ms-settings:windowsupdate", ""),
    ("Windows Security", "windowsdefender:", "antivirus defender firewall"),
];

/// Enough files to choose from.
fn known(q: &str) -> Vec<Found> {
    crate::index::search(q, 60)
}
/// At most `most` results, the best first. An empty search finds nothing.
fn find(
    q: &str,
    apps: &[App],
    windows: &[Win],
    files: &dyn Fn(&str) -> Vec<Found>,
    cfg: &SearchCfg,
    most: usize,
) -> Vec<Hit> {
    let q = q.trim();
    if q.is_empty() {
        return vec![];
    }
    let low = q.to_lowercase();
    let mut out: Vec<Hit> = sum(q)
        .map(|v| Hit::Sum(q.trim_end_matches('=').trim().into(), v))
        .into_iter()
        .collect();
    let mut v: Vec<(u32, usize, Hit)> = vec![];
    let mut add = |r: Option<u8>, less: u32, long: usize, h: Hit| {
        if let Some(r) = r {
            v.push((r as u32 * 10 + less, long, h));
        }
    };
    for a in apps {
        add(
            rank(&a.name, &low),
            0,
            a.name.len(),
            Hit::App(a.id.clone(), a.name.clone()),
        );
    }
    for (n, uri, more) in PAGES {
        add(
            rank(n, &low).or_else(|| rank(more, &low).map(|r| r.max(1) + 1)),
            4,
            n.len(),
            Hit::Page(n, uri),
        );
    }
    for (n, g, act, more) in [
        ("Lock Screen", "\u{E72E}", Act::Lock, "lock"),
        ("Sleep", "\u{E708}", Act::Sleep, "suspend"),
        ("Restart", "\u{E777}", Act::Restart, "reboot"),
        ("Shut Down", "\u{E7E8}", Act::Shutdown, "power off sign out"),
        (
            "Recycle Bin",
            "\u{E74D}",
            Act::Open("shell:RecycleBinFolder".into()),
            "trash",
        ),
        (
            "Task Manager",
            "\u{E9D9}",
            Act::Open("taskmgr.exe".into()),
            "processes kill",
        ),
        (
            "mac larp settings",
            "\u{E713}",
            Act::Settings,
            "dock menu bar preferences",
        ),
    ] {
        add(
            rank(n, &low).or_else(|| rank(more, &low).map(|r| r + 1)),
            3,
            n.len(),
            Hit::Do(n, g, act),
        );
    }
    // One letter is in nearly every window title and file name.
    if low.chars().count() > 1 {
        for w in windows {
            add(
                rank(&w.title, &low),
                5,
                w.title.len(),
                Hit::Window(w.hwnd, w.title.clone(), w.app.clone()),
            );
        }
    }
    if cfg.files && low.chars().count() > 1 {
        for f in files(&low) {
            v.push((
                f.score,
                f.path.file_name().map_or(0, |n| n.len()),
                Hit::File(f.path, f.folder),
            ));
        }
    }
    v.sort_by_key(|a| (a.0, a.1));
    let web = cfg.web as usize;
    let (mut n, mut seen) = (0, std::collections::HashSet::new());
    let mut folders: HashMap<PathBuf, u32> = HashMap::new();
    for (_, _, h) in v {
        if out.len() + web >= most {
            break;
        }
        if matches!(h, Hit::Window(..)) {
            if n >= 3 {
                continue;
            }
            n += 1;
        }
        // A folder of files with nearly the same name would fill the list.
        if let Hit::File(p, _) = &h {
            let n = folders.entry(p.parent().unwrap_or(p).into()).or_default();
            if *n >= 3 {
                continue;
            }
            *n += 1;
        }
        // Some apps are listed twice under one name.
        if matches!(h, Hit::App(..)) && !seen.insert(h.name().to_lowercase()) {
            continue;
        }
        out.push(h);
    }
    if cfg.web {
        out.push(Hit::Web(q.into()));
    }
    out
}
fn encoded(q: &str) -> String {
    q.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

// ------------------------------------------------------------------ the window

const MARGIN: f32 = 30.0;
const WIDE: f32 = 640.0;
const FIELD: f32 = 58.0;
const ROW: f32 = 44.0;
const MOST: usize = 8;

/// The panel with the text field, this tall with its results.
fn field(tall: f32) -> egui::Rect {
    egui::Rect::from_min_size(pos2(MARGIN, MARGIN), vec2(WIDE, tall))
}
/// The list of the Start menu below it.
fn below(tall: f32) -> egui::Rect {
    egui::Rect::from_min_size(pos2(MARGIN, MARGIN + FIELD + start::GAP), vec2(WIDE, tall))
}

pub struct Search {
    pub window: Arc<Window>,
    hwnd: isize,
    surface: GlassSurface,
    ctx: egui::Context,
    state: egui_winit::State,
    scene: Scene,
    panel: Option<GlassId>,
    /// The list of the Start menu, a panel of its own, and its height.
    list: Option<GlassId>,
    under: f32,
    /// Glass below the window that nobody sees. What is behind is only blurred as far as there is glass, and without
    /// it the field would look a little different whenever the list comes or goes.
    low: Option<GlassId>,
    /// How far the list has unfolded, 0 to 1.
    unfolded: f32,
    skin: Skin,
    pub open: bool,
    /// Closed, but still fading out for so many seconds.
    fading: Option<f32>,
    /// It was opened as the Start menu, which shows the apps until something is typed.
    pub start: bool,
    home: Home,
    /// It has had the keyboard since it opened.
    active: bool,
    closed: Option<Instant>,
    /// When another window took the keyboard; what that means shows a moment later.
    lost: Option<Instant>,
    /// When the last key that opens or changes it was pressed.
    called: Instant,
    opened: Instant,
    /// When it was last put above everything, and how often it has asked for the keyboard since it opened.
    raised: Instant,
    tries: u8,
    /// Who had the keyboard before; 0 if nobody needs it back.
    before: isize,
    text: String,
    hits: Vec<Hit>,
    pick: usize,
    /// Height of the panel on its way to that of the results.
    tall: f32,
    rect: (i32, i32, i32, i32),
    icons: Icons,
    asked: String,
    stale: bool,
    next: Instant,
}

impl Search {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        let mut scene = Scene::new();
        scene.appearance.adapt_to_content = false;
        let ctx = gpu::mac_context();
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        ctx.global_style_mut(|s| {
            s.interaction.selectable_labels = false;
            s.visuals.text_cursor.stroke.width = 2.0;
        });
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        Self {
            surface: GlassSurface::new(gpu, window.clone()).warm(gpu, &ctx, win::scale(&window) as f32),
            window,
            hwnd,
            ctx,
            state,
            scene,
            panel: None,
            list: None,
            under: 0.0,
            low: None,
            unfolded: 0.0,
            skin: Skin::menus(&Default::default(), true),
            open: false,
            fading: None,
            start: false,
            home: Home::default(),
            active: false,
            closed: None,
            lost: None,
            called: Instant::now(),
            raised: Instant::now(),
            tries: 0,
            opened: Instant::now(),
            before: 0,
            text: String::new(),
            hits: vec![],
            pick: 0,
            tall: FIELD,
            rect: (0, 0, 1, 1),
            icons: Icons::default(),
            asked: String::new(),
            stale: false,
            next: Instant::now(),
        }
    }

    pub fn place(&self) -> (i32, i32, i32, i32) {
        self.rect
    }

    /// Opens or closes it, as the Start menu if `start`. Over an open one of the other kind only the list of apps
    /// comes or goes, and the field stays as it is.
    pub fn toggle(&mut self, gpu: &Gpu, sh: &Shared, start: bool) {
        if self.open && self.start == start {
            self.close();
            return win::activate(self.before);
        }
        if self.open {
            return self.turn(start);
        }
        // The click on the menu bar's symbol took the keyboard away and closed it a moment ago.
        if !start && self.closed.is_some_and(|t| t.elapsed().as_millis() < 250) {
            return;
        }
        self.start = start;
        // It must not be in the picture of what is behind it.
        if self.fading.take().is_some() {
            win::set_visible(self.hwnd, false);
        }
        win::let_through(self.hwnd, false);
        let scr = win::screen();
        let dpi = win::scale(&self.window) as f32;
        let wide = (scr.right - scr.left) as f32;
        // There is always room for the list of the Start menu, between the menu bar and the dock: it can come later.
        let (d, b) = (&sh.cfg.dock, &sh.cfg.bar);
        let dock = if d.enabled {
            d.icon + 2.0 * d.padding + d.gap
        } else {
            0.0
        };
        let floor = win::floor().min(scr.bottom - (dock * dpi) as i32) - (12.0 * dpi) as i32;
        let bar = if b.enabled { b.height } else { 0.0 };
        let room = (floor - scr.top) as f32 - (bar + 8.0) * dpi;
        let above = FIELD + start::GAP;
        let s = (dpi * sh.cfg.text.menus.max(0.85))
            .min(wide / (WIDE + 40.0))
            .min(room / (above + start::LEAST));
        self.ctx
            .options_mut(|o| o.zoom_factor = s / self.window.scale_factor() as f32);
        let top = scr.top + (scr.bottom - scr.top) / 5;
        self.under = ((floor - top) as f32 / s - above).clamp(start::LEAST, start::TALL);
        let most = above + self.under;
        let top = top.min(floor - (most * s) as i32);
        let (w, h) = (
            ((WIDE + 2.0 * MARGIN) * s).ceil() as i32,
            ((most + 2.0 * MARGIN) * s).ceil() as i32,
        );
        self.rect = (
            scr.left + (scr.right - scr.left - w) / 2,
            top - (MARGIN * s) as i32,
            w,
            h,
        );
        let (x, y) = (self.rect.0, self.rect.1);
        self.surface.resize(gpu, w as u32, h as u32);
        // Results are read more than looked at, so this one is never very see-through.
        self.skin = Skin::menus(&sh.cfg, sh.dark());
        if self.skin.kind == Surface::Tinted {
            self.skin.strength = self.skin.strength.max(0.8);
        }
        if let Some(px) = win::grab(x, y, w, h) {
            self.surface
                .set_backdrop(gpu, &crate::worker::readable(&px, self.skin.dark));
        }
        let old = [self.panel.take(), self.list.take(), self.low.take()];
        if old.iter().any(Option::is_some) {
            old.into_iter().flatten().for_each(|p| self.scene.remove(p));
            while self.scene.update(0.1) {}
        }
        self.scene.appearance.dark = self.skin.dark;
        self.scene.appearance.transparency = self.skin.transparency(&sh.cfg.glass);
        self.scene.appearance.reduce_motion = sh.cfg.reduce_motion;
        self.scene.set_light_angle(sh.cfg.glass.light_angle);
        (self.unfolded, self.called, self.lost) = (0.0, Instant::now(), None);
        self.panel = Some(self.glass(sh, field(FIELD)));
        self.low = Some(self.glass(sh, field(FIELD).translate(vec2(0.0, most + 200.0))));
        if start {
            self.list = Some(self.glass(sh, self.lower()));
        }
        // Keys from while it was closed don't count.
        let _ = self.state.take_egui_input(&self.window);
        self.text.clear();
        self.asked.clear();
        self.hits.clear();
        (self.pick, self.tall, self.open, self.active, self.opened, self.next) =
            (0, FIELD, true, false, Instant::now(), Instant::now());
        self.home.open();
        self.icons.tidy();
        refresh();
        crate::index::wake();
        self.again();
        // The Start menu and the like close when the search takes the keyboard, and have no use for it afterwards.
        if win::shell_open().is_some() {
            self.before = 0;
        } else {
            self.before = win::foreground();
        }
        (self.raised, self.tries) = (Instant::now(), 0);
        *OVER.lock().unwrap() = (self.before, None);
        win::place(self.hwnd, x, y, w, h);
        // The first picture comes before the window, which would show the last one from before otherwise.
        self.draw(gpu, sh);
        win::set_visible(self.hwnd, true);
        if win::AWAY == 0 {
            win::take_keyboard(self.hwnd);
        }
    }
    fn glass(&mut self, sh: &Shared, r: egui::Rect) -> GlassId {
        // A list of names can't be read over the text of a window, so clear glass is frosted here.
        let glass = crate::config::GlassCfg {
            frost: sh.cfg.glass.frost.max(24.0),
            ..sh.cfg.glass.clone()
        };
        let r = Rect::new(r.left(), r.top(), r.width(), r.height());
        self.scene.add(
            Glass::new(r)
                .shape(Shape::Rounded(self.radius()))
                .material(self.skin.material(&glass)),
        )
    }
    /// What opens it next is a key, not the click that just closed it.
    pub fn elsewhere(&mut self) {
        self.closed = None;
    }
    /// Shows or hides the list of apps below the field.
    fn turn(&mut self, start: bool) {
        (self.start, self.called) = (start, Instant::now());
        self.home.open();
        if let Some(l) = self.list.take_if(|_| !start) {
            self.scene.remove(l);
        }
        // Results only move over to the other panel.
        if !self.hits.is_empty() {
            self.tall = self.wanted();
            self.unfolded = if start { 1.0 } else { 0.0 };
        }
        if !self.active {
            self.tries = 0;
        }
        self.again();
    }
    /// The list of the Start menu as far as it has unfolded.
    fn lower(&self) -> egui::Rect {
        const FOLDED: f32 = 56.0;
        below(FOLDED + (self.under - FOLDED) * self.unfolded)
    }
    /// How tall the panel with the field should be.
    fn wanted(&self) -> f32 {
        if self.start || self.hits.is_empty() {
            FIELD
        } else {
            FIELD + self.hits.len() as f32 * ROW + 14.0
        }
    }
    fn radius(&self) -> f32 {
        if self.skin.kind == Surface::Acrylic { 8.0 } else { 26.0 }
    }

    pub fn close(&mut self) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        self.closed = Some(Instant::now());
        OVER.lock().unwrap().1 = self.closed;
        if self.scene.appearance.reduce_motion {
            return win::set_visible(self.hwnd, false);
        }
        // It fades out, but is out of the way already: clicks go to what is behind it.
        self.fading = Some(0.0);
        win::let_through(self.hwnd, true);
        for g in [self.panel, self.list].into_iter().flatten() {
            self.scene.remove(g);
        }
    }
    pub fn fading(&self) -> bool {
        self.fading.is_some()
    }
    /// Shared with the thread that reads them, so this costs nothing.
    /// Something that can be found has changed.
    pub fn again(&mut self) {
        self.stale = true;
        self.next = Instant::now();
    }
    pub fn live(&mut self, gpu: &Gpu, px: Option<&[u8]>, rect: (i32, i32, i32, i32)) {
        if let Some(px) = px
            && (self.open || self.fading())
            && rect == self.rect
        {
            self.surface
                .set_backdrop(gpu, &crate::worker::readable(px, self.skin.dark));
            self.next = Instant::now();
        }
    }
    pub fn icon(&mut self, id: &str, i: Option<&Icon>) {
        if self.icons.got(id, i) {
            self.next = Instant::now();
        }
    }

    pub fn event(&mut self, e: &winit::event::WindowEvent) {
        use winit::event::WindowEvent as E;
        match e {
            E::Focused(true) => (self.active, self.lost) = (true, None),
            E::Focused(false) if self.active && win::AWAY == 0 => self.lost = Some(Instant::now()),
            _ => {}
        }
        let Some(e) = win::pretend_event(&self.window, e) else {
            return;
        };
        if self.state.on_window_event(&self.window, &e).repaint {
            self.next = Instant::now();
        }
    }

    /// Draws when there is a reason to. Returns true while something moves, and what was chosen.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32) -> (bool, Option<Act>) {
        if let Some(t) = &mut self.fading {
            *t += dt;
            if *t >= OUT {
                self.fading = None;
                win::set_visible(self.hwnd, false);
                return (false, None);
            }
            gpu::flow(&mut self.scene, dt);
            self.draw(gpu, sh);
            return (true, None);
        }
        if !self.open {
            return (false, None);
        }
        if sh.snap.fullscreen && !self.start && !sh.cfg.search.fullscreen {
            self.close();
            return (false, None);
        }
        if self.lost.is_some_and(|t| t.elapsed() >= LOST) {
            self.lost = None;
            // Windows' own Start menu may come with the same key that opens ours. It is hidden and leaves at once.
            if !win::shell_open().is_some_and(|_| sh.cfg.start.enabled) && win::foreground() != self.hwnd {
                self.close();
                return (false, None);
            }
            (self.active, self.tries) = (false, 0);
        }
        // Windows that also want to be on top may come later, and Windows' own menus don't always let go at once.
        if win::AWAY == 0 && self.raised.elapsed() >= RAISE {
            self.raised = Instant::now();
            win::stay_on_top(self.hwnd);
            if !self.active && self.tries < 4 {
                self.tries += 1;
                if win::foreground() != self.hwnd {
                    win::take_keyboard(self.hwnd);
                }
            }
        }
        let to = self.wanted();
        let old = self.tall;
        self.tall = if sh.cfg.reduce_motion || (to - old).abs() < 0.4 {
            to
        } else {
            old + (to - old) * (1.0 - (-dt * 26.0).exp())
        };
        if let Some(p) = self.panel {
            self.scene.place(p, Rect::new(MARGIN, MARGIN, WIDE, self.tall));
        }
        let (open, was) = (if self.start { 1.0 } else { 0.0 }, self.unfolded);
        self.unfolded = if sh.cfg.reduce_motion || (open - was).abs() < 0.004 {
            open
        } else {
            was + (open - was) * (1.0 - (-dt * 20.0).exp())
        };
        if self.start && self.list.is_none() {
            self.list = Some(self.glass(sh, self.lower()));
        }
        if let Some(l) = self.list {
            let r = self.lower();
            self.scene.place(l, Rect::new(r.left(), r.top(), r.width(), r.height()));
        }
        let moving = gpu::flow(&mut self.scene, dt)
            || self.unfolded != was
            || self.tall != to
            || old != self.tall
            || self.opened.elapsed().as_millis() < 200;
        if !moving && Instant::now() < self.next {
            return (false, None);
        }
        let act = self.draw(gpu, sh);
        (moving, act)
    }
    pub fn wake(&self) -> Option<Instant> {
        let lost = self.lost.map_or(self.next, |t| t + LOST);
        self.open.then(|| self.next.min(self.raised + RAISE).min(lost))
    }

    fn draw(&mut self, gpu: &Gpu, sh: &Shared) -> Option<Act> {
        if self.start && self.stale {
            self.home.fill(sh);
        }
        if self.asked != self.text {
            self.asked = self.text.clone();
            self.hits = find(&self.text, &sh.apps, &sh.snap.windows, &known, &sh.cfg.search, MOST);
            (self.pick, self.stale) = (0, false);
        } else if std::mem::take(&mut self.stale) {
            // The list may change under the user, but not what is chosen in it.
            let old = self.hits.get(self.pick).cloned();
            self.hits = find(&self.text, &sh.apps, &sh.snap.windows, &known, &sh.cfg.search, MOST);
            self.pick = old.and_then(|o| self.hits.iter().position(|h| *h == o)).unwrap_or(0);
        }
        for h in &self.hits {
            if let Ok(id) = h.picture() {
                self.icons.want(&id, &sh.worker);
            }
        }
        let n = self.hits.len();
        let mut input = self.state.take_egui_input(&self.window);
        // Test windows are never in front, and egui types only into the one that is.
        if win::AWAY != 0 {
            input.focused = true;
        }
        let ctx = self.ctx.clone();
        // It fades in with its glass.
        let fade = if let Some(t) = self.fading {
            (1.0 - t / OUT).clamp(0.0, 1.0)
        } else if sh.cfg.reduce_motion {
            1.0
        } else {
            (self.opened.elapsed().as_secs_f32() / 0.12).min(1.0)
        };
        let ink = if self.skin.dark {
            Color32::WHITE
        } else {
            Color32::from_gray(20)
        };
        let (lower, unfolded) = (self.lower(), self.unfolded);
        let (faint, tall) = (ink.gamma_multiply(0.6), self.tall);
        let hot = if self.skin.dark {
            Color32::from_white_alpha(34)
        } else {
            Color32::from_black_alpha(22)
        };
        let (mut go, mut out_of_it, mut clicked) = (None, false, None);
        // The apps are there until something is typed.
        let apps = self.text.trim().is_empty();
        let home = self.start && apps;
        let mut chosen = None;
        let out = ctx.run_ui(input, |ui| {
            ui.set_opacity(fade);
            if home {
                chosen = self.home.keys(ui.ctx(), self.under);
            }
            ui.ctx().input_mut(|i| {
                let mut key = |k| i.count_and_consume_key(Modifiers::NONE, k);
                let step = key(Key::ArrowDown) as isize - key(Key::ArrowUp) as isize + key(Key::Tab) as isize;
                if step != 0 && n > 0 {
                    self.pick = (self.pick as isize + step).rem_euclid(n as isize) as usize;
                }
                if i.consume_key(Modifiers::CTRL, Key::Enter) {
                    go = Some(true);
                } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                    go = Some(false);
                }
                // The Esc that sends Windows' own menus away may end up here.
                if i.consume_key(Modifiers::NONE, Key::Escape) && self.called.elapsed().as_millis() > 250 {
                    out_of_it = true;
                }
            });
            let panel = field(tall);
            let list = if self.start {
                lower
            } else {
                egui::Rect::from_min_max(pos2(panel.left(), panel.top() + FIELD), panel.max)
            };
            let ours = panel.union(list);
            if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !ours.contains(p))) {
                out_of_it = true;
            }
            ui.painter().text(
                pos2(panel.left() + 30.0, panel.top() + FIELD / 2.0),
                Align2::CENTER_CENTER,
                "\u{E721}",
                gpu::icons(20.0),
                faint,
            );
            let room = egui::Rect::from_min_max(
                pos2(panel.left() + 54.0, panel.top()),
                pos2(panel.right() - 20.0, panel.top() + FIELD),
            );
            let mut inner = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(room)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let r = inner.add(
                egui::TextEdit::singleline(&mut self.text)
                    .id_salt("search")
                    .frame(egui::Frame::NONE)
                    .font(gpu::font(22.0))
                    .text_color(ink)
                    .align(egui::Align2::LEFT_CENTER)
                    .min_size(vec2(0.0, FIELD))
                    .margin(egui::Margin::ZERO)
                    .desired_width(room.width()),
            );
            // egui's own hint is too pale to read on glass.
            if self.text.is_empty() {
                ui.painter().text(
                    room.left_center(),
                    Align2::LEFT_CENTER,
                    "Search",
                    gpu::font(22.0),
                    ink.gamma_multiply(0.7),
                );
            }
            r.request_focus();
            if tall > FIELD + 2.0 {
                ui.painter().hline(
                    panel.x_range().shrink(16.0),
                    panel.top() + FIELD,
                    (1.0, ink.gamma_multiply(0.14)),
                );
            }
            let p = ui.painter().with_clip_rect(list);
            // On its way out the list can still be seen, but does nothing.
            if apps && unfolded > 0.0 {
                let style = start::Style {
                    ink,
                    hot,
                    dark: self.skin.dark,
                    round: if self.skin.kind == Surface::Acrylic { 4.0 } else { 12.0 },
                };
                let act = ui.scope(|ui| {
                    ui.multiply_opacity(unfolded);
                    self.home.draw(ui, sh, lower, &style, &mut self.icons)
                });
                chosen = chosen.take().or(act.inner.filter(|_| home));
            }
            if apps {
                return;
            }
            for (i, h) in self.hits.iter().enumerate() {
                let row = egui::Rect::from_min_size(
                    pos2(panel.left() + 8.0, list.top() + 7.0 + i as f32 * ROW),
                    vec2(WIDE - 16.0, ROW),
                );
                let resp = ui.interact(row, ui.scope_id().with(("hit", i)), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == self.pick, h.name()));
                // The pointer chooses only when it moves, or it would fight the arrow keys.
                if resp.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                    self.pick = i;
                }
                if resp.clicked() {
                    clicked = Some(i);
                }
                if i == self.pick {
                    p.rect_filled(row, if self.skin.kind == Surface::Acrylic { 4.0 } else { 12.0 }, hot);
                }
                let at = icons::on_pixels(ui.ctx(), pos2(row.left() + 24.0, row.center().y), 28.0);
                match h.picture() {
                    Ok(id) => match self.icons.picture(ui.ctx(), &id, 28.0) {
                        Some(t) => {
                            p.image(
                                t,
                                at,
                                egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        _ => {
                            p.text(
                                at.center(),
                                Align2::CENTER_CENTER,
                                if matches!(h, Hit::File(_, true)) {
                                    "\u{E8B7}"
                                } else {
                                    "\u{E7C3}"
                                },
                                gpu::icons(18.0),
                                faint,
                            );
                        }
                    },
                    Err(g) => {
                        p.text(at.center(), Align2::CENTER_CENTER, g, gpu::icons(19.0), ink);
                    }
                }
                let kind = p.layout(h.kind(), gpu::font(12.5), faint, 200.0);
                let kind = if kind.rows.len() > 1 {
                    let mut j = egui::text::LayoutJob::simple_singleline(h.kind(), gpu::font(12.5), faint);
                    j.wrap = egui::text::TextWrapping::truncate_at_width(200.0);
                    p.layout_job(j)
                } else {
                    kind
                };
                let mut job = egui::text::LayoutJob::simple_singleline(
                    h.name(),
                    if matches!(h, Hit::Sum(..)) {
                        gpu::bold(18.0)
                    } else {
                        gpu::font(15.0)
                    },
                    ink,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(row.width() - 72.0 - kind.size().x);
                let g = p.layout_job(job);
                p.galley(pos2(row.left() + 50.0, row.center().y - g.size().y / 2.0), g, ink);
                let s = kind.size();
                p.galley(pos2(row.right() - 14.0 - s.x, row.center().y - s.y / 2.0), kind, faint);
            }
        });
        self.state
            .handle_platform_output(&self.window, out.platform_output.clone());
        let wait = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::from_secs(1), |v| v.repaint_delay)
            .min(Duration::from_millis(500));
        self.next = Instant::now() + if self.asked != self.text { Duration::ZERO } else { wait };
        let plates: Vec<Plate> = [(field(tall), fade), (lower, fade * unfolded)]
            .into_iter()
            .filter(|p| p.1 > 0.0)
            .filter_map(|(r, a)| Plate::new(r, self.radius(), self.skin, a))
            .collect();
        if !self
            .surface
            .paint(gpu, &ctx, out, &self.scene, ctx.pixels_per_point(), &plates, &[])
        {
            self.next = Instant::now();
        }
        // Nothing can be chosen on its way out.
        if self.fading() {
            return None;
        }
        if out_of_it {
            self.close();
            win::activate(self.before);
            return None;
        }
        if let Some(act) = chosen {
            // The menu of an app changes lists without closing them.
            if !matches!(act, Act::Pin(..) | Act::Unpin(_)) {
                self.close();
            }
            if win::AWAY != 0 {
                println!("would do {act:?}");
            }
            return Some(act);
        }
        if home {
            return None;
        }
        // Enter right after the last letter must not open a result of the text before it.
        if go.is_some() && self.asked != self.text {
            self.hits = find(&self.text, &sh.apps, &sh.snap.windows, &known, &sh.cfg.search, MOST);
            self.pick = 0;
        }
        let hit = self.hits.get(clicked.or(go.map(|_| self.pick))?)?.clone();
        self.close();
        let act = match hit {
            Hit::App(id, _) => match sh.snap.windows.iter().filter(|w| w.app == id).min_by_key(|w| w.z) {
                Some(w) => Act::Activate(w.hwnd),
                None => Act::Launch(id),
            },
            Hit::Window(h, ..) => Act::Activate(h),
            Hit::Sum(_, v) => {
                if win::AWAY == 0 {
                    self.state.set_clipboard_text(v);
                } else {
                    println!("would copy {v}");
                }
                win::activate(self.before);
                return None;
            }
            Hit::Page(_, uri) => Act::Open(uri.into()),
            Hit::Do(_, _, a) => a,
            Hit::File(p, _) => {
                if go == Some(true) {
                    Act::Reveal(p.to_string_lossy().into_owned())
                } else {
                    Act::Open(p.to_string_lossy().into_owned())
                }
            }
            Hit::Web(q) => Act::Open(format!("https://www.google.com/search?q={}", encoded(&q))),
        };
        if win::AWAY != 0 {
            println!("would do {act:?}");
            return None;
        }
        Some(act)
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Search {
    pub fn write(&mut self, t: &str) {
        self.text = t.into();
        self.next = Instant::now();
    }
    pub fn found(&self) -> Vec<String> {
        self.hits
            .iter()
            .map(|h| format!("{}: {}", h.kind(), h.name()))
            .collect()
    }
    pub fn unfolded(&self) -> f32 {
        self.unfolded
    }
    pub fn home(&self) -> &Home {
        &self.home
    }
    pub fn window_id(&self) -> isize {
        self.hwnd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str) -> App {
        App {
            id: name.to_lowercase(),
            name: name.into(),
            target: String::new(),
        }
    }
    fn names(v: &[Hit]) -> Vec<String> {
        v.iter().map(Hit::name).collect()
    }

    #[test]
    fn search_finds_words_in_any_order_and_puts_the_best_first() {
        assert_eq!(
            (
                rank("Adobe Photoshop 2025", "photo"),
                rank("Photos", "photo"),
                rank("Telephoto", "photo"),
                rank("Discord", "photo")
            ),
            (Some(1), Some(0), Some(2), None)
        );
        assert_eq!(
            (rank("Adobe Photoshop 2025", "shop adobe").is_some(), rank("Any", "")),
            (true, Some(0))
        );
    }
    #[test]
    fn sums() {
        for (q, v) in [
            ("2+2", "4"),
            ("2 + 3 * 4", "14"),
            ("(2+3)*4 =", "20"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("0.1+0.2", "0.3"),
            ("80 + 10%", "88"),
            ("80*10%", "8"),
            ("1,000 / 8", "125"),
            ("sqrt(16)-4", "0"),
            ("7 × 6", "42"),
            ("2*pi", "6.2831853072"),
            ("10-2-3", "5"),
        ] {
            assert_eq!(sum(q).as_deref(), Some(v), "{q}");
        }
        for q in [
            "",
            "42",
            "1/0",
            "7-zip",
            "2+",
            "(2",
            "windows 11",
            "c++",
            "24/12/x",
            "hello-3",
            "2024-12-25",
            "25/12/2024",
            "1-2-2026",
        ] {
            assert_eq!(sum(q), None, "{q}");
        }
        assert_eq!(sum(&"-".repeat(5000).replace('-', "-(")), None);
    }
    #[test]
    fn apps_come_before_files_and_the_web_is_last() {
        let apps = [
            app("Photos"),
            app("Spotify"),
            app("Adobe Photoshop 2025"),
            app("photos"),
        ];
        let files = |_: &str| {
            vec![Found {
                score: 7,
                path: r"C:\p\Photo of a cat.png".into(),
                folder: false,
            }]
        };
        let none = |_: &str| vec![];
        let cfg = SearchCfg::default();
        let v = find("photo", &apps, &[], &files, &cfg, 8);
        assert_eq!(
            names(&v),
            [
                "Photos",
                "Photo of a cat.png",
                "Adobe Photoshop 2025",
                "Search Google for \u{201C}photo\u{201D}"
            ]
        );
        assert_eq!(
            names(&find(
                "photo",
                &apps,
                &[],
                &files,
                &SearchCfg {
                    files: false,
                    web: false,
                    ..cfg.clone()
                },
                8
            )),
            ["Photos", "Adobe Photoshop 2025"]
        );
        assert_eq!(names(&find("dark mode", &apps, &[], &none, &cfg, 8))[0], "Colors");
        assert_eq!(names(&find("2*21", &apps, &[], &none, &cfg, 8))[0], "42");
        assert_eq!(names(&find("reboot", &[], &[], &none, &cfg, 8))[0], "Restart");
        let many = |_: &str| {
            (0..9)
                .map(|i| Found {
                    score: 7,
                    path: format!(r"C:\p\beep-{i}.png").into(),
                    folder: false,
                })
                .collect()
        };
        assert_eq!(
            find("beep", &[], &[], &many, &cfg, 8).len(),
            4,
            "three of one folder, and the web"
        );
        assert!(find("  ", &apps, &[], &files, &cfg, 8).is_empty());
        assert_eq!(
            find(
                "o",
                &(0..50).map(|i| app(&format!("o{i}"))).collect::<Vec<_>>(),
                &[],
                &none,
                &cfg,
                8
            )
            .len(),
            8
        );
    }
    #[test]
    fn a_game_under_the_search_still_counts_as_in_front() {
        *OVER.lock().unwrap() = (7, None);
        assert_eq!(in_front(9), 7);
        *OVER.lock().unwrap() = (7, Some(Instant::now()));
        assert_eq!(in_front(9), 7, "until it has the keyboard back");
        *OVER.lock().unwrap() = (7, Instant::now().checked_sub(Duration::from_secs(1)));
        assert_eq!(in_front(9), 9);
        *OVER.lock().unwrap() = (0, None);
        assert_eq!(in_front(9), 9);
    }
    #[test]
    fn web_addresses_are_safe() {
        assert_eq!(encoded("a b&c=é"), "a%20b%26c%3D%C3%A9");
    }
}
