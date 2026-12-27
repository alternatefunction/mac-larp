// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The little bars beside a song that is playing. They follow how loud it is, and only while somebody looks.
use crate::win;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

const BARS: usize = 6;
static LOUD: AtomicU32 = AtomicU32::new(0);
static RUNS: AtomicBool = AtomicBool::new(false);
static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// How high each bar is, `0..=1`, and how they get there.
#[derive(Default)]
pub struct Beat([f32; BARS], Option<Instant>);
/// They look the same with more steps than about 70 a second, and each of them draws the whole player anew.
const PACE: Duration = Duration::from_micros(12_400);
impl Beat {
    /// Returns whether they moved.
    pub fn step(&mut self, plays: bool, still: bool, now: Instant) -> bool {
        let since = self.1.map_or(PACE, |t| now.saturating_duration_since(t));
        if since < PACE {
            return false;
        }
        self.1 = Some(now);
        let dt = since.as_secs_f32().min(0.05);
        let to = match (plays, still || win::AWAY != 0) {
            (false, _) => [0.0; BARS],
            (true, true) => [0.35, 0.75, 1.0, 0.55, 0.85, 0.4],
            (true, false) => {
                listen();
                heights(f32::from_bits(LOUD.load(Relaxed)), START.elapsed().as_secs_f32())
            }
        };
        let mut moved = false;
        for (now, to) in self.0.iter_mut().zip(to) {
            let far = to - *now;
            if far.abs() < 0.004 {
                continue;
            }
            // Up with the beat, down more slowly.
            *now += far * (1.0 - (-dt * if far > 0.0 { 28.0 } else { 11.0 }).exp());
            moved = true;
        }
        moved
    }
    /// To the left of this point and around its height; without a sound they are dots.
    pub fn draw(&self, p: &egui::Painter, end: egui::Pos2, color: egui::Color32) {
        // Whole pixels, or some of them would look wider than others.
        let one = p.ctx().pixels_per_point();
        let px = |v: f32| (v * one).round().max(1.0) / one;
        let (wide, apart) = (px(2.4).max(2.0 / one), px(2.0));
        let left = px(end.x) - BARS as f32 * wide - (BARS - 1) as f32 * apart;
        for (i, v) in self.0.iter().enumerate() {
            let (x, high) = (left + i as f32 * (wide + apart), wide + (20.0 - wide) * v);
            p.rect_filled(
                egui::Rect::from_min_size(egui::pos2(x, end.y - high / 2.0), egui::vec2(wide, high)),
                wide / 2.0,
                color,
            );
        }
    }
}
/// The accent, but one that is hardly a colour would look faint: that goes most of the way to that of the text.
pub fn colour(accent: egui::Color32, ink: egui::Color32) -> egui::Color32 {
    let (a, i) = (accent.to_srgba_unmultiplied(), ink.to_srgba_unmultiplied());
    let (most, least) = (a[0].max(a[1]).max(a[2]) as f32, a[0].min(a[1]).min(a[2]) as f32);
    let k = 0.8 * (1.0 - (most - least) / most.max(1.0) / 0.35).clamp(0.0, 1.0);
    let one = |n: usize| (a[n] as f32 + (i[n] as f32 - a[n] as f32) * k) as u8;
    egui::Color32::from_rgb(one(0), one(1), one(2))
}
/// Every bar has a pace of its own, and the middle ones are the highest.
fn heights(loud: f32, t: f32) -> [f32; BARS] {
    const EACH: [(f32, f32, f32); BARS] = [
        (0.6, 7.1, 0.0),
        (0.85, 5.3, 1.9),
        (1.0, 8.7, 4.0),
        (0.95, 6.2, 5.2),
        (0.8, 9.4, 2.7),
        (0.55, 6.9, 3.6),
    ];
    EACH.map(|(high, pace, from)| {
        let wave = |pace: f32| 0.5 + 0.5 * (t * pace + from).sin();
        (loud * high * (0.25 + 0.45 * wave(pace) + 0.3 * wave(pace * 2.3))).clamp(0.0, 1.0)
    })
}
/// How loud it is next to the loudest of the last seconds, so that quiet songs move as well.
fn beside(peak: f32, most: &mut f32) -> f32 {
    *most = (*most * 0.997).max(peak);
    if *most < 0.002 { 0.0 } else { (peak / *most).powf(1.6) }
}
fn listen() {
    *ASKED.lock().unwrap() = Some(Instant::now());
    if RUNS.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        win::com_init();
        let meter = || unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            all.GetDefaultAudioEndpoint(eRender, eMultimedia)?
                .Activate::<IAudioMeterInformation>(CLSCTX_ALL, None)
        };
        let (mut now, mut since, mut most) = (meter().ok(), Instant::now(), 0.0);
        while ASKED
            .lock()
            .unwrap()
            .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            // Another device may be the one to hear by now.
            if since.elapsed() > Duration::from_secs(2) {
                (now, since) = (meter().ok(), Instant::now());
            }
            let peak = now
                .as_ref()
                .and_then(|m| unsafe { m.GetPeakValue() }.ok())
                .unwrap_or(0.0);
            LOUD.store(beside(peak, &mut most).to_bits(), Relaxed);
            std::thread::sleep(Duration::from_millis(12));
        }
        LOUD.store(0, Relaxed);
        RUNS.store(false, Relaxed);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bars_follow_the_sound_and_rest_without_it() {
        assert_eq!(heights(0.0, 3.0), [0.0; BARS]);
        for i in 0..200 {
            let t = i as f32 * 0.05;
            let (loud, quiet) = (heights(1.0, t), heights(0.3, t));
            assert!(loud.iter().zip(quiet).all(|(l, q)| (0.0..=1.0).contains(l) && *l > q));
        }
        // A quiet song is as lively as a loud one, and silence is none.
        let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
        assert!((beside(0.05, &mut a) - beside(0.9, &mut b)).abs() < 0.001);
        assert_eq!(beside(0.0, &mut c), 0.0);
        assert!(beside(0.4, &mut b) < 0.5);
    }
    #[test]
    fn a_grey_accent_is_made_readable_and_a_colour_stays() {
        let (grey, red) = (egui::Color32::from_gray(139), egui::Color32::from_rgb(230, 40, 40));
        assert!(colour(grey, egui::Color32::WHITE).r() > 220);
        assert!(colour(grey, egui::Color32::BLACK).r() < 40);
        assert_eq!(colour(red, egui::Color32::WHITE), red);
    }
    #[test]
    fn they_come_to_rest_at_any_refresh_rate() {
        for hz in [60.0, 144.0, 180.0, 240.0] {
            let (mut b, start) = (Beat([1.0; BARS], None), Instant::now());
            let at = |i: u32| start + Duration::from_secs_f32(i as f32 / hz);
            let steps: Vec<u32> = (0..hz as u32 * 2).filter(|i| b.step(false, false, at(*i))).collect();
            let last = *steps.last().unwrap() as f32 / hz;
            assert!((0.2..0.8).contains(&last), "{last} s at {hz}");
            // No more than that many, or it is only work.
            assert!(steps.len() as f32 / last < 85.0, "{} in {last} s at {hz}", steps.len());
        }
    }
}
