// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! mac larp: a macOS-style menu bar, dock and search for Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod accent;
mod admin;
mod asks;
mod banners;
mod bar;
mod beat;
mod bright;
mod clear;
mod clips;
mod clock;
mod config;
mod control;
mod dock;
mod emoji;
#[cfg(all(test, feature = "offscreen"))]
mod everything;
mod fade;
mod fill;
mod float;
mod glyph;
mod going;
mod gpu;
mod guard;
mod icons;
mod index;
mod keys;
mod lead;
mod level;
mod links;
mod live;
mod login;
mod mac;
mod menu;
mod mission;
mod nearby;
mod notes;
mod own;
mod peek;
mod picker;
mod places;
mod popups;
mod power;
mod run;
mod screens;
mod search;
mod settings;
mod shot;
mod skin;
mod stage;
mod start;
mod sure;
mod switch;
mod system;
mod tile;
mod toast;
mod tray;
mod update;
mod win;
mod worker;
mod zoom;

use bar::Press;
use config::{Config, Pin};
use control::Show;
use dock::{Click, Dock, Item, Shared};
use links::Kind;
use menu::{Act, Anchor, Entry, Owner, Popup, item};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};
use worker::{Event, Worker};

struct Ui {
    going: going::Going,
    gpu: gpu::Gpu,
    dock: Dock,
    bar: bar::Bar,
    popup: Popup,
    /// The menus beside it, each beside the one before; made when they are first needed.
    sides: Vec<Popup>,
    control: control::Panel,
    search: search::Search,
    peek: peek::Peek,
    switch: switch::Switcher,
    mission: mission::Overview,
    places: places::Places,
    picker: picker::Picker,
    notes: notes::Center,
    popups: popups::Popups,
    level: level::Popup,
    sure: sure::Sure,
    tile: tile::Preview,
    shots: shot::Shots,
    settings: Option<settings::Settings>,
    extras: Vec<screens::Extra>,
}
impl Ui {
    /// The open menu and all that are open beside it: which ones that are goes by where the pointer is.
    fn menus(&mut self, el: &ActiveEventLoop, sh: &Shared, dt: f32, c: (i32, i32)) -> bool {
        let Self { gpu, popup, sides, .. } = self;
        // Of two that lie over each other it is on the one further in.
        let on = match sides.iter().rposition(|s| s.owner.is_some() && s.inside(c)) {
            Some(i) => Some(i + 1),
            None => (popup.owner.is_some() && popup.inside(c)).then_some(0),
        };
        let mut busy = popup.tick(gpu, sh, dt, c, on.is_some_and(|i| i > 0));
        for (i, s) in sides.iter_mut().enumerate() {
            busy |= s.tick(gpu, sh, dt, c, on != Some(i + 1));
        }
        for i in 0.. {
            let above = if i == 0 { &mut *popup } else { &mut sides[i - 1] };
            let what = above.owner.is_some().then(|| above.beside());
            match what {
                Some(Some(Some((row, at, entries)))) => {
                    above.set_mark(Some(row));
                    if sides.len() == i {
                        let (w, h) = chrome(el, "mac larp Submenu", false);
                        sides.push(Popup::new(gpu, w, h));
                    }
                    sides[i].open(gpu, sh, Owner::Side(i), at, entries);
                    sides[i + 1..].iter_mut().for_each(Popup::close);
                    return true;
                }
                Some(None) if above.mark().is_some() => {}
                _ => {
                    above.set_mark(None);
                    sides[i..].iter_mut().for_each(Popup::close);
                    return busy;
                }
            }
        }
        busy
    }
    /// Panels that have been closed for this long give back the memory for their pictures.
    fn rest(&mut self, after: Duration) {
        for p in std::iter::once(&mut self.popup).chain(&mut self.sides) {
            p.rest(&self.gpu, after);
        }
        self.control.rest(&self.gpu, after);
        self.search.rest(&self.gpu, after);
        self.mission.rest(&self.gpu, after);
        self.shots.rest(&self.gpu, after);
        for f in [
            &mut self.peek.float,
            &mut self.switch.float,
            &mut self.notes.float,
            &mut self.popups.float,
            &mut self.level.float,
            &mut self.tile.float,
            &mut self.sure.float,
            &mut self.places.float,
            &mut self.picker.float,
        ] {
            f.rest(&self.gpu, after);
        }
    }
    /// Keeps the menu bar and the dock above a full-screen app that wants to be on top as well.
    fn stay_above(&self) {
        for h in [self.bar.hwnd, self.dock.hwnd]
            .into_iter()
            .chain(self.extras.iter().flat_map(|e| [e.bar.hwnd, e.dock.hwnd]))
        {
            win::stay_on_top(h);
        }
        self.shots.stay_above();
        for b in std::iter::once(&self.bar).chain(self.extras.iter().map(|e| &e.bar)) {
            b.fade.follow();
        }
    }
}

struct Main {
    /// Where the keyboard is, and whether the bar and the dock only came out for it.
    lead: Option<(lead::Lead, bool)>,
    /// When to ask for a new version again.
    ask_at: Instant,
    /// What keeps the sides free of maximized windows.
    sides: fill::Sides,
    /// The menu bar has asked to hear what is playing.
    follows: bool,
    /// The app in front, as the player was last told.
    front: String,
    shared: Shared,
    ui: Option<Ui>,
    applied: Config,
    unsaved: Option<Instant>,
    clock: clock::Clock,
    /// What auto-hide was set to before we hid the taskbar.
    taskbar: Option<bool>,
    /// Explorer's taskbar, to notice a new one.
    shell: isize,
    started: Instant,
    /// When the hidden taskbar was last checked.
    checked: Instant,
    open_settings: bool,
    /// Which of the other monitors the open menu or panel belongs to; None is the main one.
    at: Option<usize>,
    /// What is drawn for one of them right now.
    inside: Option<(usize, Option<win::Spot>)>,
    /// The monitors or their settings may have changed.
    sort: bool,
    walls: Vec<(worker::Area, Arc<image::RgbaImage>)>,
    /// The monitor each window was last seen on.
    homes: std::collections::HashMap<isize, worker::Area>,
    /// Of the Windows key.
    taps: keys::Taps,
    /// When the screenshot toolbar opens: once the panel it was asked for from is gone.
    shot_at: Option<Instant>,
}

