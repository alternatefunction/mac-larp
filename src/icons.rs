// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! App icons at exactly the size they are drawn in, so that they are sharp at every size and scale.
use crate::config::Art;
use crate::worker::{Icon, Worker};
use egui::{Color32, ColorImage, Context, TextureHandle};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub struct Icons {
    /// Large pictures; None while one is loading or if there is none.
    art: HashMap<String, Option<[Arc<ColorImage>; 2]>>,
    /// The same at the sizes needed so far, px.
    made: HashMap<(String, u32), TextureHandle>,
}

impl Icons {
    /// Has an icon loaded, unless it is there or on its way.
    pub fn want(&mut self, id: &str, worker: &Worker) {
        if !self.art.contains_key(id) {
            self.art.insert(id.into(), None);
            worker.request_icon(id, Art::Plain);
        }
    }
    /// True if it is one that was asked for.
    pub fn got(&mut self, id: &str, icon: Option<&Icon>) -> bool {
        let Some(a) = self.art.get_mut(id) else {
            return false;
        };
        *a = icon.map(|i| [i.art[1].clone(), i.art[2].clone()]);
        self.made.retain(|k, _| k.0 != id);
        true
    }
    /// Those that couldn't be read get another try, and too many make room.
    pub fn tidy(&mut self) {
        if self.art.len() > 600 {
            self.art.clear();
        }
        self.art.retain(|_, a| a.is_some());
        let art = &self.art;
        self.made.retain(|k, _| art.contains_key(&k.0));
    }
    /// An icon that is `side` points large.
    pub fn picture(&mut self, ctx: &Context, id: &str, side: f32) -> Option<egui::TextureId> {
        let px = ((side * ctx.pixels_per_point()).round() as u32).max(1);
        let [middle, large] = self.art.get(id)?.as_ref()?;
        let key = (id.to_string(), px);
        let t = self.made.entry(key).or_insert_with(|| {
            let from = if px * 2 <= middle.width() as u32 { middle } else { large };
            ctx.load_texture(id, shrink(from, px), egui::TextureOptions::LINEAR)
        });
        Some(t.id())
    }
}

/// A picture with premultiplied colors at `side` x `side` px.
pub fn shrink(from: &ColorImage, side: u32) -> ColorImage {
    let (w, h) = (from.width() as u32, from.height() as u32);
    if (w, h) == (side, side) {
        return from.clone();
    }
    let Some(i) = image::RgbaImage::from_raw(w, h, from.as_raw().to_vec()) else {
        return from.clone();
    };
    let i = image::imageops::resize(&i, side, side, image::imageops::FilterType::CatmullRom);
    // Sharpening may make a color stronger than its alpha allows, which would glow.
    let px = i.pixels().map(|p| {
        let [r, g, b, a] = p.0;
        Color32::from_rgba_premultiplied(r.min(a), g.min(a), b.min(a), a)
    });
    ColorImage::new([side as usize; 2], px.collect())
}

/// The place of an icon around `at`, on whole pixels, so that nothing is blurred.
pub fn on_pixels(ctx: &Context, at: egui::Pos2, side: f32) -> egui::Rect {
    let s = ctx.pixels_per_point();
    let side = (side * s).round() / s;
    let snap = |v: f32| ((v - side / 2.0) * s).round() / s;
    egui::Rect::from_min_size(egui::pos2(snap(at.x), snap(at.y)), egui::Vec2::splat(side))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_icons_keep_all_of_the_large_one() {
        // Fine stripes: leaving pixels out would show only one of the two.
        let stripes = |i: usize| {
            if i.is_multiple_of(2) {
                Color32::WHITE
            } else {
                Color32::BLACK
            }
        };
        let large = ColorImage::new([256, 256], (0..256 * 256).map(stripes).collect());
        let small = shrink(&large, 20);
        assert_eq!(small.resolution(), [20, 20]);
        assert!(
            small
                .pixels()
                .iter()
                .all(|p| (90..165).contains(&p.r()) && p.a() == 255)
        );
        // An edge doesn't glow.
        let edge = |i: usize| {
            if i % 256 < 100 {
                Color32::WHITE
            } else {
                Color32::TRANSPARENT
            }
        };
        let edge = shrink(&ColorImage::new([256, 256], (0..256 * 256).map(edge).collect()), 37);
        assert!(edge.pixels().iter().all(|p| p.r() <= p.a()));
    }
    #[test]
    fn icons_lie_on_whole_pixels() {
        let ctx = Context::default();
        let r = on_pixels(&ctx, egui::pos2(10.3, 20.7), 21.4);
        assert_eq!((r.width(), r.left().fract(), r.top().fract()), (21.0, 0.0, 0.0));
    }
}
