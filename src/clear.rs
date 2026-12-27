// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Apple's "Clear" icon look: the artwork alone, in translucent white, straight on the dock's
//! glass or on the icon's own background turned into glass.
use crate::config::Art;
use crate::worker::{bounds, fit};
use image::{Rgba, RgbaImage, imageops};

type Rgb = [f32; 3];

pub fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
pub fn luma(c: Rgb) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}
pub fn dist(a: Rgb, b: Rgb) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
/// Straight colour and alpha of a premultiplied pixel.
pub fn straight(p: &Rgba<u8>) -> (Rgb, f32) {
    let a = p.0[3] as f32 / 255.0;
    (
        [0, 1, 2].map(|i| {
            if a > 0.0 {
                (p.0[i] as f32 / 255.0 / a).min(1.0)
            } else {
                0.0
            }
        }),
        a,
    )
}

/// A plate's colour, as a gradient across the icon (x and y run from -1 to 1).
pub struct Plate {
    mid: Rgb,
    dx: Rgb,
    dy: Rgb,
    pub round: bool,
}
impl Plate {
    pub fn at(&self, x: f32, y: f32) -> Rgb {
        [0, 1, 2].map(|i| self.mid[i] + self.dx[i] * x + self.dy[i] * y)
    }

    /// Finds the coloured square or disc many icons sit on, by looking just inside the outline.
    pub fn find(img: &RgbaImage) -> Option<Self> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        if w.min(h) / w.max(h) < 0.94 {
            return None;
        }
        let fill = img.pixels().filter(|p| p.0[3] > 200).count() as f32 / (w * h);
        if fill < 0.74 {
            return None;
        }
        let mut ring: Vec<(f32, f32, Rgb)> = vec![];
        for i in 0..128 {
            let (s, c) = (i as f32 * std::f32::consts::TAU / 128.0).sin_cos();
            let at = |r: f32| ((c * r + 1.0) * 0.5 * (w - 1.0), (s * r + 1.0) * 0.5 * (h - 1.0));
            let inside = |r: f32| {
                let (x, y) = at(r);
                x >= 0.0 && y >= 0.0 && x < w && y < h && img.get_pixel(x as u32, y as u32).0[3] > 230
            };
            let Some(edge) = (0..70).map(|k| 1.42 - k as f32 * 0.02).find(|&r| inside(r)) else {
                continue;
            };
            let r = edge - 0.11;
            let (x, y) = at(r);
            ring.push((c * r, s * r, straight(img.get_pixel(x as u32, y as u32)).0));
        }
        if ring.len() < 100 {
            return None;
        }
        let fit = |v: &[(f32, f32, Rgb)]| {
            let n = v.len() as f32;
            let (mx, my) = (
                v.iter().map(|p| p.0).sum::<f32>() / n,
                v.iter().map(|p| p.1).sum::<f32>() / n,
            );
            let (sx, sy) = (
                v.iter().map(|p| (p.0 - mx).powi(2)).sum::<f32>().max(1e-3),
                v.iter().map(|p| (p.1 - my).powi(2)).sum::<f32>().max(1e-3),
            );
            let dx = [0, 1, 2].map(|i| v.iter().map(|p| (p.0 - mx) * p.2[i]).sum::<f32>() / sx);
            let dy = [0, 1, 2].map(|i| v.iter().map(|p| (p.1 - my) * p.2[i]).sum::<f32>() / sy);
            let mid = [0, 1, 2].map(|i| v.iter().map(|p| p.2[i]).sum::<f32>() / n - dx[i] * mx - dy[i] * my);
            Plate {
                mid,
                dx,
                dy,
                round: fill < 0.86,
            }
        };
        // Artwork may touch the outline here and there: fit again without the worst fifth.
        let first = fit(&ring);
        ring.sort_by(|a, b| dist(a.2, first.at(a.0, a.1)).total_cmp(&dist(b.2, first.at(b.0, b.1))));
        ring.truncate(ring.len() * 4 / 5);
        let plate = fit(&ring);
        let off = (ring.iter().map(|p| dist(p.2, plate.at(p.0, p.1)).powi(2)).sum::<f32>() / ring.len() as f32).sqrt();
        (off < 0.09).then_some(plate)
    }
}

/// Marks found on a background: their opacity for every pixel.
enum Marks {
    /// They are the whole logo; the plate under them drops away.
    Logo(Vec<f32>),
    /// The background's shape belongs to the logo.
    Shape(Vec<f32>),
}

