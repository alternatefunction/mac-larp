// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Light text on a bright wallpaper: the screen gets darker towards its top. A solid window does that, behind all others
//! and up to a few times as high as the bar. Windows itself draws what lies behind it into it (see `stage::Thumb`), live
//! and without a picture of ours that could be late or old, and then rows of black over that, each as strong as it has
//! to be there. A see-through window would be simpler, but some graphics cards mix those by themselves: the monitor then
//! shows less of it than a screenshot does.
use crate::stage::{Area, Thumb};
use crate::win;
use crate::worker::Place;
use std::time::{Duration, Instant};

/// How black it is at the very top.
pub const BLACK: f32 = 0.26;

/// How bright the brightest parts are, `0..=1`; a tenth of the picture may be brighter still.
pub fn glare(rgba: &[u8]) -> f32 {
    let mut count = [0usize; 256];
    for p in rgba.chunks_exact(4) {
        count[(p[0] as usize * 54 + p[1] as usize * 183 + p[2] as usize * 19) >> 8] += 1;
    }
    let mut left = rgba.len() / 40;
    for (i, n) in count.iter().enumerate().rev() {
        if *n > left {
            return i as f32 / 255.0;
        }
        left -= n;
    }
    0.0
}
/// How much of it a wallpaper needs, `0..=1`.
pub fn needed(glare: f32) -> f32 {
    ((glare - 0.45) / 0.35).clamp(0.0, 1.0)
}
/// How far down it goes, in heights of the bar, so softly that nobody sees where it ends.
pub const REACH: f32 = 5.0;
/// How black it is at a height, where 1 is the lower edge of the bar and `reach` is where it ends.
fn black(at: f32, reach: f32) -> f32 {
    let t = (at / reach).clamp(0.0, 1.0);
    // Without room below the bar it has to stay dark for longer, to be there behind the text.
    if reach <= 1.5 {
        let t = t.powf(2.2);
        return BLACK * (1.0 - t * t * (3.0 - 2.0 * t));
    }
    BLACK * (1.0 - t * t * t * (t * (6.0 * t - 15.0) + 10.0))
}
/// What is left of the wallpaper's light there. It never gets past black, however strong it is set.
fn left(at: f32, reach: f32, strength: f32) -> f32 {
    (1.0 - (strength * black(at, reach)).clamp(0.0, 1.0)).powf(0.75)
}
/// Rows as high as `h` in all, from where to where, and how much black takes the rest of the light away in each, of 255.
/// The bar is `high` pixels high and has slid up by `up`.
fn rows(h: i32, high: f32, up: f32, strength: f32) -> Vec<(i32, i32, u8)> {
    let mut v: Vec<(i32, i32, u8)> = vec![];
    for y in 0..h {
        let k = left((y as f32 + 0.5 + up) / high, h as f32 / high, strength);
        let dark = ((1.0 - k) * 255.0).round() as u8;
        match v.last_mut() {
            Some(r) if r.2 == dark => r.1 = y + 1,
            _ => v.push((y, y + 1, dark)),
        }
    }
    v
}
/// Where a window's own picture lies on the screen: some have borders at the sides and below in it that nobody sees.
fn whole(f: Area, (w, h): (i32, i32)) -> Area {
    let more = (w - (f.2 - f.0), h - (f.3 - f.1));
    if !(0..=40).contains(&more.0) || !(0..=40).contains(&more.1) {
        return f;
    }
    let l = f.0 - more.0 / 2;
    (l, f.1, l + w, f.1 + h)
}
/// The part of a picture that lies at `whole` which shows in `at`: where it goes in there, and where it is in the picture.
fn part(whole: Area, at: Area) -> Option<(Area, Area)> {
    let r = (
        whole.0.max(at.0),
        whole.1.max(at.1),
        whole.2.min(at.2),
        whole.3.min(at.3),
    );
    let from = |x: i32, y: i32| (r.0 - x, r.1 - y, r.2 - x, r.3 - y);
    (r.0 < r.2 && r.1 < r.3).then(|| (from(at.0, at.1), from(whole.0, whole.1)))
}

/// What it lies next to where an app is behind the bar.
#[derive(Clone, Copy, PartialEq)]
pub enum Over {
    /// Right below the bar, and so over everything there.
    Below(isize),
    /// Right above that app, and below what is in front of it.
    Above(isize),
}

