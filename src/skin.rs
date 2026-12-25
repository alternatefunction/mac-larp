//! What the dock, the menu bar and everything that pops up are made of.
use crate::config::{Config, GlassCfg, Paint, Surface};
use liquid_rust::{Material, Shadow, Tone};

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
        Self::new(c.bar.surface, &c.bar.paint, dark)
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