/// None if nothing stands out from the plate.
fn from_plate(img: &RgbaImage, plate: &Plate) -> Option<Marks> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let p = if plate.round { 2.0 } else { 5.0 };
    let mut v = Vec::with_capacity((w * h) as usize);
    let (mut lighter, mut darker) = (0.0, 0.0);
    for (x, y, px) in img.enumerate_pixels() {
        let (nx, ny) = ((x as f32 + 0.5) / w * 2.0 - 1.0, (y as f32 + 0.5) / h * 2.0 - 1.0);
        let r = (nx.abs().powf(p) + ny.abs().powf(p)).powf(1.0 / p);
        let (c, a) = straight(px);
        let b = plate.at(nx, ny);
        // The outline's own shading isn't artwork.
        let d = dist(c, b) * a * (1.0 - smooth(0.88, 0.94, r));
        if luma(c) > luma(b) {
            lighter += d
        } else {
            darker += d
        }
        v.push(d);
    }
    let mut sorted = v.clone();
    sorted.sort_by(f32::total_cmp);
    let top = sorted[sorted.len() * 985 / 1000];
    if top < 0.12 {
        return None;
    }
    v.iter_mut().for_each(|d| {
        let t = (*d / top).min(1.0);
        *d = smooth(0.12, 0.5, t) * (0.6 + 0.4 * t)
    });
    let cover = v.iter().sum::<f32>() / v.len() as f32;
    if !(0.015..0.7).contains(&cover) {
        return None;
    }
    // Dark marks on a disc: the disc itself is the logo.
    if plate.round && darker > lighter {
        return Some(Marks::Shape(v));
    }
    if plate.round {
        // A mark that runs all along the rim outlines the disc, so the disc is part of the logo.
        let along = v
            .iter()
            .enumerate()
            .filter(|(i, d)| {
                let (x, y) = (
                    (*i as f32 % w + 0.5) / w * 2.0 - 1.0,
                    ((*i as f32 / w).floor() + 0.5) / h * 2.0 - 1.0,
                );
                **d > 0.3 && x.hypot(y) > 0.78
            })
            .map(|(i, _)| {
                let (x, y) = (i as f32 % w - w / 2.0, (i as f32 / w).floor() - h / 2.0);
                ((y.atan2(x) / std::f32::consts::TAU + 0.5) * 24.0) as u32 % 24
            })
            .fold(0u32, |m, k| m | 1 << k)
            .count_ones();
        if along >= 20 {
            return Some(Marks::Shape(v));
        }
    }
    Some(Marks::Logo(v))
}

/// The marks are darker than what is around them.
fn dark_marks(img: &RgbaImage, marks: &[f32]) -> bool {
    let mean = |on: bool| {
        let v: Vec<f32> = img
            .pixels()
            .zip(marks)
            .filter(|(p, m)| p.0[3] > 200 && (**m > 0.5) == on)
            .map(|(p, _)| luma(straight(p).0))
            .collect();
        v.iter().sum::<f32>() / v.len().max(1) as f32
    };
    mean(true) < mean(false)
}

/// How deep inside the outline every pixel is: 0 at the edge, 1 a little further in.
fn inside(img: &RgbaImage) -> Vec<f32> {
    let (w, h) = img.dimensions();
    let m = (w.max(h) / 10).max(2);
    let mut a = image::GrayImage::new(w + 2 * m, h + 2 * m);
    for (x, y, p) in img.enumerate_pixels() {
        a.put_pixel(x + m, y + m, image::Luma([p.0[3]]));
    }
    let soft = imageops::blur(&a, w.max(h) as f32 * 0.02);
    (0..w * h)
        .map(|i| smooth(0.84, 0.995, soft.get_pixel(i % w + m, i / w + m).0[0] as f32 / 255.0))
        .collect()
}

