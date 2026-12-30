// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The full test: the whole app, its windows beside the screen and nothing of this PC touched.
//! `tools/full-test.sh`
use super::*;
use crate::config::*;
use crate::control::Page;
use crate::lead::Lead;
use crate::win::{App, DISPLAY, POINTER, Status, Win};
use crate::worker::{Glass, Live, Snapshot};
use image::RgbaImage;
use std::sync::atomic::Ordering::Relaxed;
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::platform::windows::EventLoopBuilderExtWindows;

const EXPLORER: &str = "Microsoft.Windows.Explorer";
const CALC: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
const PAD: &str = r"C:\Windows\System32\notepad.exe";
const CHARS: &str = r"C:\Windows\System32\charmap.exe";

struct Rig {
    el: EventLoop<Event>,
    app: Main,
    base: Config,
    snap: Snapshot,
    bad: Vec<String>,
    checks: usize,
    out: std::path::PathBuf,
}

impl Rig {
    fn new(part: &str) -> Self {
        let out = std::env::var_os("SHOTS")
            .map_or(std::env::temp_dir().join("maclarp-full"), Into::into)
            .join(part);
        std::fs::create_dir_all(&out).unwrap();
        unsafe {
            std::env::set_var("MACLARP_CONFIG", out.join("config.json"));
        }
        *DISPLAY.lock().unwrap() = Some((1920, 1080, 1.0));
        gpu::shots::ON.store(true, Relaxed);
        let el = EventLoop::<Event>::with_user_event()
            .with_any_thread(true)
            .build()
            .unwrap();
        let mut base = Config::default();
        base.pins = Some(
            [(EXPLORER, "File Explorer"), (CALC, "Calculator"), (PAD, "Notepad")]
                .map(|(i, n)| Pin {
                    id: i.into(),
                    name: n.into(),
                })
                .into(),
        );
        base.search.files = false;
        let win = |hwnd, app: &str, name: &str, z, frame| Win {
            hwnd,
            title: format!("{name} window"),
            app: app.into(),
            name: name.into(),
            z,
            frame,
        };
        let windows = vec![
            win(900_001, EXPLORER, "File Explorer", 0, Some((300, 200, 1200, 800))),
            win(900_002, EXPLORER, "File Explorer", 1, Some((500, 250, 1500, 850))),
            win(900_003, CHARS, "Character Map", 2, Some((200, 300, 700, 700))),
        ];
        let snap = Snapshot {
            windows,
            pieces: vec![],
            foreground: 900_001,
            fullscreen: false,
            full: vec![],
            displays: vec![],
            status: Status {
                battery: Some((64, false)),
                network: Some(true),
                volume: Some((0.6, false)),
                mic: Some(false),
                trash_full: false,
            },
            dark: true,
            screen: (0, 0, 1920, 1080),
        };
        let app = Main {
            shared: Shared {
                cfg: base.clone(),
                snap: Default::default(),
                apps: vec![],
                icons: Default::default(),
                worker: Worker::quiet(el.create_proxy()),
                settings: 0,
                windows: vec![],
                system: system::start(el.create_proxy()),
                links: links::start(el.create_proxy()),
                wallpaper: None,
                tray: vec![],
                song: None,
                pinned: false,
                leaves: None,
                overview: false,
                parting: None,
                quiet: false,
                bars: vec![],
            },
            ui: None,
            applied: base.clone(),
            unsaved: None,
            clock: clock::Clock::new(),
            taskbar: None,
            shell: 0,
            started: Instant::now(),
            checked: Instant::now(),
            open_settings: false,
            at: None,
            inside: None,
            sort: true,
            walls: vec![],
            homes: Default::default(),
            follows: false,
            front: String::new(),
            lead: None,
            ask_at: Instant::now() + Duration::from_secs(3600),
            sides: Default::default(),
            taps: Default::default(),
            shot_at: None,
        };
        let mut r = Self {
            el,
            app,
            base,
            snap,
            bad: vec![],
            checks: 0,
            out,
        };
        r.run(50);
        r.wallpaper();
        r.send(Event::Apps(
            [
                (EXPLORER, "File Explorer"),
                (CALC, "Calculator"),
                (PAD, "Notepad"),
                (CHARS, "Character Map"),
            ]
            .map(|(i, n)| App {
                id: i.into(),
                name: n.into(),
                target: i.into(),
            })
            .into(),
        ));
        r.send(Event::Snapshot(r.snap.clone()));
        let art = |c: [u8; 3]| {
            Some(Arc::new(egui::ColorImage::filled(
                [32, 32],
                egui::Color32::from_rgb(c[0], c[1], c[2]),
            )))
        };
        r.send(Event::Tray(vec![
            tray::Icon::made_up(1, "red.exe", art([255, 0, 0])),
            tray::Icon::made_up(2, "none.exe", None),
            tray::Icon::made_up(3, "green.exe", art([0, 255, 0])),
            tray::Icon::made_up(4, "discord.exe", art([0, 0, 255])),
        ]));
        // Icons come from Windows and take a moment.
        r.run(1500);
        r
    }
    fn send(&self, e: Event) {
        if matches!(e, Event::Controls(_)) {
            system::TOLD.store(true, Relaxed);
        }
        let _ = self.app.shared.worker.proxy().send_event(e);
    }
    fn wallpaper(&self) {
        let s = win::screen();
        let (w, h) = (s.right, s.bottom);
        self.send(Event::Wallpaper(
            (s.left, s.top, s.right, s.bottom),
            Arc::new(RgbaImage::from_raw(w as u32, h as u32, win::checks(0, 0, w, h)).unwrap()),
        ));
    }
    fn run(&mut self, ms: u64) {
        let t = Instant::now();
        loop {
            self.el.pump_app_events(Some(Duration::from_millis(4)), &mut self.app);
            if t.elapsed().as_millis() as u64 >= ms {
                break;
            }
        }
    }
    /// Runs until `f`, or gives up; how long it took, in seconds.
    fn until(&mut self, most: f32, f: impl Fn(&Main) -> bool) -> Option<f32> {
        let t = Instant::now();
        loop {
            self.el.pump_app_events(Some(Duration::from_millis(2)), &mut self.app);
            let s = t.elapsed().as_secs_f32();
            if f(&self.app) {
                return Some(s);
            }
            if s > most {
                return None;
            }
        }
    }
    fn ui(&mut self) -> (&mut Ui, &mut Shared) {
        (self.app.ui.as_mut().unwrap(), &mut self.app.shared)
    }
    fn look(&self) -> &Ui {
        self.app.ui.as_ref().unwrap()
    }
    fn check(&mut self, ok: bool, what: impl Into<String>) {
        self.checks += 1;
        if !ok {
            let w = what.into();
            println!("BAD  {w}");
            self.bad.push(w);
        }
    }
    fn reset(&mut self) {
        *POINTER.lock().unwrap() = (-9000, -9000);
        system::TOLD.store(false, Relaxed);
        let (u, sh) = self.ui();
        u.popup.close();
        u.control.close(sh);
        u.notes.close();
        u.popups.close();
        u.level.float.close();
        u.sure.float.close();
        u.tile.float.close();
        u.peek.close();
        u.search.close();
        u.switch.close();
        u.mission.close();
        u.places.close();
        u.picker.close();
        u.shots.preview.close();
        self.app.lead = None;
        self.app.shared.cfg = self.base.clone();
    }
    fn shot(&self, id: isize) -> RgbaImage {
        gpu::shots::ALL
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .unwrap_or_else(|| RgbaImage::new(1, 1))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum On {
    Dock,
    Bar,
    Menu,
    Control,
    Popups,
    Center,
    Search,
    Start,
    Switch,
    Peek,
}

impl Rig {
    fn window(&self, on: On) -> isize {
        let u = self.look();
        match on {
            On::Dock => u.dock.hwnd,
            On::Bar => u.bar.hwnd,
            On::Menu => u.popup.hwnd,
            On::Control => u.control.window_id(),
            On::Popups => u.popups.float.hwnd,
            On::Center => u.notes.float.hwnd,
            On::Search | On::Start => u.search.window_id(),
            On::Switch => u.switch.float.hwnd,
            On::Peek => u.peek.float.hwnd,
        }
    }
    /// Shows it with the settings there are now.
    fn show(&mut self, on: On) {
        self.app.apply();
        {
            let (u, sh) = self.ui();
            match on {
                On::Dock | On::Bar => {}
                On::Menu => {
                    u.popup.close();
                    let m = vec![
                        item("Open", Act::Settings),
                        item("Something longer", Act::Settings),
                        Entry::Line,
                        item("Quit", Act::Quit),
                    ];
                    u.popup.open(&u.gpu, sh, Owner::Dock, Anchor::Below(600, 300), m);
                }
                On::Control => {
                    u.control.close(sh);
                }
                On::Popups => {
                    u.popups.close();
                }
                On::Center => {
                    u.notes.close();
                }
                On::Search | On::Start => {
                    u.search.close();
                }
                On::Switch => {
                    u.switch.close();
                }
                On::Peek => {
                    u.peek.close();
                }
            }
        }
        // A click that closes something doesn't open it again for a moment.
        if matches!(on, On::Control | On::Center | On::Search | On::Start) {
            self.run(260);
        }
        {
            let (u, sh) = self.ui();
            match on {
                On::Control => u.control.toggle(&u.gpu, sh, 1900, 40, control::Show::Tiles),
                On::Center => u.notes.toggle(&u.gpu, sh),
                On::Search => {
                    u.search.toggle(&u.gpu, sh);
                    u.search.write("no");
                }
                On::Start => {
                    u.search.toggle(&u.gpu, sh);
                    u.search.unfold();
                }
                On::Switch => {
                    u.switch.key(sh, keys::Switch::Step(1));
                }
                On::Popups => {
                    let mut v = notes::sample();
                    for (i, n) in v.iter_mut().enumerate() {
                        n.id = 100 + i as u32;
                    }
                    u.popups.add(&u.gpu, sh, v);
                }
                On::Peek => {
                    let at = u.dock.spots()[0].clone();
                    *POINTER.lock().unwrap() = (at.1, at.2);
                }
                _ => {}
            }
        }
        // Another look loads every icon anew.
        let _ = self.until(5.0, |m| {
            [EXPLORER, CALC, PAD]
                .iter()
                .all(|i| m.shared.icons.get(*i).is_some_and(|i| i.is_some()))
        });
        self.run(if on == On::Peek {
            750
        } else if on == On::Switch {
            500
        } else if on == On::Popups {
            600
        } else {
            280
        });
    }
    /// Every one of these values has to look different from the one before.
    fn vary(&mut self, on: On, name: &str, before: impl Fn(&mut Config), values: &[&dyn Fn(&mut Config)]) {
        self.reset();
        let (mut last, mut sheet): (Option<RgbaImage>, Vec<RgbaImage>) = (None, vec![]);
        let mut least = usize::MAX;
        for v in values {
            before(&mut self.app.shared.cfg);
            v(&mut self.app.shared.cfg);
            self.show(on);
            let now = self.shot(self.window(on));
            if let Some(l) = &last {
                least = least.min(differ(l, &now));
            }
            sheet.push(now.clone());
            last = Some(now);
        }
        println!(
            "{} {on:?}: {name}: {} values, at least {least} dots differ",
            if least >= 25 { "ok  " } else { "BAD " },
            values.len()
        );
        self.check(
            least >= 25,
            format!("{on:?}: {name} makes no difference ({least} dots)"),
        );
        save(
            &sheet,
            &self.out.join(format!("{on:?}-{}.png", name.replace(['/', ' '], "-"))),
        );
    }
}

fn differ(a: &RgbaImage, b: &RgbaImage) -> usize {
    if a.dimensions() != b.dimensions() {
        return usize::MAX - 1;
    }
    a.pixels()
        .zip(b.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 5))
        .count()
}
/// All of them under each other, over grey, each cut to where something is.
fn save(v: &[RgbaImage], to: &std::path::Path) {
    let boxes: Vec<_> = v.iter().map(worker::bounds).collect();
    let (x, r) = (
        boxes.iter().map(|b| b.0).min().unwrap_or(0),
        boxes.iter().map(|b| b.0 + b.2).max().unwrap_or(1),
    );
    let mut out = RgbaImage::from_pixel(
        r - x,
        boxes.iter().map(|b| b.3 + 8).sum::<u32>().max(1),
        image::Rgba([128, 128, 128, 255]),
    );
    let mut y = 0;
    for (i, b) in v.iter().zip(&boxes) {
        for j in 0..b.3 {
            for k in b.0..b.0 + b.2 {
                let p = i.get_pixel(k, b.1 + j).0;
                let o = out.get_pixel_mut(k - x, y + j);
                for c in 0..3 {
                    o.0[c] = (p[c] as u32 + 128 * (255 - p[3] as u32) / 255).min(255) as u8;
                }
            }
        }
        y += b.3 + 8;
    }
    let _ = out.save(to);
}

macro_rules! set {
    (@one ($($f:ident).+) $v:expr) => { &|c: &mut Config| { c.$($f).+ = $v; } };
    (@all $p:tt [$($v:expr),+]) => { &[$(set!(@one $p $v)),+] };
    ($($f:ident).+ = [$($v:expr),+ $(,)?]) => { set!(@all ($($f).+) [$($v),+]) };
}

/// Every part is a test of its own, so they can run side by side, each in its own process.
fn part(name: &str, f: impl FnOnce(&mut Rig)) {
    let mut r = Rig::new(name);
    f(&mut r);
    println!("\n{name}: {} checks, {} bad", r.checks, r.bad.len());
    for b in &r.bad {
        println!("  - {b}");
    }
    let bad = r.bad.len();
    r.app.ui = None;
    assert_eq!(bad, 0);
}
fn none(_: &mut Config) {}
#[test]
#[ignore]
fn dock_looks() {
    part("dock", looks_dock);
}
#[test]
#[ignore]
fn glass_looks() {
    part("glass", looks_glass);
}
#[test]
#[ignore]
fn bar_looks() {
    part("bar", looks_bar);
}
#[test]
#[ignore]
fn panel_looks() {
    part("panels", looks_panels);
}
/// The live picture behind the bar and the dock changes all day.
#[test]
#[ignore]
fn memory() {
    part("memory", |r| {
        r.run(1500);
        let size = |r: &Rig, h| {
            let p = r.shot(h);
            (p.width() as i32, p.height() as i32)
        };
        gpu::shots::ON.store(true, std::sync::atomic::Ordering::Relaxed);
        r.show(On::Control);
        r.run(300);
        let rect = r.look().control.place();
        let _ = size(r, r.window(On::Control));
        gpu::shots::ON.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut sizes = vec![];
        for round in 0..6 {
            for i in 0..600u32 {
                let px = vec![(i % 200) as u8; (rect.2 * rect.3 * 4) as usize];
                let (u, sh) = r.ui();
                // Only one of the two, to tell which it is that grows.
                match std::env::var("ONLY").as_deref() {
                    Ok("draw") => u.control.mark(),
                    Ok("nothing") => {}
                    _ => u.control.live(&u.gpu, Some(&px), rect),
                }
                sh.leaves = None;
                r.run(4);
            }
            let now = win::memory();
            println!("     MEMORY after {} pictures: {now} KB", (round + 1) * 600);
            sizes.push(now as i64);
        }
        // Windows and the driver take a larger block at some point, once. What is lost with every picture grows all the time.
        let mut more: Vec<i64> = sizes[1..].windows(2).map(|w| w[1] - w[0]).collect();
        more.sort_unstable();
        let (usual, all) = ((more[1] + more[2]) / 2, sizes[5] - sizes[1]);
        r.check(
            usual < 600 && all < 30_000,
            format!("600 pictures usually take {usual} KB for good, and 2400 took {all}"),
        );
    });
}
/// Graphics memory this process uses right now, in MB.
fn on_the_card() -> i64 {
    use windows::{Win32::Graphics::Dxgi::*, core::Interface};
    let mut all = 0;
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return 0;
        };
        for i in 0.. {
            let Ok(a) = f.EnumAdapters1(i) else { break };
            let mut now = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if let Ok(a) = a.cast::<IDXGIAdapter3>()
                && a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut now)
                    .is_ok()
            {
                all += now.CurrentUsage as i64;
            }
        }
    }
    all >> 20
}
/// Whatever is opened gives its memory back once it is closed, also after many times, and comes up as quickly after a
/// long rest.
fn closed(name: &str, panels: &[On]) {
    part(name, |r| {
        r.run(1000);
        gpu::shots::ON.store(false, std::sync::atomic::Ordering::Relaxed);
        println!(
            "     CLOSED start: {} MB, card {} MB",
            win::memory() / 1024,
            on_the_card()
        );
        for &on in panels {
            let mut sizes = vec![];
            for _ in 0..4 {
                for _ in 0..6 {
                    r.show(on);
                    r.run(30);
                    r.reset();
                    r.run(30);
                }
                r.run(300);
                sizes.push((win::memory() as i64 / 1024, on_the_card()));
            }
            println!("     CLOSED {on:?}: (memory, card) {sizes:?} MB");
            r.check(
                sizes[3].0 - sizes[1].0 < 6 && sizes[3].1 - sizes[1].1 < 6,
                format!("{on:?} keeps memory each time it is closed: {sizes:?} MB"),
            );
            // How long it takes to come up, usually and after it gave everything back.
            let mut took = [vec![], vec![]];
            for i in 0..10 {
                if i % 2 == 1 {
                    r.ui().0.rest(Duration::ZERO);
                    r.run(60);
                }
                let t = Instant::now();
                r.show(on);
                took[i % 2].push(t.elapsed().as_secs_f32() * 1000.0);
                r.reset();
                r.run(200);
            }
            let [usual, rested] = took.map(|mut v| {
                v.sort_by(f32::total_cmp);
                v[2]
            });
            let before = on_the_card();
            r.ui().0.rest(Duration::ZERO);
            r.run(400);
            let after = on_the_card();
            println!(
                "     CLOSED {on:?}: up in {usual:.1} ms, rested {rested:.1} ms; at rest {} MB, card {before} -> {after} MB",
                win::memory() / 1024
            );
            r.check(
                after <= before,
                format!("{on:?} rests with more than before: {before} -> {after} MB"),
            );
        }
    });
}
#[test]
#[ignore]
fn closed_menu_and_control() {
    closed("closed menu, control", &[On::Menu, On::Control]);
}
#[test]
#[ignore]
fn closed_notes() {
    closed("closed notes", &[On::Center, On::Popups]);
}
#[test]
#[ignore]
fn closed_search() {
    closed("closed search", &[On::Search, On::Start]);
}
#[test]
#[ignore]
fn closed_windows() {
    closed("closed windows", &[On::Switch, On::Peek]);
}
/// Menus as somebody might make them, four deep and with more of them than a small bar has room for.
fn made(menus: usize) -> own::OwnCfg {
    use own::{Deed, Doing, Kind, Row, Set};
    let menu = |l, n: &str| Row::new(l, n, Kind::Menu);
    let go = |l, n: &str, d| Row::new(l, n, Kind::Item(d));
    let mut rows = vec![
        menu(0, "Work"),
        go(
            1,
            "Notes",
            Deed::App(Pin {
                id: PAD.into(),
                name: "Notepad".into(),
            }),
        ),
        go(1, "Reopen tab", Deed::Keys(vec![own::CTRL, own::SHIFT, 0x54])),
        Row::new(1, "", Kind::Line),
        menu(1, "Further"),
        go(2, "Site", Deed::Site("example.com".into())),
        menu(2, "And further"),
        menu(3, "The last"),
        go(4, "Settings", Deed::Do(Doing::Settings)),
        menu(1, "Nothing here"),
        go(1, "Unfinished", Deed::Open(String::new())),
    ];
    for i in 1..menus {
        rows.push(menu(0, &format!("Menu number {i}")));
        rows.push(go(1, "Lock", Deed::Do(Doing::Lock)));
    }
    own::OwnCfg {
        sets: vec![Set {
            name: "Mine".into(),
            rows,
        }],
        ..Default::default()
    }
}
impl Rig {
    fn point(&mut self, at: (i32, i32), ms: u64) {
        *POINTER.lock().unwrap() = at;
        self.run(ms);
    }
    /// The middle of an entry of the open menu, or of the one so many further in.
    fn row_of(&self, depth: usize, label: &str) -> (i32, i32) {
        let u = self.look();
        let m = if depth == 0 { &u.popup } else { &u.sides[depth - 1] };
        m.spot(label).unwrap_or_else(|| panic!("no {label} in {:?}", m.entries))
    }
    fn deep(&self) -> usize {
        self.look().sides.iter().filter(|s| s.owner.is_some()).count()
    }
}
/// Numbers that look random but are the same every time, so that what goes wrong can be seen again.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }
    fn one<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.roll(of.len())].clone()
    }
    fn seed() -> u64 {
        std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(7)
    }
}
/// Somebody who clicks, drags and types all over the settings without looking.
#[test]
#[ignore]
fn careless_in_the_settings() {
    use egui::{Event as E, Key, Modifiers, PointerButton, pos2, vec2};
    part("careless in the settings", |r| {
        r.send(Event::OpenSettings);
        r.run(500);
        let mut s = r.ui().0.settings.take().expect("the settings open");
        let mut dice = Dice(Dice::seed());
        let pages = settings::Settings::pages();
        let own = pages.iter().position(|p| *p == "My menus").unwrap();
        let (mut time, mut bad) = (0.0, vec![]);
        let words = [
            "a",
            "Menu",
            "https://example.com",
            "\u{202E}abc",
            "\u{1F600}",
            "%SystemRoot%",
            "\n",
            &"long ".repeat(300),
        ];
        let keys = [
            Key::Tab,
            Key::Enter,
            Key::Escape,
            Key::Delete,
            Key::Backspace,
            Key::ArrowDown,
            Key::ArrowUp,
            Key::Space,
            Key::Z,
            Key::A,
        ];
        for round in 0..60 {
            let sh = &mut r.app.shared;
            sh.cfg = r.base.clone();
            sh.cfg.own = if round % 3 == 0 {
                Default::default()
            } else {
                made(1 + dice.roll(8))
            };
            let page = if round % 2 == 0 { own } else { dice.roll(pages.len()) };
            s.turn(page);
            let size = dice.one(&[vec2(1000.0, 700.0), vec2(720.0, 420.0), vec2(1000.0, 1500.0)]);
            let mut at = pos2(0.0, 0.0);
            let mut all = vec![];
            println!("round {round}: {} in {size:?}", pages[page]);
            for _ in 0..120 {
                time += 0.05;
                let press = |pressed, pos| E::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                let key = |key, pressed, modifiers| E::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                };
                // Rarely somewhere, mostly on something.
                let aim = |dice: &mut Dice, all: &[(egui::Rect, egui::Id, egui::Sense, bool, String)]| {
                    if all.is_empty() || dice.roll(5) == 0 {
                        pos2(
                            dice.roll(size.x as usize + 40) as f32 - 20.0,
                            dice.roll(size.y as usize + 40) as f32 - 20.0,
                        )
                    } else {
                        all[dice.roll(all.len())].0.center()
                    }
                };
                let what = dice.roll(12);
                let events: Vec<Vec<E>> = match what {
                    0..=5 => {
                        at = aim(&mut dice, &all);
                        vec![vec![E::PointerMoved(at)], vec![press(true, at)], vec![press(false, at)]]
                    }
                    6 | 7 => {
                        let to = aim(&mut dice, &all);
                        let mut v = vec![vec![E::PointerMoved(at)], vec![press(true, at)]];
                        v.extend((1..=4).map(|k| vec![E::PointerMoved(at + (to - at) * k as f32 / 4.0)]));
                        // Some let go outside, or not at all.
                        v.push(if dice.roll(6) == 0 {
                            vec![E::PointerGone]
                        } else {
                            vec![press(false, to)]
                        });
                        at = to;
                        v
                    }
                    8 | 9 => vec![vec![E::Text(dice.one(&words).to_string())]],
                    10 => {
                        let k = dice.one(&keys);
                        let m = if k == Key::Z || k == Key::A {
                            Modifiers::COMMAND
                        } else {
                            Modifiers::NONE
                        };
                        vec![vec![key(k, true, m)], vec![key(k, false, m)]]
                    }
                    _ => match dice.roll(4) {
                        0 => {
                            s.recorded(sh, Some(vec![own::CTRL, 0x41 + dice.roll(26) as u16]));
                            vec![]
                        }
                        1 => {
                            s.picked(sh, dice.one(&[win::Ask::File, win::Ask::Folder]), r"C:\Windows".into());
                            vec![]
                        }
                        2 => {
                            s.picked(sh, win::Ask::Import, r"C:\Windows\win.ini".into());
                            vec![]
                        }
                        _ => vec![vec![E::PointerGone]],
                    },
                };
                for e in events.into_iter().chain([vec![]]) {
                    time += 0.02;
                    all = s.try_out(sh, size, time, e);
                }
                // However it got there, it can be saved and is the same afterwards.
                let text = serde_json::to_string(&sh.cfg).unwrap();
                let back: Config = serde_json::from_str(&text).unwrap();
                let sane = back.clone().sane();
                let (a, b) = (
                    serde_json::to_string(&back).unwrap(),
                    serde_json::to_string(&sane).unwrap(),
                );
                if a != b {
                    let i = a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(0);
                    let part = |t: &str| t.chars().skip(i.saturating_sub(60)).take(120).collect::<String>();
                    bad.push(format!(
                        "round {round}, {}: {} becomes {}",
                        pages[page],
                        part(&a),
                        part(&b)
                    ));
                    break;
                }
                for set in &sh.cfg.own.sets {
                    for (i, row) in set.rows.iter().enumerate() {
                        let most = i
                            .checked_sub(1)
                            .map_or(0, |b| set.rows[b].level + usize::from(set.rows[b].is_menu()));
                        if row.level > most || row.level == 0 && !row.is_menu() {
                            bad.push(format!(
                                "round {round}: row {i} at level {} of {:?}",
                                row.level, set.rows
                            ));
                        }
                    }
                }
                if !bad.is_empty() {
                    break;
                }
            }
        }
        r.checks += 60;
        r.bad.extend(bad);
        r.app.ui.as_mut().unwrap().settings = None;
        drop(s);
    });
}
/// Somebody who clicks everywhere while windows come, go and move all the time.
#[test]
#[ignore]
fn careless_on_the_desktop() {
    part("careless on the desktop", |r| {
        let mut dice = Dice(Dice::seed());
        r.base.own = made(6);
        r.reset();
        r.run(300);
        let rounds = std::env::var("ROUNDS").ok().and_then(|s| s.parse().ok()).unwrap_or(14);
        for round in 0..rounds {
            println!(
                "round {round}: {} MB, {} MB on the card",
                win::memory() >> 10,
                on_the_card()
            );
            let c = &mut r.app.shared.cfg;
            c.theme = dice.one(&[Theme::Dark, Theme::Light]);
            c.reduce_motion = dice.roll(4) == 0;
            c.dock.hide = dice.one(&[Hide::Never, Hide::Covered, Hide::Always]);
            c.bar.hide = dice.one(&[Hide::Never, Hide::Covered, Hide::Always]);
            c.dock.magnify = dice.roll(2) == 0;
            for _ in 0..40 {
                match dice.roll(14) {
                    0..=2 => {
                        let mut s = r.snap.clone();
                        for w in &mut s.windows {
                            let (x, y) = (dice.roll(2400) as i32 - 300, dice.roll(1300) as i32 - 100);
                            w.frame = (dice.roll(4) > 0)
                                .then(|| (x, y, x + 1 + dice.roll(1900) as i32, y + 1 + dice.roll(1000) as i32));
                            w.z = dice.roll(9);
                        }
                        if dice.roll(3) == 0 {
                            s.windows.truncate(dice.roll(3));
                        }
                        s.foreground = dice.one(&[0, 5, 900_001, 900_002, 900_003]);
                        s.fullscreen = dice.roll(5) == 0;
                        s.dark = dice.roll(5) > 0;
                        s.status.trash_full = dice.roll(2) == 0;
                        s.status.volume = dice.one(&[None, Some((0.0, true)), Some((1.0, false))]);
                        s.status.network = dice.one(&[None, Some(false), Some(true)]);
                        println!("windows, {} in front, full screen {}", s.foreground, s.fullscreen);
                        r.send(Event::Snapshot(s));
                    }
                    3 => r.send(Event::Start),
                    4 => r.send(Event::Search),
                    5 => r.send(Event::Center),
                    6 => r.send(Event::Control(dice.one(&[None, Some(Page::Power), Some(Page::Sound)]))),
                    7 => {
                        let c = dice.roll(256) as u8;
                        let art = [64, 128, 256]
                            .map(|s| Arc::new(egui::ColorImage::filled([s, s], egui::Color32::from_gray(c))));
                        let a = r.app.shared.cfg.dock.art();
                        r.send(Event::Icon(
                            PAD.into(),
                            a,
                            Some(worker::Icon { art, glass: None }).filter(|_| c > 40),
                        ));
                    }
                    8 => r.app.shared.cfg.own = dice.one(&[made(1), made(30), Default::default()]),
                    _ => {
                        let u = r.look();
                        let mut v = vec![On::Dock, On::Bar]
                            .into_iter()
                            .map(|o| r.window(o))
                            .collect::<Vec<_>>();
                        let mut places = vec![u.dock.rect, u.bar.rect];
                        if u.popup.owner.is_some() {
                            v.push(u.popup.hwnd);
                            places.push(u.popup.place());
                        }
                        for s in u.sides.iter().filter(|s| s.owner.is_some()) {
                            v.push(s.hwnd);
                            places.push(s.place());
                        }
                        if u.control.open {
                            v.push(u.control.window_id());
                            places.push(u.control.place());
                        }
                        // The one that opened last is the most likely.
                        let i = if dice.roll(2) == 0 {
                            v.len() - 1
                        } else {
                            dice.roll(v.len())
                        };
                        let (h, p) = (v[i], places[i]);
                        let mut at = || {
                            (
                                p.0 + dice.roll(p.2.max(1) as usize) as i32,
                                p.1 + dice.roll(p.3.max(1) as usize) as i32,
                            )
                        };
                        let (a, b) = (at(), at());
                        match dice.roll(8) {
                            0 => r.right_click(h, a),
                            1 => r.drag(h, a, b),
                            2 | 3 => r.point(a, 250),
                            _ if i < 2 => r.press(h, a),
                            _ => r.click(h, a),
                        }
                    }
                }
                r.run(dice.one(&[0, 10, 40, 200]) as u64);
            }
            r.reset();
            r.send(Event::Snapshot(r.snap.clone()));
            r.run(900);
            let u = r.look();
            let open = [
                u.popup.owner.is_some(),
                r.deep() > 0,
                u.control.open,
                u.notes.float.open,
                u.search.open,
                u.switch.float.open,
            ];
            let (dock, bar) = (u.dock.rect, u.bar.rect);
            r.check(open == [false; 6], format!("round {round}: still open: {open:?}"));
            r.check(
                dock.2 > 50 && dock.3 > 20 && bar.2 == 1920,
                format!("round {round}: dock {dock:?}, bar {bar:?}"),
            );
            let shown = [On::Dock, On::Bar].map(|o| win::is_shown(r.window(o)));
            r.check(
                shown == [true; 2],
                format!("round {round}: dock and bar shown: {shown:?}"),
            );
        }
        r.base.own = Default::default();
        r.reset();
    });
}
/// What is new is seen at once: an app's icon, and the bar after a full-screen app.
#[test]
#[ignore]
fn updates() {
    part("updates", |r| {
        let icon = |c: egui::Color32| {
            let art = [64, 128, 256].map(|s| Arc::new(egui::ColorImage::filled([s, s], c)));
            Some(worker::Icon { art, glass: None })
        };
        let art = r.app.shared.cfg.dock.art();
        let count = |r: &Rig, c: [u8; 3]| {
            let near = |p: &&image::Rgba<u8>| (0..3).all(|i| p.0[i].abs_diff(c[i]) < 30);
            r.shot(r.look().dock.hwnd).pixels().filter(near).count()
        };
        for (c, other) in [([255, 0, 255], [0, 255, 255]), ([0, 255, 255], [255, 0, 255])] {
            let color = egui::Color32::from_rgb(c[0], c[1], c[2]);
            r.send(Event::Icon(PAD.into(), art, icon(color)));
            r.run(200);
            let (new, old) = (count(r, c), count(r, other));
            r.check(
                new > 300 && old == 0,
                format!("a new icon: {new} px of it, {old} of the one before"),
            );
        }
        // From one app to a full-screen one, and from there to another.
        let mut full = r.snap.clone();
        full.fullscreen = true;
        full.foreground = 900_002;
        r.send(Event::Snapshot(full));
        r.run(500);
        let h = r.look().bar.hwnd;
        r.check(!win::is_shown(h), "the bar is gone over a full-screen app");
        let before = r.shot(h);
        let mut then = r.snap.clone();
        then.foreground = 900_003;
        r.send(Event::Snapshot(then));
        let came = r.until(1.0, move |_| win::is_shown(h));
        r.check(came.is_some_and(|t| t < 0.1), format!("it is back after {came:?} s"));
        // It slides in from nothing. Whatever is to be seen of it on the way has the new name.
        let name = |r: &Rig| r.look().bar.titles().first().cloned().unwrap_or_default();
        let mut way = vec![];
        for _ in 0..60 {
            way.push((r.shot(h), name(r)));
            r.run(5);
        }
        r.run(400);
        let (last, new) = (r.shot(h), name(r));
        let title = |i: &RgbaImage| image::imageops::crop_imm(i, 40, 0, 200, i.height()).to_image();
        let seen = |i: &RgbaImage| title(i).pixels().any(|p| p.0[3] > 0);
        r.check(!seen(&way[0].0), "it doesn't start from nothing");
        let old = way
            .iter()
            .filter(|w| seen(&w.0) && (w.1 != new || differ(&title(&w.0), &title(&before)) == 0))
            .count();
        let b = differ(&title(&before), &title(&last));
        r.check(
            old == 0 && b > 40 && way.iter().any(|w| seen(&w.0)),
            format!("{old} pictures on the way have the old name; it is {b} px off"),
        );
    });
}
/// The shortcuts with the Windows key and what they open.
#[test]
#[ignore]
fn shortcuts() {
    part("shortcuts", |r| {
        let n = win::raw_devices();
        r.check(
            n == 0,
            format!("{n} kinds of devices make us deaf while we have the keyboard"),
        );
        all_windows(r);
        places(r);
        numbers(r);
        commands(r);
    });
}
/// The panel for emoji and what was copied, and the keyboard on the dock, the tray icons and the menu of the logo.
#[test]
#[ignore]
fn keyboard() {
    part("keyboard", |r| {
        emoji_panel(r);
        clipboard(r);
        leads(r);
    });
}
/// Screenshots from the shortcut to the drawing on them.
#[test]
#[ignore]
fn screenshots() {
    part("screenshots", |r| {
        an_area(r);
        the_preview(r);
        no_flash(r);
        the_toolbar(r);
        drawing(r);
        over_a_game(r);
    });
}
/// The screen is always this in tests.
fn as_on_screen(i: &RgbaImage, (x, y): (i32, i32)) -> usize {
    let want = win::checks(x, y, i.width() as i32, i.height() as i32);
    let same = |(a, b): (&[u8], &[u8])| a[..3] == b[..3];
    i.as_raw()
        .chunks_exact(4)
        .zip(want.chunks_exact(4))
        .filter(|p| !same(*p))
        .count()
}
impl Rig {
    fn taken(&mut self) -> Option<Arc<shot::Taken>> {
        self.until(3.0, |a| a.ui.as_ref().unwrap().shots.preview.float.open);
        self.run(400);
        self.look().shots.preview.taken()
    }
}
fn an_area(r: &mut Rig) {
    use shot::{Kind, pick::Key};
    r.reset();
    *POINTER.lock().unwrap() = (900, 500);
    r.does(keys::Does::Shot(Kind::Area));
    let over = r.look().shots.covering();
    r.check(
        over.len() == 1 && r.look().shots.choosing(),
        "Win + Shift + S covers the screen",
    );
    let i = r.shot(over[0]);
    save(&[i.clone()], &r.out.join("Choosing.png"));
    let off = as_on_screen(&i, (0, 0));
    r.check(
        i.dimensions() == (1920, 1080) && off < 900,
        format!("{off} pixels look different"),
    );
    r.drag(over[0], (300, 200), (700, 450));
    r.check(!r.look().shots.choosing(), "letting go doesn't take it");
    let Some(t) = r.taken() else {
        return r.check(false, "there is no preview");
    };
    let i = t.picture();
    let off = as_on_screen(&i, (300, 200));
    r.check(
        (i.dimensions(), off) == ((400, 250), 0),
        format!("{:?}, {off} pixels are wrong", i.dimensions()),
    );
    r.check(!t.is_saved(), "it is saved, though it should only be copied");
    // The menu bar can be chosen, the shade behind it can't.
    let u = r.look();
    let (bar, shade) = (u.bar.hwnd, u.bar.fade.place().map(|p| p.0));
    let all = &u.shots.bars;
    let of = |h| all.iter().find(|b| b.0 == h).map(|b| b.1);
    r.check(
        of(bar) == Some(Some((0, 0, 1920, u.bar.look().2.3))) && shade.is_some_and(|h| of(h) == Some(None)),
        format!("what can be chosen of the bar: {all:?}"),
    );
    // Esc leaves everything as it was, the last preview too.
    r.does(keys::Does::Shot(Kind::Area));
    let (u, sh) = r.ui();
    u.shots.key(&u.gpu, sh, Key::Escape);
    r.run(200);
    let s = &r.look().shots;
    r.check(
        !s.choosing() && s.covering().is_empty() && s.preview.float.open,
        "Esc doesn't cancel it",
    );
    // All of the screen at once, and saved if it is to be.
    r.app.shared.cfg.shots.save = true;
    r.does(keys::Does::Shot(Kind::Screen));
    let t = r.taken().unwrap();
    let i = t.picture();
    r.check(
        i.dimensions() == (1920, 1080) && as_on_screen(&i, (0, 0)) == 0,
        "the whole screen is another picture",
    );
    r.check(t.is_saved(), "it isn't saved");
}
fn the_preview(r: &mut Rig) {
    use shot::Kind;
    r.reset();
    r.run(300);
    r.app.shared.cfg.shots.preview = false;
    r.does(keys::Does::Shot(Kind::Screen));
    r.check(
        !r.look().shots.preview.float.open,
        "there is a preview, though it is off",
    );
    r.app.shared.cfg.shots.preview = true;
    *POINTER.lock().unwrap() = (900, 300);
    r.does(keys::Does::Shot(Kind::Screen));
    r.taken();
    let (h, at) = (r.look().shots.preview.float.hwnd, r.look().shots.preview.place());
    save(&[r.shot(h)], &r.out.join("Preview.png"));
    let dock = r.look().dock.top(&r.app.shared).1;
    r.check(
        at.2 > 1880 && at.2 < 1920 && at.3 < dock && at.3 > dock - 40,
        format!("it is at {at:?}, the dock begins at {dock}"),
    );
    r.run(2500);
    r.check(r.look().shots.preview.float.open, "it doesn't stay");
    let cross = r.look().shots.preview.cross_at();
    *POINTER.lock().unwrap() = cross;
    r.run(300);
    save(&[r.shot(h)], &r.out.join("Preview pointed at.png"));
    r.click(h, cross);
    r.run(400);
    let s = &r.look().shots;
    r.check(!s.preview.float.open && s.edit.is_none(), "the cross doesn't close it");
    // Without a time it goes with a click on anything else, but not with one on itself.
    for (seconds, on_it, stays) in [(0, false, false), (0, true, true), (30, false, true)] {
        r.app.shared.cfg.shots.seconds = seconds;
        *POINTER.lock().unwrap() = (900, 300);
        r.does(keys::Does::Shot(Kind::Screen));
        r.taken();
        let p = r.look().shots.preview.place();
        let at = if on_it {
            ((p.0 + p.2) / 2, (p.1 + p.3) / 2)
        } else {
            (500, 500)
        };
        r.send(Event::Shot(shot::News::Clicked(at)));
        r.run(400);
        r.check(
            r.look().shots.preview.float.open == stays,
            format!("with {seconds} seconds and a click at {at:?} the preview is in the wrong state"),
        );
    }
    r.app.shared.cfg.shots.seconds = 1;
    *POINTER.lock().unwrap() = (900, 300);
    r.does(keys::Does::Shot(Kind::Screen));
    let there = r.taken().is_some();
    r.run(1600);
    r.check(
        there && !r.look().shots.preview.float.open,
        "it stays longer than it should",
    );
}
/// Closing, a window only ever gets fainter, however often what is behind it changes, and is never there in full again.
fn no_flash(r: &mut Rig) {
    for name in ["preview", "level", "sure"] {
        r.reset();
        r.run(300);
        match name {
            "preview" => {
                r.does(keys::Does::Shot(shot::Kind::Screen));
                r.taken();
            }
            "level" => r.send(Event::Level(level::Level {
                device: None,
                value: 0.7,
                muted: false,
                end: false,
            })),
            _ => {
                let (u, sh) = r.ui();
                u.sure.ask(&u.gpu, sh, crate::sure::What::Restart);
            }
        }
        r.run(600);
        let float = |r: &mut Rig| {
            let u = r.app.ui.as_mut().unwrap();
            let (f, g) = match name {
                "preview" => (&mut u.shots.preview.float, Glass::Shot),
                "level" => (&mut u.level.float, Glass::Level),
                _ => (&mut u.sure.float, Glass::Sure),
            };
            (f.hwnd, f.place(), f.open, f.fading(), g)
        };
        let (h, at, open, ..) = float(r);
        r.check(open, format!("{name} doesn't open"));
        let full = |r: &Rig| r.shot(h).pixels().map(|p| p.0[3] as u64).sum::<u64>();
        let before = full(r);
        // How bright all of it is with a grey of 120 behind it, in tenths.
        let light = |r: &Rig| {
            let p = r.shot(h);
            let one = |p: &image::Rgba<u8>| {
                let c = p.0[..3].iter().map(|c| *c as u32).sum::<u32>() / 3;
                (c + 120 * (255 - p.0[3] as u32) / 255).min(255)
            };
            p.pixels().map(one).sum::<u32>() * 10 / (p.width() * p.height())
        };
        let mut lit = vec![];
        let u = r.ui().0;
        match name {
            "preview" => u.shots.preview.close(),
            "level" => u.level.float.fade_out(),
            _ => u.sure.float.fade_out(),
        }
        let (mut seen, mut film) = (vec![], vec![r.shot(h)]);
        for _ in 0..120 {
            let g = float(r).4;
            let px = [120, 120, 120, 0].repeat((at.2 * at.3) as usize);
            r.send(Event::Live(g, Some(Arc::new(px)), at));
            r.run(5);
            film.push(r.shot(h));
            lit.push(light(r));
            seen.push(full(r) * 100 / before.max(1));
        }
        let most = lit[0].max(1200) + 10;
        r.check(
            lit.iter().all(|l| *l <= most),
            format!("{name} gets brighter than it was while it closes: {:?}", &lit[..40]),
        );
        film.truncate(26);
        save(&film, &r.out.join(format!("Closing {name}.png")));
        let gone = !float(r).3;
        let last = *seen.last().unwrap();
        r.check(
            // On a busy PC the last picture is from a while before the end.
            gone && last < 12 && seen.windows(2).all(|w| w[1] <= w[0] + 3),
            format!("{name} flashes while it closes; how much of it there is: {seen:?}"),
        );
    }
}
fn the_toolbar(r: &mut Rig) {
    use shot::{Kind, pick::Mode, tools::Hit};
    r.reset();
    r.run(300);
    // The button in the Control Center opens it as well.
    r.send(Event::Do(Act::Open("ms-screenclip:".into())));
    r.run(1000);
    let h = r.look().shots.tools.float.hwnd;
    r.check(
        r.look().shots.choosing() && r.look().shots.tools.float.open,
        "the toolbar doesn't open",
    );
    let first = r.shot(h);
    save(&[first.clone()], &r.out.join("Toolbar.png"));
    let at = |r: &Rig, hit| r.look().shots.tools.middle(hit);
    // It can be dragged, also by a button, which isn't pressed then, and never leaves the screen.
    let from = at(r, Hit::Save);
    r.drag(h, from, (from.0 - 300, from.1 - 400));
    let now = at(r, Hit::Save);
    r.check(
        now == (from.0 - 300, from.1 - 400) && !r.app.shared.cfg.shots.save,
        format!("dragged from {from:?} it is at {now:?}"),
    );
    let moved = r.shot(h);
    save(&[moved.clone()], &r.out.join("Toolbar, moved.png"));
    let solid = |i: &RgbaImage| i.pixels().map(|p| p.0[3] as i64).sum::<i64>();
    r.check(
        (solid(&moved) - solid(&first)).abs() * 50 < solid(&first),
        "once moved, more of its window can be seen than the bar",
    );
    r.drag(h, now, (5000, 5000));
    let end = at(r, Hit::Save);
    r.check(
        end.0 < 1920 && end.1 < 1080 && end.1 > 1000,
        format!("it can be lost at {end:?}"),
    );
    r.drag(h, end, now);
    let to = at(r, Hit::Save);
    r.click(h, to);
    r.check(r.app.shared.cfg.shots.save, "saving can't be turned on there");
    let to = at(r, Hit::Mode(Mode::Screen));
    r.click(h, to);
    let over = r.look().shots.covering();
    *POINTER.lock().unwrap() = (800, 400);
    r.run(100);
    r.click(over[0], (800, 400));
    let t = r.taken();
    r.check(
        t.is_some_and(|t| t.is_saved() && t.picture().dimensions() == (1920, 1080)),
        "a click doesn't take the screen",
    );
    // With a timer it is only taken later.
    r.ui().0.shots.preview.close();
    r.run(400);
    r.does(keys::Does::Shot(Kind::Tools));
    let to = at(r, Hit::Mode(Mode::Area));
    r.click(h, to);
    let to = at(r, Hit::Wait);
    r.click(h, to);
    let over = r.look().shots.covering();
    r.drag(over[0], (100, 100), (300, 260));
    r.run(500);
    let s = &r.look().shots;
    r.check(
        s.counts_down() && s.covering().is_empty() && s.tools.float.open && !s.preview.float.open,
        "it doesn't count down",
    );
    save(&[r.shot(h)], &r.out.join("Counting.png"));
    r.until(6.0, |a| !a.ui.as_ref().unwrap().shots.counts_down());
    let t = r.taken();
    r.check(
        t.is_some_and(|t| as_on_screen(&t.picture(), (100, 100)) == 0),
        "what it takes after the wait is wrong",
    );
    r.check(!r.look().shots.tools.float.open, "the seconds stay");
    r.does(keys::Does::Shot(Kind::Tools));
    let to = at(r, Hit::Close);
    r.click(h, to);
    r.check(!r.look().shots.choosing(), "the cross doesn't close the toolbar");
    r.ui().0.shots.tools.wait = 0;
}
/// Drags something in the window for drawing.
fn hold(r: &mut Rig, from: (i32, i32), to: (i32, i32)) {
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    let send = |r: &mut Rig, press: Option<ElementState>| {
        let device_id = DeviceId::dummy();
        let c = *POINTER.lock().unwrap();
        let e = r.ui().0.shots.edit.as_mut().unwrap();
        let at = e.at();
        let position = winit::dpi::PhysicalPosition::new((c.0 + win::AWAY - at.0) as f64, (c.1 - at.1) as f64);
        e.event(&WindowEvent::CursorMoved { device_id, position });
        if let Some(state) = press {
            let button = MouseButton::Left;
            e.event(&WindowEvent::MouseInput {
                device_id,
                state,
                button,
            });
        }
        r.run(80);
    };
    *POINTER.lock().unwrap() = from;
    send(r, None);
    send(r, Some(ElementState::Pressed));
    for k in 1..=5 {
        *POINTER.lock().unwrap() = (from.0 + (to.0 - from.0) * k / 5, from.1 + (to.1 - from.1) * k / 5);
        send(r, None);
    }
    send(r, Some(ElementState::Released));
    r.run(200);
}
fn drawing(r: &mut Rig) {
    use egui::pos2;
    use shot::{
        Kind,
        edit::{End, Tool},
    };
    r.reset();
    r.run(300);
    *POINTER.lock().unwrap() = (900, 300);
    r.does(keys::Does::Shot(Kind::Screen));
    r.taken();
    let (h, at) = (r.look().shots.preview.float.hwnd, r.look().shots.preview.place());
    r.click(h, ((at.0 + at.2) / 2, (at.1 + at.3) / 2));
    r.run(400);
    let Some(e) = &mut r.ui().0.shots.edit else {
        return r.check(false, "a click on the preview opens nothing");
    };
    let window = handle(&e.window);
    e.draw_with(Tool::Arrow, &[pos2(300.0, 300.0), pos2(700.0, 500.0)], "");
    e.draw_with(Tool::Box, &[pos2(800.0, 200.0), pos2(1200.0, 450.0)], "");
    let wave: Vec<_> = (0..60)
        .map(|i| pos2(300.0 + 8.0 * i as f32, 800.0 + 50.0 * (i as f32 * 0.3).sin()))
        .collect();
    e.draw_with(Tool::Pen, &wave, "");
    e.draw_with(Tool::Blur, &[pos2(1000.0, 600.0), pos2(1500.0, 850.0)], "");
    e.draw_with(Tool::Text, &[pos2(400.0, 150.0)], "Look here");
    let all = e.count().0;
    e.back();
    e.back();
    let less = e.count().0;
    e.forth();
    e.forth();
    let again = e.count().0;
    // Nothing comes of a mere click.
    e.draw_with(Tool::Box, &[pos2(50.0, 50.0)], "");
    let same = e.count().0;
    r.check(
        (all, less, again, same) == (5, 3, 5, 5),
        format!("undo and redo: {all}, {less}, {again}, {same}"),
    );
    r.run(400);
    save(&[r.shot(window)], &r.out.join("Drawing.png"));
    // Its edges can be dragged, as far as the tools allow.
    let was = r.look().shots.edit.as_ref().unwrap().at();
    let middle = was.1 + was.3 / 2;
    let small = [(-160, -160), (-3000, -(was.2 - 970))];
    for (by, moved) in small {
        let e = r.look().shots.edit.as_ref().unwrap().at();
        let from = (e.0 - win::AWAY + e.2 - 2, middle);
        hold(r, from, (from.0 + by, middle));
        let now = r.look().shots.edit.as_ref().unwrap().at();
        r.check(
            now == (was.0, was.1, was.2 + moved, was.3),
            format!("dragged by {by} the window goes from {was:?} to {now:?}"),
        );
    }
    save(&[r.shot(window)], &r.out.join("Drawing, small.png"));
    let e = r.look().shots.edit.as_ref().unwrap().at();
    let from = (e.0 - win::AWAY + 2, middle);
    hold(r, from, (from.0 - (was.2 - 970), middle));
    let now = r.look().shots.edit.as_ref().unwrap().at();
    r.check(
        now.2 == was.2 && now.0 + now.2 == e.0 + e.2,
        format!("from the left it goes to {now:?}"),
    );
    // The slider in the corner: the right end is the closest, and a click on the number shows all of it again.
    let e = r.look().shots.edit.as_ref().unwrap().at();
    let (right, low) = (e.0 - win::AWAY + e.2, e.1 + e.3 - 20);
    for (x, much) in [(right - 72, 8.0), (right - 42, 0.0), (right - 140, 1.0)] {
        hold(r, (x, low), (x, low));
        let k = r.look().shots.edit.as_ref().unwrap().shows_at();
        r.check(
            if much == 8.0 {
                k > 7.99
            } else {
                k < 7.9 && (much == 0.0) == (k < 1.0)
            },
            format!("a click at {x} on the zoom of a window up to {right} gives {k}"),
        );
        save(&[r.shot(window)], &r.out.join(format!("Zoom {much}.png")));
    }
    hold(r, (right - 42, low), (right - 42, low));
    // Glass over it shows it, like the windows of apps.
    let e = r.look().shots.edit.as_ref().unwrap().at();
    let seen = r
        .app
        .shared
        .through((e.0 - win::AWAY + 50, e.1 + 50, e.0 - win::AWAY + 350, e.1 + 450));
    r.check(
        seen.iter().any(|w| w.0 == window),
        format!("glass over the window shows only {seen:?}"),
    );
    // Copy leaves the window open, with the drawing in it.
    let e = r.look().shots.edit.as_ref().unwrap().at();
    let copy = (e.0 - win::AWAY + e.2 - 14 - 76 - 46, e.1 + 28);
    hold(r, copy, copy);
    let e = r.look().shots.edit.as_ref();
    r.check(
        e.is_some_and(|e| e.has_copied() && e.count().0 == 5),
        "Copy doesn't copy, or something is lost",
    );
    save(&[r.shot(window)], &r.out.join("Copied.png"));
    let e = r.ui().0.shots.edit.as_mut().unwrap();
    e.draw_with(Tool::Crop, &[pos2(200.0, 100.0), pos2(1600.0, 900.0)], "");
    r.run(400);
    save(&[r.shot(window)], &r.out.join("Cropping.png"));
    let u = r.ui().0;
    let e = u.shots.edit.as_mut().unwrap();
    let Some(done) = e.result(&u.gpu) else {
        return r.check(false, "nothing comes of the drawing");
    };
    let (w, h) = done.size();
    let px = done.px.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect();
    let i = RgbaImage::from_raw(w, h, px).unwrap();
    let its = handle(&e.window);
    e.end = Some(End::Done { save: false });
    save(&[i.clone()], &r.out.join("Drawn.png"));
    let near = |p: &image::Rgba<u8>, c: [u8; 3]| (0..3).all(|k| p[k].abs_diff(c[k]) < 12);
    r.check((w, h) == (1400, 800), format!("cropped to {w} x {h}"));
    r.check(
        near(i.get_pixel(800, 100), [240, 60, 50]),
        "the box isn't where it was drawn",
    );
    let whole = win::checks(200, 100, 100, 60);
    r.check(
        i.get_pixel(20, 20).0[..3] == whole[(20 * 100 + 20) * 4..][..3],
        "beside the drawing it changed",
    );
    r.run(300);
    r.check(r.look().shots.edit.is_none(), "the window stays after Done");
    // Windows still shows it fading: without anything in it, it would turn white.
    let there = |h: isize| unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(win::hwnd(h))).as_bool() };
    r.check(
        there(its) && !win::is_shown(its),
        "what was drawn is gone before the window is",
    );
    std::thread::sleep(Duration::from_millis(700));
    r.run(50);
    r.check(!there(its), "the closed window is kept for good");
}
fn over_a_game(r: &mut Rig) {
    use shot::Kind;
    r.reset();
    r.run(300);
    let mut game = r.snap.clone();
    (game.fullscreen, game.foreground) = (true, 900_001);
    game.windows[0].frame = Some((0, 0, 1920, 1080));
    r.send(Event::Snapshot(game));
    r.run(900);
    let hidden = r.look().bar.look().0;
    r.does(keys::Does::Shot(Kind::Front));
    r.taken();
    r.run(600);
    let (out, dock) = (r.look().bar.look().0, r.look().dock.top(&r.app.shared).1);
    let at = r.look().shots.preview.place();
    r.check(
        hidden == 1.0 && out == 0.0 && r.app.shared.pinned,
        format!("the bar doesn't come out over a full-screen app: {hidden}, {out}"),
    );
    r.check(
        r.look().shots.preview.float.open && at.3 < dock,
        format!("the preview is at {at:?}, the dock at {dock}"),
    );
    // Back in the game, all of it leaves.
    r.app.summon();
    r.run(900);
    r.check(!r.look().shots.preview.float.open, "the preview stays over the game");
    let s = r.snap.clone();
    r.send(Event::Snapshot(s));
    r.run(900);
}
fn emoji_panel(r: &mut Rig) {
    use keys::{Does::Emoji, Switch::*};
    r.reset();
    // At the pointer, and all of it on the screen wherever that is.
    let was = *POINTER.lock().unwrap();
    for at in [(600, 300), (4, 4), (1915, 4), (4, 1075), (1915, 1075), (960, 1000)] {
        *POINTER.lock().unwrap() = at;
        r.does(Emoji);
        let f = &r.look().picker.float;
        let p = f.on_screen(f.pane());
        let off = |v: i32, from: i32, to: i32| (from - v).max(v - to).max(0);
        let far = off(at.0, p.0, p.2).max(off(at.1, p.1, p.3));
        r.check(
            inside(p, (0, 0, 1920, 1080)) && (1..140).contains(&far),
            format!("with the pointer at {at:?} the panel is at {p:?}"),
        );
        r.key(Cancel);
    }
    *POINTER.lock().unwrap() = was;
    r.does(Emoji);
    let p = &r.look().picker;
    let (open, all, h) = (p.float.open, p.count(), p.float.hwnd);
    r.check(open && all > 1200, format!("Win + . shows {all} emoji"));
    r.run(600);
    save(&[r.shot(h)], &r.out.join("Emoji.png"));
    // It scrolls along with the keys and goes back to the top.
    for _ in 0..12 {
        r.key(Row(1));
    }
    let p = &r.look().picker;
    r.check(
        p.scrolled() > 100.0 && p.chosen().is_some(),
        format!("scrolled {}", p.scrolled()),
    );
    for _ in 0..14 {
        r.key(Row(-1));
    }
    let up = r.look().picker.scrolled();
    r.check(up == 0.0, format!("back at the top: {up}"));
    // The strip at the bottom leads to each group, and tells which one is in view.
    for n in 0..9 {
        let at = r.look().picker.group(n).unwrap();
        r.click(h, at);
        let lit = r.look().picker.lit();
        r.check(lit == Some(n), format!("group {n} lights up {lit:?}"));
    }
    r.run(300);
    save(&[r.shot(h)], &r.out.join("Emoji flags.png"));
    let at = r.look().picker.group(2).unwrap();
    r.click(h, at);
    r.run(300);
    save(&[r.shot(h)], &r.out.join("Emoji animals.png"));
    for c in "pizza".chars() {
        r.send(Event::Switch(Type(c)));
    }
    r.run(100);
    let p = &r.look().picker;
    r.check(p.chosen() == Some("\u{1F355}"), format!("pizza finds {:?}", p.chosen()));
    save(&[r.shot(h)], &r.out.join("Emoji found.png"));
    // One after the other, and nothing remembers which.
    r.key(Go);
    r.check(r.look().picker.float.open, "it closes after one emoji");
    for _ in 0..5 {
        r.key(Type('\u{8}'));
    }
    let first = r.look().picker.chosen();
    r.check(first == Some("\u{1F600}"), format!("the first is {first:?}"));
    for c in "thumbs up".chars() {
        r.send(Event::Switch(Type(c)));
    }
    r.app.shared.cfg.emoji.tone = 5;
    r.key(Type(' '));
    let p = &r.look().picker;
    r.check(
        p.chosen() == Some("\u{1F44D}\u{1F3FF}"),
        format!("in the chosen color: {:?}", p.chosen()),
    );
    let at = r.look().picker.middle(0).unwrap();
    r.click(h, at);
    r.check(r.look().picker.float.open, "it closes after a click on one");
    for c in "qqzz".chars() {
        r.send(Event::Switch(Type(c)));
    }
    r.key(Go);
    r.check(r.look().picker.count() == 0, "nonsense finds something");
    r.key(Cancel);
    r.check(!r.look().picker.float.open, "Esc leaves it open");
    r.does(Emoji);
    r.does(Emoji);
    r.check(!r.look().picker.float.open, "the second Win + . closes it");
    r.reset();
}
fn clipboard(r: &mut Rig) {
    use keys::{Does::Clips, Switch::*};
    r.reset();
    r.does(Clips);
    let n = r.look().picker.count();
    r.check(n == 0, format!("{n} there before anything was copied"));
    r.run(200);
    save(
        &[r.shot(r.look().picker.float.hwnd)],
        &r.out.join("Clipboard empty.png"),
    );
    // Copied while it is open, it appears.
    crate::clips::make_up();
    r.run(300);
    let p = &r.look().picker;
    let (n, h) = (p.count(), p.float.hwnd);
    r.check(n == 12, format!("Win + V shows {n}"));
    save(&[r.shot(h)], &r.out.join("Clipboard.png"));
    // Pinned with the button and with Tab, they are first and saved.
    let [pin, _] = r.look().picker.first_buttons().unwrap();
    r.click(h, pin);
    r.key(Row(1));
    r.key(Row(1));
    r.key(Type('\t'));
    r.run(400);
    let n = r.look().picker.pins();
    r.check(n == 2, format!("{n} are pinned"));
    save(&[r.shot(h)], &r.out.join("Clipboard pinned.png"));
    let disk = crate::clips::on_disk();
    r.check(disk == Some(2), format!("saved are {disk:?}"));
    // Clearing leaves them, open or not.
    let at = r.look().picker.clearing().unwrap();
    r.click(h, at);
    let p = &r.look().picker;
    let (open, n) = (p.float.open, p.count());
    r.check(open && n == 2, format!("cleared, {n} are left"));
    r.check(
        r.look().picker.clearing().is_none(),
        "it can be cleared though only pinned ones are left",
    );
    r.run(200);
    save(&[r.shot(h)], &r.out.join("Clipboard cleared.png"));
    r.does(Clips);
    r.run(600);
    r.check(
        r.look().picker.count() == 0 || !r.look().picker.float.open,
        "it stays open",
    );
    r.does(Clips);
    let n = r.look().picker.count();
    r.check(n == 2, format!("the next time there are {n}"));
    // After a restart, and after it was switched off for a while, they are there again.
    for (how, off) in [("a restart", false), ("switching it off", true)] {
        r.key(Cancel);
        if off {
            r.app.shared.cfg.clips.enabled = false;
            r.run(400);
            r.app.shared.cfg.clips.enabled = true;
        } else {
            crate::clips::as_if_new();
        }
        r.run(400);
        let (n, disk) = (crate::clips::all().len(), crate::clips::on_disk());
        r.check(
            n == 2 && disk == Some(2),
            format!("after {how} there are {n}, saved {disk:?}"),
        );
        r.does(Clips);
    }
    // Not to be saved: the file goes, and they stay for now.
    r.app.shared.cfg.clips.keep = false;
    r.run(400);
    let disk = crate::clips::on_disk();
    r.check(disk.is_none(), format!("still saved: {disk:?}"));
    save(&[r.shot(h)], &r.out.join("Clipboard not saved.png"));
    r.app.shared.cfg.clips.keep = true;
    r.run(400);
    let disk = crate::clips::on_disk();
    r.check(disk == Some(2), format!("saved again are {disk:?}"));
    // Unpinned and forgotten, with the button and with Delete.
    let [_, cross] = r.look().picker.first_buttons().unwrap();
    r.click(h, cross);
    let n = r.look().picker.count();
    r.check(n == 1, format!("its round button leaves {n}"));
    let [pin, _] = r.look().picker.first_buttons().unwrap();
    r.click(h, pin);
    r.run(400);
    let (n, disk) = (r.look().picker.pins(), crate::clips::on_disk());
    r.check(n == 0 && disk.is_none(), format!("unpinned: {n}, saved {disk:?}"));
    r.key(Close);
    let n = r.look().picker.count();
    r.check(n == 0, format!("Delete leaves {n}"));
    // A click anywhere on a text pastes that one, and nothing else.
    for (n, left) in [(0, 0.05), (1, 0.4), (3, 0.75)] {
        r.key(Cancel);
        crate::clips::make_up();
        r.does(Clips);
        r.run(300);
        let id = crate::clips::all()[n].id;
        let at = r.look().picker.row(n, left).unwrap();
        r.click(h, at);
        let (open, got) = (r.look().picker.float.open, crate::clips::PASTED.swap(0, Relaxed));
        r.check(
            !open && got == id,
            format!("a click on text {n}: pasted {got} of {id}, open {open}"),
        );
    }
    // Our own text fields take it too, and stay open: a password, and those in the settings. The search doesn't.
    let whole = "The first thing that was copied";
    let paste = |r: &mut Rig| {
        r.does(Clips);
        r.run(300);
        let at = r.look().picker.row(0, 0.3).unwrap();
        r.click(h, at);
        // Typing on closes the panel, and is heard of only after that.
        r.key(Cancel);
        r.run(300);
    };
    r.check(win::leaves_keyboard(h), "a click on the panel takes the keyboard");
    r.send(Event::Search);
    r.run(500);
    let id = crate::clips::all()[0].id;
    crate::clips::PASTED.store(0, Relaxed);
    paste(r);
    let s = &r.look().search;
    let (open, got) = (s.open, s.typed().to_string());
    r.check(open && got.is_empty(), format!("the search gets {got:?}, open {open}"));
    let copied = crate::clips::PASTED.swap(0, Relaxed);
    r.check(copied == id, format!("on the clipboard is {copied} of {id}"));
    r.ui().0.search.close();
    r.run(300);
    // The password of a network.
    r.send(Event::Control(None));
    r.run(400);
    r.ui().0.control.wants_password();
    r.run(200);
    paste(r);
    let c = &r.look().control;
    let (open, got) = (c.open, c.password().unwrap_or_default().to_string());
    r.check(open && got == whole, format!("the password gets {got:?}, open {open}"));
    r.reset();
    r.run(300);
    // Every box on every page of the settings, those for the user's own menus included.
    let keep = std::mem::replace(&mut r.app.shared.cfg.own, made(3));
    r.send(Event::OpenSettings);
    r.run(500);
    let mut boxes = 0;
    for n in 0.. {
        let Some(page) = r.ui().0.settings.as_mut().unwrap().turn_to(n) else {
            break;
        };
        r.run(300);
        for (at, id) in r.look().settings.as_ref().unwrap().boxes() {
            r.ui().0.settings.as_mut().unwrap().seek(at);
            r.run(200);
            let from = r.look().settings.as_ref().unwrap().cursor(id);
            paste(r);
            let to = r.look().settings.as_ref().unwrap().cursor(id);
            let ok = from.is_some() && to == from.map(|f| f + whole.len());
            r.check(ok, format!("a box on {page} at {at:?}: from {from:?} to {to:?}"));
            boxes += 1;
            // Found pages would hide the others.
            r.ui().0.settings.as_mut().unwrap().turn_to(n);
            r.run(200);
        }
    }
    println!("{boxes} boxes in the settings");
    r.check(boxes > 17, format!("only {boxes} boxes in the settings"));
    r.app.shared.cfg.own = keep;
    r.ui().0.settings = None;
    r.app.shared.settings = 0;
    r.run(300);
    r.does(Clips);
    r.run(100);
    r.key(Go);
    r.check(!r.look().picker.float.open, "it stays open after one is pasted");
    // Each has its own panel, and one makes way for the other.
    r.does(Clips);
    r.does(keys::Does::Emoji);
    r.check(r.look().picker.count() > 1200, "Win + . takes its place");
    r.does(Clips);
    let n = r.look().picker.count();
    r.check(n == 12, format!("Win + V takes its place with {n}"));
    // Switched off, everything is forgotten.
    r.key(Cancel);
    r.app.shared.cfg.clips.enabled = false;
    r.run(200);
    let n = crate::clips::all().len();
    r.check(n == 0, format!("switched off, it still knows {n}"));
    r.reset();
}
fn leads(r: &mut Rig) {
    use keys::{Does, Switch::*};
    r.reset();
    r.run(300);
    // The dock.
    r.does(Does::Dock);
    let on = |r: &Rig| r.app.lead.map(|l| l.0);
    r.check(
        on(r) == Some(Lead::Dock(0)) && r.look().dock.led,
        "Win + T goes to the dock",
    );
    save(&[r.shot(r.look().dock.hwnd)], &r.out.join("Dock keys.png"));
    let n = r.look().dock.count();
    r.key(Step(-1));
    r.check(
        on(r) == Some(Lead::Dock(n - 1)),
        format!("round to the last of {n}: {:?}", on(r)),
    );
    r.key(Step(1));
    r.key(Row(-1));
    let owner = r.look().popup.owner.clone();
    r.check(owner == Some(Owner::Dock), format!("Up opens its menu: {owner:?}"));
    r.key(Cancel);
    r.check(on(r).is_none() && r.look().popup.owner.is_none(), "Esc ends it");
    r.does(Does::Dock);
    r.key(Go);
    r.check(on(r).is_none() && !r.look().dock.led, "Enter ends it");
    // The tray icons.
    r.does(Does::Tray);
    let n = r.look().bar.tray_count();
    r.check(
        n > 1 && on(r) == Some(Lead::Tray(0)),
        format!("Win + B goes to {n} icons"),
    );
    r.key(Step(1));
    r.check(on(r) == Some(Lead::Tray(1)), "the arrows go on");
    r.key(Go);
    r.does(Does::Tray);
    r.does(Does::Tray);
    r.check(on(r).is_none(), "the second Win + B ends it");
    // The menu of the logo and the one beside it.
    r.does(Does::Logo);
    let owner = r.look().popup.owner.clone();
    r.check(owner == Some(Owner::Bar(0)), format!("Win + X opens {owner:?}"));
    for _ in 0..4 {
        r.key(Row(1));
    }
    r.key(Step(1));
    r.check(r.deep() == 1, format!("Right opens the tools: {} deep", r.deep()));
    save(&[r.shot(r.look().sides[0].hwnd)], &r.out.join("Tools.png"));
    r.key(Row(1));
    r.key(Step(-1));
    r.check(
        r.deep() == 0 && r.look().popup.owner.is_some(),
        format!("Left closes them: {} deep", r.deep()),
    );
    r.key(Step(1));
    r.key(Row(1));
    r.key(Go);
    r.check(
        on(r).is_none() && r.look().popup.owner.is_none(),
        "Enter opens one and ends it",
    );
    // Hidden, the bar and the dock come out for it and go again.
    r.app.shared.cfg.dock.hide = Hide::Always;
    r.app.shared.cfg.bar.hide = Hide::Always;
    r.run(1500);
    for (what, name) in [(Does::Dock, "dock"), (Does::Tray, "bar"), (Does::Logo, "logo")] {
        r.does(what);
        let u = r.look();
        let there = if name == "dock" {
            !u.dock.unseen(&r.app.shared)
        } else {
            !u.bar.unseen(&r.app.shared)
        };
        r.check(there, format!("the hidden one comes out: {name}"));
        r.key(Cancel);
        r.run(1200);
        let u = r.look();
        let gone = u.dock.unseen(&r.app.shared) && u.bar.unseen(&r.app.shared);
        r.check(gone && !r.app.shared.pinned, format!("it goes again: {name}"));
    }
    r.reset();
    r.run(600);
}
impl Rig {
    fn does(&mut self, what: keys::Does) {
        self.send(Event::Does(what));
        self.run(700);
    }
    fn key(&mut self, k: keys::Switch) {
        self.send(Event::Switch(k));
        self.run(500);
    }
}
fn all_windows(r: &mut Rig) {
    use keys::{Does::Windows, Switch::*};
    r.reset();
    r.does(Windows);
    let (all, pick) = r.look().mission.list();
    let mut there: Vec<isize> = all.iter().flatten().map(|w| w.0).collect();
    there.sort_unstable();
    r.check(
        all.len() == 1 && there == [900_001, 900_002, 900_003] && pick == Some(900_001),
        format!("Win + Tab shows {all:?}, at {pick:?}"),
    );
    let pane = r.look().mission.pane(0);
    let fits = all.iter().flatten().all(|w| inside(w.1, pane));
    r.check(fits, format!("all inside {pane:?}: {all:?}"));
    // The real windows must not show through the glass, nor beside it, and the menu bar keeps its place.
    let (floor, at) = r.look().mission.floor(0);
    r.check(
        win::is_shown(floor) && at.1 <= pane.1 && (at.0, at.2, at.3) == (0, 1920, 1080),
        format!("the desktop covers the real windows at {at:?}"),
    );
    // So the menu bar and the dock have only the desktop behind them, whatever lies below it.
    let glass = [Glass::Bar(0), Glass::Top(0), Glass::Dock(0)];
    let behind = |r: &mut Rig| glass.map(|g| r.app.shared.worker.wanted(g));
    let now = behind(r);
    r.check(
        !now.iter().any(|l| matches!(l, Live::Windows(..))),
        format!("behind the bar and the dock are {now:?}"),
    );
    let h = r.look().mission.windows()[0];
    save(&[r.shot(h)], &r.out.join("All windows.png"));
    // The arrows go through all of them and round again.
    let mut seen = vec![];
    for _ in 0..3 {
        r.key(Step(1));
        seen.extend(r.look().mission.list().1);
    }
    seen.sort_unstable();
    r.check(seen == there, format!("the arrows reach {seen:?}"));
    // One closes meanwhile, then another one comes.
    let mut fewer = r.snap.clone();
    fewer.windows.retain(|w| w.hwnd != 900_002);
    r.send(Event::Snapshot(fewer));
    r.run(400);
    let n = r.look().mission.list().0[0].len();
    r.check(n == 2, format!("{n} are left"));
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(400);
    // A click goes to a window, and one between them back.
    let (all, _) = r.look().mission.list();
    let at = all[0].iter().find(|w| w.0 == 900_003).unwrap().1;
    r.point(((at.0 + at.2) / 2, (at.1 + at.3) / 2), 100);
    let pick = r.look().mission.list().1;
    r.check(pick == Some(900_003), format!("pointing chooses {pick:?}"));
    r.click(h, ((at.0 + at.2) / 2, (at.1 + at.3) / 2));
    r.run(700);
    r.check(!r.look().mission.there(), "it stays after a click on a window");
    r.check(!win::is_shown(floor), "the desktop still covers the windows");
    r.does(Windows);
    r.click(h, (pane.0 + 4, pane.1 + 4));
    r.run(700);
    r.check(!r.look().mission.there(), "it stays after a click beside them");
    for end in [Cancel, Go] {
        r.does(Windows);
        r.check(r.look().mission.on, "it opens again");
        r.key(end);
        r.run(300);
        r.check(!r.look().mission.there(), format!("it stays after {end:?}"));
    }
    r.does(Windows);
    r.does(Windows);
    r.check(!r.look().mission.there(), "the second Win + Tab closes it");
    // Only the chosen window stays, where the settings say so, and only if one was chosen.
    for (alone, end, want) in [(false, Go, 0), (true, Cancel, 0), (true, Go, 2)] {
        r.app.shared.cfg.mission.alone = alone;
        r.ui().0.mission.sent.clear();
        r.does(Windows);
        let pick = r.look().mission.list().1;
        r.key(end);
        r.run(500);
        let sent = r.look().mission.sent.clone();
        r.check(
            sent.len() == want && !sent.iter().any(|h| Some(*h) == pick),
            format!("only the chosen one stays: {alone}, {end:?} on {pick:?} minimizes {sent:?}"),
        );
    }
    r.app.shared.cfg.mission.alone = false;
    // Without names, with nothing open, and from a corner.
    r.app.shared.cfg.mission.names = false;
    r.app.shared.cfg.reduce_motion = true;
    r.does(Windows);
    r.check(r.look().mission.list().0[0].len() == 3, "all are there without names");
    r.key(Cancel);
    let mut none = r.snap.clone();
    none.windows.clear();
    r.send(Event::Snapshot(none));
    r.run(100);
    r.does(Windows);
    r.check(r.look().mission.list().1.is_none(), "there is none to choose");
    r.key(Step(1));
    r.check(!r.look().mission.on, "with nothing open any key closes it");
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(100);
    use crate::config::Corner;
    for (c, at) in [
        (Corner::TopLeft, (0, 0)),
        (Corner::TopRight, (1919, 0)),
        (Corner::BottomLeft, (0, 1079)),
        (Corner::BottomRight, (1919, 1079)),
    ] {
        for corner in [Corner::Off, c] {
            r.app.shared.cfg.mission.corner = corner;
            r.point((900, 500), 100);
            r.point(at, 800);
            let on = r.look().mission.on;
            r.check(on == (corner == c), format!("{corner:?} at {at:?}: {on}"));
            // Staying there doesn't open it a second time.
            r.key(Cancel);
            r.run(500);
            r.check(!r.look().mission.on, format!("{corner:?} opens it again"));
        }
    }
    // Every monitor shows its own, and a game counts as well.
    let mut two = r.snap.clone();
    two.displays = vec![
        display("a", (0, 0, 1920, 1080), true, 1.0, 60.0),
        display("b", (1920, 0, 4480, 1440), false, 1.5, 60.0),
    ];
    two.windows[1].frame = Some((2100, 100, 3000, 900));
    two.windows[2].frame = Some((1920, 0, 4480, 1440));
    two.full = vec![(1920, 0, 4480, 1440)];
    r.send(Event::Snapshot(two));
    r.run(600);
    r.does(Windows);
    let (all, _) = r.look().mission.list();
    let on = |i: usize| {
        all.get(i)
            .map(|b| b.iter().map(|w| w.0).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let mut second = on(1);
    second.sort_unstable();
    r.check(
        on(0) == [900_001] && second == [900_002, 900_003],
        format!("on two monitors: {all:?}"),
    );
    let fits = (0..all.len()).all(|i| all[i].iter().all(|w| inside(w.1, r.look().mission.pane(i))));
    r.check(fits, format!("inside their monitors: {all:?}"));
    r.key(Cancel);
    r.reset();
    // A game that fills the screen behind the window in front: only the desktop shows around the windows, so it is the
    // desktop too that the menu bar and the dock have behind them, until all is back.
    let mut s = r.snap.clone();
    let mut game = s.windows[0].clone();
    (game.hwnd, game.z, game.frame) = (900_077, 90, Some(s.screen));
    s.windows[0].frame = Some((300, 60, 1500, 800));
    s.windows.push(game);
    r.send(Event::Snapshot(s));
    r.run(600);
    let shows = |r: &mut Rig| {
        glass.map(|g| matches!(r.app.shared.worker.wanted(g), Live::Windows(_, w) if w.iter().any(|w| w.0 == 900_077)))
    };
    let before = shows(r);
    r.does(Windows);
    let (during, floor) = (shows(r), r.look().mission.floor(0).1);
    r.check(
        floor == (0, 0, 1920, 1080),
        format!("the desktop covers the game at {floor:?}"),
    );
    while r.look().mission.list().1 != Some(900_077) {
        r.key(Step(1));
    }
    let h = r.look().mission.windows()[0];
    save(&[r.shot(h)], &r.out.join("All windows, a game chosen.png"));
    r.key(Cancel);
    r.run(500);
    let after = shows(r);
    r.check(
        before[1] && during == [false; 3] && after == before,
        format!("the game is behind the bar, its top and the dock: {before:?}, then {during:?}, then {after:?}"),
    );
    r.reset();
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(600);
}
fn places(r: &mut Rig) {
    use keys::{Does::Places, Switch::*};
    use tile::Spot;
    r.reset();
    r.does(Places);
    let f = &r.look().places.float;
    let (open, h, pane) = (f.open, f.hwnd, f.on_screen(f.pane()));
    r.check(
        open && inside(pane, (0, 0, 1920, 1080)),
        format!("Win + Z: {open}, {pane:?}"),
    );
    save(&[r.shot(h)], &r.out.join("Places.png"));
    let mut seen = vec![r.look().places.chosen()];
    for _ in 0..6 {
        r.key(Step(1));
        seen.push(r.look().places.chosen());
    }
    let all = [
        Spot::Left,
        Spot::Right,
        Spot::TopLeft,
        Spot::TopRight,
        Spot::BottomLeft,
        Spot::BottomRight,
        Spot::Fill,
    ];
    r.check(seen == all, format!("the arrows go {seen:?}"));
    let at = r.look().places.middle(Spot::TopRight);
    r.point(at, 100);
    r.key(Row(1));
    let now = r.look().places.chosen();
    r.check(now == Spot::BottomRight, format!("down from the top right: {now:?}"));
    r.key(Go);
    r.check(!r.look().places.float.open, "it stays after Enter");
    r.does(Places);
    let at = r.look().places.middle(Spot::Left);
    r.click(h, at);
    r.check(!r.look().places.float.open, "it stays after a click");
    r.does(Places);
    r.key(Cancel);
    r.check(!r.look().places.float.open, "Esc leaves it open");
    r.does(Places);
    r.does(Places);
    r.check(!r.look().places.float.open, "the second Win + Z closes it");
    r.reset();
}
fn numbers(r: &mut Rig) {
    r.reset();
    r.run(100);
    let dock = &r.look().dock;
    let ids: Vec<bool> = (0..12).map(|n| dock.app(n).is_some()).collect();
    let n = ids.iter().filter(|i| **i).count();
    r.check(n > 0 && ids[..n].iter().all(|i| *i), format!("the dock has {ids:?}"));
    for n in 0..10 {
        for another in [false, true] {
            r.does(keys::Does::App(n, another));
        }
    }
}
fn commands(r: &mut Rig) {
    r.reset();
    r.show(On::Search);
    let ask = |r: &mut Rig, t: &str| {
        r.ui().0.search.write(t);
        r.run(80);
        r.look().search.found()
    };
    let v = ask(r, "ipconfig /all");
    r.check(
        v.first().is_some_and(|h| h == "Command: Run: ipconfig /all"),
        format!("a command: {v:?}"),
    );
    let v = ask(r, "notepad");
    let at = |what: &str| v.iter().position(|h| h.starts_with(what));
    r.check(
        at("App: Notepad") < at("Command: Run"),
        format!("an app comes before its command: {v:?}"),
    );
    r.app.shared.cfg.search.run = false;
    ask(r, "no");
    let v = ask(r, "ipconfig /all");
    r.check(
        !v.iter().any(|h| h.contains("Run:")),
        format!("though it is off: {v:?}"),
    );
    r.reset();
}
#[test]
#[ignore]
fn own_menus() {
    part("own menus", |r| {
        let bar = |r: &Rig| -> Vec<(String, i32, i32)> { r.look().bar.menus_there() };
        r.check(bar(r).is_empty(), "nobody has menus before making them");
        r.app.shared.cfg.own = made(3);
        r.run(300);
        let there = bar(r);
        r.check(
            there
                .iter()
                .map(|m| m.0.as_str())
                .eq(["Work", "Menu number 1", "Menu number 2"]),
            format!("the bar has {there:?}"),
        );
        let h = r.look().bar.hwnd;
        let at = (there[0].1, there[0].2);
        r.click(h, at);
        r.check(
            r.look().popup.owner == Some(Owner::Bar(2)) && r.deep() == 0,
            "a click opens it",
        );
        // Over an entry on the way nothing opens at once.
        r.point(r.row_of(0, "Further"), 40);
        r.check(r.deep() == 0, "a submenu waits a moment");
        r.run(300);
        r.check(r.deep() == 1, "pointing at a submenu opens it");
        r.point(r.row_of(1, "And further"), 350);
        r.point(r.row_of(2, "The last"), 350);
        r.check(r.deep() == 3, format!("{} deep instead of 3", r.deep()));
        let marks: Vec<_> = std::iter::once(&r.look().popup)
            .chain(&r.look().sides)
            .map(|p| p.mark().is_some())
            .collect();
        r.check(
            marks == [true, true, true, false],
            format!("the way there stays marked: {marks:?}"),
        );
        let places: Vec<_> = std::iter::once(&r.look().popup)
            .chain(&r.look().sides)
            .map(|p| p.place())
            .collect();
        r.check(
            places.windows(2).all(|p| p[1].0 > p[0].0),
            format!("each to the right of the last: {places:?}"),
        );
        for (n, i) in std::iter::once(&r.look().popup)
            .chain(&r.look().sides)
            .map(|p| p.hwnd)
            .collect::<Vec<_>>()
            .into_iter()
            .enumerate()
        {
            let _ = r.shot(i).save(r.out.join(format!("deep {n}.png")));
        }
        // Back to the first one, over another entry.
        r.point(r.row_of(0, "Notes"), 500);
        r.check(
            r.deep() == 0 && r.look().popup.owner.is_some(),
            "pointing elsewhere closes them",
        );
        r.point(r.row_of(0, "Nothing here"), 350);
        r.check(
            matches!(&r.look().sides[0].entries[..], [Entry::Item { act: None, label, .. }] if label == "Empty"),
            "an empty one says so",
        );
        r.check(
            r.look().popup.spot("Unfinished").is_some(),
            "what has nothing to do is there",
        );
        // A click opens at once, and what is clicked in the last one happens.
        let p = r.look().popup.hwnd;
        r.click(p, r.row_of(0, "Further"));
        r.check(r.deep() == 1, "a click opens a submenu");
        r.point(r.row_of(1, "And further"), 350);
        r.point(r.row_of(2, "The last"), 350);
        let (last, spot) = (r.look().sides[2].hwnd, r.row_of(3, "Settings"));
        r.click(last, spot);
        r.run(400);
        r.check(r.look().settings.is_some(), "the entry does what it says");
        r.check(r.look().popup.owner.is_none() && r.deep() == 0, "and all of them close");
        r.ui().0.settings = None;
        // Another preset, or none.
        r.app.shared.cfg.own.shown = false;
        r.run(200);
        r.check(bar(r).is_empty(), "they can be turned off");

        // More than there is room for.
        r.app.shared.cfg.own = made(30);
        r.run(300);
        let there = bar(r);
        let last = there.last().unwrap().clone();
        r.check(
            last.0 == "\u{BB}" && last.1 < 1920 * 62 / 100,
            format!("the rest is in one more: {there:?}"),
        );
        r.click(h, (last.1, last.2));
        let n = r.look().popup.entries.len();
        r.check(
            n + there.len() - 1 == 30,
            format!("{n} there and {} in the bar", there.len() - 1),
        );
        let first = format!("Menu number {}", there.len() - 1);
        r.point(r.row_of(0, &first), 350);
        r.check(r.deep() == 1, "and opens from there");
        r.reset();
        r.run(400);
        r.check(r.deep() == 0, "nothing stays open");

        // At the right edge there only is room on the left.
        let (u, sh) = r.ui();
        let v = vec![Entry::More {
            label: "Side".into(),
            rows: made(1).sets.remove(0).rows,
        }];
        u.popup.open(&u.gpu, sh, Owner::Dock, Anchor::Below(1880, 300), v);
        r.point(r.row_of(0, "Side"), 350);
        let (a, b) = (r.look().popup.place(), r.look().sides[0].place());
        r.check(b.0 < a.0 && b.0 >= -30, format!("it opens to the left: {a:?} {b:?}"));
        r.reset();

        // They are on the main monitor until another one is chosen.
        let all = [
            display("main", (0, 0, 1920, 1080), true, 1.0, 60.0),
            display("other", (1920, 0, 3840, 1080), false, 1.0, 60.0),
        ];
        r.plug(&all, all[1].rect);
        r.app.shared.cfg.own = made(3);
        r.run(300);
        let (main, others) = (
            bar(r).len(),
            r.look()
                .extras
                .iter()
                .map(|e| e.bar.menus_there().len())
                .collect::<Vec<_>>(),
        );
        r.check(
            main == 3 && others == [0],
            format!("{main} menus on the main monitor and {others:?} on the other"),
        );
        r.app.shared.cfg.own.monitor = Some("other".into());
        r.run(300);
        let there = r.look().extras[0].bar.menus_there();
        r.check(
            bar(r).is_empty() && there.len() == 3,
            format!("moved to the other monitor: {} left, {there:?} there", bar(r).len()),
        );
        let h = r.look().extras[0].bar.hwnd;
        r.click(h, (there[0].1, there[0].2));
        let p = r.look().popup.place();
        r.check(
            r.look().popup.owner == Some(Owner::Bar(2)) && p.0 >= 1890,
            format!("they open there: {p:?}"),
        );
        r.reset();
        r.app.shared.cfg.own = made(3);
        r.app.shared.cfg.own.monitor = Some("other".into());
        r.plug(&all[..1], all[0].rect);
        r.run(300);
        r.check(bar(r).len() == 3, "with that monitor unplugged they are back");
        r.reset();
    });
}
#[test]
#[ignore]
fn own_settings() {
    use egui::{Event as E, Modifiers, PointerButton, pos2, vec2};
    part("own settings", |r| {
        r.reset();
        r.send(Event::OpenSettings);
        r.run(500);
        let page = settings::Settings::pages()
            .iter()
            .position(|p| *p == "My menus")
            .unwrap();
        // First as people see it.
        for (dark, name) in [(true, "dark"), (false, "light")] {
            r.app.shared.cfg.theme = if dark { Theme::Dark } else { Theme::Light };
            for (own, what) in [(Default::default(), "empty"), (made(3), "full")] {
                r.app.shared.cfg.own = own;
                let s = r.ui().0.settings.as_mut().unwrap();
                s.turn_to(page);
                r.run(400);
                let s = r.ui().0.settings.as_mut().unwrap();
                s.choose(if what == "full" { Some(2) } else { None });
                s.again();
                r.run(400);
                let h = handle(&r.look().settings.as_ref().unwrap().window);
                let _ = r.shot(h).save(r.out.join(format!("{what} {name}.png")));
            }
        }
        r.reset();
        let mut s = r.ui().0.settings.take().expect("the settings open");
        let mut bad = vec![];
        let mut checks = 0;
        let sh = &mut r.app.shared;
        sh.cfg.own = Default::default();
        s.turn(page);
        let mut time = 0.0;
        let mut frame = |s: &mut settings::Settings, sh: &mut Shared, e: Vec<E>| {
            time += 0.1;
            s.try_out(sh, vec2(1000.0, 1400.0), time, e)
        };
        let press = |pressed, pos| E::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let tree = |v: &[own::Row]| {
            v.iter()
                .map(|r| format!("{}{}", r.name, r.level))
                .collect::<Vec<_>>()
                .join(" ")
        };
        macro_rules! at {
            ($name:expr) => {{
                let _ = frame(&mut s, sh, vec![]);
                let all = frame(&mut s, sh, vec![]);
                let found = all
                    .iter()
                    .find(|w| w.4 == $name && w.0.left() > 290.0)
                    .map(|w| w.0);
                found.unwrap_or_else(|| {
                    panic!(
                        "no {} in {:?}",
                        $name,
                        all.iter().map(|w| w.4.clone()).collect::<Vec<_>>()
                    )
                })
            }};
        }
        macro_rules! click {
            ($name:expr) => {{
                let p = at!($name).center();
                for e in [E::PointerMoved(p), press(true, p), press(false, p)] {
                    frame(&mut s, sh, vec![e]);
                }
                frame(&mut s, sh, vec![E::PointerGone]);
            }};
        }
        macro_rules! check {
            ($ok:expr, $what:expr) => {{
                checks += 1;
                if !$ok {
                    let own = &sh.cfg.own;
                    bad.push(format!(
                        "{}: {:?}",
                        $what,
                        own.set().map(|s| (&s.name, tree(&s.rows)))
                    ));
                }
            }};
        }
        macro_rules! now {
            () => {
                sh.cfg.own.set().map_or(String::new(), |s| tree(&s.rows))
            };
        }
        click!("New");
        check!(now!() == "Menu0", "a new preset has a menu");
        click!("Add: Item");
        frame(&mut s, sh, vec![E::Text("One".into())]);
        check!(now!() == "Menu0 One1", "what is typed names the new entry");
        click!("Find an app");
        frame(&mut s, sh, vec![E::Text("notep".into())]);
        click!("Notepad");
        check!(
            sh.cfg.own.sets[0].rows[1].kind
                == own::Kind::Item(own::Deed::App(Pin {
                    id: PAD.into(),
                    name: "Notepad".into()
                })),
            "an app is chosen"
        );
        click!("Menu");
        click!("Add: Submenu");
        click!("Add: Line");
        check!(now!() == "Menu0 One1 Submenu1 2", "a submenu and a line in it");
        click!("Add: Menu");
        check!(now!() == "Menu0 One1 Submenu1 2 Menu0", "another menu");
        // Dragged into the submenu, below its line.
        let (from, below) = (at!("One").center(), at!("Line"));
        let to = pos2(below.left() + 30.0 + 2.0 * 18.0 - 6.0, below.bottom());
        frame(&mut s, sh, vec![E::PointerMoved(from)]);
        frame(&mut s, sh, vec![press(true, from)]);
        for k in 1..=6 {
            frame(&mut s, sh, vec![E::PointerMoved(from + (to - from) * k as f32 / 6.0)]);
        }
        frame(&mut s, sh, vec![press(false, to)]);
        check!(now!() == "Menu0 Submenu1 2 One2 Menu0", "dragged into the submenu");
        click!("Undo");
        check!(now!() == "Menu0 One1 Submenu1 2 Menu0", "taken back");
        // Dropped far away, it stays where it was.
        frame(&mut s, sh, vec![E::PointerMoved(from)]);
        frame(&mut s, sh, vec![press(true, from)]);
        for x in [500.0, 700.0, 900.0] {
            frame(&mut s, sh, vec![E::PointerMoved(pos2(x, 1300.0))]);
        }
        frame(&mut s, sh, vec![press(false, pos2(900.0, 1300.0))]);
        check!(now!() == "Menu0 One1 Submenu1 2 Menu0", "dropped nowhere");
        click!("Fold Submenu");
        check!(sh.cfg.own.sets[0].rows[2].folded, "folded");
        click!("Submenu");
        click!("Delete");
        check!(now!() == "Menu0 One1 Menu0", "deleted with what is in it");
        click!("Undo");
        check!(now!() == "Menu0 One1 Submenu1 2 Menu0", "and back");

        // A shortcut, as the keyboard would tell it.
        sh.cfg.own.sets[0].rows[1].kind = own::Kind::Item(own::Deed::Keys(vec![]));
        click!("One");
        s.recorded(sh, Some(vec![own::CTRL, 0x41]));
        check!(
            sh.cfg.own.sets[0].rows[1].kind == own::Kind::Item(own::Deed::Keys(vec![])),
            "nobody asked for one"
        );
        click!("Shortcut");
        s.recorded(sh, Some(vec![own::CTRL, 0x41]));
        check!(
            sh.cfg.own.sets[0].rows[1].kind == own::Kind::Item(own::Deed::Keys(vec![own::CTRL, 0x41])),
            "a shortcut is taken"
        );

        // Presets: a copy, one out of a file, and one that is no such file.
        click!("Copy this preset");
        check!(sh.cfg.own.sets.len() == 2 && sh.cfg.own.on == 1, "a copy is in use");
        let file = r.out.join("preset.json").to_string_lossy().into_owned();
        s.picked(sh, win::Ask::Export("My menus".into()), file.clone());
        s.picked(sh, win::Ask::Import, file.clone());
        frame(&mut s, sh, vec![]);
        check!(sh.cfg.own.sets.len() == 2, "an import is only shown at first");
        click!("Cancel");
        s.picked(sh, win::Ask::Import, file.clone());
        click!("Add and use");
        // What is folded in the settings isn't written down.
        sh.cfg.own.sets[1].rows.iter_mut().for_each(|r| r.folded = false);
        check!(
            sh.cfg.own.sets.len() == 3 && sh.cfg.own.sets[2].rows == sh.cfg.own.sets[1].rows && sh.cfg.own.on == 2,
            "then it is added, as it was"
        );
        // Of two with one name, the one in use is saved.
        let was = sh.cfg.own.sets[2].clone();
        sh.cfg.own.sets[2].name = sh.cfg.own.sets[0].name.clone();
        sh.cfg.own.sets[2].rows.truncate(1);
        s.picked(sh, win::Ask::Export(sh.cfg.own.sets[2].name.clone()), file.clone());
        let saved = own::Set::read(&std::fs::read_to_string(&file).unwrap()).unwrap();
        check!(saved.rows.len() == 1, "the preset in use is saved");
        sh.cfg.own.sets[2] = was;
        std::fs::write(&file, "{\"dock\": 1}").unwrap();
        s.picked(sh, win::Ask::Import, file);
        click!("OK");
        check!(sh.cfg.own.sets.len() == 3, "another file is refused");
        for n in [2, 1, 0] {
            click!("Delete this preset");
            check!(sh.cfg.own.sets.len() == n, "a preset is deleted");
        }
        let _ = checks;
        r.checks += checks;
        for b in &bad {
            println!("BAD  {b}");
        }
        r.bad.extend(bad);
        r.app.ui.as_mut().unwrap().settings = None;
        drop(s);
    });
}
/// How busy live pictures keep the graphics card, in percent.
#[test]
#[ignore]
fn load_of_live_pictures() {
    part("load", |r| {
        (r.app.shared.cfg.bar.text, r.app.shared.cfg.bar.surface) = (TextColor::Light, Surface::Clear);
        r.app.apply();
        r.run(1500);
        gpu::shots::ON.store(false, std::sync::atomic::Ordering::Relaxed);
        for (name, dock, top, apart) in [
            ("dock", true, false, false),
            ("together", true, true, false),
            ("apart", true, true, true),
            ("dock", true, false, false),
            ("together", true, true, false),
            ("apart", true, true, true),
        ] {
            let ask = format!(
                "((Get-Counter '\\GPU Engine(pid_{}_*engtype_3D)\\Utilization Percentage' -SampleInterval 4).CounterSamples | Measure-Object CookedValue -Sum).Sum",
                std::process::id()
            );
            let mut c = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &ask])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut i = 0u32;
            while c.try_wait().unwrap().is_none() {
                i += 1;
                let px =
                    |r: Rect4| -> Vec<u8> { (0..r.2 * r.3 * 4).map(|k| 200 | (k as u32 / 9 + i * 3) as u8).collect() };
                let (a, b) = (r.look().dock.rect, r.look().bar.strip());
                if dock {
                    r.send(Event::Live(worker::Glass::Dock(0), Some(std::sync::Arc::new(px(a))), a));
                }
                if apart {
                    r.run(8);
                }
                if top {
                    r.send(Event::Live(worker::Glass::Top(0), Some(std::sync::Arc::new(px(b))), b));
                }
                r.run(if apart { 8 } else { 16 });
            }
            let mut said = String::new();
            std::io::Read::read_to_string(&mut c.stdout.take().unwrap(), &mut said).unwrap();
            println!("LOAD {name}: {} after {i} pictures", said.trim());
        }
    });
}
/// What a new live picture costs the thread that draws, in millions of cycles.
#[test]
#[ignore]
fn cost_of_a_picture() {
    use windows::Win32::System::{Threading::GetCurrentThread, WindowsProgramming::QueryThreadCycleTime};
    part("cost", |r| {
        r.run(1500);
        let now = || {
            let mut c = 0;
            let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
            c as f64 / 1e6
        };
        let mut sum = [0.0; 5];
        for i in 0..400u32 {
            let (u, sh) = r.ui();
            let (a, b) = (u.dock.rect, u.bar.rect);
            let px = |r: Rect4| -> Vec<u8> { (0..r.2 * r.3 * 4).map(|k| (k as u32 / 9 + i * 3) as u8).collect() };
            let (pa, pb) = (px(a), px(b));
            if i == 0 {
                gpu::shots::ON.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            let t0 = now();
            u.dock.live(&u.gpu, sh, Some(&pa), a);
            let t1 = now();
            u.dock.tick(&u.gpu, sh, 0.005, (0, 0), false);
            let t2 = now();
            u.bar.live(&u.gpu, sh, Some(&pb), b);
            let t3 = now();
            u.bar.tick(&u.gpu, sh, 0.005, (0, 0), None);
            let t4 = now();
            u.dock.tick(&u.gpu, sh, 0.005, (0, 0), false);
            u.bar.tick(&u.gpu, sh, 0.005, (0, 0), None);
            let t5 = now();
            for (s, d) in sum.iter_mut().zip([t1 - t0, t2 - t1, t3 - t2, t4 - t3, t5 - t4]) {
                *s += d / 400.0;
            }
            std::thread::sleep(Duration::from_millis(6));
        }
        println!(
            "COST dock picture {:.2} draw {:.2}, bar picture {:.2} draw {:.2}, both at rest {:.3}",
            sum[0], sum[1], sum[2], sum[3], sum[4]
        );
        r.check(sum[0] < 100.0, "it is quick enough");
    });
}
#[test]
#[ignore]
fn times_and_triggers() {
    part("triggers", |r| {
        behaviour(r);
        // On quitting they are all gone before anything else is, or they flash white.
        let ours = [On::Bar, On::Dock].map(|o| r.window(o));
        let before = ours.map(win::is_shown);
        win::hide_ours();
        r.check(
            before == [true; 2] && ours.iter().all(|h| !win::is_shown(*h)),
            format!("quitting leaves windows behind, which were {before:?}"),
        );
    });
}
#[test]
#[ignore]
fn every_control_of_the_settings() {
    part("settings", settings_window);
}
#[test]
#[ignore]
fn small_displays() {
    part("small", |r| displays(r, &DISPLAYS[..4]));
}
#[test]
#[ignore]
fn middle_displays() {
    part("middle", |r| displays(r, &DISPLAYS[4..8]));
}
#[test]
#[ignore]
fn large_displays() {
    part("large", |r| displays(r, &DISPLAYS[8..]));
}

#[test]
#[ignore]
fn other_scales() {
    part("scales", scales);
}
#[test]
#[ignore]
fn other_monitors() {
    part("monitors", monitors);
}

type Rect4 = (i32, i32, i32, i32);
fn display(id: &str, rect: Rect4, main: bool, scale: f32, hz: f32) -> win::Display {
    win::Display {
        id: id.into(),
        name: format!("Monitor {id}"),
        rect,
        main,
        scale,
        hz,
    }
}
fn inside(a: Rect4, b: Rect4) -> bool {
    a.0 >= b.0 && a.1 >= b.1 && a.2 <= b.2 && a.3 <= b.3
}
impl Rig {
    /// A click on one of our own windows.
    fn click(&mut self, h: isize, at: (i32, i32)) {
        *POINTER.lock().unwrap() = at;
        self.run(60);
        // The message gets there in any case, but a real click would not.
        self.check(
            !win::lets_through(h),
            format!("a click at {at:?} goes to what is behind"),
        );
        self.press(h, at);
    }
    /// One that gets there even where the bar or the dock is hidden and lets real ones through.
    fn press(&mut self, h: isize, at: (i32, i32)) {
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::WindowsAndMessaging::{PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP},
        };
        *POINTER.lock().unwrap() = at;
        self.run(60);
        for m in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            unsafe { PostMessageW(Some(win::hwnd(h)), m, WPARAM(0), LPARAM(0)) }.unwrap();
            self.run(60);
        }
        self.run(120);
    }
    fn right_click(&mut self, h: isize, at: (i32, i32)) {
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::WindowsAndMessaging::{PostMessageW, WM_RBUTTONDOWN, WM_RBUTTONUP},
        };
        *POINTER.lock().unwrap() = at;
        self.run(60);
        for m in [WM_RBUTTONDOWN, WM_RBUTTONUP] {
            unsafe { PostMessageW(Some(win::hwnd(h)), m, WPARAM(0), LPARAM(0)) }.unwrap();
            self.run(60);
        }
        self.run(120);
    }
    /// Drags from one place to another with the left button.
    fn drag(&mut self, h: isize, from: (i32, i32), to: (i32, i32)) {
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::WindowsAndMessaging::{PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP},
        };
        let send = |m| unsafe { PostMessageW(Some(win::hwnd(h)), m, WPARAM(0), LPARAM(0)) }.unwrap();
        *POINTER.lock().unwrap() = from;
        self.run(60);
        send(WM_LBUTTONDOWN);
        self.run(60);
        for k in 1..=8 {
            *POINTER.lock().unwrap() = (from.0 + (to.0 - from.0) * k / 8, from.1 + (to.1 - from.1) * k / 8);
            self.run(40);
        }
        send(WM_LBUTTONUP);
        self.run(120);
    }
    /// Plugs in these monitors, with a window in front on one of them.
    fn plug(&mut self, all: &[win::Display], front: Rect4) {
        let mut s = self.snap.clone();
        s.displays = all.to_vec();
        s.screen = all[0].rect;
        for w in &mut s.windows {
            w.frame = Some((front.0 + 300, front.1 + 200, front.0 + 1000, front.1 + 700));
        }
        // Something stays on the main one, or it would show the desktop's menus.
        if front != all[0].rect
            && let Some(w) = s.windows.iter_mut().rev().find(|w| w.hwnd != s.foreground)
        {
            let m = all[0].rect;
            w.frame = Some((m.0 + 200, m.1 + 300, m.0 + 700, m.1 + 700));
        }
        self.send(Event::Snapshot(s));
        for d in all {
            let (w, h) = (d.rect.2 - d.rect.0, d.rect.3 - d.rect.1);
            self.send(Event::Wallpaper(
                d.rect,
                Arc::new(RgbaImage::from_raw(w as u32, h as u32, win::checks(d.rect.0, d.rect.1, w, h)).unwrap()),
            ));
        }
        self.run(400);
    }
    fn names(&self, i: Option<usize>) -> Vec<String> {
        let u = self.look();
        i.map_or(&u.bar, |i| &u.extras[i].bar)
            .things()
            .into_iter()
            .map(|t| t.0)
            .collect()
    }
    fn spot(&self, i: usize, name: &str) -> (i32, i32) {
        self.look().extras[i]
            .bar
            .things()
            .into_iter()
            .find(|t| t.0 == name)
            .map(|t| (t.1, t.2))
            .unwrap_or((-9000, -9000))
    }
}

