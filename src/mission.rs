// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Every open window at once, on Win + Tab: they shrink from where they are to a place of their own, and back again.
//! Every monitor shows its own.
use crate::config::Corner;
use crate::dock::Shared;
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::icons::{self, Icons};
use crate::keys;
use crate::stage::{self, Area, Thumb};
use crate::switch::{beside, one_line};
use crate::tile::paint_pane;
use crate::win::{self, Win};
use crate::worker::Icon;
use egui::{Align2, Color32, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::Window;

/// Between the windows and the edges of the pane they are on.
const PAD: f32 = 20.0;
/// How wide the line around the chosen window is.
const EDGE: f32 = 1.0;
/// How round the corners of Windows' own windows are, points.
const CORNER: f32 = 8.0;
/// The pane is like the one where a tile would go, and just as large as that, but dark, so that the windows stand out:
/// how light and how strong it is, and how strong the line around it.
const LOOK: (u8, f32) = (13, 0.3);
const LINE: f32 = 0.45;
const GAP: f32 = 22.0;
/// Above a window: its title.
const TITLE: f32 = 30.0;
/// No window is shown larger than this part of its size, or there would be nothing to see of it being small.
const MOST: f32 = 0.8;
/// A small window counts as at least this part of the height there is, or it would be tiny beside large ones.
const LEAST: f32 = 0.45;
/// How fast windows go to their places.
const PACE: f32 = 13.0;
/// How long the pointer has to stay in the corner.
const REST: Duration = Duration::from_millis(200);

/// Places for windows of these sizes and centres in rows: all made smaller by the same, in about the order they are on
/// the screen, and as large as `room` allows. Every place has room for a title of this height.
fn spread(wins: &[(Vec2, Pos2)], room: Vec2, title: f32) -> Vec<Rect> {
    let n = wins.len();
    let sizes: Vec<Vec2> = wins
        .iter()
        .map(|(s, _)| {
            let s = s.max(Vec2::splat(1.0));
            s * (room.y * LEAST / s.y).min(room.x * LEAST / s.x).max(1.0)
        })
        .collect();
    let mut down: Vec<usize> = (0..n).collect();
    down.sort_by(|a, b| wins[*a].1.y.total_cmp(&wins[*b].1.y));
    let mut best: Option<(f32, Vec<Vec<usize>>)> = None;
    for rows in 1..=n {
        // The first rows get one more where it doesn't come out even.
        let mut left = &down[..];
        let mut all = vec![];
        for r in 0..rows {
            let (mine, rest) = left.split_at(left.len().div_ceil(rows - r));
            let mut mine = mine.to_vec();
            mine.sort_by(|a, b| wins[*a].1.x.total_cmp(&wins[*b].1.x));
            all.push(mine);
            left = rest;
        }
        let high: f32 = all.iter().map(|r| tallest(r, &sizes)).sum();
        let mut k = ((room.y - rows as f32 * title - (rows - 1) as f32 * GAP) / high).min(MOST);
        for r in &all {
            let wide: f32 = r.iter().map(|i| sizes[*i].x).sum();
            k = k.min((room.x - (r.len() - 1) as f32 * GAP) / wide);
        }
        if best.as_ref().is_none_or(|b| k > b.0) {
            best = Some((k, all));
        }
    }
    let Some((k, all)) = best else { return vec![] };
    // With hundreds of windows there is no room for gaps; then they lie over each other.
    let k = k.max(0.01);
    let mut out = vec![Rect::NOTHING; n];
    let high: f32 = all.iter().map(|r| tallest(r, &sizes) * k + title + GAP).sum::<f32>() - GAP;
    let mut y = (room.y - high) / 2.0;
    for r in &all {
        let (row, wide) = (
            tallest(r, &sizes) * k,
            r.iter().map(|i| sizes[*i].x * k + GAP).sum::<f32>() - GAP,
        );
        let mut x = (room.x - wide) / 2.0;
        for i in r {
            let s = sizes[*i] * k;
            out[*i] = Rect::from_min_size(pos2(x, y + (row - s.y) / 2.0), s + vec2(0.0, title));
            x += s.x + GAP;
        }
        y += row + title + GAP;
    }
    out
}
fn tallest(row: &[usize], sizes: &[Vec2]) -> f32 {
    row.iter().map(|i| sizes[*i].y).fold(1.0, f32::max)
}

fn of(a: Area) -> Rect {
    Rect::from_min_max(pos2(a.0 as f32, a.1 as f32), pos2(a.2 as f32, a.3 as f32))
}
fn between(a: Rect, b: Rect, k: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * k, a.max + (b.max - a.max) * k)
}
/// How long the pictures stay for the chosen window to come to the front: without them another one would be seen first.
const LATE: Duration = Duration::from_millis(500);

