// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Screenshots, in the place of Windows' Snipping Tool. The screen is read the moment a shortcut is pressed, and what is
//! chosen then is a part of that picture: an area, a window or a whole screen. It is copied and, if the settings say so,
//! saved at once; a preview in the corner opens it for drawing.
//!
//! `pick` is the choosing, `cover` what the monitors show meanwhile, `tools` the toolbar, `screen` reads the screen,
//! `keep` writes files and the clipboard, `preview` and `edit` come after that, with `marks` for what is drawn, and
//! `theirs` is the setting of Windows that is in the way.
mod cover;
pub mod edit;
mod keep;
mod marks;
pub mod pick;
mod pointer;
pub mod preview;
pub mod screen;
pub mod theirs;
pub mod tools;

use crate::config::{ShotsCfg, log};
use crate::dock::Shared;
use crate::gpu::Gpu;
use crate::win;
use crate::worker::Event;
use cover::Cover;
use edit::{Editor, End};
use pick::{Area, Done, Key, Mode, Pick, Shape, Target, holds};
use preview::{Preview, Wish};
use screen::Picture;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tools::{Hit, Tools};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// What the shortcuts begin.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Win + Shift + S.
    Area,
    /// Print Screen.
    Tools,
    /// Alt + Print Screen, the window in front.
    Front,
    /// Win + Print Screen, all of the screen the mouse is on.
    Screen,
}

/// A finished screenshot. It is kept as a file is, which takes much less memory than its pixels.
pub struct Taken {
    png: Vec<u8>,
    size: (u32, u32),
    /// As large as the preview shows it.
    small: egui::ColorImage,
    file: Option<PathBuf>,
    /// The monitor it is from, and how large things are there.
    on: (Area, f32),
}
/// What other threads found out.
#[derive(Clone)]
pub enum News {
    /// What can be seen of a window that wasn't known, for the choosing with this number.
    Known(u32, isize, Option<Target>),
    Taken(Arc<Taken>),
    /// A mouse button went down here, whatever is there.
    Clicked(Spot),
}

/// Who had the keyboard before the choosing began, and when that was over.
static COVERED: Mutex<(isize, Option<Instant>)> = Mutex::new((0, None));
/// The window in front; while something is chosen, the one that was before: ours cover the screen, but are no app.
pub fn behind(front: isize) -> isize {
    let c = *COVERED.lock().unwrap();
    if counts(c) && win::is_ours(front) { c.0 } else { front }
}
/// Windows takes a moment to put the one before in front again.
fn counts((before, over): (isize, Option<Instant>)) -> bool {
    before != 0 && over.is_none_or(|t| t.elapsed().as_millis() < 500)
}

/// While something is chosen.
struct Now {
    pick: Pick,
    all: Picture,
    /// Whether one of ours has had the keyboard; losing it after that ends this.
    ours: bool,
    /// Who had it before.
    before: isize,
}
/// Chosen, but only taken later.
struct Later {
    what: Done,
    on: (Area, f32),
    at: Instant,
}

/// Makes a window of ours with this title.
pub type Make<'a> = &'a mut dyn FnMut(&str) -> (Arc<Window>, isize);

pub struct Shots {
    covers: Vec<Cover>,
    /// So many of them are in use.
    used: usize,
    now: Option<Now>,
    /// How often something was chosen.
    count: u32,
    later: Option<Later>,
    pub tools: Tools,
    pub preview: Preview,
    pub edit: Option<Editor>,
    /// It was taken over a full-screen app, and the preview waits for the menu bar and the dock.
    full: bool,
    waits: Option<(Arc<Taken>, Instant)>,
    /// Our menu bars and where they can be seen, and the shades behind them, which are nowhere.
    pub bars: Vec<(isize, Option<Area>)>,
    /// Clicks anywhere are told about for as long as this is true.
    hears: Option<Arc<AtomicBool>>,
    going: crate::going::Going,
}

