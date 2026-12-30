// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What becomes of a picture: the shadow of a window, the clipboard and the file.
use super::screen::Picture;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::{FOLDERID_Screenshots, KF_FLAG_CREATE, SHGetKnownFolderPath};
use windows::core::{Result, w};

/// Puts a window on nothing with a soft shadow under it, as the Mac does. `z` is how large things are on its monitor.
pub fn shadow(p: &Picture, z: f32) -> Picture {
    const SPREAD: f32 = 18.0;
    const DOWN: f32 = 16.0;
    const DARK: f32 = 0.5;
    let (w, h) = (p.size().0 as usize, p.size().1 as usize);
    let (spread, down) = (SPREAD * z, (DOWN * z).round() as usize);
    let edge = (spread * 2.6).ceil() as usize;
    let (top, bottom) = (edge - down.min(edge), edge + down);
    let (nw, nh) = (w + 2 * edge, h + top + bottom);
    // The shadow is the shape of the window, moved down and blurred.
    let mut dark = vec![0f32; nw * nh];
    for y in 0..h {
        let row = (y + top + down) * nw + edge;
        for x in 0..w {
            dark[row + x] = p.px[(y * w + x) * 4 + 3] as f32;
        }
    }
    // Three simple blurs are as good as a real one.
    let r = (((spread * spread * 4.0 + 1.0).sqrt() - 1.0) / 2.0).round() as usize;
    for _ in 0..3 {
        dark = blurred(&dark, nw, nh, r);
        dark = blurred(&dark, nh, nw, r);
    }
    let mut px = vec![0u8; nw * nh * 4];
    for (o, d) in px.chunks_exact_mut(4).zip(&dark) {
        o[3] = (d * DARK).round() as u8;
    }
    for y in 0..h {
        for x in 0..w {
            let s = &p.px[(y * w + x) * 4..][..4];
            let o = &mut px[((y + top) * nw + edge + x) * 4..][..4];
            // The window lies over its shadow.
            let (a, b) = (s[3] as f32 / 255.0, o[3] as f32 / 255.0);
            let all = a + b * (1.0 - a);
            if all > 0.0 {
                (0..3).for_each(|i| o[i] = (s[i] as f32 * a / all).round() as u8);
            }
            o[3] = (all * 255.0).round() as u8;
        }
    }
    Picture {
        area: (0, 0, nw as i32, nh as i32),
        px,
    }
}
/// Every value becomes the mean of those up to `r` beside it. Rows come out as columns, so twice does both ways.
fn blurred(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut out = vec![0f32; v.len()];
    let n = (2 * r + 1) as f64;
    for y in 0..h {
        let row = &v[y * w..][..w];
        let mut sum: f64 = row.iter().take(r).map(|v| *v as f64).sum();
        for x in 0..w {
            sum += row.get(x + r).copied().unwrap_or(0.0) as f64;
            if x > r {
                sum -= row[x - r - 1] as f64;
            }
            out[x * h + y] = (sum / n) as f32;
        }
    }
    out
}

pub fn png(p: &Picture) -> image::ImageResult<Vec<u8>> {
    let solid = p.px.chunks_exact(4).all(|c| c[3] == 255);
    let (w, h) = p.size();
    let mut out = vec![];
    let enc = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive);
    if solid {
        let px: Vec<u8> = p.px.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0]]).collect();
        enc.write_image(&px, w, h, ExtendedColorType::Rgb8)?;
    } else {
        let px: Vec<u8> = p.px.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect();
        enc.write_image(&px, w, h, ExtendedColorType::Rgba8)?;
    }
    Ok(out)
}

