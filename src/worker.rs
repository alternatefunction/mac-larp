// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Background threads: watching windows and status, loading icons and wallpaper, live capture.
//! The UI thread never waits on the shell.
use crate::config::Art;
use crate::win::{self, App, Status, Win};
use egui::ColorImage;
use image::{RgbaImage, imageops};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    pub windows: Vec<Win>,
    /// What else lies between them; only glass shows it.
    pub pieces: Vec<win::Piece>,
    pub foreground: isize,
    pub fullscreen: bool,
    /// The monitors a game or video covers.
    pub full: Vec<Area>,
    pub displays: Vec<win::Display>,
    pub status: Status,
    pub dark: bool,
    pub screen: (i32, i32, i32, i32),
}

/// Left, top, right and bottom.
pub type Area = (i32, i32, i32, i32);
fn shared(a: Area, b: Area) -> i64 {
    ((a.2.min(b.2) - a.0.max(b.0)).max(0) as i64) * ((a.3.min(b.3) - a.1.max(b.1)).max(0) as i64)
}
/// The monitors whose foremost window of any size covers them completely.
fn full(displays: &[win::Display], windows: &[Win], fills: impl Fn(isize, Area) -> bool) -> Vec<Area> {
    displays
        .iter()
        .map(|d| d.rect)
        .filter(|r| {
            // A small one that stays on top, like a player in a corner, says nothing.
            let large = |w: &&Win| w.frame.is_some_and(|f| shared(f, *r) * 5 > shared(*r, *r) * 2);
            windows
                .iter()
                .filter(large)
                .min_by_key(|w| w.z)
                .is_some_and(|w| fills(w.hwnd, *r))
        })
        .collect()
}

impl Snapshot {
    /// The monitor most of a window is on.
    pub fn home(&self, f: Area) -> Area {
        self.displays
            .iter()
            .map(|d| d.rect)
            .max_by_key(|r| shared(*r, f))
            .filter(|r| shared(*r, f) > 0)
            .or(self.displays.first().map(|d| d.rect))
            .unwrap_or(self.screen)
    }
    /// An app that has the whole monitor and lies behind this part of it, whatever is in front.
    pub fn whole_behind(&self, area: Area) -> Option<Place> {
        let (f, s) = (*self.over(area).first()?, self.screen);
        // One that is in front itself and no full-screen app is just large.
        (f.0 != self.foreground && win::spans(f.1, s)).then_some(f)
    }
    /// A window reaches into this part of the screen (left, top, right, bottom). A maximized
    /// one always does, unless the space was reserved.
    pub fn covers(&self, area: (i32, i32, i32, i32)) -> bool {
        !self.over(area).is_empty()
    }
    /// The windows that do, from the back to the front, without those another one hides there.
    pub fn over(&self, area: Area) -> Vec<Place> {
        stacked(self.places().collect(), area)
    }
    /// The same with everything else that is on the screen there.
    pub fn over_all(&self, area: Area) -> Vec<Place> {
        let pieces = self.pieces.iter().map(|p| (p.z, (p.hwnd, p.frame)));
        stacked(self.places().chain(pieces).collect(), area)
    }
    fn places(&self) -> impl Iterator<Item = (usize, Place)> {
        self.windows.iter().filter_map(|w| Some((w.z, (w.hwnd, w.frame?))))
    }
}
/// Those of these windows that are in an area, from the back to the front, without what is hidden there.
fn stacked(mut v: Vec<(usize, Place)>, a: Area) -> Vec<Place> {
    v.retain(|(_, (_, f))| f.0 < a.2 && f.2 > a.0 && f.1 < a.3 && f.3 > a.1);
    v.sort_by_key(|w| w.0);
    let full = v
        .iter()
        .position(|(_, (_, f))| f.0 <= a.0 && f.1 <= a.1 && f.2 >= a.2 && f.3 >= a.3);
    v.truncate(full.map_or(v.len(), |i| i + 1));
    v.into_iter().rev().map(|w| w.1).collect()
}

/// A window and its frame.
pub type Place = (isize, (i32, i32, i32, i32));

/// Puts one more window among those over an area, right behind the first of `above`.
pub fn among(mut w: Vec<Place>, new: Place, above: &[isize], a: Area) -> Vec<Place> {
    let full = |f: Area| f.0 <= a.0 && f.1 <= a.1 && f.2 >= a.2 && f.3 >= a.3;
    let at = w.iter().position(|p| above.contains(&p.0)).unwrap_or(w.len());
    // One in front of it that covers everything hides it.
    if w[at..].iter().any(|p| full(p.1)) {
        return w;
    }
    w.insert(at, new);
    if full(new.1) {
        w.drain(..at);
    }
    w
}

/// What is behind a piece of glass, red first; None when the still wallpaper is all there is.
pub type Picture = Option<Arc<Vec<u8>>>;
/// What the live backdrop copies right now. The dock itself must never be in it, and it can't be
/// kept out of a copy of the screen without vanishing from everyone's screenshots too.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Live {
    #[default]
    Off,
    /// Part of the wallpaper: left, top, width and height.
    Wallpaper((i32, i32, i32, i32)),
    /// The same with these windows over it, from the back to the front.
    Windows((i32, i32, i32, i32), Vec<Place>),
    /// Part of a moving wallpaper now and then, only to know how bright it is there.
    Glance((i32, i32, i32, i32)),
}

impl Live {
    /// The same with one of our own windows between the wallpaper and all others.
    pub fn above_wallpaper(self, p: Place) -> Self {
        let apart = |r: (i32, i32, i32, i32), f: Area| f.0 >= r.0 + r.2 || f.2 <= r.0 || f.1 >= r.1 + r.3 || f.3 <= r.1;
        match self {
            Self::Wallpaper(r) if !apart(r, p.1) => Self::Windows(r, vec![p]),
            Self::Windows(r, mut w) if !apart(r, p.1) => {
                w.insert(0, p);
                Self::Windows(r, w)
            }
            _ => self,
        }
    }
    /// Whether a picture made for this shows the same windows as `o` does, wherever they are by now.
    pub fn alike(&self, o: &Self) -> bool {
        let ids = |l: &Self| match l {
            Self::Off => None,
            Self::Wallpaper(_) | Self::Glance(_) => Some(vec![]),
            Self::Windows(_, w) => Some(w.iter().map(|p| p.0).collect()),
        };
        ids(self) == ids(o)
    }
    /// The same as if this window weren't there.
    pub fn without(self, h: isize) -> Self {
        match self {
            Self::Windows(r, mut v) => {
                v.retain(|p| p.0 != h);
                if v.is_empty() {
                    Self::Wallpaper(r)
                } else {
                    Self::Windows(r, v)
                }
            }
            _ => self,
        }
    }
    /// The same with one more of our own windows over everything.
    pub fn under(self, p: Place) -> Self {
        match self {
            Self::Off | Self::Glance(_) => self,
            Self::Wallpaper(r) => Self::Windows(r, vec![p]),
            Self::Windows(r, mut w) => {
                w.push(p);
                Self::Windows(r, w)
            }
        }
    }
}