impl Shots {
    pub fn new(gpu: &Gpu, make: Make) -> Self {
        Self {
            covers: vec![],
            used: 0,
            now: None,
            count: 0,
            later: None,
            tools: Tools::new(gpu, make("mac larp Screenshot Tools")),
            preview: Preview::new(gpu, make("mac larp Screenshot")),
            edit: None,
            full: false,
            waits: None,
            bars: vec![],
            hears: None,
            going: Default::default(),
        }
    }
    /// Something is being chosen: nothing else of ours may get in the way.
    pub fn choosing(&self) -> bool {
        self.now.is_some()
    }
    /// Reads the screen and lets something of it be chosen, or takes it at once.
    pub fn begin(&mut self, el: &ActiveEventLoop, gpu: &Gpu, sh: &Shared, kind: Kind, make: Make) {
        if self.now.is_some() {
            return;
        }
        self.later = None;
        self.tools.close();
        let since = Instant::now();
        let screens = monitors(sh);
        let areas: Vec<Area> = screens.iter().map(|s| s.0).collect();
        let all = match screen::picture(&areas) {
            Ok(p) => p,
            Err(e) => return log(&format!("no screenshot, the screen can't be read: {e}")),
        };
        let read = since.elapsed();
        let raw = win::foreground();
        let front = crate::search::in_front(raw);
        self.full = sh.snap.fullscreen;
        let targets = self.targets(&areas);
        let at = win::cursor();
        let on = screens.iter().position(|s| holds(s.0, at)).unwrap_or(0);
        let Some(&here) = screens.get(on) else { return };
        match kind {
            Kind::Screen => return self.take(sh, all, Done::Area(here.0), targets, here),
            Kind::Front => {
                // The desktop is no window; then it is all of the screen.
                let t = targets.iter().find(|t| t.window != 0 && t.window == front);
                let what = t.map_or(Done::Area(here.0), |t| Done::Window(t.clone(), true));
                let on = t.map_or(here, |t| on_of(&screens, t.area));
                return self.take(sh, all, what, targets, on);
            }
            Kind::Area | Kind::Tools => {}
        }
        self.count += 1;
        let mode = if kind == Kind::Tools {
            self.tools.mode
        } else {
            Mode::Area
        };
        let pick = Pick::new(at, mode, areas, targets);
        while self.covers.len() < screens.len() {
            self.covers.push(Cover::new(gpu, make("mac larp Screenshot: choosing")));
        }
        self.used = screens.len();
        for (c, s) in self.covers.iter_mut().zip(&screens) {
            c.take(gpu, &all, *s);
            c.point(el, mode == Mode::Area);
            c.paint(gpu, &pick);
        }
        self.look(sh.worker.proxy(), &pick.targets);
        for c in &self.covers[..self.used] {
            c.show(gpu);
        }
        // Over a full-screen app the bar holds the keyboard for it.
        let before = if sh.pinned { raw } else { front };
        *COVERED.lock().unwrap() = (before, None);
        if win::AWAY == 0 {
            win::take_keyboard(self.covers[on].hwnd);
        }
        self.now = Some(Now {
            pick,
            all,
            ours: false,
            before,
        });
        if kind == Kind::Tools {
            self.tools.open(gpu, sh, here);
        } else {
            self.tools.wait = 0;
        }
        crate::config::detail(|| format!("a screenshot: read in {read:?}, there after {:?}", since.elapsed()));
    }
    /// Everything that can be chosen, without what is only there for screenshots.
    fn targets(&self, areas: &[Area]) -> Vec<Target> {
        let mut not = vec![self.preview.float.hwnd, self.tools.float.hwnd];
        not.extend(self.covers.iter().map(|c| c.hwnd));
        let mut all = screen::windows(areas, &not);
        screen::bars(&mut all, &self.bars);
        all
    }
    /// Finds out what can be seen of those that let clicks through, while the choosing goes on already.
    fn look(&self, proxy: &EventLoopProxy<Event>, all: &[Target]) {
        let unknown: Vec<Target> = all.iter().filter(|t| t.shape == Shape::Unknown).cloned().collect();
        if unknown.is_empty() {
            return;
        }
        let (proxy, count) = (proxy.clone(), self.count);
        std::thread::spawn(move || {
            let reader = screen::Reader::new().ok();
            for t in unknown {
                let d = reader.as_ref().and_then(|r| screen::drawn(r, &t));
                let _ = proxy.send_event(Event::Shot(News::Known(count, t.window, d)));
            }
        });
    }
    fn uncover(&mut self) {
        self.covers[..self.used].iter_mut().for_each(Cover::hide);
        self.used = 0;
        self.tools.close();
    }
    fn finish(&mut self, gpu: &Gpu, sh: &Shared, done: Done, back: bool) {
        let Some(n) = self.now.take() else { return };
        // First, or whatever Windows finds below ours would be in front for a moment.
        if back && n.before != 0 && win::AWAY == 0 {
            if sh.pinned && win::is_ours(n.before) {
                win::take_keyboard(n.before);
            } else {
                win::bring_front(n.before);
            }
        }
        COVERED.lock().unwrap().1 = Some(Instant::now());
        self.uncover();
        let screens = monitors(sh);
        let on = match &done {
            Done::Cancelled => return,
            Done::Area(a) => on_of(&screens, *a),
            Done::Window(t, _) => on_of(&screens, t.area),
        };
        if self.tools.wait > 0 {
            let at = Instant::now() + Duration::from_secs(self.tools.wait as u64);
            self.tools.count(gpu, sh, on, self.tools.wait as u32);
            self.later = Some(Later { what: done, on, at });
            return;
        }
        self.take(sh, n.all, done, n.pick.targets, on);
    }
    /// Making the file takes a moment, which nobody has to wait for.
    fn take(&self, sh: &Shared, all: Picture, what: Done, targets: Vec<Target>, on: (Area, f32)) {
        let (cfg, proxy, since) = (sh.cfg.shots.clone(), sh.worker.proxy().clone(), Instant::now());
        std::thread::spawn(move || {
            let Some(p) = made(&all, &what, &targets, on.1, cfg.shadow) else {
                return log("no screenshot: there was nothing to take");
            };
            drop(all);
            keep_it(&p, None, cfg.save, &cfg, on, &proxy);
            crate::config::detail(|| format!("a screenshot of {:?} was done after {:?}", p.size(), since.elapsed()));
        });
    }
    /// The wait is over: what was chosen is taken as it is now.
    fn take_now(&mut self, sh: &Shared) {
        let Some(l) = self.later.take() else { return };
        self.tools.close();
        self.full = sh.snap.fullscreen;
        let areas: Vec<Area> = monitors(sh).iter().map(|s| s.0).collect();
        let targets = self.targets(&areas);
        let what = match l.what {
            Done::Window(t, shadow) if t.window != 0 => {
                let Some(now) = targets.iter().find(|n| n.window == t.window) else {
                    return log("no screenshot: the window is gone");
                };
                Done::Window(now.clone(), shadow)
            }
            w => w,
        };
        match screen::picture(&areas) {
            Ok(all) => self.take(sh, all, what, targets, l.on),
            Err(e) => log(&format!("no screenshot, the screen can't be read: {e}")),
        }
    }
    pub fn news(&mut self, sh: &Shared, n: News) {
        match n {
            News::Known(count, window, t) if count == self.count => {
                if let Some(n) = &mut self.now {
                    n.pick.known(window, t);
                    self.stale();
                }
            }
            News::Known(..) => {}
            News::Taken(t) if sh.cfg.shots.preview => self.waits = Some((t, Instant::now())),
            News::Taken(_) => {}
            // Over a full-screen app it goes, and is saved, once one is back in there.
            News::Clicked(at) => {
                let p = &mut self.preview;
                let stays = sh.cfg.shots.seconds > 0 || p.full || self.now.is_some();
                if !stays && p.float.open && !p.float.pane().contains(p.float.at(at)) {
                    p.close();
                }
            }
        }
    }
    /// The menu bar and the dock are wanted for the preview.
    pub fn wants_bars(&self, sh: &Shared) -> bool {
        self.waits.is_some() && self.full && sh.snap.fullscreen && !sh.pinned
    }
    fn stale(&mut self) {
        self.covers[..self.used].iter_mut().for_each(|c| c.stale = true);
    }