/// Whether they still have to: it was chosen `since` then, and `front` is in front.
fn waits(chosen: Option<isize>, front: isize, since: Duration) -> bool {
    chosen.is_some_and(|h| h != front) && since < LATE
}

/// Where the picture of a window lies on the screen: some have invisible borders at the sides and below in it.
fn whole(frame: Area, (w, h): (i32, i32)) -> Rect {
    let r = of(frame);
    let more = vec2(w as f32 - r.width(), h as f32 - r.height());
    if more.x < 0.0 || more.y < 0.0 || more.x > 40.0 || more.y > 40.0 {
        return r;
    }
    Rect::from_min_max(r.min - vec2(more.x / 2.0, 0.0), r.max + vec2(more.x / 2.0, more.y))
}

struct Tile {
    win: Win,
    thumb: Option<Thumb>,
    /// Its place with the title, points in the window of the glass, and where it is on the way there.
    to: Rect,
    now: Rect,
}

impl Tile {
    /// Where its picture is by now, relative to the monitor.
    fn place(&self, float: &Float, on: Area, way: f32, title: f32, size: (i32, i32)) -> Option<Area> {
        let there = of(float.on_screen(body(self.now, title)));
        let r = between(whole(self.win.frame?, size), there, way).translate(-vec2(on.0 as f32, on.1 as f32));
        let px = |v: f32| v.round() as i32;
        Some((px(r.min.x), px(r.min.y), px(r.max.x), px(r.max.y)))
    }
}
/// A tile without its title.
fn body(r: Rect, title: f32) -> Rect {
    Rect::from_min_max(r.min + vec2(0.0, title), r.max)
}

/// What one monitor shows.
struct Board {
    rect: Area,
    float: Float,
    /// The windows are on one of its own, above the glass.
    stage: isize,
    /// Below the glass the desktop covers the real windows, or they would be seen twice.
    floor: isize,
    desktop: Option<(Thumb, Area)>,
    /// Where it does.
    below: Area,
    tiles: Vec<Tile>,
    icons: Icons,
}

pub struct Overview {
    /// One for every monitor, made when it is first needed.
    boards: Vec<Board>,
    /// How many of them are in use this time.
    used: usize,
    pub on: bool,
    /// How far the windows are from where they really are to their places.
    way: f32,
    /// The board and the tile that is chosen.
    pick: Option<(usize, usize)>,
    pointer: (i32, i32),
    title: f32,
    /// Since when the pointer is in the corner; None once that has counted.
    corner: Option<Option<Instant>>,
    /// A press outside, or the one that opened it, isn't a choice.
    held: bool,
    /// The window that was gone to, until everything is back in its place.
    chosen: Option<isize>,
    left: Instant,
    /// What was minimized for it, for the full test.
    #[cfg(feature = "offscreen")]
    pub sent: Vec<isize>,
}