/// The bars and docks of the monitors beside the main one.
fn monitors(r: &mut Rig) {
    let main = display("main", (0, 0, 1920, 1080), true, 1.0, 180.0);
    // To the left, above and to the right, of every kind.
    let left = display("left", (-2880, 0, 0, 1800), false, 1.5, 60.0);
    let above = display("above", (200, -1440, 2760, 0), false, 1.25, 144.0);
    let tall = display("tall", (1920, -300, 3000, 1620), false, 1.0, 59.94);
    let all = [main.clone(), left.clone(), above.clone(), tall.clone()];
    r.reset();
    r.plug(&all, main.rect);
    r.check(
        r.look().extras.len() == 3,
        format!("3 other monitors, {} bars", r.look().extras.len()),
    );
    for (i, d) in all[1..].iter().enumerate() {
        let (bar, dock, scale) = {
            let e = &r.look().extras[i];
            (e.bar.look(), e.dock.window_rect(), d.scale)
        };
        let b = bar.2;
        r.check(
            bar.1
                && (b.0, b.1, b.2) == (d.rect.0, d.rect.1, d.rect.2 - d.rect.0)
                && b.3 == (r.base.bar.height * scale).round() as i32,
            format!("{}: menu bar at {b:?}", d.name),
        );
        let k = (dock.0, dock.1, dock.0 + dock.2, dock.1 + dock.3);
        r.check(
            inside(k, d.rect) && k.3 == d.rect.3,
            format!("{}: dock at {k:?} on {:?}", d.name, d.rect),
        );
        r.check(
            {
                // The icons are those of the main one.
                let on = |i| {
                    let mut v = r.names(i);
                    v.retain(|n| !["app", "menu"].contains(&n.as_str()));
                    v.sort();
                    v
                };
                on(Some(i)) == on(None) && on(None).contains(&"control".into())
            },
            format!("{}: on the bar are {:?}", d.name, r.names(Some(i))),
        );
        for (what, h) in [
            ("bar", r.look().extras[i].bar.hwnd),
            ("dock", r.look().extras[i].dock.hwnd),
        ] {
            let s = r.shot(h);
            let drawn = s.pixels().filter(|p| p.0[3] > 0).count();
            r.check(drawn > 500, format!("{}: nothing drawn in the {what}", d.name));
            save(&[s], &r.out.join(format!("{}-{what}.png", d.id)));
        }
        let mut real = windows::Win32::Foundation::RECT::default();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(win::hwnd(r.look().extras[i].bar.hwnd), &mut real)
                .unwrap();
        }
        r.check(
            (
                real.left - win::AWAY,
                real.top,
                real.right - real.left,
                real.bottom - real.top,
            ) == b,
            format!("{}: the window really is at {real:?}, not {b:?}", d.name),
        );
    }
    r.check(
        r.look().bar.look().2.0 == 0 && r.look().bar.look().2.2 == 1920,
        "the main bar stays on the main monitor",
    );

    // Every monitor's bar names what was in front on it last; one with nothing on it stays short.
    for (i, d) in all.iter().enumerate() {
        r.plug(&all, d.rect);
        let on: Vec<bool> = (0..4usize)
            .map(|k| r.names(k.checked_sub(1)).contains(&"app".to_string()))
            .collect();
        r.check(
            on.iter().enumerate().all(|(k, on)| *on == (k == i || k == 0)),
            format!("app on {}: named on {on:?}", d.name),
        );
    }
    // Minimizing or closing it changes nothing until something else is in front, and its name comes back at once.
    for (i, d) in all.iter().enumerate() {
        let bar = |r: &Rig, k: usize| {
            let u = r.look();
            k.checked_sub(1).map_or(&u.bar, |k| &u.extras[k].bar).titles()
        };
        let on = |r: &Rig| (0..4).map(|k| bar(r, k)).collect::<Vec<_>>();
        r.plug(&all, d.rect);
        let s = r.app.shared.snap.clone();
        let h = s.foreground;
        r.run(60);
        let before = on(r);
        let name = s.windows.iter().find(|w| w.hwnd == h).unwrap().name.clone();
        r.check(
            before[i] == [name.clone()],
            format!("{}: it names {:?}, not {name}", d.name, before[i]),
        );
        let mut down = s.clone();
        for w in &mut down.windows {
            if w.hwnd == h {
                w.frame = None;
            }
        }
        r.send(Event::Snapshot(down));
        r.run(60);
        r.check(
            on(r) == before,
            format!("{}: minimizing shows {:?}, not {before:?}", d.name, on(r)),
        );
        let mut shut = s.clone();
        shut.windows.retain(|w| w.hwnd != h);
        r.send(Event::Snapshot(shut.clone()));
        r.run(60);
        r.check(
            on(r) == before,
            format!("{}: closing shows {:?}, not {before:?}", d.name, on(r)),
        );
        let mut other = s.clone();
        // One on the same monitor, as each bar goes by its own.
        let on_it = |w: &&mut Win| w.hwnd != h && w.frame.is_some_and(|f| s.home(f) == d.rect);
        let next = other.windows.iter_mut().find(on_it).unwrap();
        next.name = "Another App".into();
        other.foreground = next.hwnd;
        r.send(Event::Snapshot(other));
        r.run(60);
        r.check(
            bar(r, i) == ["Another App"],
            format!("{}: another app shows {:?}", d.name, bar(r, i)),
        );
        r.send(Event::Snapshot(s.clone()));
        r.run(60);
        r.check(
            on(r) == before,
            format!("{}: going back shows {:?}, not {before:?}", d.name, on(r)),
        );
        // Everything on the main monitor minimized: its bar has the desktop's name, the others keep theirs.
        let mut none = s.clone();
        for w in &mut none.windows {
            if w.frame.is_some_and(|f| s.home(f) == main.rect) {
                w.frame = None;
            }
        }
        r.send(Event::Snapshot(none));
        r.run(60);
        let now = on(r);
        r.check(
            now[0].first().is_some_and(|n| n == "Desktop") && now[0].len() == 1,
            format!("{}: with the main monitor empty its bar shows {:?}", d.name, now[0]),
        );
        r.check(
            (1..4).all(|k| now[k] == before[k]),
            format!(
                "{}: with the main monitor empty the others show {:?}, not {:?}",
                d.name,
                &now[1..],
                &before[1..]
            ),
        );
        shut.foreground = 0;
        r.send(Event::Snapshot(shut));
        r.run(60);
        r.check(
            bar(r, 0).first().is_some_and(|n| n != "Desktop"),
            format!(
                "{}: closed with others left, the main bar shows {:?}",
                d.name,
                bar(r, 0)
            ),
        );
    }
    // Working on another monitor leaves the name and menus of the last window here.
    r.plug(&all, main.rect);
    {
        let titles = |r: &Rig| {
            let u = r.look();
            [u.bar.titles(), u.extras[0].bar.titles(), u.extras[1].bar.titles()]
                .map(|t| t.first().cloned().unwrap_or_default())
        };
        let place = |a: Rect4| Some((a.0 + 200, a.1 + 200, a.0 + 900, a.1 + 700));
        let mut s = r.app.shared.snap.clone();
        for (w, (at, name)) in s
            .windows
            .iter_mut()
            .zip([(main.rect, "One"), (left.rect, "Two"), (left.rect, "Three")])
        {
            (w.frame, w.name) = (place(at), name.into());
        }
        let ids: Vec<isize> = s.windows.iter().map(|w| w.hwnd).collect();
        for (front, want, gone) in [
            (0, ["One", "Two", ""], None),
            (1, ["One", "Two", ""], None),
            (2, ["One", "Three", ""], None),
            (0, ["One", "Three", ""], None),
            (1, ["Desktop", "Two", ""], Some(0)),
            (1, ["Desktop", "Two", ""], Some(1)),
            (2, ["Desktop", "Three", ""], None),
        ] {
            s.foreground = ids[front];
            if let Some(g) = gone {
                s.windows[g].frame = None;
            }
            r.send(Event::Snapshot(s.clone()));
            r.run(60);
            r.check(
                titles(r) == want,
                format!(
                    "window {front} in front, {gone:?} minimized: the bars say {:?}, not {want:?}",
                    titles(r)
                ),
            );
            let to = r.look().bar.latest(&r.app.shared);
            // Minimized, it is the one the main bar names: here the desktop.
            let want = if gone == Some(front) { 0 } else { ids[front] };
            r.check(
                to == want,
                format!("window {front} in front: a shortcut goes to {to}, not {want}"),
            );
        }
        // All of the other monitor's windows minimized: its bar keeps the last one.
        s.windows[2].frame = None;
        r.send(Event::Snapshot(s.clone()));
        r.run(60);
        r.check(
            titles(r) == ["Desktop", "Three", ""],
            format!("everything minimized: the bars say {:?}", titles(r)),
        );
    }
    r.reset();
    r.plug(&all, main.rect);
    r.app.shared.cfg.monitors.follow = false;
    r.run(150);
    r.check(
        r.names(None).contains(&"app".into()) && (0..3).all(|i| !r.names(Some(i)).contains(&"app".into())),
        "without following, only the main bar names the app",
    );
    r.reset();
    r.plug(&all, main.rect);

    // What is opened there opens there.
    for (i, d) in all[1..].iter().enumerate() {
        let bar = r.look().extras[i].bar.hwnd;
        let on = |p: Rect4| inside((p.0 + p.2 / 2, p.1 + p.3 / 2, p.0 + p.2 / 2, p.1 + p.3 / 2), d.rect);
        r.click(bar, r.spot(i, "logo"));
        let (o, p) = (r.look().popup.owner.clone(), r.look().popup.place());
        r.check(
            o == Some(Owner::Bar(0)) && on(p),
            format!("{}: the logo's menu {:?} at {p:?}", d.name, o.is_some()),
        );
        r.click(bar, r.spot(i, "logo"));
        r.check(
            r.look().popup.owner.is_none(),
            format!("{}: a second click closes the menu", d.name),
        );
        r.run(300);
        r.click(bar, r.spot(i, "control"));
        let (o, p) = (r.look().control.open, r.look().control.place());
        r.check(o && on(p), format!("{}: Control Center open {o} at {p:?}", d.name));
        // Straight from there to the main one.
        let (mb, at) = (
            r.look().bar.hwnd,
            r.look()
                .bar
                .things()
                .into_iter()
                .find(|t| t.0 == "control")
                .map(|t| (t.1, t.2))
                .unwrap(),
        );
        r.click(mb, at);
        let (o, p) = (r.look().control.open, r.look().control.place());
        r.check(
            o && p.0 > 0 && p.0 + p.2 <= 1920 + 60 && p.1 >= -60,
            format!("{}: then Control Center on the main one: {o} at {p:?}", d.name),
        );
        r.reset();
        r.run(300);
        r.click(bar, r.spot(i, "clock"));
        let (o, p) = (r.look().notes.float.open, r.look().notes.float.place());
        r.check(
            o && p.0 >= d.rect.0 && p.0 < d.rect.2,
            format!("{}: Notification Center open {o} at {p:?}", d.name),
        );
        r.reset();
        r.run(300);
        // The previews of an open app come from that dock, too.
        let s = r.look().extras[i].dock.spots()[0].clone();
        *POINTER.lock().unwrap() = (s.1, s.2);
        r.run(1100);
        let (o, p) = (r.look().peek.float.open, r.look().peek.float.place());
        r.check(o && on(p), format!("{}: window previews open {o} at {p:?}", d.name));
        r.reset();
        r.run(700);
        r.check(!r.look().peek.float.open, format!("{}: window previews stay", d.name));
    }

    // Hiding, each for itself, and the edges that bring them back.
    for (hide, covered, want) in [
        (Hide::Never, true, false),
        (Hide::Covered, false, false),
        (Hide::Covered, true, true),
        (Hide::Always, false, true),
    ] {
        r.reset();
        (r.app.shared.cfg.monitors.bar_hide, r.app.shared.cfg.monitors.dock_hide) = (hide, hide);
        let mut s = r.snap.clone();
        (s.displays, s.screen) = (all.to_vec(), main.rect);
        for w in &mut s.windows {
            w.frame = Some((left.rect.0 + 300, 400, left.rect.0 + 900, 700));
        }
        if covered {
            s.windows[0].frame = Some(left.rect);
        }
        r.send(Event::Snapshot(s));
        r.run(1300);
        let e = &r.look().extras[0];
        let got = (e.bar.look().0 > 0.9, e.dock.look().0 > 0.9);
        r.check(
            got == (want, want),
            format!("{hide:?}, covered {covered}: bar and dock hidden {got:?}, not {want}"),
        );
        r.check(
            r.look().bar.look().0 < 0.1,
            format!("{hide:?}: the main bar goes with them"),
        );
        if hide == Hide::Covered && covered {
            let e = &r.look().extras[1];
            let v = (e.bar.look().0, e.dock.look().0);
            r.check(
                v.0 < 0.1 && v.1 < 0.1,
                format!("covered on another monitor hides this one, too: {v:?}"),
            );
        }
        if !want {
            continue;
        }
        for (top, at) in [
            (true, (left.rect.0 + 1400, left.rect.1)),
            (false, ((left.rect.0 + left.rect.2) / 2, left.rect.3 - 1)),
        ] {
            *POINTER.lock().unwrap() = at;
            r.run(1100);
            let e = &r.look().extras[0];
            let back = if top { e.bar.look().0 } else { e.dock.look().0 };
            r.check(
                back < 0.1,
                format!(
                    "{hide:?}: the {} edge doesn't bring it back ({back})",
                    if top { "top" } else { "bottom" }
                ),
            );
            *POINTER.lock().unwrap() = (-9000, -9000);
            r.run(1100);
        }
    }

    // A film on one of them.
    r.reset();
    let mut s = r.snap.clone();
    (s.displays, s.screen, s.full) = (all.to_vec(), main.rect, vec![left.rect]);
    r.send(Event::Snapshot(s));
    r.run(600);
    let gone: Vec<_> = r
        .look()
        .extras
        .iter()
        .map(|e| (e.bar.look().1, e.dock.look().2))
        .collect();
    r.check(
        gone == [(false, false), (true, true), (true, true)] && r.look().bar.look().1 && r.look().dock.look().2,
        format!("a film on the left one: bars and docks there {gone:?}"),
    );

    // Settings of what there is, and of which monitors.
    r.plug(&all, main.rect);
    let there = |r: &Rig| {
        r.look()
            .extras
            .iter()
            .map(|e| (e.display.id.clone(), e.bar.look().1, e.dock.look().2))
            .collect::<Vec<_>>()
    };
    r.app.shared.cfg.monitors.bar = false;
    r.run(150);
    r.check(
        there(r).iter().all(|e| !e.1 && e.2),
        format!("menu bar off: {:?}", there(r)),
    );
    r.reset();
    r.app.shared.cfg.monitors.dock = false;
    r.run(150);
    r.check(
        there(r).iter().all(|e| e.1 && !e.2),
        format!("dock off: {:?}", there(r)),
    );
    r.reset();
    r.app.shared.cfg.monitors.control = false;
    r.run(150);
    r.check(
        !r.names(Some(0)).contains(&"control".into()) && r.names(None).contains(&"control".into()),
        "Control Center off on the others only",
    );
    r.reset();

    // The icons: as on the main one, until something else is chosen here.
    let icons = |r: &Rig, i: Option<usize>| {
        let v = r.names(i);
        ["search", "tray", "wifi", "mic"].map(|n| v.iter().any(|x| x == n))
    };
    {
        let b = &mut r.app.shared.cfg.bar;
        (b.search, b.tray, b.network) = (true, true, true);
    }
    r.run(150);
    let main_has = icons(r, None);
    r.check(
        main_has[..3] == [true; 3] && (0..3).all(|i| icons(r, Some(i)) == main_has),
        format!("icons as on the main one: {main_has:?}, {:?}", icons(r, Some(0))),
    );
    {
        let m = &mut r.app.shared.cfg.monitors;
        (m.search, m.tray, m.network) = (Some(false), Some(false), Some(false));
    }
    r.run(150);
    r.check(
        icons(r, None) == main_has && (0..3).all(|i| icons(r, Some(i))[..3] == [false; 3]),
        format!("icons off on the others only: {:?}", icons(r, Some(0))),
    );
    {
        let c = &mut r.app.shared.cfg;
        c.monitors = Default::default();
        (c.monitors.tray, c.bar.tray) = (Some(true), false);
    }
    r.run(150);
    r.check(
        !icons(r, None)[1] && (0..3).all(|i| icons(r, Some(i))[1]),
        "tray icons on the others only",
    );
    // One dragged there stays where it was put, on all of them.
    r.app.shared.cfg.bar.tray = true;
    r.app.shared.cfg.bar.tray_order = vec![];
    r.run(150);
    let trays = |r: &Rig| {
        let mut v = r.look().extras[0].bar.things();
        v.retain(|t| t.0 == "tray");
        v
    };
    let v = trays(r);
    r.check(v.len() == 4, format!("{} tray icons on the left one", v.len()));
    if v.len() == 4 {
        let bar = r.look().extras[0].bar.hwnd;
        let to = (v[2].1 - 4, v[2].2);
        r.drag(bar, (v[0].1, v[0].2), to);
        r.run(300);
        let order = r.app.shared.cfg.bar.tray_order.clone();
        r.check(
            order.first().is_some_and(|n| n != "red.exe") && order.contains(&"red.exe".into()),
            format!("dragged on another monitor: {order:?}"),
        );
        r.check(r.app.applied.bar.tray_order == order, "the new order is kept");
    }
    r.reset();
    r.app.shared.cfg.monitors.off = vec!["above".into()];
    r.run(200);
    r.check(
        there(r).iter().map(|e| e.0.as_str()).eq(["left", "tall"]),
        format!("one switched off: {:?}", there(r)),
    );
    r.app.shared.cfg.monitors.enabled = false;
    r.run(200);
    r.check(there(r).is_empty() && r.look().bar.look().1, "all switched off");
    r.reset();
    r.run(300);
    r.check(
        there(r).len() == 3 && there(r).iter().all(|e| e.1 && e.2),
        format!("on again: {:?}", there(r)),
    );
    // The main one switched off takes none of them with it.
    (r.app.shared.cfg.bar.enabled, r.app.shared.cfg.dock.enabled) = (false, false);
    r.run(200);
    r.check(
        there(r).iter().all(|e| e.1 && e.2) && !r.look().bar.look().1 && !r.look().dock.look().2,
        "no bar and dock on the main monitor only",
    );
    // Looks come from the same settings.
    r.reset();
    let was = r.look().extras[0].bar.look().2.3;
    r.app.shared.cfg.bar.height += 10.0;
    r.run(150);
    let now = r.look().extras[0].bar.look().2.3;
    r.check(
        now == was + 15,
        format!("10 points more height at 150%: {was} to {now}"),
    );

    // Unplugged, moved, and another scale, with a menu open on it.
    r.reset();
    r.run(300);
    let bar = r.look().extras[1].bar.hwnd;
    r.click(bar, r.spot(1, "logo"));
    r.check(r.look().popup.owner.is_some(), "a menu on the one above");
    r.plug(&[main.clone(), left.clone()], main.rect);
    r.check(
        there(r).len() == 1 && r.look().popup.owner.is_none() && r.app.at.is_none(),
        "unplugged while its menu was open",
    );
    for (rect, scale) in [
        ((1920, 0, 4480, 1440), 1.0),
        ((1920, 200, 5760, 2360), 2.0),
        ((-1080, 0, 0, 1920), 1.0),
        ((0, 1080, 1280, 1800), 1.0),
    ] {
        r.plug(&[main.clone(), display("left", rect, false, scale, 60.0)], main.rect);
        let e = &r.look().extras[0];
        let (b, k) = (e.bar.look().2, e.dock.window_rect());
        r.check(
            (b.0, b.1, b.2) == (rect.0, rect.1, rect.2 - rect.0) && inside((k.0, k.1, k.0 + k.2, k.1 + k.3), rect),
            format!("moved to {rect:?}: bar {b:?}, dock {k:?}"),
        );
    }
    r.plug(std::slice::from_ref(&main), main.rect);
    r.check(
        there(r).is_empty() && r.names(None).contains(&"app".into()),
        "only the main one left",
    );
    for _ in 0..6 {
        r.plug(&all, left.rect);
        r.plug(std::slice::from_ref(&main), main.rect);
    }
    r.plug(&all, left.rect);
    r.check(
        there(r).len() == 3 && there(r).iter().all(|e| e.1 && e.2),
        format!("plugged in again and again: {:?}", there(r)),
    );
}