    /// Whether this window is one of these.
    pub fn owns(&self, id: WindowId) -> bool {
        self.covers.iter().any(|c| c.window.id() == id)
            || [&self.tools.float, &self.preview.float]
                .iter()
                .any(|f| f.window.id() == id)
            || self.edit.as_ref().is_some_and(|e| e.window.id() == id)
    }
    /// `c` is where the mouse is.
    pub fn input(&mut self, el: &ActiveEventLoop, gpu: &Gpu, sh: &mut Shared, id: WindowId, e: WindowEvent, c: Spot) {
        if let Some(ed) = self.edit.as_mut().filter(|ed| ed.window.id() == id) {
            return ed.event(&e);
        }
        let click = match e {
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => Some(state == ElementState::Pressed),
            _ => None,
        };
        if id == self.preview.float.window.id() {
            let wish = match click {
                Some(true) => {
                    self.preview.press(c);
                    None
                }
                Some(false) => self.preview.release(c),
                None if matches!(e, WindowEvent::CursorMoved { .. }) => self.preview.moved(c),
                None => None,
            };
            if let Some(w) = wish {
                self.does(el, gpu, w);
            }
            return;
        }
        if id == self.tools.float.window.id() {
            if click == Some(true) {
                self.tools.press(c);
            } else if click == Some(false) && self.tools.release() {
                match self.tools.click(sh, c) {
                    Some(Hit::Close) => self.finish(gpu, sh, Done::Cancelled, true),
                    Some(Hit::Mode(m)) => {
                        if let Some(n) = &mut self.now {
                            n.pick.mode = m;
                        }
                        self.point(el);
                    }
                    _ => {}
                }
            }
            return;
        }
        let Some(n) = &mut self.now else { return };
        let mode = n.pick.mode;
        let done = match e {
            WindowEvent::CursorMoved { .. } => {
                n.pick.moved(c);
                None
            }
            WindowEvent::MouseInput { state, button, .. } => {
                n.pick.moved(c);
                match (button, state) {
                    (MouseButton::Left, ElementState::Pressed) => {
                        n.pick.pressed();
                        None
                    }
                    (MouseButton::Left, _) => n.pick.released(),
                    (MouseButton::Right, ElementState::Pressed) => Some(Done::Cancelled),
                    _ => None,
                }
            }
            WindowEvent::KeyboardInput {
                event, is_synthetic, ..
            } => {
                let k = match event.physical_key {
                    PhysicalKey::Code(KeyCode::Space) => Key::Space,
                    PhysicalKey::Code(KeyCode::ShiftLeft | KeyCode::ShiftRight) => Key::Shift,
                    PhysicalKey::Code(KeyCode::AltLeft | KeyCode::AltRight) => Key::Alt,
                    PhysicalKey::Code(KeyCode::Escape) => Key::Escape,
                    _ => return,
                };
                // Those of the shortcut are still held when this begins, and only count once they are pressed anew.
                let held = matches!(k, Key::Alt | Key::Shift) && event.repeat;
                if event.state.is_pressed() && (is_synthetic || held) {
                    return;
                }
                n.pick.key(k, event.state.is_pressed())
            }
            WindowEvent::CloseRequested => Some(Done::Cancelled),
            _ => return,
        };
        if n.pick.mode != mode {
            self.tools.mode = n.pick.mode;
            self.tools.float.dirty = true;
            self.point(el);
        }
        match done {
            Some(d) => self.finish(gpu, sh, d, true),
            None => self.stale(),
        }
    }
    fn point(&mut self, el: &ActiveEventLoop) {
        let Some(n) = &self.now else { return };
        let area = n.pick.mode == Mode::Area;
        self.covers[..self.used].iter_mut().for_each(|c| c.point(el, area));
        self.stale();
    }
    /// A click on the preview, or a drag from it.
    fn does(&mut self, el: &ActiveEventLoop, gpu: &Gpu, wish: Wish) {
        let Some(t) = self.preview.taken() else { return };
        match wish {
            Wish::Close => self.preview.close(),
            Wish::Edit => {
                self.preview.close();
                self.open_editor(el, gpu, &t);
            }
            Wish::Drag => {
                let Some(file) = t.file.clone().or_else(|| lent(&t.png)) else {
                    return;
                };
                if win::drag_file(self.preview.float.hwnd, &file) {
                    self.preview.close();
                }
            }
        }
    }
    fn open_editor(&mut self, el: &ActiveEventLoop, gpu: &Gpu, t: &Taken) {
        let Some(p) = Picture::from_png(&t.png) else {
            return log("the screenshot can't be opened for drawing");
        };
        let (screen, z) = t.on;
        let (x, y, w, h) = Editor::place(t.size, win::free_part(screen), z);
        let a = Window::default_attributes()
            .with_title("Screenshot")
            .with_position(winit::dpi::PhysicalPosition::new(x + win::AWAY, y))
            .with_inner_size(winit::dpi::PhysicalSize::new(w, h))
            .with_active(win::AWAY == 0)
            .with_resizable(false)
            .with_decorations(false);
        #[cfg(windows)]
        let a = {
            use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
            a.with_undecorated_shadow(true)
                .with_corner_preference(CornerPreference::Round)
        };
        let window = match el.create_window(a) {
            Ok(w) => Arc::new(w),
            Err(e) => return log(&format!("no window for drawing: {e}")),
        };
        let h = crate::handle(&window);
        #[cfg(feature = "offscreen")]
        win::never_in_front(h);
        if self.preview.full {
            // Above the full-screen app.
            win::stay_on_top(h);
        }
        if win::AWAY == 0 {
            win::take_keyboard(h);
        }
        self.edit = Some(Editor::new(gpu, window, p, t.file.clone(), z));
    }
    /// One went back to the full-screen app without looking at the preview: the picture isn't lost, it is saved.
    pub fn ignored(&mut self, sh: &Shared) {
        let Some(t) = self
            .preview
            .taken()
            .filter(|_| self.preview.full && self.preview.float.open)
        else {
            return;
        };
        self.preview.close();
        if t.file.is_none() {
            let cfg = sh.cfg.shots.clone();
            std::thread::spawn(move || write(&t.png, None, &cfg));
        }
    }

