// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What is on the screen: its picture, the monitors, and the windows with a picture of each.
use super::pick::{Area, Shape, Target, both, in_front};
use crate::win::{self, hwnd};
use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Graphics::Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, Result, factory};

/// A picture in blue, green, red and alpha, and where on the desktop it is from.
#[derive(Clone)]
pub struct Picture {
    pub area: Area,
    pub px: Vec<u8>,
}
impl Picture {
    pub fn size(&self) -> (u32, u32) {
        ((self.area.2 - self.area.0) as u32, (self.area.3 - self.area.1) as u32)
    }
    /// This part of it as glass wants what is behind it: red first and alpha 0. Beyond its edges they go on.
    pub fn behind(&self, (l, t, r, b): Area) -> Vec<u8> {
        let (w, h) = (self.size().0 as i32, self.size().1 as i32);
        let mut px = Vec::with_capacity(((r - l) * (b - t) * 4).max(0) as usize);
        for y in t..b {
            let row = (y - self.area.1).clamp(0, h - 1) * w;
            for x in l..r {
                let i = ((row + (x - self.area.0).clamp(0, w - 1)) * 4) as usize;
                px.extend_from_slice(&[self.px[i + 2], self.px[i + 1], self.px[i], 0]);
            }
        }
        px
    }
    pub fn from_png(file: &[u8]) -> Option<Self> {
        let i = image::load_from_memory(file).ok()?.into_rgba8();
        let area = (0, 0, i.width() as i32, i.height() as i32);
        let mut px = i.into_raw();
        px.chunks_exact_mut(4).for_each(|c| c.swap(0, 2));
        Some(Self { area, px })
    }
    /// Only this part of it.
    pub fn part(&self, a: Area) -> Option<Self> {
        let a = both(a, self.area)?;
        let row = self.size().0 as usize * 4;
        let (from, to) = ((a.0 - self.area.0) as usize * 4, (a.2 - self.area.0) as usize * 4);
        let rows = (a.1 - self.area.1) as usize..(a.3 - self.area.1) as usize;
        let mut px = Vec::with_capacity((to - from) * rows.len());
        for y in rows {
            px.extend_from_slice(&self.px[y * row + from..y * row + to]);
        }
        Some(Self { area: a, px })
    }
}

/// The desktop as it is now, over all monitors. What is hidden from pictures, such as our preview, isn't in it.
pub fn picture(screens: &[Area]) -> Result<Picture> {
    if win::AWAY != 0 {
        return Ok(made_up(screens));
    }
    unsafe {
        let m = |i| GetSystemMetrics(i);
        let (x, y) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN));
        let (w, h) = (m(SM_CXVIRTUALSCREEN), m(SM_CYVIRTUALSCREEN));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bits: *mut c_void = std::ptr::null_mut();
        let made = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let done = made.and_then(|b| {
            let old = SelectObject(dc, b.into());
            let r = BitBlt(dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY);
            let _ = GdiFlush();
            let px = r.map(|_| std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec());
            SelectObject(dc, old);
            let _ = DeleteObject(b.into());
            px
        });
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        let mut px = done?;
        px.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        Ok(Picture {
            area: (x, y, x + w, y + h),
            px,
        })
    }
}

/// The same always, for tests.
fn made_up(screens: &[Area]) -> Picture {
    let a = screens
        .iter()
        .copied()
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let area = a.unwrap_or((0, 0, 1, 1));
    let mut px = win::checks(area.0, area.1, area.2 - area.0, area.3 - area.1);
    px.chunks_exact_mut(4).for_each(|c| {
        c.swap(0, 2);
        c[3] = 255;
    });
    Picture { area, px }
}