fn looks_dock(r: &mut Rig) {
    use On::*;
    let flat = |c: &mut Config| c.dock.surface = Surface::Tinted;
    // The dock.
    r.vary(
        Dock,
        "surface",
        none,
        set!(dock.surface = [Surface::Liquid, Surface::Tinted, Surface::Acrylic, Surface::Opaque]),
    );
    r.vary(Dock, "tinted opacity", flat, set!(dock.paint.tinted = [0.0, 0.5, 1.0]));
    r.vary(
        Dock,
        "acrylic tint",
        |c| c.dock.surface = Surface::Acrylic,
        set!(dock.paint.acrylic = [0.0, 0.5, 1.0]),
    );
    r.vary(Dock, "own color", flat, set!(dock.paint.own = [false, true]));
    r.vary(
        Dock,
        "color",
        |c| {
            c.dock.surface = Surface::Opaque;
            c.dock.paint.own = true;
        },
        set!(dock.paint.rgb = [[255, 0, 0], [0, 255, 0], [250, 250, 250]]),
    );
    r.vary(Dock, "icon size", none, set!(dock.icon = [24.0, 60.0, 96.0]));
    r.vary(Dock, "space", none, set!(dock.spacing = [0.0, 15.0, 30.0]));
    r.vary(Dock, "padding", none, set!(dock.padding = [2.0, 15.0, 30.0]));
    r.vary(Dock, "radius", flat, set!(dock.radius = [0.0, 12.0, 24.0]));
    r.vary(Dock, "gap", none, set!(dock.gap = [0.0, 20.0, 40.0]));
    r.vary(
        Dock,
        "icon look",
        none,
        set!(
            dock.look = [
                Look::Default,
                Look::Mono,
                Look::MonoTinted,
                Look::MacOs,
                Look::MacGlass,
                Look::MacTinted,
                Look::Squircle
            ]
        ),
    );
    r.vary(
        Dock,
        "icon color",
        |c| c.dock.look = Look::MacTinted,
        set!(dock.icon_tint = [[255, 60, 60], [60, 255, 60]]),
    );
    r.vary(
        Dock,
        "color of Tinted",
        |c| (c.dock.look, c.dock.icon_accent) = (Look::MonoTinted, false),
        set!(dock.icon_tint = [[255, 60, 60], [60, 255, 60]]),
    );
    r.vary(
        Dock,
        "Tinted in the accent color",
        |c| (c.dock.look, c.accent) = (Look::MonoTinted, config::Accent::Manual),
        set!(accent_rgb = [[230, 40, 40], [40, 190, 60]]),
    );
    r.vary(Dock, "dots", none, set!(dock.indicators = [false, true]));
    r.vary(Dock, "open apps", none, set!(dock.show_running = [false, true]));
    r.vary(Dock, "recycle bin", none, set!(dock.show_trash = [false, true]));
    r.vary(Dock, "theme", flat, set!(theme = [Theme::Light, Theme::Dark]));
    pointing(r);
}