/// How much is drawn on the background itself: the length of the edges between its own colours,
/// in icon widths. As glass, a background like that would lose the picture.
fn drawing(img: &RgbaImage, marks: &[f32], deep: &[f32]) -> f32 {
    let (w, h) = img.dimensions();
    let k = (w.max(h) / 40).max(1);
    let clean = |x: u32, y: u32| {
        let i = (y * w + x) as usize;
        marks[i] < 0.02 && deep[i] > 0.9
    };
    let mut edges = 0;
    for y in 0..h.saturating_sub(2 * k) {
        for x in 0..w.saturating_sub(2 * k) {
            // Two steps to each side, all off the marks, whose soft edges would count otherwise.
            let edge = |dx: u32, dy: u32| {
                (0..=2).all(|n| clean(x + dx * n, y + dy * n))
                    && dist(
                        straight(img.get_pixel(x, y)).0,
                        straight(img.get_pixel(x + 2 * dx, y + 2 * dy)).0,
                    ) > 0.16
            };
            edges += (edge(k, 0) || edge(0, k)) as u32;
        }
    }
    edges as f32 / (2 * k) as f32 / w.max(h) as f32
}

/// White or black marks on a background of any other shape and colour, or None for pictures
/// without such a background.
fn from_shape(img: &RgbaImage) -> Option<Marks> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let area = img.pixels().map(|p| p.0[3] as f32 / 255.0).sum::<f32>();
    let deep = inside(img);
    let marks = |light: bool| -> Option<Vec<f32>> {
        let v: Vec<f32> = img
            .pixels()
            .zip(&deep)
            .map(|(p, d)| {
                let (c, a) = straight(p);
                let t = if light {
                    smooth(0.6, 0.94, c[0].min(c[1]).min(c[2]))
                } else {
                    1.0 - smooth(0.24, 0.6, c[0].max(c[1]).max(c[2]))
                };
                t * a * d
            })
            .collect();
        let sum = v.iter().sum::<f32>();
        // Marks don't run along the outline, and there is little between them and the background.
        let rim: Vec<f32> = deep
            .iter()
            .map(|d| if *d > 0.3 && *d < 0.98 { 1.0 } else { 0.0 })
            .collect();
        let touch = v
            .iter()
            .zip(&rim)
            .map(|(v, r)| if *v > 0.25 { *r } else { 0.0 })
            .sum::<f32>()
            / rim.iter().sum::<f32>().max(1.0);
        let muddle = v.iter().map(|t| 4.0 * t * (1.0 - t)).sum::<f32>() / sum.max(1.0);
        ((0.015..0.45).contains(&(sum / area)) && touch < 0.2 && muddle < 0.5).then_some(v)
    };
    let v = marks(true).or_else(|| marks(false))?;
    if drawing(img, &v, &deep) > 0.3 {
        return None;
    }
    let square = w.min(h) / w.max(h) > 0.94 && area / w / h > 0.925;
    Some(if square { Marks::Logo(v) } else { Marks::Shape(v) })
}

/// Shades of white following the icon's own light and dark parts.
pub fn from_shades(img: &RgbaImage) -> Vec<f32> {
    shades(img, 0.52, 0.0)
}
/// The darkest part is `least` white. Where two colours meet there is a gap that takes `gap` of the white away, so
/// parts of the same brightness don't run into one another.
pub fn shades(img: &RgbaImage, least: f32, gap: f32) -> Vec<f32> {
    let reach = (img.width().max(img.height()) / 90).max(1);
    let meets = |x: u32, y: u32| {
        let at = |x: u32, y: u32| straight(img.get_pixel(x.min(img.width() - 1), y.min(img.height() - 1)));
        let far = |a: (Rgb, f32), b: (Rgb, f32)| if a.1 > 0.9 && b.1 > 0.9 { dist(a.0, b.0) } else { 0.0 };
        let (l, t) = (x.saturating_sub(reach), y.saturating_sub(reach));
        far(at(l, y), at(x + reach, y)).max(far(at(x, t), at(x, y + reach)))
    };
    let mut l: Vec<f32> = img
        .pixels()
        .filter(|p| p.0[3] > 200)
        .map(|p| luma(straight(p).0))
        .collect();
    l.sort_by(f32::total_cmp);
    let q = |f: f32| l.get((l.len() as f32 * f) as usize).copied().unwrap_or(1.0);
    let (lo, hi) = (q(0.04), q(0.96));
    img.enumerate_pixels()
        .map(|(x, y, p)| {
            let (c, a) = straight(p);
            let white = if hi - lo < 0.08 {
                0.95
            } else {
                least + (0.98 - least) * smooth(0.0, 1.0, (luma(c) - lo) / (hi - lo))
            };
            let cut = if gap > 0.0 && a > 0.0 {
                gap * smooth(0.16, 0.42, meets(x, y))
            } else {
                0.0
            };
            a * white * (1.0 - cut)
        })
        .collect()
}