    /// `docks` are the upper left corners of those that can be seen. True while anything moves.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: Spot, docks: &[Spot]) -> bool {
        let front = win::foreground();
        if let Some(n) = &mut self.now {
            let on_it = self.covers[..self.used].iter().any(|c| c.hwnd == front);
            n.ours |= on_it;
            // Something else came to the front, such as with Alt + Tab: whoever wanted a picture has gone on.
            if n.ours && !on_it && front != 0 && win::AWAY == 0 {
                self.finish(gpu, sh, Done::Cancelled, false);
            }
        }
        if let Some(n) = &self.now {
            for c in self.covers[..self.used].iter_mut().filter(|c| c.stale) {
                c.paint(gpu, &n.pick);
            }
        }
        if let Some(l) = &self.later {
            let left = l.at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.take_now(sh);
            } else {
                self.tools.count(gpu, sh, l.on, left.as_secs_f32().ceil() as u32);
            }
        }
        // The bar and the dock come first, for they say where there is room.
        let ready = |since: &Instant| {
            !self.full || sh.pinned && since.elapsed().as_millis() > 60 || since.elapsed().as_millis() > 1200
        };
        if let Some((t, _)) = self.waits.take_if(|w| ready(&w.1)) {
            let full = self.full && sh.pinned;
            let floor = docks.iter().find(|d| holds(t.on.0, **d)).map(|d| d.1);
            self.preview.open(gpu, sh, t.clone(), floor, full);
        }
        let mut busy = self.now.is_some() || self.later.is_some() || self.waits.is_some();
        if let Some(n) = &self.now {
            self.tools.drag(gpu, c, &n.all);
        }
        busy |= self.tools.tick(gpu, dt, c);
        busy |= self.preview.tick(gpu, dt, c, sh.cfg.shots.seconds);
        self.hear(sh);
        self.going.tick();
        self.edited(gpu, sh);
        busy
    }
    /// Without a time of its own the preview goes with a click on anything else. Those are only heard of while it waits.
    fn hear(&mut self, sh: &Shared) {
        let waits = self.preview.float.open && !self.preview.full && sh.cfg.shots.seconds == 0;
        if waits == self.hears.is_some() || win::AWAY != 0 {
            return;
        }
        if let Some(h) = self.hears.take() {
            return h.store(false, Relaxed);
        }
        let (on, proxy) = (Arc::new(AtomicBool::new(true)), sh.worker.proxy().clone());
        self.hears = Some(on.clone());
        std::thread::spawn(move || {
            let mut was = true;
            while on.load(Relaxed) {
                let down = win::mouse_down();
                if down && !was {
                    let _ = proxy.send_event(Event::Shot(News::Clicked(win::cursor())));
                }
                was = down;
                std::thread::sleep(Duration::from_millis(15));
            }
        });
    }
    fn edited(&mut self, gpu: &Gpu, sh: &Shared) {
        let Some(ed) = &mut self.edit else { return };
        if std::mem::take(&mut ed.copy)
            && let Some(p) = ed.result(gpu)
        {
            let cfg = sh.cfg.shots.clone();
            std::thread::spawn(move || copy_and_save(&p, None, false, &cfg));
        }
        let Some(end) = ed.end else {
            if ed.next <= Instant::now() {
                ed.draw(gpu, sh.dark(), sh.cfg.shots.save);
            }
            return;
        };
        if let End::Done { save } = end {
            match ed.result(gpu) {
                Some(p) => {
                    let (file, cfg) = (ed.file.take(), sh.cfg.shots.clone());
                    std::thread::spawn(move || {
                        copy_and_save(&p, file, save || cfg.save, &cfg);
                    });
                }
                None => log("what was drawn on the screenshot is lost: the graphics card can't make it"),
            }
        }
        if let Some(e) = self.edit.take() {
            self.going.add(crate::handle(&e.window), e);
        }
    }
    /// When the window for drawing wants to be drawn again, or one that is closed can go.
    pub fn next(&self) -> Option<Instant> {
        let draws = self.edit.as_ref().map(|e| e.next);
        draws.into_iter().chain(self.going.next()).min()
    }
    pub fn rest(&mut self, gpu: &Gpu, after: Duration) {
        self.covers.iter_mut().for_each(|c| c.rest(gpu, after));
        self.tools.float.rest(gpu, after);
        self.preview.float.rest(gpu, after);
    }
    pub fn stay_above(&self) {
        if self.preview.float.open {
            win::stay_on_top(self.preview.float.hwnd);
        }
    }
}
/// A point of the screen.
pub type Spot = (i32, i32);