fn looks_glass(r: &mut Rig) {
    use On::*;
    r.vary(
        Dock,
        "preset",
        none,
        &[
            &|c| c.glass.apply_preset(Preset::ClearBar),
            &|c| c.glass.apply_preset(Preset::Clear),
            &|c| c.glass.apply_preset(Preset::Regular),
        ],
    );
    r.vary(
        Dock,
        "clear to tinted",
        none,
        set!(glass.transparency = [0.0, 0.5, 1.0]),
    );
    r.vary(Dock, "refraction", none, set!(glass.refraction = [0.0, 0.5, 1.0]));
    r.vary(Dock, "depth", none, set!(glass.depth = [1.0, 15.0, 40.0]));
    r.vary(Dock, "dispersion", none, set!(glass.dispersion = [0.0, 0.5, 1.0]));
    r.vary(Dock, "frost", none, set!(glass.frost = [0.0, 10.0, 40.0]));
    // The search is made of what was chosen, too, without a least of its own.
    r.vary(On::Search, "frost", none, set!(glass.frost = [0.0, 8.0, 20.0]));
    r.vary(
        On::Search,
        "tinted opacity",
        |c| c.dock.surface = Surface::Tinted,
        set!(dock.paint.tinted = [0.0, 0.4, 0.75]),
    );
    r.vary(Dock, "specular", none, set!(glass.specular = [0.0, 0.5, 1.0]));
    r.vary(
        Dock,
        "splay",
        |c| c.glass.specular = 1.0,
        set!(glass.splay = [0.0, 0.5, 1.0]),
    );
    r.vary(
        Dock,
        "light angle",
        |c| c.glass.specular = 1.0,
        set!(glass.light_angle = [-180.0, -45.0, 90.0]),
    );
    r.vary(Dock, "border", none, set!(glass.border = [0.0, 0.5, 1.0]));
    r.vary(
        Dock,
        "glass tint",
        |c| c.glass.tint_rgb = [255, 0, 0],
        set!(glass.tint = [false, true]),
    );
    r.vary(
        Dock,
        "tint color",
        |c| c.glass.tint = true,
        set!(glass.tint_rgb = [[255, 0, 0], [0, 0, 255]]),
    );
    r.vary(
        Dock,
        "tint strength",
        |c| {
            c.glass.tint = true;
            c.glass.tint_rgb = [255, 0, 0];
        },
        set!(glass.tint_strength = [0.0, 0.5, 1.0]),
    );
}