fn attribute<T: Default>(h: isize, a: DWMWINDOWATTRIBUTE) -> Option<T> {
    let mut v = T::default();
    unsafe { DwmGetWindowAttribute(hwnd(h), a, &mut v as *mut _ as _, size_of::<T>() as u32) }.ok()?;
    Some(v)
}
/// What can be seen of a window, without the invisible edges it is resized with.
fn frame(h: isize) -> Option<Area> {
    let r: RECT = attribute(h, DWMWA_EXTENDED_FRAME_BOUNDS)?;
    (r.left < r.right && r.top < r.bottom).then_some((r.left, r.top, r.right, r.bottom))
}

/// Every window that can be seen, from the front to the back; the desktop is the last one, once for each monitor.
/// What can be seen of those clicks go through is told by `drawn`, which takes longer. `not` are left out.
pub fn windows(screens: &[Area], not: &[isize]) -> Vec<Target> {
    unsafe extern "system" fn each(h: HWND, all: LPARAM) -> BOOL {
        unsafe { (*(all.0 as *mut Vec<isize>)).push(h.0 as isize) };
        true.into()
    }
    let mut all: Vec<isize> = vec![];
    // Those of this PC are of no use to a test.
    if win::AWAY == 0 {
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)) };
    }
    let mut found = vec![];
    for h in all {
        let style = unsafe { GetWindowLongW(hwnd(h), GWL_EXSTYLE) } as u32;
        let class = win::class(hwnd(h));
        let seen = unsafe { IsWindowVisible(hwnd(h)).as_bool() && !IsIconic(hwnd(h)).as_bool() };
        // Some only exist on another desktop.
        let through = style & WS_EX_TRANSPARENT.0 != 0;
        if !seen || not.contains(&h) || attribute::<u32>(h, DWMWA_CLOAKED).unwrap_or(0) != 0 {
            continue;
        }
        if class == "Progman" || class == "WorkerW" {
            continue;
        }
        let Some(area) = frame(h).filter(|a| screens.iter().any(|s| both(*a, *s).is_some())) else {
            continue;
        };
        let small = area.2 - area.0 < 24 || area.3 - area.1 < 24;
        if through && small {
            continue;
        }
        let shape = if through { Shape::Unknown } else { Shape::Whole };
        let round = if screens.contains(&area) { 0 } else { corners(h) };
        found.push(Target {
            window: h,
            area,
            round,
            shape,
        });
    }
    found.extend(screens.iter().map(|s| Target {
        window: 0,
        area: *s,
        round: 0,
        shape: Shape::Whole,
    }));
    found
}
/// Our menu bars are chosen as the whole strip they are, with what is behind them, though little is drawn in it. Without
/// a place a window of ours isn't to be chosen at all.
pub fn bars(found: &mut Vec<Target>, ours: &[(isize, Option<Area>)]) {
    found.retain_mut(|t| match ours.iter().find(|o| o.0 == t.window) {
        Some((_, None)) => false,
        Some((_, Some(a))) => {
            let all = ((a.2 - a.0).max(0) * (a.3 - a.1).max(0)) as usize;
            (t.area, t.round, t.shape) = (*a, 0, Shape::Drawn(Arc::new(vec![255; all])));
            true
        }
        None => true,
    });
}
/// Windows doesn't tell how round a window is, only whether it may be; these are its measures.
fn corners(h: isize) -> i32 {
    let z = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd(h)) } as f32 / 96.0;
    let style = unsafe { GetWindowLongW(hwnd(h), GWL_STYLE) } as u32;
    let kind = attribute::<u32>(h, DWMWA_WINDOW_CORNER_PREFERENCE).unwrap_or(0);
    let r = match kind {
        1 => 0.0,
        2 => 8.0,
        3 => 4.0,
        _ if unsafe { IsZoomed(hwnd(h)) }.as_bool() => 0.0,
        _ if style & (WS_CAPTION.0 | WS_THICKFRAME.0) != 0 => 8.0,
        _ => 0.0,
    };
    (r * z).round() as i32
}