/// Every monitor and how large things are there.
fn monitors(sh: &Shared) -> Vec<(Area, f32)> {
    let one = || {
        let s = win::spot_of(sh.snap.screen);
        vec![(sh.snap.screen, s.scale)]
    };
    let v: Vec<_> = sh.snap.displays.iter().map(|d| (d.rect, d.spot().scale)).collect();
    if v.is_empty() { one() } else { v }
}
/// The one the middle of this lies on.
fn on_of(screens: &[(Area, f32)], a: Area) -> (Area, f32) {
    let mid = ((a.0 + a.2) / 2, (a.1 + a.3) / 2);
    let on = screens.iter().find(|s| holds(s.0, mid)).or(screens.first());
    on.copied().unwrap_or((a, 1.0))
}

/// What was chosen, cut out of the picture.
fn made(all: &Picture, what: &Done, targets: &[Target], z: f32, shadows: bool) -> Option<Picture> {
    match what {
        Done::Area(a) => all.part(*a),
        Done::Window(t, shadow) => {
            let found = (t.shape == Shape::Unknown)
                .then(|| screen::drawn(&screen::Reader::new().ok()?, t))
                .flatten();
            let t = found.as_ref().unwrap_or(t);
            let p = screen::window(all, t, targets)?;
            // The desktop, and a window that fills a monitor, have none.
            let whole = t.window == 0 || t.round == 0;
            Some(if *shadow && shadows && !whole {
                keep::shadow(&p, z)
            } else {
                p
            })
        }
        Done::Cancelled => None,
    }
}
/// Copies a new screenshot, saves it if that is wanted, and tells of it.
fn keep_it(
    p: &Picture,
    file: Option<PathBuf>,
    save: bool,
    cfg: &ShotsCfg,
    on: (Area, f32),
    proxy: &EventLoopProxy<Event>,
) {
    let Some((png, file)) = copy_and_save(p, file, save, cfg) else {
        return;
    };
    let small = edit::scaled(p.clone(), Preview::pixels(p.size(), on.1));
    let t = Taken {
        png,
        size: p.size(),
        small,
        file,
        on,
    };
    let _ = proxy.send_event(Event::Shot(News::Taken(Arc::new(t))));
}
fn copy_and_save(p: &Picture, file: Option<PathBuf>, save: bool, cfg: &ShotsCfg) -> Option<(Vec<u8>, Option<PathBuf>)> {
    let png = match keep::png(p) {
        Ok(b) => b,
        Err(e) => {
            log(&format!("no screenshot: {e}"));
            return None;
        }
    };
    if let Err(e) = keep::copy(p, &png) {
        log(&format!("the screenshot isn't on the clipboard: {e}"));
    }
    let file = if save || file.is_some() {
        write(&png, file, cfg)
    } else {
        None
    };
    Some((png, file))
}
/// Into its file, or a new one in the folder from the settings.
fn write(png: &[u8], file: Option<PathBuf>, cfg: &ShotsCfg) -> Option<PathBuf> {
    if win::AWAY != 0 {
        println!("would save a screenshot");
        return Some(std::env::temp_dir().join("a screenshot.png"));
    }
    let done = match file {
        Some(f) => keep::replace(png, &f).map(|_| f),
        None => match keep::folder(cfg.folder.as_deref()) {
            Some(f) => keep::save(png, &f, chrono::Local::now()),
            None => Err(std::io::ErrorKind::NotFound.into()),
        },
    };
    done.inspect_err(|e| {
        log(&format!("a screenshot wasn't saved: {e}"));
        win::complain(
            0,
            "mac larp couldn't save the screenshot. Choose another folder in the settings, under Screenshots.",
        );
    })
    .ok()
}