/// What is playing, in the bar and in the player that opens under it.
fn whats_playing(r: &mut Rig) {
    use On::*;
    let cover = |c| Arc::new(egui::ColorImage::filled([96, 96], c));
    let blue = [
        cover(egui::Color32::from_rgb(40, 90, 250)),
        cover(egui::Color32::from_rgb(40, 90, 250)),
    ];
    let media = |title: &str, song: bool, playing: bool, art: bool| {
        Event::Controls(Box::new(crate::system::State {
            media: Some(crate::system::Media {
                title: title.into(),
                artist: "Some Band".into(),
                song,
                wide: None,
                playing,
                art: art.then(|| blue.clone()),
                id: CALC.into(),
                players: vec![CALC.into()],
                length: Duration::from_secs(200),
                at: (Duration::from_secs(20), Instant::now()),
                seek: true,
                next: true,
                previous: true,
                shuffle: None,
                repeat: None,
                looks: 0,
                seen: 0,
                album: String::new(),
            }),
            ..Default::default()
        }))
    };
    let says = |r: &Rig| r.app.shared.song.as_ref().map_or(String::new(), |s| s.text.clone());
    r.reset();
    r.send(media("A Song", true, true, true));
    r.run(100);
    r.check(
        says(r) == "Some Band – A Song",
        format!("a song in the bar says {:?}", says(r)),
    );
    r.vary(Bar, "what is playing", none, set!(bar.playing = [false, true]));
    // Up to some 34 letters a name is there to its end; a longer one takes no more room than that.
    let wide = |r: &mut Rig, title: &str| {
        r.send(media(title, true, true, true));
        r.run(100);
        let at = r
            .ui()
            .0
            .bar
            .things()
            .iter()
            .find(|t| t.0 == "playing")
            .map_or(0, |t| t.1);
        (at, r.shot(r.window(Bar)))
    };
    let names = [
        "A short one",
        "A bit longer one",
        "Longer than that one",
        "Twenty-one letters in it, and so many more that it is cut",
    ];
    let usual = std::mem::replace(&mut r.app.shared.cfg.bar.song, 1.0);
    let (at, shots): (Vec<i32>, Vec<_>) = names.iter().map(|n| wide(r, n)).unzip();
    r.app.shared.cfg.bar.song = usual;
    r.check(
        at.windows(2).all(|w| w[0] > w[1]) && at[0] - at[3] < 120,
        format!("how wide names are: {at:?}"),
    );
    let mut shots = shots;
    r.send(media(
        "USHER – DJ Got Us Fallin' In Love (feat. Pitbull)",
        false,
        true,
        true,
    ));
    r.run(100);
    shots.push(r.shot(r.window(Bar)));
    save(&shots, &r.out.join("Bar-names.png"));
    r.send(media("A Song", true, false, true));
    r.run(100);
    r.vary(Bar, "also while paused", none, set!(bar.paused = [false, true]));
    // As the tray opens and closes, it stays right beside the icons and never jumps.
    r.send(media("A Song", true, true, true));
    let names: Vec<String> = r.app.shared.tray.iter().map(|t| t.name.clone()).collect();
    r.app.shared.cfg.bar.tray_hidden = names.into_iter().skip(1).collect();
    r.run(200);
    for open in [true, false] {
        r.ui().0.bar.dots();
        let (mut ends, mut apart) = (vec![], 0f32);
        for _ in 0..40 {
            r.run(14);
            if let Some((icons, song)) = r.look().bar.beside() {
                apart = apart.max((icons - song).abs());
                ends.push(song);
            }
        }
        let way = (ends[0] - ends[ends.len() - 1]).abs();
        let back = ends
            .windows(2)
            .any(|w| if open { w[1] > w[0] + 0.1 } else { w[1] < w[0] - 0.1 });
        r.check(
            apart < 5.0 && way > 10.0 && !back,
            format!("tray opens {open}: the song is up to {apart:.1} from the icons, went {way:.0}, back {back}"),
        );
    }
    r.app.shared.cfg.bar.tray_hidden = r.base.bar.tray_hidden.clone();
    r.run(100);
    let mut sheet = vec![];
    for (title, song, playing, art) in [
        ("A Song", true, true, true),
        ("A Song", true, false, true),
        (
            "A video with a rather long title that goes on and on for longer than there is room",
            false,
            true,
            false,
        ),
        ("", false, true, false),
    ] {
        r.send(media(title, song, playing, art));
        r.run(150);
        sheet.push(r.shot(r.window(Bar)));
        let there = r.ui().0.bar.things().iter().any(|t| t.0 == "playing");
        r.check(there, format!("{title:?} shows in the bar"));
    }
    r.check(
        sheet.windows(2).all(|w| differ(&w[0], &w[1]) > 25),
        "each thing that plays looks its own in the bar",
    );
    let name = says(r);
    r.check(
        !name.is_empty() && name != "Some Band",
        format!("without a title it is the app: {name:?}"),
    );
    save(&sheet, &r.out.join("Bar-playing.png"));

    // A click opens the player around it, another closes it, and there are no tiles to go back to.
    r.send(media("A Song", true, true, true));
    r.run(150);
    let place = |r: &mut Rig| {
        let (u, _) = r.ui();
        u.bar
            .things()
            .into_iter()
            .find(|t| t.0 == "playing")
            .map(|t| (t.1, t.2))
    };
    let Some(at) = place(r) else {
        return r.check(false, "what is playing has a place in the bar");
    };
    let bar = r.ui().0.bar.hwnd;
    r.click(bar, at);
    r.run(300);
    let (open, owner, card) = {
        let (u, _) = r.ui();
        (u.control.open, u.control.owner(), u.control.place())
    };
    r.check(
        open && owner == Some(Owner::Playing),
        format!("a click opens the player: {open}, {owner:?}"),
    );
    r.check(
        (card.0 + card.2 / 2 - at.0).abs() < 4,
        format!("the player opens under it: {card:?} for {at:?}"),
    );
    save(&[r.shot(r.window(Control))], &r.out.join("Bar-player.png"));
    r.click(bar, at);
    r.run(100);
    let open = r.ui().0.control.open;
    r.check(!open, "a second click closes the player");
    r.run(300);
    // Straight from the player to the tiles.
    r.click(bar, at);
    r.run(100);
    let (u, sh) = r.ui();
    u.control.toggle(&u.gpu, sh, 1900, 40, control::Show::Tiles);
    let owner = u.control.owner();
    r.check(
        owner == Some(Owner::Control),
        format!("from the player to the tiles: {owner:?}"),
    );
    // Opening it has asked what really plays here, and that answer must not come after ours.
    let (u, sh) = r.ui();
    u.control.close(sh);
    r.run(1500);
    r.send(Event::Controls(Default::default()));
    r.run(100);
    let left = place(r);
    r.check(left.is_none(), "nothing plays, nothing shows");
    let (u, sh) = r.ui();
    u.control.close(sh);
    r.run(300);
}
fn looks_bar(r: &mut Rig) {
    use On::*;
    r.vary(
        Bar,
        "surface",
        none,
        set!(
            bar.surface = [
                Surface::Clear,
                Surface::Liquid,
                Surface::Tinted,
                Surface::Acrylic,
                Surface::Opaque
            ]
        ),
    );
    r.vary(
        Bar,
        "tinted opacity",
        |c| c.bar.surface = Surface::Tinted,
        set!(bar.paint.tinted = [0.0, 0.5, 1.0]),
    );
    r.vary(
        Bar,
        "acrylic tint",
        |c| c.bar.surface = Surface::Acrylic,
        set!(bar.paint.acrylic = [0.0, 0.5, 1.0]),
    );
    r.vary(
        Bar,
        "own color",
        |c| {
            c.bar.surface = Surface::Opaque;
        },
        set!(bar.paint.own = [false, true]),
    );
    r.vary(
        Bar,
        "color",
        |c| {
            c.bar.surface = Surface::Opaque;
            c.bar.paint.own = true;
        },
        set!(bar.paint.rgb = [[90, 0, 0], [0, 90, 0], [250, 250, 250]]),
    );
    r.vary(
        Bar,
        "height",
        |c| c.bar.surface = Surface::Opaque,
        set!(bar.height = [22.0, 34.0, 48.0]),
    );
    r.vary(
        Bar,
        "theme",
        |c| c.bar.surface = Surface::Liquid,
        set!(theme = [Theme::Light, Theme::Dark]),
    );
    for (name, surface) in [
        ("text color", Surface::Clear),
        ("text color on glass", Surface::Liquid),
        ("text color on opaque", Surface::Opaque),
    ] {
        r.vary(
            Bar,
            name,
            |c| c.bar.surface = surface,
            set!(bar.text = [config::TextColor::Light, config::TextColor::Dark]),
        );
    }
    // Light text gets a darker top of the screen on a bright wallpaper, and nothing on a dark one.
    r.reset();
    r.app.shared.cfg.bar.text = config::TextColor::Light;
    let s = r.app.shared.snap.screen;
    for (name, grey) in [("bright", 250), ("dark", 40)] {
        r.send(Event::Wallpaper(
            s,
            Arc::new(RgbaImage::from_pixel(
                (s.2 - s.0) as u32,
                (s.3 - s.1) as u32,
                image::Rgba([grey, grey, grey, 0]),
            )),
        ));
        // It fades over.
        r.run(900);
        r.show(Bar);
        let fade = r.look().bar.fade.window();
        let (bar, below) = (r.shot(r.window(Bar)), r.shot(fade));
        let _ = bar.save(r.out.join(format!("light text {name}.png")));
        let shown = unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(win::hwnd(fade)) }.as_bool();
        if grey == 40 {
            r.check(!shown, "a dark wallpaper gets no fade");
            let empty = bar.pixels().filter(|p| p.0[3] == 0).count();
            r.check(
                empty > 20000,
                format!("the bar darkens a dark wallpaper ({empty} clear dots)"),
            );
            continue;
        }
        let _ = below.save(r.out.join("fade.png"));
        let keep = r.app.shared.cfg.clone();
        let mut tops = vec![];
        for shade in [0.2, 0.5, 0.8] {
            r.app.shared.cfg.bar.shade = shade;
            r.app.apply();
            r.run(200);
            tops.push(255 - r.shot(fade).get_pixel(1, 1).0[3]);
        }
        r.check(
            tops.windows(2).all(|w| w[0] > w[1] + 30),
            format!("the setting for the darker top: {tops:?}"),
        );
        r.app.shared.cfg = keep;
        // The bar itself is clear; what is behind it only takes light away, most at the top, and ends without an edge.
        r.check(bar.get_pixel(1, 1).0[3] == 0, "the bar darkens the wallpaper itself");
        let black = below.pixels().all(|p| p.0[..3].iter().all(|c| *c <= 1));
        r.check(black, "the darker top has a picture in it");
        let on = |p: &image::Rgba<u8>| (250 * (255 - p.0[3] as u32) / 255) as u8;
        let a: Vec<u8> = (0..below.height()).map(|y| on(below.get_pixel(1, y))).collect();
        println!("fade: {a:?}");
        r.check(shown && a[0] < 205 && a[a.len() / 5] < 210, "the fade is too weak");
        // What is drawn is dithered, by one step at most, so that soft colours show no stripes.
        r.check(
            a.windows(2).all(|w| w[0] <= w[1] + 1 && w[1] <= w[0] + 2),
            "the fade has an edge",
        );
        r.check(*a.last().unwrap() >= 246, "the fade doesn't end");
    }
    r.wallpaper();
    r.run(200);
    // The gaps between the names are the same, whatever letters they begin and end with.
    let keep = r.app.shared.cfg.own.clone();
    for small in [true, false] {
        r.app.shared.cfg.own = made(3);
        r.app.shared.cfg.bar.lowercase = small;
        for (n, row) in r.app.shared.cfg.own.sets[0]
            .rows
            .iter_mut()
            .filter(|r| r.level == 0)
            .enumerate()
        {
            let name = ["essentials", "launchers", "websites", "jeff"][n % 4];
            row.name = if small { name.into() } else { format!("W{name}") };
        }
        r.show(Bar);
        r.run(400);
        let i = r.shot(r.window(Bar));
        let ink = |x: &u32| (0..28.min(i.height())).any(|y| i.get_pixel(*x, y).0[3] > 24);
        let (mut runs, mut gap): (Vec<(u32, u32)>, u32) = (vec![], 99);
        for x in 40..i.width() / 2 {
            if !ink(&x) {
                gap += 1;
                continue;
            }
            match runs.last_mut().filter(|_| gap < 12) {
                Some(l) => l.1 = x,
                None => runs.push((x, x)),
            }
            gap = 0;
        }
        let gaps: Vec<u32> = runs.windows(2).map(|w| w[1].0 - w[0].1).collect();
        println!("names at {:?}, letters at {runs:?}", r.look().bar.names_at());
        let (lo, hi) = (gaps.iter().min(), gaps.iter().max());
        r.check(
            gaps.len() >= 3 && hi.zip(lo).is_some_and(|(h, l)| h - l <= 1),
            format!("gaps between the names, small {small}: {gaps:?}"),
        );
        save(&[i], &r.out.join(format!("Bar names small {small}.png")));
    }
    (r.app.shared.cfg.own, r.app.shared.cfg.bar.lowercase) = (keep, false);
    r.run(200);
    r.vary(Bar, "app name in lowercase", none, set!(bar.lowercase = [false, true]));
    r.vary(Bar, "date", none, set!(bar.date = [false, true]));
    r.vary(Bar, "24 hours", none, set!(bar.clock_24h = [false, true]));
    r.vary(Bar, "seconds", none, set!(bar.seconds = [false, true]));
    r.vary(Bar, "search icon", none, set!(bar.search = [false, true]));
    r.vary(Bar, "tray", none, set!(bar.tray = [false, true]));
    r.vary(
        Bar,
        "tray icon style",
        none,
        set!(
            bar.tray_look = [
                config::TrayLook::Mono,
                config::TrayLook::Tint,
                config::TrayLook::Original
            ]
        ),
    );
    r.vary(
        Bar,
        "tray icon color",
        |c| c.bar.tray_look = config::TrayLook::Tint,
        set!(bar.tray_rgb = [[255, 60, 60], [60, 255, 60], [60, 60, 255]]),
    );
    whats_playing(r);
    r.vary(Bar, "network", none, set!(bar.network = [false, true]));
    r.vary(Bar, "microphone", none, set!(bar.mic = [false, true]));
    r.vary(Bar, "volume", none, set!(bar.volume = [false, true]));
    r.vary(Bar, "battery", none, set!(bar.battery = [false, true]));
    r.vary(
        Bar,
        "battery percentage",
        |c| c.bar.battery = true,
        set!(bar.battery_look = [BatteryLook::Beside, BatteryLook::Inside, BatteryLook::Hidden]),
    );
    // Nearly empty, half, full, and charging, in every look.
    r.reset();
    r.app.shared.cfg.bar.battery = true;
    let mut sheet = vec![];
    let real = r.app.shared.snap.status.battery;
    for look in [BatteryLook::Beside, BatteryLook::Inside, BatteryLook::Hidden] {
        r.app.shared.cfg.bar.battery_look = look;
        for b in [(9, false), (50, false), (100, false), (35, true), (100, true)] {
            r.app.shared.snap.status.battery = Some(b);
            r.app.apply();
            r.ui().0.bar.mark();
            r.run(120);
            sheet.push(r.shot(r.window(Bar)));
        }
    }
    r.app.shared.snap.status.battery = real;
    save(&sheet, &r.out.join("Bar-batteries.png"));
    r.check(
        sheet.windows(2).all(|w| differ(&w[0], &w[1]) > 4),
        "every state of the battery looks its own",
    );
    r.vary(Bar, "control center icon", none, set!(control.enabled = [false, true]));
    r.vary(
        Search,
        "highlight of the chosen one",
        none,
        &[
            &|_| skin::STRONGER.store(0, Relaxed),
            &|_| skin::STRONGER.store(200, Relaxed),
            &|_| skin::STRONGER.store(600, Relaxed),
        ],
    );
    // What is open and what is pointed at have highlights of their own in the bar.
    r.reset();
    r.show(On::Control);
    let mut seen = vec![];
    for much in [0, 100, 430] {
        skin::STRONGER.store(much, Relaxed);
        r.app.apply();
        r.ui().0.bar.mark();
        r.run(120);
        seen.push(r.shot(r.window(Bar)));
    }
    r.check(
        seen.windows(2).all(|w| differ(&w[0], &w[1]) > 100),
        "the highlight of what is open in the bar",
    );
    skin::STRONGER.store(100, Relaxed);
    r.reset();
    r.vary(Bar, "text size", none, set!(text.size = [0.7, 1.0, 1.6]));
    r.vary(Bar, "logo size", none, set!(bar.logo_size = [0.7, 1.0, 1.6]));
    r.vary(
        Bar,
        "tray hidden",
        none,
        &[&|c| c.bar.tray_hidden = vec![], &|c| {
            c.bar.tray_hidden = vec!["green.exe".into()]
        }],
    );
    r.vary(
        Bar,
        "tray order",
        |c| {
            c.bar.tray_hidden = vec![];
            c.bar.tray_look = config::TrayLook::Original;
        },
        &[
            &|c| c.bar.tray_order = vec!["red.exe".into(), "green.exe".into()],
            &|c| c.bar.tray_order = vec!["green.exe".into(), "red.exe".into()],
        ],
    );
    let logo = r.out.join("a logo.png");
    RgbaImage::from_fn(64, 64, |x, y| {
        if (x as i32 - 32).pow(2) + (y as i32 - 32).pow(2) < 900 {
            image::Rgba([250, 40, 40, 255])
        } else {
            image::Rgba([0; 4])
        }
    })
    .save(&logo)
    .unwrap();
    let logo = Some(logo.to_string_lossy().into_owned());
    r.vary(
        Bar,
        "logo",
        none,
        &[&|c| c.bar.logo = None, &|c| c.bar.logo = logo.clone()],
    );
    r.vary(
        Bar,
        "white logo",
        |c| c.bar.logo = logo.clone(),
        set!(bar.logo_white = [false, true]),
    );
}