impl Overview {
    pub fn new() -> Self {
        Self {
            boards: vec![],
            used: 0,
            on: false,
            way: 0.0,
            pick: None,
            pointer: (0, 0),
            title: TITLE,
            corner: None,
            held: false,
            chosen: None,
            left: Instant::now(),
            #[cfg(feature = "offscreen")]
            sent: vec![],
        }
    }
    /// It is there, or on its way out.
    pub fn there(&self) -> bool {
        self.used > 0
    }
    /// The desktop covers the real windows by now.
    pub fn covers(&self) -> bool {
        self.there() && veil(self.way) >= 0.5
    }
    /// `window` makes one more window for a monitor.
    pub fn open(&mut self, gpu: &Gpu, sh: &Shared, mut window: impl FnMut() -> (Arc<Window>, isize)) {
        self.gone();
        let since = Instant::now();
        let all: Vec<Area> = if sh.snap.displays.is_empty() {
            vec![sh.snap.screen]
        } else {
            sh.snap.displays.iter().map(|d| d.rect).collect()
        };
        while self.boards.len() < all.len() {
            let (w, h) = window();
            let mut float = Float::new(gpu, w, h).cleared();
            (float.pace, float.bare) = (3.0, true);
            self.boards.push(Board {
                rect: (0, 0, 1, 1),
                float,
                stage: stage::window(),
                floor: stage::window(),
                desktop: None,
                below: (0, 0, 1, 1),
                tiles: vec![],
                icons: Icons::default(),
            });
        }
        self.title = if sh.cfg.mission.names { TITLE } else { 0.0 };
        (self.used, self.on, self.way, self.chosen) = (all.len(), true, 0.0, None);
        (self.pointer, self.held) = (win::cursor(), true);
        for (b, rect) in self.boards.iter_mut().zip(all) {
            b.show(gpu, sh, rect, self.title);
        }
        let front = sh.snap.foreground;
        self.pick = self.tile_of(front);
        if sh.cfg.reduce_motion {
            self.way = 1.0;
        }
        self.draw(gpu);
        for b in &self.boards[..self.used] {
            b.cover(b.floor, b.below);
            b.float.appear();
            win::stay_on_top(b.float.hwnd);
        }
        crate::config::detail(|| format!("all windows are out after {:?}", since.elapsed()));
    }
    /// The windows go above everything else, the menu bar and the dock included, but let every click through.
    pub fn above(&self) {
        for b in &self.boards[..self.used] {
            b.cover(b.stage, b.rect);
        }
    }
    fn each(&self) -> impl Iterator<Item = (usize, usize)> {
        let n = self.boards[..self.used].iter().map(|b| b.tiles.len());
        n.enumerate().flat_map(|(b, n)| (0..n).map(move |i| (b, i)))
    }
    /// The tile of this window, or else the first one.
    fn tile_of(&self, h: isize) -> Option<(usize, usize)> {
        self.each()
            .find(|(b, i)| self.boards[*b].tiles[*i].win.hwnd == h)
            .or_else(|| self.each().next())
    }
    /// The windows go back to where they are.
    pub fn close(&mut self) {
        if !std::mem::take(&mut self.on) {
            return;
        }
        for b in &mut self.boards[..self.used] {
            b.float.fade_out();
        }
    }
    /// All of it is gone at once.
    fn gone(&mut self) {
        for b in &mut self.boards[..self.used] {
            win::set_visible(b.stage, false);
            win::set_visible(b.floor, false);
            b.desktop = None;
            b.tiles.clear();
            b.float.close();
        }
        (self.used, self.on) = (0, false);
    }
    pub fn rest(&mut self, gpu: &Gpu, after: Duration) {
        if !self.there() {
            self.boards.iter_mut().for_each(|b| b.float.rest(gpu, after));
        }
    }
    fn go(&mut self) -> Option<isize> {
        let (b, i) = self.pick?;
        let board = self.boards.get_mut(b)?;
        let tile = board.tiles.get_mut(i)?;
        let h = tile.win.hwnd;
        // It lands in front of the others. The new picture is there before the old one goes, or it would blink.
        if let Some(new) = Thumb::new(board.stage, h) {
            if let Some(r) = tile.place(&board.float, board.rect, self.way, self.title, new.size()) {
                new.put(r, 1.0);
            }
            tile.thumb = Some(new);
        }
        self.close();
        (self.chosen, self.left) = (Some(h), Instant::now());
        // Windows only lets a program that was just used bring another one to the front.
        win::send_keys(&[0xFF]);
        Some(h)
    }
    /// Returns the window to go to.
    pub fn key(&mut self, what: keys::Switch) -> Option<isize> {
        if !self.on {
            return None;
        }
        let Some((b, i)) = self.pick else {
            self.close();
            return None;
        };
        match what {
            keys::Switch::Cancel | keys::Switch::Close => self.close(),
            keys::Switch::Type(_) => {}
            keys::Switch::Go => return self.go(),
            keys::Switch::Step(by) => {
                // As one reads them, over all monitors.
                let mut all: Vec<_> = self.each().collect();
                let at = |p: &(usize, usize)| self.boards[p.0].tiles[p.1].to;
                all.sort_by(|x, y| {
                    let (p, q) = (at(x), at(y));
                    let below = |a: Rect, b: Rect| a.center().y >= b.bottom();
                    let row = below(p, q) as i8 - below(q, p) as i8;
                    (x.0.cmp(&y.0)).then(row.cmp(&0)).then(p.left().total_cmp(&q.left()))
                });
                let now = all.iter().position(|p| *p == (b, i)).unwrap_or(0) as isize;
                self.pick = Some(all[(now + by).rem_euclid(all.len() as isize) as usize]);
            }
            keys::Switch::Row(by) => {
                let places: Vec<Rect> = self.boards[b].tiles.iter().map(|t| t.to).collect();
                self.pick = Some((b, beside(&places, i, by)));
            }
        }
        self.boards.iter_mut().for_each(|b| b.float.dirty = true);
        None
    }
    fn hit(&self, c: (i32, i32)) -> Option<(usize, usize)> {
        self.each().find(|(b, i)| {
            let b = &self.boards[*b];
            b.tiles[*i].to.expand(6.0).contains(b.float.at(c))
        })
    }
    pub fn owns(&self, id: winit::window::WindowId) -> bool {
        self.boards.iter().any(|b| b.float.window.id() == id)
    }
    /// Let go of the button on the glass: on a window goes to it, beside them back.
    pub fn click(&mut self, c: (i32, i32)) -> Option<isize> {
        if !self.on {
            return None;
        }
        match self.hit(c) {
            Some(p) => {
                self.pick = Some(p);
                self.go()
            }
            None => {
                self.close();
                None
            }
        }
    }
    /// Once everything is back in its place: the windows to minimize, if only the chosen one is to stay.
    pub fn others(&mut self, sh: &Shared) -> Vec<isize> {
        if self.there() {
            return vec![];
        }
        let Some(h) = self.chosen.take().filter(|_| sh.cfg.mission.alone) else {
            return vec![];
        };
        let all = &sh.snap.windows;
        // It may have been closed meanwhile, and then nothing would be left.
        let v: Vec<isize> = if all.iter().any(|w| w.hwnd == h) {
            let others = all.iter().filter(|w| w.hwnd != h && w.frame.is_some());
            others.map(|w| w.hwnd).collect()
        } else {
            vec![]
        };
        #[cfg(feature = "offscreen")]
        self.sent.clone_from(&v);
        v
    }
    pub fn icon(&mut self, id: &str, i: Option<&Icon>) {
        for b in &mut self.boards {
            b.float.dirty |= b.icons.got(id, i);
        }
    }
    /// Whether the pointer was just pushed into the corner that opens it.
    pub fn pushed(&mut self, sh: &Shared, c: (i32, i32)) -> bool {
        let s = sh.snap.screen;
        let (left, top) = (c.0 <= s.0 && c.0 > s.0 - 2, c.1 <= s.1 && c.1 > s.1 - 2);
        let (right, low) = (c.0 == s.2 - 1, c.1 == s.3 - 1);
        let there = sh.cfg.mission.enabled
            && !(sh.snap.fullscreen || win::mouse_down())
            && match sh.cfg.mission.corner {
                Corner::Off => false,
                Corner::TopLeft => left && top,
                Corner::TopRight => right && top,
                Corner::BottomLeft => left && low,
                Corner::BottomRight => right && low,
            };
        if !there {
            self.corner = None;
            return false;
        }
        let since = self.corner.get_or_insert_with(|| Some(Instant::now()));
        let now = since.is_some_and(|t| t.elapsed() >= REST);
        if now {
            *since = None;
        }
        now
    }
    /// True while something moves or may soon.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: (i32, i32)) -> bool {
        if !self.there() {
            return false;
        }
        let picked = self.pick.map(|(b, i)| self.boards[b].tiles[i].win.hwnd);
        for b in &mut self.boards[..self.used] {
            b.follow(sh, self.on, self.title);
        }
        self.pick = self.tile_of(picked.unwrap_or(0));
        let down = win::mouse_down();
        self.held &= down;
        if self.on && down && !self.held {
            // On the menu bar or the dock: what is clicked there counts, not this.
            let over = self.boards[..self.used].iter().any(|b| {
                let r = b.float.on_screen(b.float.pane());
                c.0 >= r.0 && c.0 < r.2 && c.1 >= r.1 && c.1 < r.3
            });
            if !over {
                self.close();
            }
        }
        if self.on && c != self.pointer {
            self.pointer = c;
            if let Some(p) = self.hit(c).filter(|p| Some(*p) != self.pick) {
                self.pick = Some(p);
                self.boards.iter_mut().for_each(|b| b.float.dirty = true);
            }
        }
        let to = self.on as u8 as f32;
        let old = self.way;
        let part = 1.0 - (-dt * PACE * sh.cfg.speed).exp();
        self.way = if sh.cfg.reduce_motion || (to - old).abs() < 0.002 {
            to
        } else {
            old + (to - old) * part
        };
        let mut moving = self.way != old;
        for b in &mut self.boards[..self.used] {
            moving |= b.float.step(dt) || b.float.dirty;
            for t in &mut b.tiles {
                let near = (t.to.min - t.now.min).length() + (t.to.max - t.now.max).length() < 0.5;
                moving |= t.now != t.to;
                t.now = if near || sh.cfg.reduce_motion {
                    t.to
                } else {
                    between(t.now, t.to, part)
                };
            }
        }
        if !self.on && self.way == 0.0 && !self.boards[..self.used].iter().any(|b| b.float.fading()) {
            // They lie exactly over the real windows by now.
            if win::AWAY != 0 || !waits(self.chosen, win::foreground(), self.left.elapsed()) {
                self.gone();
            }
            return true;
        }
        if moving {
            self.draw(gpu);
        }
        true
    }
    fn draw(&mut self, gpu: &Gpu) {
        for (n, b) in self.boards[..self.used].iter_mut().enumerate() {
            let pick = self.pick.filter(|p| p.0 == n && self.on).map(|p| p.1);
            b.draw(gpu, self.way, self.title, pick);
        }
    }
}

