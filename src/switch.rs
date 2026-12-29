// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The window switcher that Alt + Tab opens: a preview of every window, or a large icon of every app.
use crate::config::SwitchLook;
use crate::dock::Shared;
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::icons::{self, Icons};
use crate::keys;
use crate::peek::inside;
use crate::stage::{self, Area, Thumb};
use crate::tile::Spot;
use crate::win::{self, Win};
use crate::worker::Icon;
use egui::{Align2, Color32, Pos2, Rect, Vec2, pos2, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::Window;

const PAD: f32 = 16.0;
const GAP: f32 = 12.0;
/// Above a preview: the icon and the title of its window.
const TITLE: f32 = 30.0;
/// Below the icons: the name of the chosen app.
const NAME: f32 = 26.0;
/// Whoever is faster than this only wants the window before, and sees nothing open.
const WAIT: Duration = Duration::from_millis(80);
/// A window that goes to its tile is there by then.
const ARRIVED: Duration = Duration::from_millis(280);

pub struct Switcher {
    pub float: Float,
    /// The previews are on a window of their own, above the glass.
    stage: isize,
    /// It is going through the windows, though it may not be in view yet.
    pub on: bool,
    due: Instant,
    wins: Vec<Win>,
    thumbs: Vec<Option<Thumb>>,
    tiles: Vec<Rect>,
    look: SwitchLook,
    pick: usize,
    /// Where the pointer was; it only chooses once it moves.
    pointer: (i32, i32),
    icons: Icons,
    /// The windows are offered for this free place instead.
    free: Option<(Spot, Area)>,
    /// What the window with the previews covers.
    ground: Area,
}

/// The windows to go through, the one in front first; with `apps` only the latest one of each app.
fn order(all: &[Win], front: isize, apps: bool) -> Vec<Win> {
    let mut v = all.to_vec();
    v.sort_by_key(|w| (w.hwnd != front, w.z));
    if apps {
        let mut seen = std::collections::HashSet::new();
        v.retain(|w| seen.insert(w.app.clone()));
    }
    v
}

/// Where the first step starts from, so that it leads to the window before the one in front. From the desktop it
/// leads to the first window, not past it.
fn start(first: isize, front: isize, by: isize, n: usize) -> usize {
    if first == front || by < 0 { 0 } else { n - 1 }
}

/// Places for `n` tiles of this size in rows, made smaller until they fit into `room`, and the size of it all.
fn grid(n: usize, tile: Vec2, room: Vec2) -> (Vec<Rect>, Vec2) {
    let n = n.max(1);
    let mut k = 1.0;
    loop {
        let t = tile * k;
        let across = (((room.x + GAP) / (t.x + GAP)) as usize).clamp(1, n);
        let rows = n.div_ceil(across);
        // Rows of about the same length look better than a full one and a rest.
        let across = n.div_ceil(rows);
        let size = vec2(across as f32 * (t.x + GAP) - GAP, rows as f32 * (t.y + GAP) - GAP);
        if (size.x > room.x || size.y > room.y) && k > 0.15 {
            k *= 0.94;
            continue;
        }
        let place = |i: usize| {
            let row = i / across;
            let mine = across.min(n - row * across);
            let left = (size.x - (mine as f32 * (t.x + GAP) - GAP)) / 2.0;
            let at = pos2(left + (i % across) as f32 * (t.x + GAP), row as f32 * (t.y + GAP));
            Rect::from_min_size(at, t)
        };
        return ((0..n).map(place).collect(), size);
    }
}

/// The nearest tile in the next row (`by` > 0) or the one before; the same one at the end.
pub fn beside(tiles: &[Rect], from: usize, by: isize) -> usize {
    let Some(now) = tiles.get(from).map(Rect::center) else {
        return from;
    };
    let ahead = |p: Pos2| (p.y - now.y) * by as f32;
    let next = tiles
        .iter()
        .map(|t| ahead(t.center()))
        .filter(|d| *d > 1.0)
        .min_by(f32::total_cmp);
    let Some(next) = next else { return from };
    (0..tiles.len())
        .filter(|i| (ahead(tiles[*i].center()) - next).abs() < 1.0)
        .min_by(|a, b| {
            let off = |i: usize| (tiles[i].center().x - now.x).abs();
            off(*a).total_cmp(&off(*b))
        })
        .unwrap_or(from)
}

impl Switcher {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        let mut float = Float::new(gpu, window, hwnd);
        float.pace = 5.0;
        Self {
            float,
            stage: stage::window(),
            on: false,
            due: Instant::now(),
            wins: vec![],
            thumbs: vec![],
            tiles: vec![],
            look: SwitchLook::Previews,
            pick: 0,
            pointer: (0, 0),
            icons: Icons::default(),
            free: None,
            ground: (0, 0, 1, 1),
        }
    }

    pub fn close(&mut self) {
        (self.on, self.free) = (false, None);
        self.thumbs.clear();
        self.tiles.clear();
        if self.float.open {
            win::set_visible(self.stage, false);
            self.float.close();
        }
    }

    /// Whether windows are offered for a free place right now.
    pub fn choosing(&self) -> bool {
        self.on && self.free.is_some()
    }
    /// Offers the other windows for what a window that goes to `s` leaves free.
    pub fn beside(&mut self, sh: &Shared, h: isize, s: Spot, free: Option<(Spot, Area)>) {
        if self.on && self.free.is_none() {
            return;
        }
        self.close();
        let Some(free) = free.filter(|_| sh.cfg.tiles && sh.cfg.beside && s != Spot::Fill) else {
            return;
        };
        self.wins = order(&sh.snap.windows, 0, false);
        // Those that have their place already stay there.
        let elsewhere = |w: &Win| crate::fill::spot(w.hwnd).is_none_or(|s| s == Spot::Fill);
        self.wins.retain(|w| w.hwnd != h && elsewhere(w));
        if self.wins.is_empty() {
            return;
        }
        (self.look, self.pick, self.free) = (SwitchLook::Previews, 0, Some(free));
        // The window is still on its way.
        (self.on, self.due) = (true, Instant::now() + ARRIVED);
    }
    /// Returns the window to go to, or one to close.
    pub fn key(&mut self, sh: &Shared, what: keys::Switch) -> Option<crate::menu::Act> {
        use crate::menu::Act;
        if self.free.is_some() {
            if win::AWAY == 0 && win::alt_held() {
                self.close();
            } else if !self.float.open && what != keys::Switch::Cancel {
                return None;
            }
        }
        if !self.on && !self.begin(sh, what) {
            return None;
        }
        let n = self.wins.len() as isize;
        match what {
            keys::Switch::Step(by) => self.pick = (self.pick as isize + by).rem_euclid(n) as usize,
            keys::Switch::Row(by) => self.pick = beside(&self.tiles, self.pick, by),
            keys::Switch::Cancel => self.close(),
            keys::Switch::Close => return Some(Act::Close(vec![self.wins[self.pick].hwnd])),
            keys::Switch::Go => return self.go(),
            keys::Switch::Type(_) => {}
        }
        self.float.dirty = true;
        None
    }
    fn begin(&mut self, sh: &Shared, what: keys::Switch) -> bool {
        let keys::Switch::Step(by) = what else {
            return false;
        };
        let front = if win::AWAY == 0 {
            // The bar with the keyboard, a hidden Start menu or nothing at all isn't the desktop: from there the
            // first step would lead to the window one is in already.
            crate::search::in_front(win::foreground())
        } else {
            sh.snap.foreground
        };
        if sh.snap.fullscreen {
            stage::remember(front);
        }
        self.look = sh.cfg.switch.look;
        self.wins = order(&sh.snap.windows, front, self.look == SwitchLook::Icons);
        if self.wins.is_empty() {
            return false;
        }
        self.pick = start(self.wins[0].hwnd, front, by, self.wins.len());
        crate::config::detail(|| {
            let real = win::foreground();
            format!(
                "Alt + Tab from {front} (Windows says {real}), the first is {}",
                self.wins[0].hwnd
            )
        });
        (self.on, self.due) = (true, Instant::now() + WAIT);
        true
    }
    fn go(&mut self) -> Option<crate::menu::Act> {
        let h = self.wins.get(self.pick)?.hwnd;
        let free = self.free;
        self.close();
        // Windows only lets a program that was just used bring another one to the front.
        win::send_keys(&[0xFF]);
        Some(match free {
            Some((s, a)) => crate::menu::Act::Beside(h, s, ((a.0 + a.2) / 2, (a.1 + a.3) / 2)),
            None => crate::menu::Act::Activate(h),
        })
    }

    fn show(&mut self, gpu: &Gpu, sh: &Shared) {
        let keep = self.float.open;
        self.thumbs.clear();
        let scr = win::screen();
        let (s, on) = match self.free {
            Some((_, a)) => (win::spot_of(a).scale, a),
            None => (
                win::scale(&self.float.window) as f32,
                (scr.left, scr.top, scr.right, scr.bottom),
            ),
        };
        (self.float.scale, self.ground) = (s, on);
        let (w, h) = ((on.2 - on.0) as f32 / s, (on.3 - on.1) as f32 / s);
        let size = sh.cfg.previews;
        let icons = self.look == SwitchLook::Icons;
        let tile = if icons {
            vec2(92.0, 92.0) * size
        } else {
            vec2(240.0 * size, TITLE + 150.0 * size)
        };
        let below = if icons { NAME } else { 0.0 };
        let room = vec2(w * 0.9, h * 0.86) - Vec2::splat(2.0 * PAD) - vec2(0.0, below);
        let (tiles, all) = grid(self.wins.len(), tile, room);
        // Room for the name of an app alone in it.
        let wide = all.x.max(if icons { 180.0 } else { 0.0 });
        let size = vec2(wide, all.y) + vec2(2.0 * PAD, 2.0 * PAD + below);
        let px = (size * s).round();
        let at = (
            on.0 + ((on.2 - on.0) - px.x as i32) / 2,
            on.1 + ((on.3 - on.1) - px.y as i32) / 2,
        );
        self.float.show(gpu, sh, at, size, size);
        let from = self.float.pane().min + vec2(PAD + (wide - all.x) / 2.0, PAD);
        self.tiles = tiles.into_iter().map(|t| t.translate(from.to_vec2())).collect();
        if !icons {
            self.cover();
            self.thumbs = self.wins.iter().map(|w| Thumb::new(self.stage, w.hwnd)).collect();
        }
        if !keep {
            self.icons.tidy();
            for w in &self.wins {
                self.icons.want(&w.app, &sh.worker);
            }
            self.pointer = win::cursor();
        }
        self.draw(gpu);
        self.float.appear();
        // Games may be on top of everything themselves; the previews go above the glass.
        win::stay_on_top(self.float.hwnd);
        if !icons {
            self.cover();
            win::stay_on_top(self.stage);
        }
    }

    fn cover(&self) {
        let g = self.ground;
        win::place(self.stage, g.0, g.1, g.2 - g.0, g.3 - g.1);
        win::set_visible(self.stage, true);
    }
    fn hit(&self, c: (i32, i32)) -> Option<usize> {
        let at = self.float.at(c);
        self.tiles.iter().position(|t| t.expand(GAP / 2.0).contains(at))
    }
    pub fn click(&mut self, c: (i32, i32)) -> Option<crate::menu::Act> {
        self.pick = self.hit(c).filter(|_| self.float.open)?;
        self.go()
    }
    pub fn icon(&mut self, id: &str, i: Option<&Icon>) {
        if self.icons.got(id, i) {
            self.float.dirty = true;
        }
    }

    /// True while something moves or may soon.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: (i32, i32)) -> (bool, Option<crate::menu::Act>) {
        if !self.on {
            return (false, None);
        }
        // The release of Alt may have gone to a program we can't listen to.
        if win::AWAY == 0 && self.free.is_none() && !win::alt_held() && self.due.elapsed() > WAIT {
            return (true, self.go());
        }
        // Closed windows leave; new ones wait for the next time.
        let there = |w: &Win| sh.snap.windows.iter().any(|s| s.hwnd == w.hwnd);
        if !self.wins.iter().all(there) {
            let old = self.wins.get(self.pick).map_or(0, |w| w.hwnd);
            self.wins.retain(there);
            if self.wins.is_empty() {
                self.close();
                return (false, None);
            }
            let same = self.wins.iter().position(|w| w.hwnd == old);
            self.pick = same.unwrap_or(self.pick.min(self.wins.len() - 1));
            if self.float.open {
                self.show(gpu, sh);
            }
        }
        if !self.float.open {
            if Instant::now() >= self.due {
                self.show(gpu, sh);
            }
            return (true, None);
        }
        // A click beside it means no.
        let pane = self.float.on_screen(self.float.pane());
        let off = c.0 < pane.0 || c.0 >= pane.2 || c.1 < pane.1 || c.1 >= pane.3;
        if self.free.is_some() && off && win::mouse_down() {
            self.close();
            return (true, None);
        }
        if c != self.pointer {
            self.pointer = c;
            if let Some(i) = self.hit(c).filter(|i| *i != self.pick) {
                self.pick = i;
                self.float.dirty = true;
            }
        }
        let moving = self.float.step(dt);
        if moving || self.float.dirty {
            self.draw(gpu);
        }
        (true, None)
    }

    fn draw(&mut self, gpu: &Gpu) {
        let (fade, ink, scr) = (self.float.fade(), self.float.ink(), self.ground);
        let body = |t: &Rect| Rect::from_min_max(t.min + vec2(0.0, TITLE), t.max);
        for (t, r) in self.thumbs.iter().zip(&self.tiles) {
            let Some(t) = t else { continue };
            let r = self.float.on_screen(inside(body(r), t.size()));
            let r = (r.0 - scr.0, r.1 - scr.1, r.2 - scr.0, r.3 - scr.1);
            t.put(r, fade);
        }
        let (tiles, wins, thumbs, icons) = (&self.tiles, &self.wins, &self.thumbs, &mut self.icons);
        let (pick, look, pane) = (self.pick, self.look, self.float.pane());
        self.float.paint(gpu, |p| {
            let mut picture = |r: Rect, app: &str| match icons.picture(p.ctx(), app, r.width()) {
                Some(t) => {
                    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    let r = icons::on_pixels(p.ctx(), r.center(), r.width());
                    p.image(t, r, all, Color32::WHITE.gamma_multiply(fade));
                }
                _ => {
                    let font = gpu::icons(r.height() * 0.8);
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        "\u{ECAA}",
                        font,
                        ink.gamma_multiply(0.6 * fade),
                    );
                }
            };
            for (i, (r, w)) in tiles.iter().zip(wins).enumerate() {
                if i == pick {
                    p.rect_filled(r.expand(6.0), 12.0, ink.gamma_multiply(0.18 * fade));
                }
                if look == SwitchLook::Icons {
                    picture(r.shrink(r.width() * 0.08), &w.app);
                    continue;
                }
                let line = r.top() + TITLE / 2.0 - 3.0;
                picture(
                    Rect::from_center_size(pos2(r.left() + 11.0, line), vec2(20.0, 20.0)),
                    &w.app,
                );
                let g = one_line(p, &w.title, r.width() - 32.0, ink.gamma_multiply(fade));
                p.galley(pos2(r.left() + 28.0, line - g.size().y / 2.0), g, ink);
                // Windows that show no picture of themselves get their icon.
                if thumbs.get(i).is_none_or(|t| t.as_ref().is_none_or(|t| t.size().0 <= 0)) {
                    p.rect_filled(body(r), 6.0, ink.gamma_multiply(0.1 * fade));
                    let side = body(r).height() * 0.45;
                    picture(Rect::from_center_size(body(r).center(), Vec2::splat(side)), &w.app);
                }
            }
            if look == SwitchLook::Icons
                && let Some(w) = wins.get(pick)
            {
                let g = one_line(p, &w.name, pane.width() - 2.0 * PAD, ink.gamma_multiply(fade));
                let s = g.size();
                p.galley(
                    pos2(pane.center().x - s.x / 2.0, pane.bottom() - PAD - s.y / 2.0),
                    g,
                    ink,
                );
            }
        });
    }
}