/// The popup for volume and brightness: every look of it, that it glides, stays as long as it should and goes.
fn levels(r: &mut Rig) {
    let say = |r: &mut Rig, device: Option<&str>, value: f32, muted: bool| {
        r.send(Event::Level(level::Level {
            device: device.map(Into::into),
            value,
            muted,
            end: value >= 1.0,
        }))
    };
    let (mut sheet, mut last): (Vec<RgbaImage>, Option<RgbaImage>) = (vec![], None);
    for theme in [Theme::Light, Theme::Dark] {
        r.reset();
        r.app.shared.cfg.theme = theme;
        for (device, value, muted) in [
            (Some("Speakers"), 0.0, false),
            (Some("Speakers"), 0.02, false),
            (Some("Headphones with a very long name that has no room"), 0.5, false),
            (Some("Speakers"), 1.0, false),
            (Some("Speakers"), 0.5, true),
            (None, 0.7, false),
        ] {
            say(r, device, value, muted);
            r.run(450);
            let (h, open) = (r.look().level.float.hwnd, r.look().level.float.open);
            let now = r.shot(h);
            let new = last.as_ref().is_none_or(|l| differ(l, &now) > 25);
            r.check(
                open && new,
                format!("the popup at {value}, silent: {muted}, {device:?}"),
            );
            sheet.push(now.clone());
            last = Some(now);
        }
    }
    save(&sheet, &r.out.join("Level.png"));
    // The bar and the popup as they are on the screen, one under the other.
    {
        let (bar, popup, at) = (
            r.look().bar.hwnd,
            r.look().level.float.hwnd,
            r.look().level.float.place(),
        );
        let (bar, popup, left) = (r.shot(bar), r.shot(popup), win::screen().left);
        let mut both = RgbaImage::from_pixel(bar.width(), 140, image::Rgba([70, 90, 110, 255]));
        image::imageops::overlay(&mut both, &bar, 0, 0);
        image::imageops::overlay(&mut both, &popup, (at.0 - left) as i64, at.1 as i64);
        let part = image::imageops::crop_imm(&both, both.width() - 640, 0, 640, 140).to_image();
        save(&[part], &r.out.join("Level-place.png"));
    }
    let (f, under) = (&r.look().level.float, r.look().bar.hour_left());
    // Without the room around the glass that its shadow needs.
    let ends = f.place().0 + f.place().2 - (crate::float::MARGIN * f.scale).round() as i32;
    r.check(
        under.is_some_and(|u| u.abs_diff(ends) <= 2),
        format!("the popup ends at {ends}, the hour begins at {under:?}"),
    );
    // It is on its way at first, and there a little later.
    r.reset();
    r.app.shared.cfg.level.seconds = 1.0;
    say(r, Some("Speakers"), 0.2, false);
    r.run(200);
    say(r, Some("Speakers"), 0.8, false);
    r.run(30);
    let half = r.look().level.drawn();
    r.run(400);
    let there = r.look().level.drawn();
    r.check(half < 0.75 && there == 0.8, format!("it glides: {half}, then {there}"));
    r.run(1100);
    let f = &r.look().level.float;
    let gone = !f.open && !f.fading();
    r.check(gone, "the popup goes by itself");
    // Not beside the same slider, and not when it is turned off.
    r.show(On::Control);
    say(r, Some("Speakers"), 0.5, false);
    r.run(100);
    let over = r.look().level.float.open;
    r.check(!over, "the popup over the Control Center");
    r.reset();
    r.app.shared.cfg.level.enabled = false;
    say(r, Some("Speakers"), 0.6, false);
    r.run(100);
    let off = r.look().level.float.open;
    r.check(!off, "the popup although it is off");
    r.reset();
}
fn h_of(r: &mut Rig) -> isize {
    r.look().tile.float.hwnd
}
/// Where a dragged window would go: a pane of glass, exactly there, that goes again.
fn tiles(r: &mut Rig) {
    let mut last: Option<RgbaImage> = None;
    for theme in [Theme::Light, Theme::Dark] {
        r.reset();
        r.app.shared.cfg.theme = theme;
        for (s, opacity, brightness) in [
            (tile::Spot::Left, 0.2, 0.5),
            (tile::Spot::TopRight, 0.3, 0.0),
            (tile::Spot::Fill, 0.2, 1.0),
        ] {
            r.app.shared.cfg.tiling.opacity = opacity;
            r.app.shared.cfg.tiling.brightness = brightness;
            let a = s.place((5, 30, 1915, 1020), 5);
            r.send(Event::Tile(Some((a, 1))));
            r.run(30);
            // A picture with a pattern as fine as text.
            let at = r.look().tile.float.place();
            let px: Vec<u8> = (0..at.3)
                .flat_map(|y| {
                    (0..at.2).flat_map(move |x| {
                        if (x / 2 + y / 2) % 2 == 0 {
                            [250, 90, 40, 0]
                        } else {
                            [20, 60, 120, 0]
                        }
                    })
                })
                .collect();
            r.send(Event::Live(
                worker::Glass::Tile,
                Some(std::sync::Arc::new(px.clone())),
                at,
            ));
            r.run(25);
            // Solid from the start: half transparent the graphics card would mix it, and does that wrong.
            let h = h_of(r);
            let first = r.shot(h);
            let p = first.get_pixel(first.width() / 2, first.height() / 2).0;
            r.check(
                p[3] == 255,
                format!("the pane for {s:?} is solid while it appears: {p:?}"),
            );
            r.run(300);
            r.send(Event::Live(
                worker::Glass::Tile,
                Some(std::sync::Arc::new(px.clone())),
                at,
            ));
            r.run(40);
            let f = &r.look().tile.float;
            let (open, at, h) = (f.open, f.on_screen(f.pane()), f.hwnd);
            r.check(open && at == a, format!("the pane for {s:?} is at {at:?}, not {a:?}"));
            let now = r.shot(h);
            // Solid in the middle, or the monitor could show something else than a screenshot does.
            let p = now.get_pixel(now.width() / 2, now.height() / 2).0;
            r.check(p[3] == 255, format!("the pane for {s:?} is solid: {p:?}"));
            // Clear and only a bit lighter or darker, neither blurred nor bent.
            let off = (now.height() / 3..now.height() / 3 + 40)
                .flat_map(|y| (now.width() / 3..now.width() / 3 + 40).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let i = ((y * now.width() + x) * 4) as usize;
                    (0..3)
                        .map(|c| {
                            (px[i + c] as f32 * (1.0 - opacity) + tile::tone(brightness).0 as f32 * opacity
                                - now.get_pixel(x, y).0[c] as f32)
                                .abs()
                        })
                        .fold(0.0, f32::max)
                })
                .fold(0.0, f32::max);
            r.check(off < 4.0, format!("the pane for {s:?} is clear, off by {off}"));
            save(
                std::slice::from_ref(&now),
                &r.out.join(format!("Tile-{s:?}-{theme:?}.png")),
            );
            let new = last
                .as_ref()
                .is_none_or(|l| l.dimensions() != now.dimensions() || differ(l, &now) > 1000);
            r.check(new, format!("the pane for {s:?} looks like the one before"));
            last = Some(now);
        }
        r.send(Event::Tile(None));
        r.run(20);
        if r.look().tile.float.fading() {
            let h = h_of(r);
            let now = r.shot(h);
            let p = now.get_pixel(now.width() / 2, now.height() / 2).0;
            r.check(p[3] == 255, format!("the pane is solid while it goes: {p:?}"));
        }
        r.run(400);
        let f = &r.look().tile.float;
        let gone = !f.open && !f.fading() && f.place().2 == 1;
        r.check(gone, "the pane goes when the window is let go of");
    }
    r.reset();
}
/// The right sun on the brightness opens a page with a slider for every display, and each only sets its own.
fn every_display(r: &mut Rig) {
    for n in [1, 3] {
        r.reset();
        let mut s = r.snap.clone();
        s.displays = [
            display("1", (0, 0, 1920, 1080), true, 1.0, 60.0),
            display("2", (1920, 0, 3840, 1080), false, 1.0, 60.0),
            display("3", (3840, 0, 5760, 1080), false, 1.0, 60.0),
        ][..n]
            .to_vec();
        r.send(Event::Snapshot(s));
        r.run(100);
        r.show(On::Control);
        let state = crate::system::State {
            brightness: Some(0.8),
            others: [("2".to_string(), 0.3), ("3".to_string(), 0.6)].into(),
            ..Default::default()
        };
        let tap = |r: &mut Rig, at| {
            let (u, sh) = r.ui();
            u.control.press(sh, at);
            let _ = u.control.release(sh, at);
        };
        let sun = r.look().control.suns().0.expect("a sun");
        tap(r, sun);
        r.run(400);
        r.send(Event::Controls(Box::new(state.clone())));
        r.run(60);
        let _ = r
            .shot(r.window(On::Control))
            .save(r.out.join(format!("Displays {n}.png")));
        let (_, all, back) = r.look().control.suns();
        r.check(all.len() == n, format!("{} sliders for {n} displays", all.len()));
        for (i, at) in all.into_iter().enumerate() {
            r.send(Event::Controls(Box::new(state.clone())));
            r.run(20);
            tap(r, at);
            let k = r.look().control.known();
            let got = [k.brightness, k.others.get("2").copied(), k.others.get("3").copied()];
            let mut want = [Some(0.8), Some(0.3), Some(0.6)];
            want[i] = Some(0.5);
            let good = got
                .iter()
                .zip(want)
                .all(|(a, b)| (a.unwrap_or(9.0) - b.unwrap()).abs() < 0.02);
            r.check(good, format!("slider {i} of {n} leads to {got:?}"));
            // Readings from before don't move it again for a moment.
            r.run(950);
        }
        tap(r, back);
        r.run(100);
        let gone = r.look().control.suns().1.is_empty() && r.look().control.open;
        r.check(gone, "back from the displays to the controls");
    }
    // The same for the sound, with a few devices and with more than there is room for.
    for n in [1, 4, 14] {
        r.reset();
        r.show(On::Control);
        let outputs = (0..n)
            .map(|i| crate::system::Output {
                id: i.to_string(),
                name: format!("Speakers {i} (Some Streaming Speakers with a long name)"),
                glyph: "\u{E7F5}",
                on: i == 0,
            })
            .collect();
        let state = crate::system::State {
            volume: Some((0.8, false)),
            outputs,
            ..Default::default()
        };
        let tap = |r: &mut Rig, at| {
            let (u, sh) = r.ui();
            u.control.press(sh, at);
            let _ = u.control.release(sh, at);
        };
        // Again and again, because the thread that only pretends here has no devices.
        let feed = |r: &mut Rig, times| {
            for _ in 0..times {
                r.send(Event::Controls(Box::new(state.clone())));
                r.run(20);
            }
        };
        feed(r, 3);
        let open = r.look().control.choices(Page::Sound).0;
        tap(r, open);
        feed(r, 30);
        let _ = r.shot(r.window(On::Control)).save(r.out.join(format!("Sound {n}.png")));
        let (_, all, [volume, _, back]) = r.look().control.choices(Page::Sound);
        r.check(all.len() == n, format!("{} places for {n} devices", all.len()));
        feed(r, 1);
        tap(r, all[n - 1]);
        let on: Vec<bool> = r.look().control.known().outputs.iter().map(|o| o.on).collect();
        let good = on.iter().enumerate().all(|(i, o)| *o == (i == n - 1));
        r.check(good, format!("the last of {n} devices was chosen: {on:?}"));
        tap(r, volume);
        let v = r.look().control.known().volume.map_or(9.0, |v| v.0);
        r.check((v - 0.5).abs() < 0.02, format!("the volume on its page leads to {v}"));
        tap(r, back);
        r.run(100);
        let gone = r.look().control.choices(Page::Sound).1.is_empty() && r.look().control.open;
        r.check(gone, "back from the sound to the controls");
    }
    // And for the microphones, the ways to use the displays, and wireless displays.
    let device = |id: usize, glyph| crate::system::Output {
        id: id.to_string(),
        name: format!("Device {id} (with a long name that has to be cut off)"),
        glyph,
        on: id == 0,
    };
    for (what, screens, n) in [
        (Page::Mic, 1, 3),
        (Page::Mic, 1, 0),
        (Page::Project, 1, 4),
        (Page::Project, 2, 4),
        (Page::Cast, 1, 0),
        (Page::Cast, 1, 3),
        (Page::Power, 1, 3),
    ] {
        r.reset();
        r.app.shared.cfg.control.items = vec![
            Control::Volume,
            Control::Mic,
            Control::Project,
            Control::Cast,
            Control::Power,
        ];
        r.show(On::Control);
        let state = crate::system::State {
            mic: Some(false),
            inputs: (0..n).map(|i| device(i, "\u{E720}")).collect(),
            power: (0..n).map(|i| device(i, "\u{EC49}")).collect(),
            casts: (0..n).map(|i| device(i, "\u{EC15}")).collect(),
            project: Some(crate::win::Project::First),
            screens,
            ..Default::default()
        };
        let feed = |r: &mut Rig, times| {
            for _ in 0..times {
                r.send(Event::Controls(Box::new(state.clone())));
                r.run(20);
            }
        };
        feed(r, 3);
        let from = r.look().control.choices(what).0;
        let (u, sh) = r.ui();
        if matches!(what, Page::Mic | Page::Power) {
            let _ = u.control.right(sh, from);
        } else {
            u.control.press(sh, from);
            let _ = u.control.release(sh, from);
        }
        feed(r, 30);
        let name = format!("{what:?} {n} of {screens}.png");
        let _ = r.shot(r.window(On::Control)).save(r.out.join(name));
        let (_, all, [_, _, back]) = r.look().control.choices(what);
        r.check(all.len() == n, format!("{what:?}: {} rows, not {n}", all.len()));
        if let Some(last) = all.last().copied() {
            let (u, sh) = r.ui();
            // Whoever watches this PC knows nothing in a test, and may say so late and at any time.
            u.control.update(state.clone());
            u.control.press(sh, last);
            let _ = u.control.release(sh, last);
            let known = r.look().control.known();
            let good = match what {
                Page::Mic => known.inputs.iter().position(|o| o.on) == Some(n - 1),
                Page::Power => known.power.iter().position(|o| o.on) == Some(n - 1),
                // With one display there is nothing to choose.
                Page::Project if screens < 2 => known.project == Some(crate::win::Project::First),
                Page::Project => known.project == Some(crate::win::Project::Second),
                // Windows' own panel takes over.
                _ => !r.look().control.open,
            };
            r.check(good, format!("{what:?} with {screens} displays: the last row"));
        }
        if r.look().control.open {
            let (u, sh) = r.ui();
            u.control.press(sh, back);
            let _ = u.control.release(sh, back);
            r.run(100);
            let gone = r.look().control.page.is_none() && r.look().control.open;
            r.check(gone, format!("back from {what:?} to the controls"));
        }
    }
    // The keys for them open, change and close them.
    r.reset();
    for (page, want) in [
        (Some(Page::Sound), (true, Some(Page::Sound))),
        (Some(Page::Sound), (false, None)),
        (None, (true, None)),
        (Some(Page::Project), (true, Some(Page::Project))),
        (Some(Page::Cast), (true, Some(Page::Cast))),
        (Some(Page::Cast), (false, None)),
        (Some(Page::Project), (true, Some(Page::Project))),
        (None, (false, None)),
    ] {
        r.send(Event::Control(page));
        r.run(500);
        let now = (r.look().control.open, r.look().control.page);
        r.check(
            now == want,
            format!("the key ({page:?}) leads to {now:?}, not {want:?}"),
        );
    }
    r.reset();
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(100);
}
/// A picture of every page of the settings, light and dark; no two are the same.
fn settings_pages(r: &mut Rig) {
    for theme in [Theme::Light, Theme::Dark] {
        r.reset();
        r.app.shared.cfg.theme = theme;
        r.app.shared.cfg.bar.text = config::TextColor::Light;
        r.send(Event::OpenSettings);
        r.run(400);
        let mut last: Option<RgbaImage> = None;
        for n in 0.. {
            let Some(s) = &mut r.ui().0.settings else {
                return r.check(false, "the settings don't open");
            };
            let _ = s.window.request_inner_size(winit::dpi::PhysicalSize::new(1000, 1500));
            let Some(name) = s.turn_to(n) else { break };
            let h = crate::handle(&s.window);
            r.run(500);
            let now = r.shot(h);
            let same = last.as_ref().is_some_and(|l| differ(l, &now) < 2000);
            r.check(!same, format!("{name} looks like the page before it"));
            let _ = now.save(r.out.join(format!("Settings-{theme:?}-{}.png", name.replace(' ', "-"))));
            last = Some(now);
        }
        // In a small window the list of pages goes on below it, and the wheel brings the rest.
        use winit::event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent};
        let of = |r: &mut Rig, e: &WindowEvent| {
            if let Some(s) = &mut r.ui().0.settings {
                s.event(e);
            }
        };
        let s = r.ui().0.settings.as_ref().unwrap();
        let _ = s.window.request_inner_size(winit::dpi::PhysicalSize::new(1000, 420));
        let h = crate::handle(&s.window);
        r.run(500);
        let list = |r: &Rig| image::imageops::crop_imm(&r.shot(h), 0, 110, 250, 280).to_image();
        let first = list(r);
        let device_id = DeviceId::dummy();
        let position = winit::dpi::PhysicalPosition::new(120.0, 250.0);
        for (lines, moves) in [(-20.0, true), (20.0, false)] {
            of(r, &WindowEvent::CursorMoved { device_id, position });
            r.run(60);
            let (delta, phase) = (MouseScrollDelta::LineDelta(0.0, lines), TouchPhase::Moved);
            of(
                r,
                &WindowEvent::MouseWheel {
                    device_id,
                    delta,
                    phase,
                },
            );
            r.run(700);
            let far = differ(&first, &list(r));
            r.check(
                (far > 1500) == moves,
                format!("the list of pages, scrolled by {lines}: {far} dots differ"),
            );
        }
        r.ui().0.settings = None;
        r.app.shared.settings = 0;
        r.run(200);
    }
    r.reset();
}
fn looks_panels(r: &mut Rig) {
    use On::*;
    settings_pages(r);
    levels(r);
    tiles(r);
    for on in [Menu, Control, Popups, Center, Search, Peek] {
        r.vary(
            on,
            "surface",
            none,
            set!(dock.surface = [Surface::Liquid, Surface::Tinted, Surface::Acrylic, Surface::Opaque]),
        );
        r.vary(on, "theme", none, set!(theme = [Theme::Light, Theme::Dark]));
    }
    r.vary(Menu, "text size", none, set!(text.size = [0.7, 1.0, 1.6]));
    // The clock lights up under the pointer, and more so while its panel is open.
    r.reset();
    r.run(400);
    let plain = r.shot(r.window(Bar));
    let at = r
        .ui()
        .0
        .bar
        .things()
        .iter()
        .find(|t| t.0 == "clock")
        .map(|t| (t.1, t.2));
    *POINTER.lock().unwrap() = at.expect("the bar has a clock");
    r.run(200);
    let under = r.shot(r.window(Bar));
    let (u, sh) = r.ui();
    u.notes.toggle(&u.gpu, sh);
    r.run(400);
    let open = r.shot(r.window(Bar));
    // So faint that `differ` would miss it.
    let faint = |x: &RgbaImage, y: &RgbaImage| x.pixels().zip(y.pixels()).filter(|(x, y)| x != y).count();
    let (a, b) = (faint(&plain, &under), faint(&under, &open));
    r.check(
        a > 1000 && b > 1000,
        format!("the clock lights up: {a} dots under the pointer, {b} more once open"),
    );
    save(&[plain, under, open], &r.out.join("Bar-clock.png"));
    r.reset();
    r.run(400);
    // The accent colour, and the dot that tells of a new version.
    let manual = |c: &mut Config| {
        c.accent = config::Accent::Manual;
        c.notes.calendar = true;
    };
    for on in [Control, Center] {
        r.vary(
            on,
            "accent color",
            manual,
            set!(accent_rgb = [[230, 40, 40], [40, 190, 60]]),
        );
    }
    r.reset();
    crate::update::pretend(None);
    r.show(Menu);
    r.run(400);
    let without = r.shot(r.window(Menu));
    crate::update::pretend(Some("9.9.9"));
    r.show(Menu);
    r.run(700);
    let with = r.shot(r.window(Menu));
    r.check(differ(&without, &with) > 25, "a new version puts a dot in the menu");
    save(&[without, with], &r.out.join("Menu-update.png"));
    crate::update::pretend(None);
    // White text over a bright wallpaper.
    let s = r.app.shared.snap.screen;
    r.send(Event::Wallpaper(
        s,
        Arc::new(RgbaImage::from_pixel(
            (s.2 - s.0) as u32,
            (s.3 - s.1) as u32,
            image::Rgba([240, 240, 240, 0]),
        )),
    ));
    r.run(300);
    r.vary(
        Control,
        "darken bright wallpapers",
        none,
        set!(glass.darken = [0.0, 0.5, 0.75, 1.0]),
    );
    r.wallpaper();
    r.run(200);
    r.vary(Control, "size", none, set!(popups = [0.7, 1.0, 1.6]));
    r.vary(
        Control,
        "edge lighting",
        |c| c.glass.apply_preset(Preset::Regular),
        set!(control.edge = [false, true]),
    );
    r.vary(Popups, "size", none, set!(popups = [0.7, 1.0, 1.6]));
    r.vary(Popups, "at once", none, set!(notes.most = [1, 3, 5]));
    r.vary(Popups, "what they say", none, set!(notes.text = [false, true]));
    r.vary(Center, "calendar", none, set!(notes.calendar = [false, true]));
    r.vary(Search, "text size", none, set!(text.size = [0.9, 1.3, 1.6]));
    r.vary(Search, "web", none, set!(search.web = [false, true]));
    r.vary(Start, "text size", none, set!(text.size = [0.9, 1.3]));
    r.vary(Start, "theme", none, set!(theme = [Theme::Light, Theme::Dark]));
    r.vary(
        Switch,
        "look",
        none,
        set!(switch.look = [SwitchLook::Previews, SwitchLook::Icons]),
    );
    r.vary(Switch, "size", none, set!(previews = [0.6, 1.0, 1.6]));
    r.vary(Switch, "theme", none, set!(theme = [Theme::Light, Theme::Dark]));
    r.vary(Peek, "size", none, set!(previews = [0.6, 1.0, 1.6]));
    // An app whose last window closes while the pointer rests on its icon has nothing to preview.
    r.reset();
    r.app.shared.cfg.dock.peek_delay = 0.0;
    for _ in 0..3 {
        let (u, sh) = r.ui();
        let icon = Some(("just closed".to_string(), 900, 1000));
        u.peek.tick(&u.gpu, sh, 0.016, icon, (900, 1010), false);
    }
    let open = r.look().peek.float.open;
    r.check(!open, "previews of an app without windows");
}

/// The way out of a full-screen app: the Windows key brings out the menu bar and the dock, and sends them back.
fn windows_key(r: &mut Rig) {
    let there = |r: &Rig| {
        let u = r.look();
        [
            u.bar.look().1 && u.bar.look().0 < 0.1,
            u.dock.look().2 && !u.dock.unseen(&r.app.shared),
        ]
    };
    for round in 0..2 {
        r.check(
            there(r) == [false; 2],
            format!("{round}: hidden by the full-screen app"),
        );
        r.app.summon();
        r.run(1200);
        r.check(
            there(r) == [true; 2],
            format!("{round}: the Windows key brings both out: {:?}", there(r)),
        );
        // They stay, and what opens from them works.
        r.run(1500);
        r.check(there(r) == [true; 2], format!("{round}: they stay out: {:?}", there(r)));
        r.show(On::Control);
        r.run(300);
        r.check(
            r.look().control.open,
            format!("{round}: Control Center opens over a full-screen app"),
        );
        r.app.close_all();
        // The search is a way out, even where it isn't to open over full-screen apps by itself.
        let old = std::mem::replace(&mut r.app.shared.cfg.search.fullscreen, false);
        r.check(r.app.search_may(), format!("{round}: the search has no shortcut"));
        r.app.show_search();
        r.run(300);
        r.check(
            r.look().search.open,
            format!("{round}: the search doesn't open after the Windows key"),
        );
        r.ui().0.search.close();
        r.run(300);
        r.check(
            there(r) == [true; 2],
            format!("{round}: the bar and the dock went with the search"),
        );
        r.app.summon();
        r.run(50);
        let sliding = r.look().bar.look();
        r.check(
            sliding.1 && sliding.0 > 0.0,
            format!("{round}: the menu bar slides away: {sliding:?}"),
        );
        r.run(900);
        r.check(
            there(r) == [false; 2],
            format!("{round}: the next press hides both: {:?}", there(r)),
        );
        r.check(
            !r.app.search_may(),
            format!("{round}: the search keeps the game's keys"),
        );
        r.app.shared.cfg.search.fullscreen = old;
    }
}