/// Whose backdrop it is. Menus and the Control Center are never open together.
/// The number is that of the monitor; 0 is the main one.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Glass {
    Dock(u8),
    Bar(u8),
    /// What a bar has behind it other than the wallpaper, only to know how bright it is.
    Top(u8),
    Popup,
    /// The menus beside a menu, by how far in they are; the first also is one over the search.
    Side(u8),
    /// New notifications.
    Notes,
    /// The volume or the brightness.
    Level,
    /// Where a dragged window would go.
    Tile,
    /// The question before the computer shuts down.
    Sure,
}

/// One icon at 64, 128 and 256 px, so it stays sharp at every magnification.
pub struct Icon {
    pub art: [Arc<ColorImage>; 3],
    /// The glass under it (see `clear::artwork`).
    pub glass: Option<[RgbaImage; 3]>,
}
pub const TRASH: &str = "::trash";
pub const TRASH_FULL: &str = "::trash-full";

/// The moving wallpaper alone, as it last was behind a bar. Copying it afresh takes Windows up to
/// 200 ms, far too long for the thread that draws; what moves on comes with the next live picture.
#[derive(Default)]
pub struct Plain {
    px: Option<(Vec<u8>, (i32, i32, i32, i32), Instant)>,
    covered: Option<Instant>,
}
impl Plain {
    /// A window is behind the bar right now.
    pub fn covered(&mut self) {
        self.covered = Some(Instant::now());
    }
    pub fn keep(&mut self, px: Option<&[u8]>, area: (i32, i32, i32, i32)) {
        let Some(px) = px else {
            self.px = None;
            return;
        };
        // Pictures on their way may still show a window that has just left.
        if self.covered.is_some_and(|t| t.elapsed() < Duration::from_millis(500))
            || self
                .px
                .as_ref()
                .is_some_and(|p| p.1 == area && p.2.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        self.px = Some((px.to_vec(), area, Instant::now()));
    }
    pub fn get(&self, area: (i32, i32, i32, i32)) -> Option<&[u8]> {
        self.px.as_ref().filter(|p| p.1 == area).map(|p| &p.0[..])
    }
}

pub enum Event {
    Snapshot(Snapshot),
    /// A file was dropped onto a dock while we have administrator rights.
    Dropped(std::path::PathBuf),
    Apps(Vec<App>),
    Icon(String, Art, Option<Icon>),
    /// The desktop picture of a monitor, sized to it.
    Wallpaper(Area, Arc<RgbaImage>),
    /// A picture of what is behind a piece of glass.
    Live(Glass, Picture, (i32, i32, i32, i32)),
    /// A picture was chosen for the menu bar.
    Logo(String),
    /// A file was chosen in the settings, for what it was asked for.
    Picked(win::Ask, String),
    /// Keys were pressed while the settings wait for a shortcut; None if it was given up.
    Recorded(Option<Vec<u16>>),
    /// An entry is tried out from the settings.
    Do(crate::menu::Act),
    /// What the Control Center shows changed.
    Controls(Box<crate::system::State>),
    /// Networks and Bluetooth devices around.
    Links(crate::links::Links),
    /// The tray icons there are now.
    Tray(Vec<crate::tray::Icon>),
    /// A program has put a badge on a window's button in the taskbar, or taken it away: the window, the program, the badge.
    Badge(isize, String, Option<Arc<egui::ColorImage>>),
    OpenSettings,
    /// The volume or the brightness is another one.
    Level(crate::level::Level),
    /// A window is being dragged to an edge, or not any more.
    Tile(crate::tile::Hint),
    /// This window goes to that place; the rest is free for others.
    Beside(isize, crate::tile::Spot),
    /// The search shortcut was pressed.
    Search,
    /// The Windows key was pressed.
    Start,
    /// Windows' own Start menu has opened all the same.
    OtherStart,
    /// Something new about a new version.
    Update,
    /// Win + N, Windows' shortcut for its notifications.
    Center,
    /// What was copied lately.
    Clips,
    /// One of our own shortcuts with the Windows key.
    Does(crate::keys::Does),
    /// Win + A, Windows' shortcut for its quick settings, or one of those for a page of them.
    Control(Option<crate::control::Page>),
    /// Alt + Tab.
    Switch(crate::keys::Switch),
    Notes(crate::notes::Notes),
    /// New notifications.
    Popup(Vec<crate::notes::Note>),
    /// The names of the user's files have been read.
    Files,
}

pub struct Worker {
    proxy: EventLoopProxy<Event>,
    icons: Sender<(String, Art)>,
    /// One for every piece of glass that has ever needed a live picture.
    slots: Mutex<HashMap<Glass, Slot>>,
    /// Takes them to the thread that follows the windows for all of them.
    eyes: Sender<crate::live::Eye>,
    quiet: bool,
}
#[derive(Default)]
struct Slot {
    live: Arc<Mutex<Live>>,
    /// A picture is on its way to the UI.
    busy: Arc<AtomicBool>,
    /// The picture that is up was lost, so the same one has to come again.
    again: Arc<AtomicBool>,
    /// What the picture that is on its way was made for.
    made: Arc<Mutex<Option<Live>>>,
}

impl Worker {
    pub fn start(proxy: EventLoopProxy<Event>, instance: isize) -> Self {
        let (icons, rx) = channel();
        let p = proxy.clone();
        lasting("windows", move || watch(p, instance));
        let p = proxy.clone();
        lasting("icons", move || load_icons(p, rx));
        let (eyes, new) = channel();
        let _ = std::thread::Builder::new()
            .name("glass".into())
            .spawn(move || crate::live::run(new));
        Self {
            proxy,
            icons,
            slots: Default::default(),
            eyes,
            quiet: false,
        }
    }
    /// Starts listening for tray icons, if it hasn't yet.
    pub fn tray(&self) {
        if cfg!(feature = "offscreen") {
            return;
        }
        crate::tray::start(self.proxy.clone());
    }
    /// That picture has arrived; the next one may come.
    pub fn taken(&self, who: Glass) {
        if let Some(s) = self.slots.lock().unwrap().get(&who) {
            s.busy.store(false, Ordering::Release);
        }
    }
    /// Whether the picture that has just arrived shows what is wanted by now. One of the wallpaper that was still on
    /// its way would flash up over a game. It is sent once more if not.
    pub fn fits(&self, who: Glass) -> bool {
        let slots = self.slots.lock().unwrap();
        let Some(s) = slots.get(&who) else { return true };
        let made = s.made.lock().unwrap().take();
        let fits = made.is_none_or(|m| m.alike(&s.live.lock().unwrap()));
        if !fits {
            s.again.store(true, Ordering::Release);
        }
        fits
    }
    /// As if a picture made for this were on its way.
    #[cfg(feature = "offscreen")]
    pub fn made(&self, who: Glass, of: Live) {
        *self.slots.lock().unwrap().entry(who).or_default().made.lock().unwrap() = Some(of);
    }
    /// Has the live picture sent once more, even if nothing in it moves.
    pub fn again(&self, who: Glass) {
        if let Some(s) = self.slots.lock().unwrap().get(&who) {
            s.again.store(true, Ordering::Release);
        }
    }
    /// Says what the live picture behind a piece of glass should show from now on.
    pub fn watch(&self, who: Glass, want: Live) {
        let mut slots = self.slots.lock().unwrap();
        if want == Live::Off && !slots.contains_key(&who) {
            return;
        }
        let s = slots.entry(who).or_insert_with(|| {
            let s = Slot::default();
            if !self.quiet {
                let (p, made) = (self.proxy.clone(), s.made.clone());
                let _ = self.eyes.send(crate::live::Eye {
                    live: s.live.clone(),
                    busy: s.busy.clone(),
                    again: s.again.clone(),
                    // Every picture wakes the graphics card, and how bright it is changes slowly.
                    least: Duration::from_millis(if matches!(who, Glass::Top(_)) { 100 } else { 0 }),
                    send: Box::new(move |px, area, of| {
                        *made.lock().unwrap() = Some(of.clone());
                        p.send_event(Event::Live(who, px, area)).is_ok()
                    }),
                });
            }
            s
        });
        let mut live = s.live.lock().unwrap();
        if *live != want {
            *live = want;
            drop(live);
            crate::live::moved();
        }
    }
    pub fn pick_logo(&self, owner: isize) {
        if cfg!(feature = "offscreen") {
            println!("would ask for a picture");
            return;
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            win::com_init();
            let Some(path) = win::pick_picture(owner) else {
                return;
            };
            if read_picture(&path).is_some() {
                let _ = proxy.send_event(Event::Logo(path));
            } else {
                win::complain(owner, "mac larp can't read that picture. Try a PNG or JPG.");
            }
        });
    }
    /// Asks for a file or a folder; the answer comes as an event.
    pub fn ask(&self, owner: isize, ask: win::Ask) {
        if cfg!(feature = "offscreen") {
            return println!("would ask for a file: {ask:?}");
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            win::com_init();
            if let Some(p) = win::ask_file(owner, &ask) {
                let _ = proxy.send_event(Event::Picked(ask, p));
            }
        });
    }
    /// Tests only: loads icons, but looks at nothing on this PC.
    #[cfg(any(test, feature = "offscreen"))]
    pub fn quiet(proxy: EventLoopProxy<Event>) -> Self {
        let (icons, rx) = channel();
        let p = proxy.clone();
        lasting("icons", move || load_icons(p, rx));
        Self {
            proxy,
            icons,
            slots: Default::default(),
            eyes: channel().0,
            quiet: true,
        }
    }
    #[cfg(feature = "offscreen")]
    pub fn wanted(&self, who: Glass) -> Live {
        self.slots
            .lock()
            .unwrap()
            .get(&who)
            .map_or(Live::Off, |s| s.live.lock().unwrap().clone())
    }
    pub fn proxy(&self) -> &EventLoopProxy<Event> {
        &self.proxy
    }
    pub fn request_icon(&self, id: &str, art: Art) {
        let _ = self.icons.send((id.into(), art));
    }
}