/// Where files are that only exist to be dragged into an app.
fn lending() -> PathBuf {
    std::env::temp_dir().join("mac larp screenshots")
}
fn lent(png: &[u8]) -> Option<PathBuf> {
    if win::AWAY != 0 {
        return Some(lending().join("a screenshot.png"));
    }
    keep::save(png, &lending(), chrono::Local::now())
        .inspect_err(|e| log(&format!("the screenshot can't be dragged: {e}")))
        .ok()
}
/// Those of the last time have long been read.
pub fn tidy_up() {
    if win::AWAY == 0 {
        let _ = std::fs::remove_dir_all(lending());
    }
}
/// The folder files go to, for the settings.
pub fn folder(cfg: &ShotsCfg) -> String {
    keep::folder(cfg.folder.as_deref()).map_or(String::new(), |f: PathBuf| Path::new(&f).display().to_string())
}
/// For the full test.
#[cfg(feature = "offscreen")]
impl Shots {
    pub fn covering(&self) -> Vec<isize> {
        self.covers[..self.used].iter().map(|c| c.hwnd).collect()
    }
    pub fn counts_down(&self) -> bool {
        self.later.is_some()
    }
    pub fn key(&mut self, gpu: &Gpu, sh: &Shared, k: Key) {
        let done = self.now.as_mut().and_then(|n| n.pick.key(k, true));
        if let Some(n) = &mut self.now {
            n.pick.key(k, false);
        }
        self.stale();
        if let Some(d) = done {
            self.finish(gpu, sh, d, true);
        }
    }
}
#[cfg(feature = "offscreen")]
impl Taken {
    pub fn picture(&self) -> image::RgbaImage {
        image::load_from_memory(&self.png).unwrap().into_rgba8()
    }
    pub fn is_saved(&self) -> bool {
        self.file.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_app_before_counts_until_it_is_in_front_again() {
        let ago = |ms| Instant::now().checked_sub(Duration::from_millis(ms));
        assert!(counts((7, None)) && counts((7, ago(100))));
        assert!(!counts((7, ago(900))) && !counts((0, None)));
    }
}