pub struct Fade {
    hwnd: isize,
    /// A small black window far off the screen, to take the rows from.
    black: isize,
    /// What lies behind this one, from the back to the front, and the rows of black over it.
    behind: Vec<(Place, Thumb)>,
    asked: Vec<Place>,
    dark: Vec<Thumb>,
    /// The windows of the desktop there, and when they were looked up.
    desktop: (Area, Vec<Place>, Instant),
    /// Where the bar is, its height, how strong this is, and how far the bar has slid up.
    now: Option<((i32, i32, i32, i32), f32, f32, f32)>,
    over: Option<Over>,
    /// Whether Win + D has brought the desktop to the front, and when that was looked up.
    raised: (bool, Instant),
}
impl Fade {
    pub fn new() -> Self {
        let hwnd = win::solid("mac larp Fade");
        win::set_visible(hwnd, false);
        Self {
            hwnd,
            black: win::solid("mac larp Black"),
            behind: vec![],
            asked: vec![],
            dark: vec![],
            desktop: ((0, 0, 0, 0), vec![], Instant::now()),
            now: None,
            over: None,
            raised: (false, Instant::now()),
        }
    }
    /// Win + D brings the desktop in front of everything that lies behind the windows, this too.
    fn stay(&mut self) {
        let Some((bar, ..)) = self.now.filter(|_| self.over.is_none()) else {
            self.raised.0 = false;
            return;
        };
        if self.raised.1.elapsed() < Duration::from_millis(50) {
            return;
        }
        let front = win::raised_desktop();
        if let Some(d) = front.filter(|d| win::in_front(*d, self.hwnd)) {
            win::place_over(d, self.hwnd, bar);
        } else if front.is_none() && self.raised.0 {
            win::place_beneath(self.hwnd, bar.0, bar.1, bar.2, bar.3);
        }
        self.raised = (front.is_some(), Instant::now());
    }
    #[cfg(all(test, feature = "offscreen"))]
    pub fn window(&self) -> isize {
        self.hwnd
    }
    /// The windows it shows, from the back to the front.
    #[cfg(all(test, feature = "offscreen"))]
    pub fn shows(&self) -> Vec<isize> {
        self.asked.iter().map(|p| p.0).collect()
    }
    /// Its window and where that is, while it is there.
    pub fn place(&self) -> Option<crate::worker::Place> {
        let (x, y, w, h) = self.now?.0;
        Some((self.hwnd, (x, y, x + w, y + h)))
    }
    /// It lies right above an app, and not below the bar.
    pub fn above_app(&self) -> bool {
        self.now.is_some() && matches!(self.over, Some(Over::Above(_)))
    }
    /// The bar went above something else, and this goes along with it.
    pub fn follow(&self) {
        if let (Some((r, ..)), Some(Over::Below(h))) = (self.now, self.over) {
            win::place_under(h, self.hwnd, r);
        }
    }
    pub fn hide(&mut self) {
        if self.now.take().is_some() {
            win::set_visible(self.hwnd, false);
        }
        self.behind.clear();
        self.asked.clear();
        self.dark.clear();
    }
    /// Has Windows draw these into it, the last of them in front.
    fn fill(&mut self, at: Area, layers: &[Place]) {
        let same = self.behind.len() == layers.len() && self.behind.iter().zip(layers).all(|(b, l)| b.0.0 == l.0);
        // The new ones come over the old ones, which only go afterwards: there is never nothing.
        let old = (!same).then(|| (std::mem::take(&mut self.behind), std::mem::take(&mut self.dark)));
        if old.is_some() {
            self.behind = layers
                .iter()
                .filter_map(|l| Some(((l.0, (0, 0, 0, 0)), Thumb::new(self.hwnd, l.0)?)))
                .collect();
        }
        for (b, t) in &mut self.behind {
            let Some(l) = layers.iter().find(|l| l.0 == b.0) else {
                continue;
            };
            if let Some((to, from)) = part(whole(l.1, t.size()), at) {
                t.show(to, from, 255);
            } else {
                t.show((0, 0, 0, 0), (0, 0, 0, 0), 0);
            }
            b.1 = l.1;
        }
    }
    fn darken(&mut self, wide: i32, rows: &[(i32, i32, u8)]) {
        while self.dark.len() < rows.len() {
            let Some(t) = Thumb::new(self.hwnd, self.black) else {
                break;
            };
            self.dark.push(t);
        }
        self.dark.truncate(rows.len());
        for (t, r) in self.dark.iter().zip(rows) {
            t.show((0, r.0, wide, r.1), (0, 0, 8, 8), r.2);
        }
        #[cfg(feature = "offscreen")]
        {
            let of = |_, y| rows.iter().find(|r| (y as i32) < r.1).map_or(0, |r| r.2);
            let px = image::RgbaImage::from_fn(wide as u32, rows.last().map_or(0, |r| r.1) as u32, |x, y| {
                image::Rgba([0, 0, 0, of(x, y)])
            });
            crate::gpu::shots::ALL.lock().unwrap().insert(self.hwnd, px);
        }
    }
    /// `bar` may go on below the bar. `windows` are those behind it, from the back to the front, where it isn't the
    /// wallpaper alone.
    pub fn show(
        &mut self,
        bar: (i32, i32, i32, i32),
        scale: f32,
        high: f32,
        strength: f32,
        up: f32,
        over: Option<Over>,
        windows: &[Place],
    ) {
        self.stay();
        if strength <= 0.0 || bar.2 <= 0 || bar.3 <= 0 {
            return self.hide();
        }
        // It leaves an app before it shows the wallpaper again: never may that be seen over the app. The other way round it
        // shows the app first and then comes in front of it, and nobody sees it change.
        if self.over != over && over.is_none() {
            self.hide();
        }
        let now = Some((bar, high * scale, strength, up * scale));
        let at = (bar.0, bar.1, bar.0 + bar.2, bar.1 + bar.3);
        // Below a window that covers all of it nothing else shows.
        let full = |p: &Place| p.1.0 <= at.0 && p.1.1 <= at.1 && p.1.2 >= at.2 && p.1.3 >= at.3;
        if self.now.is_none() || self.desktop.0 != at || self.desktop.2.elapsed() > Duration::from_secs(1) {
            self.desktop = (at, win::desktops(at), Instant::now());
        }
        let desktop = self.desktop.1.iter().filter(|_| !windows.first().is_some_and(full));
        let layers: Vec<Place> = desktop.copied().chain(windows.iter().copied()).collect();
        let filled = self.asked == layers;
        if self.now == now && self.over == over && filled {
            return;
        }
        let (first, moved) = (self.now.is_none(), self.now.is_none_or(|n| n.0 != bar));
        if !filled || moved {
            self.fill(at, &layers);
            // One of them is gone already. Without it there would be nothing but black.
            if win::AWAY == 0 && self.behind.len() != layers.len() {
                return self.hide();
            }
            self.asked = layers;
        }
        self.darken(bar.2, &rows(bar.3, high * scale, up * scale, strength));
        if self.over != over || moved {
            self.over = over;
            match over {
                Some(Over::Below(h)) => win::place_under(h, self.hwnd, bar),
                Some(Over::Above(h)) => win::place_over(h, self.hwnd, bar),
                None => win::place_beneath(self.hwnd, bar.0, bar.1, bar.2, bar.3),
            }
        }
        if first {
            win::set_visible(self.hwnd, true);
        }
        self.now = now;
    }
}
impl Drop for Fade {
    fn drop(&mut self) {
        self.hide();
        win::destroy(self.hwnd);
        win::destroy(self.black);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bright_wallpapers_get_darker() {
        let of = |v: &[(u8, usize)]| {
            let px: Vec<u8> = v.iter().flat_map(|(c, n)| [*c, *c, *c, 255].repeat(*n)).collect();
            needed(glare(&px))
        };
        assert_eq!(of(&[(40, 100)]), 0.0);
        assert_eq!(of(&[(250, 100)]), 1.0);
        // A few bright dots don't count, a bright quarter does.
        assert_eq!(of(&[(40, 95), (250, 5)]), 0.0);
        assert_eq!(of(&[(40, 75), (250, 25)]), 1.0);
    }
    #[test]
    fn it_only_gets_lighter_on_the_way_down_and_ends() {
        for reach in [1.0, REACH] {
            let v: Vec<f32> = (0..=100).map(|i| black(i as f32 / 100.0 * reach, reach)).collect();
            assert!(v.windows(2).all(|w| w[0] >= w[1]) && v[0] == BLACK && v[100] == 0.0);
            // Where the text is, nearly all of it is there.
            assert!(black(0.6, reach) > 0.7 * BLACK);
        }
        // Behind the whole bar if it may go on below.
        assert!(black(1.0, REACH) > 0.9 * BLACK);
        // As strong as the settings go it stays a picture.
        assert!((0.0..=1.0).contains(&left(0.0, 1.0, 0.8 / BLACK)) && left(0.0, 1.0, 0.0) == 1.0);
    }
    #[test]
    fn the_rows_are_all_there_and_get_lighter() {
        let v = rows(30, 30.0, 0.0, 1.0);
        assert!(v[0].0 == 0 && v[v.len() - 1].1 == 30 && v.windows(2).all(|w| w[0].1 == w[1].0 && w[0].2 > w[1].2));
        // A light 200 becomes about 160 at the very top, and stays as it is at the end.
        let on = |r: &(i32, i32, u8)| 200 * (255 - r.2 as u32) / 255;
        assert!((150..170).contains(&on(&v[0])) && on(&v[v.len() - 1]) > 195, "{v:?}");
        // The bar has slid away: nothing is dark any more.
        assert_eq!(rows(30, 30.0, 31.0, 1.0), [(0, 30, 0)]);
    }
    #[test]
    fn what_is_behind_it_is_shown_where_it_is() {
        let at = (0, 0, 1920, 150);
        // The desktop of two monitors begins at the left one.
        let all = (-2880, 0, 1920, 1800);
        assert_eq!(part(all, at), Some(((0, 0, 1920, 150), (2880, 0, 4800, 150))));
        // A window with borders nobody sees: 7 px at the sides and below.
        let f = (100, 40, 900, 700);
        assert_eq!(whole(f, (814, 667)), (93, 40, 907, 707));
        assert_eq!(
            part(whole(f, (814, 667)), at),
            Some(((93, 40, 907, 150), (0, 0, 814, 110)))
        );
        assert_eq!(part((0, 200, 500, 700), at), None);
    }
}
