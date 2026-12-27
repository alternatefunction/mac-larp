// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The Notification Center: what Windows has collected, by app, and a calendar if wanted.
use crate::banners;
use crate::config::Art;
use crate::dock::Shared;
use crate::float::{Float, MARGIN};
use crate::gpu::{self, Gpu};
use crate::menu::Act;
use crate::win;
use crate::worker::{Event, Icon};
use chrono::{DateTime, Datelike, Local, Months, NaiveDate};
use egui::{Align2, Color32, Painter, Rect, TextureHandle, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use windows::UI::Notifications::{
    KnownNotificationBindings,
    Management::{UserNotificationListener, UserNotificationListenerAccessStatus as Access},
    NotificationKinds,
};
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub name: String,
    pub title: String,
    pub body: String,
    pub at: DateTime<Local>,
}
/// None where Windows doesn't let us read them.
pub type Notes = Option<Vec<Note>>;

// ------------------------------------------------------------------ reading them

pub enum Cmd {
    Watch(bool),
    Remove(Vec<u32>),
    RemoveAll,
    /// Looks for new ones all the time: whether ours show, and whether nothing of Windows' own does.
    Popups(bool, bool),
}

fn read(ask: bool) -> Notes {
    if win::AWAY != 0 {
        return Some(sample());
    }
    let l = UserNotificationListener::Current().ok()?;
    let mut ok = l.GetAccessStatus().ok()?;
    if ask && ok == Access::Unspecified {
        ok = l.RequestAccessAsync().ok()?.join().ok()?;
    }
    if ok != Access::Allowed {
        return None;
    }
    let all = l.GetNotificationsAsync(NotificationKinds::Toast).ok()?.join().ok()?;
    let mut v: Vec<Note> = all
        .into_iter()
        .filter_map(|n| {
            let info = n.AppInfo().ok();
            let texts: Vec<String> = n
                .Notification()
                .and_then(|t| t.Visual())
                .and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?))
                .and_then(|b| b.GetTextElements())
                .map(|t| {
                    t.into_iter()
                        .filter_map(|t| t.Text().ok())
                        .map(|t| t.to_string().trim().to_owned())
                        .filter(|t| !t.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let unix = (n.CreationTime().ok()?.UniversalTime - 116_444_736_000_000_000) / 10_000;
            Some(Note {
                id: n.Id().ok()?,
                app: info
                    .as_ref()
                    .and_then(|i| i.AppUserModelId().ok())
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                name: info
                    .and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok())
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Windows".into()),
                title: texts.first().cloned().unwrap_or_default(),
                body: texts.get(1..).unwrap_or_default().join("\n"),
                at: DateTime::from_timestamp_millis(unix)?.with_timezone(&Local),
            })
        })
        .collect();
    v.sort_by_key(|n| std::cmp::Reverse(n.at));
    Some(v)
}
/// What test builds show, so nobody's messages end up in a test.
pub fn sample() -> Vec<Note> {
    let n = |id: u32, app: &str, name: &str, title: &str, body: &str, min: i64| Note {
        id,
        app: app.into(),
        name: name.into(),
        title: title.into(),
        body: body.into(),
        at: Local::now() - chrono::Duration::minutes(min),
    };
    vec![
        n(
            1,
            "Microsoft.Windows.Explorer",
            "File Explorer",
            "Copy finished",
            "214 files were copied to the backup drive.",
            0,
        ),
        n(
            2,
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "Calculator",
            "A longer title that will not fit into a single line of this card",
            "The first line of the text, which is long enough to need a second line, and in fact even a third one if there were room for it.",
            7,
        ),
        n(
            3,
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "Calculator",
            "Second",
            "Another message",
            60,
        ),
        n(
            4,
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "Calculator",
            "Third",
            "And one more",
            200,
        ),
        n(5, "", "Windows", "No text below this", "", 3000),
    ]
}

/// New ones to show: not seen before, and not from long ago.
fn fresh(seen: &mut HashSet<u32>, v: &[Note], first: bool, now: DateTime<Local>) -> Vec<Note> {
    let new = v
        .iter()
        .rev()
        .filter(|n| !seen.contains(&n.id) && !first && (now - n.at).num_seconds() < 60)
        .cloned()
        .collect();
    *seen = v.iter().map(|n| n.id).collect();
    new
}