/// The search and its list of apps, by keyboard and mouse.
fn start_menu(r: &mut Rig) {
    r.reset();
    r.show(On::Start);
    let names = r.look().search.home().names();
    r.check(
        names.len() == 4 && names.is_sorted(),
        format!("Start lists the apps {names:?}"),
    );
    // Typing searches in the same panel, and deleting it brings the apps back.
    let before = r.shot(r.window(On::Start));
    let place = r.look().search.place();
    r.ui().0.search.write("calc");
    r.run(120);
    let found = r.look().search.found();
    r.check(
        found.first().is_some_and(|f| f.contains("Calculator")),
        format!("Start finds {found:?}"),
    );
    let typed = r.shot(r.window(On::Start));
    r.check(
        differ(&before, &typed) > 500 && place == r.look().search.place(),
        "typing in Start",
    );
    r.ui().0.search.write("");
    r.run(120);
    let again = r.shot(r.window(On::Start));
    r.check(differ(&again, &typed) > 500, "Start doesn't show the apps again");
    // Pressed again it leaves.
    let press = |r: &mut Rig| {
        let (u, sh) = r.ui();
        u.search.elsewhere();
        u.search.toggle(&u.gpu, sh);
    };
    press(r);
    r.check(!r.look().search.open, "a second press doesn't close Start");
    r.run(300);
    // The same key again and again, however quickly.
    for open in [true, false, true, false] {
        r.ui().0.search.elsewhere();
        press(r);
        r.run(50);
        r.check(
            r.look().search.open == open,
            format!("quick presses: the search isn't {open}"),
        );
    }
    r.run(300);
    // The right button opens a menu with what Windows offers for the app, over the results and over the list.
    let labels = |r: &Rig| -> Vec<String> {
        r.look()
            .popup
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Item { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    };
    for (what, admin, file) in [("calc", false, false), ("notepad", true, true), ("", false, false)] {
        r.show(if what.is_empty() { On::Start } else { On::Search });
        r.ui().0.search.write(what);
        r.run(400);
        let at = r.look().search.row(0);
        r.ui().0.search.tap_right(at);
        let came = r
            .until(3.0, |m| {
                m.ui.as_ref().is_some_and(|u| u.popup.owner == Some(Owner::Search))
            })
            .is_some();
        r.run(300);
        let has = labels(r);
        let there = |l: &str| has.iter().any(|h| h == l);
        // Its picture of what is behind it has the search in it, not only the wallpaper.
        let under = r.app.shared.worker.wanted(Glass::Side(0));
        let search = r.look().search.hwnd;
        r.check(
            matches!(&under, Live::Windows(_, w) if w.last().is_some_and(|p| p.0 == search)),
            "the search behind its menu",
        );
        r.check(
            came && r.look().search.open && there("Open") && (there("Keep in Dock") || there("Remove from Dock")),
            format!("the menu of an app in the search, for {what:?}: {has:?}"),
        );
        if !what.is_empty() {
            r.check(
                there("Run as administrator") == admin && there("Show in File Explorer") == file,
                format!("the menu of {what:?} has what fits: {has:?}"),
            );
            let menu = r.shot(r.window(On::Menu));
            save(&[menu], &r.out.join(format!("Search-menu-{what}.png")));
        }
        // It doesn't outlive the search.
        r.ui().0.search.close();
        r.run(400);
        r.check(r.look().popup.owner.is_none(), "the menu goes with the search");
    }
    r.reset();
    r.run(300);
    // The list grows out of the button below the empty search, and the field stays where it is.
    r.app.shared.cfg.search.apps = false;
    press(r);
    r.run(600);
    let (none, plain) = (r.shot(r.window(On::Search)), {
        let (u, sh) = r.ui();
        u.search.button(sh)
    });
    r.check(plain.is_none(), "the button shows though it is switched off");
    press(r);
    r.run(400);
    r.app.shared.cfg.search.apps = true;
    press(r);
    r.run(1000);
    let shown = r.shot(r.window(On::Search));
    r.check(differ(&none, &shown) > 200, "no button below the empty search");
    save(&[none, shown], &r.out.join("Search-button.png"));
    // It is only there while nothing is typed.
    r.ui().0.search.write("calc");
    r.run(300);
    let typing = {
        let (u, sh) = r.ui();
        u.search.button(sh)
    };
    r.check(typing.is_none(), "the button stays while one types");
    r.ui().0.search.write("");
    r.run(600);
    let place = r.look().search.place();
    let alone = r.shot(r.window(On::Search));
    let field = |i: &RgbaImage| image::imageops::crop_imm(i, 0, 0, i.width(), i.height() / 8).to_image();
    let at = {
        let (u, sh) = r.ui();
        u.search.button(sh)
    };
    let Some(at) = at else {
        return r.check(false, "the button is back after the text is gone");
    };
    r.ui().0.search.tap(at);
    r.run(100);
    r.check(r.look().search.start, "a click on the button doesn't open the list");
    r.run(700);
    r.check(r.look().search.unfolded() == 1.0, "the list doesn't unfold all the way");
    let both = r.shot(r.window(On::Start));
    r.check(
        r.look().search.start && place == r.look().search.place() && r.look().search.unfolded() == 1.0,
        "Start over the open search",
    );
    r.check(differ(&alone, &both) > 500, "no list below the open search");
    let moved = differ(&field(&alone), &field(&both));
    if let Ok(to) = std::env::var("SHOTS") {
        let _ = (
            alone.save(format!("{to}/alone.png")),
            both.save(format!("{to}/both.png")),
        );
    }
    r.check(
        moved < 400,
        format!("the field changed at {moved} dots when the list came"),
    );
    r.ui().0.search.write("calc");
    r.run(300);
    let found = r.look().search.found();
    r.check(
        found.first().is_some_and(|f| f.contains("Calculator")),
        format!("the open list finds {found:?}"),
    );
    // Either key closes it, however it was opened, and the next time the list is folded again.
    press(r);
    r.check(!r.look().search.open, "a second press doesn't close the open list");
    r.run(400);
    press(r);
    r.run(200);
    r.check(
        r.look().search.open && !r.look().search.start && r.look().search.unfolded() == 0.0,
        "the list is still open the next time",
    );
    // By keyboard, step by step.
    r.ui().0.search.unfold();
    r.run(16);
    let part = r.look().search.unfolded();
    r.check(part > 0.0 && part < 1.0, format!("the list unfolds, but is at {part}"));
    r.run(300);
    press(r);
    r.check(!r.look().search.open, "a press doesn't close the list on its way");
    // Both fade out, and nothing is left afterwards.
    for start in [true, false] {
        r.run(400);
        press(r);
        if start {
            r.ui().0.search.unfold();
        }
        r.run(600);
        let strong = |i: &RgbaImage| i.pixels().map(|p| p.0[3] as u64).sum::<u64>();
        let before = strong(&r.shot(r.window(On::Start)));
        press(r);
        let (mut last, mut steps, since) = (before, 0, Instant::now());
        for _ in 0..40 {
            r.run(16);
            if !r.look().search.fading() {
                break;
            }
            let now = strong(&r.shot(r.window(On::Start)));
            r.check(
                now <= last + before / 50,
                format!("fading out it went from {last} to {now}"),
            );
            (last, steps) = (now, steps + 1);
        }
        r.check(
            // Reading back a picture this large takes the test longer than a frame, so it sees only a few.
            steps >= 1 && !r.look().search.fading() && last < before / 2,
            format!(
                "Start {start}: it fades from {before} to {last} in {steps} steps and {:?}",
                since.elapsed()
            ),
        );
    }
    // Opened again in the middle of it, it is all there.
    press(r);
    r.run(500);
    press(r);
    r.run(50);
    press(r);
    r.run(600);
    r.check(
        r.look().search.open && !r.look().search.fading(),
        "opened again while fading out",
    );
    r.ui().0.search.close();
    r.run(300);
}
/// The notification center closes itself after everything in it was cleared, and fades out.
fn center(r: &mut Rig) {
    r.reset();
    r.show(On::Center);
    {
        let (u, sh) = r.ui();
        u.notes.fill(sh, notes::sample());
    }
    r.run(500);
    // Its title lies on the wallpaper itself, which may be white.
    let all = r.shot(r.window(On::Center));
    let _ = all.save(r.out.join("center.png"));
    let (t, k) = (notes::Center::title(), r.look().notes.float.scale);
    let px = |v: f32| (v * k) as u32;
    let title = image::imageops::crop_imm(&all, px(t.left()), px(t.top()), px(t.width()), px(t.height())).to_image();
    let _ = title.save(r.out.join("center title.png"));
    let dark = title
        .pixels()
        .filter(|p| p.0[1] as u32 + 255 - (p.0[3] as u32) < 215)
        .count();
    println!("the title of the notification center over white: {dark} dark dots");
    r.check(
        dark > 400,
        format!("its title can't be read over white ({dark} dark dots)"),
    );
    let left = r.ui().0.notes.clear(false);
    r.run(800);
    r.check(
        left > 0 && r.look().notes.float.open,
        "clearing one notification closes the center",
    );
    r.ui().0.notes.clear(true);
    r.run(60);
    r.check(
        r.look().notes.float.open && r.look().notes.float.any_leaving(),
        "cleared notifications don't slide away",
    );
    r.run(1200);
    r.check(
        !r.look().notes.float.open && !r.look().notes.float.fading(),
        "the center stays open after everything was cleared",
    );
    r.show(On::Center);
    r.run(500);
    let strong = |i: &RgbaImage| i.pixels().map(|p| p.0[3] as u64).sum::<u64>();
    let before = strong(&r.shot(r.window(On::Center)));
    r.ui().0.notes.close();
    let mut last = before;
    let mut steps = 0;
    for _ in 0..40 {
        r.run(16);
        if !r.look().notes.float.fading() {
            break;
        }
        let now = strong(&r.shot(r.window(On::Center)));
        r.check(
            now <= last + before / 50,
            format!("fading out it went from {last} to {now}"),
        );
        (last, steps) = (now, steps + 1);
    }
    r.check(
        steps >= 4 && !r.look().notes.float.fading() && last < before / 2,
        format!("the notification center fades from {before} to {last} in {steps} steps"),
    );
    // All others go the same way.
    for on in [On::Menu, On::Control, On::Peek] {
        let fading = |r: &mut Rig| {
            let u = r.look();
            match on {
                On::Menu => u.popup.fading(),
                On::Control => u.control.fading(),
                _ => u.peek.float.fading(),
            }
        };
        r.reset();
        r.run(400);
        r.show(on);
        r.run(400);
        let open = match on {
            On::Menu => r.look().popup.owner.is_some(),
            On::Control => r.look().control.open,
            _ => r.look().peek.float.open,
        };
        r.check(
            open,
            format!("{on:?} is open before it fades, the dock is {:?}", r.look().dock.look()),
        );
        let before = strong(&r.shot(r.window(on)));
        *POINTER.lock().unwrap() = (-9000, -9000);
        let (u, sh) = r.ui();
        match on {
            On::Menu => u.popup.close(),
            On::Control => u.control.close(sh),
            // It goes by itself once the pointer has left.
            _ => {
                r.until(2.0, |m| m.ui.as_ref().unwrap().peek.float.fading());
            }
        }
        let (mut last, mut steps, mut sheet) = (before, 0, vec![r.shot(r.window(on))]);
        for _ in 0..40 {
            r.run(16);
            if !fading(r) {
                break;
            }
            let shot = r.shot(r.window(on));
            let now = strong(&shot);
            sheet.push(shot);
            r.check(
                now <= last + before / 50,
                format!("{on:?} fading out went from {last} to {now}"),
            );
            (last, steps) = (now, steps + 1);
        }
        save(&sheet, &r.out.join(format!("{on:?}-fades.png")));
        let still = !fading(r);
        r.check(
            steps >= 4 && still && last < before / 2,
            format!("{on:?} fades from {before} to {last} in {steps} steps"),
        );
        // Opened again in the middle of it, it is all there.
        r.show(on);
        r.run(400);
        let again = strong(&r.shot(r.window(on)));
        let whole = !fading(r);
        r.check(
            whole && again > before / 10 * 9,
            format!("{on:?} opened again: {again} of {before}"),
        );
    }
    r.reset();
    r.run(400);
    // Opened again in the middle of it, it is all there.
    r.show(On::Center);
    r.run(500);
    let again = strong(&r.shot(r.window(On::Center)));
    r.check(
        again > before * 9 / 10,
        format!("opened again it is at {again} of {before}"),
    );
    r.ui().0.notes.close();
    r.run(300);
}
/// Clicks on the clock open what the settings say, with either button.
fn the_clock(r: &mut Rig) {
    use config::ClockClick::*;
    let bar = r.look().bar.hwnd;
    let at = r
        .ui()
        .0
        .bar
        .things()
        .iter()
        .find(|t| t.0 == "clock")
        .map(|t| (t.1, t.2));
    let at = at.expect("the bar has a clock");
    for (left, right) in [(Notes, Calendar), (Calendar, Notes), (Nothing, Nothing)] {
        let n = &mut r.app.shared.cfg.notes;
        (n.clock_left, n.clock_right) = (left, right);
        r.run(60);
        for (button, opens) in [("left", left), ("right", right)] {
            // The second click closes it again.
            for again in [false, true] {
                if button == "left" {
                    r.click(bar, at);
                } else {
                    r.right_click(bar, at);
                }
                r.run(400);
                let (open, only) = (r.look().notes.float.open, r.look().notes.only_days());
                let want = opens != Nothing && !again;
                r.check(
                    open == want && (!open || only == (opens == Calendar)),
                    format!("a {button} click on the clock for {opens:?}, again {again}: open {open}, calendar {only}"),
                );
                if open && only {
                    let now = r.shot(r.window(On::Center));
                    save(&[now], &r.out.join("Calendar.png"));
                }
            }
        }
        // One takes the other's place.
        if left != right {
            r.click(bar, at);
            r.run(60);
            r.right_click(bar, at);
            r.run(400);
            let (open, only) = (r.look().notes.float.open, r.look().notes.only_days());
            r.check(
                open && only == (right == Calendar),
                "the other button changes what is open",
            );
            r.ui().0.notes.close();
            r.run(400);
        }
    }
    let n = &mut r.app.shared.cfg.notes;
    (n.clock_left, n.clock_right) = (Notes, Calendar);
    r.run(60);
}

/// The other windows are offered for the free half.
fn beside(r: &mut Rig) {
    use keys::Switch::*;
    use tile::Spot;
    r.reset();
    let at = Spot::Right.place((5, 30, 1915, 1020), 5);
    let middle = ((at.0 + at.2) / 2, (at.1 + at.3) / 2);
    let offer = |r: &mut Rig| {
        let (u, sh) = r.ui();
        u.switch.beside(sh, 900_001, Spot::Left, Some((Spot::Right, at)));
        r.run(700);
    };
    offer(r);
    let f = &r.look().switch.float;
    let (open, pane, h) = (f.open, f.on_screen(f.pane()), f.hwnd);
    let inside = pane.0 >= at.0 && pane.1 >= at.1 && pane.2 <= at.2 && pane.3 <= at.3;
    r.check(
        open && inside,
        format!("what goes beside: open {open}, {pane:?} in {at:?}"),
    );
    save(&[r.shot(h)], &r.out.join("Beside.png"));
    let (all, pick) = r.look().switch.list();
    r.check(
        all == [900_002, 900_003] && pick == 0,
        format!("offered beside it: {all:?}, at {pick}"),
    );
    let key = |r: &mut Rig, k| {
        let (u, sh) = r.ui();
        u.switch.key(sh, k)
    };
    key(r, Step(1));
    let to = key(r, Go);
    r.check(
        to == Some(Act::Beside(900_003, Spot::Right, middle)),
        format!("the second one goes beside it: {to:?}"),
    );
    offer(r);
    key(r, Cancel);
    r.run(60);
    let left = r.look().switch.on || r.look().switch.float.open;
    r.check(!left, "Esc leaves the offer open");
    // Alt + Tab is just as before afterwards.
    key(r, Step(1));
    let to = key(r, Go);
    r.check(
        to == Some(Act::Activate(900_002)),
        format!("Alt + Tab after that: {to:?}"),
    );
    r.app.shared.cfg.beside = false;
    offer(r);
    let on = r.look().switch.on;
    r.check(!on, "windows are offered although that is off");
    r.reset();
}
/// Alt + Tab.
fn switcher(r: &mut Rig) {
    use keys::Switch::*;
    r.reset();
    let key = |r: &mut Rig, k| {
        let (u, sh) = r.ui();
        u.switch.key(sh, k)
    };
    // A quick press goes to the window before, without anything to see.
    key(r, Step(1));
    let shown = r.look().switch.float.open;
    let to = key(r, Go);
    r.check(
        !shown && to == Some(Act::Activate(900_002)),
        format!("a quick Alt + Tab: {to:?}"),
    );
    // Held, it shows them all; it goes round at both ends.
    key(r, Step(1));
    r.run(400);
    let (all, at) = r.look().switch.list();
    r.check(
        r.look().switch.float.open && all == [900_001, 900_002, 900_003] && at == 1,
        format!("Alt + Tab shows {all:?}, at {at}"),
    );
    key(r, Step(1));
    key(r, Step(1));
    let (_, at) = r.look().switch.list();
    r.check(at == 0, format!("Alt + Tab doesn't go round: {at}"));
    let shut = key(r, Close);
    r.check(shut == Some(Act::Close(vec![900_001])), format!("Delete does {shut:?}"));
    // One of them closes meanwhile.
    let mut fewer = r.snap.clone();
    fewer.windows.retain(|w| w.hwnd != 900_001);
    r.send(Event::Snapshot(fewer));
    r.run(100);
    let (left, at) = r.look().switch.list();
    r.check(
        left == [900_002, 900_003] && at == 0,
        format!("after closing one: {left:?}, at {at}"),
    );
    key(r, Cancel);
    r.run(60);
    r.check(
        !r.look().switch.on && !r.look().switch.float.open,
        "Esc leaves Alt + Tab open",
    );
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(60);
    // Backwards, and one of each app.
    key(r, Step(-1));
    let to = key(r, Go);
    r.check(to == Some(Act::Activate(900_003)), format!("Alt + Shift + Tab: {to:?}"));
    r.app.shared.cfg.switch.look = SwitchLook::Icons;
    key(r, Step(1));
    let (all, _) = r.look().switch.list();
    r.check(all == [900_001, 900_003], format!("the apps: {all:?}"));
    key(r, Cancel);
    // A game or a video that fills the screen changes nothing.
    let mut game = r.snap.clone();
    (game.fullscreen, game.full) = (true, vec![game.screen]);
    r.send(Event::Snapshot(game));
    r.run(300);
    for look in [SwitchLook::Previews, SwitchLook::Icons] {
        r.app.shared.cfg.switch.look = look;
        key(r, Step(1));
        r.run(400);
        let open = r.look().switch.float.open;
        r.check(open && keys::switches(), format!("{look:?} over a game: open {open}"));
        let to = key(r, Go);
        r.check(
            matches!(to, Some(Act::Activate(_))),
            format!("out of a game with Alt + Tab: {to:?}"),
        );
        r.run(60);
    }
    r.app.shared.cfg.switch.enabled = false;
    r.run(60);
    r.check(!keys::switches(), "Alt + Tab is ours although it is off");
    r.reset();
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(300);
}

/// Pointing at an icon.
fn pointing(r: &mut Rig) {
    for (name, set) in [
        ("magnification", 0),
        ("magnified size", 1),
        ("names", 2),
        ("name size", 3),
    ] {
        r.reset();
        r.app.shared.cfg.dock.peek = false;
        let mut shots = vec![];
        for k in 0..3 {
            let c = &mut r.app.shared.cfg;
            match set {
                0 => c.dock.magnify = k % 2 == 1,
                1 => {
                    c.dock.magnify = true;
                    c.dock.magnified = [40.0, 90.0, 160.0][k];
                }
                2 => c.dock.labels = k % 2 == 1,
                _ => {
                    c.dock.labels = true;
                    c.text.size = [0.7, 1.1, 1.6][k];
                }
            }
            if set == 0 {
                c.dock.magnified = 80.0;
            }
            if set < 2 {
                c.dock.labels = false;
            }
            r.show(On::Dock);
            let at = r.look().dock.spots()[1].clone();
            *POINTER.lock().unwrap() = (at.1, at.2);
            r.run(500);
            shots.push(r.shot(r.window(On::Dock)));
            *POINTER.lock().unwrap() = (-9000, -9000);
        }
        let least = shots.windows(2).map(|w| differ(&w[0], &w[1])).min().unwrap();
        println!(
            "{} Dock: {name}: at least {least} dots differ",
            if least >= 25 { "ok  " } else { "BAD " }
        );
        r.check(least >= 25, format!("Dock: {name} makes no difference"));
        save(&shots, &r.out.join(format!("Dock-{}.png", name.replace(' ', "-"))));
    }
}

fn behaviour(r: &mut Rig) {
    // Shown, hidden, and what is copied off the screen for it meanwhile.
    r.reset();
    r.show(On::Dock);
    let live = |r: &Rig| {
        [Glass::Dock(0), Glass::Bar(0)].map(|g| !matches!(r.app.shared.worker.wanted(g), Live::Off | Live::Glance(_)))
    };
    r.check(
        live(r) == [true, false],
        format!("live glass in the dock only, got {:?}", live(r)),
    );
    let cases: [(&str, fn(&mut Config), [bool; 2]); 5] = [
        ("opaque dock", |c| c.dock.surface = Surface::Opaque, [false, false]),
        ("dock off", |c| c.dock.enabled = false, [false, false]),
        ("glass bar", |c| c.bar.surface = Surface::Liquid, [true, true]),
        (
            "bar off",
            |c| {
                c.bar.surface = Surface::Liquid;
                c.bar.enabled = false;
            },
            [true, false],
        ),
        ("back again", |_| {}, [true, false]),
    ];
    for (name, f, want) in cases {
        r.reset();
        f(&mut r.app.shared.cfg);
        r.run(150);
        r.check(
            live(r) == want,
            format!(
                "{name}: copies the screen for dock and bar: {:?}, not {want:?}",
                live(r)
            ),
        );
    }
    // Without glass the bar only glances at the wallpaper, and only if that makes a difference.
    let cases: [(&str, fn(&mut Config), bool); 4] = [
        ("light text", |c| c.bar.text = TextColor::Light, true),
        (
            "light text without the darker top",
            |c| (c.bar.text, c.bar.shade) = (TextColor::Light, 0.0),
            false,
        ),
        ("dark text", |c| c.bar.text = TextColor::Dark, false),
        ("no bar", |c| c.bar.enabled = false, false),
    ];
    for (name, f, want) in cases {
        r.reset();
        r.app.shared.cfg.bar.surface = Surface::Clear;
        f(&mut r.app.shared.cfg);
        r.run(150);
        let now = matches!(r.app.shared.worker.wanted(Glass::Bar(0)), Live::Glance(_));
        r.check(now == want, format!("{name}: glances at the wallpaper: {now}"));
    }
    // The darker top needs no pictures of the wallpaper; the bar looks now and then how bright that is.
    r.reset();
    (r.app.shared.cfg.bar.surface, r.app.shared.cfg.bar.text) = (Surface::Clear, TextColor::Light);
    let bar = r.look().bar.rect;
    for (v, dark) in [(250u8, true), (20, false), (250, true)] {
        r.send(Event::Live(
            Glass::Bar(0),
            Some(std::sync::Arc::new(vec![v; (bar.2 * bar.3 * 4) as usize])),
            bar,
        ));
        r.run(900);
        let of = |r: &Rig, g| r.app.shared.worker.wanted(g);
        let (top, own) = (of(r, Glass::Top(0)), of(r, Glass::Bar(0)));
        r.check(
            top == Live::Off && matches!(own, Live::Glance(_)),
            format!("{v}: for the darker top it gets {top:?}, and for the bar {own:?}"),
        );
        let shown = win::is_shown(r.look().bar.fade.window());
        r.check(shown == dark, format!("{v}: a darker top on the wallpaper: {shown}"));
    }
    // Back from an app that had the whole screen, it is right at once: there is nothing old or of another kind to show.
    let full = r.shot(r.look().bar.fade.window()).get_pixel(1, 1).0[3];
    let mut s = r.snap.clone();
    s.windows[0].frame = Some(s.screen);
    s.fullscreen = true;
    r.send(Event::Snapshot(s));
    r.run(900);
    r.send(Event::Snapshot(r.snap.clone()));
    let (mut seen, mut last, mut back) = (0, 0, 0);
    let (from, mut done) = (Instant::now(), 0);
    for _ in 0..200 {
        r.run(10);
        let fade = r.look().bar.fade.window();
        if win::is_shown(fade) {
            let p = r.shot(fade).get_pixel(1, 1).0;
            seen += 1;
            back += usize::from(p[..3].iter().any(|c| *c > 1) || p[3] + 1 < last);
            if p[3] > last {
                done = from.elapsed().as_millis();
            }
            last = p[3];
        }
    }
    println!("back from a full-screen app: the darker top is all there after {done} ms, at {last} of {full}");
    r.check(
        seen > 5 && back == 0 && full > 45 && last == full,
        format!("back from a full-screen app: {back} of {seen} pictures of the darker top are wrong, at last {last}"),
    );
    // Over any window, and any app that has the whole screen, the top is the same as on the wallpaper.
    for full in [false, true] {
        r.reset();
        (r.app.shared.cfg.bar.surface, r.app.shared.cfg.bar.text) = (Surface::Clear, TextColor::Light);
        r.app.shared.cfg.bar.hide = config::Hide::Covered;
        let mut s = r.snap.clone();
        s.windows[0].frame = Some((0, 0, 1920, 1080));
        s.fullscreen = full;
        r.send(Event::Snapshot(s));
        r.run(700);
        let ours = [r.window(On::Bar), r.window(On::Dock)];
        let empty = |r: &Rig| ours.map(|h| r.shot(h).pixels().all(|p| p.0[3] == 0));
        let before = empty(r);
        r.app.summon();
        if full {
            // What they looked like on the desktop is still in the windows, and would flash up.
            r.check(
                empty(r) == [true; 2],
                format!("the bar and the dock come out as they were: {before:?}, {:?}", empty(r)),
            );
            // Not before there is a picture of the app: a copy of the screen may still show the desktop.
            r.run(100);
            let away = |r: &Rig| (r.look().bar.look().0, r.look().dock.look().0);
            r.check(
                away(r) == (1.0, 1.0),
                format!("out before the app's picture is there: {:?}", away(r)),
            );
            let at = r.look().bar.strip();
            let px = std::sync::Arc::new(vec![250; (at.2 * at.3 * 4) as usize]);
            // One of the wallpaper that was still on its way is none.
            r.app.shared.worker.made(Glass::Top(0), Live::Wallpaper(at));
            r.send(Event::Live(Glass::Top(0), Some(px.clone()), at));
            r.run(50);
            r.check(
                away(r).0 == 1.0 && !win::is_shown(r.look().bar.fade.window()),
                format!("the wallpaper is behind the bar over an app: {:?}", away(r)),
            );
            let now = r.app.shared.worker.wanted(Glass::Top(0));
            r.app.shared.worker.made(Glass::Top(0), now);
            r.send(Event::Live(Glass::Top(0), Some(px), at));
            r.run(50);
            r.check(
                away(r).0 < 1.0,
                format!("still away with the picture there: {:?}", away(r)),
            );
        }
        r.run(700);
        let (at, bar) = (r.look().bar.strip(), r.look().bar.rect);
        // As far down as on the wallpaper over a game, so that nobody sees where it ends.
        let high = if full {
            (bar.3 as f32 * crate::fade::REACH) as i32
        } else {
            bar.3
        };
        r.check(
            at == (bar.0, bar.1, bar.2, high),
            format!("full {full}: the darker top is at {at:?}"),
        );
        for v in [250u8, 20] {
            for _ in 0..2 {
                let px = vec![v; (at.2 * at.3 * 4) as usize];
                r.send(Event::Live(Glass::Top(0), Some(std::sync::Arc::new(px)), at));
                r.run(900);
            }
            let top = r.app.shared.worker.wanted(Glass::Top(0));
            r.check(
                matches!(top, Live::Windows(..)),
                format!("full {full}, {v}: the top isn't a picture of the app: {top:?}"),
            );
            let fade = r.look().bar.fade.window();
            let shown = win::is_shown(fade);
            r.check(shown == (v == 250), format!("full {full}, {v}: a darker top: {shown}"));
            if shown {
                let (seen, app) = (r.look().bar.fade.shows(), r.app.shared.snap.windows[0].hwnd);
                r.check(
                    seen == [app],
                    format!("full {full}: in the darker top is {seen:?}, not only {app}"),
                );
                let p = r.shot(fade).get_pixel(1, 1).0;
                r.check(
                    p[..3].iter().all(|c| *c <= 1) && p[3] > 40,
                    format!("full {full}: the darker top is {p:?}"),
                );
            }
            let p = r.shot(r.window(On::Bar)).get_pixel(1, 1).0;
            r.check(
                p[3] == 0,
                format!("full {full}, {v}: the bar has a ground of its own: {p:?}"),
            );
        }
        if full {
            // Nor does it stay away for ever where no picture comes.
            r.app.shared.pinned = false;
            r.run(900);
            r.app.summon();
            r.run(700);
            let out = (r.look().bar.look().0, r.look().dock.look().0);
            r.check(
                out.0 < 0.5 && out.1 < 0.5,
                format!("no picture came, and it is still away: {out:?}"),
            );
            // All of the bar moves as one: every picture on the way is the last one, only further up.
            r.app.shared.pinned = false;
            r.run(900);
            r.app.summon();
            r.run(50);
            let at = r.look().bar.strip();
            let now = r.app.shared.worker.wanted(Glass::Top(0));
            r.app.shared.worker.made(Glass::Top(0), now);
            let px = vec![20; (at.2 * at.3 * 4) as usize];
            r.send(Event::Live(Glass::Top(0), Some(std::sync::Arc::new(px)), at));
            let mut way = vec![];
            for _ in 0..150 {
                r.run(1);
                way.push((r.look().bar.look().0, r.shot(ours[0])));
            }
            r.run(500);
            let last = r.shot(ours[0]);
            let (wide, high) = (last.width() / 2, last.height());
            let moved = |i: &RgbaImage, by: u32| {
                // The graphics card rounds a colour up here and down there, by a step nobody sees.
                let same = |x, y| {
                    let (a, b) = (i.get_pixel(x, y).0, last.get_pixel(x, y + by).0);
                    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
                };
                (0..high - by).all(|y| (0..wide).all(|x| same(x, y)))
            };
            let on_it = way.iter().filter(|w| w.0 > 0.0 && w.0 < 0.9).collect::<Vec<_>>();
            // Only about as far up as it is right then, or nearly nothing would be left to compare.
            let long = (r.app.shared.cfg.bar.height + 2.0) * high as f32 / r.app.shared.cfg.bar.height;
            let near = |hidden: f32| {
                let by = (hidden * long).round() as u32;
                by.saturating_sub(1)..(by + 2).min(high)
            };
            let torn = on_it.iter().filter(|w| !near(w.0).any(|by| moved(&w.1, by))).count();
            r.check(
                !on_it.is_empty() && torn == 0,
                format!("the text moves within the bar in {torn} of {} pictures", on_it.len()),
            );
        }
        r.app.shared.pinned = false;
        r.send(Event::Snapshot(r.snap.clone()));
        r.run(700);
    }
    // From an app that has the whole screen to a window over it, and once more: nothing old shows on the way out.
    r.reset();
    (r.app.shared.cfg.bar.surface, r.app.shared.cfg.bar.text) = (Surface::Clear, TextColor::Light);
    (r.app.shared.cfg.bar.hide, r.app.shared.cfg.dock.hide) = (config::Hide::Never, config::Hide::Never);
    let mut game = r.snap.clone();
    game.windows.truncate(2);
    (game.windows[0].frame, game.windows[0].z) = (Some((0, 0, 1920, 1080)), 0);
    (game.windows[1].frame, game.windows[1].z) = (None, 1);
    (game.foreground, game.fullscreen) = (game.windows[0].hwnd, true);
    let mut over = game.clone();
    (over.windows[0].z, over.windows[1].z) = (1, 0);
    over.windows[1].frame = Some((400, 300, 1300, 700));
    (over.foreground, over.fullscreen) = (over.windows[1].hwnd, false);
    // How far the bar is out of sight, a picture at a time, and whether it was on its way for some of them.
    let way = |r: &mut Rig| -> Vec<f32> {
        let v = (0..40).map(|_| {
            r.run(10);
            r.look().bar.look().0
        });
        let v = v.collect();
        r.run(500);
        v
    };
    let slides = |v: &[f32]| v.iter().filter(|h| (0.01..0.99).contains(*h)).count() > 3;
    for time in 0..2 {
        r.send(Event::Snapshot(game.clone()));
        // The app covers the darker top as it comes to the front. Back over it, that would be an old picture of the app.
        let (mut away, mut late) = (vec![], 0);
        for n in 0..12 {
            r.run(5);
            away.push(r.look().bar.look().0);
            late += usize::from(n > 1 && win::is_shown(r.look().bar.fade.window()));
        }
        r.check(late == 0, format!("switch {time}: the darker top is back {late} times"));
        away.extend(way(r));
        r.check(
            slides(&away) && r.look().bar.look().0 == 1.0 && r.look().dock.look().0 == 1.0,
            format!("switch {time}: they don't slide away: {away:?}"),
        );
        r.send(Event::Snapshot(over.clone()));
        let (mut early, mut old) = (0, 0);
        for _ in 0..15 {
            r.run(10);
            early += usize::from(r.look().bar.look().0 < 1.0 || r.look().dock.look().0 < 1.0);
            old += usize::from(win::is_shown(r.look().bar.fade.window()));
        }
        r.check(
            (early, old) == (0, 0),
            format!("switch {time}: out {early} times before the app's picture, {old} times with an old one"),
        );
        let at = r.look().bar.strip();
        let now = r.app.shared.worker.wanted(Glass::Top(0));
        r.check(
            matches!(&now, Live::Windows(_, w) if w.iter().any(|w| w.0 == over.windows[0].hwnd)),
            format!("switch {time}: the top is no picture of the app behind: {now:?}"),
        );
        r.app.shared.worker.made(Glass::Top(0), now);
        let px = vec![250; (at.2 * at.3 * 4) as usize];
        r.send(Event::Live(Glass::Top(0), Some(std::sync::Arc::new(px)), at));
        let back = way(r);
        r.check(
            slides(&back),
            format!("switch {time}: they don't slide back in: {back:?}"),
        );
        let out = (r.look().bar.look().0, r.look().dock.look().0);
        r.check(
            out == (0.0, 0.0) && win::is_shown(r.look().bar.fade.window()),
            format!("switch {time}: they don't come out: {out:?}"),
        );
    }
    // Switching again while they are on their way, they turn round where they are.
    r.send(Event::Snapshot(game.clone()));
    r.run(40);
    let at = r.look().bar.look().0;
    r.send(Event::Snapshot(over.clone()));
    let back = way(r);
    let most = back.iter().copied().fold(0.0, f32::max);
    r.check(
        (0.01..0.99).contains(&at) && most < 1.0 && r.look().bar.look().0 == 0.0,
        format!("switched at {at}, the way back starts over: {back:?}"),
    );
    // Out over the app already, they stay for the window one goes to.
    r.send(Event::Snapshot(game.clone()));
    r.run(900);
    r.app.summon();
    r.run(900);
    let out = r.look().bar.look().0;
    r.app.shared.parting = Some(Instant::now());
    r.send(Event::Snapshot(over.clone()));
    let v = way(r);
    r.check(
        out == 0.0 && v.iter().all(|h| *h == 0.0),
        format!("out over the app, and with the switch they come out once more: {v:?}"),
    );
    r.app.shared.pinned = false;
    r.reset();
    // A window that reaches into a bar that always stays changes nothing about it.
    r.reset();
    (r.app.shared.cfg.bar.surface, r.app.shared.cfg.bar.text) = (Surface::Clear, TextColor::Light);
    r.app.shared.cfg.bar.hide = config::Hide::Never;
    r.run(300);
    let before = r.look().bar.strip();
    let mut s = r.snap.clone();
    s.windows[0].frame = Some((300, 10, 1500, 800));
    r.send(Event::Snapshot(s));
    r.run(300);
    let (now, top) = (r.look().bar.strip(), r.app.shared.worker.wanted(Glass::Top(0)));
    r.check(
        now == before && !matches!(top, Live::Windows(..)),
        format!("a window in the bar: the darker top was at {before:?} and is at {now:?}, {top:?}"),
    );
    // A page that an app has laid over its window in a window of its own: the dock shows it, and stays.
    let mut s = r.snap.clone();
    s.windows[0].frame = Some((300, 150, 1500, 800));
    s.pieces = vec![win::Piece {
        hwnd: 900_078,
        z: 0,
        frame: (0, 130, 1920, 1060),
    }];
    r.send(Event::Snapshot(s));
    r.run(300);
    let dock = r.app.shared.worker.wanted(Glass::Dock(0));
    r.check(
        matches!(&dock, Live::Windows(_, w) if w.last().is_some_and(|w| w.0 == 900_078)),
        format!("a page over a window: behind the dock is {dock:?}"),
    );
    r.check(r.look().dock.look().0 == 0.0, "a page over a window hides the dock");
    // A game behind the window in front: the dark top is that of the game, and only of that.
    let mut s = r.snap.clone();
    let mut game = s.windows[0].clone();
    (game.hwnd, game.z, game.frame) = (900_077, 90, Some(s.screen));
    s.windows[0].frame = Some((300, 60, 1500, 800));
    s.windows.push(game);
    r.send(Event::Snapshot(s));
    r.run(300);
    let (at, bar) = (r.look().bar.strip(), r.look().bar.rect);
    let top = r.app.shared.worker.wanted(Glass::Top(0));
    r.check(
        at.3 == (bar.3 as f32 * crate::fade::REACH) as i32
            && matches!(&top, Live::Windows(_, w) if w.iter().map(|w| w.0).eq([900_077])),
        format!("a game behind a window: the darker top is at {at:?} and shows {top:?}"),
    );
    let px = vec![250; (at.2 * at.3 * 4) as usize];
    r.send(Event::Live(Glass::Top(0), Some(std::sync::Arc::new(px)), at));
    r.run(900);
    let shown = win::is_shown(r.look().bar.fade.window());
    r.check(
        shown && r.look().bar.look().0 == 0.0,
        format!("a game behind a window: a darker top: {shown}"),
    );
    // What is seen in it is the game too, and never the wallpaper.
    let seen = r.look().bar.fade.shows();
    r.check(
        seen == [900_077],
        format!("a game behind a window: in the darker top is {seen:?}"),
    );
    r.send(Event::Snapshot(r.snap.clone()));
    // A moving wallpaper that changes darkens the top by itself; its still picture comes late.
    r.reset();
    (r.app.shared.cfg.bar.surface, r.app.shared.cfg.bar.text) = (Surface::Clear, TextColor::Light);
    r.run(150);
    for (v, want) in [(250u8, 1.0), (20, 0.0), (250, 1.0)] {
        let (u, sh) = r.ui();
        let at = u.bar.rect;
        let before = u.bar.dimmed();
        u.bar.live(&u.gpu, sh, Some(&vec![v; (at.2 * at.3 * 4) as usize]), at);
        r.check(
            r.look().bar.dimmed() == before,
            format!("wallpaper of {v}: the top jumps"),
        );
        r.run(900);
        let now = r.look().bar.dimmed();
        r.check(
            now == want,
            format!("wallpaper of {v}: the top is {now} dark, not {want}"),
        );
        r.wallpaper();
        r.run(300);
        let now = r.look().bar.dimmed();
        r.check(
            now == want,
            format!("wallpaper of {v}: a late still picture makes it {now}"),
        );
    }
    r.reset();
    r.app.shared.cfg.dock.enabled = false;
    r.run(100);
    r.check(!r.look().dock.look().2, "Show the dock: still there when off");
    r.reset();
    r.run(100);
    r.check(r.look().dock.look().2, "Show the dock: doesn't come back");

    // A menu, the one beside it and new notifications all show the live screen, our own settings window included.
    for own in [false, true] {
        r.reset();
        if own {
            r.send(Event::OpenSettings);
        }
        r.run(250);
        let set = r.app.shared.settings;
        r.check((set != 0) == own, "the settings window is there or not");
        let f = if own {
            win::frame(set).unwrap()
        } else {
            (400, 250, 1100, 750)
        };
        let (x, y) = ((f.0 + f.2) / 2, (f.1 + f.3) / 2);
        let v = || vec![item("Open", Act::Settings), item("Quit", Act::Quit)];
        let (u, sh) = r.ui();
        u.popup.open(&u.gpu, sh, Owner::Dock, Anchor::Below(x - 100, y), v());
        u.popups.add(&u.gpu, sh, notes::sample());
        r.run(60);
        for g in [Glass::Popup, Glass::Notes] {
            let w = r.app.shared.worker.wanted(g);
            r.check(
                w != Live::Off,
                format!("{g:?} with settings open {own}: keeps an old picture"),
            );
            if g != Glass::Notes {
                r.check(
                    matches!(&w, Live::Windows(_, v) if v.iter().any(|p| p.0 == set) == own),
                    format!("{g:?} with settings open {own}: shows the wrong windows"),
                );
            }
        }
        let (u, _) = r.ui();
        u.settings = None;
        u.popup.close();
        u.popups.close();
        // They fade out over what is behind them.
        r.run(400);
        r.check(
            [Glass::Popup, Glass::Notes]
                .iter()
                .all(|g| r.app.shared.worker.wanted(*g) == Live::Off),
            "menus closed: still copies the screen",
        );
    }

    // A full-screen game: everything goes, nothing is copied, and the search only opens if it may.
    let mut game = r.snap.clone();
    game.fullscreen = true;
    r.send(Event::Snapshot(game));
    // Even while the bar and the dock are still on their way out.
    r.run(20);
    r.app.show_search();
    r.run(30);
    r.check(
        !r.look().search.open,
        "the search opens over an app that just took the whole screen",
    );
    r.run(500);
    r.check(
        !r.look().dock.look().2 && live(r) == [false, false],
        "a full-screen app: the dock is still at work",
    );
    for may in [false, true] {
        r.app.shared.cfg.search.fullscreen = may;
        r.run(30);
        r.app.show_search();
        r.run(100);
        r.check(
            r.look().search.open == may,
            format!("search over full-screen apps, allowed: {may}"),
        );
        r.ui().0.search.close();
        r.run(260);
        r.app.shared.cfg.notes.fullscreen = may;
        r.app.shared.cfg.notes.popups = true;
        r.run(30);
        let (u, sh) = r.ui();
        u.popups.add(&u.gpu, sh, notes::sample());
        r.run(100);
        r.check(
            (r.look().popups.showing() > 0) == may,
            format!("popups over full-screen apps, allowed: {may}"),
        );
        r.ui().0.popups.close();
        r.run(260);
    }
    admin_note(r);
    question(r);
    windows_key(r);
    let quiet = |r: &Rig| r.app.shared.quiet;
    r.check(quiet(r), "a full-screen app: do not disturb stays off");
    r.app.shared.cfg.notes.quiet = false;
    r.run(60);
    r.check(!quiet(r), "do not disturb goes on although it is switched off");
    r.app.shared.cfg.notes.quiet = true;
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(100);
    bar_clicks(r);
    r.check(!quiet(r), "do not disturb stays on without a full-screen app");
    // One on another monitor counts as well, and our own popups keep quiet with it.
    let mut other = r.snap.clone();
    other.full = vec![(1920, 0, 3840, 1080)];
    r.send(Event::Snapshot(other));
    r.run(100);
    for may in [true, false] {
        r.app.shared.cfg.notes.fullscreen = may;
        let (u, sh) = r.ui();
        u.popups.add(&u.gpu, sh, notes::sample());
        r.run(100);
        let showing = r.look().popups.showing();
        r.check(
            quiet(r) && (showing > 0) == may,
            format!("popups with a full-screen app on another monitor, allowed {may}: {showing}"),
        );
        r.ui().0.popups.close();
        r.run(260);
    }
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(300);
    // Win + N opens and closes ours.
    for open in [true, false] {
        r.send(Event::Center);
        r.run(400);
        r.check(r.look().notes.float.open == open, format!("Win + N: open {open}"));
    }
    the_clock(r);
    r.app.summon();
    r.check(
        !r.app.shared.pinned,
        "the Windows key does something though nothing is hidden",
    );

    // Hiding, and how fast.
    let mut over = r.snap.clone();
    over.windows[0].frame = Some((0, 0, 1920, 1080));
    for (hide, covered, want) in [
        (Hide::Never, true, false),
        (Hide::Covered, false, false),
        (Hide::Covered, true, true),
        (Hide::Always, false, true),
    ] {
        r.reset();
        r.app.shared.cfg.dock.hide = hide;
        r.send(Event::Snapshot(if covered { over.clone() } else { r.snap.clone() }));
        r.run(700);
        let h = r.look().dock.look().0;
        r.check(
            (h == 1.0) == want && (h == 0.0) != want,
            format!("dock, hide {hide:?}, covered {covered}: {h}"),
        );
        if want {
            *POINTER.lock().unwrap() = (960, 1079);
            r.run(700);
            let h = r.look().dock.look().0;
            r.check(
                h == 0.0,
                format!("dock, hide {hide:?}: the edge doesn't bring it back ({h})"),
            );
        }
    }
    r.reset();
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(100);
    let mut took = vec![];
    for speed in [0.5, 1.0, 2.0] {
        r.reset();
        r.run(500);
        r.app.shared.cfg.speed = speed;
        r.app.shared.cfg.dock.hide = Hide::Always;
        took.push(
            r.until(3.0, |m| m.ui.as_ref().unwrap().dock.look().0 == 1.0)
                .unwrap_or(9.0),
        );
    }
    println!("     hiding takes {took:.2?} s at 0.5x, 1x and 2x");
    r.check(
        took[0] > took[1] * 1.5 && took[1] > took[2] * 1.5,
        format!("dock hide speed: {took:?}"),
    );
    r.reset();
    r.run(400);
    r.app.shared.cfg.reduce_motion = true;
    r.app.shared.cfg.dock.hide = Hide::Always;
    let t = r
        .until(1.0, |m| m.ui.as_ref().unwrap().dock.look().0 == 1.0)
        .unwrap_or(9.0);
    r.check(t < 0.08, format!("reduce motion: the dock still slides ({t} s)"));
    for (hide, there) in [(Hide::Never, true), (Hide::Always, false)] {
        r.reset();
        r.app.shared.cfg.bar.hide = hide;
        r.app.shared.cfg.bar.surface = Surface::Opaque;
        r.run(700);
        let seen = r.shot(r.window(On::Bar)).pixels().filter(|p| p.0[3] > 0).count() > 1000;
        r.check(seen == there, format!("menu bar, hide {hide:?}: seen {seen}"));
    }

    // Bouncing.
    for (bounce, calm) in [(true, false), (false, false), (true, true)] {
        r.reset();
        r.app.shared.cfg.dock.bounce = bounce;
        r.app.shared.cfg.reduce_motion = calm;
        r.run(50);
        r.app.launch(PAD);
        let n = r.look().dock.hopping();
        r.check(
            (n == 1) == (bounce && !calm),
            format!("bounce {bounce}, reduce motion {calm}: {n} hop"),
        );
        r.run(20);
        r.ui().0.dock.bounce("gone");
    }

    // How long popups stay.
    for secs in [2.0, 4.0] {
        r.reset();
        r.app.shared.cfg.notes.seconds = secs;
        r.run(50);
        let (u, sh) = r.ui();
        u.popups.add(&u.gpu, sh, notes::sample());
        let t = r
            .until(secs + 3.0, |m| m.ui.as_ref().unwrap().popups.showing() == 0)
            .unwrap_or(99.0);
        println!("     popups set to {secs} s stay {t:.2} s");
        r.check((t - secs).abs() < 0.3, format!("popups set to {secs} s stay {t} s"));
    }
    r.reset();
    r.app.shared.cfg.notes.popups = false;
    r.run(50);
    let (u, sh) = r.ui();
    u.popups.add(&u.gpu, sh, notes::sample());
    r.check(r.look().popups.showing() == 0, "popups show although they are off");

    // How long until previews.
    for wait in [0.1, 0.4, 1.5] {
        r.reset();
        r.run(150);
        r.app.shared.cfg.dock.peek_delay = wait;
        r.run(50);
        let at = r.look().dock.spots()[0].clone();
        *POINTER.lock().unwrap() = (at.1, at.2);
        let t = r.until(4.0, |m| m.ui.as_ref().unwrap().peek.float.open).unwrap_or(99.0);
        println!("     previews set to {wait} s take {t:.2} s");
        r.check((t - wait).abs() < 0.12, format!("previews set to {wait} s take {t} s"));
    }
    r.reset();
    r.run(200);
    r.app.shared.cfg.dock.peek = false;
    let at = r.look().dock.spots()[0].clone();
    *POINTER.lock().unwrap() = (at.1, at.2);
    r.run(700);
    r.check(!r.look().peek.float.open, "previews show although they are off");
    // More windows than fit: it opens once and stays.
    r.reset();
    let mut many = r.snap.clone();
    many.windows = (0..30)
        .map(|i| Win {
            hwnd: 800_000 + i,
            title: format!("Window {i}"),
            app: EXPLORER.into(),
            name: "File Explorer".into(),
            z: i as usize,
            frame: Some((300, 200, 900, 700)),
        })
        .collect();
    for wide in [1366, 1600, 1920, 2560] {
        *DISPLAY.lock().unwrap() = Some((wide, 900, 1.0));
        many.screen = (0, 0, wide, 900);
        r.reset();
        r.send(Event::Snapshot(many.clone()));
        r.run(1100);
        let at = r.look().dock.spots()[0].clone();
        *POINTER.lock().unwrap() = (at.1, at.2);
        r.run(900);
        gpu::shots::ALL.lock().unwrap().clear();
        r.run(300);
        let still = gpu::shots::ALL.lock().unwrap().get(&r.window(On::Peek)).is_none();
        r.check(
            r.look().peek.float.open && still,
            format!("previews of 30 windows on a {wide} wide display keep opening anew"),
        );
    }
    *DISPLAY.lock().unwrap() = Some((1920, 1080, 1.0));
    r.reset();
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(1200);

    // Every control.
    let all: Vec<config::Control> = config::Control::ALL
        .into_iter()
        .chain([config::Control::App(Pin {
            id: CALC.into(),
            name: "Calculator".into(),
        })])
        .collect();
    for c in all {
        r.reset();
        r.app.shared.cfg.control.items = vec![c.clone()];
        r.show(On::Control);
        let seen = r.shot(r.window(On::Control)).pixels().filter(|p| p.0[3] > 0).count();
        let spot = r.look().control.spots().first().map(|s| s.1);
        let Some(at) = spot else {
            r.check(false, format!("{c:?} isn't in the Control Center"));
            continue;
        };
        r.check(seen > 500, format!("{c:?} isn't drawn"));
        print!("     {c:?}: ");
        let (u, sh) = r.ui();
        u.control.press(sh, at);
        let _ = u.control.release(sh, at);
        r.run(40);
        println!();
    }
    // Dimming goes to the brightness set, and back.
    for dim in [0u8, 30, 50] {
        r.reset();
        r.app.shared.cfg.control.dim = dim;
        r.app.shared.cfg.control.items = vec![config::Control::Brightness, config::Control::Dim];
        r.show(On::Control);
        r.send(Event::Controls(Box::new(crate::system::State {
            brightness: Some(0.8),
            ..Default::default()
        })));
        r.run(30);
        let at = r.look().control.spots()[1].1;
        let tap = |r: &mut Rig| {
            let (u, sh) = r.ui();
            u.control.press(sh, at);
            let _ = u.control.release(sh, at);
            r.look().control.known().brightness
        };
        let (a, b) = (tap(r), tap(r));
        r.check(
            a == Some(dim as f32 / 100.0) && b == Some(0.8),
            format!("dim to {dim}%: {a:?}, and back {b:?}"),
        );
    }

    every_display(r);
    start_menu(r);
    switcher(r);
    beside(r);
    center(r);

    // The search.
    r.reset();
    r.show(On::Search);
    let ask = |r: &mut Rig, t: &str| {
        r.ui().0.search.write(t);
        r.run(60);
        r.look().search.found()
    };
    for (t, want) in [
        ("calc", "Calculator"),
        ("2+2*3", "8"),
        ("bluetooth", "Bluetooth"),
        ("lock", "Lock Screen"),
        ("character map", "Character Map"),
        ("mac larp", "mac larp settings"),
    ] {
        let v = ask(r, t);
        r.check(v.iter().any(|x| x.contains(want)), format!("searching {t} finds {v:?}"));
    }
    // Apps on top, five at most, and one in the dock is found by any word of its name.
    let some = [
        "Claude",
        "ChatGPT",
        "Corestrap",
        "Click to Do",
        "CLIP STUDIO",
        "Google Chrome",
    ];
    let (apps, base) = (r.app.shared.apps.clone(), r.app.shared.cfg.pins.clone());
    r.app.shared.apps.extend(some.map(|n| win::App {
        id: n.into(),
        name: n.into(),
        target: String::new(),
    }));
    r.app.shared.cfg.pins = Some(vec![config::Pin {
        id: "Google Chrome".into(),
        name: "Google Chrome".into(),
    }]);
    let v = ask(r, "c");
    let first = v.iter().take_while(|x| x.starts_with("App: ")).count();
    r.check(
        first == 5
            && v[..5].iter().any(|x| x.contains("Google Chrome"))
            && !v[5..].iter().any(|x| x.starts_with("App: ")),
        format!("searching c finds {v:?}"),
    );
    println!("searching c finds {v:?}");
    r.run(400);
    let _ = r.shot(r.window(On::Search)).save(r.out.join("search c.png"));
    (r.app.shared.apps, r.app.shared.cfg.pins) = (apps, base);
    let v = ask(r, "");
    r.check(v.is_empty(), format!("searching nothing finds {v:?}"));
    for t in [
        "'\"<>|&%$",
        "((((((",
        "1/0",
        "9999999999^9999",
        "😀 émoji",
        &"long ".repeat(300),
    ] {
        let v = ask(r, t);
        r.check(v.len() <= 8, format!("{t}: {}", v.len()));
    }
    r.reset();
    r.run(50);
}

/// Uses everything on every page of the settings, starting from the defaults each time, and says what it changed.
fn settings_window(r: &mut Rig) {
    use egui::{Event as E, Modifiers, PointerButton, pos2, vec2};
    let size = vec2(1000.0, 2600.0);
    let flat = |c: &Config| {
        let mut out = std::collections::BTreeMap::new();
        walk("", &serde_json::to_value(c).unwrap(), &mut out);
        out
    };
    fn walk(at: &str, v: &serde_json::Value, out: &mut std::collections::BTreeMap<String, String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, v) in m {
                    walk(&if at.is_empty() { k.clone() } else { format!("{at}.{k}") }, v, out)
                }
            }
            v => {
                out.insert(at.into(), v.to_string());
            }
        }
    }
    let mut full = r.base.clone();
    (
        full.dock.magnify,
        full.dock.look,
        full.dock.hide,
        full.bar.hide,
        full.glass.tint,
        full.dock.surface,
        full.bar.surface,
    ) = (
        true,
        Look::MacTinted,
        Hide::Always,
        Hide::Always,
        true,
        Surface::Liquid,
        Surface::Tinted,
    );
    (full.monitors.bar_hide, full.monitors.dock_hide) = (Hide::Always, Hide::Always);
    (full.dock.paint.own, full.bar.paint.own, full.bar.logo) = (true, true, Some("a.png".into()));
    (full.dock.labels, full.bar.battery) = (true, true);
    full.accent = config::Accent::Manual;
    full.bar.text = config::TextColor::Light;
    full.bar.tray_look = config::TrayLook::Tint;
    let mut acrylic = full.clone();
    (acrylic.dock.surface, acrylic.bar.surface) = (Surface::Acrylic, Surface::Acrylic);
    let mut tinted = full.clone();
    (tinted.dock.surface, tinted.bar.surface) = (Surface::Tinted, Surface::Opaque);
    tinted.dock.look = Look::MonoTinted;
    let all = [
        ("defaults", r.base.clone()),
        ("all rows", full),
        ("acrylic", acrylic),
        ("tinted", tinted),
    ];
    let mut touched = std::collections::BTreeSet::new();
    r.reset();
    // The real window, taken out of the app so that nothing but this test draws it.
    r.send(Event::OpenSettings);
    r.run(500);
    let mut s = r.ui().0.settings.take().expect("the settings open");
    let sh = &mut r.app.shared;
    sh.snap.displays = vec![
        display("main", (0, 0, 1920, 1080), true, 1.0, 180.0),
        display("left", (-2880, 0, 0, 1800), false, 1.5, 60.0),
    ];
    let (mut time, mut bad, mut count, mut idle) = (0.0, vec![], 0, std::collections::BTreeSet::new());
    type Thing = (egui::Rect, egui::Id, egui::Sense, bool, String);
    let press = |pressed, pos| E::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let key = |key| E::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    for (which, cfg) in &all {
        for (page, title) in settings::Settings::pages().into_iter().enumerate() {
            sh.cfg = cfg.clone();
            s.turn(page);
            let mut frame = |s: &mut settings::Settings, sh: &mut Shared, e: Vec<E>| -> Vec<Thing> {
                time += 0.4;
                s.try_out(sh, size, time, e)
                    .into_iter()
                    .filter(|w| {
                        w.0.left() > 290.0
                            && w.0.top() > 60.0
                            && w.0.width() > 4.0
                            && w.0.height() > 4.0
                            && w.0.width() < 640.0
                    })
                    .collect()
            };
            for _ in 0..3 {
                frame(&mut s, sh, vec![]);
            }
            let there = frame(&mut s, sh, vec![]);
            println!("  -- {title} ({which}): {} things to use", there.len());
            let before = flat(cfg);
            // What there is to use, and what opened it.
            // Known by their places: which of the page's things, or which of what one of those opened.
            let mut todo: Vec<(egui::Rect, Option<egui::Rect>)> =
                there.iter().filter(|t| t.3).map(|t| (t.0, None)).collect();
            let place =
                |a: egui::Rect, b: egui::Rect| (a.min - b.min).length() < 1.5 && (a.size() - b.size()).length() < 1.5;
            let mut k = 0;
            while k < todo.len() {
                let (spot, opener) = todo[k];
                k += 1;
                sh.cfg = cfg.clone();
                for _ in 0..3 {
                    frame(&mut s, sh, vec![E::PointerGone]);
                }
                let click = |s: &mut settings::Settings,
                             sh: &mut Shared,
                             frame: &mut dyn FnMut(&mut settings::Settings, &mut Shared, Vec<E>) -> Vec<Thing>,
                             at| {
                    for e in [E::PointerMoved(at), press(true, at), press(false, at)] {
                        frame(s, sh, vec![e]);
                    }
                    frame(s, sh, vec![])
                };
                let mut now = frame(&mut s, sh, vec![]);
                // Editors that push the rest down are only open for what is in them.
                let open = now.len() != there.len();
                if let Some(o) = opener {
                    if !open {
                        let at = now.iter().find(|w| place(w.0, o)).unwrap().0.center();
                        now = click(&mut s, sh, &mut frame, at);
                    }
                } else if open {
                    bad.push(format!("{title}: something stays open"));
                }
                // What is in a color editor moves a little as its numbers change.
                let near = |w: &&Thing| {
                    (w.0.min.y - spot.min.y).abs() < 1.5
                        && (w.0.min.x - spot.min.x).abs() < 14.0
                        && (w.0.width() - spot.width()).abs() < 14.0
                };
                let Some((rect, _, sense, _, _)) = now
                    .iter()
                    .find(|w| place(w.0, spot))
                    .or_else(|| {
                        now.iter().filter(near).filter(|_| opener.is_some()).min_by(|a, b| {
                            (a.0.min.x - spot.min.x)
                                .abs()
                                .total_cmp(&(b.0.min.x - spot.min.x).abs())
                        })
                    })
                    .cloned()
                else {
                    bad.push(format!("{title} ({which}): {spot:?} is gone"));
                    continue;
                };
                let (wide, high) = (rect.width(), rect.height());
                let (is_slider, number) = (
                    sense.senses_drag() && (wide - 200.0).abs() < 1.0,
                    sense.senses_drag() && (wide - 58.0).abs() < 1.0,
                );
                let at = if is_slider {
                    pos2(rect.left() + wide * 0.3, rect.center().y)
                } else {
                    rect.center()
                };
                let mut kind = "";
                let mut results = vec![];
                let changes = |c: &Config| {
                    flat(c)
                        .into_iter()
                        .filter(|(k, v)| before.get(k) != Some(v))
                        .map(|(k, v)| {
                            format!(
                                "{k}: {} -> {}",
                                before
                                    .get(&k)
                                    .map_or("-".into(), |x| x.chars().take(40).collect::<String>()),
                                v.chars().take(60).collect::<String>()
                            )
                        })
                        .collect::<Vec<_>>()
                };
                if is_slider {
                    kind = "slider";
                    // Both ends, somewhere between, and the arrow keys.
                    for f in [0.0, 1.0, 0.3] {
                        click(&mut s, sh, &mut frame, pos2(rect.left() + wide * f, rect.center().y));
                        results.push(changes(&sh.cfg));
                    }
                    let was = sh.cfg.clone();
                    frame(&mut s, sh, vec![key(egui::Key::ArrowRight)]);
                    if sh.cfg == was {
                        bad.push(format!("{title}: the arrow keys don't move {:?}", results[2]));
                    }
                    if results[0] == results[1] || results[1] == results[2] {
                        bad.push(format!("{title}: a slider does nothing: {results:?}"));
                    }
                } else if number {
                    kind = "number";
                    for t in ["-99999", "99999", "3", "x"] {
                        click(&mut s, sh, &mut frame, at);
                        let was = sh.cfg.clone();
                        frame(&mut s, sh, vec![key(egui::Key::A)]);
                        frame(
                            &mut s,
                            sh,
                            vec![E::Key {
                                key: egui::Key::A,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: Modifiers::COMMAND,
                            }],
                        );
                        frame(&mut s, sh, vec![E::Text(t.into())]);
                        frame(&mut s, sh, vec![key(egui::Key::Enter)]);
                        frame(&mut s, sh, vec![]);
                        if t == "x" {
                            if sh.cfg != was {
                                bad.push(format!("{title}: typing a letter changes {:?}", changes(&sh.cfg)));
                            }
                        } else {
                            results.push(changes(&sh.cfg));
                        }
                    }
                    if results[0] == results[1] {
                        bad.push(format!("{title}: a number can't be typed: {results:?}"));
                    }
                } else {
                    let after = click(&mut s, sh, &mut frame, at);
                    let new: Vec<Thing> = after
                        .iter()
                        .filter(|w| !now.iter().any(|t| t.1 == w.1 || place(t.0, w.0)))
                        .cloned()
                        .collect();
                    // Without the frame around them.
                    let new: Vec<Thing> = new
                        .iter()
                        .filter(|w| {
                            !new.iter()
                                .any(|o| o.1 != w.1 && w.0.contains_rect(o.0) && w.0.area() > o.0.area())
                        })
                        .cloned()
                        .collect();
                    let same = sh.cfg == *cfg;
                    if same && !new.is_empty() && new.iter().all(|w| (w.0.height() - 34.0).abs() < 1.0) {
                        kind = "list";
                        let mut seen = std::collections::BTreeSet::new();
                        for i in 0..new.len() {
                            if i > 0 {
                                click(&mut s, sh, &mut frame, at);
                            }
                            click(&mut s, sh, &mut frame, new[i].0.center());
                            results.push(changes(&sh.cfg));
                            seen.insert(results[i].clone());
                        }
                        if seen.len() != new.len() {
                            bad.push(format!(
                                "{title}: {} choices lead to {} settings: {results:?}",
                                new.len(),
                                seen.len()
                            ));
                        }
                    } else if same && !new.is_empty() {
                        kind = "opens";
                        if opener.is_none() {
                            for w in &new {
                                todo.push((w.0, Some(rect)));
                            }
                        }
                    } else {
                        results.push(changes(&sh.cfg));
                    }
                    // Things to move: onto the third one of their kind.
                    if results.iter().all(Vec::is_empty)
                        && sense.senses_drag()
                        && let Some(o) = now
                            .iter()
                            .filter(|w| {
                                w.2.senses_drag()
                                    && !place(w.0, rect)
                                    && w.0.width() < 300.0
                                    && (w.0.width() - 200.0).abs() > 1.0
                            })
                            .nth(2)
                    {
                        kind = "moved";
                        let to = o.0.center();
                        for e in [
                            E::PointerMoved(at),
                            press(true, at),
                            E::PointerMoved(at + (to - at) * 0.5),
                            E::PointerMoved(to),
                            E::PointerMoved(to),
                            press(false, to),
                        ] {
                            frame(&mut s, sh, vec![e]);
                        }
                        results.push(changes(&sh.cfg));
                    }
                }
                count += 1;
                // What it says is what is there after a restart.
                if sh.cfg.clone().sane() != sh.cfg {
                    bad.push(format!("{title}: {:?} isn't kept as it is", changes(&sh.cfg)));
                }
                let text = serde_json::to_string(&sh.cfg).unwrap();
                if serde_json::from_str::<Config>(&text).unwrap().sane() != sh.cfg {
                    bad.push(format!("{title}: {:?} is another after saving", changes(&sh.cfg)));
                }
                let all: std::collections::BTreeSet<String> = results
                    .iter()
                    .flatten()
                    .map(|c| c.split(": ").next().unwrap().to_string())
                    .collect();
                if all.len() > 1 && !["General", "Replace Windows"].contains(&title) && !all.contains("glass.preset") {
                    bad.push(format!("{title} ({which}): one control changes {all:?}"));
                }
                if all.is_empty() && kind != "opens" {
                    idle.insert(format!("{title}: {wide:.0}x{high:.0} {kind}"));
                }
                touched.extend(all);
                println!(
                    "     {}{kind:<7}{:>4.0}x{:<4.0} {}",
                    if opener.is_some() { "  " } else { "" },
                    wide,
                    high,
                    results.iter().map(|r| r.join("; ")).collect::<Vec<_>>().join("  |  ")
                );
                // Closes what it opened once everything in it was used.
                if let Some(o) = opener
                    && todo.get(k).is_none_or(|n| n.1 != opener)
                {
                    sh.cfg = cfg.clone();
                    let now = frame(&mut s, sh, vec![]);
                    let at = now.iter().find(|w| place(w.0, o)).unwrap().0.center();
                    click(&mut s, sh, &mut frame, at);
                } else if opener.is_none() && kind == "opens" {
                    sh.cfg = cfg.clone();
                    let now = frame(&mut s, sh, vec![]);
                    if let Some(w) = now.iter().find(|w| place(w.0, rect)) {
                        let at = w.0.center();
                        click(&mut s, sh, &mut frame, at);
                    }
                }
            }
        }
    }
    // Everything the search lists is shown where it says.
    let names = settings::Settings::names();
    for (i, n) in names.iter().enumerate() {
        count += 1;
        if !all.iter().any(|(_, c)| {
            sh.cfg = c.clone();
            time += 0.1;
            s.finds(sh, i, size, time)
        }) {
            bad.push(format!("the search lists \"{n}\", which isn't on its page"));
        }
    }
    let missing: Vec<String> = flat(&all[1].1)
        .keys()
        .filter(|k| !touched.contains(*k))
        .cloned()
        .collect();
    println!("  settings no control changed: {missing:?}\n  controls that changed none: {idle:#?}");
    // Chosen on the menu bar itself, in a dialog of Windows, or where there are several presets, which has a test of its own; or what was said
    // already.
    let elsewhere = ["bar.tray_hidden", "bar.tray_order", "own.on", "shots.folder", "told"];
    // One good value for everybody. They are only in the file, for those who want to go that far.
    let fixed = [
        "control.dim_in",
        "control.dim_out",
        "dock.padding",
        "dock.peek_delay",
        "feel.menu",
        "glass.border",
        "glass.depth",
        "glass.dispersion",
        "glass.light_angle",
        "glass.refraction",
        "level.seconds",
        "notes.most",
        "tiling.brightness",
        "tiling.opacity",
    ];
    if missing.len() != elsewhere.len() + fixed.len()
        || !missing
            .iter()
            .all(|m| elsewhere.contains(&m.as_str()) || fixed.contains(&m.as_str()))
    {
        bad.push(format!("nothing changes {missing:?}"));
    }
    // Defaults next to someone's own settings.
    if let Some(p) = std::env::var_os("COMPARE") {
        let own = flat(
            &serde_json::from_str::<Config>(&std::fs::read_to_string(p).unwrap())
                .unwrap()
                .sane(),
        );
        for (k, v) in flat(&Config::default()) {
            if own.get(&k) != Some(&v) {
                println!(
                    "  DIFFERS {k}: default {v}, own {}",
                    own.get(&k)
                        .map_or("-".into(), |v| v.chars().take(90).collect::<String>())
                );
            }
        }
    }
    drop(s);
    r.checks += count;
    for b in bad {
        r.check(false, b);
    }
    r.reset();
    r.run(50);
}