/// How much of the real windows the desktop covers: they are only seen while those that move are still about where they
/// are.
fn veil(way: f32) -> f32 {
    (way * 4.0).min(1.0)
}

impl Board {
    /// Puts a window of ours there and above all others.
    fn cover(&self, h: isize, r: Area) {
        win::place(h, r.0, r.1, r.2 - r.0, r.3 - r.1);
        win::set_visible(h, true);
        win::stay_on_top(h);
    }
    fn show(&mut self, gpu: &Gpu, sh: &Shared, rect: Area, title: f32) {
        self.rect = rect;
        self.float.scale = win::spot_of(rect).scale;
        // Over an app that has the monitor for itself there is no bar and no dock to leave room for.
        let full = sh.snap.full.contains(&rect) || sh.snap.fullscreen && rect == sh.snap.screen;
        let free = if full { rect } else { win::free_part(rect) };
        // Where no window lies behind the menu bar, the desktop is there already, with the darker top of the bar on it.
        let bar = (rect.0, rect.1, rect.2, free.1);
        let top = if sh.snap.covers(bar) { rect.1 } else { free.1 };
        self.below = (rect.0, top, rect.2, rect.3);
        let s = self.float.scale;
        let size = vec2((free.2 - free.0) as f32, (free.3 - free.1) as f32) / s;
        self.float.show(gpu, sh, (free.0, free.1), size, size);
        self.float.still(gpu);
        self.desktop = win::desktop().and_then(|(h, r)| Some((Thumb::new(self.floor, h)?, r)));
        self.tiles.clear();
        self.icons.tidy();
        self.follow(sh, true, title);
        for t in &mut self.tiles {
            t.now = t.to;
        }
    }
    /// Takes over which windows there are, and where.
    fn follow(&mut self, sh: &Shared, on: bool, title: f32) {
        let mut wins: Vec<&Win> = sh
            .snap
            .windows
            .iter()
            .filter(|w| {
                w.frame
                    .is_some_and(|f| sh.snap.displays.is_empty() || sh.snap.home(f) == self.rect)
            })
            .collect();
        // Those in front come last, so that they lie over the others on the way.
        wins.sort_by_key(|w| std::cmp::Reverse(w.z));
        let same =
            self.tiles.len() == wins.len() && wins.iter().all(|w| self.tiles.iter().any(|t| t.win.hwnd == w.hwnd));
        for t in &mut self.tiles {
            if let Some(w) = wins.iter().find(|w| w.hwnd == t.win.hwnd) {
                self.float.dirty |= t.win.title != w.title;
                t.win = (*w).clone();
            }
        }
        // On the way out they only go where they are.
        if same || !on {
            return;
        }
        self.tiles.retain(|t| wins.iter().any(|w| w.hwnd == t.win.hwnd));
        for w in &wins {
            if !self.tiles.iter().any(|t| t.win.hwnd == w.hwnd) {
                self.icons.want(&w.app, &sh.worker);
                self.tiles.push(Tile {
                    win: (*w).clone(),
                    thumb: Thumb::new(self.stage, w.hwnd),
                    to: Rect::NOTHING,
                    now: Rect::NOTHING,
                });
            }
        }
        let pane = self.float.pane();
        let sizes: Vec<(Vec2, Pos2)> = self
            .tiles
            .iter()
            .map(|t| {
                let r = of(t.win.frame.unwrap_or(self.rect));
                (r.size() / self.float.scale, r.center())
            })
            .collect();
        let places = spread(&sizes, pane.size() - Vec2::splat(2.0 * PAD), title);
        for (t, r) in self.tiles.iter_mut().zip(places) {
            t.to = r.translate(pane.min.to_vec2() + Vec2::splat(PAD));
            if t.now == Rect::NOTHING {
                t.now = t.to;
            }
        }
        self.float.dirty = true;
    }
    fn draw(&mut self, gpu: &Gpu, way: f32, title: f32, pick: Option<usize>) {
        let body = |r: Rect| body(r, title);
        if let Some((p, r)) = &self.desktop {
            let (x, y) = (self.below.0, self.below.1);
            p.put((r.0 - x, r.1 - y, r.2 - x, r.3 - y), veil(way));
        }
        for t in &self.tiles {
            let Some(p) = &t.thumb else {
                continue;
            };
            if let Some(r) = t.place(&self.float, self.rect, way, title, p.size()) {
                p.put(r, 1.0);
            }
        }
        let (fade, ink) = (self.float.fade() * way, self.float.ink());
        let pane = self.float.pane();
        let chosen = pick.map(|i| {
            let (t, s) = (&self.tiles[i], self.float.scale);
            let r = body(t.now);
            let real = t.win.frame.map_or(r.width(), |f| of(f).width() / s);
            // Those that fill a monitor are square. Round corners get smaller along with the window.
            let square = t.win.frame.is_some_and(|f| win::spans(f, self.rect));
            let corner = if square {
                0.0
            } else {
                CORNER * r.width() / real.max(1.0)
            };
            (r, corner)
        });
        let (tiles, icons) = (&self.tiles, &mut self.icons);
        self.float.paint(gpu, |p| {
            let mut picture = |r: Rect, app: &str| {
                if let Some(t) = icons.picture(p.ctx(), app, r.width()) {
                    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    let r = icons::on_pixels(p.ctx(), r.center(), r.width());
                    p.image(t, r, all, Color32::WHITE.gamma_multiply(fade));
                } else {
                    let (font, ink) = (gpu::icons(r.height() * 0.8), ink.gamma_multiply(0.6 * fade));
                    p.text(r.center(), Align2::CENTER_CENTER, "\u{ECAA}", font, ink);
                }
            };
            paint_pane(p, pane, LOOK, LINE, fade);
            if let Some((r, corner)) = chosen {
                // It goes on a little below the window, or the wallpaper would show between the two.
                let line = Stroke::new(EDGE + 2.0, crate::accent::on(true).gamma_multiply(fade));
                let corner = if corner > 0.0 { corner + EDGE } else { 0.0 };
                p.rect_stroke(r.expand(EDGE), corner, line, StrokeKind::Inside);
            }
            for t in tiles {
                let r = t.now;
                if title > 0.0 {
                    let line = r.top() + title / 2.0 - 1.0;
                    let g = one_line(p, &t.win.title, r.width() - 8.0, Color32::PLACEHOLDER);
                    let at = pos2(r.left() + 4.0, line - g.size().y / 2.0);
                    // A hint of a shadow, for bright wallpapers.
                    p.galley(
                        at + vec2(0.0, 1.0),
                        g.clone(),
                        Color32::BLACK.gamma_multiply(0.35 * fade),
                    );
                    p.galley(at, g, ink.gamma_multiply(fade));
                }
                // Windows that show no picture of themselves get their icon.
                if t.thumb.as_ref().is_none_or(|t| t.size().0 <= 0) {
                    p.rect_filled(body(r), 6.0, ink.gamma_multiply(0.1 * fade));
                    let side = body(r).height() * 0.45;
                    picture(Rect::from_center_size(body(r).center(), Vec2::splat(side)), &t.win.app);
                }
            }
        });
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Overview {
    /// The windows of every monitor and their places on the screen, and which one is chosen.
    pub fn list(&self) -> (Vec<Vec<(isize, Area)>>, Option<isize>) {
        let of = |b: &Board| b.tiles.iter().map(|t| (t.win.hwnd, b.float.on_screen(t.to))).collect();
        (
            self.boards[..self.used].iter().map(of).collect(),
            self.pick.map(|(b, i)| self.boards[b].tiles[i].win.hwnd),
        )
    }
    pub fn pane(&self, n: usize) -> Area {
        let f = &self.boards[n].float;
        f.on_screen(f.pane())
    }
    /// What covers the real windows of a monitor, and where.
    pub fn floor(&self, n: usize) -> (isize, Area) {
        (self.boards[n].floor, self.boards[n].below)
    }
    pub fn windows(&self) -> Vec<isize> {
        self.boards.iter().map(|b| b.float.hwnd).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_never_lie_over_each_other_and_keep_their_shape() {
        let mut seed = 7u32;
        let mut any = |from: f32, to: f32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            from + (to - from) * ((seed >> 8) % 1000) as f32 / 1000.0
        };
        for room in [
            vec2(1850.0, 900.0),
            vec2(1000.0, 1800.0),
            vec2(1250.0, 600.0),
            vec2(3400.0, 1300.0),
        ] {
            for n in 1..=24 {
                let wins: Vec<(Vec2, Pos2)> = (0..n)
                    .map(|_| {
                        let s = vec2(any(150.0, room.x), any(80.0, room.y));
                        (s, pos2(any(0.0, room.x), any(0.0, room.y)))
                    })
                    .collect();
                let all = spread(&wins, room, TITLE);
                let whole = Rect::from_min_size(pos2(0.0, 0.0), room).expand(0.5);
                for (i, r) in all.iter().enumerate() {
                    assert!(whole.contains_rect(*r), "{n} in {room:?}: {r:?}");
                    let (shape, was) = (r.width() / (r.height() - TITLE), wins[i].0.x / wins[i].0.y);
                    assert!((shape / was - 1.0).abs() < 0.01, "{shape}, not {was}");
                    for o in &all[i + 1..] {
                        assert!(!r.shrink(0.5).intersects(*o), "{n} in {room:?}: {r:?} and {o:?}");
                    }
                }
            }
        }
        assert!(spread(&[], vec2(100.0, 100.0), TITLE).is_empty());
    }
    #[test]
    fn the_pictures_stay_until_the_chosen_window_is_in_front() {
        let soon = Duration::from_millis(100);
        assert!(waits(Some(7), 3, soon));
        assert!(!waits(Some(7), 7, soon) && !waits(None, 3, soon));
        // It never comes: they don't stay for ever.
        assert!(!waits(Some(7), 3, LATE));
    }
    #[test]
    fn invisible_borders_are_in_the_picture_and_not_in_the_frame() {
        let r = whole((100, 100, 500, 400), (414, 307));
        assert_eq!((r.min, r.max), (pos2(93.0, 100.0), pos2(507.0, 407.0)));
        // A picture of another size says nothing about them.
        assert_eq!(whole((100, 100, 500, 400), (0, 0)), of((100, 100, 500, 400)));
        assert_eq!(whole((100, 100, 500, 400), (400, 300)), of((100, 100, 500, 400)));
    }
}

#[cfg(all(test, not(feature = "offscreen")))]
mod on_the_screen {
    use super::*;
    use crate::picker::tests::{picture, shared};
    use crate::worker::Event;
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::platform::windows::EventLoopBuilderExtWindows;
    use winit::window::WindowId;

    struct Show {
        sh: Shared,
        gpu: Option<Gpu>,
        all: Overview,
        since: Instant,
        last: Instant,
    }
    impl ApplicationHandler<Event> for Show {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            let gpu = Gpu::new();
            self.all
                .open(&gpu, &self.sh, || crate::chrome(el, "mac larp All Windows", false));
            // The dock of the installed one can't come in front of this as its own would.
            for b in &mut self.all.boards {
                b.below.3 = win::free_part(b.rect).3;
                b.cover(b.floor, b.below);
                win::stay_on_top(b.float.hwnd);
            }
            self.all.above();
            self.gpu = Some(gpu);
            el.set_control_flow(ControlFlow::Poll);
        }
        fn user_event(&mut self, _: &ActiveEventLoop, e: Event) {
            if let Event::Icon(id, _, i) = e {
                self.all.icon(&id, i.as_ref());
            }
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            let dt = self.last.elapsed().as_secs_f32();
            self.last = Instant::now();
            // The pointer stays where it is.
            let c = self.all.pointer;
            self.all.tick(self.gpu.as_ref().unwrap(), &self.sh, dt, c);
            std::thread::sleep(Duration::from_millis(8));
            if self.since.elapsed().as_secs() >= 4 {
                picture();
                el.exit();
            }
        }
    }
    /// Shows the windows that WINDOWS names, and no others, for a picture: a line for each, front first, with its
    /// handle, left, top, right, bottom, app and title, and a | between them.
    #[test]
    #[ignore]
    fn some_windows_on_the_screen() {
        assert!(
            std::env::var_os("MACLARP_CONFIG").is_some(),
            "not with the real settings"
        );
        let mut b = EventLoop::<Event>::with_user_event();
        let el = b.with_any_thread(true).build().unwrap();
        let mut sh = shared(crate::config::Config::load(), el.create_proxy());
        let s = win::screen();
        sh.snap.screen = (s.left, s.top, s.right, s.bottom);
        // The accent colour may come from the wallpaper.
        let (w, h) = (s.right - s.left, s.bottom - s.top);
        let mut px = win::grab_desktop((s.left, s.top, w, h)).unwrap();
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        crate::accent::wallpaper(&image::RgbaImage::from_raw(w as u32, h as u32, px).unwrap());
        crate::accent::update(&sh.cfg);
        let list = std::fs::read_to_string(std::env::var("WINDOWS").unwrap()).unwrap();
        for (z, line) in list.lines().enumerate() {
            let v: Vec<&str> = line.trim_start_matches('\u{FEFF}').split('|').collect();
            let n = |i: usize| v[i].parse::<i32>().unwrap();
            sh.snap.windows.push(Win {
                hwnd: v[0].parse().unwrap(),
                title: v[6].into(),
                app: v[5].into(),
                name: v[6].into(),
                z,
                frame: Some((n(1), n(2), n(3), n(4))),
            });
        }
        sh.snap.foreground = sh.snap.windows[0].hwnd;
        let mut show = Show {
            sh,
            gpu: None,
            all: Overview::new(),
            since: Instant::now(),
            last: Instant::now(),
        };
        el.run_app(&mut show).unwrap();
    }
}
