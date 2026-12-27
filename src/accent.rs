// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The one accent colour of everything of ours: from the wallpaper, picked by hand, or Windows' own.
use crate::config::{Accent, Config};
use crate::win;
use egui::Color32;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// macOS' blue, also for wallpapers without any colour.
pub const BLUE: [u8; 3] = [10, 116, 240];
const fn pack(c: [u8; 3]) -> u32 {
    (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}
static NOW: AtomicU32 = AtomicU32::new(pack(BLUE));
static WALLPAPER: AtomicU32 = AtomicU32::new(pack(BLUE));

fn rgb() -> [u8; 3] {
    let [_, r, g, b] = NOW.load(Relaxed).to_be_bytes();
    [r, g, b]
}
/// Dark enough for white text on it, and to be seen on white.
pub fn deep() -> Color32 {
    on_white(rgb())
}
/// The way Windows' own controls show it: light on dark, dark on light.
pub fn on(dark: bool) -> Color32 {
    if dark { on_black(rgb()) } else { deep() }
}

/// The main monitor has a new wallpaper.
pub fn wallpaper(img: &image::RgbaImage) {
    WALLPAPER.store(pack(main_colour(img).unwrap_or(BLUE)), Relaxed);
}
/// Takes over the setting; whether the colour is another one now.
pub fn update(c: &Config) -> bool {
    let to = match c.accent {
        Accent::Auto => WALLPAPER.load(Relaxed),
        Accent::Manual => pack(c.accent_rgb),
        Accent::Windows => pack(win::accent().unwrap_or(BLUE)),
    };
    NOW.swap(to, Relaxed) != to
}

fn light([r, g, b]: [u8; 3]) -> f32 {
    (r as f32 * 0.3 + g as f32 * 0.59 + b as f32 * 0.11) / 255.0
}
fn on_white(c: [u8; 3]) -> Color32 {
    let k = (0.55 / light(c).max(0.01)).min(1.0);
    let [r, g, b] = c.map(|v| (v as f32 * k) as u8);
    Color32::from_rgb(r, g, b)
}
fn on_black(c: [u8; 3]) -> Color32 {
    let l = light(c);
    let k = ((0.62 - l) / (1.0 - l).max(0.01)).clamp(0.0, 1.0);
    let [r, g, b] = c.map(|v| (v as f32 + (255.0 - v as f32) * k) as u8);
    Color32::from_rgb(r, g, b)
}

/// The hue that stands out most in a picture, as a strong colour. None if hardly anything in it has one.
fn main_colour(img: &image::RgbaImage) -> Option<[u8; 3]> {
    const HUES: usize = 36;
    let (w, h) = img.dimensions();
    let (dx, dy) = ((w / 128).max(1) as usize, (h / 72).max(1) as usize);
    let (mut heavy, mut seen) = ([0f32; HUES], 0u32);
    for y in (0..h).step_by(dy) {
        for x in (0..w).step_by(dx) {
            let [r, g, b, _] = img.get_pixel(x, y).0;
            seen += 1;
            let (hue, strong) = hue([r, g, b]);
            // Greys and what is nearly black have a hue only by accident.
            if strong > 0.12 {
                heavy[(hue * HUES as f32) as usize % HUES] += strong * strong;
            }
        }
    }
    let around = |i: usize, d: usize| heavy[(i + HUES - 1 + d) % HUES];
    let sum = |i: usize| around(i, 0) + around(i, 1) + around(i, 2);
    let best = (0..HUES).max_by(|a, b| sum(*a).total_cmp(&sum(*b)))?;
    let total = sum(best);
    if total < seen as f32 * 0.0015 {
        return None;
    }
    let off = (around(best, 2) - around(best, 0)) / total;
    Some(strong((best as f32 + 0.5 + off) / HUES as f32))
}
/// The hue from 0 to 1, and how much of it there is.
fn hue([r, g, b]: [u8; 3]) -> (f32, f32) {
    let [r, g, b] = [r, g, b].map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d <= 0.0 {
        return (0.0, 0.0);
    }
    let h = if max == r {
        (g - b) / d
    } else if max == g {
        2.0 + (b - r) / d
    } else {
        4.0 + (r - g) / d
    };
    ((h / 6.0).rem_euclid(1.0), d)
}
/// A hue as macOS' accent colours have it: full, without glaring.
fn strong(h: f32) -> [u8; 3] {
    let (value, full) = (0.94, 0.82);
    [5.0, 3.0, 1.0].map(|n| {
        let k = (n + h * 6.0) % 6.0;
        ((value - value * full * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0) as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    fn picture(f: impl Fn(u32, u32) -> [u8; 3]) -> RgbaImage {
        RgbaImage::from_fn(320, 180, |x, y| {
            let [r, g, b] = f(x, y);
            Rgba([r, g, b, 255])
        })
    }
    #[test]
    fn the_wallpaper_gives_its_main_colour() {
        let far = |a: f32, b: f32| (a - b).abs().min(1.0 - (a - b).abs());
        for (name, c) in [
            ("red", [200, 40, 30]),
            ("green", [40, 160, 70]),
            ("blue", [30, 70, 190]),
        ] {
            // Most of it is grey, and a little is of another colour.
            let img = picture(|x, y| match (x, y) {
                (0..80, _) => c,
                (300.., 170..) => [240, 200, 20],
                _ => [128, 128, 130],
            });
            let got = main_colour(&img).unwrap();
            assert!(far(hue(got).0, hue(c).0) < 0.03, "{name}: {got:?}");
            assert!(hue(got).1 > 0.6, "{name} is strong: {got:?}");
        }
        assert_eq!(
            main_colour(&picture(|x, _| [(x / 2) as u8; 3])),
            None,
            "greys have none"
        );
        assert_eq!(main_colour(&picture(|_, _| [3, 3, 9])), None, "neither has black");
    }
    #[test]
    fn it_can_be_read_on_and_beside() {
        for c in [[255, 230, 0], [255, 255, 255], [0, 0, 0], BLUE, [255, 105, 180]] {
            let l = |c: Color32| light([c.r(), c.g(), c.b()]);
            assert!(l(on_white(c)) < 0.56, "{c:?} under white text");
            assert!(l(on_black(c)) > 0.6, "{c:?} on dark");
        }
    }
}