/// An image without a tile is this much larger than the icon's place in the dock, because wide
/// logos may reach a little past it.
pub const BLEED: f32 = 1.25;

/// Longest side of a logo taken off its plate, as a share of the icon's place in the dock.
/// `w` and `h` are its share of the plate. Enlarging every plate alike keeps families such as
/// Adobe's at one letter height; the limits keep the rest about as big as whole icons.
fn logo_size(w: f32, h: f32) -> f32 {
    let mean = (w * h).sqrt();
    (w.max(h) * (1.4 * mean).clamp(0.80, 0.94) / mean).min(1.14)
}

/// The background of an icon as the dock's shader needs it to draw glass, `s` x `s`. Red and
/// green: which way and how steeply the glass bends, 128 being flat. Blue: its shadow. Alpha:
/// where there is glass. Edges between colours of the background become creases in it.
pub fn pane(img: &RgbaImage, marks: &[f32], s: u32) -> RgbaImage {
    let mut tones: Vec<f32> = img
        .pixels()
        .zip(marks)
        .filter(|(p, m)| p.0[3] > 200 && **m < 0.02)
        .map(|(p, _)| luma(straight(p).0))
        .collect();
    tones.sort_by(f32::total_cmp);
    let middle = tones.get(tones.len() / 2).copied().unwrap_or(0.5);
    // Alpha, and tone times alpha, so nothing outside the icon counts.
    let flat = RgbaImage::from_fn(img.width(), img.height(), |x, y| {
        let (c, a) = straight(img.get_pixel(x, y));
        let t = middle + (luma(c) - middle) * (1.0 - marks[(y * img.width() + x) as usize]);
        let (a, t) = ((a * 255.0) as u8, (a * t * 255.0) as u8);
        Rgba([t, t, t, a])
    });
    let mut on = RgbaImage::new(s, s);
    let size = (s as f32 / BLEED).round() as u32;
    imageops::replace(
        &mut on,
        &fit(&flat, size),
        ((s - size) / 2) as i64,
        ((s - size) / 2) as i64,
    );
    let (wide, fine) = (s as f32 * 0.034, s as f32 * 0.008);
    let (outline, creases) = (imageops::blur(&on, wide), imageops::blur(&on, fine));
    let shade = imageops::blur(&on, s as f32 * 0.02);
    let height = |x: i32, y: i32| {
        let (x, y) = (x.clamp(0, s as i32 - 1) as u32, y.clamp(0, s as i32 - 1) as u32);
        let c = creases.get_pixel(x, y).0;
        outline.get_pixel(x, y).0[3] as f32 / 255.0 + 0.22 * c[0] as f32 / c[3].max(1) as f32
    };
    let slope = |a: f32, b: f32| (128.0 + (b - a) / 4.0 * wide * 2.5 * 127.0).clamp(1.0, 255.0) as u8;
    RgbaImage::from_fn(s, s, |x, y| {
        let (i, j) = (x as i32, y as i32);
        let a = on.get_pixel(x, y).0[3];
        // Outside, only the outline's own slope matters.
        let (dx, dy) = if a > 200 {
            (
                (height(i - 2, j), height(i + 2, j)),
                (height(i, j - 2), height(i, j + 2)),
            )
        } else {
            let o = |x: i32, y: i32| {
                outline
                    .get_pixel(x.clamp(0, s as i32 - 1) as u32, y.clamp(0, s as i32 - 1) as u32)
                    .0[3] as f32
                    / 255.0
            };
            ((o(i - 2, j), o(i + 2, j)), (o(i, j - 2), o(i, j + 2)))
        };
        let down = s / 50;
        Rgba([
            slope(dx.0, dx.1),
            slope(dy.0, dy.1),
            if y >= down {
                shade.get_pixel(x, y - down).0[3]
            } else {
                0
            },
            a,
        ])
    })
}