/// The oldest form of a picture, which every app understands. It has nothing see-through, so it is on white.
fn dib(p: &Picture) -> Vec<u8> {
    let (w, h) = (p.size().0 as usize, p.size().1 as usize);
    let row = (w * 3).next_multiple_of(4);
    let mut out = Vec::with_capacity(40 + row * h);
    out.extend(40u32.to_le_bytes());
    out.extend((w as i32).to_le_bytes());
    out.extend((h as i32).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(((row * h) as u32).to_le_bytes());
    out.extend([0; 16]);
    // From the bottom to the top.
    for y in (0..h).rev() {
        for c in p.px[y * w * 4..][..w * 4].chunks_exact(4) {
            let a = c[3] as u32;
            out.extend([0, 1, 2].map(|i| ((c[i] as u32 * a + 255 * (255 - a)) / 255) as u8));
        }
        out.resize(40 + row * (h - y), 0);
    }
    out
}

/// Puts it on the clipboard, once as it is and once for older apps.
pub fn copy(p: &Picture, png: &[u8]) -> Result<()> {
    if crate::win::AWAY != 0 {
        println!("would copy a picture of {:?}", p.size());
        return Ok(());
    }
    const DIB: u32 = 8;
    let dib = dib(p);
    unsafe {
        // Others may be looking at the clipboard just now.
        let mut tries = 0;
        while let Err(e) = OpenClipboard(None) {
            tries += 1;
            if tries > 50 {
                return Err(e);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let put = |kind: u32, data: &[u8]| -> Result<()> {
            let m: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
            let to = GlobalLock(m) as *mut u8;
            if to.is_null() {
                let _ = GlobalFree(Some(m));
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), to, data.len());
            let _ = GlobalUnlock(m);
            // From here on it belongs to Windows.
            SetClipboardData(kind, Some(HANDLE(m.0))).map(|_| ()).inspect_err(|_| {
                let _ = GlobalFree(Some(m));
            })
        };
        let done = EmptyClipboard()
            .and_then(|_| put(RegisterClipboardFormatW(w!("PNG")), png))
            .and_then(|_| put(DIB, &dib));
        let _ = CloseClipboard();
        done
    }
}

/// Where files go: the folder from the settings, or else Windows' own for screenshots.
pub fn folder(chosen: Option<&str>) -> Option<PathBuf> {
    if let Some(f) = chosen {
        return Some(f.into());
    }
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_CREATE, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}
/// Named after the moment, and never over one that is there.
pub fn save(png: &[u8], folder: &Path, now: chrono::DateTime<chrono::Local>) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let name = now.format("Screenshot %Y-%m-%d at %H.%M.%S").to_string();
    std::fs::create_dir_all(folder)?;
    for n in 1.. {
        let more = if n == 1 { String::new() } else { format!(" ({n})") };
        let path = folder.join(format!("{name}{more}.png"));
        match std::fs::File::create_new(&path) {
            Ok(mut f) => return f.write_all(png).map(|_| path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}
/// Puts another picture into a file of ours, after it was drawn on.
pub fn replace(png: &[u8], file: &Path) -> std::io::Result<()> {
    // Half a file would be worse than the old one.
    let new = file.with_extension("new");
    std::fs::write(&new, png)?;
    std::fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn made(w: i32, h: i32, alpha: u8) -> Picture {
        let px = (0..w * h).flat_map(|i| [i as u8, (i / 3) as u8, 9, alpha]).collect();
        Picture { area: (0, 0, w, h), px }
    }
    #[test]
    fn a_file_has_every_pixel() {
        for alpha in [255, 120] {
            let p = made(61, 37, alpha);
            let back = image::load_from_memory(&png(&p).unwrap()).unwrap().into_rgba8();
            assert_eq!(back.dimensions(), (61, 37));
            for (a, b) in back.pixels().zip(p.px.chunks_exact(4)) {
                assert_eq!(a.0, [b[2], b[1], b[0], b[3]]);
            }
        }
    }
    #[test]
    fn older_apps_get_it_the_right_way_up() {
        let p = made(5, 3, 255);
        let d = dib(&p);
        assert_eq!(d.len(), 40 + 16 * 3);
        assert_eq!(d[40..43], p.px[2 * 5 * 4..][..3], "the last row comes first");
        assert_eq!(d[40 + 32..][..3], p.px[..3]);
        assert_eq!(dib(&made(4, 4, 0))[40..43], [255; 3], "nothing is white");
    }
    #[test]
    fn a_shadow_leaves_the_window_as_it_is() {
        let p = made(200, 120, 255);
        for z in [1.0, 1.5, 2.0] {
            let s = shadow(&p, z);
            let (w, h) = (s.size().0 as usize, s.size().1 as usize);
            let edge = (w - 200) / 2;
            let top = (0..h).find(|y| s.px[(y * w + w / 2) * 4 + 3] == 255).unwrap();
            for y in 0..120 {
                assert_eq!(s.px[((y + top) * w + edge) * 4..][..800], p.px[y * 800..][..800]);
            }
            let alpha = |x: usize, y: usize| s.px[(y * w + x) * 4 + 3];
            assert!(
                alpha(0, 0) < 3 && alpha(w / 2, h - 1) < 4 && alpha(0, h / 2) < 4,
                "it ends inside the picture"
            );
            assert!(alpha(w / 2, top + 122) > alpha(w / 2, top - 3), "more of it is below");
        }
    }
    #[test]
    fn no_file_is_written_over() {
        let d = std::env::temp_dir().join(format!("maclarp-shot-test-{}", std::process::id()));
        let now = chrono::Local::now();
        let (a, b) = (save(b"one", &d, now).unwrap(), save(b"two", &d, now).unwrap());
        assert_ne!(a, b);
        assert_eq!(
            (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()),
            (b"one".to_vec(), b"two".to_vec())
        );
        std::fs::remove_dir_all(d).unwrap();
    }
}