fn run(proxy: EventLoopProxy<Event>, rx: Receiver<Cmd>) {
    win::com_init();
    let (mut watching, mut popups, mut hide) = (false, false, false);
    let (mut last, mut seen, mut first) = (None, HashSet::new(), true);
    loop {
        let c = if watching || popups || hide {
            rx.recv_timeout(Duration::from_millis(500))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let mut ask = false;
        match c {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                if win::AWAY != 0 {
                    continue;
                }
            }
            Ok(Cmd::Watch(on)) => {
                watching = on;
                if !on {
                    continue;
                }
                (ask, last) = (true, None);
            }
            Ok(Cmd::Popups(show, none)) => {
                (popups, hide) = (show, none);
                if !hide {
                    win::hide_notices(false);
                }
                if !(popups || hide) {
                    banners::on(None);
                    continue;
                }
                (ask, first) = (true, true);
            }
            Ok(Cmd::RemoveAll) => {
                if win::AWAY != 0 {
                    println!("would remove all");
                    continue;
                }
                if let Ok(l) = UserNotificationListener::Current() {
                    let _ = l.ClearNotifications();
                }
            }
            Ok(Cmd::Remove(ids)) => {
                if win::AWAY != 0 {
                    println!("would remove {ids:?}");
                    continue;
                }
                if let Ok(l) = UserNotificationListener::Current() {
                    for i in ids {
                        let _ = l.RemoveNotification(i);
                    }
                }
            }
        }
        let now = read(ask);
        if popups || hide {
            match &now {
                // Windows keeps its popups where it doesn't let us show any.
                None => {
                    if ask {
                        banners::on(None);
                        win::hide_notices(false);
                    }
                }
                Some(v) => {
                    // It is a new window whenever Windows starts that part of itself again.
                    if hide {
                        win::hide_notices(true);
                    }
                    if first {
                        banners::off(&[]);
                    }
                    let new = fresh(&mut seen, v, first, Local::now());
                    first = false;
                    if !new.is_empty() {
                        let new: Vec<Note> = new.into_iter().filter(|n| !banners::unwanted(&n.app)).collect();
                        banners::off(&new.iter().map(|n| n.app.as_str()).collect::<Vec<_>>());
                        if popups
                            && !new.is_empty()
                            && (crate::system::focus() != Some(true) || crate::system::quieted())
                            && proxy.send_event(Event::Popup(new)).is_err()
                        {
                            return;
                        }
                    }
                }
            }
        }
        let now = Some(now);
        if watching && now != last {
            last = now.clone();
            if let Some(n) = now
                && proxy.send_event(Event::Notes(n)).is_err()
            {
                return;
            }
        }
    }
}

/// What a click on a notification does: an open window of its app, or else the app.
pub fn open(sh: &Shared, n: &Note) -> Option<Act> {
    // Its own link leads to more than the app: a new screenshot, say.
    if let Some(l) = crate::toast::link(n.id) {
        return Some(Act::Open(l));
    }
    let mine = |a: &str, name: &str| a.eq_ignore_ascii_case(&n.app) || name == n.name;
    let act = sh
        .snap
        .windows
        .iter()
        .filter(|w| mine(&w.app, &w.name))
        .min_by_key(|w| w.z)
        .map(|w| Act::Activate(w.hwnd))
        .or_else(|| {
            (!n.app.is_empty()).then(|| {
                Act::Launch(
                    sh.apps
                        .iter()
                        .find(|a| mine(&a.id, &a.name))
                        .map_or(n.app.clone(), |a| a.id.clone()),
                )
            })
        });
    if win::AWAY != 0 {
        println!("would open {act:?}");
        return None;
    }
    act
}

// ------------------------------------------------------------------ the pane

pub const WIDE: f32 = 344.0;
const GAP: f32 = 10.0;
pub const BUTTON: egui::Vec2 = vec2(160.0, 27.0);
/// Its text, and how much further down it is than a card would be.
pub const LETTERS: f32 = 11.25;
pub const DROP: f32 = 6.0;
pub const CLEAR: &str = "Clear All Notifications";
/// Panes that aren't a notification.
const ALL: u32 = u32::MAX;
const DAYS: u32 = u32::MAX - 1;
const EMPTY: u32 = u32::MAX - 2;
const TITLE: u32 = u32::MAX - 3;
const HEADS: u32 = u32::MAX - 10;

const NAME: &str = "Notification Center";
/// A blurred shadow made of copies: how far each is moved, a little further down than up, and how much of it there is.
fn soft() -> impl Iterator<Item = (egui::Vec2, f32)> {
    const FAR: i32 = 4;
    (-FAR..=FAR)
        .flat_map(|y| (-FAR..=FAR).map(move |x| (x, y)))
        .filter(|(x, y)| x * x + y * y <= FAR * FAR)
        .map(|(x, y)| {
            (
                vec2(x as f32, y as f32 + 1.0),
                0.045 * (-((x * x + y * y) as f32) / 6.5).exp(),
            )
        })
}

/// Below the menu bar at the right, where popups and the Notification Center both start. Sets the scale, too.
pub fn corner(f: &mut Float, sh: &Shared) -> (i32, i32) {
    let (w, size, scr) = (win::scale(&f.window) as f32, sh.cfg.notes.size, win::screen());
    f.scale = w * size;
    let bar = if sh.cfg.bar.enabled { sh.cfg.bar.height * w } else { 0.0 };
    (
        scr.right - ((WIDE + 10.0) * f.scale) as i32,
        scr.top + (bar + 10.0 * f.scale) as i32,
    )
}

#[derive(Clone, PartialEq, Debug)]
enum What {
    ClearAll,
    Clear(Vec<u32>),
    Open(u32),
    More(String),
    Less(String),
    Month(i32),
    Today,
    Access,
}