/// White artwork on nothing, `s` x `s`, premultiplied, from a premultiplied icon, and the glass
/// that goes under it (see `pane`) when `style` asks for that and the icon has a background.
/// `free` icons (the bin) never have a background. Everything is as big as the icon it came from, inside `BLEED`.
pub fn artwork(img: &RgbaImage, s: u32, free: bool, style: Art) -> (RgbaImage, Option<RgbaImage>) {
    let glassy = style == Art::Glass;
    let cut = |i: &RgbaImage, b: (u32, u32, u32, u32)| imageops::crop_imm(i, b.0, b.1, b.2, b.3).to_image();
    let b = bounds(img);
    let icon = cut(img, b);
    let plate = if free {
        None
    } else {
        Plate::find(&icon).and_then(|p| from_plate(&icon, &p))
    };
    let found = plate.or_else(|| (glassy && !free).then(|| from_shape(&icon)).flatten());
    let mut glass = None;
    let (alpha, logo) = match found {
        Some(Marks::Logo(v)) if !glassy => (v, true),
        Some(Marks::Logo(v) | Marks::Shape(v)) if glassy => {
            glass = Some(pane(&icon, &v, s));
            (v, false)
        }
        // Without glass the shape is white, and dark marks are holes in it.
        Some(Marks::Shape(v)) if dark_marks(&icon, &v) => (
            v.iter()
                .zip(icon.pixels())
                .map(|(d, p)| p.0[3] as f32 / 255.0 * (1.0 - d))
                .collect(),
            false,
        ),
        _ => (from_shades(&icon), false),
    };
    let mask = RgbaImage::from_fn(b.2, b.3, |x, y| {
        let a = (alpha[(y * b.2 + x) as usize] * 255.0) as u8;
        Rgba([a; 4])
    });
    let (mask, size) = if logo {
        let m = bounds(&mask);
        (
            cut(&mask, m),
            logo_size(m.2 as f32 / b.2 as f32, m.3 as f32 / b.3 as f32) / BLEED,
        )
    } else {
        let mut whole = RgbaImage::new(img.width(), img.height());
        imageops::replace(&mut whole, &mask, b.0 as i64, b.1 as i64);
        (whole, 1.0 / BLEED)
    };
    let size = (s as f32 * size).round() as u32;
    let mut glyph = RgbaImage::new(s, s);
    imageops::replace(
        &mut glyph,
        &fit(&mask, size),
        ((s - size) / 2) as i64,
        ((s - size) / 2) as i64,
    );
    // A soft shadow keeps white readable over a bright backdrop.
    let quarter = imageops::resize(&glyph, s / 4, s / 4, imageops::FilterType::Triangle);
    let shadow = imageops::resize(
        &imageops::blur(&quarter, s as f32 / 110.0),
        s,
        s,
        imageops::FilterType::Triangle,
    );
    for (x, y, p) in glyph.enumerate_pixels_mut() {
        let under = if y >= s / 64 {
            shadow.get_pixel(x, y - s / 64).0[3] as f32 * 0.3
        } else {
            0.0
        };
        p.0[3] = (p.0[3] as f32 + under * (1.0 - p.0[3] as f32 / 255.0)) as u8;
    }
    (glyph, glass)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn icon(round: bool, plate: [u8; 3], mark: [u8; 3]) -> RgbaImage {
        RgbaImage::from_fn(200, 200, |x, y| {
            let (dx, dy) = (x as f32 - 99.5, y as f32 - 99.5);
            if round && dx.hypot(dy) > 100.0 {
                return Rgba([0; 4]);
            }
            let c = if dx.abs() < 40.0 && dy.abs() < 30.0 {
                mark
            } else {
                plate
            };
            Rgba([c[0], c[1], c[2], 255])
        })
    }
    /// Whiteness at the centre, and between the mark and the edge.
    fn look(i: &RgbaImage) -> (u8, u8) {
        let a = artwork(i, 256, false, Art::Clear).0;
        (a.get_pixel(128, 128).0[0], a.get_pixel(128, 40).0[0])
    }
    #[test]
    fn plates_drop_away_and_marks_turn_white() {
        for (round, plate, mark) in [
            (false, [217, 119, 87], [255; 3]),
            (false, [255; 3], [200, 30, 30]),
            (true, [88, 101, 242], [255; 3]),
        ] {
            let (mid, edge) = look(&icon(round, plate, mark));
            assert!(mid > 230 && edge < 10, "{plate:?}: {mid} {edge}");
        }
    }
    #[test]
    fn dark_marks_are_cut_out_of_a_disc() {
        let (mid, edge) = look(&icon(true, [30, 215, 96], [0; 3]));
        assert!(mid < 25 && edge > 230, "{mid} {edge}");
    }
    #[test]
    fn backgrounds_become_glass() {
        let get = |i: &RgbaImage| {
            let (a, g) = artwork(i, 256, false, Art::Glass);
            (
                a,
                g.map(|g| [(128, 128), (60, 128), (2, 2)].map(|(x, y)| g.get_pixel(x, y).0)),
            )
        };
        // Dark marks on a disc turn white; the disc is all glass, with nothing painted on it.
        let (a, g) = get(&icon(true, [30, 215, 96], [0; 3]));
        assert!(a.get_pixel(128, 128).0[0] > 230 && a.get_pixel(60, 128).0[0] == 0);
        let [mid, side, out] = g.expect("glass");
        assert!(mid[3] == 255 && side[3] == 255 && out[3] == 0);
        assert!(
            (120..136).contains(&mid[0]) && (120..136).contains(&mid[1]),
            "flat in the middle: {mid:?}"
        );
        let g = artwork(&icon(true, [30, 215, 96], [0; 3]), 256, false, Art::Glass)
            .1
            .unwrap();
        assert!(
            g.get_pixel(28, 128).0[0] > 180 && g.get_pixel(227, 128).0[0] < 76,
            "it slopes inwards at the sides"
        );
        // A diamond isn't a plate, but it is a background.
        let diamond = RgbaImage::from_fn(200, 200, |x, y| {
            let (x, y) = ((x as f32 - 99.5).abs(), (y as f32 - 99.5).abs());
            if x + y > 100.0 {
                Rgba([0; 4])
            } else if x < 20.0 && y < 25.0 {
                Rgba([255; 4])
            } else {
                Rgba([80, 60, 230, 255])
            }
        });
        assert!(get(&diamond).1.is_some());
        // So is a square, but there has to be a mark on it.
        assert!(get(&icon(false, [217, 119, 87], [255; 3])).1.is_some());
        assert!(get(&icon(true, [30, 215, 96], [30, 215, 96])).1.is_none());
    }
    /// Width and height of the artwork without a tile, as shares of the icon's place in the dock.
    fn size(i: &RgbaImage) -> (f32, f32) {
        let a = artwork(i, 256, false, Art::Clear).0;
        let ink = RgbaImage::from_fn(256, 256, |x, y| {
            if a.get_pixel(x, y).0[0] > 100 {
                Rgba([255; 4])
            } else {
                Rgba([0; 4])
            }
        });
        let b = bounds(&ink);
        (b.2 as f32 / 256.0 * BLEED, b.3 as f32 / 256.0 * BLEED)
    }
    fn mark(w: f32, h: f32) -> RgbaImage {
        RgbaImage::from_fn(200, 200, |x, y| {
            if (x as f32 - 99.5).abs() < 100.0 * w && (y as f32 - 99.5).abs() < 100.0 * h {
                Rgba([255; 4])
            } else {
                Rgba([0, 0, 90, 255])
            }
        })
    }
    #[test]
    fn icons_without_a_plate_keep_their_size_and_place() {
        // Two colours and an odd outline: nothing to take off.
        let img = RgbaImage::from_fn(200, 200, |x, y| {
            if !(20..=190).contains(&y) || (x as i32 - 100).abs() > y as i32 / 3 {
                Rgba([0; 4])
            } else if y < 100 {
                Rgba([200, 60, 60, 255])
            } else {
                Rgba([60, 60, 200, 255])
            }
        });
        let (w, h) = size(&img);
        assert!((w - 0.63).abs() < 0.03 && (h - 0.855).abs() < 0.03, "{w} {h}");
    }
    #[test]
    fn logos_are_as_big_as_whole_icons_and_letters_match() {
        // The proportions of Ae, Ai and Ps on their plates.
        let tall = [(0.82, 0.49), (0.63, 0.49), (0.70, 0.47)].map(|(w, h)| size(&mark(w, h)).1);
        assert!(
            tall.iter().all(|t| (t - tall[0]).abs() < 0.05),
            "letters differ: {tall:?}"
        );
        for (w, h) in [(0.75, 0.42), (0.58, 0.44), (0.3, 0.3), (0.75, 0.75), (0.2, 0.7)] {
            let (a, b) = size(&mark(w, h));
            assert!(
                (a * b).sqrt() > 0.6 && (a * b).sqrt() < 0.97 && a.max(b) < 1.17,
                "{w} x {h} became {a} x {b}"
            );
        }
    }
    #[test]
    fn plain_icons_stay_visible() {
        assert!(look(&icon(false, [40, 90, 200], [40, 90, 200])).0 > 200);
    }
}
