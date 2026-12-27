// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Wi-Fi and microphone symbols in the style of macOS and the logo of Windows, drawn from their geometry so that
//! they are sharp at every size. All other symbols come from Windows' icon font.
use crate::gpu;
use egui::{Align2, Color32, ColorImage, Painter, Pos2, Rect, TextureHandle, TextureOptions, pos2, vec2};

pub const WIFI: &str = "\u{E701}";
pub const NO_WIFI: &str = "\u{F384}";
/// The dot, and the dot with one ring, for weaker networks.
pub const WIFI_LOW: &str = "wifi low";
pub const WIFI_MID: &str = "wifi mid";
pub const MIC: &str = "\u{E720}";
pub const NO_MIC: &str = "\u{F781}";
/// The icon font has none.
pub const WINDOWS: &str = "windows";

/// How wide a symbol of ours looks, for a font size of 1.
pub fn width(symbol: &str) -> Option<f32> {
    match symbol {
        WIFI | NO_WIFI | WIFI_LOW | WIFI_MID => Some(1.0),
        MIC => Some(0.7),
        NO_MIC => Some(0.84),
        WINDOWS => Some(0.88),
        _ => None,
    }
}

fn line((x, y): (f32, f32), a: (f32, f32), b: (f32, f32), thick: f32) -> f32 {
    let (px, py, bx, by) = (x - a.0, y - a.1, b.0 - a.0, b.1 - a.1);
    let k = ((px * bx + py * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
    (px - bx * k).hypot(py - by * k) - thick / 2.0
}
/// Part of a ring around (0, 5.4) that opens upwards, with softened corners.
fn wave((x, y): (f32, f32), from: f32, to: f32) -> f32 {
    const SOFT: f32 = 0.45;
    let (x, y) = (x.abs(), y - 5.4);
    let r = x.hypot(y);
    // How far beyond the slanted side.
    let side = (x + y) * std::f32::consts::FRAC_1_SQRT_2 + SOFT;
    let ring = (r - (from + to) / 2.0).abs() - (to - from) / 2.0 + SOFT;
    side.max(0.0).hypot(ring.max(0.0)) + side.max(ring).min(0.0) - SOFT
}
/// How far a point is outside a symbol; the symbol is 15 wide or high, its middle at 0, 0.
fn outside(symbol: &str, p: (f32, f32)) -> f32 {
    let wifi = || wave(p, -2.0, 3.3).min(wave(p, 5.0, 7.0)).min(wave(p, 8.7, 10.7));
    let mic = || {
        let (x, y) = p;
        let body = line(p, (0.0, -4.9), (0.0, -1.2), 5.3);
        let cup = if y > -1.2 {
            (x.hypot(y + 1.2) - 4.7).abs() - 0.65
        } else {
            line((x.abs(), y), (4.7, -2.3), (4.7, -1.2), 1.3)
        };
        body.min(cup)
            .min(line(p, (0.0, 3.6), (0.0, 6.4), 1.3))
            .min(line(p, (-2.7, 6.75), (2.7, 6.75), 1.3))
    };
    // A stroke across, with a gap on its upper side.
    let struck = |d: f32| {
        let (a, b) = ((-5.7, -6.5), (5.7, 6.5));
        let up = (13.0 / 17.29 * 1.35, -11.4 / 17.29 * 1.35);
        let gap = line((p.0 - up.0, p.1 - up.1), a, b, 1.5);
        d.max(-gap).min(line(p, a, b, 1.35))
    };
    match symbol {
        WIFI_LOW => wave(p, -2.0, 3.3),
        WIFI_MID => wave(p, -2.0, 3.3).min(wave(p, 5.0, 7.0)),
        WIFI => wifi(),
        NO_WIFI => struck(wifi()),
        MIC => mic(),
        // Four tiles.
        WINDOWS => (p.0.abs() - 3.5).abs().max((p.1.abs() - 3.5).abs()) - 3.0,
        _ => struck(mic()),
    }
}
fn picture(symbol: &str, side: usize, px: f32) -> ColorImage {
    let mid = side as f32 / 2.0;
    let dots = (0..side * side)
        .map(|i| {
            let at = |v: usize| (v as f32 + 0.5 - mid) / px;
            Color32::from_white_alpha(
                ((0.5 - outside(symbol, (at(i % side), at(i / side))) * px).clamp(0.0, 1.0) * 255.0).round() as u8,
            )
        })
        .collect();
    ColorImage::new([side, side], dots)
}

/// Draws a symbol with its middle at `at`; `size` as for the icon font.
pub fn icon(p: &Painter, at: Pos2, symbol: &str, size: f32, color: Color32) {
    if width(symbol).is_none() {
        p.text(at, Align2::CENTER_CENTER, symbol, gpu::icons(size), color);
        return;
    }
    let s = p.ctx().pixels_per_point();
    // Whole pixels, or something this small turns blurry.
    let side = (size * s * 1.15).ceil() as usize | 1;
    let id = egui::Id::unique(("glyph", symbol, side, (size * s * 16.0) as u32));
    let known = p.ctx().data(|d| d.get_temp::<TextureHandle>(id));
    let t = known.unwrap_or_else(|| {
        let t = p
            .ctx()
            .load_texture("glyph", picture(symbol, side, size * s / 15.0), TextureOptions::NEAREST);
        p.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let wide = side as f32 / s;
    let snap = |v: f32| ((v - wide / 2.0) * s).round() / s;
    p.image(
        t.id(),
        Rect::from_min_size(pos2(snap(at.x), snap(at.y)), vec2(wide, wide)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn symbols_fill_their_space_and_are_not_cut_off() {
        for size in [13.5f32, 15.0, 18.0, 22.0, 30.0] {
            for s in [WIFI, NO_WIFI, MIC, NO_MIC] {
                let side = (size * 1.15).ceil() as usize | 1;
                let img = picture(s, side, size / 15.0);
                let solid = |x: usize, y: usize| img.pixels()[y * side + x].a() > 60;
                assert!(
                    (0..side).all(|i| !solid(i, 0) && !solid(i, side - 1) && !solid(0, i) && !solid(side - 1, i)),
                    "{s:?} {size}"
                );
                let wide = (0..side).filter(|x| (0..side).any(|y| solid(*x, y))).count() as f32;
                assert!(
                    (wide - width(s).unwrap() * size).abs() <= size * 0.08 + 1.0,
                    "{s:?} {size}: {wide}"
                );
            }
        }
    }
    /// Pictures of all four to look at, in the folder SHOTS.
    #[test]
    #[ignore]
    fn sheet() {
        let mut out = image::RgbaImage::from_pixel(1300, 420, image::Rgba([30, 34, 44, 255]));
        for (i, s) in [WIFI, NO_WIFI, MIC, NO_MIC].into_iter().enumerate() {
            for (j, (size, zoom)) in [(260.0f32, 1), (13.5, 6)].into_iter().enumerate() {
                let side = (size * 1.15).ceil() as usize | 1;
                let img = picture(s, side, size / 15.0);
                for y in 0..side * zoom {
                    for x in 0..side * zoom {
                        let a = img.pixels()[(y / zoom) * side + x / zoom].a() as u32;
                        let to = (10 + i * 320 + x, 5 + j * 305 + y);
                        if (to.0 as u32) < out.width() && (to.1 as u32) < out.height() {
                            let p = out.get_pixel_mut(to.0 as u32, to.1 as u32);
                            for c in &mut p.0[..3] {
                                *c = ((*c as u32 * (255 - a) + 255 * a) / 255) as u8;
                            }
                        }
                    }
                }
            }
        }
        out.save(format!("{}/glyphs.png", std::env::var("SHOTS").unwrap()))
            .unwrap();
    }
}