type Shown = (u32, Card, egui::Vec2, egui::Vec2);

pub struct Center {
    pub float: Float,
    pub tx: Sender<Cmd>,
    asked: (bool, bool),
    calendar: bool,
    /// Only the calendar shows, no notifications.
    only: bool,
    notes: Option<Notes>,
    /// Taken away here; Windows' list follows a moment later.
    gone: HashSet<u32>,
    /// Apps whose notifications are all shown.
    unfolded: HashSet<String>,
    icons: HashMap<String, Option<TextureHandle>>,
    month: NaiveDate,
    monday: bool,
    /// Everything that can be clicked, the later ones on top.
    hits: Vec<(Rect, What)>,
    hover: Option<What>,
    scroll: f32,
    /// How high everything is, and how high the pane may be.
    tall: f32,
    most: f32,
    /// Scrolled, so everything moves at once.
    snap: bool,
    /// What was drawn last: its number, the card, where the card starts in its pane and its size.
    shown: Vec<Shown>,
    /// Cleared cards that are still sliding away.
    leaving: Vec<Shown>,
    /// The last ones were cleared: it closes once they are out of view.
    done: bool,
    through: bool,
    buttons: bool,
    closed: Option<Instant>,
    next: Instant,
}

/// How long ago, in as few words as macOS.
fn ago(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let m = (now - at).num_minutes();
    match m {
        ..1 => "now".into(),
        1..60 => format!("{m}m ago"),
        60..360 => format!("{}h ago", m / 60),
        _ if at.date_naive() == now.date_naive() => at.format("%H:%M").to_string(),
        _ if (now.date_naive() - at.date_naive()).num_days() < 7 => at.format("%a %H:%M").to_string(),
        _ => at.format("%b %-d").to_string(),
    }
}
/// The days a page of the calendar shows, in weeks.
fn page(month: NaiveDate, monday: bool) -> Vec<NaiveDate> {
    let first = month.with_day(1).unwrap_or(month);
    let before = if monday {
        first.weekday().num_days_from_monday()
    } else {
        first.weekday().num_days_from_sunday()
    };
    let start = first - chrono::Duration::days(before as i64);
    let days = (first + Months::new(1) - first).num_days() as u32;
    (0..(before + days).div_ceil(7) * 7)
        .map(|i| start + chrono::Duration::days(i as i64))
        .collect()
}
/// The number of an app's heading; it stays the same when other apps come and go.
fn head(name: &str) -> u32 {
    HEADS
        - name
            .bytes()
            .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32))
            % (1 << 30)
}
/// Notifications by app, the app with the newest first.
fn groups(v: &[Note]) -> Vec<(String, Vec<&Note>)> {
    let mut out: Vec<(String, Vec<&Note>)> = vec![];
    for n in v {
        match out.iter_mut().find(|g| g.0 == n.name) {
            Some(g) => g.1.push(n),
            None => out.push((n.name.clone(), vec![n])),
        }
    }
    out
}

