// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Which emoji there are and what they look like: the ones of Windows' own emoji font, whatever version that is.
use egui::ColorImage;
use emojis::{Emoji, Group, SkinTone};
use std::sync::OnceLock;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::core::{Result, w};

/// The parts of the list, in order, and the emoji whose outline stands for each.
pub const GROUPS: [(Group, &str); 9] = [
    (Group::SmileysAndEmotion, "\u{1F600}"),
    (Group::PeopleAndBody, "\u{1F44B}"),
    (Group::AnimalsAndNature, "\u{1F436}"),
    (Group::FoodAndDrink, "\u{1F34E}"),
    (Group::Activities, "\u{26BD}"),
    (Group::TravelAndPlaces, "\u{1F697}"),
    (Group::Objects, "\u{1F4A1}"),
    (Group::Symbols, "\u{2764}"),
    (Group::Flags, "\u{1F6A9}"),
];

const FONT: windows::core::PCWSTR = w!("Segoe UI Emoji");

/// Draws emoji, one at a time.
pub struct Pen {
    paper: ID2D1DCRenderTarget,
    ink: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    font: Option<IDWriteFont>,
}
impl Pen {
    pub fn new() -> Result<Self> {
        unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let draw: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let paper = draw.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            paper.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let white = D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            };
            let ink = paper.CreateSolidColorBrush(&white, None)?;
            let font = Self::font(&write);
            Ok(Self {
                paper,
                ink,
                write,
                font,
            })
        }
    }
    unsafe fn font(write: &IDWriteFactory) -> Option<IDWriteFont> {
        unsafe {
            let mut all = None;
            write.GetSystemFontCollection(&mut all, false).ok()?;
            let all = all?;
            let (mut at, mut there) = (0, Default::default());
            all.FindFamilyName(FONT, &mut at, &mut there).ok()?;
            there.as_bool().then_some(())?;
            all.GetFontFamily(at).ok()?.GetFont(0).ok()
        }
    }
    fn knows(&self, c: char) -> bool {
        // Without the font Windows takes another one, and nobody knows what that has.
        let has = |f: &IDWriteFont| unsafe { f.HasCharacter(c as u32) };
        self.font.as_ref().is_none_or(|f| has(f).is_ok_and(|b| b.as_bool()))
    }
    /// One emoji as large as a square of so many pixels allows.
    /// Without color it is a white outline.
    pub fn draw(&self, what: &str, side: usize, color: bool) -> Result<ColorImage> {
        let n = side as i32;
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: n,
                    biHeight: -n,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let picture = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
            let done = picture.and_then(|picture| {
                let old = SelectObject(dc, picture.into());
                let done = self.onto(dc, what, side, color);
                let _ = GdiFlush();
                let done = done.map(|_| {
                    let px = std::slice::from_raw_parts(bits as *const u8, side * side * 4);
                    let px = px
                        .chunks_exact(4)
                        .map(|p| egui::Color32::from_rgba_premultiplied(p[2], p[1], p[0], p[3]));
                    ColorImage::new([side; 2], px.collect())
                });
                SelectObject(dc, old);
                let _ = DeleteObject(picture.into());
                done
            });
            let _ = DeleteDC(dc);
            done
        }
    }
    unsafe fn onto(&self, dc: HDC, what: &str, side: usize, color: bool) -> Result<()> {
        let (n, all) = (side as i32, side as f32);
        unsafe {
            // The font draws a little beyond its size.
            let format = self.write.CreateTextFormat(
                FONT,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                all * 0.72,
                w!("en-us"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let whole = windows::Win32::Foundation::RECT {
                right: n,
                bottom: n,
                ..Default::default()
            };
            self.paper.BindDC(dc, &whole)?;
            self.paper.BeginDraw();
            self.paper.Clear(Some(&D2D1_COLOR_F::default()));
            let text: Vec<u16> = what.encode_utf16().collect();
            let room = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: all,
                bottom: all,
            };
            self.paper.DrawText(
                &text,
                &format,
                &room,
                &self.ink,
                if color {
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
                } else {
                    D2D1_DRAW_TEXT_OPTIONS_NONE
                },
                DWRITE_MEASURING_MODE_NATURAL,
            );
            self.paper.EndDraw(None, None)
        }
    }
}