fn handle(w: &Window) -> isize {
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

fn chrome(el: &ActiveEventLoop, title: &str, drop: bool) -> (Arc<Window>, isize) {
    let a = Window::default_attributes()
        .with_title(title)
        .with_visible(false)
        .with_decorations(false)
        .with_resizable(false)
        .with_inner_size(PhysicalSize::new(64, 64))
        .with_no_redirection_bitmap(true)
        .with_skip_taskbar(true)
        .with_undecorated_shadow(false)
        .with_drag_and_drop(drop && !win::is_admin())
        .with_corner_preference(CornerPreference::DoNotRound);
    let w = Arc::new(el.create_window(a).expect("window"));
    let h = handle(&w);
    win::set_chrome(h, false);
    (w, h)
}

/// Files dropped onto a dock also arrive while we have administrator rights.
fn drops(h: isize, proxy: &winit::event_loop::EventLoopProxy<Event>) {
    if win::is_admin() {
        let proxy = proxy.clone();
        win::take_drops(h, move |p| {
            let _ = proxy.send_event(Event::Dropped(p));
        });
    }
}

impl Main {
    /// From here to `leave`, one of the other monitors is treated as the main one: its bar and dock change places with those.
    fn enter(&mut self, i: Option<usize>) {
        let (Some(u), None, Some(i)) = (&mut self.ui, self.inside, i) else {
            return;
        };
        let Some(e) = u.extras.get_mut(i) else { return };
        std::mem::swap(&mut u.bar, &mut e.bar);
        std::mem::swap(&mut u.dock, &mut e.dock);
        e.swap(&mut self.shared);
        self.inside = Some((i, win::here(Some(e.display.spot()))));
    }
    fn leave(&mut self) {
        let (Some((i, before)), Some(u)) = (self.inside.take(), &mut self.ui) else {
            return;
        };
        let e = &mut u.extras[i];
        e.swap(&mut self.shared);
        std::mem::swap(&mut u.bar, &mut e.bar);
        std::mem::swap(&mut u.dock, &mut e.dock);
        win::here(before);
    }
    /// Closes whatever is open; the click that follows may be on another monitor.
    fn close_all(&mut self) {
        let Some(u) = &mut self.ui else { return };
        u.popup.close();
        u.control.close(&self.shared);
        u.notes.close();
        u.peek.close();
        u.mission.close();
        u.popup.closed = None;
        u.control.elsewhere();
        u.notes.elsewhere();
    }
    /// One of the shortcuts with the Windows key.
    fn does(&mut self, el: &ActiveEventLoop, what: keys::Does) {
        match what {
            keys::Does::Windows => self.mission(el),
            keys::Does::App(n, another) => {
                let Some(u) = &mut self.ui else { return };
                let item = u.dock.app(n as usize).cloned();
                self.close_all();
                match item {
                    Some(Item::App { id, .. }) if another => self.launch(&id),
                    Some(i) => self.open_item(i),
                    None => {}
                }
            }
            keys::Does::Places => {
                let front = search::in_front(win::foreground());
                let front = if win::AWAY == 0 {
                    front
                } else {
                    self.shared.snap.foreground
                };
                self.close_all();
                if let Some(u) = &mut self.ui {
                    u.search.close();
                    u.places.toggle(&u.gpu, &self.shared, front);
                }
            }
            keys::Does::Clips => self.pick(picker::Kind::Clips),
            keys::Does::Emoji => self.pick(picker::Kind::Emoji),
            keys::Does::Dock => self.take_lead(lead::Lead::Dock(0)),
            keys::Does::Tray => self.take_lead(lead::Lead::Tray(0)),
            keys::Does::Logo => self.take_lead(lead::Lead::Menu),
            keys::Does::Peek => {}
            keys::Does::Shot(kind) => self.shoot(el, kind),
        }
    }
    /// A screenshot, of the screen as it is this moment.
    fn shoot(&mut self, el: &ActiveEventLoop, kind: shot::Kind) {
        let Some(u) = &mut self.ui else { return };
        u.shots
            .begin(el, &u.gpu, &self.shared, kind, &mut |title| chrome(el, title, false));
        if !u.shots.choosing() {
            return;
        }
        // It is all in the picture, but the keys belong to the choosing now.
        self.end_lead();
        self.close_all();
        if let Some(u) = &mut self.ui {
            u.search.close();
            u.places.close();
            u.picker.close();
        }
    }
    /// Opens the panel for emoji, or the one for what was copied.
    fn pick(&mut self, kind: picker::Kind) {
        self.end_lead();
        let Some(u) = &mut self.ui else { return };
        // The search closes with Esc or a click; what it finds isn't written into.
        u.popup.close();
        // A password may be pasted, so what it is typed into stays.
        if !u.control.takes_text() {
            u.control.close(&self.shared);
        }
        u.notes.close();
        u.places.close();
        u.mission.close();
        u.picker.toggle(&u.gpu, &self.shared, kind);
    }
    /// Hands what was chosen in the panel to whatever is typed into.
    fn asked(&mut self, ask: Option<picker::Ask>) {
        let Some(u) = &mut self.ui else { return };
        let Some(ask) = ask else { return };
        if matches!(ask, picker::Ask::Paste(_)) {
            u.picker.close();
        }
        let h = win::foreground();
        let at = |own: isize| own != 0 && (h == own || win::AWAY != 0);
        let password = u.control.takes_text() && at(handle(&u.control.window));
        let search = !password && u.search.open && at(handle(&u.search.window));
        let settings = u.settings.as_mut().filter(|_| at(self.shared.settings));
        // Our own text fields get it without the detour over the keyboard.
        if password || search || settings.is_some() {
            let text = match ask {
                picker::Ask::Type(t) => t,
                picker::Ask::Paste(id) => {
                    clips::paste(id, None);
                    // What was copied isn't put into the search, only on the clipboard.
                    if search {
                        return;
                    }
                    clips::text_of(id).unwrap_or_default()
                }
            };
            if password {
                u.control.insert(&text);
            } else if search {
                u.search.insert(text);
            } else if let Some(s) = settings {
                s.takes().egui_input_mut().events.push(egui::Event::Paste(text));
            }
            return;
        }
        // The bar may have the keyboard, such as after the Windows key: then it is for the app used last.
        let front = match h {
            h if win::is_ours(h) => Some(u.bar.latest(&self.shared)).filter(|l| *l != 0).unwrap_or(h),
            h => h,
        };
        // Windows keeps it from a program with more rights than ours, without a word.
        if win::AWAY == 0 && win::above_us(front) {
            let app = self.shared.snap.windows.iter().find(|w| w.hwnd == front);
            let note = app.map(|w| admin::note_keys(&w.app, &w.name));
            u.picker.close();
            return u.popups.add(&u.gpu, &self.shared, note.into_iter().collect());
        }
        match ask {
            picker::Ask::Paste(id) => clips::paste(id, Some(front)),
            picker::Ask::Type(t) => {
                if front != 0 {
                    win::bring_front(front);
                }
                win::type_text(&t);
            }
        }
    }
    /// Shows every open window at once, or puts them back.
    fn mission(&mut self, el: &ActiveEventLoop) {
        if self.ui.as_ref().is_some_and(|u| u.mission.on) {
            return self.ui.as_mut().unwrap().mission.close();
        }
        self.close_all();
        let Some(u) = &mut self.ui else { return };
        u.search.close();
        u.switch.close();
        self.at = None;
        if self.shared.snap.fullscreen {
            stage::remember(search::in_front(win::foreground()));
        }
        u.mission
            .open(&u.gpu, &self.shared, || chrome(el, "mac larp All Windows", false));
        // One can still go to the menu bar and the dock.
        u.stay_above();
        u.mission.above();
    }
    /// Gives every other monitor its bar and dock, and takes them from those that are gone.
    fn monitors(&mut self, el: &ActiveEventLoop) {
        if self.ui.is_none() || !std::mem::take(&mut self.sort) {
            return;
        }
        let want = screens::wanted(&self.shared.cfg, &self.shared.snap.displays);
        let m = &self.shared.cfg.monitors;
        let bars: Vec<_> = if m.bar && m.follow {
            want.iter().map(|d| d.rect).collect()
        } else {
            vec![]
        };
        let same = self
            .ui
            .as_ref()
            .unwrap()
            .extras
            .iter()
            .map(|e| &e.display.id)
            .eq(want.iter().map(|d| &d.id));
        if !same {
            self.close_all();
            self.at = None;
        }
        let (Some(u), sh) = (&mut self.ui, &mut self.shared) else {
            return;
        };
        let named = std::mem::replace(&mut sh.bars, bars) != sh.bars;
        let mut old = std::mem::take(&mut u.extras);
        for d in want {
            if let Some(i) = old.iter().position(|e| e.display.id == d.id) {
                let mut e = old.swap_remove(i);
                e.update(&u.gpu, sh, d, false);
                u.extras.push(e);
                continue;
            }
            let Some(n) = (1..=u8::MAX).find(|n| !old.iter().chain(&u.extras).any(|e| e.n == *n)) else {
                break;
            };
            config::log(&format!(
                "a bar and a dock for {} at {:?}, {:.0} Hz",
                d.name, d.rect, d.hz
            ));
            let (w, h) = chrome(el, "mac larp Dock", true);
            drops(h, sh.worker.proxy());
            let dock = Dock::new(&u.gpu, w, h, n);
            let (w, h) = chrome(el, "mac larp Menu Bar", false);
            let bar = bar::Bar::new(&u.gpu, w, h, n, fade::Fade::new());
            let mut e = screens::Extra::new(n, d.clone(), sh, bar, dock);
            e.with(sh, |b, k, sh| {
                k.style(sh);
                b.style(sh);
            });
            if let Some(w) = self.walls.iter().find(|w| w.0 == d.rect) {
                e.picture(&u.gpu, sh, w.1.clone());
            }
            e.update(&u.gpu, sh, d, true);
            u.extras.push(e);
        }
        for mut e in old {
            e.close();
            for g in [worker::Glass::Dock(e.n), worker::Glass::Bar(e.n)] {
                sh.worker.watch(g, worker::Live::Off);
            }
        }
        if named {
            u.bar.refresh(sh);
            for e in &mut u.extras {
                e.with(sh, |b, _, sh| b.refresh(sh));
            }
        }
    }

    fn act(&mut self, el: &ActiveEventLoop, act: Act) {
        config::detail(|| match &act {
            // What is copied is nobody's business.
            Act::Copy(_) => "does: Copy".into(),
            Act::Run(..) => "does: Run".into(),
            a => format!("does: {a:?}"),
        });
        match act {
            // Windows' own screenshots, from the Control Center or a menu of the user's.
            Act::Open(t) if t == "ms-screenclip:" && self.shared.cfg.shots.enabled => {
                self.close_all();
                self.shot_at = Some(Instant::now() + Duration::from_millis(250));
            }
            Act::Open(t) => win::open(&t),
            Act::Verb(t, v) => win::verb(&t, v),
            Act::Copy(t) => win::copy_text(&t),
            Act::Run(l, admin) => win::run(l, admin),
            Act::Reveal(p) => win::reveal(&p),
            Act::Launch(id) => self.launch(&id),
            Act::Activate(h) => self.raise(h),
            Act::Beside(h, s, at) => {
                self.leave_full(h);
                match fill::ahead(h, s, at, stage::last_seen(h)) {
                    Some(to) => stage::land(h, to),
                    None => stage::raise(h),
                }
                fill::join(h, s, at);
            }
            Act::Close(v) => v.into_iter().for_each(win::close),
            Act::Exit(v) => win::quit(&v),
            Act::Force(v) => win::force_quit(&v),
            Act::Minimize(v) => v.into_iter().for_each(stage::lower),
            Act::Keys(k) => win::send_keys(&k),
            Act::Pin(id, name) => {
                let p = self.shared.cfg.pins.get_or_insert_default();
                if !p.iter().any(|p| p.id == id) {
                    p.push(Pin { id, name });
                }
            }
            Act::Unpin(id) => {
                if let Some(p) = &mut self.shared.cfg.pins {
                    p.retain(|p| p.id != id);
                }
            }
            Act::EmptyTrash => win::empty_trash(),
            Act::Settings => self.show_settings(el),
            Act::Search => self.show_search(),
            Act::Center(control) => {
                let e = if control { Event::Control(None) } else { Event::Center };
                let _ = self.shared.worker.proxy().send_event(e);
            }
            Act::Controls => {
                self.show_settings(el);
                if let Some(s) = self.ui.as_mut().and_then(|u| u.settings.as_mut()) {
                    s.show_controls();
                }
            }
            Act::Lock => win::lock(),
            Act::Sleep => win::sleep(),
            Act::Shutdown | Act::Restart => {
                let what = if act == Act::Restart {
                    sure::What::Restart
                } else {
                    sure::What::Shutdown
                };
                if let Some(u) = &mut self.ui {
                    u.sure.ask(&u.gpu, &self.shared, what);
                }
            }
            Act::Quit if win::AWAY != 0 => println!("would quit"),
            Act::Quit => {
                config::log("quit from the menu");
                el.exit()
            }
        }
    }

    /// An entry of an open menu. Shortcuts go to the app used last, on whichever monitor it is.
    fn chosen(&mut self, el: &ActiveEventLoop, act: Act) {
        if matches!(act, Act::Keys(_))
            && let Some(u) = &mut self.ui
            && let Some(Owner::Bar(1..)) = u.popup.owner.as_ref().or(u.popup.closed.as_ref().map(|c| &c.0))
        {
            let app = u.bar.latest(&self.shared);
            // Windows keeps keys from a program with more rights than ours, without a word.
            if app != 0
                && win::above_us(app)
                && let Some(w) = self.shared.snap.windows.iter().find(|w| w.hwnd == app).cloned()
            {
                let note = admin::note_keys(&w.app, &w.name);
                return u.popups.add(&u.gpu, &self.shared, vec![note]);
            }
            win::bring_front(app);
        }
        self.act(el, act);
    }

    fn launch(&mut self, id: &str) {
        win::launch(id);
        if self.shared.cfg.dock.bounce
            && !self.shared.cfg.reduce_motion
            && let Some(u) = &mut self.ui
        {
            u.dock.bounce(id);
            for e in &mut u.extras {
                e.dock.bounce(id);
            }
        }
    }

    /// The icon a window belongs to, in the dock of its own monitor if that has one.
    fn icon_of(&mut self, h: isize) -> Option<worker::Area> {
        let app = self
            .shared
            .snap
            .windows
            .iter()
            .find(|w| w.hwnd == h)
            .map_or(String::new(), |w| w.app.clone());
        let (u, sh, home) = (self.ui.as_mut()?, &mut self.shared, self.homes.get(&h));
        if sh.cfg.monitors.dock
            && let Some(e) = u.extras.iter_mut().find(|e| Some(&e.display.rect) == home)
        {
            return Some(e.with(sh, |_, d, sh| d.icon_of(sh, &app)));
        }
        sh.cfg.dock.enabled.then(|| u.dock.icon_of(sh, &app))
    }
    /// Tells the minimize animation where windows and their icons are.
    fn places(&mut self) {
        if self.ui.is_none() || self.inside.is_some() {
            return;
        }
        let all: Vec<_> = self.shared.snap.windows.iter().map(|w| (w.hwnd, w.frame)).collect();
        let all: Vec<_> = all
            .into_iter()
            .filter_map(|(h, f)| Some((h, self.icon_of(h)?, f)))
            .collect();
        stage::follow(all.into_iter());
    }
    fn raise(&mut self, h: isize) {
        self.leave_full(h);
        stage::raise(h);
    }
    /// The bar and the dock slide away from over the full-screen app.
    fn unpin(&mut self) {
        (self.shared.pinned, self.shared.leaves) = (false, Some(Instant::now()));
        self.place_all();
    }
    fn leave_full(&mut self, h: isize) {
        // The bar and the dock were only out over that app; they aren't there any more when one comes back to it. On
        // the way to a window that has them as well they stay, or they would go and come back at once.
        if search::leave_for(h) && self.shared.pinned {
            if win::fullscreen(h) {
                self.unpin();
            } else {
                self.shared.parting = Some(Instant::now());
            }
        }
        // Its icon may have moved since the last look.
        self.places();
    }

    fn open_item(&mut self, it: Item) {
        let Item::App { id, .. } = it else {
            return win::open("shell:RecycleBinFolder");
        };
        let mut mine: Vec<_> = self.shared.snap.windows.iter().filter(|w| w.app == id).collect();
        mine.sort_by_key(|w| w.z);
        let front = win::foreground();
        match mine[..] {
            [] => self.launch(&id),
            [one] if one.hwnd == front && !win::is_minimized(front) => stage::lower(front),
            // Clicking the app in front again goes through its windows, oldest first.
            [first, .., last] if first.hwnd == front => {
                let h = last.hwnd;
                self.raise(h)
            }
            [first, ..] => {
                let h = first.hwnd;
                self.raise(h)
            }
        }
    }

    fn dock_menu(&self, it: &Item) -> Vec<Entry> {
        match it {
            Item::Separator => vec![
                item("Dock Settings", Act::Settings),
                Entry::Line,
                item("quit mac larp", Act::Quit),
            ],
            Item::Trash => vec![
                item("Open", Act::Open("shell:RecycleBinFolder".into())),
                Entry::Line,
                Entry::Item {
                    label: "Empty Recycle Bin".into(),
                    hint: "".into(),
                    act: self.shared.snap.status.trash_full.then_some(Act::EmptyTrash),
                    check: false,
                },
            ],
            Item::App {
                id,
                name,
                pinned,
                running,
            } => {
                let wins: Vec<_> = self.shared.snap.windows.iter().filter(|w| w.app == *id).collect();
                let mut v: Vec<Entry> = wins
                    .iter()
                    .map(|w| Entry::Item {
                        label: w.title.clone(),
                        hint: "".into(),
                        act: Some(Act::Activate(w.hwnd)),
                        check: w.hwnd == self.shared.snap.foreground,
                    })
                    .collect();
                if !v.is_empty() {
                    v.push(Entry::Line);
                }
                v.push(item(
                    if *running { "New Window" } else { "Open" },
                    Act::Launch(id.clone()),
                ));
                v.push(if *pinned {
                    item("Remove from Dock", Act::Unpin(id.clone()))
                } else {
                    item("Keep in Dock", Act::Pin(id.clone(), name.clone()))
                });
                if *running {
                    v.extend([
                        Entry::Line,
                        item("Hide", Act::Minimize(wins.iter().map(|w| w.hwnd).collect())),
                        item("Quit", Act::Exit(wins.iter().map(|w| w.hwnd).collect())),
                    ]);
                }
                v
            }
        }
    }

    fn show_settings(&mut self, el: &ActiveEventLoop) {
        let Some(u) = &mut self.ui else {
            self.open_settings = true;
            return;
        };
        if u.settings.is_none() {
            let (s, dpi) = (win::screen(), win::scale(&u.dock.window));
            let (w, h) = (s.right - s.left, s.bottom - s.top);
            let zoom = settings::zoom(&self.shared.cfg, dpi, w as f64, h as f64);
            let size = settings::size(zoom, dpi);
            let at = PhysicalPosition::new(s.left + (w - size.width) / 2 + win::AWAY, s.top + (h - size.height) / 2);
            let a = Window::default_attributes()
                .with_title("mac larp settings")
                .with_inner_size(size)
                .with_position(at)
                .with_active(win::AWAY == 0)
                .with_resizable(false)
                .with_decorations(false)
                .with_undecorated_shadow(true)
                .with_corner_preference(CornerPreference::Round);
            let w = Arc::new(el.create_window(a).expect("window"));
            u.settings = Some(settings::Settings::new(&u.gpu, w, zoom));
            #[cfg(feature = "offscreen")]
            if let Some(s) = &u.settings {
                win::never_in_front(handle(&s.window));
            }
        }
        if let Some(s) = &u.settings {
            s.window.set_minimized(false);
            if win::AWAY == 0 {
                s.window.focus_window();
            }
        }
    }

    /// Brings the screen in line with whatever changed in the settings.
    fn apply(&mut self) {
        let (new, old) = (&self.shared.cfg, &self.applied);
        if new == old {
            return;
        }
        let Some(u) = &mut self.ui else { return };
        accent::update(new);
        skin::set_feel(new.feel, new.speed);
        worker::set_darken(new.glass.darken);
        config::set_detail(new.detail);
        let art = new.dock.art() != old.dock.art();
        let key = |c: &Config| c.search.enabled.then_some((c.search.key, c.search.fullscreen));
        let key = key(new) != key(old);

        let new_apps = new.pins != old.pins;
        let hide = new.hide_taskbar;
        if hide != self.taskbar.is_some() {
            self.taskbar = set_taskbar(hide, self.taskbar);
        }
        if art {
            self.shared.icons.clear();
            u.dock.forget_icons();
            u.control.forget_icons();
            if let Some(s) = &mut u.settings {
                s.forget_icons();
            }
        }
        let place = |c: &Config| {
            (
                c.dock.clone(),
                c.bar.clone(),
                c.glass.darken,
                c.hide_taskbar,
                c.text.labels(),
            )
        };
        let moved = place(&self.shared.cfg) != place(old);
        if moved {
            u.bar.arrange(&u.gpu, &self.shared);
            u.dock.arrange(&u.gpu, &self.shared);
        }
        u.dock.style(&self.shared);
        u.bar.style(&self.shared);
        u.dock.refresh_items(&self.shared);
        for e in &mut u.extras {
            if art {
                e.dock.forget_icons();
            }
            e.update(&u.gpu, &mut self.shared, e.display.clone(), moved);
            e.with(&mut self.shared, |b, d, sh| {
                d.style(sh);
                b.style(sh);
                d.refresh_items(sh);
            });
        }
        if new_apps {
            u.search.again();
        }
        self.sort = true;
        if key {
            self.search_key();
        }
        self.applied = self.shared.cfg.clone();
        self.unsaved = Some(Instant::now());
    }

    fn search_key(&self) {
        let s = &self.shared.cfg.search;
        search::shortcut(
            self.shared.worker.proxy(),
            (s.enabled && self.search_may()).then_some(s.key),
        );
    }
    /// The Windows key is the way out of a full-screen app, so the search is there with the bar and the dock.
    fn search_may(&self) -> bool {
        self.shared.cfg.search.fullscreen || !self.shared.full()
    }

    /// Every menu bar and dock takes its place, or leaves.
    fn place_all(&mut self) {
        let Some(u) = &mut self.ui else { return };
        let sh = &mut self.shared;
        u.bar.arrange(&u.gpu, sh);
        u.dock.arrange(&u.gpu, sh);
        for e in &mut u.extras {
            e.with(sh, |b, d, sh| {
                b.arrange(&u.gpu, sh);
                d.arrange(&u.gpu, sh);
            });
        }
    }
    /// The Windows key: brings out the menu bar and the dock where they are hidden, over full-screen apps too, and
    /// the next time lets them go back.
    fn summon(&mut self) {
        let Some(u) = &mut self.ui else { return };
        let sh = &mut self.shared;
        if sh.pinned {
            (sh.pinned, sh.leaves) = (false, Some(Instant::now()));
            search::give_back();
            return self.place_all();
        }
        let away = u.bar.unseen(sh)
            || u.dock.unseen(sh)
            || u.extras
                .iter_mut()
                .any(|e| e.with(sh, |b, d, sh| b.unseen(sh) || d.unseen(sh)));
        if !away {
            return;
        }
        (sh.pinned, sh.leaves) = (true, None);
        let ours = if sh.cfg.bar.enabled { u.bar.hwnd } else { u.dock.hwnd };
        let full = sh.snap.fullscreen;
        if full {
            stage::remember(search::in_front(win::foreground()));
        }
        self.place_all();
        self.search_key();
        if let Some(u) = &self.ui {
            u.stay_above();
        }
        if full {
            search::hold(ours);
        }
    }

    fn show_search(&mut self) {
        self.at = self.inside.map(|i| i.0);
        let Some(u) = &mut self.ui else { return };
        if self.shared.full() && !self.shared.cfg.search.fullscreen {
            return;
        }
        u.popup.close();
        u.notes.close();
        u.control.close(&self.shared);
        u.search.toggle(&u.gpu, &self.shared);
    }

    fn quit(&mut self) {
        // First of all: a window that loses its picture while it can be seen flashes white.
        win::hide_ours();
        if self.unsaved.take().is_some() {
            self.shared.cfg.save();
        }
        stage::quit();
        guard::stop();
        give_windows_back();
        give_settings_back(Some(std::process::id()));
        system::undim();
        self.sides.close();
        if let Some(u) = &mut self.ui {
            u.dock.close();
            u.bar.close();
            for e in &mut u.extras {
                e.close();
            }
        }
        if self.taskbar.is_some() {
            self.taskbar = set_taskbar(false, self.taskbar);
        }
    }
}

/// Outlives us, so even a crash or End Task brings Windows' taskbar and popups back. "-" leaves the taskbar alone.
fn helper(taskbar: &str) {
    if cfg!(feature = "offscreen") {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .args(["--watchdog", &std::process::id().to_string(), taskbar])
            .spawn();
    }
}
fn set_taskbar(hide: bool, was: Option<bool>) -> Option<bool> {
    if cfg!(feature = "offscreen") {
        return hide.then_some(false);
    }
    if !hide {
        guard::let_go(guard::TASKBAR);
        win::restore_taskbar(was.unwrap_or(false));
        return None;
    }
    let auto = win::users_autohide();
    win::note_autohide(auto);
    helper(if auto { "1" } else { "0" });
    win::hide_taskbar(true);
    Some(auto)
}

impl ApplicationHandler<Event> for Main {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        // Nobody here uses them. While a program gets them and has the keyboard, Windows doesn't tell its `keys` of any key,
        // and every shortcut would be Windows' own: so it was over full-screen apps, which give the keyboard to the bar.
        el.listen_device_events(winit::event_loop::DeviceEvents::Never);
        if self.ui.is_some() {
            return;
        }
        let gpu = gpu::Gpu::new();
        let (w, h) = chrome(el, "mac larp", true);
        drops(h, self.shared.worker.proxy());
        win::at_sign_out(h, give_all_back);
        let dock = Dock::new(&gpu, w, h, 0);
        let (w, h) = chrome(el, "mac larp Menu Bar", false);
        let bar = bar::Bar::new(&gpu, w, h, 0, fade::Fade::new());
        let (w, h) = chrome(el, "mac larp Menu", false);
        let popup = Popup::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Control Center", false);
        let control = control::Panel::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Search", false);
        win::set_typing(h);
        let search = search::Search::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Previews", false);
        let peek = peek::Peek::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Window Switcher", false);
        let switch = switch::Switcher::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Emoji and Clipboard", false);
        win::leave_keyboard(h);
        let picker = picker::Picker::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Places", false);
        let places = places::Places::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Notification Center", false);
        let notes = notes::Center::new(&gpu, w, h, self.shared.worker.proxy().clone());
        let (w, h) = chrome(el, "mac larp Notifications", false);
        let popups = popups::Popups::new(&gpu, w, h, notes.tx.clone());
        let (w, h) = chrome(el, "mac larp Volume", false);
        let level = level::Popup::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Question", false);
        let sure = sure::Sure::new(&gpu, w, h);
        let (w, h) = chrome(el, "mac larp Tile", false);
        let tile = tile::Preview::new(&gpu, w, h);
        tile::tell(self.shared.worker.proxy());
        let shots = shot::Shots::new(&gpu, &mut |title| chrome(el, title, false));
        shot::tidy_up();
        stage::start();
        self.ui = Some(Ui {
            going: Default::default(),
            gpu,
            dock,
            bar,
            popup,
            sides: vec![],
            control,
            search,
            peek,
            switch,
            mission: mission::Overview::new(),
            places,
            picker,
            notes,
            popups,
            level,
            sure,
            tile,
            shots,
            settings: None,
            extras: vec![],
        });
        self.search_key();
        helper("-");
        if self.shared.cfg.hide_taskbar {
            self.taskbar = set_taskbar(true, None);
        }
        if std::mem::take(&mut self.open_settings) {
            self.show_settings(el);
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, e: Event) {
        let Some(u) = &mut self.ui else { return };
        let sh = &mut self.shared;
        let _t = clock::timed(match &e {
            Event::Snapshot(_) => "windows",
            Event::Apps(_) => "apps",
            Event::Icon(..) => "icon",
            Event::Wallpaper(..) => "wallpaper",
            Event::Live(..) => "picture",
            Event::Controls(_) => "controls",
            Event::Tray(_) => "tray",
            Event::Popup(_) | Event::Notes(_) => "notes",
            _ => "other",
        });
        match e {
            Event::Snapshot(s) => {
                let scaled = u.bar.rescaled();
                let place = scaled || (s.fullscreen, s.screen) != (sh.snap.fullscreen, sh.snap.screen);
                if let Some(s) = u.settings.as_mut().filter(|_| scaled) {
                    s.again();
                }
                // One has gone from the full-screen app to another: they were only out over that one.
                let front = win::foreground();
                if sh.pinned
                    && sh.snap.fullscreen
                    && !s.fullscreen
                    && front != 0
                    && !win::is_ours(front)
                    // What was seen a moment ago may be from before that app was back.
                    && !win::fullscreen(front)
                {
                    search::leave_for(front);
                    (sh.pinned, sh.leaves) = (false, Some(Instant::now()));
                }
                // From the desktop to an app that has the whole screen they slide away, as they do with the Windows key.
                let filled = s.fullscreen && !sh.snap.fullscreen || s.full.iter().any(|m| !sh.snap.full.contains(m));
                if filled && !sh.pinned && sh.leaves.is_none() {
                    sh.leaves = Some(Instant::now());
                }
                let dark = s.dark != sh.snap.dark;
                if u.search.open && s.windows != sh.snap.windows {
                    u.search.again();
                }
                sh.snap = s;
                let (b, m) = (&sh.cfg.bar, &sh.cfg.monitors);
                let follows = b.enabled && b.playing || m.enabled && m.bar && m.playing.unwrap_or(b.playing);
                if follows != std::mem::replace(&mut self.follows, follows) {
                    let _ = sh.system.send(system::Cmd::Follow(follows));
                }
                let front = sh.snap.windows.iter().find(|w| w.hwnd == sh.snap.foreground);
                if let Some(w) = front.filter(|w| w.app != self.front) {
                    self.front = w.app.clone();
                    // Not while it would go unseen; then it is said another time.
                    let quiet = || sh.quiet || sh.snap.fullscreen || system::focus() == Some(true);
                    if win::AWAY == 0 && admin::untold(&sh.cfg, &w.app, w.hwnd) && !quiet() {
                        sh.cfg.told.push(w.app.clone());
                        u.popups.add(&u.gpu, sh, vec![admin::note(&w.app, &w.name)]);
                    }
                    let _ = sh.system.send(system::Cmd::Front(w.app.clone()));
                }
                if !sh.snap.displays.is_empty() {
                    self.walls.retain(|w| sh.snap.displays.iter().any(|d| d.rect == w.0));
                }
                self.homes.retain(|h, _| sh.snap.windows.iter().any(|w| w.hwnd == *h));
                for w in &sh.snap.windows {
                    if let Some(f) = w.frame {
                        self.homes.insert(w.hwnd, sh.snap.home(f));
                    }
                }
                if place {
                    if let Some(w) = self.walls.iter().find(|w| w.0 == sh.snap.screen) {
                        sh.wallpaper = Some(w.1.clone());
                    }
                    u.bar.arrange(&u.gpu, sh);
                    u.dock.arrange(&u.gpu, sh);
                }
                if dark {
                    u.dock.style(sh);
                    u.bar.style(sh);
                }
                let app = |u: &Ui| {
                    self.at
                        .and_then(|i| u.extras.get(i))
                        .map_or(u.bar.app(), |e| e.bar.app())
                };
                let before = app(u);
                u.bar.refresh(sh);
                self.sort = true;
                for e in &mut u.extras {
                    e.with(sh, |b, d, sh| {
                        if dark {
                            d.style(sh);
                            b.style(sh);
                        }
                        b.refresh(sh);
                        d.refresh_items(sh);
                        d.mark();
                    });
                }
                // Its menus are of the app that was in front.
                if app(u) != before && u.popup.owner == Some(Owner::Bar(1)) {
                    u.popup.close();
                }
                u.dock.refresh_items(sh);
                u.dock.mark();
                // The shortcut belongs to the game while one is in front.
                if place {
                    self.search_key();
                }
            }
            Event::Apps(a) => {
                sh.apps = a;
                u.search.again();
                u.dock.refresh_items(sh);
                for e in &mut u.extras {
                    e.with(sh, |_, d, sh| d.refresh_items(sh));
                }
            }
            Event::Icon(id, art, icon) => {
                if art == config::Art::Plain {
                    u.search.icon(&id, icon.as_ref());
                    u.switch.icon(&id, icon.as_ref());
                    u.mission.icon(&id, icon.as_ref());
                    u.notes.icon(&id, icon.as_ref());
                    u.popups.icon(&id, icon.as_ref());
                }
                if art == sh.cfg.dock.art() {
                    // Each has made its own of the one before.
                    u.dock.new_icon(&id);
                    for e in &mut u.extras {
                        e.dock.new_icon(&id);
                    }
                    u.control.new_icon(&id);
                    if let Some(s) = &mut u.settings {
                        s.new_icon(&id);
                    }
                    sh.icons.insert(id, icon);
                    if let Some(s) = &mut u.settings {
                        s.next = Instant::now();
                    }
                }
            }
            Event::Wallpaper(at, w) => {
                let s = win::screen();
                if at == (s.left, s.top, s.right, s.bottom) {
                    sh.wallpaper = Some(w.clone());
                    accent::wallpaper(&w);
                    u.dock.wallpaper(&u.gpu, sh);
                    u.bar.wallpaper(&u.gpu, sh);
                }
                if let Some(e) = u.extras.iter_mut().find(|e| e.display.rect == at) {
                    e.picture(&u.gpu, sh, w.clone());
                }
                self.walls.retain(|w| w.0 != at);
                self.walls.push((at, w));
            }
            Event::Live(who, px, r) => {
                let fits = sh.worker.fits(who);
                sh.worker.taken(who);
                if !fits {
                    return;
                }
                let now = px.as_ref().map(|p| &p[..]);
                match who {
                    worker::Glass::Dock(0) => u.dock.live(&u.gpu, sh, now, r),
                    worker::Glass::Bar(0) => u.bar.live(&u.gpu, sh, now, r),
                    worker::Glass::Top(0) => u.bar.top(px, r),
                    worker::Glass::Dock(n) => {
                        if let Some(e) = u.extras.iter_mut().find(|e| e.n == n) {
                            e.with(sh, |_, d, sh| d.live(&u.gpu, sh, now, r))
                        }
                    }
                    worker::Glass::Bar(n) => {
                        if let Some(e) = u.extras.iter_mut().find(|e| e.n == n) {
                            e.with(sh, |b, _, sh| b.live(&u.gpu, sh, now, r))
                        }
                    }
                    worker::Glass::Top(n) => {
                        if let Some(e) = u.extras.iter_mut().find(|e| e.n == n) {
                            e.bar.top(px, r)
                        }
                    }
                    worker::Glass::Popup => {
                        u.popup.live(&u.gpu, now, r);
                        u.control.live(&u.gpu, now, r);
                        u.search.live(&u.gpu, now, r);
                        u.peek.float.live(&u.gpu, now, r);
                        u.switch.float.live(&u.gpu, now, r);
                        u.places.float.live(&u.gpu, now, r);
                        u.picker.float.live(&u.gpu, now, r);
                        u.notes.float.live(&u.gpu, now, r);
                    }
                    worker::Glass::Side(n) => {
                        // Over the search the menu itself is the second one.
                        u.popup.live(&u.gpu, now, r);
                        if let Some(s) = u.sides.get_mut(n as usize) {
                            s.live(&u.gpu, now, r);
                        }
                    }
                    worker::Glass::Notes => u.popups.float.live(&u.gpu, now, r),
                    worker::Glass::Tile => u.tile.float.live(&u.gpu, now, r),
                    worker::Glass::Level => u.level.float.live(&u.gpu, now, r),
                    worker::Glass::Sure => u.sure.float.live(&u.gpu, now, r),
                    worker::Glass::Shot => u.shots.preview.float.live(&u.gpu, now, r),
                }
            }
            Event::Logo(p) => sh.cfg.bar.logo = Some(p),
            Event::Shot(n) => u.shots.news(sh, n),
            Event::Picked(what, path) => {
                if let Some(s) = &mut u.settings {
                    s.picked(sh, what, path);
                }
            }
            Event::Recorded(keys) => {
                if let Some(s) = &mut u.settings {
                    s.recorded(sh, keys);
                }
            }
            Event::Do(act) => self.act(el, act),
            Event::Dropped(p) => {
                let a = win::app_from_file(&p);
                self.act(el, Act::Pin(a.id, a.name));
            }
            Event::Controls(s) => {
                let song = s.media.as_ref().map(|m| dock::Song {
                    text: m.line(&control::app_name(sh, &m.id)),
                    playing: m.playing,
                });
                if song != sh.song {
                    sh.song = song;
                    u.bar.mark();
                    for e in &mut u.extras {
                        e.bar.mark();
                    }
                }
                u.control.update(*s)
            }
            Event::Links(l) => u.control.links(l),
            Event::Tray(v) => {
                sh.tray = v;
                u.bar.mark();
                for e in &mut u.extras {
                    e.bar.mark();
                }
            }
            Event::Beside(h, s) => {
                let free = fill::free_beside(h, s);
                if free.is_some() {
                    u.popup.close();
                    u.search.close();
                }
                u.switch.beside(sh, h, s, free)
            }
            Event::Tile(t) => u.tile.show(&u.gpu, sh, t.filter(|_| sh.cfg.tiling.preview)),
            Event::Level(l) => {
                // Beside what is open in that corner, and not at all while the Control Center shows the same.
                if !u.control.open {
                    let left = [&u.popups.float, &u.notes.float].map(|f| f.open.then(|| f.place().0));
                    let under = u.bar.hour_left();
                    u.level.tell(&u.gpu, sh, l, left.into_iter().flatten().min(), under);
                }
            }
            Event::OpenSettings => self.show_settings(el),
            Event::Search => {
                u.search.elsewhere();
                self.show_search()
            }
            Event::Start | Event::OtherStart => {
                let key = matches!(e, Event::Start);
                win::close_shell();
                if self.taps.new_one(Instant::now(), key) {
                    // Which way it comes tells whether the key can be seen on this PC; once is enough.
                    static KNOWN: [std::sync::Once; 2] = [std::sync::Once::new(), std::sync::Once::new()];
                    KNOWN[key as usize].call_once(|| {
                        config::log(if key {
                            "the Windows key is caught"
                        } else {
                            "Windows' Start menu opened where the key can't be seen, and was closed"
                        })
                    });
                    self.close_all();
                    if let Some(u) = &mut self.ui {
                        u.search.close();
                    }
                    self.summon()
                }
            }
            Event::Update => {
                if let Some(s) = &mut u.settings {
                    s.next = Instant::now();
                }
            }
            Event::Center => {
                win::close_shell();
                let open = u.notes.float.open;
                self.close_all();
                if let Some(u) = &mut self.ui
                    && !open
                {
                    u.search.close();
                    u.popups.close();
                    u.notes.elsewhere();
                    u.notes.toggle(&u.gpu, &self.shared);
                }
            }
            Event::Control(page) => {
                let open = u.control.open && (page.is_none() || u.control.page == page);
                self.close_all();
                if let Some(u) = &mut self.ui
                    && !open
                {
                    u.search.close();
                    let (x, y) = u.bar.control_place();
                    u.control.toggle(&u.gpu, &mut self.shared, x, y, Show::Tiles);
                    if let Some(p) = page {
                        u.control.show_page(&self.shared, p);
                    }
                }
            }
            Event::Clips => u.picker.copied(sh),
            Event::Does(d) => self.does(el, d),
            // Alt + Tab goes on by itself; without Alt the keys are for what is open.
            Event::Switch(s) if u.mission.on && !win::alt_held() => {
                if let Some(h) = u.mission.key(s) {
                    self.act(el, Act::Activate(h));
                }
            }
            Event::Switch(s) if u.picker.float.open && !win::alt_held() => {
                let ask = u.picker.key(sh, s);
                self.asked(ask);
            }
            Event::Switch(s) if self.lead.is_some() && !win::alt_held() => self.led(el, s),
            Event::Switch(s) if u.places.float.open && !win::alt_held() => u.places.key(s),
            // Nothing is left that could be cancelled: typing on closed it a moment ago, and the search stays.
            Event::Switch(keys::Switch::Cancel)
                if !(u.switch.on
                    || u.switch.float.open
                    || u.mission.on
                    || u.picker.float.open
                    || u.places.float.open) => {}
            Event::Switch(s) => {
                u.mission.close();
                u.places.close();
                u.picker.close();
                if s != keys::Switch::Go && !u.switch.on {
                    u.search.close();
                    self.close_all();
                    self.at = None;
                }
                let act = self.ui.as_mut().and_then(|u| u.switch.key(&self.shared, s));
                if let Some(a) = act {
                    self.act(el, a);
                }
            }
            Event::Files => u.search.again(),
            Event::Notes(n) => u.notes.update(sh, n),
            Event::Popup(v) => {
                if !u.notes.float.open {
                    u.popups.add(&u.gpu, sh, v)
                }
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, e: WindowEvent) {
        let _t = clock::timed("input");
        let Some(u) = &self.ui else { return };
        let on = u
            .extras
            .iter()
            .position(|e| [e.bar.window.id(), e.dock.window.id()].contains(&id));
        let bars = on.is_some() || [u.bar.window.id(), u.dock.window.id()].contains(&id);
        if bars && matches!(e, WindowEvent::MouseInput { .. }) && self.at != on {
            if matches!(
                e,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
            ) {
                self.close_all();
            }
            self.at = on;
        }
        // A menu or panel belongs to the monitor it was opened from.
        self.enter(if bars { on } else { self.at });
        self.input(el, id, e);
        self.leave();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.step(el);
        self.leave();
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.quit();
    }
}

impl Main {
    fn input(&mut self, el: &ActiveEventLoop, id: WindowId, e: WindowEvent) {
        let Some(u) = &mut self.ui else { return };
        if let Some(s) = &mut u.settings
            && s.window.id() == id
        {
            s.event(&e);
            if e == WindowEvent::CloseRequested {
                s.closed = true;
            }
            return;
        }
        if id == u.search.window.id() {
            u.search.event(&e);
            // Whatever is typed goes to the search, not to the menu of what it found.
            if matches!(e, WindowEvent::KeyboardInput { .. }) && u.popup.owner == Some(Owner::Search) {
                u.popup.close();
            }
            if e == WindowEvent::CloseRequested {
                u.search.close();
            }
            return;
        }
        if u.shots.owns(id) {
            let c = if matches!(e, WindowEvent::MouseInput { .. }) {
                win::clicked_at()
            } else {
                win::cursor()
            };
            return u.shots.input(el, &u.gpu, &mut self.shared, id, e, c);
        }
        // The mouse may have moved on since the click.
        let c = if matches!(e, WindowEvent::MouseInput { .. }) {
            win::clicked_at()
        } else {
            win::cursor()
        };
        match e {
            // Alt+F4 or a system shutdown aimed at the dock.
            WindowEvent::CloseRequested => {
                config::log("closed by Windows or another program");
                el.exit()
            }
            WindowEvent::DroppedFile(p) if id == u.dock.window.id() => {
                let a = win::app_from_file(&p);
                self.act(el, Act::Pin(a.id, a.name));
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                u.bar.mark();
                if id == u.dock.window.id() {
                    u.dock.arrange(&u.gpu, &self.shared);
                } else if id == u.bar.window.id() {
                    u.bar.arrange(&u.gpu, &self.shared);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if id == u.control.window.id() => {
                u.control.wheel(notes::lines(&delta))
            }
            WindowEvent::KeyboardInput { event, .. } if id == u.control.window.id() => {
                if let Some(a) = u.control.key(&self.shared, &event) {
                    self.act(el, a);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if id == u.sure.float.window.id() => {
                if let Some(w) = u.sure.key(&event) {
                    win::power_off(w == sure::What::Restart);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if id == u.picker.float.window.id() => {
                u.picker.wheel(notes::lines(&delta))
            }
            WindowEvent::MouseWheel { delta, .. } if id == u.notes.float.window.id() => {
                u.notes.wheel(notes::lines(&delta))
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                if id == u.dock.window.id() {
                    u.peek.close();
                }
                if id == u.peek.float.window.id() {
                    if button == MouseButton::Left
                        && !down
                        && let Some(a) = u.peek.click(c)
                    {
                        self.act(el, a);
                    }
                    return;
                }
                if u.mission.owns(id) {
                    if button == MouseButton::Left
                        && !down
                        && let Some(h) = u.mission.click(c)
                    {
                        self.act(el, Act::Activate(h));
                    }
                    return;
                }
                if id == u.picker.float.window.id() {
                    if button == MouseButton::Left && !down {
                        let ask = u.picker.click(&self.shared, c);
                        self.asked(ask);
                    }
                    return;
                }
                if id == u.places.float.window.id() {
                    if button == MouseButton::Left && !down {
                        u.places.click(c);
                    }
                    return;
                }
                if id == u.switch.float.window.id() {
                    if button == MouseButton::Left
                        && !down
                        && let Some(a) = u.switch.click(c)
                    {
                        self.act(el, a);
                    }
                    return;
                }
                if id == u.sure.float.window.id() {
                    if button == MouseButton::Left
                        && !down
                        && let Some(w) = u.sure.click(c)
                    {
                        win::power_off(w == sure::What::Restart);
                    }
                    return;
                }
                if id == u.popups.float.window.id() {
                    if button == MouseButton::Left
                        && !down
                        && let Some(a) = u.popups.click(&self.shared, c)
                    {
                        self.act(el, a);
                    }
                    return;
                }
                if id == u.notes.float.window.id() {
                    if button == MouseButton::Left
                        && !down
                        && let Some(a) = u.notes.click(&self.shared, c)
                    {
                        self.act(el, a);
                    }
                    return;
                }
                if id == u.dock.window.id() {
                    if button == MouseButton::Right && down {
                        win::close_shell();
                    }
                    let click = match (button, down) {
                        (MouseButton::Left, true) => {
                            u.dock.press();
                            None
                        }
                        (MouseButton::Left, false) => u.dock.release(&mut self.shared),
                        (MouseButton::Right, false) => u.dock.menu(),
                        _ => None,
                    };
                    match click {
                        Some(Click::Open(i)) => {
                            u.popup.close();
                            self.open_item(i)
                        }
                        Some(Click::Menu(i, (x, y))) => {
                            let m = self.dock_menu(&i);
                            if let Some(u) = &mut self.ui {
                                u.popup.open(&u.gpu, &self.shared, Owner::Dock, Anchor::Above(x, y), m);
                                u.dock.mark();
                            }
                        }
                        None => {}
                    }
                } else if id == u.bar.window.id()
                    && button == MouseButton::Left
                    && !down
                    && let Some((key, to)) = u.bar.let_go()
                {
                    let Some(i) = self.shared.tray.iter().find(|i| i.key() == key) else {
                        return;
                    };
                    match to {
                        Some((order, hide)) => {
                            // They have one order on all monitors.
                            let b = match self.inside {
                                Some((n, _)) => u.extras[n].main_bar(),
                                None => &mut self.shared.cfg.bar,
                            };
                            b.tray_order = bar::reorder(&b.tray_order, &order);
                            let v = &mut b.tray_hidden;
                            v.retain(|n| *n != i.name);
                            if hide {
                                v.push(i.name.clone());
                            }
                        }
                        // A click counts where it started.
                        None if u
                            .bar
                            .tray(c)
                            .and_then(|n| self.shared.tray.get(n))
                            .is_some_and(|n| n.key() == key) =>
                        {
                            u.popup.close();
                            u.control.close(&self.shared);
                            u.bar.click(i, false, c);
                        }
                        None => {}
                    }
                } else if id == u.bar.window.id()
                    && button == MouseButton::Left
                    && down
                    && let Some(i) = u.bar.tray(c)
                {
                    if let Some(i) = self.shared.tray.get(i) {
                        u.bar.hold(i.key(), c);
                    }
                } else if id == u.bar.window.id()
                    && !down
                    && let Some(i) = u.bar.tray(c)
                {
                    // On the way up, or the release would land in the menu that opens.
                    if button == MouseButton::Right {
                        u.popup.close();
                        u.control.close(&self.shared);
                        if let Some(i) = self.shared.tray.get(i) {
                            u.bar.click(i, true, c);
                        }
                    }
                } else if id == u.bar.window.id() && button == MouseButton::Right && !down && u.bar.on_song(c) {
                    // The one that is shown, whichever the keyboard's key would reach.
                    if let Some(s) = &self.shared.song {
                        let _ = self.shared.system.send(system::Cmd::Play(!s.playing));
                    }
                } else if id == u.bar.window.id()
                    && matches!((button, down), (MouseButton::Left, true) | (MouseButton::Right, false))
                {
                    let press = if down { u.bar.press(c) } else { u.bar.right(c) };
                    if matches!(
                        press,
                        Some(
                            Press::Menu(..)
                                | Press::Notes
                                | Press::Calendar
                                | Press::Control(..)
                                | Press::Networks(..)
                                | Press::Player(..)
                                | Press::Page(..)
                        )
                    ) {
                        win::close_shell();
                    }
                    match press {
                        Some(Press::Menu(i, x, y)) => {
                            u.control.close(&self.shared);
                            // The app's menu is that of this monitor's app, though another one may have the keyboard.
                            let app = u.bar.app();
                            if i == 1 && app != 0 && !win::is_minimized(app) {
                                win::bring_front(app);
                            }
                            let o = Owner::Bar(i);
                            if u.popup.owner.as_ref() == Some(&o) {
                                u.popup.close();
                            } else if !u.popup.just_closed(&o) {
                                let m = u.bar.menu(i, &self.shared);
                                u.popup.open(&u.gpu, &self.shared, o, Anchor::Below(x, y), m);
                            }
                        }
                        Some(Press::Dots) => {
                            u.popup.close();
                            u.control.close(&self.shared);
                            u.bar.dots();
                        }
                        Some(Press::Mic) => {
                            u.popup.close();
                            if let Some(on) = u.bar.switch_mic(&self.shared) {
                                let _ = self.shared.system.send(crate::system::Cmd::Mic(on));
                            }
                        }
                        Some(Press::Volume) => {
                            u.popup.close();
                            if let Some(on) = u.bar.switch_volume(&self.shared) {
                                let _ = self.shared.system.send(crate::system::Cmd::Mute(on));
                            }
                        }
                        Some(Press::Page(p, x, y)) => {
                            u.popup.close();
                            let there = u.control.open && u.control.page == Some(p);
                            if !u.control.open || there {
                                u.control.toggle(&u.gpu, &mut self.shared, x, y, Show::Tiles);
                            }
                            if u.control.open {
                                u.control.show_page(&self.shared, p);
                            }
                        }
                        Some(Press::Search) => self.show_search(),
                        Some(p @ (Press::Notes | Press::Calendar)) => {
                            u.popup.close();
                            u.control.close(&self.shared);
                            u.popups.close();
                            if matches!(p, Press::Calendar) {
                                u.notes.toggle_calendar(&u.gpu, &self.shared);
                            } else {
                                u.notes.toggle(&u.gpu, &self.shared);
                            }
                        }
                        Some(Press::Keys(k)) => {
                            u.popup.close();
                            u.control.close(&self.shared);
                            win::send_keys(&k);
                        }
                        Some(Press::Control(x, y)) => {
                            u.popup.close();
                            u.control.toggle(&u.gpu, &mut self.shared, x, y, Show::Tiles);
                        }
                        Some(Press::Networks(x, y)) => {
                            u.popup.close();
                            u.control.toggle(&u.gpu, &mut self.shared, x, y, Show::List(Kind::Wifi));
                        }
                        Some(Press::Player(x, y)) => {
                            u.popup.close();
                            u.control.toggle(&u.gpu, &mut self.shared, x, y, Show::Player);
                        }
                        None => {}
                    }
                } else if id == u.control.window.id() && button == MouseButton::Left {
                    if down {
                        u.control.press(&self.shared, c);
                    } else if let Some(a) = u.control.release(&self.shared, c) {
                        self.act(el, a);
                    }
                } else if id == u.control.window.id() && button == MouseButton::Right && !down {
                    if let Some(a) = u.control.right(&self.shared, c) {
                        self.act(el, a);
                    }
                } else if id == u.popup.window.id()
                    && button == MouseButton::Left
                    && !down
                    && let Some(a) = u.popup.click(c)
                {
                    // These change something without going anywhere.
                    if !matches!(a, Act::Pin(..) | Act::Unpin(_) | Act::Copy(_)) {
                        u.search.close();
                    }
                    self.chosen(el, a);
                } else if button == MouseButton::Left
                    && !down
                    && let Some(a) = u
                        .sides
                        .iter_mut()
                        .find(|s| s.window.id() == id)
                        .and_then(|s| s.click(c))
                {
                    u.popup.close();
                    self.chosen(el, a);
                }
            }
            _ => {}
        }
    }

    fn step(&mut self, el: &ActiveEventLoop) {
        {
            let _t = clock::timed("apply");
            self.apply();
            self.monitors(el);
            self.places();
        }
        // The helper starts us again, with a working graphics card.
        if gpu::LOST.load(std::sync::atomic::Ordering::Relaxed) {
            panic!("the graphics card was reset");
        }
        let Some(u) = &mut self.ui else { return };
        // For testing just that.
        if win::AWAY != 0
            && std::env::var_os("MACLARP_BREAK").is_some()
            && self.started.elapsed() > Duration::from_secs(8)
        {
            u.gpu.device.destroy();
        }
        if self
            .shared
            .leaves
            .is_some_and(|t| t.elapsed() > Duration::from_millis(350))
        {
            self.shared.leaves = None;
            self.place_all();
            self.search_key();
        }
        // The app still has the whole screen: the window is on another monitor, or it never came.
        if let Some(t) = self.shared.parting {
            let over = !self.shared.pinned;
            if over || t.elapsed() > Duration::from_millis(400) {
                self.shared.parting = None;
                if !over {
                    self.unpin();
                }
            }
        }
        let giving = search::giving_back();
        // A click on the full-screen app sends them back as well.
        let choosing = self.ui.as_ref().is_some_and(|u| u.switch.on);
        if self.shared.pinned && !choosing && search::went_back() {
            self.summon();
        }
        if self.shot_at.take_if(|t| *t <= Instant::now()).is_some() {
            self.shoot(el, shot::Kind::Tools);
        }
        if self.ui.as_ref().is_some_and(|u| u.shots.wants_bars(&self.shared)) {
            self.summon();
        }
        if !self.shared.pinned
            && let Some(u) = &mut self.ui
        {
            u.shots.ignored(&self.shared);
        }
        if self.ui.is_none() {
            return;
        }
        let now = Instant::now();
        // Once for every picture the display shows; whatever else woke us can wait that long.
        let Some(dt) = self.clock.step() else {
            // Except for what is behind the glass, where every bit of delay shows.
            if self.clock.time() {
                let [d, b] = self.led_to(win::cursor());
                if let Some(u) = &mut self.ui {
                    u.dock.late(&u.gpu, &mut self.shared, d);
                    u.bar.late(&u.gpu, &self.shared, b);
                }
            }
            return el.set_control_flow(ControlFlow::WaitUntil(self.clock.wake()));
        };
        let mouse = win::cursor();
        // While a screenshot is chosen nothing else is pointed at.
        let choosing = self.ui.as_ref().is_some_and(|u| u.shots.choosing());
        let c = if choosing { (i32::MIN / 2, i32::MIN / 2) } else { mouse };
        let [on_dock, on_bar] = self.led_to(c);
        let Some(u) = &mut self.ui else { return };
        let mut busy = {
            let _t = clock::timed("screenshot step");
            let docks = [&u.dock].into_iter().chain(u.extras.iter().map(|e| &e.dock));
            let bars = [&u.bar].into_iter().chain(u.extras.iter().map(|e| &e.bar));
            u.shots.bars.clear();
            for b in bars {
                let shade = b.fade.place().map(|p| (p.0, None));
                u.shots.bars.extend([(b.hwnd, b.seen())].into_iter().chain(shade));
            }
            // Those on their way out count already.
            let tops: Vec<_> = docks
                .filter(|d| self.shared.cfg.dock.enabled && (self.shared.pinned || !d.unseen(&self.shared)))
                .map(|d| d.top(&self.shared))
                .collect();
            u.shots.tick(&u.gpu, &self.shared, dt, mouse, &tops)
        };
        // Window previews come from the dock the pointer is at.
        if u.popup.owner.is_none()
            && !(u.control.open || u.search.open || u.notes.float.open || u.peek.float.open || u.switch.on)
        {
            self.at = u.extras.iter().position(|e| {
                let r = e.display.rect;
                c.0 >= r.0 && c.0 < r.2 && c.1 >= r.1 && c.1 < r.3
            });
        }
        self.enter(self.at);
        let Some(u) = &mut self.ui else { return };
        // With a menu open, sliding along the bar opens its neighbours.
        if let Some(Owner::Bar(open)) = u.popup.owner
            && let Some(Press::Menu(i, x, y)) = u.bar.press(c)
            && i != open
        {
            let m = u.bar.menu(i, &self.shared);
            u.popup
                .open(&u.gpu, &self.shared, Owner::Bar(i), Anchor::Below(x, y), m);
        }
        if u.popup.owner == Some(Owner::Search) {
            if u.search.open {
                u.search.has_menu();
            } else {
                u.popup.close();
            }
        }
        busy |= {
            let _t = clock::timed("popup step");
            u.menus(el, &self.shared, dt, c)
        };
        busy |= {
            let _t = clock::timed("control step");
            u.control.covered = u.picker.float.open;
            u.control.tick(&u.gpu, &mut self.shared, dt, c)
        };
        let (moves, found) = {
            let _t = clock::timed("search step");
            u.search.tick(&u.gpu, &self.shared, dt)
        };
        busy |= moves;
        if let Some(((x, y), m)) = u.search.menu(&self.shared) {
            u.popup
                .open(&u.gpu, &self.shared, Owner::Search, Anchor::Below(x, y), m);
            win::stay_on_top(u.popup.hwnd);
            u.search.has_menu();
        }
        busy |= {
            let _t = clock::timed("notes step");
            u.notes.tick(&u.gpu, &self.shared, dt, c)
        };
        let n = &self.shared.cfg.notes;
        u.notes.popups(n.popups, n.hide);
        let quiet = n.quiet && (self.shared.snap.fullscreen || !self.shared.snap.full.is_empty());
        if quiet != self.shared.quiet {
            self.shared.quiet = quiet;
            let _ = self.shared.system.send(system::Cmd::Quiet(quiet));
        }
        busy |= self.shared.leaves.is_some() || self.shared.parting.is_some() || giving;
        let owner = u
            .popup
            .owner
            .clone()
            .or(u.control.owner())
            .or(u.search.open.then_some(Owner::Search))
            .or(u.notes.float.open.then_some(Owner::Notes));
        busy |= {
            let _t = clock::timed("peek step");
            u.peek.tick(
                &u.gpu,
                &self.shared,
                dt,
                u.dock.pointed().filter(|_| !u.dock.led),
                c,
                owner.is_some() || u.switch.on || u.mission.on,
            )
        };
        busy |= {
            let _t = clock::timed("all windows step");
            u.picker.tick(&u.gpu, dt, c) | u.places.tick(&u.gpu, dt, c) | u.mission.tick(&u.gpu, &self.shared, dt, c)
        };
        self.shared.overview = u.mission.covers();
        let others = u.mission.others(&self.shared);
        let pushed = u.mission.pushed(&self.shared, c);
        let (moves, chosen) = {
            let _t = clock::timed("switcher step");
            u.switch.tick(&u.gpu, &self.shared, dt, c)
        };
        busy |= moves;
        if pushed {
            self.mission(el);
        }
        if !others.is_empty() {
            self.act(el, Act::Minimize(others));
        }
        self.leave();
        let Some(u) = &mut self.ui else { return };
        if popups::TRY.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let mut v = notes::sample();
            v.truncate(if win::AWAY == 0 { 1 } else { 3 });
            if win::AWAY == 0 {
                v[0].id = 0;
            }
            u.popups.add(&u.gpu, &self.shared, v);
        }
        busy |= {
            let _t = clock::timed("popups step");
            u.popups.tick(
                &u.gpu,
                &self.shared,
                dt,
                c,
                u.notes.float.open || u.notes.float.fading(),
            )
        };
        busy |= {
            let _t = clock::timed("volume step");
            u.level.tick(&u.gpu, &self.shared, dt) | u.tile.tick(&u.gpu, dt) | u.sure.tick(&u.gpu, dt, c)
        };
        if let Some(w) = u.sure.unanswered() {
            win::power_off(w == sure::What::Restart);
        }
        // What is open belongs to one of the bars or docks.
        let of = |i: Option<usize>| owner.clone().filter(|_| self.at == i);
        u.dock.peeking = u.peek.float.open && self.at.is_none();
        let n = &self.shared.cfg.notes;
        (u.bar.center, u.bar.clicks) = (n.center, (n.clock_left, n.clock_right));
        index::set(
            self.shared.worker.proxy(),
            self.shared.cfg.search.enabled && self.shared.cfg.search.files,
        );
        let d = &self.shared.cfg.dock;
        stage::set_style(d.shrink, 1.25 * self.shared.cfg.speed);
        fill::set_glide(!self.shared.cfg.reduce_motion);
        let docks = d.enabled && !self.shared.cleared()
            || self.shared.cfg.monitors.dock
                && u.extras
                    .iter()
                    .any(|e| !self.shared.snap.full.contains(&e.display.rect));
        let open = u.picker.float.open;
        let typing = open && u.picker.kind == picker::Kind::Emoji;
        let chooses = u.switch.choosing() && u.switch.float.open || u.mission.on || u.places.float.open;
        keys::choosing(chooses || open || self.lead.is_some(), typing, open && !typing);
        let own = &self.shared.cfg;
        let which = [
            (keys::Does::Windows, own.mission.enabled),
            (keys::Does::App(0, false), own.dock.enabled && own.dock.numbers),
            (keys::Does::Places, own.round && own.tiles && own.tiling.places),
            (keys::Does::Clips, own.clips.enabled),
            (keys::Does::Emoji, own.emoji.enabled),
            (keys::Does::Dock, own.dock.enabled && own.dock.keys),
            (keys::Does::Tray, own.bar.enabled && own.bar.keys),
            (keys::Does::Logo, own.bar.enabled && own.bar.logo_key),
            (keys::Does::Peek, own.no_peek),
            (keys::Does::Shot(shot::Kind::Area), own.shots.enabled && own.shots.area),
            (
                keys::Does::Shot(shot::Kind::Tools),
                own.shots.enabled && own.shots.tools,
            ),
            (
                keys::Does::Shot(shot::Kind::Front),
                own.shots.enabled && own.shots.front,
            ),
            (
                keys::Does::Shot(shot::Kind::Screen),
                own.shots.enabled && own.shots.screen,
            ),
        ];
        shot::theirs::keep_off(own.shots.enabled && own.shots.tools);
        keys::ours(self.shared.worker.proxy(), &which);
        clips::follow(self.shared.worker.proxy(), own.clips.enabled, own.clips.keep);
        // Before anything of it is given back.
        let own = &self.shared.cfg;
        let parts = [
            (guard::TASKBAR, self.taskbar.is_some()),
            (guard::START, own.start.enabled),
            (guard::QUICK, own.replaces_quick()),
            (guard::CENTER, own.notes.center),
            (guard::SHADOW, !own.shadow),
            (guard::SNAP, own.round && own.tiles),
        ];
        guard::keep(parts.iter().filter(|p| p.1).map(|p| p.0).sum());
        // Windows' Start menu needs its own search.
        win::replace_search(self.shared.cfg.search.enabled && self.shared.cfg.start.enabled);
        keys::set(
            self.shared.worker.proxy(),
            self.shared.cfg.start.enabled,
            // Over full-screen games and videos too.
            self.shared.cfg.switch.enabled,
            self.shared.cfg.notes.center,
            self.shared.cfg.replaces_quick(),
            self.shared.cfg.level.enabled,
        );
        stage::set_on(d.minimize && docks && !self.shared.cfg.reduce_motion);
        busy |= {
            let _t = clock::timed("dock step");
            u.dock
                .tick(&u.gpu, &mut self.shared, dt, on_dock, of(None) == Some(Owner::Dock))
        };
        busy |= {
            let _t = clock::timed("bar step");
            u.bar.tick(&u.gpu, &self.shared, dt, on_bar, of(None))
        };
        for (i, e) in u.extras.iter_mut().enumerate() {
            let _t = clock::timed("other monitors");
            let (own, peek) = (of(Some(i)), u.peek.float.open && self.at == Some(i));
            busy |= e.tick(&mut self.shared, dt, |b, d, sh, dt| {
                d.peeking = peek;
                let n = &sh.cfg.notes;
                (b.center, b.clicks) = (n.center, (n.clock_left, n.clock_right));
                let moves = d.tick(&u.gpu, sh, dt, c, own == Some(Owner::Dock));
                b.tick(&u.gpu, sh, dt, c, own.clone()) | moves
            });
        }
        u.going.tick();
        if let Some(s) = u.settings.take_if(|s| s.closed) {
            u.going.add(handle(&s.window), s);
        }
        self.shared.settings = u.settings.as_ref().map_or(0, |s| handle(&s.window));
        self.shared.windows.clear();
        let drawing = u.shots.edit.as_ref().map(|e| &e.window);
        let all = u.settings.iter().map(|s| &s.window).chain(drawing);
        self.shared.windows.extend(all.map(|w| handle(w)));
        let open = if u.picker.float.open {
            Some(u.picker.float.place())
        } else if u.places.float.open {
            Some(u.places.float.place())
        } else if u.control.open {
            Some(u.control.place())
        } else if u.search.open {
            Some(u.search.place())
        } else if u.notes.float.open {
            Some(u.notes.float.place())
        } else if u.switch.float.open {
            Some(u.switch.float.place())
        } else if u.peek.float.open {
            Some(u.peek.float.place())
        } else {
            owner.as_ref().map(|_| u.popup.place())
        };
        // What still fades out only matters while nothing else is open.
        let open = open.or_else(|| {
            [
                (u.control.fading(), u.control.place()),
                (u.search.fading(), u.search.place()),
                (u.notes.float.fading(), u.notes.float.place()),
                (u.peek.float.fading(), u.peek.float.place()),
                (u.places.float.fading(), u.places.float.place()),
                (u.picker.float.fading(), u.picker.float.place()),
                (u.popup.fading(), u.popup.place()),
            ]
            .into_iter()
            .find(|p| p.0)
            .map(|p| p.1)
        });
        // Over the search the menu is the second one, too.
        let over = u.popup.owner == Some(Owner::Search);
        let side = over.then(|| u.popup.place());
        let notes = u.popups.float.open.then(|| u.popups.float.place());
        let level = (u.level.float.open || u.level.float.fading()).then(|| u.level.float.place());
        let tile = u.tile.float.open.then(|| u.tile.float.place());
        let shot = &u.shots.preview.float;
        let shot = (shot.open || shot.fading()).then(|| shot.place());
        let sure = (u.sure.float.open || u.sure.float.fading()).then(|| u.sure.float.place());
        let (x, y, w, h) = u.search.place();
        let searching = (u.search.hwnd, (x, y, x + w, y + h));
        let first = [(worker::Glass::Side(0), side)]
            .into_iter()
            .filter(|_| over || u.sides.is_empty());
        let sides = u.sides.iter().zip(0..=u8::MAX).skip(usize::from(over)).map(|(s, n)| {
            let there = s.owner.is_some() || s.fading();
            (worker::Glass::Side(n), there.then(|| s.place()))
        });
        for (glass, r) in first.chain(sides).chain([
            (worker::Glass::Popup, open),
            (worker::Glass::Notes, notes),
            (worker::Glass::Level, level),
            (worker::Glass::Tile, tile),
            (worker::Glass::Sure, sure),
            (worker::Glass::Shot, shot),
        ]) {
            self.shared.worker.watch(
                glass,
                r.map_or(worker::Live::Off, |r| {
                    if glass == worker::Glass::Tile {
                        let live = self.shared.seen(r).without(u.tile.dragged());
                        // Without the dark top behind the bars it would look cut off where that ends.
                        return std::iter::once(&u.bar)
                            .chain(u.extras.iter().map(|e| &e.bar))
                            .filter_map(|b| b.dark_top())
                            .fold(live, |l, p| l.above_wallpaper(p));
                    }
                    let live = self
                        .shared
                        .behind(&skin::Skin::menus(&self.shared.cfg, self.shared.dark()), r);
                    if over && glass == worker::Glass::Side(0) {
                        live.under(searching)
                    } else {
                        live
                    }
                }),
            );
        }
        if self.checked.elapsed() > Duration::from_millis(200) {
            let _t = clock::timed("taskbar");
            self.checked = now;
            worker::set_darken(self.shared.cfg.glass.darken);
            config::set_detail(self.shared.cfg.detail);
            if accent::update(&self.shared.cfg) | skin::set_feel(self.shared.cfg.feel, self.shared.cfg.speed) {
                u.control.mark();
                u.notes.mark();
                u.dock.mark();
                for e in &mut u.extras {
                    e.dock.mark();
                }
                if let Some(s) = &mut u.settings {
                    s.next = now;
                }
            }
            {
                let (c, all) = (&self.shared.cfg, &self.shared.snap.displays);
                let ours: Vec<&win::Display> = all
                    .iter()
                    .filter(|d| d.main || u.extras.iter().any(|e| e.display.id == d.id))
                    .collect();
                if !ours.is_empty() {
                    self.sides.keep(
                        c.round,
                        c.tiles.then_some(c.tiling),
                        c.sides.unwrap_or(c.dock.gap),
                        &ours,
                    );
                }
                // Our own window isn't heard of like those of others.
                if self.shared.settings != 0 {
                    fill::heard(self.shared.settings);
                }
            }
            if self.shared.cfg.updates && now >= self.ask_at {
                self.ask_at = now + Duration::from_secs(24 * 3600);
                update::check(self.shared.worker.proxy(), false);
            }
            if self.shared.pinned && !choosing {
                u.stay_above();
            }
            let shell = guard::shell();
            // A new taskbar means Explorer was restarted: the space we had reserved is gone.
            if shell != 0
                && std::mem::replace(&mut self.shell, shell) != shell
                && win::AWAY == 0
                && self.started.elapsed() > Duration::from_secs(5)
            {
                config::log("Explorer was restarted");
                u.bar.forgotten();
                u.dock.forgotten();
                self.sides.close();
                u.bar.arrange(&u.gpu, &self.shared);
                u.dock.arrange(&u.gpu, &self.shared);
                for e in &mut u.extras {
                    e.bar.forgotten();
                    e.dock.forgotten();
                    e.update(&u.gpu, &mut self.shared, e.display.clone(), true);
                }
                if self.taskbar.is_some() {
                    win::hide_taskbar(true);
                }
            }
            u.rest(Duration::from_secs(60));
        }
        self.clock.done(busy);
        let mut wake = if busy || owner.as_ref().is_some_and(|o| *o != Owner::Search) {
            self.clock.wake()
        } else {
            now + Duration::from_millis(if u.dock.near(c) || u.extras.iter().any(|e| e.dock.near(c)) {
                12
            } else {
                40
            })
        };
        if let Some(s) = &mut u.settings {
            if s.next <= now {
                s.draw(&u.gpu, &mut self.shared);
            }
            wake = wake.min(s.next);
        }
        if admin::leaving() {
            config::log("another copy takes over, with other rights");
            return el.exit();
        }
        if self.unsaved.is_some_and(|t| t.elapsed() > Duration::from_millis(600)) {
            self.unsaved = None;
            self.shared.cfg.save();
        }
        for t in [u.search.wake(), u.shots.next(), u.going.next(), self.shot_at]
            .into_iter()
            .flatten()
        {
            wake = wake.min(t);
        }
        el.set_control_flow(ControlFlow::WaitUntil(wake));
        for a in [found, chosen].into_iter().flatten() {
            self.act(el, a);
        }
    }
}

/// The parts of Windows that ours take the place of. Anybody may call this, however mac larp ended.
fn give_windows_back() {
    win::hide_start(false);
    win::give_search_back();
    win::give_switcher_back();
    win::give_quick_back();
    win::hide_center(false);
    win::give_snap_back();
    win::give_shadow_back();
    win::hide_notices(false);
}
/// What Windows keeps even when the PC is switched off; `by` only what that copy of us changed.
fn give_settings_back(by: Option<u32>) {
    banners::on(by);
    system::end_quiet();
    shot::theirs::give_back(by);
}
/// Everything at once, for the uninstaller and for signing out: nobody else may be left to do it.
fn give_all_back() {
    if win::AWAY == 0 {
        guard::stop();
        give_windows_back();
        win::restore_taskbar(win::users_autohide());
        give_settings_back(None);
        system::undim();
    }
}

/// The helper's whole life: waits for mac larp to end and tidies up after it.
fn helper_run(pid: u32, what: Option<&str>) {
    let from = Instant::now();
    let code = win::wait_for(pid);
    give_windows_back();
    if what != Some("-") {
        return win::restore_taskbar(what == Some("1"));
    }
    // Something that goes wrong right at the start would only go wrong again.
    let again =
        code.is_some_and(win::crashed) && from.elapsed() > Duration::from_secs(if win::AWAY == 0 { 60 } else { 5 });
    give_settings_back(Some(pid));
    // A dimmed display stays dimmed: the new one knows what it was before.
    if !again {
        return system::undim();
    }
    config::log("starting again after a crash");
    // The other helper brings the taskbar back first.
    std::thread::sleep(Duration::from_millis(1500));
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--watchdog") {
        if let Some(pid) = args.get(2).and_then(|p| p.parse().ok()) {
            helper_run(pid, args.get(3).map(String::as_str));
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some(login::MAKE) {
        if let Some(user) = args.get(2) {
            login::make_for(user);
        }
        return;
    }
    if admin::takes_over(&args) {
        return;
    }
    let Some(instance) = win::single_instance() else {
        return;
    };
    // Only when no other copy runs: it still needs what this gives back.
    if args.get(1).map(String::as_str) == Some("--restore") {
        return give_all_back();
    }
    std::panic::set_hook(Box::new(|e| {
        config::log(&format!(
            "crashed in {}: {e}",
            std::thread::current().name().unwrap_or("a background thread")
        ))
    }));
    let el = EventLoop::<Event>::with_user_event().build().expect("event loop");
    if win::AWAY == 0 {
        if args.get(1).map(String::as_str) == Some(login::ARG) {
            login::wait_for_the_desktop();
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(30));
                win::usual_priority();
            });
        }
        win::rename_login_item();
        login::from_the_list();
        // What an earlier version read off the screen.
        let _ = std::fs::remove_file(config::path().with_file_name("menus.json"));
        std::thread::spawn(update::tidy);
        win::hear_everybody();
    }
    let cfg = Config::load();
    let worker = Worker::start(el.create_proxy(), instance);
    let system = system::start(el.create_proxy());
    let links = links::start(el.create_proxy());
    let mut app = Main {
        shared: Shared {
            cfg: cfg.clone(),
            snap: Default::default(),
            apps: vec![],
            icons: Default::default(),
            worker,
            settings: 0,
            windows: vec![],
            system,
            links,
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
        applied: cfg,
        unsaved: None,
        clock: clock::Clock::new(),
        taskbar: None,
        shell: 0,
        started: Instant::now(),
        checked: Instant::now(),
        open_settings: args.iter().any(|a| a == "--settings"),
        at: None,
        inside: None,
        sort: true,
        walls: vec![],
        homes: Default::default(),
        taps: Default::default(),
        shot_at: None,
        follows: false,
        front: String::new(),
        lead: None,
        ask_at: Instant::now() + Duration::from_secs(20),
        sides: Default::default(),
    };
    if let Err(e) = el.run_app(&mut app) {
        config::log(&format!("stopped: {e}"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_crashes_count_as_crashes() {
        use crate::win::crashed;
        assert!([101, 0xC000_0005, 0xC000_0409].into_iter().all(crashed));
        // Closed, End Task, Stop-Process, Ctrl+C.
        assert!(![0, 1, u32::MAX, 0xC000_013A].into_iter().any(crashed));
    }
}