/// A thread that stays. Its name says in Windows' tools what it is that takes time.
pub fn lasting(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(work);
}

fn watch(proxy: EventLoopProxy<Event>, instance: isize) {
    win::com_init();
    let mut apps = win::installed_apps();
    if proxy.send_event(Event::Apps(apps.clone())).is_err() {
        return;
    }
    let (mut known, mut last) = (HashMap::new(), None::<Snapshot>);
    let mut listed = None;
    // What each monitor's picture was made from, and when each was last asked for.
    type Made = (Area, (String, Option<std::time::SystemTime>, Area));
    let (mut walls, mut displays, mut paths): (Vec<Made>, Vec<win::Display>, (String, Vec<String>, Option<Instant>)) =
        Default::default();
    // Sound, network and the recycle bin can take a while to answer, and windows can't wait for them.
    let status = Arc::new(Mutex::new(win::Status::default()));
    let to = status.clone();
    lasting("status", move || {
        win::com_init();
        loop {
            let s = win::status();
            *to.lock().unwrap() = s;
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    let (ring, rings) = std::sync::mpsc::sync_channel(1);
    lasting("window news", move || win::window_changes(ring));
    let mut scan = Instant::now();
    let (mut dark, mut rare) = (false, None::<Instant>);
    // The window in front, and since when there has been none.
    let (mut front, mut nothing) = (0, None::<Instant>);
    loop {
        if scan.elapsed() > Duration::from_secs(300) {
            scan = Instant::now();
            let now = win::installed_apps();
            if now != apps {
                apps = now;
                known.clear();
                let _ = proxy.send_event(Event::Apps(apps.clone()));
            }
        }
        if let Some(now) = crate::search::new_apps()
            && now != apps
        {
            apps = now;
            known.clear();
            let _ = proxy.send_event(Event::Apps(apps.clone()));
        }
        // Windows are followed closely, for the glass and for hiding; the rest hardly ever changes.
        if rare.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) {
            rare = Some(Instant::now());
            dark = win::system_dark();
            let now = win::displays(&displays);
            let path = win::wallpaper_path();
            if now != displays || path != paths.0 || paths.2.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                let each = if now.len() > 1 {
                    now.iter()
                        .map(|d| win::wallpaper_of(d.rect).unwrap_or_else(|| path.clone()))
                        .collect()
                } else {
                    vec![path.clone(); now.len()]
                };
                paths = (path, each, Some(Instant::now()));
            }
            displays = now;
            let all = win::whole();
            walls.retain(|w| displays.iter().any(|d| d.rect == w.0));
            for (d, path) in displays.iter().zip(&paths.1) {
                let made = (
                    path.clone(),
                    std::fs::metadata(path).and_then(|m| m.modified()).ok(),
                    all,
                );
                if walls.iter().any(|w| w.0 == d.rect && w.1 == made) {
                    continue;
                }
                walls.retain(|w| w.0 != d.rect);
                walls.push((d.rect, made));
                let _ = proxy.send_event(Event::Wallpaper(d.rect, Arc::new(wallpaper(path, d.rect, all))));
            }
            if win::signalled(instance) {
                let _ = proxy.send_event(Event::OpenSettings);
            }
        }
        let s = win::screen();
        let screen = (s.left, s.top, s.right, s.bottom);
        #[allow(unused_mut)]
        let mut foreground = win::foreground();
        // For a moment between two windows nothing is in front; the one before counts until the next is there.
        if foreground != 0 {
            (front, nothing) = (foreground, None);
        } else if nothing.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(300) {
            foreground = front;
        }
        // Test builds can pretend that one of their own windows is in front.
        #[cfg(feature = "drive")]
        if let Some(h) = std::env::var("FRONT").ok().and_then(|h| h.parse().ok()) {
            foreground = h;
        }
        // While something only moves, asking where it is costs far less than asking about every window there is.
        let all = win::CHANGED.swap(false, Ordering::AcqRel)
            || known.is_empty()
            || listed.is_none_or(|t: Instant| t.elapsed() > Duration::from_millis(90))
            || last.as_ref().is_none_or(|l| l.foreground != foreground);
        let (windows, pieces) = match &last {
            Some(l) if !all => {
                let mut v = l.windows.clone();
                // One that was gone comes back with more news than its place.
                v.iter_mut()
                    .filter(|w| w.frame.is_some())
                    .for_each(|w| w.frame = win::frame(w.hwnd));
                let mut p = l.pieces.clone();
                p.iter_mut()
                    .for_each(|p| p.frame = win::frame(p.hwnd).unwrap_or(p.frame));
                (v, p)
            }
            _ => {
                listed = Some(Instant::now());
                win::list_all(&apps, &mut known)
            }
        };
        // With several monitors a game may go on while something on another one is in front.
        let full = if displays.len() > 1 {
            full(&displays, &windows, win::fills)
        } else {
            vec![]
        };
        let snap = Snapshot {
            windows,
            pieces,
            foreground,
            fullscreen: full.contains(&screen) || win::fullscreen(crate::search::in_front(foreground)),
            full,
            displays: displays.clone(),
            status: status.lock().unwrap().clone(),
            dark,
            screen,
        };
        if last.as_ref() != Some(&snap) {
            last = Some(snap.clone());
            if proxy.send_event(Event::Snapshot(snap)).is_err() {
                return;
            }
        }
        // Windows says when a window comes, goes or moves; a look now and then catches the rest.
        std::thread::sleep(Duration::from_millis(4));
        let _ = rings.recv_timeout(Duration::from_millis(100));
    }
}

/// Loads icons, and once more whenever the program they are from was replaced.
fn load_icons(proxy: EventLoopProxy<Event>, rx: Receiver<(String, Art)>) {
    /// What is known about an icon that is in use.
    struct Known {
        arts: Vec<Art>,
        /// None while it has none.
        mark: Option<u64>,
        stamp: Option<(std::path::PathBuf, std::time::SystemTime, u64)>,
        tries: u32,
    }
    win::com_init();
    let mut known: HashMap<String, Known> = HashMap::new();
    let mut looked = Instant::now();
    let send = |id: &str, art: Art, raw: &Option<ColorImage>| {
        let icon = raw.as_ref().map(|i| build_icon(i, art, id.starts_with("::")));
        proxy.send_event(Event::Icon(id.into(), art, icon)).is_ok()
    };
    const OFTEN: Duration = Duration::from_secs(1);
    loop {
        match rx.recv_timeout(OFTEN.saturating_sub(looked.elapsed())) {
            Ok((id, art)) => {
                let (raw, stamp) = match id.as_str() {
                    TRASH => (win::trash_icon(false), None),
                    TRASH_FULL => (win::trash_icon(true), None),
                    _ => (win::app_icon(&id), win::icon_stamp(&id)),
                };
                if !send(&id, art, &raw) {
                    return;
                }
                let k = known.entry(id).or_insert_with(|| Known {
                    arts: vec![],
                    mark: None,
                    stamp: None,
                    tries: 0,
                });
                if !k.arts.contains(&art) {
                    k.arts.push(art);
                }
                (k.mark, k.stamp) = (raw.as_ref().map(win::mark_of), stamp);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
        if looked.elapsed() < OFTEN {
            continue;
        }
        looked = Instant::now();
        for (id, k) in known.iter_mut().filter(|(id, _)| !id.starts_with("::")) {
            let now = win::icon_stamp(id);
            // While it is being replaced it may be gone, or only half there; and one that had none may get one.
            let another = now.is_some() && now != k.stamp;
            let again = k.mark.is_none() && k.tries < 5;
            if !another && !again {
                continue;
            }
            k.tries += again as u32;
            let first = k.stamp.is_none();
            let raw = if first {
                win::app_icon(id)
            } else {
                win::new_app_icon(id, k.mark)
            };
            if raw.is_none() {
                continue;
            }
            k.stamp = now;
            let mark = raw.as_ref().map(win::mark_of);
            if mark == k.mark {
                continue;
            }
            k.mark = mark;
            if !k.arts.iter().all(|a| send(id, *a, &raw)) {
                return;
            }
        }
    }
}

/// The desktop picture as Windows lays it out on a `w` x `h` screen, alpha 0.
fn wallpaper(path: &str, screen: (i32, i32, i32, i32), all: (i32, i32, i32, i32)) -> RgbaImage {
    let size = |r: (i32, i32, i32, i32)| ((r.2 - r.0).max(1) as u32, (r.3 - r.1).max(1) as u32);
    let (w, h) = size(screen);
    use windows::core::w as wide;
    let desk = wide!("Control Panel\\Desktop");
    let style = win::reg_string(desk, wide!("WallpaperStyle")).unwrap_or_default();
    let tile = win::reg_string(desk, wide!("TileWallpaper")).as_deref() == Some("1");
    let rgb: Vec<u8> = win::reg_string(wide!("Control Panel\\Colors"), wide!("Background"))
        .unwrap_or_default()
        .split(' ')
        .filter_map(|c| c.parse().ok())
        .collect();
    let color = if let [r, g, b] = rgb[..] {
        image::Rgba([r, g, b, 255])
    } else {
        image::Rgba([0, 0, 0, 255])
    };
    let mut out = RgbaImage::from_pixel(w, h, color);
    // Guess the type from the bytes: Windows keeps wallpapers under names without an extension.
    if let Some(img) = std::fs::read(path).ok().and_then(|b| image::load_from_memory(&b).ok()) {
        // Spanned: one picture over all displays, of which this one shows a part.
        if style == "22" && !tile {
            out = part(
                &img.to_rgba8(),
                size(all),
                (screen.0 - all.0, screen.1 - all.1),
                (w, h),
                color,
            );
        } else {
            lay_out(&img.to_rgba8(), &mut out, &style, tile);
        }
    }
    out.pixels_mut().for_each(|p| p.0[3] = 0);
    out
}

fn part(img: &RgbaImage, all: (u32, u32), (x, y): (i32, i32), (w, h): (u32, u32), color: image::Rgba<u8>) -> RgbaImage {
    let mut whole = RgbaImage::from_pixel(all.0, all.1, color);
    lay_out(img, &mut whole, "10", false);
    let mut out = RgbaImage::from_pixel(w, h, color);
    imageops::overlay(&mut out, &whole, -x as i64, -y as i64);
    out
}
fn lay_out(img: &RgbaImage, out: &mut RgbaImage, style: &str, tile: bool) {
    let ((iw, ih), (w, h)) = (img.dimensions(), out.dimensions());
    if tile {
        imageops::tile(out, img);
        return;
    }
    let (fx, fy) = (w as f32 / iw as f32, h as f32 / ih as f32);
    let (sx, sy) = match style {
        "0" => (1.0, 1.0),
        "2" => (fx, fy),
        "6" => (fx.min(fy), fx.min(fy)),
        _ => (fx.max(fy), fx.max(fy)),
    };
    let (nw, nh) = (
        ((iw as f32 * sx).round() as u32).max(1),
        ((ih as f32 * sy).round() as u32).max(1),
    );
    let scaled = if (nw, nh) == (iw, ih) {
        img.clone()
    } else {
        imageops::resize(img, nw, nh, imageops::FilterType::Triangle)
    };
    imageops::overlay(out, &scaled, (w as i64 - nw as i64) / 2, (h as i64 - nh as i64) / 2);
}

/// How much of `readable` there is, in hundredths; the settings say.
static DARKEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(75);
pub fn set_darken(v: f32) {
    DARKEN.store((v * 100.0).round() as u32, std::sync::atomic::Ordering::Relaxed);
}
/// The picture behind glass that carries text: the same, except that nothing in it is too bright
/// for white text (`dark`), or too dark for black text.
pub fn readable(px: &[u8], dark: bool) -> Vec<u8> {
    let darken = DARKEN.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0;
    made_readable(px, dark, darken)
}
fn made_readable(px: &[u8], dark: bool, darken: f32) -> Vec<u8> {
    // Up to `FROM` everything stays as it is. From there on it gets darker evenly, up to `most`: with the bright
    // parts squeezed together instead, a light wallpaper loses all contrast and lies there like milk.
    const FROM: f32 = 45.0;
    let most = 255.0 - 147.0 * darken;
    // Colours look paler the darker they are.
    let color = 0.4 * darken.min(1.0);
    let tone: Vec<(f32, f32)> = (0..256)
        .map(|l| {
            let l = l as f32;
            if l <= FROM {
                return (l, 1.0);
            }
            let to = FROM + (l - FROM) * (most - FROM) / (255.0 - FROM);
            (to, to / l * (1.0 + color * ((l - FROM) / 60.0).min(1.0)))
        })
        .collect();
    let flip = if dark { 0 } else { 255 };
    let mut out = px.to_vec();
    crate::gpu::in_bands(px, &mut out, 4, |px, out| {
        for (p, o) in px.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            let c = [p[0] ^ flip, p[1] ^ flip, p[2] ^ flip];
            let l = (c[0] as usize * 54 + c[1] as usize * 183 + c[2] as usize * 19) / 256;
            let (to, k) = tone[l];
            for i in 0..3 {
                o[i] = (to + (c[i] as f32 - l as f32) * k + 0.5) as u8 ^ flip;
            }
        }
    });
    out
}

pub fn crop(img: &RgbaImage, x: i32, y: i32, w: u32, h: u32) -> Vec<u8> {
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for j in 0..h as i32 {
        let row = ((y + j).clamp(0, ih - 1) * iw * 4) as usize;
        if x >= 0 && x + w as i32 <= iw {
            let a = row + x as usize * 4;
            v.extend_from_slice(&img.as_raw()[a..a + w as usize * 4]);
        } else {
            for i in 0..w as i32 {
                let a = row + ((x + i).clamp(0, iw - 1) * 4) as usize;
                v.extend_from_slice(&img.as_raw()[a..a + 4]);
            }
        }
    }
    v
}

/// Gives every icon the same rounded tile, the way macOS does. Icons that already are a
/// filled square keep their own background and only get the corners.
/// `free` icons stand on the dock without a tile.
fn build_icon(src: &ColorImage, art: Art, free: bool) -> Icon {
    let mut glass = None;
    const S: u32 = 256;
    let raw: Vec<u8> = src.pixels().iter().flat_map(|c| c.to_array()).collect();
    let img = RgbaImage::from_raw(src.resolution()[0] as u32, src.resolution()[1] as u32, raw)
        .unwrap_or_else(|| RgbaImage::new(1, 1));
    let mut out;
    match art {
        Art::Clear | Art::Glass => (out, glass) = crate::clear::artwork(&img, S, free, art),
        Art::MacGlass => (out, glass) = crate::mac::glass(&img, S, free),
        Art::Mac => out = crate::mac::artwork(&img, S, free),
        Art::Tile => out = crate::mac::flat(&img, S, free),
        Art::Plain => {
            out = RgbaImage::new(S, S);
            imageops::overlay(&mut out, &fit(&img, S), 0, 0);
        }
    }
    let glass = glass.map(|g| {
        [64, 128, 256].map(|s| {
            if s == S {
                g.clone()
            } else {
                imageops::resize(&g, s, s, imageops::FilterType::Triangle)
            }
        })
    });
    let art = [64, 128, 256].map(|s| {
        let i = if s == S {
            out.clone()
        } else {
            imageops::resize(&out, s, s, imageops::FilterType::CatmullRom)
        };
        // Sharpening can push a colour above its alpha, which premultiplied colours can't have.
        let px: Vec<u8> = i
            .pixels()
            .flat_map(|p| {
                let a = p.0[3];
                [p.0[0].min(a), p.0[1].min(a), p.0[2].min(a), a]
            })
            .collect();
        Arc::new(ColorImage::from_rgba_premultiplied([s as usize, s as usize], &px))
    });
    Icon { art, glass }
}

/// Reads a picture whatever its file name says.
fn read_picture(path: &str) -> Option<RgbaImage> {
    Some(image::load_from_memory(&std::fs::read(path).ok()?).ok()?.to_rgba8())
}

/// The menu bar's logo from a picture of any size, `px` x `px`.
pub fn logo(path: &str, white: bool, px: u32) -> Option<ColorImage> {
    let img = read_picture(path)?;
    let img = if img.width().max(img.height()) > 512 {
        imageops::resize(
            &img,
            (img.width() * 512 / img.width().max(img.height())).max(1),
            (img.height() * 512 / img.width().max(img.height())).max(1),
            imageops::FilterType::Triangle,
        )
    } else {
        img
    };
    let mut img = img;
    img.pixels_mut().for_each(|p| {
        let a = p.0[3] as u32;
        for c in &mut p.0[..3] {
            *c = (*c as u32 * a / 255) as u8;
        }
    });
    let out = trim(&if white {
        crate::clear::artwork(&img, 256, false, Art::Clear).0
    } else {
        img
    });
    Some(ColorImage::from_rgba_premultiplied(
        [px as usize; 2],
        fit(&out, px).as_raw(),
    ))
}

/// The part of a picture that isn't see-through: x, y, width and height.
pub fn bounds(img: &RgbaImage) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > 12 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x0 > x1 {
        (0, 0, img.width(), img.height())
    } else {
        (x0, y0, x1 - x0 + 1, y1 - y0 + 1)
    }
}

/// Cuts transparent borders so every glyph is the same size on its tile.
fn trim(img: &RgbaImage) -> RgbaImage {
    let (x, y, w, h) = bounds(img);
    imageops::crop_imm(img, x, y, w, h).to_image()
}

/// Scales into an `s` x `s` square, keeping proportions.
pub fn fit(img: &RgbaImage, s: u32) -> RgbaImage {
    let k = s as f32 / img.width().max(img.height()) as f32;
    let (w, h) = (
        ((img.width() as f32 * k) as u32).clamp(1, s),
        ((img.height() as f32 * k) as u32).clamp(1, s),
    );
    let mut out = RgbaImage::new(s, s);
    imageops::replace(
        &mut out,
        &imageops::resize(img, w, h, imageops::FilterType::Triangle),
        ((s - w) / 2) as i64,
        ((s - h) / 2) as i64,
    );
    out
}

/// Premultiplied source-over; `imageops::overlay` expects straight alpha.
#[cfg(test)]
fn over(dst: &mut RgbaImage, src: &RgbaImage, off: u32) {
    for (x, y, s) in src.enumerate_pixels() {
        let d = dst.get_pixel_mut(x + off, y + off);
        let k = 255 - s.0[3] as u32;
        for i in 0..4 {
            d.0[i] = (s.0[i] as u32 + d.0[i] as u32 * k / 255).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glass_shows_every_window_there() {
        let win = |hwnd, z, f| Win {
            hwnd,
            title: "".into(),
            app: "".into(),
            name: "".into(),
            z,
            frame: Some(f),
        };
        // A start page that is larger than the window it belongs to, as it lies over the dock.
        let (main, page) = ((200, 150, 1600, 930), (0, 130, 1920, 1060));
        let mut s = Snapshot {
            windows: vec![win(1, 9, main), win(2, 12, (0, 0, 1920, 1080))],
            pieces: vec![win::Piece {
                hwnd: 3,
                z: 5,
                frame: page,
            }],
            ..Default::default()
        };
        let (dock, inside) = ((400, 1000, 1500, 1050), (300, 200, 600, 500));
        assert_eq!(s.over_all(dock), [(3, page)]);
        assert_eq!(s.over_all(inside), [(3, page)]);
        // It hides no bar and no dock, and is behind what lies in front of it.
        assert_eq!(s.over(dock), [(2, (0, 0, 1920, 1080))]);
        s.pieces[0].z = 10;
        assert_eq!(s.over_all(inside), [(1, main)]);
        s.windows.pop();
        assert!(!s.covers(dock));
    }
    #[test]
    fn a_picture_is_known_by_the_windows_in_it() {
        let (r, f) = ((0, 0, 100, 30), (0, 0, 1920, 1080));
        let game = Live::Windows(r, vec![(5, f)]);
        // It has moved since, which is no other picture yet.
        assert!(game.alike(&Live::Windows(r, vec![(5, (3, 0, 1923, 1080))])));
        assert!(Live::Wallpaper(r).alike(&Live::Glance(r)));
        for o in [Live::Wallpaper(r), Live::Off, Live::Windows(r, vec![(5, f), (6, f)])] {
            assert!(!game.alike(&o) && !o.alike(&game));
        }
    }
    #[test]
    fn the_dark_top_lies_behind_every_window() {
        let (r, top) = ((5, 30, 950, 990), (9, (0, 0, 1920, 150)));
        assert_eq!(Live::Wallpaper(r).above_wallpaper(top), Live::Windows(r, vec![top]));
        let w = (7, (100, 100, 300, 300));
        assert_eq!(
            Live::Windows(r, vec![w]).above_wallpaper(top),
            Live::Windows(r, vec![top, w])
        );
        // One that doesn't reach it, such as in a lower corner, is none of its business.
        let low = Live::Wallpaper((5, 530, 950, 490));
        assert_eq!(low.clone().above_wallpaper(top), low);
    }
    #[test]
    fn windows_belong_to_the_monitor_most_of_them_is_on() {
        let d = |main, rect| win::Display {
            id: String::new(),
            name: String::new(),
            rect,
            main,
            scale: 1.0,
            hz: 60.0,
        };
        let (one, two) = ((0, 0, 1920, 1080), (-2880, 0, 0, 1800));
        let displays = vec![d(true, one), d(false, two)];
        let s = Snapshot {
            screen: one,
            displays: displays.clone(),
            ..Default::default()
        };
        assert_eq!(
            (
                s.home((-500, 100, 300, 600)),
                s.home((-300, 100, 500, 600)),
                s.home((9000, 0, 9100, 50))
            ),
            (two, one, one)
        );
        let w = |hwnd, z, frame| Win {
            hwnd,
            title: String::new(),
            app: String::new(),
            name: String::new(),
            z,
            frame: Some(frame),
        };
        let fills = |h: isize, _| h == 2;
        // A video on the second one, while something small floats over it and another window is in front.
        assert_eq!(
            full(
                &displays,
                &[
                    w(1, 0, (100, 100, 900, 900)),
                    w(3, 1, (-400, 1400, -100, 1600)),
                    w(2, 2, two)
                ],
                fills
            ),
            [two]
        );
        assert!(
            full(&displays, &[w(1, 0, (-2700, 100, -200, 1500)), w(2, 1, two)], fills).is_empty(),
            "a window over it"
        );
    }
    #[test]
    fn our_own_settings_are_behind_the_glass_too() {
        let a = (0, 0, 100, 100);
        let (part, all) = ((10, 10, 50, 50), (0, 0, 100, 100));
        let ids = |v: Vec<Place>| v.iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(ids(among(vec![], (9, part), &[], a)), [9]);
        assert_eq!(ids(among(vec![(1, all), (2, part)], (9, part), &[2, 7], a)), [1, 9, 2]);
        assert_eq!(ids(among(vec![(1, all), (2, part)], (9, part), &[], a)), [1, 2, 9]);
        assert_eq!(
            ids(among(vec![(1, all), (2, part)], (9, part), &[2, 1], a)),
            [1, 2],
            "behind one that covers all"
        );
        assert_eq!(
            ids(among(vec![(1, all), (2, part)], (9, all), &[2], a)),
            [9, 2],
            "covering all itself"
        );
    }
    #[test]
    fn only_windows_over_the_area_cover_it() {
        let covers = |frame| {
            Snapshot {
                windows: vec![Win {
                    hwnd: 1,
                    title: String::new(),
                    app: String::new(),
                    name: String::new(),
                    z: 0,
                    frame,
                }],
                ..Default::default()
            }
            .covers((500, 1020, 1400, 1080))
        };
        assert!(covers(Some((0, 0, 1920, 1080))), "maximized");
        assert!(covers(Some((1300, 700, 1800, 1030))), "overlapping a corner");
        assert!(!covers(Some((0, 0, 1920, 1020))), "ending right above it");
        assert!(!covers(Some((0, 300, 500, 1080))), "right beside it");
        assert!(!covers(Some((-1920, 0, 0, 1080))), "maximized on another screen");
        assert!(!covers(None), "minimized");
    }
    #[test]
    fn a_logo_loses_its_white_background_and_gets_its_size() {
        // Four blue squares on white, as large pictures of the Windows logo come.
        let img = RgbaImage::from_fn(1200, 1200, |x, y| {
            let on = |v: u32| (150..575).contains(&v) || (625..1050).contains(&v);
            if on(x) && on(y) {
                image::Rgba([27, 118, 212, 255])
            } else {
                image::Rgba([255; 4])
            }
        });
        let path = std::env::temp_dir().join("maclarp-logo-test.png");
        img.save(&path).unwrap();
        let l = logo(path.to_str().unwrap(), true, 32).unwrap();
        assert_eq!(l.resolution(), [32, 32]);
        let at = |x: usize, y: usize| l.pixels()[y * 32 + x];
        assert!(at(8, 8).r() > 230 && at(24, 24).r() > 230, "white squares");
        assert!(at(16, 8).a() < at(8, 8).a(), "a gap between them");
        assert_eq!(logo(path.to_str().unwrap(), false, 32).unwrap().pixels()[0].r(), 255);
        let _ = std::fs::remove_file(path);
        assert!(logo("no such file", true, 32).is_none());
    }
    #[test]
    fn large_pictures_come_out_the_same_in_parts() {
        let (w, h) = (411, 503);
        let px: Vec<u8> = (0..w * h * 4)
            .map(|i| (i * 7 + i / 977 * 31 + i * i % 251) as u8)
            .collect();
        for (n, whole, each) in [
            (
                "readable",
                readable(&px, true),
                px.chunks(w * 4).flat_map(|r| readable(r, true)).collect::<Vec<_>>(),
            ),
            (
                "plain text",
                crate::gpu::plain_copy(&px, w),
                px.chunks(w * 4).flat_map(|r| crate::gpu::plain_copy(r, w)).collect(),
            ),
        ] {
            assert!(whole == each, "{n}");
        }
    }
    /// What the pictures behind the glass cost the thread that draws.
    #[test]
    #[ignore]
    fn cost_of_pictures() {
        for (n, w, h) in [
            ("bar", 1920usize, 60usize),
            ("dock", 1000, 110),
            ("panel", 420, 560),
            ("big panel", 640, 960),
        ] {
            let px = vec![90u8; w * h * 4];
            let time = |f: &dyn Fn() -> Vec<u8>| {
                let t = Instant::now();
                for _ in 0..50 {
                    std::hint::black_box(f());
                }
                t.elapsed().as_secs_f32() * 20.0
            };
            println!(
                "COST {n}: readable {:.2} ms, plain_text {:.2} ms",
                time(&|| readable(&px, true)),
                time(&|| crate::gpu::plain_copy(&px, w))
            );
        }
    }
    #[test]
    fn text_stays_readable_on_any_backdrop() {
        let with = |v: u8, dark, darken| made_readable(&[v, v, v, 0], dark, darken)[0];
        let one = |v, dark| with(v, dark, 0.75);
        assert!(one(255, true) <= 145 && one(20, true) == 20 && one(0, false) >= 110 && one(235, false) == 235);
        // White text over pure white still has 3 : 1, and nothing happens where it is turned off.
        let light = ((one(255, true) as f32 / 255.0 + 0.055) / 1.055).powf(2.4);
        assert!(1.05 / (light + 0.05) >= 3.0);
        assert!(with(255, true, 1.0) == 108 && (0..=255).all(|v| with(v, true, 0.0) == v));
        // A light wallpaper keeps its contrast instead of turning into one gray.
        let (white, petal, leaf) = (one(240, true), one(170, true), one(90, true));
        assert!(white > petal + 20 && petal > leaf + 20, "{white} {petal} {leaf}");
        assert!(
            (0..255).all(|v| one(v, true) <= one(v + 1, true) && one(v, false) <= one(v + 1, false)),
            "no bands"
        );
        let red = made_readable(&[255, 60, 60, 0], true, 0.75);
        assert!(red[0] > 3 * red[1], "colours stay: {red:?}");
    }
    #[test]
    fn windows_behind_a_full_one_dont_count() {
        let win = |hwnd, z, frame| Win {
            hwnd,
            title: String::new(),
            app: String::new(),
            name: String::new(),
            z,
            frame: Some(frame),
        };
        let (full, corner) = ((0, 0, 1920, 1080), (0, 900, 600, 1080));
        let over = |v: Vec<Win>| {
            Snapshot {
                windows: v,
                ..Default::default()
            }
            .over((500, 1020, 1400, 1080))
            .iter()
            .map(|p| p.0)
            .collect::<Vec<_>>()
        };
        assert_eq!(over(vec![win(1, 0, corner), win(2, 1, full), win(3, 2, full)]), [2, 1]);
        assert_eq!(over(vec![win(1, 1, corner), win(2, 0, full)]), [2]);
    }
    #[test]
    fn crop_past_the_edge_repeats_it() {
        let mut i = RgbaImage::new(4, 4);
        i.put_pixel(3, 3, image::Rgba([9, 9, 9, 0]));
        assert_eq!(crop(&i, 2, 2, 4, 4).len(), 64);
        assert_eq!(&crop(&i, 2, 2, 4, 4)[60..], &[9, 9, 9, 0]);
        assert_eq!(crop(&i, 0, 0, 4, 4), *i.as_raw());
    }
    #[test]
    fn tiles_are_opaque_inside_and_clear_at_the_corners() {
        let mut dot = ColorImage::filled([256, 256], egui::Color32::TRANSPARENT);
        for y in 100..150 {
            for x in 100..140 {
                dot[(x, y)] = egui::Color32::RED;
            }
        }
        for i in build_icon(&dot, Art::Tile, false).art {
            let s = i.resolution()[0];
            assert_eq!(i[(0, 0)].a(), 0);
            assert!(i[(s / 2, s / 8)].a() > 250);
            assert!(i[(s / 2, s / 2)].r() > 250 && i[(s / 2, s / 2)].g() < 10);
        }
    }
    /// IDS=a|b…, SHEET=file: every app in three styles, on a dark and a bright background.
    #[test]
    fn a_picture_over_two_displays_is_cut_where_this_one_is() {
        // A large display on the left and this one beside it; the left half red, this one's part green, black below it.
        let (l, t, n) = (
            image::Rgba([200, 0, 0, 255]),
            image::Rgba([0, 200, 0, 255]),
            image::Rgba([0, 0, 0, 255]),
        );
        let img = RgbaImage::from_fn(480, 180, |x, y| {
            if x < 288 {
                l
            } else if y < 108 {
                t
            } else {
                n
            }
        });
        let out = part(&img, (480, 180), (288, 0), (192, 108), n);
        assert!(out.dimensions() == (192, 108) && out.pixels().all(|p| *p == t));
        // The same picture at another size.
        let out = part(
            &imageops::resize(&img, 960, 360, imageops::FilterType::Nearest),
            (480, 180),
            (288, 0),
            (192, 108),
            n,
        );
        assert!(out.get_pixel(5, 5) == &t && out.get_pixel(190, 104) == &t);
    }
    #[test]
    fn a_display_only_gets_its_own_part_however_they_are_arranged() {
        // Every display in its own colour, in one picture as Windows puts them together; black where there is none.
        let red = image::Rgba([200, 0, 0, 255]);
        let black = image::Rgba([0, 0, 0, 255]);
        let main = (0, 0, 192, 108);
        for other in [
            (-288, 0, 0, 180),
            (192, 0, 480, 180),
            (192, -90, 480, 90),
            (-256, 60, 0, 204),
            (0, -144, 256, 0),
            (-40, 108, 216, 252),
            (-108, -50, 0, 142),
            (192, 0, 384, 108),
        ] {
            let all = (
                main.0.min(other.0),
                main.1.min(other.1),
                main.2.max(other.2),
                main.3.max(other.3),
            );
            let size = ((all.2 - all.0) as u32, (all.3 - all.1) as u32);
            let within = |r: (i32, i32, i32, i32), x: i32, y: i32| x >= r.0 && x < r.2 && y >= r.1 && y < r.3;
            // Every dot of the main display says where on it it belongs.
            let img = RgbaImage::from_fn(size.0, size.1, |x, y| {
                let (x, y) = (x as i32 + all.0, y as i32 + all.1);
                if within(main, x, y) {
                    image::Rgba([x as u8, y as u8, 255, 255])
                } else if within(other, x, y) {
                    red
                } else {
                    black
                }
            });
            let cut = |r: (i32, i32, i32, i32)| {
                part(
                    &img,
                    size,
                    (r.0 - all.0, r.1 - all.1),
                    ((r.2 - r.0) as u32, (r.3 - r.1) as u32),
                    black,
                )
            };
            assert!(
                cut(main)
                    .enumerate_pixels()
                    .all(|(x, y, p)| p.0 == [x as u8, y as u8, 255, 255]),
                "main beside {other:?}"
            );
            assert!(cut(other).pixels().all(|p| *p == red), "other at {other:?}");
        }
    }
    #[test]
    #[ignore]
    fn styles() {
        win::com_init();
        let ids: Vec<String> = std::env::var("IDS").unwrap().split('|').map(String::from).collect();
        let mut o = RgbaImage::from_fn(8 + 104 * ids.len() as u32, 4 * 112, |x, y| {
            let k = if y < 336 { 0.35 } else { 1.0 };
            image::Rgba([
                (150.0 * k) as u8,
                (175.0 * k) as u8,
                ((190 + x % 40) as f32 * k) as u8,
                255,
            ])
        });
        for (i, id) in ids.iter().enumerate() {
            let raw = match id.as_str() {
                TRASH => win::trash_icon(false),
                _ => win::app_icon(id),
            };
            let Some(raw) = raw else {
                println!("no icon for {id}");
                continue;
            };
            for (r, art) in [Art::Mac, Art::Tile, Art::MacGlass, Art::MacGlass]
                .into_iter()
                .enumerate()
            {
                let a = build_icon(&raw, art, id.starts_with("::")).art[2].clone();
                let a = RgbaImage::from_raw(256, 256, a.pixels().iter().flat_map(|c| c.to_array()).collect()).unwrap();
                let mut a = imageops::resize(&a, 96, 96, imageops::FilterType::CatmullRom);
                if r == 3 {
                    a.pixels_mut().for_each(|p| {
                        (p.0[0], p.0[1]) = ((p.0[0] as f32 * 0.35) as u8, (p.0[1] as f32 * 0.7) as u8);
                    });
                }
                let mut part = imageops::crop_imm(&o, 8 + 104 * i as u32, 8 + 112 * r as u32, 96, 96).to_image();
                over(&mut part, &a, 0);
                imageops::replace(&mut o, &part, 8 + 104 * i as i64, 8 + 112 * r as i64);
            }
        }
        o.save(std::env::var("SHEET").unwrap()).unwrap();
    }
}