/// Every emoji that Windows can show, by group.
pub fn all() -> &'static [&'static Emoji] {
    static ALL: OnceLock<Vec<&'static Emoji>> = OnceLock::new();
    ALL.get_or_init(|| {
        let pen = Pen::new().ok();
        let knows = |c| pen.as_ref().is_none_or(|p| p.knows(c));
        // Those made of several signs can't be looked up, but come with the others of their year.
        let newest = newest(knows);
        let mut v: Vec<_> = emojis::iter()
            .filter(|e| {
                let v = e.emoji_version();
                // Windows has no pictures for the flags of countries, just their two letters.
                let country =
                    |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c) || ('\u{E0020}'..='\u{E007F}').contains(&c);
                (v.major(), v.minor()) <= newest && !e.as_str().contains(country)
            })
            .collect();
        v.sort_by_key(|e| GROUPS.iter().position(|g| g.0 == e.group()));
        v
    })
}
/// The last year of which everything is there.
fn newest(knows: impl Fn(char) -> bool) -> (u32, u32) {
    let mut years: Vec<((u32, u32), bool)> = vec![];
    for e in emojis::iter() {
        let mut c = e.as_str().chars().filter(|c| *c != '\u{FE0F}');
        if let (Some(one), None) = (c.next(), c.next()) {
            let v = e.emoji_version();
            years.push(((v.major(), v.minor()), knows(one)));
        }
    }
    years.sort();
    let gap = years.iter().find(|y| !y.1).map(|y| y.0);
    let before = |y: &&((u32, u32), bool)| gap.is_none_or(|g| y.0 < g);
    years.iter().rev().find(before).map_or((0, 0), |y| y.0)
}
/// With the chosen color of skin, where it has any.
pub fn toned(e: &'static Emoji, tone: u8) -> &'static str {
    const TONES: [SkinTone; 5] = [
        SkinTone::Light,
        SkinTone::MediumLight,
        SkinTone::Medium,
        SkinTone::MediumDark,
        SkinTone::Dark,
    ];
    let to = (tone as usize).checked_sub(1).and_then(|t| TONES.get(t));
    to.and_then(|t| e.with_skin_tone(*t)).unwrap_or(e).as_str()
}
/// What fits, the best first: every word that was typed begins one of its names' words.
pub fn find(typed: &str) -> Vec<&'static Emoji> {
    let low = typed.to_lowercase();
    let words: Vec<&str> = low.split_whitespace().collect();
    let part = |c: char| !c.is_alphanumeric();
    let mut v: Vec<(usize, &'static Emoji)> = all()
        .iter()
        .filter_map(|e| {
            let name = e.name().to_lowercase();
            let codes: Vec<&str> = e.shortcodes().collect();
            let has = |w: &str| {
                name.split(part)
                    .chain(codes.iter().flat_map(|c| c.split(part)))
                    .any(|n| n.starts_with(w))
            };
            if !words.iter().all(|w| has(w)) {
                return None;
            }
            // Its very name, then the beginning of one, then any word.
            let of = codes.iter().copied().chain([name.as_str()]);
            let first = of.map(|n| if n == low { 0 } else { 2 - n.starts_with(&low) as usize });
            Some((first.min().unwrap_or(2), *e))
        })
        .collect();
    v.sort_by_key(|e| e.0);
    v.into_iter().map(|e| e.1).collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_draws_them_in_color() {
        let pen = Pen::new().unwrap();
        for what in ["\u{1F600}", "\u{1F44D}\u{1F3FD}", "\u{1F468}\u{200D}\u{1F4BB}"] {
            let i = pen.draw(what, 48, true).unwrap();
            let there = i.pixels().iter().filter(|p| p.a() > 200).count();
            let gray = |p: &&egui::Color32| p.r().abs_diff(p.b()) < 12;
            let colored = i.pixels().iter().filter(|p| p.a() > 200 && !gray(p)).count();
            assert!(there > 500 && colored > there / 4, "{what}: {there}, {colored}");
            // Nothing is cut off.
            let edge = (0..48).flat_map(|k| [k, k * 48, k * 48 + 47, 47 * 48 + k]);
            assert!(edge.into_iter().all(|k| i.pixels()[k].a() < 60), "{what} is cut off");
        }
    }
    #[test]
    fn they_are_found_by_their_names() {
        let first = |t| find(t).first().map(|e| e.as_str());
        assert_eq!(first("pizza"), Some("\u{1F355}"));
        assert_eq!(first("thumbs up"), Some("\u{1F44D}"));
        assert!(find("heart").len() > 10 && find("qqzz").is_empty());
        assert!(all().len() > 1200, "{}", all().len());
        assert!(all().is_sorted_by_key(|e| GROUPS.iter().position(|g| g.0 == e.group())));
    }
    #[test]
    fn older_fonts_hide_newer_ones() {
        assert_eq!(newest(|_| false), (0, 0));
        // This one came with version 13.
        let v = newest(|c| c != '\u{1F972}');
        assert!(((12, 0)..(13, 0)).contains(&v), "{v:?}");
        assert!(newest(|_| true) >= (15, 0));
    }
    #[test]
    fn the_skin_has_the_chosen_color() {
        let up = emojis::get("\u{1F44D}").unwrap();
        assert_eq!(toned(up, 0), "\u{1F44D}");
        assert_eq!(toned(up, 5), "\u{1F44D}\u{1F3FF}");
        assert_eq!(toned(emojis::get("\u{1F355}").unwrap(), 5), "\u{1F355}");
    }
}