impl Center {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize, proxy: EventLoopProxy<Event>) -> Self {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || run(proxy, rx));
        Self {
            float: Float::new(gpu, window, hwnd),
            tx,
            asked: (false, false),
            calendar: true,
            only: false,
            notes: None,
            gone: HashSet::new(),
            unfolded: HashSet::new(),
            icons: HashMap::new(),
            month: Local::now().date_naive(),
            monday: win::week_starts_monday(),
            hits: vec![],
            hover: None,
            scroll: 0.0,
            tall: 0.0,
            most: 0.0,
            snap: false,
            shown: vec![],
            leaving: vec![],
            done: false,
            through: true,
            buttons: false,
            closed: None,
            next: Instant::now(),
        }
    }
    pub fn toggle(&mut self, gpu: &Gpu, sh: &Shared) {
        self.turn(gpu, sh, false);
    }
    #[cfg(feature = "offscreen")]
    pub fn only_days(&self) -> bool {
        self.only
    }
    /// The same for the calendar alone.
    pub fn toggle_calendar(&mut self, gpu: &Gpu, sh: &Shared) {
        self.turn(gpu, sh, true);
    }
    fn turn(&mut self, gpu: &Gpu, sh: &Shared, only: bool) {
        // The press that closed it must not open it again, but one may take the other's place.
        let was = self.float.open || self.closed.is_some_and(|t| t.elapsed().as_millis() < 250);
        self.close();
        if was && self.only == only {
            return;
        }
        self.only = only;
        let at = corner(&mut self.float, sh);
        self.most = (win::screen().bottom - at.1) as f32 / self.float.scale - 10.0;
        (self.month, self.monday, self.scroll, self.buttons, self.notes) = (
            Local::now().date_naive(),
            win::week_starts_monday(),
            0.0,
            win::mouse_down(),
            None,
        );
        self.calendar = sh.cfg.notes.calendar;
        self.gone.clear();
        self.shown.clear();
        self.leaving.clear();
        self.done = false;
        self.unfolded.clear();
        let _ = self.tx.send(Cmd::Watch(!only));
        self.float.show_many(gpu, sh, at, vec2(WIDE, self.most));
        self.draw(gpu);
        self.through = true;
        win::set_chrome(self.float.hwnd, true);
        self.float.appear();
    }
    /// Switches our popups on or off, and Windows' the other way.
    /// Whether ours show, and whether Windows' own are gone altogether.
    pub fn popups(&mut self, show: bool, hide: bool) {
        if self.asked != (show, hide) {
            self.asked = (show, hide);
            let _ = self.tx.send(Cmd::Popups(show, hide));
        }
    }
    pub fn mark(&mut self) {
        self.float.dirty = true;
    }
    /// The next click is on another monitor, so it isn't the one that closed it.
    pub fn elsewhere(&mut self) {
        self.closed = None;
    }
    pub fn close(&mut self) {
        if self.float.open {
            self.float.fade_out();
            // It is out of the way already.
            win::set_chrome(self.float.hwnd, true);
            self.closed = Some(Instant::now());
            let _ = self.tx.send(Cmd::Watch(false));
        }
    }
    pub fn update(&mut self, sh: &Shared, n: Notes) {
        for n in n.iter().flatten() {
            if !self.icons.contains_key(&n.app) {
                self.icons.insert(n.app.clone(), None);
                if !n.app.is_empty() {
                    sh.worker.request_icon(&n.app, Art::Plain);
                }
            }
        }
        (self.notes, self.float.dirty) = (Some(n), true);
    }
    pub fn icon(&mut self, id: &str, i: Option<&Icon>) {
        if self.icons.contains_key(id)
            && let Some(i) = i
        {
            let t = self
                .float
                .ctx
                .load_texture(id, i.art[0].clone(), egui::TextureOptions::LINEAR);
            self.icons.insert(id.into(), Some(t));
            self.float.dirty = true;
        }
    }
    pub fn wheel(&mut self, lines: f32) {
        let to = (self.scroll - lines * 46.0).clamp(0.0, (self.tall - self.most).max(0.0));
        if to != self.scroll {
            (self.scroll, self.snap, self.float.dirty) = (to, true, true);
        }
    }
    fn hit(&self, c: (i32, i32)) -> Option<What> {
        if !self.float.open {
            return None;
        }
        let at = self.float.at(c);
        self.hits.iter().rev().find(|h| h.0.contains(at)).map(|h| h.1.clone())
    }
    fn list(&self) -> Vec<Note> {
        if self.only {
            return vec![];
        }
        self.notes
            .iter()
            .flatten()
            .flatten()
            .filter(|n| !self.gone.contains(&n.id))
            .cloned()
            .collect()
    }
    fn remove(&mut self, ids: Vec<u32>) {
        self.gone.extend(&ids);
        self.done = self.list().is_empty();
        let _ = self.tx.send(Cmd::Remove(ids));
    }

    pub fn click(&mut self, sh: &Shared, c: (i32, i32)) -> Option<Act> {
        let what = self.hit(c)?;
        self.float.dirty = true;
        // What was pressed may be gone by the next look; that press must not count as one beside it.
        self.buttons = true;
        match what {
            What::ClearAll => {
                let v = self.list().iter().map(|n| n.id).collect();
                self.remove(v);
            }
            What::Clear(v) => self.remove(v),
            What::More(a) => {
                self.unfolded.insert(a);
            }
            What::Less(a) => {
                self.unfolded.remove(&a);
            }
            What::Month(by) => {
                self.month = if by > 0 {
                    self.month.with_day(1)? + Months::new(1)
                } else {
                    self.month.with_day(1)? - Months::new(1)
                }
            }
            What::Today => self.month = Local::now().date_naive(),
            What::Access => {
                self.close();
                return Some(Act::Open("ms-settings:privacy-notifications".into()));
            }
            What::Open(id) => {
                let n = self.list().into_iter().find(|n| n.id == id)?;
                let act = open(sh, &n);
                self.remove(vec![id]);
                self.close();
                return act;
            }
        }
        self.scroll = self.scroll.min((self.tall - self.most).max(0.0));
        None
    }

    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: (i32, i32)) -> bool {
        if self.float.fading() {
            if self.float.step(dt) {
                self.draw(gpu);
            }
            return true;
        }
        if !self.float.open {
            return false;
        }
        let hover = self.hit(c);
        // Between the cards, clicks belong to whatever is there.
        let through = hover.is_none() && !self.float.over(c);
        if through != self.through {
            self.through = through;
            win::set_chrome(self.float.hwnd, through);
        }
        let down = win::mouse_down();
        if (down && !self.buttons && self.through) || win::escape_down() || sh.full() {
            self.close();
            return false;
        }
        self.buttons = down;
        self.float.dirty |= hover != self.hover;
        self.hover = hover;
        // "3m ago" grows older while it is open.
        if self.next <= Instant::now() {
            self.next = Instant::now() + Duration::from_secs(20);
            self.float.dirty = true;
        }
        let moving = self.float.step(dt);
        if moving || self.float.dirty {
            self.draw(gpu);
        }
        if self.done && !self.float.any_leaving() {
            self.done = false;
            // A new one may have come meanwhile.
            if self.list().is_empty() {
                self.close();
                return true;
            }
        }
        moving || self.float.dirty
    }

    /// Everything there is to show, from the top, without the button.
    fn cards(&self) -> Vec<(u32, Card)> {
        if self.only {
            return vec![(DAYS, Card::Days(page(self.month, self.monday)))];
        }
        let list = self.list();
        let mut out = vec![(TITLE, Card::Title)];
        match &self.notes {
            None => {}
            Some(None) => out.push((EMPTY, Card::Denied)),
            // What was the button says so.
            _ if list.is_empty() => out.push((ALL, Card::Empty)),
            _ => {
                for (name, v) in groups(&list).into_iter() {
                    let open = v.len() > 1 && self.unfolded.contains(&name);
                    let ids: Vec<u32> = v.iter().map(|n| n.id).collect();
                    if open {
                        out.push((head(&name), Card::Head(name, ids)));
                        for n in v {
                            out.push((n.id, Card::Note(n.clone(), 0, vec![n.id])));
                        }
                    } else {
                        out.push((v[0].id, Card::Note(v[0].clone(), v.len() - 1, ids)));
                    }
                }
            }
        }
        if self.calendar {
            out.push((DAYS, Card::Days(page(self.month, self.monday))));
        }
        out
    }

    fn draw(&mut self, gpu: &Gpu) {
        let (fade, ink, now, round) = (self.float.fade(), self.float.ink(), Local::now(), self.float.radius());
        // Cleared ones slide away; those that are only folded or scrolled out don't.
        let none = self.list().is_empty();
        let (mut off, stay): (Vec<Shown>, Vec<Shown>) =
            std::mem::take(&mut self.shown)
                .into_iter()
                .partition(|(id, c, ..)| match c {
                    Card::Note(..) => self.gone.contains(id),
                    Card::Head(_, ids) => ids.iter().all(|i| self.gone.contains(i)),
                    _ => false,
                });
        drop(stay);
        // From the bottom up, so that the button can follow them.
        if none {
            off.reverse();
        }
        self.float.leave(&off.iter().map(|s| s.0).collect::<Vec<_>>());
        self.leaving.append(&mut off);
        let float = &self.float;
        self.leaving.retain(|s| float.leaving(s.0).is_some());
        let (mut cards, hover, snap) = (self.cards(), self.hover.clone(), std::mem::take(&mut self.snap));
        let pale = |a: f32| ink.gamma_multiply(a * fade);
        let (l, r) = (MARGIN, MARGIN + WIDE);
        // How high each is, laid out the way it will be drawn.
        let p = self.float.ctx.layer_painter(egui::LayerId::background());
        let mut y = MARGIN;
        let mut full: Vec<Rect> = cards
            .iter()
            .map(|(_, c)| {
                let size = match c {
                    Card::Note(n, more, _) => vec2(
                        WIDE,
                        (text_lines(&p, n, *more, &pale)
                            .iter()
                            .map(|g| g.size().y + 2.0)
                            .sum::<f32>()
                            + 24.0)
                            .max(60.0),
                    ),
                    Card::Title => vec2(WIDE, 30.0),
                    Card::Head(..) => vec2(WIDE, 36.0),
                    Card::Denied => vec2(WIDE, 52.0),
                    Card::Empty => BUTTON,
                    Card::Days(d) => vec2(WIDE, 68.0 + d.len() as f32 / 7.0 * 31.0),
                };
                if matches!(c, Card::Empty) {
                    y += DROP;
                }
                let b = Rect::from_min_size(pos2((l + r - size.x) / 2.0, y), size);
                // The title belongs to what is below it.
                y = b.bottom() + if matches!(c, Card::Title) { 2.0 } else { GAP };
                b
            })
            .collect();
        // The button stays at the bottom while the rest scrolls.
        let clear = !self.list().is_empty();
        let foot = if clear { BUTTON.y + GAP + DROP } else { 0.0 };
        self.tall = y - GAP - MARGIN + foot;
        self.scroll = self.scroll.clamp(0.0, (self.tall - self.most).max(0.0));
        let limit = MARGIN + self.most - foot;
        let up = vec2(0.0, -self.scroll);
        // It goes up as the last ones leave, not through them.
        if let Some(y) = self.float.floor() {
            for (b, c) in full.iter_mut().zip(&cards) {
                if matches!(c.1, Card::Empty) {
                    *b = b.translate(vec2(0.0, (y + GAP + DROP - b.top()).max(0.0)));
                }
            }
        }
        // Only what is in view gets a pane, and only as much of it.
        let seen: Vec<(usize, Rect)> = full
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let b = b.translate(up);
                (i, b.with_min_y(b.top().max(MARGIN)).with_max_y(b.bottom().min(limit)))
            })
            .filter(|(_, b)| b.height() >= BUTTON.y)
            .collect();
        let mut at: Vec<(u32, Rect)> = seen
            .iter()
            .map(|(i, b)| (cards[*i].0, *b))
            .filter(|a| a.0 != TITLE)
            .collect();
        if clear {
            at.push((
                ALL,
                Rect::from_min_size(
                    pos2((l + r - BUTTON.x) / 2.0, (y - self.scroll).min(limit + GAP) + DROP),
                    BUTTON,
                ),
            ));
        }
        self.float.arrange(&at, snap, none);
        // Where the glass is right now, and the whole card around the part in view.
        let mut place: Vec<(usize, Rect, Rect)> = seen
            .iter()
            .filter_map(|(i, b)| {
                let g = if cards[*i].0 == TITLE {
                    *b
                } else {
                    self.float.pane_of(cards[*i].0)?
                };
                Some((*i, g, full[*i].translate(up + (g.min - b.min))))
            })
            .collect();
        let button = self.float.pane_of(ALL).filter(|_| clear);
        let live = cards.len();
        for (id, card, from, size) in &self.leaving {
            let Some(pane) = self.float.leaving(*id) else {
                continue;
            };
            place.push((cards.len(), pane, Rect::from_min_size(pane.min + *from, *size)));
            cards.push((*id, card.clone()));
        }
        let alphas: HashMap<u32, f32> = at
            .iter()
            .map(|a| a.0)
            .chain(self.leaving.iter().map(|s| s.0))
            .map(|id| (id, fade))
            .collect();
        let (icons, month) = (&self.icons, self.month);
        let mut hits: Vec<(Rect, What)> = vec![];
        self.float.paint_many(gpu, &alphas, |all| {
            hits.clear();
            // Crosses reach over the corner, so they come last.
            let mut crosses = vec![];
            for (i, pane, b) in &place {
                let (p, b) = (&all.with_clip_rect(*pane), *b);
                let hit = |hits: &mut Vec<(Rect, What)>, r: Rect, w: What| {
                    if *i < live {
                        hits.push((r.intersect(*pane), w))
                    }
                };
                match &cards[*i].1 {
                    // Just text on whatever is behind it, so a soft shadow keeps it readable.
                    Card::Title => {
                        let at = pos2(b.left() + 6.0, b.center().y);
                        let shade = if ink == Color32::WHITE {
                            Color32::BLACK
                        } else {
                            Color32::WHITE
                        };
                        for (off, much) in soft() {
                            p.text(
                                at + off,
                                Align2::LEFT_CENTER,
                                NAME,
                                gpu::bold(14.0),
                                shade.gamma_multiply(much * fade),
                            );
                        }
                        p.text(at, Align2::LEFT_CENTER, NAME, gpu::bold(14.0), pale(1.0));
                    }
                    Card::Empty => {
                        p.text(
                            b.center(),
                            Align2::CENTER_CENTER,
                            if self.leaving.is_empty() {
                                "No Notifications"
                            } else {
                                CLEAR
                            },
                            gpu::bold(LETTERS),
                            pale(0.85),
                        );
                    }
                    Card::Denied => {
                        p.text(
                            b.center(),
                            Align2::CENTER_CENTER,
                            "Windows doesn't let mac larp see notifications. Allow it",
                            gpu::font(12.5),
                            pale(0.85),
                        );
                        hit(&mut hits, b, What::Access);
                    }
                    Card::Head(name, ids) => {
                        p.text(
                            pos2(b.left() + 14.0, b.center().y),
                            Align2::LEFT_CENTER,
                            name,
                            gpu::bold(13.0),
                            pale(1.0),
                        );
                        let mut right = b.right() - 8.0;
                        for (t, w) in [
                            ("Clear", What::Clear(ids.clone())),
                            ("Show Less", What::Less(name.clone())),
                        ] {
                            let g = p.layout_no_wrap(t.into(), gpu::font(12.0), pale(0.9));
                            let c = Rect::from_min_max(
                                pos2(right - g.size().x - 18.0, b.center().y - 11.0),
                                pos2(right, b.center().y + 11.0),
                            );
                            p.rect_filled(
                                c,
                                11.0,
                                pale(if hover.as_ref() == Some(&w) {
                                    0.1 + crate::skin::marks().pointed
                                } else {
                                    0.1
                                }),
                            );
                            p.galley(c.center() - g.size() / 2.0, g, ink);
                            hit(&mut hits, c, w);
                            right = c.left() - 6.0;
                        }
                    }
                    Card::Note(n, more, ids) => {
                        let what = if *more > 0 {
                            What::More(n.name.clone())
                        } else {
                            What::Open(n.id)
                        };
                        let cross = What::Clear(ids.clone());
                        let on = *i < live && (hover.as_ref() == Some(&what) || hover.as_ref() == Some(&cross));
                        if on {
                            p.rect_filled(
                                *pane,
                                round.min(pane.height() / 2.0),
                                pale(crate::skin::marks().pointed),
                            );
                        }
                        hit(&mut hits, b, what);
                        let pic = Rect::from_center_size(pos2(b.left() + 32.0, b.center().y), vec2(36.0, 36.0));
                        match icons.get(&n.app).and_then(|i| i.as_ref()) {
                            Some(t) => {
                                p.image(
                                    t.id(),
                                    pic,
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE.gamma_multiply(fade),
                                );
                            }
                            None => {
                                p.rect_filled(pic, 9.0, pale(0.15));
                                p.text(
                                    pic.center(),
                                    Align2::CENTER_CENTER,
                                    "\u{EA8F}",
                                    gpu::icons(17.0),
                                    pale(0.9),
                                );
                            }
                        }
                        let lines = text_lines(p, n, *more, &pale);
                        let mut t = b.center().y - (lines.iter().map(|g| g.size().y + 2.0).sum::<f32>() - 2.0) / 2.0;
                        for (k, g) in lines.into_iter().enumerate() {
                            let h = g.size().y;
                            if k == 0 {
                                p.text(
                                    pos2(b.right() - 14.0, t + h / 2.0),
                                    Align2::RIGHT_CENTER,
                                    ago(n.at, now),
                                    gpu::font(11.5),
                                    pale(0.62),
                                );
                            }
                            p.galley(pos2(b.left() + 62.0, t), g, ink);
                            t += h + 2.0;
                        }
                        if on && b.top() >= pane.top() - 1.0 {
                            crosses.push((b.left_top() + vec2(4.0, 4.0), cross));
                        }
                    }
                    Card::Days(days) => {
                        let (y, cell) = (b.top(), (WIDE - 20.0) / 7.0);
                        p.text(
                            pos2(b.left() + 14.0, y + 22.0),
                            Align2::LEFT_CENTER,
                            month.format("%B %Y").to_string(),
                            gpu::bold(14.0),
                            pale(1.0),
                        );
                        hit(
                            &mut hits,
                            Rect::from_min_size(pos2(b.left() + 6.0, y + 8.0), vec2(170.0, 28.0)),
                            What::Today,
                        );
                        for (x, g, by) in [(b.right() - 48.0, "\u{E76B}", -1), (b.right() - 20.0, "\u{E76C}", 1)] {
                            let c = Rect::from_center_size(pos2(x, y + 22.0), vec2(26.0, 26.0));
                            if hover == Some(What::Month(by)) {
                                p.rect_filled(c, 8.0, pale(crate::skin::marks().pointed));
                            }
                            p.text(c.center(), Align2::CENTER_CENTER, g, gpu::icons(11.0), pale(0.9));
                            hit(&mut hits, c, What::Month(by));
                        }
                        for (i, d) in days.iter().enumerate() {
                            let c = pos2(
                                b.left() + 10.0 + cell * (i as f32 % 7.0 + 0.5),
                                y + 76.0 + 31.0 * (i / 7) as f32,
                            );
                            if i < 7 {
                                p.text(
                                    pos2(c.x, y + 49.0),
                                    Align2::CENTER_CENTER,
                                    d.format("%a").to_string(),
                                    gpu::font(11.0),
                                    pale(0.5),
                                );
                            }
                            let today = *d == now.date_naive();
                            if today {
                                p.circle_filled(c, 14.0, crate::accent::deep().gamma_multiply(fade));
                            }
                            p.text(
                                c,
                                Align2::CENTER_CENTER,
                                d.day().to_string(),
                                if today { gpu::bold(12.5) } else { gpu::font(12.5) },
                                if today {
                                    Color32::WHITE.gamma_multiply(fade)
                                } else {
                                    pale(if d.month() == month.month() { 0.95 } else { 0.3 })
                                },
                            );
                        }
                    }
                }
            }
            if let Some(b) = button {
                if hover == Some(What::ClearAll) {
                    all.rect_filled(b, b.height() / 2.0, pale(crate::skin::marks().pointed));
                }
                all.text(b.center(), Align2::CENTER_CENTER, CLEAR, gpu::bold(LETTERS), pale(1.0));
                hits.push((b, What::ClearAll));
            }
            for (at, w) in crosses {
                all.circle_filled(
                    at,
                    10.0,
                    if hover.as_ref() == Some(&w) {
                        Color32::from_gray(120)
                    } else {
                        Color32::from_gray(80)
                    },
                );
                all.text(at, Align2::CENTER_CENTER, "\u{E711}", gpu::icons(8.5), Color32::WHITE);
                hits.push((Rect::from_center_size(at, vec2(22.0, 22.0)), w));
            }
        });
        self.hits = hits;
        self.shown = place
            .iter()
            .filter(|p| p.0 < live)
            .map(|(i, pane, b)| (cards[*i].0, cards[*i].1.clone(), b.min - pane.min, b.size()))
            .collect();
    }
}