/// What can be seen of a window that is mostly nothing, such as the strip a dock lies in. Its shadow doesn't count.
pub fn drawn(r: &Reader, t: &Target) -> Option<Target> {
    let p = r.alone(t.window).ok()?;
    let (w, h) = (p.size().0 as i32, p.size().1 as i32);
    let solid = |x: i32, y: i32| p.px[((y * w + x) * 4 + 3) as usize] >= SOLID;
    let rows = (0..h).filter(|y| (0..w).any(|x| solid(x, *y)));
    let (top, bottom) = rows.fold((h, 0), |a, y| (a.0.min(y), a.1.max(y + 1)));
    let columns = (0..w).filter(|x| (top..bottom).any(|y| solid(*x, y)));
    let (left, right) = columns.fold((w, 0), |a, x| (a.0.min(x), a.1.max(x + 1)));
    if right - left < 8 || bottom - top < 8 {
        return None;
    }
    let from = |x: i32, y: i32| (t.area.0 + x, t.area.1 + y);
    let ((l, u), (r, b)) = (from(left, top), from(right, bottom));
    let round = roundness((left..right).find(|x| solid(*x, top)).map_or(0, |x| x - left));
    let alpha = (top..bottom).flat_map(|y| (left..right).map(move |x| (x, y)));
    let alpha = alpha.map(|(x, y)| {
        let a = p.px[((y * w + x) * 4 + 3) as usize] as u32;
        (a.saturating_sub(HAZE) * 255 / (255 - HAZE)) as u8
    });
    Some(Target {
        area: (l, u, r, b),
        round: round.min((bottom - top) / 2),
        shape: Shape::Drawn(Arc::new(alpha.collect())),
        ..*t
    })
}
/// How round a corner is whose first row of pixels begins this far in: the middle of that row has already gone a good
/// part of the way down the circle.
fn roundness(first: i32) -> i32 {
    let first = first as f32;
    if first < 1.0 {
        0
    } else {
        (first + first.sqrt() + 0.5).round() as i32
    }
}
/// From here on a pixel belongs to the window; up to there it is only its shadow.
const SOLID: u8 = 160;
const HAZE: u32 = 90;

/// A window as it looked in the picture. What lies in front of it isn't in there: then it is asked of Windows, which
/// knows all of it.
pub fn window(all: &Picture, t: &Target, targets: &[Target]) -> Option<Picture> {
    let part = both(t.area, all.area)?;
    if let Shape::Drawn(alpha) = &t.shape {
        let mut p = all.part(t.area).filter(|p| p.area == t.area)?;
        p.px.iter_mut()
            .skip(3)
            .step_by(4)
            .zip(alpha.iter())
            .for_each(|(a, b)| *a = *b);
        return Some(p);
    }
    let whole = part == t.area && in_front(targets, t).next().is_none();
    let mut p = if whole || t.window == 0 {
        all.part(part)?
    } else {
        match Reader::new().and_then(|r| r.alone(t.window)) {
            // How see-through it is on the screen is not for the picture; its corners come later.
            Ok(mut p) => {
                p.px.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
                p
            }
            // Some don't let it. Then it is as it was on the screen.
            Err(_) => all.part(part)?,
        }
    };
    round(&mut p, t.round);
    Some(p)
}

/// Makes the corners see-through.
fn round(p: &mut Picture, r: i32) {
    let (w, h) = (p.size().0 as i32, p.size().1 as i32);
    let r = r.min(w / 2).min(h / 2);
    for y in 0..r {
        for x in 0..r {
            let mut inside = 0;
            for i in 0..16 {
                let (a, b) = ((i % 4) as f32 * 0.25 + 0.125, (i / 4) as f32 * 0.25 + 0.125);
                let (dx, dy) = (r as f32 - x as f32 - a, r as f32 - y as f32 - b);
                inside += (dx * dx + dy * dy <= (r * r) as f32) as u32;
            }
            for (x, y) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
                let a = &mut p.px[((y * w + x) * 4 + 3) as usize];
                *a = (*a as u32 * inside / 16) as u8;
            }
        }
    }
}

