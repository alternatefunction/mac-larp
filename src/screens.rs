// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The menu bars and docks of the other monitors. They are the same as on the main one, only with
//! settings of their own for hiding and for the icons on the bar.
use crate::bar::Bar;
use crate::config::{BarCfg, Config, DockCfg};
use crate::dock::{Dock, Shared};
use crate::gpu::Gpu;
use crate::win::{self, Display};
use image::RgbaImage;
use std::sync::Arc;
use std::time::Instant;

/// What `Shared` says while one of them is at work.
#[derive(Clone, PartialEq)]
struct Lens {
    bar: BarCfg,
    dock: DockCfg,
    control: bool,
    screen: (i32, i32, i32, i32),
    full: bool,
}
impl Lens {
    fn new(c: &Config, d: &Display, full: &[(i32, i32, i32, i32)]) -> Self {
        let (m, mut bar, mut dock) = (&c.monitors, c.bar.clone(), c.dock.clone());
        (bar.enabled, bar.hide) = (m.bar, m.bar_hide);
        for (icon, own) in [
            (&mut bar.search, m.search),
            (&mut bar.tray, m.tray),
            (&mut bar.network, m.network),
            (&mut bar.mic, m.mic),
            (&mut bar.volume, m.volume),
            (&mut bar.battery, m.battery),
            (&mut bar.playing, m.playing),
        ] {
            *icon = own.unwrap_or(*icon);
        }
        (dock.enabled, dock.hide) = (m.dock, m.dock_hide);
        Self {
            bar,
            dock,
            control: m.control,
            screen: d.rect,
            full: full.contains(&d.rect),
        }
    }
}

pub struct Extra {
    /// Its live pictures are asked for by this number.
    pub n: u8,
    pub display: Display,
    pub bar: Bar,
    pub dock: Dock,
    lens: Lens,
    wallpaper: Option<Arc<RgbaImage>>,
    pace: Pace,
}

/// Lets a slower monitor have only as many pictures as it shows: waiting for it would hold up the main one.
struct Pace {
    credit: f32,
    since: f32,
    last: Instant,
    busy: bool,
}
impl Pace {
    fn new() -> Self {
        Self {
            credit: 0.0,
            since: 0.0,
            last: Instant::now(),
            busy: false,
        }
    }
    /// `dt` seconds went by on the main one. The seconds to move on by here, if it is time.
    fn step(&mut self, dt: f32, hz: f32) -> Option<f32> {
        let period = 1.0 / hz.max(20.0);
        (self.since, self.credit) = (self.since + dt, self.credit + dt);
        if self.busy && self.credit < period * 0.98 || !self.busy && self.last.elapsed().as_secs_f32() < period * 0.9 {
            return None;
        }
        let t = if self.busy { self.since.min(0.1) } else { dt.max(period) };
        (self.credit, self.since, self.last) = ((self.credit - period).clamp(0.0, period), 0.0, Instant::now());
        Some(t)
    }
}

/// The monitors that get a bar or a dock of their own.
pub fn wanted(c: &Config, all: &[Display]) -> Vec<Display> {
    if !c.monitors.enabled || !(c.monitors.bar || c.monitors.dock) {
        return vec![];
    }
    all.iter()
        .filter(|d| !d.main && !c.monitors.off.contains(&d.id))
        .cloned()
        .collect()
}

/// The monitor chosen for the user's own menus. None is the main one, also while the chosen one has no menu bar.
pub fn for_menus(c: &Config, all: &[Display]) -> Option<Display> {
    let id = c.own.monitor.as_ref().filter(|_| c.monitors.bar)?;
    wanted(c, all).into_iter().find(|d| d.id == *id)
}

