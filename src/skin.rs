// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What the dock, the menu bar and everything that pops up are made of.
use crate::config::{Config, GlassCfg, Paint, Surface, TextColor};
use liquid_rust::{Material, Shadow, Tone};

/// How much of the text's color lies behind what the pointer is on, and behind what is open or chosen; and the same in
/// the menu bar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Marks {
    pub pointed: f32,
    pub open: f32,
    pub bar_pointed: f32,
    pub bar_open: f32,
}
/// How bright it is behind the menu bar, in thousandths. That decides how strong highlights are everywhere.
static GROUND: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(USUAL);
/// Where they are as strong as they were chosen.
const USUAL: u32 = 650;
#[cfg(test)]
pub static STRONGER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
pub fn set_ground(bright: f32) {
    GROUND.store((bright * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed);
}
/// White on something bright is seen less than on something dark, so there is more of it there; never much more.
fn needed(ground: u32) -> f32 {
    let room = |g: u32| 1.0 - 0.57 * g as f32 / 1000.0;
    (room(USUAL) / room(ground)).clamp(0.7, 1.3)
}
/// The round button that takes a notification away. The glass shows through it.
pub fn cross(pointed: bool) -> egui::Color32 {
    if pointed {
        egui::Color32::from_rgba_unmultiplied(110, 110, 110, 160)
    } else {
        egui::Color32::from_rgba_unmultiplied(70, 70, 70, 100)
    }
}
pub fn marks() -> Marks {
    let k = needed(GROUND.load(std::sync::atomic::Ordering::Relaxed));
    #[cfg(test)]
    let k = k * STRONGER.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0;
    Marks {
        pointed: 0.03 * k,
        open: 0.05 * k,
        bar_pointed: 0.05 * k,
        bar_open: 0.07 * k,
    }
}

/// What the settings say about menus and how fast things move, for everything that is drawn.
static FEEL: std::sync::RwLock<Option<(crate::config::Feel, f32)>> = std::sync::RwLock::new(None);
pub fn feel() -> crate::config::Feel {
    FEEL.read().unwrap().map_or_else(Default::default, |f| f.0)
}
pub fn speed() -> f32 {
    FEEL.read().unwrap().map_or(1.0, |f| f.1)
}
/// Returns whether anything looks different now.
pub fn set_feel(f: crate::config::Feel, speed: f32) -> bool {
    let new = (feel(), self::speed()) != (f, speed);
    if new {
        *FEEL.write().unwrap() = Some((f, speed));
    }
    new
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Skin {
    pub kind: Surface,
    pub rgb: [f32; 3],
    /// How much of the colour there is.
    pub strength: f32,
    /// Text on it has to be white.
    pub dark: bool,
}

pub fn brightness([r, g, b]: [f32; 3]) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

impl Skin {
    pub fn new(kind: Surface, p: &Paint, dark: bool) -> Self {
        // Opaque is a tint of full strength.
        let (kind, full) = if kind == Surface::Opaque {
            (Surface::Tinted, true)
        } else {
            (kind, false)
        };
        let flat = matches!(kind, Surface::Tinted | Surface::Acrylic);
        let rgb = if p.own {
            p.rgb.map(|c| c as f32 / 255.0)
        } else if dark {
            [0.125; 3]
        } else {
            [0.953; 3]
        };
        Self {
            kind,
            rgb,
            strength: if full {
                1.0
            } else if kind == Surface::Acrylic {
                p.acrylic
            } else {
                p.tinted
            },
            dark: if flat && p.own { brightness(rgb) < 0.55 } else { dark },
        }
    }
    pub fn dock(c: &Config, dark: bool) -> Self {
        Self::new(c.dock.surface, &c.dock.paint, dark)
    }
    pub fn bar(c: &Config, dark: bool) -> Self {
        // What it is made of goes with the text that was chosen.
        let dark = match c.bar.text {
            TextColor::Auto => return Self::new(c.bar.surface, &c.bar.paint, dark),
            TextColor::Light => true,
            TextColor::Dark => false,
        };
        Self {
            dark,
            ..Self::new(c.bar.surface, &c.bar.paint, dark)
        }
    }
    /// Nothing but what is behind it.
    pub const CLEAR: Self = Self {
        kind: Surface::Liquid,
        rgb: [0.0; 3],
        strength: 0.0,
        dark: true,
    };
    pub fn clear() -> Material {
        Material {
            refraction: 0.0,
            depth: 1.0,
            dispersion: 0.0,
            frost: 0.0,
            splay: 0.0,
            specular: 0.0,
            rim: 0.0,
            rim_shade: 0.0,
            hairline: 0.0,
            edge: 0.0,
            shadow: Shadow {
                offset_y: 0.0,
                blur: 0.0,
                opacity: 0.0,
            },
            light_tone: Tone::NONE,
            dark_tone: Tone::NONE,
            adaptive: false,
            tint: None,
            // Far too little to be seen, but a pane that does nothing at all is not drawn.
            dim: 0.0005,
        }
    }
    /// Everything that pops up is made of just what the dock is.
    pub fn menus(c: &Config, dark: bool) -> Self {
        Self::dock(c, dark)
    }
    /// It shows what is behind it, so it needs pictures of that.
    pub fn sees(&self) -> bool {
        matches!(self.kind, Surface::Liquid | Surface::Acrylic)
    }
    pub fn material(&self, g: &GlassCfg) -> Material {
        if self.kind != Surface::Acrylic {
            return g.material();
        }
        // Only blurs; the colour, the grain and the outline come from the plate over it.
        Material {
            refraction: 0.0,
            depth: 1.0,
            dispersion: 0.0,
            frost: 30.0,
            splay: 0.0,
            specular: 0.0,
            rim: 0.0,
            rim_shade: 0.0,
            hairline: 0.0,
            edge: 0.0,
            shadow: Shadow {
                offset_y: 4.0,
                blur: 14.0,
                opacity: 0.2,
            },
            light_tone: Tone::NONE,
            dark_tone: Tone::NONE,
            adaptive: false,
            tint: None,
            dim: 0.0,
        }
    }
    /// The same for glass that carries text. It lays less of a light film over everything: with `worker::readable`
    /// behind it already, that would only turn whatever is dark into gray.
    pub fn panel(&self, g: &GlassCfg) -> Material {
        let mut m = self.material(g);
        for t in [&mut m.light_tone, &mut m.dark_tone] {
            t.lift *= 0.35;
        }
        m
    }
    pub fn transparency(&self, g: &GlassCfg) -> f32 {
        if self.kind == Surface::Acrylic {
            0.5
        } else {
            g.transparency
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn highlights_follow_what_is_behind_the_bar() {
        // As they were chosen on a usual one, less on a dark one and more on a bright one.
        assert_eq!(needed(USUAL), 1.0);
        let v: Vec<f32> = (0..=10).map(|i| needed(i * 100)).collect();
        assert!(v.windows(2).all(|w| w[0] <= w[1]), "{v:?}");
        assert!(v[0] < 0.8 && v[10] > 1.2 && v[0] >= 0.7 && v[10] <= 1.3, "{v:?}");
    }
    #[test]
    fn the_bar_goes_with_the_text_that_was_chosen() {
        let mut c = Config::default();
        c.bar.surface = Surface::Opaque;
        for theme in [false, true] {
            c.bar.text = TextColor::Auto;
            assert_eq!(Skin::bar(&c, theme).dark, theme);
            for (text, dark) in [(TextColor::Light, true), (TextColor::Dark, false)] {
                c.bar.text = text;
                let s = Skin::bar(&c, theme);
                assert!(s.dark == dark && (brightness(s.rgb) < 0.5) == dark);
            }
        }
    }
    #[test]
    fn text_follows_an_own_colour_but_not_through_glass() {
        let p = Paint {
            own: true,
            rgb: [250, 240, 200],
            tinted: 0.1,
            ..Default::default()
        };
        assert!(
            !Skin::new(Surface::Tinted, &p, true).dark
                && !Skin::new(Surface::Acrylic, &p, true).dark
                && Skin::new(Surface::Liquid, &p, true).dark
        );
        let o = Skin::new(Surface::Opaque, &p, true);
        assert!(o.strength == 1.0 && !o.dark && !o.sees());
        let mut c = Config::default();
        (c.dock.surface, c.dock.paint) = (Surface::Tinted, p);
        assert_eq!(
            (Skin::dock(&c, true).strength, Skin::menus(&c, true).strength),
            (0.1, 0.1)
        );
    }
}
