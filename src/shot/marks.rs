// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What is drawn on a screenshot. Everything is in pixels of the picture, and the same code draws it in the window and
//! into the finished picture.
use super::pick::Area;
use super::screen::Picture;
use crate::gpu::{self, Gpu};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Pen(Vec<Pos2>),
    /// From, and to where it points.
    Arrow(Pos2, Pos2),
    Box(Rect),
    /// Its upper left corner, and what it says.
    Text(Pos2, String),
    Blur(Rect),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub what: What,
    pub color: Color32,
    /// How thick its lines are.
    pub size: f32,
}
/// How large letters are for lines this thick.
const LETTERS: f32 = 4.5;

impl Mark {
    /// Too small to be meant.
    pub fn is_nothing(&self) -> bool {
        let small = |r: &Rect| r.width() < 3.0 || r.height() < 3.0;
        match &self.what {
            What::Pen(v) => v.is_empty(),
            What::Arrow(a, b) => a.distance(*b) < 4.0,
            What::Box(r) | What::Blur(r) => small(r),
            What::Text(_, t) => t.trim().is_empty(),
        }
    }
    /// `to` says where a point of the picture is, and `k` how large one of its pixels. What is blurred is in the
    /// picture already.
    pub fn paint(&self, p: &Painter, to: impl Fn(Pos2) -> Pos2, k: f32) {
        let (line, color) = (self.size * k, self.color);
        match &self.what {
            What::Pen(v) => {
                round_line(p, v.iter().map(|a| to(*a)).collect(), line, color);
            }
            What::Arrow(a, b) => {
                let (a, b) = (to(*a), to(*b));
                round_line(p, vec![a, b], line, color);
                round_line(p, head(a, b, line).to_vec(), line, color);
            }
            What::Box(r) => {
                let r = Rect::from_min_max(to(r.min), to(r.max));
                p.rect_stroke(r, line, Stroke::new(line, color), StrokeKind::Middle);
            }
            What::Text(at, t) => {
                p.galley(to(*at), self.letters(p, t, k), color);
            }
            What::Blur(_) => {}
        }
    }
    fn letters(&self, p: &Painter, t: &str, k: f32) -> std::sync::Arc<egui::Galley> {
        p.layout_no_wrap(t.into(), gpu::bold(self.size * LETTERS * k), self.color)
    }
    /// The line that shows where the next letter goes.
    pub fn caret(&self, p: &Painter, to: impl Fn(Pos2) -> Pos2, k: f32) -> Option<[Pos2; 2]> {
        let What::Text(at, t) = &self.what else { return None };
        let g = self.letters(p, t, k);
        let end = g.pos_from_cursor(g.end()).translate(to(*at).to_vec2());
        Some([end.center_top(), end.center_bottom()])
    }
}

/// A line that is round at every bend and both ends.
fn round_line(p: &Painter, v: Vec<Pos2>, line: f32, color: Color32) {
    for a in &v {
        p.circle_filled(*a, line / 2.0, color);
    }
    p.add(Shape::line(v, Stroke::new(line, color)));
}
/// The head of an arrow from `a` to `b`: open, and as wide as that of its symbol among the tools.
fn head(a: Pos2, b: Pos2, line: f32) -> [Pos2; 3] {
    let far = a.distance(b).max(0.01);
    let back = (a - b) / far * (line * 5.0).min(far * 0.6) * std::f32::consts::FRAC_1_SQRT_2;
    [b + back + back.rot90(), b, b + back - back.rot90()]
}