const DISPLAYS: [(i32, i32, f64); 14] = [
    (1280, 720, 1.0),
    (1366, 768, 1.0),
    (1920, 1080, 1.25),
    (1920, 1080, 1.5),
    (2256, 1504, 1.5),
    (2560, 1440, 1.0),
    (2560, 1440, 1.5),
    (3440, 1440, 1.0),
    (2880, 1800, 1.25),
    (2880, 1800, 1.75),
    (2880, 1800, 2.0),
    (3840, 2160, 1.0),
    (3840, 2160, 2.0),
    (1080, 1920, 1.0),
];
/// The scale is changed in Windows while everything runs, and no window is told.
fn scales(r: &mut Rig) {
    let (w, h) = (2880, 1800);
    let mut first: Option<[f64; 6]> = None;
    for s in [1.0, 1.25, 1.5, 1.75, 2.0, 1.0] {
        *DISPLAY.lock().unwrap() = Some((w, h, s));
        let mut snap = r.snap.clone();
        snap.screen = (0, 0, w, h);
        r.send(Event::Snapshot(snap));
        r.run(400);
        if first.is_none() {
            r.send(Event::OpenSettings);
            r.run(400);
        }
        let mut sizes = [0.0; 6];
        sizes[0] = r.look().bar.look().2.3 as f64;
        sizes[1] = r.look().dock.window_rect().3 as f64;
        sizes[2] = r.look().settings.as_ref().unwrap().window.inner_size().width as f64;
        for (i, on) in [On::Menu, On::Control, On::Search].into_iter().enumerate() {
            r.show(on);
            let u = r.look();
            sizes[3 + i] = match on {
                On::Menu => u.popup.place().2,
                On::Control => u.control.place().2,
                _ => u.search.place().2,
            } as f64;
            let (u, sh) = r.ui();
            u.popup.close();
            u.control.close(sh);
            u.search.close();
        }
        let ctx = &r.look().settings.as_ref().unwrap().ctx;
        let drawn = ctx.pixels_per_point() as f64;
        r.check(
            (drawn - s).abs() < 0.01,
            format!("{s}: the settings are drawn at {drawn}"),
        );
        println!("  -- at {s}: {sizes:?}");
        let one = *first.get_or_insert(sizes);
        for (i, name) in ["bar", "dock", "settings", "menu", "Control Center", "search"]
            .iter()
            .enumerate()
        {
            r.check(
                (sizes[i] - one[i] * s).abs() < 4.0,
                format!("{s}: the {name} is {} px, not {}", sizes[i], one[i] * s),
            );
        }
    }
    *DISPLAY.lock().unwrap() = Some((1920, 1080, 1.0));
}
/// Everything at its smallest and largest on displays of all sorts stays on the display.
fn displays(r: &mut Rig, all: &[(i32, i32, f64)]) {
    for &(w, h, s) in all {
        for large in [false, true] {
            for crowd in [3, 40] {
                let name = format!(
                    "{w}x{h} at {:.0}%, {}, {crowd} apps",
                    s * 100.0,
                    if large { "largest" } else { "smallest" }
                );
                *DISPLAY.lock().unwrap() = Some((w, h, s));
                r.reset();
                let c = &mut r.app.shared.cfg;
                let k = |a, b| if large { b } else { a };
                (
                    c.dock.icon,
                    c.dock.magnified,
                    c.dock.magnify,
                    c.dock.spacing,
                    c.dock.padding,
                    c.dock.gap,
                    c.dock.radius,
                    c.previews,
                ) = (
                    k(24.0, 96.0),
                    k(24.0, 160.0),
                    true,
                    k(0.0, 30.0),
                    k(2.0, 30.0),
                    k(0.0, 40.0),
                    k(0.0, 60.0),
                    k(0.6, 1.6),
                );
                (c.bar.height, c.text.size, c.popups, c.notes.most, c.notes.calendar) =
                    (k(22.0, 48.0), k(0.7, 1.6), k(0.7, 1.6), k(1.0, 5.0) as u8, large);
                // Windows are in the way of it on a small display.
                c.dock.hide = Hide::Never;
                (c.dock.labels, c.dock.surface, c.control.items, c.notes.seconds) =
                    (true, Surface::Opaque, config::Control::ALL.into(), 30.0);
                c.pins = Some(
                    (0..crowd)
                        .map(|i| Pin {
                            id: format!("app{i}"),
                            name: format!("An app with quite a long name {i}"),
                        })
                        .collect(),
                );
                let mut snap = r.snap.clone();
                snap.screen = (0, 0, w, h);
                r.send(Event::Snapshot(snap));
                r.wallpaper();
                r.run(450);
                let (.., f) = r.look().dock.look();
                let win = r.look().dock.window_rect();
                r.check(
                    f.left() >= -1.0
                        && f.right() <= w as f32 + 1.0
                        && f.top() >= 0.0
                        && win.1 + win.3 <= h
                        && win.1 as f32 + f.bottom() <= h as f32 + 1.0,
                    format!("{name}: the dock is at {f:?} in {win:?}"),
                );
                // Magnified at both ends and in the middle.
                let v = r.look().dock.spots();
                for i in [0, v.len() / 2, v.len() - 1] {
                    *POINTER.lock().unwrap() = (v[i].1, v[i].2);
                    r.run(120);
                    let (.., f) = r.look().dock.look();
                    r.check(
                        f.left() >= -1.0 && f.right() <= w as f32 + 1.0,
                        format!("{name}: magnified at {i} the dock is at {f:?}"),
                    );
                    let shot = r.shot(r.window(On::Dock));
                    r.check(
                        (0..shot.width()).all(|x| shot.get_pixel(x, 0).0[3] == 0),
                        format!("{name}: magnified at {i} it is cut off at the top"),
                    );
                }
                *POINTER.lock().unwrap() = (-9000, -9000);
                for on in [
                    On::Menu,
                    On::Control,
                    On::Center,
                    On::Popups,
                    On::Search,
                    On::Start,
                    On::Switch,
                ] {
                    r.show(on);
                    let (u, on_screen) = (r.look(), |x: (i32, i32, i32, i32), m: f64| {
                        let m = (m * s) as i32 + 2;
                        x.0 >= -m && x.1 >= -m && x.0 + x.2 <= w + m && x.1 + x.3 <= h + m
                    });
                    let (rect, m) = match on {
                        On::Menu => (u.popup.place(), 26.0 * 1.6),
                        On::Control => (u.control.place(), 26.0 * 1.6),
                        On::Center => (u.notes.float.place(), 26.0 * 1.6),
                        On::Search | On::Start => (u.search.place(), 30.0 * 2.0),
                        On::Switch => (u.switch.float.place(), 26.0 * 1.6),
                        _ => (u.popups.float.place(), 26.0 * 1.6),
                    };
                    let low = u.popups.lowest();
                    let ok = if on == On::Popups {
                        rect.0 >= -60 && low <= h as f32 + 1.0
                    } else {
                        on_screen(rect, m)
                    };
                    r.check(
                        ok,
                        format!(
                            "{name}: {on:?} is at {rect:?}{}",
                            if on == On::Popups {
                                format!(", down to {low}")
                            } else {
                                String::new()
                            }
                        ),
                    );
                    let (u, sh) = r.ui();
                    u.popup.close();
                    u.control.close(sh);
                    u.notes.close();
                    u.popups.close();
                    u.search.close();
                    u.switch.close();
                }
            }
        }
    }
    *DISPLAY.lock().unwrap() = Some((1920, 1080, 1.0));
}

/// Our own notification says all of its text even where others mustn't, and a click on it opens the settings.
fn admin_note(r: &mut Rig) {
    let was = std::mem::replace(&mut r.app.shared.cfg.notes.text, false);
    let (u, sh) = r.ui();
    u.popups
        .add(&u.gpu, sh, vec![crate::admin::note(EXPLORER, "Registry Editor")]);
    r.run(600);
    let shot = r.shot(r.window(On::Popups));
    let _ = shot.save(r.out.join("admin note.png"));
    let (note, at) = {
        let p = &r.look().popups;
        (p.first(), p.middle())
    };
    r.check(
        note.is_some_and(|n| n.title == "Registry Editor runs as administrator" && n.body.contains("Click")),
        "the notification about administrator rights lacks its text",
    );
    let (u, sh) = r.ui();
    let act = at.and_then(|c| u.popups.click(sh, c));
    r.check(
        matches!(act, Some(Act::Settings)),
        "a click on the notification about administrator rights doesn't open the settings",
    );
    r.app.shared.cfg.notes.text = was;
    r.ui().0.popups.close();
    r.run(400);
}

/// Nothing shuts down before it was agreed to.
fn question(r: &mut Rig) {
    use crate::sure::What;
    for (what, name) in [(What::Shutdown, "shut down"), (What::Restart, "restart")] {
        for i in 0..2 {
            let (u, sh) = r.ui();
            u.sure.ask(&u.gpu, sh, what);
            r.run(500);
            let f = &r.look().sure.float;
            let (open, id) = (f.open, f.hwnd);
            let _ = r.shot(id).save(r.out.join(format!("question {name}.png")));
            let early = r.ui().0.sure.unanswered();
            r.check(
                early.is_none(),
                format!("it would {name} before there was time to answer"),
            );
            r.check(open, format!("the question before it would {name} doesn't show"));
            let u = r.ui().0;
            let beside = (u.sure.button(0).0, u.sure.button(0).1 - 60);
            let missed = u.sure.click(beside);
            r.check(missed.is_none(), format!("a click beside the buttons would {name}"));
            let u = r.ui().0;
            let at = u.sure.button(i);
            let did = u.sure.click(at);
            r.check(
                did == (i == 1).then_some(what),
                format!("button {i} of the question to {name}: {did:?}"),
            );
            r.run(400);
            let f = &r.look().sure.float;
            let there = f.open || f.fading();
            r.check(!there, format!("the question to {name} stays after an answer"));
        }
    }
}

/// The volume and the microphone in the menu bar: left switches it off and on again, right opens its page.
fn bar_clicks(r: &mut Rig) {
    r.reset();
    r.send(Event::Snapshot(r.snap.clone()));
    (r.app.shared.cfg.bar.volume, r.app.shared.cfg.bar.mic) = (true, true);
    r.run(400);
    let bar = r.window(On::Bar);
    for (name, page) in [("volume", Page::Sound), ("mic", Page::Mic)] {
        let at = |r: &Rig| {
            let v = r.look().bar.things();
            v.into_iter().find(|t| t.0 == name).map(|t| (t.1, t.2))
        };
        let Some(c) = at(r) else {
            r.check(false, format!("no {name} in the menu bar"));
            continue;
        };
        let sound = |r: &Rig| {
            let sh = &r.app.shared;
            let b = &r.look().bar;
            if name == "mic" {
                b.muted(sh)
            } else {
                b.volume(sh).map(|v| v.1)
            }
        };
        for want in [true, false] {
            r.click(bar, c);
            r.check(
                sound(r) == Some(want) && !r.look().control.open,
                format!("a click on the {name}: muted {:?}, not {want}", sound(r)),
            );
        }
        r.right_click(bar, c);
        r.run(300);
        let now = (r.look().control.open, r.look().control.page);
        r.check(
            now == (true, Some(page)),
            format!("a right click on the {name} leads to {now:?}"),
        );
        r.right_click(bar, c);
        r.run(400);
        r.check(
            !r.look().control.open,
            format!("a second right click on the {name} closes its page"),
        );
        r.check(sound(r) == Some(false), format!("a right click mutes the {name}"));
    }
    r.reset();
}