pub fn one_line(p: &egui::Painter, text: &str, wide: f32, ink: Color32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), gpu::font(13.0), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(wide);
    p.layout_job(job)
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Switcher {
    /// The titles in order, and which one is chosen.
    pub fn list(&self) -> (Vec<isize>, usize) {
        (self.wins.iter().map(|w| w.hwnd).collect(), self.pick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_window_in_front_comes_first_and_apps_only_once() {
        let win = |hwnd, app: &str, z| Win {
            hwnd,
            title: String::new(),
            app: app.into(),
            name: String::new(),
            z,
            frame: None,
        };
        let all = [win(1, "a", 2), win(2, "b", 0), win(3, "a", 1)];
        let ids = |v: Vec<Win>| v.iter().map(|w| w.hwnd).collect::<Vec<_>>();
        assert_eq!(ids(order(&all, 2, false)), [2, 3, 1]);
        assert_eq!(ids(order(&all, 1, false)), [1, 2, 3], "the list may be a moment behind");
        assert_eq!(ids(order(&all, 0, true)), [2, 3]);
    }
    #[test]
    fn one_step_never_leads_to_where_one_is() {
        let step =
            |first, front, by: isize, n: usize| (start(first, front, by, n) as isize + by).rem_euclid(n as isize);
        assert_eq!((step(7, 7, 1, 3), step(7, 7, -1, 3)), (1, 2));
        // From the desktop.
        assert_eq!((step(7, 0, 1, 3), step(7, 0, -1, 3)), (0, 2));
        assert_eq!(step(7, 7, 1, 1), 0);
    }
    #[test]
    fn any_number_of_windows_fits() {
        let room = vec2(1700.0, 900.0);
        for n in [1, 2, 5, 7, 12, 30, 80, 200] {
            let (v, size) = grid(n, vec2(240.0, 180.0), room);
            assert!(v.len() == n && size.x <= room.x && size.y <= room.y, "{n}: {size:?}");
            let all = Rect::from_min_size(Pos2::ZERO, size).expand(0.1);
            assert!(v.iter().all(|r| all.contains_rect(*r)), "{n}");
            assert!((1..n).all(|i| !v[i].shrink(0.1).intersects(v[i - 1])), "{n}");
        }
        assert_eq!(grid(3, vec2(240.0, 180.0), room).0[0].size(), vec2(240.0, 180.0));
    }
    #[test]
    fn up_and_down_go_to_the_nearest_tile() {
        // Three above two.
        let v = grid(5, vec2(100.0, 100.0), vec2(330.0, 300.0)).0;
        assert_eq!((beside(&v, 0, 1), beside(&v, 2, 1)), (3, 4));
        assert_eq!((beside(&v, 4, 1), beside(&v, 0, -1)), (4, 0));
        assert!([0, 1].contains(&beside(&v, 3, -1)));
    }
}
