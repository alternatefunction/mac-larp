// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! One step of everything that moves for every picture the display shows, in time with it.
use crate::win;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo},
    System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
};

/// Just after the display took a picture, there is the most time for the next one.
const AFTER: Duration = Duration::from_micros(300);

pub struct Clock {
    /// Counter ticks a second.
    freq: i64,
    /// When the display takes the picture that was drawn last, and the time between two.
    aim: i64,
    period: i64,
    /// Whether something was still moving then.
    busy: bool,
    from: Instant,
    /// Time between two pictures of the main display, and when that was looked up.
    main: (i64, Option<Instant>),
    count: Option<Count>,
}
/// Says what took long while `frames.on` is there: from here until it is dropped.
pub struct Timed(&'static str, Option<Instant>);
static COUNTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
thread_local! { static LONG: std::cell::RefCell<Vec<(&'static str, f32)>> = const { std::cell::RefCell::new(vec![]) }; }
pub fn timed(what: &'static str) -> Timed {
    Timed(
        what,
        (COUNTS.load(std::sync::atomic::Ordering::Relaxed) || crate::config::detailed()).then(Instant::now),
    )
}
impl Drop for Timed {
    fn drop(&mut self) {
        if let Some(t) = self.1 {
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            if ms > 40.0 {
                crate::config::detail(|| format!("slow: {} took {ms:.0} ms", self.0));
            }
            if ms > 2.0 && COUNTS.load(std::sync::atomic::Ordering::Relaxed) {
                LONG.with_borrow_mut(|l| l.push((self.0, ms)));
            }
        }
    }
}

thread_local! { static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// Something is getting ready to appear: the time that takes must not be skipped over afterwards.
pub fn hold() {
    HELD.set(true);
}

/// What `frames.on` beside the settings asks to be logged.
#[derive(Default)]
struct Count {
    frames: u32,
    missed: u32,
    worst: Duration,
    why: Vec<String>,
}

/// The first refresh after `now`, given any one of them.
fn next(now: i64, any: i64, period: i64) -> i64 {
    now + period - (now - any).rem_euclid(period)
}

/// Windows may keep the time of a slower second display; the bars are on the main one.
fn pick(windows: i64, main: i64) -> i64 {
    if main * 11 < windows * 10 { main } else { windows }
}

impl Clock {
    pub fn new() -> Self {
        let mut freq = 0;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        let count = crate::config::path()
            .with_file_name("frames.on")
            .exists()
            .then(Count::default);
        COUNTS.store(count.is_some(), std::sync::atomic::Ordering::Relaxed);
        Self {
            freq: freq.max(1),
            aim: 0,
            period: 1,
            busy: false,
            from: Instant::now(),
            main: (1, None),
            count,
        }
    }
    /// Seconds to move on by, or None if the picture for the coming refresh is drawn already.
    pub fn step(&mut self) -> Option<f32> {
        let mut now = 0;
        unsafe {
            let _ = QueryPerformanceCounter(&mut now);
        }
        // Asked every time, so another refresh rate counts from the next picture on.
        let mut i = DWM_TIMING_INFO {
            cbSize: size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        let known = unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut i) }.is_ok() && i.qpcRefreshPeriod > 0;
        if self.main.1.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) {
            self.main = (
                (self.freq as f32 / win::refresh_rate().max(1.0)) as i64,
                Some(Instant::now()),
            );
        }
        let (any, period) = if known {
            (i.qpcVBlank as i64, pick(i.qpcRefreshPeriod as i64, self.main.0))
        } else {
            (0, self.main.0)
        };
        let dt = self.at(now, any, period.clamp(self.freq / 1000, self.freq / 10));
        if dt.is_some() {
            self.from = Instant::now();
        }
        dt
    }
    fn at(&mut self, now: i64, any: i64, period: i64) -> Option<f32> {
        if now < self.aim && self.aim - now <= period {
            self.period = period;
            return None;
        }
        let old = std::mem::replace(&mut self.aim, next(now, any, period));
        self.period = period;
        // Whole pictures only. What starts to move now has not been moving while nothing was drawn.
        let held = HELD.take();
        let n = if self.busy && !held {
            ((self.aim - old) as f64 / period as f64).round().max(1.0)
        } else {
            1.0
        };
        if let Some(c) = &mut self.count
            && self.busy
        {
            c.missed += n as u32 - 1;
            if n > 1.0 {
                c.why.push(LONG.with_borrow(|l| {
                    format!(
                        "{n}:{}",
                        l.iter().map(|(w, ms)| format!(" {w} {ms:.0}")).collect::<String>()
                    )
                }));
            }
        }
        LONG.with_borrow_mut(Vec::clear);
        Some((n * period as f64 / self.freq as f64).min(0.1) as f32)
    }
    /// All drawn; `busy` if something goes on moving.
    pub fn done(&mut self, busy: bool) {
        self.busy = busy;
        let Some(c) = &mut self.count else { return };
        if busy {
            c.frames += 1;
            c.worst = c.worst.max(self.from.elapsed());
            return;
        }
        let c = std::mem::take(c);
        if c.frames > 9 {
            crate::config::log(&format!(
                "frames: {} drawn, {} missed at {:.0} Hz, the slowest took {:.1} ms{}",
                c.frames,
                c.missed,
                self.freq as f64 / self.period as f64,
                c.worst.as_secs_f32() * 1000.0,
                c.why.iter().map(|w| format!(" | {w}")).collect::<String>()
            ));
        }
    }
    /// Whether something drawn now would still be done for the coming refresh.
    pub fn time(&self) -> bool {
        let mut now = 0;
        unsafe {
            let _ = QueryPerformanceCounter(&mut now);
        }
        (self.aim - now) as f32 > self.freq as f32 * 0.0015
    }
    /// When to draw the next picture.
    pub fn wake(&self) -> Instant {
        let mut now = 0;
        unsafe {
            let _ = QueryPerformanceCounter(&mut now);
        }
        Instant::now()
            + Duration::from_secs_f64((self.aim - now).clamp(0, self.period) as f64 / self.freq as f64)
            + AFTER
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clock() -> Clock {
        Clock {
            freq: 1_000_000,
            aim: 0,
            period: 1,
            busy: false,
            from: Instant::now(),
            main: (1, None),
            count: None,
        }
    }
    #[test]
    fn every_refresh_gets_one_even_step() {
        let (mut c, p) = (clock(), 5555);
        c.busy = true;
        c.aim = 1_000_000;
        // Woken anywhere between two refreshes, and more than once.
        for (i, late) in [300, 2900, 40, 5100, 700, 3000].into_iter().enumerate() {
            let now = 1_000_000 + i as i64 * p + late;
            assert!((c.at(now, 1_000_000, p).unwrap() - 0.005555).abs() < 1e-6, "{i}");
            assert!(c.at(now + 100, 1_000_000, p).is_none(), "{i} again");
        }
    }
    #[test]
    fn everything_takes_as_long_at_any_refresh_rate() {
        use liquid_rust::{Glass, Rect, Scene, Spring};
        // Where an opening panel and an easing value are after 0.25 s, drawn at every usual rate.
        let run = |hz: f64| {
            let (mut c, p) = (clock(), (1_000_000.0 / hz) as i64);
            let mut s = Scene::new();
            let g = s.add(Glass::new(Rect::new(0.0, 0.0, 100.0, 100.0)));
            s.set_frame_with(g, Rect::new(0.0, 0.0, 500.0, 100.0), Spring::SNAPPY);
            let (mut t, mut v, mut i, mut last) = (0.0f32, 0.0f32, 0i64, (0.0, 0.0, 0.0));
            while t < 0.25 {
                last = (t, s.current_frame(g).unwrap().width, v);
                // Never woken at quite the same moment.
                let dt = c.at(i * p + (i * 7919) % (p * 4 / 5) + 1, 0, p).unwrap();
                c.done(true);
                crate::gpu::flow(&mut s, dt);
                v += (1.0 - v) * (1.0 - (-dt * 13.0).exp());
                t += dt;
                i += 1;
            }
            assert_eq!(
                i,
                (0.25 * 1_000_000.0 / p as f64).ceil() as i64,
                "{hz} Hz: one step for every picture"
            );
            // Between the last two pictures.
            let k = (0.25 - last.0) / (t - last.0);
            (
                last.1 + (s.current_frame(g).unwrap().width - last.1) * k,
                last.2 + (v - last.2) * k,
            )
        };
        let good = run(1000.0);
        for hz in [
            23.976, 30.0, 48.0, 59.94, 60.0, 75.0, 90.0, 100.0, 120.0, 144.0, 165.0, 180.0, 240.0, 280.0, 360.0, 480.0,
            500.0, 540.0, 750.0,
        ] {
            let now = run(hz);
            assert!(
                (now.0 - good.0).abs() < 12.0 && (now.1 - good.1).abs() < 0.03,
                "{hz} Hz: {now:?}, not {good:?}"
            );
        }
    }
    #[test]
    fn a_slower_second_display_holds_nothing_back() {
        assert_eq!(pick(16_667, 5_555), 5_555);
        assert_eq!(pick(5_555, 5_556), 5_555);
        assert_eq!(pick(5_555, 16_667), 5_555);
    }
    #[test]
    fn missed_ones_are_made_up_for_but_idling_is_not() {
        let (mut c, p) = (clock(), 5555);
        c.at(300, 0, p);
        c.done(true);
        assert!((c.at(300 + 3 * p, 0, p).unwrap() - 0.016665).abs() < 1e-6);
        c.done(false);
        assert!(
            (c.at(300 + 900 * p, 0, p).unwrap() - 0.005555).abs() < 1e-6,
            "starts gently after a rest"
        );
    }
    #[test]
    fn another_refresh_rate_counts_at_once() {
        let mut c = clock();
        c.at(300, 0, 5555);
        c.done(true);
        assert!(c.at(5555 + 300, 0, 5555).is_some());
        // From 180 to 60 Hz.
        let dt = c.at(2 * 5555 + 300, 5555, 16_667).unwrap();
        assert!((dt - 0.016667).abs() < 1e-5, "{dt}");
        assert!(c.at(20_000, 5555, 16_667).is_none() && c.at(5555 + 16_667 + 300, 5555, 16_667).is_some());
    }
}