impl Extra {
    pub fn new(n: u8, display: Display, sh: &Shared, bar: Bar, dock: Dock) -> Self {
        Self {
            n,
            lens: Lens::new(&sh.cfg, &display, &sh.snap.full),
            display,
            bar,
            dock,
            wallpaper: None,
            pace: Pace::new(),
        }
    }
    /// Between two of these the shared state is as if this were the only monitor.
    pub fn swap(&mut self, sh: &mut Shared) {
        use std::mem::swap;
        let l = &mut self.lens;
        swap(&mut l.bar, &mut sh.cfg.bar);
        swap(&mut l.dock, &mut sh.cfg.dock);
        swap(&mut l.control, &mut sh.cfg.control.enabled);
        swap(&mut l.screen, &mut sh.snap.screen);
        swap(&mut l.full, &mut sh.snap.fullscreen);
        swap(&mut self.wallpaper, &mut sh.wallpaper);
    }
    /// The main bar's settings while this monitor is at work, for what is changed on the bar itself.
    pub fn main_bar(&mut self) -> &mut BarCfg {
        &mut self.lens.bar
    }
    /// Does something as if this were the only monitor.
    pub fn with<R>(&mut self, sh: &mut Shared, f: impl FnOnce(&mut Bar, &mut Dock, &mut Shared) -> R) -> R {
        self.swap(sh);
        let before = win::here(Some(self.display.spot()));
        let r = f(&mut self.bar, &mut self.dock, sh);
        win::here(before);
        self.swap(sh);
        r
    }
    /// Takes over the settings, and places everything anew where they or the monitor changed.
    pub fn update(&mut self, gpu: &Gpu, sh: &mut Shared, display: Display, again: bool) {
        let lens = Lens::new(&sh.cfg, &display, &sh.snap.full);
        let new = again || display != self.display || lens != self.lens;
        (self.display, self.lens) = (display, lens);
        if new {
            self.with(sh, |b, d, sh| {
                d.refresh_items(sh);
                b.arrange(gpu, sh);
                d.arrange(gpu, sh);
                b.refresh(sh);
            });
        }
    }
    pub fn picture(&mut self, gpu: &Gpu, sh: &mut Shared, w: Arc<RgbaImage>) {
        self.wallpaper = Some(w);
        self.with(sh, |b, d, sh| {
            d.wallpaper(gpu, sh);
            b.wallpaper(gpu, sh);
        });
    }
    /// Moves on what moves, if this monitor is ready for another picture. True while something does.
    pub fn tick(
        &mut self,
        sh: &mut Shared,
        dt: f32,
        f: impl FnOnce(&mut Bar, &mut Dock, &mut Shared, f32) -> bool,
    ) -> bool {
        if let Some(t) = self.pace.step(dt, self.display.hz) {
            self.pace.busy = self.with(sh, |b, d, sh| f(b, d, sh, t));
        }
        self.pace.busy
    }
    pub fn close(&mut self) {
        self.bar.close();
        self.dock.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Hide;
    fn display(id: &str, main: bool) -> Display {
        Display {
            id: id.into(),
            name: id.into(),
            rect: (0, 0, 100, 100),
            main,
            scale: 1.0,
            hz: 60.0,
        }
    }
    #[test]
    fn every_monitor_gets_as_many_pictures_as_it_shows() {
        for (main, hz) in [
            (180.0f32, 60.0f32),
            (180.0, 144.0),
            (144.0, 60.0),
            (60.0, 60.0),
            (60.0, 144.0),
            (240.0, 59.94),
        ] {
            let mut p = Pace {
                busy: true,
                ..Pace::new()
            };
            let steps: Vec<f32> = (0..(main * 10.0) as usize)
                .filter_map(|_| p.step(1.0 / main, hz))
                .collect();
            let (rate, time) = (steps.len() as f32 / 10.0, steps.iter().sum::<f32>());
            assert!(
                rate <= hz * 1.03 && rate >= hz.min(main) * 0.97,
                "{main} and {hz} Hz: {rate}"
            );
            assert!((time - 10.0).abs() < 0.05, "{main} and {hz} Hz: {time} s of 10");
        }
    }
    #[test]
    fn the_main_one_and_those_switched_off_get_nothing() {
        let all = [display("a", true), display("b", false), display("c", false)];
        let ids = |c: &Config| wanted(c, &all).into_iter().map(|d| d.id).collect::<Vec<_>>();
        let mut c = Config::default();
        assert_eq!(ids(&c), ["b", "c"]);
        c.monitors.off = vec!["b".into()];
        assert_eq!(ids(&c), ["c"]);
        (c.monitors.bar, c.monitors.dock) = (false, false);
        assert!(ids(&c).is_empty());
        c.monitors = Default::default();
        c.monitors.enabled = false;
        assert!(ids(&c).is_empty());
    }
    #[test]
    fn menus_go_to_the_main_one_without_theirs() {
        let mut all = vec![display("a", true), display("b", false), display("c", false)];
        let at = |c: &Config, all: &[Display]| for_menus(c, all).map(|d| d.id);
        let mut c = Config::default();
        assert_eq!(at(&c, &all), None);
        c.own.monitor = Some("c".into());
        assert_eq!(at(&c, &all).as_deref(), Some("c"));
        c.monitors.bar = false;
        assert_eq!(at(&c, &all), None);
        c.monitors.bar = true;
        c.monitors.off = vec!["c".into()];
        assert_eq!(at(&c, &all), None);
        c.monitors.off.clear();
        // Unplugged, or the main one by now.
        assert_eq!(at(&c, &all[..2]), None);
        (all[0].main, all[2].main) = (false, true);
        assert_eq!(at(&c, &all), None);
    }
    #[test]
    fn hiding_and_icons_are_its_own() {
        let mut c = Config::default();
        (
            c.monitors.bar_hide,
            c.monitors.dock_hide,
            c.bar.hide,
            c.dock.hide,
            c.dock.icon,
        ) = (Hide::Always, Hide::Never, Hide::Never, Hide::Covered, 44.0);
        let l = Lens::new(&c, &display("b", false), &[]);
        assert!(l.bar.hide == Hide::Always && l.dock.hide == Hide::Never && l.dock.icon == 44.0 && !l.full);
        let icons = |c: &Config| {
            let b = Lens::new(c, &display("b", false), &[]).bar;
            [b.search, b.tray, b.network, b.mic, b.volume, b.battery]
        };
        let b = &mut c.bar;
        (b.search, b.tray, b.network, b.mic, b.volume, b.battery) = (true, true, false, true, false, false);
        // As on the main one until something else is chosen; how they look is always the same.
        assert_eq!(icons(&c), [true, true, false, true, false, false]);
        (c.monitors.tray, c.monitors.volume) = (Some(false), Some(true));
        assert_eq!(icons(&c), [true, false, false, true, true, false]);
        c.monitors.playing = Some(false);
        assert!(c.bar.playing && !Lens::new(&c, &display("b", false), &[]).bar.playing);
        c.bar.search = false;
        assert_eq!(icons(&c), [false, false, false, true, true, false]);
        c.bar.tray_look = crate::config::TrayLook::Original;
        assert!(Lens::new(&c, &display("b", false), &[]).bar.tray_look == c.bar.tray_look);
        assert!(Lens::new(&c, &display("b", false), &[(0, 0, 100, 100)]).full);
    }
}
