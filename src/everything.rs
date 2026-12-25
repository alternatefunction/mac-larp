//! The full test: the whole app, its windows beside the screen and nothing of this PC touched.
//! `tools/full-test.sh`
use super::*;
use crate::config::*;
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
                system: system::start(el.create_proxy()),
                links: links::start(el.create_proxy()),
                wallpaper: None,
                tray: vec![],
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
            taps: Default::default(),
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
        let (u, sh) = self.ui();
        u.popup.close();
        u.side.close();
        u.control.close(sh);
        u.notes.close();
        u.popups.close();
        u.peek.close();
        u.search.close();
        u.switch.close();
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
                On::Control => u.control.toggle(&u.gpu, sh, 1900, 40, None),
                On::Center => u.notes.toggle(&u.gpu, sh),
                On::Search => {
                    u.search.toggle(&u.gpu, sh, false);
                    u.search.write("no");
                }
                On::Start => u.search.toggle(&u.gpu, sh, true),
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
#[test]
#[ignore]
fn times_and_triggers() {
    part("triggers", behaviour);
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
            r.names(Some(i)) == ["logo", "clock", "control"] || {
                let mut v = r.names(Some(i));
                v.sort();
                v == ["clock", "control", "logo"]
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
    // Minimizing or closing it changes nothing until something else is in front, and its own menus come back at once.
    for (i, d) in all.iter().enumerate() {
        let bar = |r: &Rig, k: usize| {
            let u = r.look();
            k.checked_sub(1).map_or(&u.bar, |k| &u.extras[k].bar).titles()
        };
        let on = |r: &Rig| (0..4).map(|k| bar(r, k)).collect::<Vec<_>>();
        r.plug(&all, d.rect);
        let s = r.app.shared.snap.clone();
        let h = s.foreground;
        r.send(Event::Menus(h, (vec![("Sprites".into(), None)], false)));
        r.run(60);
        let before = on(r);
        r.check(
            before[i].contains(&"Sprites".into()),
            format!("{}: its own menus are {:?}", d.name, before[i]),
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
        other.foreground = s.windows.iter().find(|w| w.hwnd != h).unwrap().hwnd;
        r.send(Event::Snapshot(other));
        r.run(60);
        r.check(
            !bar(r, i).contains(&"Sprites".into()),
            format!("{}: another app shows {:?}", d.name, bar(r, i)),
        );
        r.send(Event::Snapshot(s.clone()));
        r.run(60);
        r.check(
            on(r) == before,
            format!("{}: going back shows {:?}, not {before:?}", d.name, on(r)),
        );
        // Everything on the main monitor minimized: its bar has the desktop's name and menus, the others keep theirs.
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
            now[0].first().is_some_and(|n| n == "Desktop") && now[0].len() > 3,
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
    r.run(200);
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
    r.vary(Bar, "network", none, set!(bar.network = [false, true]));
    r.vary(Bar, "microphone", none, set!(bar.mic = [false, true]));
    r.vary(Bar, "volume", none, set!(bar.volume = [false, true]));
    r.vary(Bar, "battery", none, set!(bar.battery = [false, true]));
    r.vary(Bar, "app menus", none, set!(bar.menus = [false, true]));
    r.vary(Bar, "control center icon", none, set!(control.enabled = [false, true]));
    r.vary(Bar, "text size", none, set!(text.bar = [0.7, 1.0, 1.6]));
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

fn looks_panels(r: &mut Rig) {
    use On::*;
    for on in [Menu, Control, Popups, Center, Search, Peek] {
        r.vary(
            on,
            "surface",
            none,
            set!(dock.surface = [Surface::Liquid, Surface::Tinted, Surface::Acrylic, Surface::Opaque]),
        );
        r.vary(on, "theme", none, set!(theme = [Theme::Light, Theme::Dark]));
    }
    r.vary(Menu, "text size", none, set!(text.menus = [0.7, 1.0, 2.0]));
    r.vary(Control, "size", none, set!(control.size = [0.7, 1.0, 1.6]));
    r.vary(
        Control,
        "edge lighting",
        |c| c.glass.apply_preset(Preset::Regular),
        set!(control.edge = [false, true]),
    );
    r.vary(Popups, "size", none, set!(notes.size = [0.7, 1.0, 1.6]));
    r.vary(Popups, "at once", none, set!(notes.most = [1, 3, 5]));
    r.vary(Popups, "what they say", none, set!(notes.text = [false, true]));
    r.vary(Center, "calendar", none, set!(notes.calendar = [false, true]));
    r.vary(Search, "text size", none, set!(text.menus = [0.9, 1.3, 2.0]));
    r.vary(Search, "web", none, set!(search.web = [false, true]));
    r.vary(Start, "text size", none, set!(text.menus = [0.9, 1.3]));
    r.vary(Start, "theme", none, set!(theme = [Theme::Light, Theme::Dark]));
    r.vary(
        Switch,
        "look",
        none,
        set!(switch.look = [SwitchLook::Previews, SwitchLook::Icons]),
    );
    r.vary(Switch, "size", none, set!(switch.size = [0.6, 1.0, 1.6]));
    r.vary(Switch, "theme", none, set!(theme = [Theme::Light, Theme::Dark]));
    r.vary(Peek, "size", none, set!(dock.peek_size = [0.6, 1.0, 1.8]));
}

/// The Windows key's menu, by keyboard and mouse.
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
    let press = |r: &mut Rig, start| {
        let (u, sh) = r.ui();
        u.search.toggle(&u.gpu, sh, start);
    };
    press(r, true);
    r.check(!r.look().search.open, "a second press doesn't close Start");
    r.run(300);
    // The same key again and again, however quickly.
    for open in [true, false, true, false] {
        r.ui().0.search.elsewhere();
        press(r, false);
        r.run(50);
        r.check(
            r.look().search.open == open,
            format!("quick presses: the search isn't {open}"),
        );
    }
    r.run(300);
    // Over an open search only the list comes, and the field with its text stays where it is.
    press(r, false);
    r.run(1000);
    let place = r.look().search.place();
    let alone = r.shot(r.window(On::Search));
    let field = |i: &RgbaImage| image::imageops::crop_imm(i, 0, 0, i.width(), i.height() / 8).to_image();
    press(r, true);
    r.run(16);
    let part = r.look().search.unfolded();
    r.check(part > 0.0 && part < 1.0, format!("the list unfolds, but is at {part}"));
    r.run(700);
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
    press(r, false);
    r.run(500);
    let found = r.look().search.found();
    r.check(
        r.look().search.open && !r.look().search.start && r.look().search.unfolded() == 0.0,
        "Start didn't turn into the search",
    );
    r.check(
        found.first().is_some_and(|f| f.contains("Calculator")),
        format!("what was typed is lost: {found:?}"),
    );
    press(r, true);
    r.run(300);
    press(r, true);
    r.check(
        !r.look().search.open,
        "the second press doesn't close Start over the search",
    );
    // Both fade out, and nothing is left afterwards.
    for start in [true, false] {
        r.run(400);
        press(r, start);
        r.run(600);
        let strong = |i: &RgbaImage| i.pixels().map(|p| p.0[3] as u64).sum::<u64>();
        let before = strong(&r.shot(r.window(On::Start)));
        press(r, start);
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
    press(r, true);
    r.run(500);
    press(r, true);
    r.run(50);
    press(r, true);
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
                    c.text.labels = [0.7, 1.2, 2.0][k];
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
    let live = |r: &Rig| [Glass::Dock(0), Glass::Bar(0)].map(|g| r.app.shared.worker.wanted(g) != Live::Off);
    r.check(
        live(r) == [true, false],
        format!("live glass in the dock only, got {:?}", live(r)),
    );
    let cases: [(&str, fn(&mut Config), [bool; 2]); 6] = [
        (
            "wallpaper backdrop",
            |c| c.glass.backdrop = Backdrop::Wallpaper,
            [false, false],
        ),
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
        u.side
            .open(&u.gpu, sh, Owner::Side(0), Anchor::Beside(x - 100, x, y), v());
        u.popups.add(&u.gpu, sh, notes::sample());
        r.run(60);
        for g in [Glass::Popup, Glass::Side, Glass::Notes] {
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
        u.side.close();
        u.popups.close();
        r.run(60);
        r.check(
            [Glass::Popup, Glass::Side, Glass::Notes]
                .iter()
                .all(|g| r.app.shared.worker.wanted(*g) == Live::Off),
            "menus closed: still copies the screen",
        );
    }

    // A full-screen game: everything goes, nothing is copied, and the search only opens if it may.
    let mut game = r.snap.clone();
    game.fullscreen = true;
    r.send(Event::Snapshot(game));
    r.run(150);
    r.check(
        !r.look().dock.look().2 && live(r) == [false, false],
        "a full-screen app: the dock is still at work",
    );
    for may in [false, true] {
        r.app.shared.cfg.search.fullscreen = may;
        r.run(30);
        r.app.show_search(false);
        r.run(100);
        r.check(
            r.look().search.open == may,
            format!("search over full-screen apps, allowed: {may}"),
        );
        r.ui().0.search.close();
        r.app.show_search(true);
        r.run(60);
        r.check(
            r.look().search.open,
            "the Start menu doesn't open over a full-screen app",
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
    r.send(Event::Snapshot(r.snap.clone()));
    r.run(100);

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
        r.app.shared.cfg.dock.hide_speed = speed;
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
        r.send(Event::Controls(crate::system::State {
            brightness: Some(0.8),
            ..Default::default()
        }));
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

    start_menu(r);
    switcher(r);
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
    full.dock.labels = true;
    full.bar.tray_look = config::TrayLook::Tint;
    let mut acrylic = full.clone();
    (acrylic.dock.surface, acrylic.bar.surface) = (Surface::Acrylic, Surface::Acrylic);
    let mut tinted = full.clone();
    (tinted.dock.surface, tinted.bar.surface) = (Surface::Tinted, Surface::Opaque);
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
                if all.len() > 1 && title != "General" && !all.contains("glass.preset") {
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
    // Those two are chosen on the menu bar itself.
    if missing != ["bar.tray_hidden", "bar.tray_order"] {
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

const DISPLAYS: [(i32, i32, f64); 12] = [
    (1280, 720, 1.0),
    (1366, 768, 1.0),
    (1920, 1080, 1.25),
    (1920, 1080, 1.5),
    (2256, 1504, 1.5),
    (2560, 1440, 1.0),
    (2560, 1440, 1.5),
    (3440, 1440, 1.0),
    (2880, 1800, 2.0),
    (3840, 2160, 1.0),
    (3840, 2160, 2.0),
    (1080, 1920, 1.0),
];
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
                    c.dock.peek_size,
                ) = (
                    k(24.0, 96.0),
                    k(24.0, 160.0),
                    true,
                    k(0.0, 30.0),
                    k(2.0, 30.0),
                    k(0.0, 40.0),
                    k(0.0, 60.0),
                    k(0.6, 1.8),
                );
                (
                    c.bar.height,
                    c.text.bar,
                    c.text.menus,
                    c.text.labels,
                    c.control.size,
                    c.notes.size,
                    c.notes.most,
                    c.notes.calendar,
                ) = (
                    k(22.0, 48.0),
                    k(0.7, 1.6),
                    k(0.7, 2.0),
                    k(0.7, 2.0),
                    k(0.7, 1.6),
                    k(0.7, 1.6),
                    k(1.0, 5.0) as u8,
                    large,
                );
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