#[derive(Clone)]
enum Card {
    /// With how many more of its app, and what its cross takes away.
    Note(Note, usize, Vec<u32>),
    Head(String, Vec<u32>),
    Days(Vec<NaiveDate>),
    Title,
    Empty,
    Denied,
}

/// What a card says, line by line; the time goes next to the first.
fn text_lines(p: &Painter, n: &Note, more: usize, pale: &dyn Fn(f32) -> Color32) -> Vec<Arc<egui::Galley>> {
    let wide = WIDE - 76.0;
    let text = |t: &str, font: egui::FontId, a: f32, rows: usize, wide: f32| {
        let mut job = egui::text::LayoutJob::single_section(t.into(), egui::TextFormat::simple(font, pale(a)));
        job.wrap = egui::text::TextWrapping {
            max_width: wide,
            max_rows: rows,
            break_anywhere: false,
            overflow_character: Some('…'),
        };
        p.layout_job(job)
    };
    let named = n.title != n.name && !n.name.is_empty();
    [
        named.then(|| text(&n.name, gpu::font(11.5), 0.62, 1, wide - 64.0)),
        (!n.title.is_empty()).then(|| {
            text(
                &n.title,
                gpu::bold(13.5),
                1.0,
                1,
                if named { wide } else { wide - 64.0 },
            )
        }),
        (!n.body.is_empty()).then(|| text(&n.body, gpu::font(13.0), 0.92, 3, wide)),
        (more > 0).then(|| text(&format!("{more} more"), gpu::font(11.5), 0.62, 1, wide)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub fn lines(e: &winit::event::MouseScrollDelta) -> f32 {
    match e {
        winit::event::MouseScrollDelta::LineDelta(_, y) => *y,
        winit::event::MouseScrollDelta::PixelDelta(p) => p.y as f32 / 46.0,
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Center {
    pub fn fill(&mut self, sh: &Shared, v: Vec<Note>) {
        self.update(sh, Some(v));
    }
    /// Where the title is, before anything is scrolled.
    pub fn title() -> Rect {
        Rect::from_min_size(pos2(MARGIN, MARGIN), vec2(WIDE, 30.0))
    }
    /// Clears the first one, or all.
    pub fn clear(&mut self, all: bool) -> usize {
        let mut v: Vec<u32> = self.list().iter().map(|n| n.id).collect();
        v.truncate(if all { v.len() } else { 1 });
        self.remove(v);
        self.float.dirty = true;
        self.list().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_pages_are_whole_weeks() {
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let v = page(d(2026, 12, 23), true);
        assert_eq!((v[0], v[v.len() - 1], v.len()), (d(2026, 11, 30), d(2027, 1, 3), 35));
        assert_eq!(page(d(2026, 2, 5), false).len(), 28, "February 2026 starts on a Sunday");
        for m in 1..=12 {
            for monday in [true, false] {
                let v = page(d(2027, m, 9), monday);
                assert!(
                    v.len().is_multiple_of(7)
                        && v.contains(&d(2027, m, 1))
                        && v.contains(&(d(2027, m, 1) + Months::new(1) - chrono::Duration::days(1)))
                );
            }
        }
    }
    #[test]
    fn notifications_are_grouped_by_app_newest_first() {
        let v = sample();
        let g = groups(&v);
        assert_eq!(
            g.iter().map(|g| (g.0.as_str(), g.1.len())).collect::<Vec<_>>(),
            [("File Explorer", 1), ("Calculator", 3), ("Windows", 1)]
        );
        let now = Local::now();
        assert_eq!(
            (
                ago(now, now),
                ago(now - chrono::Duration::minutes(5), now),
                ago(now - chrono::Duration::minutes(130), now)
            ),
            ("now".into(), "5m ago".into(), "2h ago".into())
        );
    }
    #[test]
    fn only_new_notifications_pop_up() {
        let (now, mut seen) = (Local::now(), HashSet::new());
        let v = sample();
        assert!(
            fresh(&mut seen, &v[1..], true, now).is_empty(),
            "what was there at the start"
        );
        assert_eq!(
            fresh(&mut seen, &v, false, now)
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            [1]
        );
        assert!(fresh(&mut seen, &v, false, now).is_empty());
        seen.clear();
        assert_eq!(fresh(&mut seen, &v, false, now).len(), 1, "the others are too old");
    }
    /// What looking all the time costs: `cargo test --release looking -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn looking() {
        win::com_init();
        let _ = read(false);
        let (t, c) = (Instant::now(), win::cpu_time());
        for _ in 0..40 {
            let _ = read(false);
        }
        println!(
            "LOOK {:?} each, {:?} of processor, {} there, focus {:?}",
            t.elapsed() / 40,
            (win::cpu_time() - c) / 40,
            read(false).map_or(0, |v| v.len()),
            crate::system::focus()
        );
    }
    /// Who Windows says notifications are from.
    #[test]
    #[ignore]
    fn senders() {
        win::com_init();
        let l = UserNotificationListener::Current().unwrap();
        for n in l
            .GetNotificationsAsync(NotificationKinds::Toast)
            .unwrap()
            .join()
            .unwrap()
        {
            let i = n.AppInfo();
            println!(
                "SENDER {:?} aumid {:?} id {:?} name {:?}",
                i.as_ref().map(|_| ()),
                i.as_ref().map(|i| i.AppUserModelId()),
                i.as_ref().map(|i| i.Id()),
                i.as_ref().map(|i| i.DisplayInfo().and_then(|d| d.DisplayName()))
            );
        }
    }
}
