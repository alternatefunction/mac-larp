// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The macOS icon look: every app on the same rounded tile, in its own colours, with a
//! soft shadow and no line of light along the edge. As glass, the same tiles are clear and the artwork on them is white.
use crate::clear::{BLEED, Plate, dist, luma, pane, shades, smooth, straight};
use crate::worker::{bounds, fit};
use image::{Rgba, RgbaImage, imageops};

type Rgb = [f32; 3];
/// The tile's share of the icon's place; the rest is room for the shadow.
const TILE: f32 = 0.9;

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// The app's background carried on to the tile's corners, with what is drawn on it.
/// None if it has no background, or one whose drawing runs along its rim.
fn on_plate(icon: &RgbaImage, n: u32) -> Option<Vec<Rgb>> {
    let plate = Plate::find(icon)?;
    let big = imageops::resize(icon, n, n, imageops::FilterType::CatmullRom);
    let p = if plate.round { 2.0 } else { 5.0 };
    let at = |x: u32| (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
    let (mut rim, mut hit) = (0, 0);
    let v = big
        .enumerate_pixels()
        .map(|(x, y, px)| {
            let (nx, ny) = (at(x), at(y));
            let r = (nx.abs().powf(p) + ny.abs().powf(p)).powf(1.0 / p);
            let (c, a) = straight(px);
            let base = plate.at(nx, ny).map(|c| c.clamp(0.0, 1.0));
            let d = dist(c, base);
            if (0.78..0.86).contains(&r) {
                rim += 1;
                hit += (d > 0.2) as u32;
            }
            // The old outline and its shading would show as a line on the tile.
            mix(base, c, a * smooth(0.02, 0.1, d) * (1.0 - smooth(0.88, 0.95, r)))
        })
        .collect();
    (hit * 5 < rim).then_some(v)
}

/// Distance to the outline of a tile twice `half` wide, in pixels, negative inside.
fn away(x: f32, y: f32, half: f32) -> f32 {
    let (u, v) = ((x / half).abs(), (y / half).abs());
    (((u.powi(5) + v.powi(5)).powf(0.2)) - 1.0) * half
}

/// How strongly the artwork on the app's own background stands out from it, for every pixel of
/// an `n` x `n` tile. None as for `on_plate`, or if nothing stands out.
fn marks(icon: &RgbaImage, n: u32) -> Option<Vec<f32>> {
    on_plate(icon, n)?;
    let plate = Plate::find(icon)?;
    let big = imageops::resize(icon, n, n, imageops::FilterType::CatmullRom);
    let p = if plate.round { 2.0 } else { 5.0 };
    let at = |x: u32| (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
    let mut v: Vec<f32> = big
        .enumerate_pixels()
        .map(|(x, y, px)| {
            let (nx, ny) = (at(x), at(y));
            let (c, a) = straight(px);
            dist(c, plate.at(nx, ny).map(|c| c.clamp(0.0, 1.0)))
                * a
                * (1.0 - smooth(0.88, 0.95, (nx.abs().powf(p) + ny.abs().powf(p)).powf(1.0 / p)))
        })
        .collect();
    let mut order = v.clone();
    order.sort_by(f32::total_cmp);
    let top = order[order.len() * 985 / 1000];
    if top < 0.12 {
        return None;
    }
    v.iter_mut().for_each(|d| {
        let t = (*d / top).min(1.0);
        *d = smooth(0.12, 0.5, t) * (0.6 + 0.4 * t)
    });
    Some(v)
}

/// White artwork on a clear tile, and the glass for the dock to draw under it (see
/// `clear::pane`). Both are `s` x `s`, premultiplied, with the icon's place inside `BLEED`.
pub fn glass(img: &RgbaImage, s: u32, free: bool) -> (RgbaImage, Option<RgbaImage>) {
    if free {
        return crate::clear::artwork(img, s, true, crate::config::Art::Clear);
    }
    let b = bounds(img);
    let icon = imageops::crop_imm(img, b.0, b.1, b.2, b.3).to_image();
    let n = (s as f32 / BLEED * TILE) as u32;
    let mut ink = RgbaImage::new(s, s);
    let mut lay = |v: &[f32], w: u32, h: u32, g: u32| {
        let i = RgbaImage::from_fn(w, h, |x, y| {
            Rgba([(v[(y * w + x) as usize].clamp(0.0, 1.0) * 255.0) as u8; 4])
        });
        imageops::replace(&mut ink, &fit(&i, g), ((s - g) / 2) as i64, ((s - g) / 2) as i64);
    };
    match marks(&icon, n) {
        Some(v) => lay(&v, n, n, n),
        None => {
            let solid = icon.pixels().filter(|p| p.0[3] > 230).count() as f32 / (b.2 * b.3) as f32;
            let full = b.2.min(b.3) as f32 / b.2.max(b.3) as f32 > 0.94 && solid > 0.9;
            lay(
                &shades(&icon, 0.42, 0.6),
                b.2,
                b.3,
                if full { n } else { (n as f32 * 0.75) as u32 },
            );
        }
    }
    // A soft shadow keeps white readable over a bright backdrop.
    let shadow = imageops::blur(&ink, s as f32 / 110.0);
    let (mid, half) = (s as f32 / 2.0, n as f32 / 2.0);
    let tile = |x: u32, y: u32| away(x as f32 + 0.5 - mid, y as f32 + 0.5 - mid, half);
    let out = RgbaImage::from_fn(s, s, |x, y| {
        let d = tile(x, y);
        let cover = (0.5 - d).clamp(0.0, 1.0);
        let down = ((y as f32 + 0.5 - mid) / half).clamp(-1.0, 1.0);
        // The face is frosted and a little brighter at the top.
        let face = 0.17 - 0.09 * down;
        let under = if y >= s / 64 {
            shadow.get_pixel(x, y - s / 64).0[3] as f32 / 255.0 * 0.42
        } else {
            0.0
        };
        let i = ink.get_pixel(x, y).0[3] as f32 / 255.0 * (0.98 - 0.06 * down).min(1.0);
        let white = i + (1.0 - i) * (1.0 - under) * face;
        let all = 1.0 - (1.0 - i) * (1.0 - under) * (1.0 - face);
        let w = (white * cover * 255.0) as u8;
        Rgba([w, w, w, ((all * cover * 255.0) as u8).max(w)])
    });
    let whole = (s as f32 * TILE / 2.0).floor();
    let shape = RgbaImage::from_fn(s, s, |x, y| {
        Rgba([((0.5 - away(x as f32 + 0.5 - mid, y as f32 + 0.5 - mid, whole)).clamp(0.0, 1.0) * 255.0) as u8; 4])
    });
    (out, Some(pane(&shape, &vec![0.0; (s * s) as usize], s)))
}

/// `s` x `s`, premultiplied, from a premultiplied icon. `free` icons (the bin) get no tile.
pub fn artwork(img: &RgbaImage, s: u32, free: bool) -> RgbaImage {
    on_tile(img, s, free, false)
}
/// The same tile, a little larger and entirely flat: no light, no shadow.
pub fn flat(img: &RgbaImage, s: u32, free: bool) -> RgbaImage {
    on_tile(img, s, free, true)
}
fn on_tile(img: &RgbaImage, s: u32, free: bool, flat: bool) -> RgbaImage {
    if free {
        return fit(img, s);
    }
    let b = bounds(img);
    let icon = imageops::crop_imm(img, b.0, b.1, b.2, b.3).to_image();
    let n = (s as f32 * if flat { 0.94 } else { TILE }) as u32;
    let solid = icon.pixels().filter(|p| p.0[3] > 230).count() as f32 / (b.2 * b.3) as f32;
    let square = b.2.min(b.3) as f32 / b.2.max(b.3) as f32 > 0.94;
    let tile = on_plate(&icon, n).unwrap_or_else(|| {
        let full = square && solid > 0.9;
        // Pale logos would vanish on white.
        let ink: Vec<Rgb> = icon.pixels().filter(|p| p.0[3] > 230).map(|p| straight(p).0).collect();
        let pale = ink
            .iter()
            .filter(|c| luma(**c) > 0.78 && c.iter().fold(1.0f32, |a, b| a.min(*b)) > 0.6)
            .count()
            * 10
            > ink.len() * 6;
        let (top, bottom) = if pale {
            ([0.33, 0.34, 0.37], [0.11, 0.11, 0.13])
        } else {
            ([1.0; 3], [0.90, 0.90, 0.92])
        };
        let (top, bottom) = match (flat, pale) {
            (false, _) => (top, bottom),
            (true, true) => ([0.17, 0.17, 0.19], [0.17, 0.17, 0.19]),
            (true, false) => ([0.97, 0.97, 0.98], [0.97, 0.97, 0.98]),
        };
        let g = if full { n } else { (n as f32 * 0.72) as u32 };
        let logo = if full {
            imageops::resize(&icon, n, n, imageops::FilterType::CatmullRom)
        } else {
            fit(&icon, g)
        };
        let off = (n - g) / 2;
        // Logos lie on the tile, so they throw a small shadow on it.
        let shade = if full || flat {
            None
        } else {
            let mut on = RgbaImage::new(n, n);
            imageops::replace(&mut on, &logo, off as i64, off as i64);
            Some(imageops::blur(&on, n as f32 * 0.014))
        };
        (0..n * n)
            .map(|i| {
                let (x, y) = (i % n, i / n);
                let mut c = mix(top, bottom, y as f32 / n as f32);
                if let Some(sh) = &shade
                    && y >= n / 60
                {
                    c = mix(c, [0.0; 3], sh.get_pixel(x, y - n / 60).0[3] as f32 / 255.0 * 0.22);
                }
                if x >= off && y >= off && x < off + g && y < off + g {
                    let (l, a) = straight(logo.get_pixel(x - off, y - off));
                    c = mix(c, l, a);
                }
                c
            })
            .collect()
    });
    let half = n as f32 / 2.0;
    let (mid, soft, drop) = (s as f32 / 2.0, s as f32 * 0.035, s as f32 * 0.014);
    let up = if flat { 0.0 } else { s as f32 * 0.008 };
    RgbaImage::from_fn(s, s, |x, y| {
        let (fx, fy) = (x as f32 + 0.5 - mid, y as f32 + 0.5 - mid + up);
        let d = away(fx, fy, half);
        let cover = (0.5 - d).clamp(0.0, 1.0);
        let shadow = if flat { 0.0 } else { 0.34 } * (1.0 - smooth(-soft * 0.6, soft, away(fx, fy - drop, half)));
        let mut c = [0.0; 3];
        if cover > 0.0 {
            let q = |f: f32| ((f + half) as i32).clamp(0, n as i32 - 1) as u32;
            c = tile[(q(fy) * n + q(fx)) as usize];
            let down = (fy / half).clamp(-1.0, 1.0);
            // Light from above: a little brighter at the top, a little darker at the bottom.
            c = if flat {
                c
            } else if down < 0.0 {
                mix(c, [1.0; 3], 0.12 * down * down)
            } else {
                mix(c, [0.0; 3], 0.10 * down * down)
            };
        }
        let a = cover + shadow * (1.0 - cover);
        let [r, g, b] = c.map(|c| (c.clamp(0.0, 1.0) * cover * 255.0) as u8);
        Rgba([r, g, b, (a * 255.0) as u8])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn disc(bg: [u8; 3], ink: [u8; 3]) -> RgbaImage {
        RgbaImage::from_fn(200, 200, |x, y| {
            let (u, v) = (x as f32 - 99.5, y as f32 - 99.5);
            let c = if u.abs() < 40.0 && v.abs() < 12.0 { ink } else { bg };
            if u.hypot(v) < 99.0 {
                Rgba([c[0], c[1], c[2], 255])
            } else {
                Rgba([0; 4])
            }
        })
    }
    fn near(p: &Rgba<u8>, c: [u8; 3]) -> bool {
        (0..3).all(|i| p.0[i].abs_diff(c[i]) < 26)
    }
    #[test]
    fn a_round_background_fills_the_tile() {
        let i = artwork(&disc([30, 215, 96], [0; 3]), 256, false);
        assert!(
            near(i.get_pixel(128, 126), [0; 3]),
            "the mark stays: {:?}",
            i.get_pixel(128, 126)
        );
        // Outside the old disc, inside the tile.
        assert!(near(i.get_pixel(50, 50), [30, 215, 96]), "{:?}", i.get_pixel(50, 50));
        assert!(i.get_pixel(1, 1).0[3] < 10);
    }
    #[test]
    fn glass_tiles_are_clear_and_white() {
        let bar = RgbaImage::from_fn(200, 200, |x, _| {
            if (60..140).contains(&x) {
                Rgba([200, 30, 60, 255])
            } else {
                Rgba([0; 4])
            }
        });
        for icon in [disc([30, 215, 96], [0; 3]), bar] {
            let (i, g) = glass(&icon, 256, false);
            let g = g.unwrap();
            assert!(
                i.pixels()
                    .all(|p| p.0[0] == p.0[1] && p.0[1] == p.0[2] && p.0[0] <= p.0[3]),
                "no colour"
            );
            assert!(
                i.get_pixel(128, 128).0[0] > 200,
                "white marks: {:?}",
                i.get_pixel(128, 128)
            );
            assert!(
                (30..110).contains(&i.get_pixel(60, 128).0[3]),
                "clear tile: {:?}",
                i.get_pixel(60, 128)
            );
            // The glass is exactly under the tile.
            for (x, y) in [(128, 128), (128, 40), (128, 32), (60, 60), (3, 3)] {
                assert_eq!(i.get_pixel(x, y).0[3] > 5, g.get_pixel(x, y).0[3] > 100, "{x} {y}");
            }
        }
        assert!(
            glass(&disc([9; 3], [0; 3]), 64, true).1.is_none(),
            "the bin has no tile"
        );
    }
    #[test]
    fn no_edge_glows() {
        let plain = disc([60, 90, 160], [255; 3]);
        // From the middle of the tile out to its edge: along the top, and into a corner.
        for (i, n) in [
            (artwork(&plain, 256, false), "macOS"),
            (glass(&plain, 256, false).0, "glass"),
        ] {
            for (dx, dy) in [(0i32, -1i32), (1, -1), (1, 1), (-1, 1), (0, 1)] {
                let line: Vec<i32> = (60..128)
                    .map(|k| i.get_pixel((128 + dx * k) as u32, (128 + dy * k) as u32).0)
                    .take_while(|p| p[3] > 0)
                    .map(|p| p[1] as i32)
                    .collect();
                let most = line.iter().max().unwrap();
                assert!(most - line[0] < 24, "{n} {dx} {dy}: {line:?}");
            }
        }
    }
    #[test]
    fn a_loose_logo_lies_on_white_and_a_white_one_on_dark() {
        let bar = |c: [u8; 3]| {
            RgbaImage::from_fn(200, 200, |x, _| {
                if (60..140).contains(&x) {
                    Rgba([c[0], c[1], c[2], 255])
                } else {
                    Rgba([0; 4])
                }
            })
        };
        let (dark, pale) = (
            artwork(&bar([20, 60, 200]), 256, false),
            artwork(&bar([255; 3]), 256, false),
        );
        assert!(near(dark.get_pixel(128, 126), [20, 60, 200]) && dark.get_pixel(40, 126).0[0] > 225);
        assert!(pale.get_pixel(128, 126).0[0] > 240 && pale.get_pixel(40, 126).0[0] < 90);
        assert_eq!(
            artwork(&bar([9; 3]), 64, true).get_pixel(2, 32).0[3],
            0,
            "the bin has no tile"
        );
    }
}