/// Makes a part of the picture unreadable: only the mean of large squares is left, with soft edges between them.
pub fn blur(p: &mut Picture, r: Rect, size: f32) {
    let (w, h) = (p.size().0 as usize, p.size().1 as usize);
    let clip = |v: f32, most: usize| (v.round().max(0.0) as usize).min(most);
    let (x0, x1) = (clip(r.left(), w), clip(r.right(), w));
    let (y0, y1) = (clip(r.top(), h), clip(r.bottom(), h));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // Large letters need larger squares.
    let high = (x1 - x0).min(y1 - y0) as f32;
    let cell = (size * 4.0).max(high / 4.0).max(12.0) as usize;
    let (cols, rows) = ((x1 - x0).div_ceil(cell), (y1 - y0).div_ceil(cell));
    let mut mean = vec![[0f32; 3]; cols * rows];
    for (n, m) in mean.iter_mut().enumerate() {
        let (x, y) = (x0 + n % cols * cell, y0 + n / cols * cell);
        let mut count = 0.0;
        for j in y..(y + cell).min(y1) {
            for c in p.px[(j * w + x) * 4..(j * w + (x + cell).min(x1)) * 4].chunks_exact(4) {
                (0..3).for_each(|i| m[i] += c[i] as f32);
                count += 1.0;
            }
        }
        m.iter_mut().for_each(|v| *v /= count);
    }
    // Between the middles of two squares their colours go over into each other.
    let between = |at: usize, n: usize| {
        let v = ((at as f32 + 0.5) / cell as f32 - 0.5).clamp(0.0, n as f32 - 1.0);
        let i = v as usize;
        (i, (i + 1).min(n - 1), v - i as f32)
    };
    for y in y0..y1 {
        let (a, b, v) = between(y - y0, rows);
        for x in x0..x1 {
            let (l, r, u) = between(x - x0, cols);
            let o = &mut p.px[(y * w + x) * 4..][..3];
            for (i, o) in o.iter_mut().enumerate() {
                let row = |n: usize| mean[n * cols + l][i] * (1.0 - u) + mean[n * cols + r][i] * u;
                *o = (row(a) * (1.0 - v) + row(b) * v).round() as u8;
            }
        }
    }
}
/// The picture with what is blurred in it, and nothing else yet.
pub fn blurred(p: &Picture, marks: &[Mark]) -> Picture {
    let mut p = p.clone();
    for m in marks {
        if let What::Blur(r) = m.what {
            blur(&mut p, r, m.size);
        }
    }
    p
}
/// The finished picture.
pub fn finished(gpu: &Gpu, p: &Picture, marks: &[Mark], crop: Option<Rect>) -> Option<Picture> {
    let mut out = blurred(p, marks);
    if marks.iter().any(|m| !matches!(m.what, What::Blur(_))) {
        let over = gpu::layer(gpu, p.size(), |p| {
            for m in marks {
                m.paint(p, |a| a, 1.0);
            }
        })?;
        for (o, s) in out.px.chunks_exact_mut(4).zip(over.chunks_exact(4)) {
            lay(o, s);
        }
    }
    let Some(c) = crop else { return Some(out) };
    let a: Area = (
        c.left().round() as i32,
        c.top().round() as i32,
        c.right().round() as i32,
        c.bottom().round() as i32,
    );
    out.part(a)
}
/// Lays a pixel, whose colour is multiplied by its alpha, over one whose colour is not.
fn lay(o: &mut [u8], s: &[u8]) {
    if s[3] == 0 {
        return;
    }
    let below = o[3] as f32 / 255.0 * (1.0 - s[3] as f32 / 255.0);
    let all = s[3] as f32 / 255.0 + below;
    for i in 0..3 {
        o[i] = ((s[i] as f32 + o[i] as f32 * below) / all).round().min(255.0) as u8;
    }
    o[3] = (all * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;
    fn stripes(w: i32, h: i32) -> Picture {
        let px = (0..w * h).flat_map(|i| [if i % w % 2 == 0 { 0 } else { 200 }; 3].into_iter().chain([255]));
        Picture {
            area: (0, 0, w, h),
            px: px.collect(),
        }
    }
    #[test]
    fn nothing_can_be_read_where_it_is_blurred() {
        let mut p = stripes(120, 80);
        let before = p.clone();
        blur(&mut p, Rect::from_min_max(pos2(20.0, 10.0), pos2(500.0, 60.0)), 5.0);
        let at = |p: &Picture, x: usize, y: usize| p.px[(y * 120 + x) * 4];
        for y in 0..80 {
            for x in 0..120 {
                if x >= 20 && (10..60).contains(&y) {
                    assert!((95..=105).contains(&at(&p, x, y)), "{x} {y}: {}", at(&p, x, y));
                } else {
                    assert_eq!(at(&p, x, y), at(&before, x, y));
                }
            }
        }
        // Beside the picture there is nothing to do.
        blur(&mut p, Rect::from_min_max(pos2(200.0, 10.0), pos2(500.0, 60.0)), 5.0);
        blur(&mut p, Rect::from_min_max(pos2(-90.0, -10.0), pos2(-5.0, 60.0)), 5.0);
    }
    #[test]
    fn an_arrow_points_where_it_ends() {
        let near = |a: Pos2, b: Pos2| assert!(a.distance(b) < 0.01, "{a:?}, not {b:?}");
        // Like its symbol: up to the right, with one line to the left and one down.
        let h = head(pos2(0.0, 100.0), pos2(100.0, 0.0), 5.0);
        for (a, b) in h
            .into_iter()
            .zip([pos2(100.0, 25.0), pos2(100.0, 0.0), pos2(75.0, 0.0)])
        {
            near(a, b);
        }
        // A short one has a small head.
        let h = head(pos2(0.0, 0.0), pos2(10.0, 0.0), 5.0);
        assert!(h.iter().all(|p| p.x > 5.0 && p.y.abs() < 5.0), "{h:?}");
    }
    #[test]
    fn colours_are_laid_over_each_other() {
        let mut o = [10, 20, 30, 255];
        lay(&mut o, &[0, 0, 0, 0]);
        assert_eq!(o, [10, 20, 30, 255]);
        lay(&mut o, &[100, 50, 0, 128]);
        assert_eq!(o, [105, 60, 15, 255]);
        let mut clear = [0; 4];
        lay(&mut clear, &[100, 50, 0, 128]);
        assert_eq!(clear, [199, 100, 0, 128]);
    }
}