/// Reads single windows. Getting ready takes most of the time, so one can be used for several.
pub struct Reader {
    d3d: ID3D11Device,
    ctx: ID3D11DeviceContext,
    rt: IDirect3DDevice,
}
impl Reader {
    pub fn new() -> Result<Self> {
        let (mut d3d, mut ctx) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                Some(&mut ctx),
            )?;
            let (Some(d3d), Some(ctx)) = (d3d, ctx) else {
                return Err(E_FAIL.into());
            };
            let rt = CreateDirect3D11DeviceFromDXGIDevice(&d3d.cast::<IDXGIDevice>()?)?.cast()?;
            Ok(Self { d3d, ctx, rt })
        }
    }
    /// All of one window, also what is hidden behind others, and how solid every pixel is.
    pub fn alone(&self, window: isize) -> Result<Picture> {
        unsafe {
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(hwnd(window))?;
            let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&self.rt, format, 1, item.Size()?)?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            // Without this Windows draws a yellow frame around it.
            let _ = session.SetIsBorderRequired(false);
            session.StartCapture()?;
            let since = Instant::now();
            let got: Result<_> = loop {
                if let Ok(f) = pool.TryGetNextFrame() {
                    break Ok(f);
                }
                if since.elapsed() > Duration::from_millis(700) {
                    break Err(E_FAIL.into());
                }
                std::thread::sleep(Duration::from_millis(4));
            };
            let read = got.and_then(|f| self.read(&f));
            let _ = session.Close();
            let _ = pool.Close();
            read
        }
    }
    unsafe fn read(&self, f: &Direct3D11CaptureFrame) -> Result<Picture> {
        unsafe {
            let tex: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            let size = f.ContentSize()?;
            let (w, h) = ((size.Width as u32).min(d.Width), (size.Height as u32).min(d.Height));
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.MiscFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut to = None;
            self.d3d.CreateTexture2D(&d, None, Some(&mut to))?;
            let to = to.ok_or(windows::core::Error::from(E_FAIL))?;
            self.ctx.CopyResource(&to, &tex);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&to, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                let row = (map.pData as *const u8).add(y * map.RowPitch as usize);
                px.extend_from_slice(std::slice::from_raw_parts(row, w as usize * 4));
            }
            self.ctx.Unmap(&to, 0);
            let _ = f.Close();
            Ok(Picture {
                area: (0, 0, w as i32, h as i32),
                px,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn made(area: Area) -> Picture {
        let (w, h) = (area.2 - area.0, area.3 - area.1);
        let px = (0..w * h)
            .flat_map(|i| [(i % w) as u8, (i / w) as u8, 7, 255])
            .collect();
        Picture { area, px }
    }
    #[test]
    fn a_part_is_the_right_one() {
        let p = made((-100, -50, 100, 50)).part((-10, -20, 5, 10)).unwrap();
        assert_eq!((p.size(), p.area), ((15, 30), (-10, -20, 5, 10)));
        assert_eq!(p.px[..4], [90, 30, 7, 255]);
        assert_eq!(p.px[p.px.len() - 4..], [104, 59, 7, 255]);
        assert!(made((0, 0, 10, 10)).part((10, 0, 20, 10)).is_none());
    }
    #[test]
    fn corners_are_see_through() {
        let all = made((0, 0, 100, 100));
        let t = Target {
            window: 1,
            area: (10, 10, 60, 50),
            round: 8,
            shape: Shape::Whole,
        };
        let p = window(&all, &t, std::slice::from_ref(&t)).unwrap();
        let alpha = |x: usize, y: usize| p.px[(y * 50 + x) * 4 + 3];
        assert_eq!([alpha(0, 0), alpha(49, 0), alpha(0, 39), alpha(49, 39)], [0; 4]);
        assert_eq!([alpha(8, 0), alpha(0, 8), alpha(25, 20)], [255; 3]);
    }
    #[test]
    fn roundness_is_told_by_the_first_row() {
        for r in [4, 8, 12, 16, 24, 32] {
            let (r, half) = (r as f32, r as f32 - 0.5);
            let first = (r - (r * r - half * half).sqrt()).round() as i32;
            assert!((roundness(first) - r as i32).abs() <= 1, "{r}: {}", roundness(first));
        }
        assert_eq!(roundness(0), 0);
    }
    #[test]
    fn a_picture_goes_on_beyond_its_edges() {
        let p = Picture {
            area: (10, 0, 12, 1),
            px: vec![1, 5, 9, 255, 2, 6, 8, 255],
        };
        let (left, right) = ([9, 5, 1, 0], [8, 6, 2, 0]);
        assert_eq!(
            p.behind((8, -1, 14, 0)),
            [left, left, left, right, right, right].concat()
        );
    }
    #[test]
    fn a_menu_bar_is_all_of_its_strip_and_never_the_shade_behind() {
        let (bar, shade, app) = ((0, 0, 40, 4), (0, 0, 40, 20), (0, 0, 40, 30));
        let of = |window, area| Target {
            window,
            area,
            round: 0,
            shape: Shape::Unknown,
        };
        let mut all = vec![of(1, bar), of(2, shade), of(3, app), of(4, bar)];
        // The other bar is out of sight.
        bars(&mut all, &[(1, Some(bar)), (2, None), (4, None)]);
        assert_eq!(all.iter().map(|t| t.window).collect::<Vec<_>>(), [1, 3]);
        let screen = Picture {
            area: app,
            px: vec![90; 40 * 30 * 4],
        };
        let p = window(&screen, &all[0], &all).unwrap();
        assert_eq!((p.area, p.px.len()), (bar, 40 * 4 * 4));
        assert!(
            p.px.chunks_exact(4).all(|c| c == [90, 90, 90, 255]),
            "what is behind it is missing"
        );
    }
    /// Looks at the real screen, but shows and keeps nothing.
    #[test]
    #[ignore]
    fn the_screen_can_be_read() {
        use windows::Win32::UI::HiDpi::*;
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }.unwrap();
        let t = Instant::now();
        let p = picture(&[]).unwrap();
        println!("{:?} in {:?}", p.area, t.elapsed());
        let (w, h) = p.size();
        assert_eq!(p.px.len(), (w * h * 4) as usize);
        assert!(p.px.chunks_exact(4).any(|c| c[..3] != p.px[..3]), "all one color");
        let t = Instant::now();
        let all = windows(&[p.area], &[]);
        println!("{} windows in {:?}", all.len(), t.elapsed());
        let first = all
            .iter()
            .find(|t| t.shape == Shape::Whole && t.round > 0)
            .expect("a window");
        let t = Instant::now();
        let reader = Reader::new().unwrap();
        let one = reader.alone(first.window).unwrap();
        println!("one window alone in {:?}", t.elapsed());
        let (a, (w, h)) = (first.area, one.size());
        let off = ((a.2 - a.0 - w as i32).abs(), (a.3 - a.1 - h as i32).abs());
        assert!(off.0 <= 2 && off.1 <= 2, "{a:?} gives {w} x {h}");
        for u in all.iter().filter(|t| t.shape == Shape::Unknown) {
            let t = Instant::now();
            let d = drawn(&reader, u);
            println!(
                "{:?}: {:?} in {:?}",
                u.area,
                d.as_ref().map(|d| (d.area, d.round)),
                t.elapsed()
            );
            if let (Some(d), Some(o)) = (d, std::env::var_os("DOCK")) {
                std::fs::write(o, crate::shot::keep::png(&window(&p, &d, &all).unwrap()).unwrap()).unwrap();
            }
        }
    }
}
