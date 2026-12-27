// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What is behind the glass, as it happens. Windows hands over a window's new picture whenever it
//! changes (Windows.Graphics.Capture), so nothing is copied while nothing moves. The glass itself
//! is never in it, and stays visible in everyone's screenshots.
use crate::win;
use crate::worker::{Live, Place};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{Interface, Result, factory};

type Area = (i32, i32, i32, i32);
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub struct Device {
    pub d3d: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    rt: IDirect3DDevice,
}
impl Device {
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
            let d3d = d3d.unwrap();
            let rt = CreateDirect3D11DeviceFromDXGIDevice(&d3d.cast::<IDXGIDevice>()?)?.cast()?;
            Ok(Self {
                d3d,
                ctx: ctx.unwrap(),
                rt,
            })
        }
    }
    pub fn texture(&self, w: u32, h: u32, read: bool) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: if read { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
            BindFlags: 0,
            CPUAccessFlags: if read { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
            MiscFlags: 0,
        };
        let mut t = None;
        unsafe {
            self.d3d.CreateTexture2D(&desc, None, Some(&mut t))?;
        }
        Ok(t.unwrap())
    }
}

/// Whether the desktop's own pictures move along with a moving wallpaper. Where they don't the wallpaper has to be
/// copied, which costs Windows far more and makes it stutter, so that takes more than one look.
struct Along {
    ok: bool,
    /// What the wallpaper looked like, and which one followed it with how many pictures so far.
    last: Option<(Vec<u8>, Instant, u32)>,
    at: Instant,
    looks: u32,
    bad: u32,
    /// Since when, counted in its pictures, it is given another chance.
    from: Option<(Instant, u32)>,
}
impl Along {
    fn new() -> Self {
        Self {
            ok: true,
            last: None,
            at: Instant::now(),
            looks: 0,
            bad: 0,
            from: None,
        }
    }
    /// Often at first, then rarely.
    fn due(&self) -> bool {
        let often = self.looks < 5 || self.bad > 0;
        self.ok && self.at.elapsed() > Duration::from_millis(if often { 700 } else { 15_000 })
    }
    /// `since` tells one that follows from the next: a window that covers the wallpaper for a while ends it, and
    /// the new one counts from the start again.
    fn look(&mut self, now: Option<Vec<u8>>, since: Instant, frames: u32) {
        (self.at, self.looks) = (Instant::now(), self.looks + 1);
        let Some(now) = now else {
            (self.last, self.bad) = (None, 0);
            return;
        };
        if let Some((px, s, f)) = &self.last {
            if *s != since || *f != frames || px.len() != now.len() {
                self.bad = 0;
            } else if *px != now {
                self.bad += 1;
            }
        }
        self.last = Some((now, since, frames));
        if self.bad >= 2 {
            (self.ok, self.from) = (false, None);
        }
    }
    /// While it is copied: pictures that keep coming mean that it does move along.
    fn again(&mut self, since: Instant, frames: u32) {
        match self.from {
            Some((s, f)) if s == since => {
                if frames.saturating_sub(f) >= 30 {
                    *self = Self::new();
                }
            }
            _ => self.from = Some((since, frames)),
        }
    }
}

/// One window being followed.
pub struct Follow {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    ready: Arc<AtomicBool>,
    size: SizeInt32,
    /// Its latest picture, on the graphics card, and the size of that.
    pub picture: Option<(ID3D11Texture2D, u32, u32)>,
    /// That is Windows' own as long as this is kept; copying whole windows all the time would cost far more.
    held: Option<Direct3D11CaptureFrame>,
    reader: Option<(ID3D11Texture2D, u32, u32)>,
    /// Which part of the picture is in `reader`, unless there is a newer picture.
    read: Option<Area>,
    since: Instant,
    frames: u32,
    /// When Windows made the newest picture, in 100 ns; and when it was here.
    #[cfg(test)]
    made: (i64, i64),
}
impl Follow {
    /// Without anybody to tell about new pictures; for whoever looks by themselves.
    pub fn quietly(dev: &Device, window: isize) -> Result<Self> {
        Self::new(dev, window, sync_channel(1).0, Duration::from_millis(4))
    }
    /// All that a monitor shows.
    pub fn monitor(dev: &Device, monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Result<Self> {
        let item = unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(monitor)? };
        Self::of(dev, item, sync_channel(1).0, Duration::from_millis(4))
    }
    fn new(dev: &Device, window: isize, bell: SyncSender<()>, gap: Duration) -> Result<Self> {
        let item = unsafe {
            factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(win::hwnd(window))?
        };
        Self::of(dev, item, bell, gap)
    }
    fn of(dev: &Device, item: GraphicsCaptureItem, bell: SyncSender<()>, gap: Duration) -> Result<Self> {
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&dev.rt, FORMAT, 3, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        // Otherwise Windows sends 60 pictures a second, however many the monitor shows.
        let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan {
            Duration: gap.as_micros() as i64 * 10,
        });
        // Without this Windows draws a yellow frame around the window; then rather not at all.
        session.SetIsBorderRequired(false)?;
        let ready = Arc::new(AtomicBool::new(false));
        let r = ready.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            r.store(true, Ordering::Release);
            let _ = bell.try_send(());
            Ok(())
        }))?;
        session.StartCapture()?;
        Ok(Self {
            pool,
            session,
            ready,
            size,
            picture: None,
            held: None,
            reader: None,
            read: None,
            since: Instant::now(),
            frames: 0,
            #[cfg(test)]
            made: (0, 0),
        })
    }
    /// There is at least this between two pictures.
    fn pace(&self, gap: Duration) {
        let _ = self.session.SetMinUpdateInterval(windows::Foundation::TimeSpan {
            Duration: gap.as_micros() as i64 * 10,
        });
    }
    /// How large the window was in the newest picture.
    pub fn size(&self) -> (i32, i32) {
        (self.size.Width, self.size.Height)
    }
    /// Takes the newest picture, if there is one.
    pub fn pull(&mut self, dev: &Device) -> Result<bool> {
        if !self.ready.swap(false, Ordering::Acquire) {
            return Ok(false);
        }
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            newest = Some(f);
        }
        let Some(f) = newest else { return Ok(false) };
        let (tex, mut d) = (
            unsafe {
                f.Surface()?
                    .cast::<IDirect3DDxgiInterfaceAccess>()?
                    .GetInterface::<ID3D11Texture2D>()?
            },
            D3D11_TEXTURE2D_DESC::default(),
        );
        unsafe {
            tex.GetDesc(&mut d);
        }
        self.read = None;
        #[cfg(test)]
        {
            self.made = (f.SystemRelativeTime()?.Duration, ticks());
        }
        let size = f.ContentSize()?;
        if size != self.size && size.Width > 0 && size.Height > 0 {
            // All of Windows' pictures go when they change their size, so this one has to be copied.
            let own = dev.texture(d.Width, d.Height, false)?;
            unsafe {
                dev.ctx.CopyResource(&own, &tex);
            }
            self.picture = Some((own, d.Width, d.Height));
            self.give_back();
            let _ = f.Close();
            self.size = size;
            self.pool.Recreate(&dev.rt, FORMAT, 3, size)?;
        } else {
            self.picture = Some((tex, d.Width, d.Height));
            self.give_back();
            self.held = Some(f);
        }
        self.frames += 1;
        Ok(true)
    }
    fn give_back(&mut self) {
        if let Some(f) = self.held.take() {
            let _ = f.Close();
        }
    }
    /// What `area` shows of the picture while the window is at `frame`: left, top, right and bottom on the screen.
    fn part(&self, area: Area, (left, top, right, bottom): Area) -> Option<Area> {
        let (_, w, h) = self.picture.as_ref()?;
        let (l, t) = (left.max(area.0), top.max(area.1));
        let (r, b) = (
            right.min(area.0 + area.2).min(left + *w as i32),
            bottom.min(area.1 + area.3).min(top + *h as i32),
        );
        (l < r && t < b).then_some((l, t, r, b))
    }
    /// Has the graphics card hand over that part. It takes a moment; ask for all windows first, then `draw`.
    fn fetch(&mut self, dev: &Device, area: Area, frame: Area) -> Result<()> {
        let Some((l, t, r, b)) = self.part(area, frame) else {
            return Ok(());
        };
        let ((left, top, ..), (n, rows)) = (frame, ((r - l) as u32, (b - t) as u32));
        let want = (l - left, t - top, r - left, b - top);
        if self.read == Some(want) {
            return Ok(());
        }
        if self.reader.as_ref().is_none_or(|s| (s.1, s.2) != (n, rows)) {
            self.reader = Some((dev.texture(n, rows, true)?, n, rows));
        }
        let to = &self.reader.as_ref().unwrap().0;
        let from = D3D11_BOX {
            left: (l - left) as u32,
            top: (t - top) as u32,
            front: 0,
            right: (r - left) as u32,
            bottom: (b - top) as u32,
            back: 1,
        };
        unsafe {
            dev.ctx
                .CopySubresourceRegion(to, 0, 0, 0, 0, &self.picture.as_ref().unwrap().0, 0, Some(&from));
        }
        self.read = Some(want);
        Ok(())
    }
    /// Lays the part that was fetched over `out`, a picture of `area`.
    fn draw(&self, dev: &Device, out: &mut [u8], area: Area, frame: Area) -> Result<()> {
        let (Some((l, t, r, b)), Some((to, ..)), true) = (self.part(area, frame), &self.reader, self.read.is_some())
        else {
            return Ok(());
        };
        let (n, rows) = ((r - l) as u32, (b - t) as u32);
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            dev.ctx.Map(to, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let px = std::slice::from_raw_parts(m.pData as *const u8, (m.RowPitch * (rows - 1) + n * 4) as usize);
            for j in 0..rows as usize {
                let at = (((t - area.1) as usize + j) * area.2 as usize + (l - area.0) as usize) * 4;
                lay(
                    &mut out[at..at + n as usize * 4],
                    &px[j * m.RowPitch as usize..][..n as usize * 4],
                );
            }
            dev.ctx.Unmap(to, 0);
        }
        Ok(())
    }
}
impl Drop for Follow {
    fn drop(&mut self) {
        self.picture = None;
        self.give_back();
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// One row of a window (blue first, see-through parts already dimmed) over one of ours (red first).
fn lay(out: &mut [u8], px: &[u8]) {
    for (o, p) in out.chunks_exact_mut(4).zip(px.chunks_exact(4)) {
        let rest = 255 - p[3] as u32;
        if rest == 0 {
            o[..3].copy_from_slice(&[p[2], p[1], p[0]]);
        } else {
            for (i, c) in [p[2], p[1], p[0]].into_iter().enumerate() {
                o[i] = (c as u32 + o[i] as u32 * rest / 255).min(255) as u8;
            }
        }
    }
}

fn covers(f: Area, a: Area) -> bool {
    f.0 <= a.0 && f.1 <= a.1 && f.2 >= a.0 + a.2 && f.3 >= a.1 + a.3
}

/// How long to wait between two pictures: as many as the monitor shows, fewer on battery, and never
/// so many that a slower PC would spend more than half of its time on them.
fn pace(refresh: f32, power: win::Power, cost: f32) -> Duration {
    let least = match power {
        win::Power::Mains => 0.0,
        win::Power::Battery => 1000.0 / 60.0,
        win::Power::Saver => 1000.0 / 30.0,
    };
    let ms = (1000.0 / refresh.clamp(24.0, 500.0))
        .max(least)
        .max(cost * 2.0)
        .min(100.0);
    // Pictures come in step with the monitor; waiting the full time would miss every other one.
    Duration::from_micros(((ms - (ms * 0.45).min(2.5)) * 1000.0) as u64)
}

/// Windows that aren't seen right now but may be back any moment, as with Win + D. A new one that follows takes Windows
/// a tenth of a second and more until its first picture; these have theirs at hand.
#[derive(Default)]
struct Rest(Vec<(isize, Instant)>);
impl Rest {
    /// Each one costs memory of the graphics card.
    const MOST: usize = 2;
    const LONG: Duration = Duration::from_secs(60);
    const GAP: Duration = Duration::from_millis(500);
    /// `have` are all that are followed. Returns those that rest from now on, and those that are needed again.
    fn look(&mut self, have: &[isize], needed: impl Fn(isize) -> bool, now: Instant) -> (Vec<isize>, Vec<isize>) {
        let (back, still) = self.0.drain(..).partition::<Vec<_>, _>(|r| needed(r.0));
        self.0 = still;
        let new: Vec<isize> = have.iter().copied().filter(|h| !needed(*h) && !self.has(*h)).collect();
        self.0.extend(new.iter().map(|h| (*h, now)));
        self.0
            .retain(|r| have.contains(&r.0) && now.saturating_duration_since(r.1) < Self::LONG);
        let much = self.0.len().saturating_sub(Self::MOST);
        self.0.drain(..much);
        (new, back.into_iter().map(|r| r.0).collect())
    }
    fn has(&self, h: isize) -> bool {
        self.0.iter().any(|r| r.0 == h)
    }
}
/// How often a glance is enough.
const GLANCE: Duration = Duration::from_millis(250);

/// Makes Windows' clock tick every millisecond while it is on.
struct Fine(bool);
impl Fine {
    fn set(&mut self, on: bool) {
        use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
        if self.0 != on {
            self.0 = on;
            unsafe {
                if on {
                    timeBeginPeriod(1);
                } else {
                    timeEndPeriod(1);
                }
            }
        }
    }
}
impl Drop for Fine {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// Wakes everybody who follows windows.
static BELLS: Mutex<Vec<SyncSender<()>>> = Mutex::new(vec![]);
/// A window was moved, which sends no new picture of it.
pub fn moved() {
    BELLS
        .lock()
        .unwrap()
        .retain(|b| !matches!(b.try_send(()), Err(TrySendError::Disconnected(_))));
}

/// Runs until `send` says there is nobody left. `busy` is set for every picture that is sent and
/// cleared by whoever has used it, so pictures never pile up. There is at least `least` between two.
pub fn run(
    live: Arc<Mutex<Live>>,
    busy: Arc<AtomicBool>,
    again: Arc<AtomicBool>,
    least: Duration,
    mut send: impl FnMut(Option<Vec<u8>>, Area) -> bool,
) {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let (bell, rings) = sync_channel(1);
    BELLS.lock().unwrap().push(bell.clone());
    let (mut dev, mut broken) = (None::<Device>, None::<Instant>);
    // None: this window can't be followed and is copied now and then instead.
    let mut follow: HashMap<isize, Option<Follow>> = HashMap::new();
    let mut rest = Rest::default();
    let (mut wall, mut looked) = (None, None::<Instant>);
    // Copies of the wallpaper, for when following the desktop doesn't show it moving.
    let (mut copy, mut copied, mut took, mut along) = (None::<Vec<u8>>, Instant::now(), Duration::ZERO, Along::new());
    let (mut before, mut last, mut due, mut painted, mut sent) = (
        (Live::Off, vec![]),
        None::<Option<Vec<u8>>>,
        true,
        Instant::now(),
        Instant::now(),
    );
    let (mut active, mut fine) = (Instant::now(), Fine(false));
    // When a window last moved, and the desktop's own window, which hardly ever changes.
    let (mut moving, mut below) = (Instant::now(), None);
    // What one picture costs in ms, and how long to wait between two.
    let mut cost = 0.0f32;
    let mut gap = pace(win::refresh_rate(), win::power(), cost).max(least);
    loop {
        let want = live.lock().unwrap().clone();
        let (area, windows) = match &want {
            Live::Off => {
                fine.set(false);
                follow.clear();
                (last, before.0) = (None, Live::Off);
                // What isn't shown for a while needs no graphics card either.
                if active.elapsed() > Duration::from_secs(45) {
                    (dev, copy, along.last) = (None, None, None);
                }
                // Whoever wants something else says so.
                std::thread::park_timeout(Duration::from_millis(500));
                continue;
            }
            Live::Wallpaper(a) | Live::Glance(a) => (*a, &[][..]),
            Live::Windows(a, w) => (*a, &w[..]),
        };
        let glance = matches!(want, Live::Glance(_));
        if glance != matches!(before.0, Live::Glance(_)) {
            looked = None;
        }
        // Its own monitor sets the pace, and may have a moving wallpaper of its own.
        if before.0 != want || looked.is_none_or(|l| l.elapsed() > Duration::from_secs(2)) {
            win::here(Some(win::spot_of((area.0, area.1, area.0 + area.2, area.1 + area.3))));
        }
        // Wakes up for a new picture, and often enough to notice a window being moved: a moved
        // window sends no new picture. While something goes on that is several times per picture of
        // the monitor, which Windows' usual clock is too coarse for.
        let lively = active.elapsed() < Duration::from_millis(400) || !windows.is_empty() && win::mouse_down();
        fine.set(lively && !glance);
        let _ = rings.recv_timeout(if glance {
            if due { gap.saturating_sub(sent.elapsed()) } else { gap }.max(Duration::from_millis(5))
        } else if due && busy.load(Ordering::Acquire) {
            Duration::from_millis(1)
        } else if due {
            // A picture is waiting until its time has come.
            gap.saturating_sub(sent.elapsed())
                .clamp(Duration::from_micros(500), Duration::from_millis(8))
        } else if lively && moving.elapsed() < Duration::from_millis(400) || !windows.is_empty() && win::mouse_down() {
            (gap / 2).clamp(Duration::from_millis(2), Duration::from_millis(8))
        } else {
            Duration::from_millis(8)
        });
        if again.swap(false, Ordering::AcqRel) {
            (last, due) = (None, true);
        }
        let t = Instant::now();
        if looked.is_none_or(|l| l.elapsed() > Duration::from_secs(2)) {
            looked = Some(t);
            wall = win::moving_wallpaper();
            below = win::desktop();
            // It may only have failed for the moment, while the desktop was starting anew.
            if let Some(d) = below
                && matches!(follow.get(&d.0), Some(None))
            {
                follow.remove(&d.0);
            }
            let g = if glance {
                GLANCE
            } else {
                pace(win::refresh_rate(), win::power(), cost).max(least)
            };
            #[cfg(test)]
            println!(
                "PACE monitor {} Hz, {:?}, a picture costs {cost:.2} ms, gap {g:?}",
                win::refresh_rate(),
                win::power()
            );
            if g != gap {
                gap = g;
                for (_, f) in follow.iter().filter(|(h, _)| !rest.has(**h)) {
                    if let Some(f) = f {
                        f.pace(gap);
                    }
                }
            }
        }
        // What stands still is known already.
        if glance && wall.is_none() {
            follow.clear();
            (before, due) = ((want, vec![]), true);
            if last != Some(None) {
                last = Some(None);
                busy.store(true, Ordering::Release);
                if !send(None, area) {
                    return;
                }
            }
            std::thread::park_timeout(Duration::from_millis(500));
            continue;
        }
        if dev.is_none() && broken.is_none_or(|b| b.elapsed() > Duration::from_secs(5)) {
            match Device::new() {
                Ok(d) => dev = Some(d),
                Err(e) => {
                    broken = Some(t);
                    eprintln!("no live capture: {e}");
                }
            }
        }
        let places: Vec<Place> = windows
            .iter()
            .filter_map(|w| Some((w.0, win::frame(w.0)?)))
            .filter(|(_, f)| f.0 < area.0 + area.2 && f.2 > area.0 && f.1 < area.1 + area.3 && f.3 > area.1)
            .collect();
        // Our own glass hides nothing: there is something to see around it.
        let top = places.iter().rposition(|p| covers(p.1, area) && !win::is_glass(p.0));
        let hidden = top.is_some();
        // Nor is there anything to see of the windows below that one.
        let places = places[top.unwrap_or(0)..].to_vec();
        // The desktop, with the wallpaper in it, is a window too.
        let desk = below.filter(|_| !hidden);
        if before.1 != places {
            (active, moving) = (t, t);
        }
        due |= before.0 != want || before.1 != places;
        before = (want.clone(), places.clone());
        let needed = |h: isize| desk.is_some_and(|d| d.0 == h) || places.iter().any(|p| p.0 == h);
        // One without a picture has nothing to keep.
        follow.retain(|h, f| needed(*h) || f.as_ref().is_some_and(|f| f.picture.is_some()));
        let have: Vec<isize> = follow.keys().copied().collect();
        let (tired, back) = rest.look(&have, needed, t);
        follow.retain(|h, _| needed(*h) || rest.has(*h));
        for (all, gap) in [(tired, Rest::GAP), (back, gap)] {
            for h in all {
                if let Some(Some(f)) = follow.get(&h) {
                    f.pace(gap);
                }
            }
        }
        let mut waiting = false;
        if let Some(d) = &dev {
            // Only so that theirs is a new one: nothing shows it.
            follow.retain(|h, f| !rest.has(*h) || f.as_mut().is_some_and(|f| f.pull(d).is_ok()));
            for h in desk.iter().map(|d| d.0).chain(places.iter().map(|p| p.0)) {
                let f = follow
                    .entry(h)
                    .or_insert_with(|| Follow::new(d, h, bell.clone(), gap).ok());
                if let Some(x) = f {
                    match x.pull(d) {
                        Ok(new) => due |= new,
                        Err(_) => {
                            *f = None;
                            continue;
                        }
                    }
                    // The first picture takes a moment. Windows off the screen never send one.
                    if x.picture.is_none() {
                        if x.since.elapsed() < Duration::from_millis(300) {
                            waiting = true;
                        } else {
                            *f = None;
                            due = true;
                        }
                    }
                }
            }
        }
        if waiting {
            continue;
        }
        let followed = |h: isize| matches!(follow.get(&h), Some(Some(_)));
        // Does the desktop's picture move along with the wallpaper?
        if let (Some(w), Some(d)) = (wall, desk)
            && let Some(Some(f)) = follow.get(&d.0)
        {
            if along.due() {
                along.look(win::grab_wallpaper(w, area), f.since, f.frames);
                if !along.ok {
                    crate::config::detail(|| "the desktop's picture stands still, so the wallpaper is copied".into());
                }
            } else if !along.ok {
                along.again(f.since, f.frames);
                if along.ok {
                    crate::config::detail(|| "the desktop's picture moves again".into());
                }
            }
        }
        let from_copies = wall.is_some() && !hidden && !(along.ok && desk.is_some_and(|d| followed(d.0)));
        if from_copies
            && (copied.elapsed()
                > Duration::from_millis(if active.elapsed() < Duration::from_millis(200) {
                    15
                } else {
                    33
                })
                .max(if glance { gap } else { Duration::ZERO })
                // Never more than a quarter of the time: Windows draws nothing else meanwhile.
                .max(took * 4)
                || copy.as_ref().is_none_or(|c| c.len() != (area.2 * area.3 * 4) as usize))
        {
            copied = Instant::now();
            let now = win::grab_wallpaper(wall.unwrap(), area);
            took = copied.elapsed();
            due |= now != copy;
            copy = now;
        }
        if places.iter().any(|p| !followed(p.0)) && painted.elapsed() > Duration::from_millis(100) {
            due = true;
        }
        if !due || busy.load(Ordering::Acquire) || sent.elapsed() < gap {
            continue;
        }
        due = false;
        let began = Instant::now();
        let px = {
            let blank = || vec![0; (area.2 * area.3 * 4) as usize];
            let (mut out, mut any) = match &copy {
                Some(c) if from_copies => (c.clone(), true),
                _ => (blank(), false),
            };
            let mut failed = false;
            // First have everything handed over, then wait for it only once.
            if let Some(dev) = &dev {
                for (h, frame) in desk.iter().filter(|_| !from_copies).chain(&places) {
                    if let Some(Some(f)) = follow.get_mut(h) {
                        failed |= f.fetch(dev, area, *frame).is_err();
                    }
                }
            }
            if let (false, Some(d), Some(dev)) = (from_copies, desk, &dev)
                && let Some(Some(f)) = follow.get(&d.0)
            {
                any = true;
                failed |= f.draw(dev, &mut out, area, d.1).is_err();
            }
            for (h, frame) in &places {
                match (follow.get(h), &dev) {
                    (Some(Some(f)), Some(dev)) => {
                        any = true;
                        failed |= f.draw(dev, &mut out, area, *frame).is_err();
                    }
                    _ => {
                        painted = Instant::now();
                        any |= win::paint_window(*h, &mut out, area);
                    }
                }
            }
            // The graphics card was reset, or went to sleep.
            if failed {
                follow.clear();
                (dev, due) = (None, true);
                // A graphics card that starts anew isn't ready at once, and every attempt costs a lot.
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            // Nothing could be copied: better the picture there is than a black one.
            if !any && !places.is_empty() {
                continue;
            }
            // Windows lets nobody follow the desktop here: only then the still wallpaper has to do.
            any.then_some(out)
        };
        // What was behind the glass may have changed again while this was put together.
        if last.as_ref() == Some(&px) || *live.lock().unwrap() != want {
            due |= last.as_ref() != Some(&px);
            continue;
        }
        last = Some(px.clone());
        sent = Instant::now();
        #[cfg(test)]
        if let Some(Some(f)) = desk.and_then(|d| follow.get(&d.0)) {
            let start = ticks() - began.elapsed().as_micros() as i64 * 10;
            LAGS.lock().unwrap().push([f.made.0, f.made.1, start, ticks()]);
        }
        cost += ((sent - began).as_secs_f32() * 1000.0 - cost) * 0.1;
        active = sent;
        busy.store(true, Ordering::Release);
        if !send(px, area) {
            return;
        }
    }
}

/// Every picture the main monitor shows, small; for tests.
#[cfg(test)]
pub struct Film {
    on: Arc<AtomicBool>,
    work: std::thread::JoinHandle<Vec<(Instant, Vec<u8>)>>,
}
#[cfg(test)]
impl Film {
    pub fn stop(self, from: Instant) -> Vec<(f32, Vec<u8>)> {
        self.on.store(false, Ordering::Release);
        self.work
            .join()
            .unwrap()
            .into_iter()
            .map(|(t, p)| (t.saturating_duration_since(from).as_secs_f32() * 1000.0, p))
            .collect()
    }
}
#[cfg(test)]
pub fn film() -> Film {
    let on = Arc::new(AtomicBool::new(true));
    let run = on.clone();
    let work = std::thread::spawn(move || unsafe {
        use windows::Win32::Graphics::Gdi::*;
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        let dev = Device::new().unwrap();
        let m = MonitorFromPoint(
            windows::Win32::Foundation::POINT { x: 0, y: 0 },
            MONITOR_DEFAULTTOPRIMARY,
        );
        let item: GraphicsCaptureItem = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .unwrap()
            .CreateForMonitor(m)
            .unwrap();
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&dev.rt, FORMAT, 6, item.Size().unwrap()).unwrap();
        let session = pool.CreateCaptureSession(&item).unwrap();
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 10_000 });
        session.StartCapture().unwrap();
        let mut fine = Fine(false);
        fine.set(true);
        let mut out = vec![];
        let row = dev.texture(1920, 1080, true).unwrap();
        while run.load(Ordering::Acquire) {
            let Ok(f) = pool.TryGetNextFrame() else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            let tex = f
                .Surface()
                .unwrap()
                .cast::<IDirect3DDxgiInterfaceAccess>()
                .unwrap()
                .GetInterface::<ID3D11Texture2D>()
                .unwrap();
            let t = Instant::now();
            dev.ctx.CopyResource(&row, &tex);
            drop(f);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            dev.ctx.Map(&row, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            // Every 16th dot is enough.
            let small = (0..67)
                .flat_map(|y| (0..120).flat_map(move |x| (0..4).map(move |c| (y, x, c))))
                .map(|(y, x, c)| *(m.pData as *const u8).add((y * 16 + 8) * m.RowPitch as usize + (x * 16 + 8) * 4 + c))
                .collect();
            dev.ctx.Unmap(&row, 0);
            out.push((t, small));
        }
        let _ = session.Close();
        out
    });
    Film { on, work }
}

#[cfg(test)]
static LAGS: Mutex<Vec<[i64; 4]>> = Mutex::new(vec![]);
/// Windows' clock, in 100 ns.
#[cfg(test)]
fn ticks() -> i64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut n, mut f) = (0, 0);
    unsafe {
        let _ = (QueryPerformanceCounter(&mut n), QueryPerformanceFrequency(&mut f));
    }
    (n as i128 * 10_000_000 / f as i128) as i64
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_windows_rest_for_a_while() {
        let (mut r, t) = (Rest::default(), Instant::now());
        assert_eq!(r.look(&[1, 2], |_| true, t), (vec![], vec![]));
        // Win + D and back.
        assert_eq!(r.look(&[1, 2], |h| h == 2, t), (vec![1], vec![]));
        assert_eq!(r.look(&[1, 2], |h| h == 2, t), (vec![], vec![]));
        assert_eq!(r.look(&[1, 2], |_| true, t), (vec![], vec![1]));
        assert!(!r.has(1));
        // Only the last ones, not for ever, and none that is gone.
        for h in 1..=4 {
            // Those that don't rest are let go of.
            let have: Vec<isize> = (1..=h).filter(|o| *o == h || r.has(*o)).collect();
            r.look(&have, |_| false, t + Duration::from_millis(h as u64));
        }
        assert!(!r.has(1) && !r.has(2) && r.has(3) && r.has(4));
        r.look(&[4], |_| false, t + Duration::from_secs(1));
        assert!(!r.has(3) && r.has(4));
        r.look(&[4], |_| false, t + Duration::from_secs(70));
        assert!(!r.has(4));
    }
    #[test]
    fn the_wallpaper_is_only_copied_if_it_must_be() {
        let (one, two) = (Instant::now(), Instant::now() + Duration::from_secs(1));
        let px = |c: u8| Some(vec![c; 8]);
        // Covered in between: another one follows it, which by chance has as many pictures.
        let mut a = Along::new();
        a.look(px(1), one, 1);
        a.look(px(2), two, 1);
        a.look(px(3), one, 1);
        assert!(a.ok && a.bad == 0);
        // Its pictures come, or nothing moves.
        for i in 0..9 {
            a.look(px(i), one, i as u32 + 2);
        }
        a.look(px(8), one, 10);
        assert!(a.ok && a.bad == 0);
        // It moves and no picture comes, twice.
        a.look(px(20), one, 10);
        assert!(a.ok);
        a.look(px(21), one, 10);
        assert!(!a.ok && !a.due());
        // One picture now and then is no sign yet; many are, but only of the same one.
        a.again(one, 10);
        a.again(one, 12);
        a.again(two, 90);
        assert!(!a.ok);
        a.again(two, 120);
        assert!(a.ok);
    }
    #[test]
    fn the_pace_suits_the_pc() {
        use win::Power::*;
        let rate = |hz, p, cost| {
            let (gap, frame) = (pace(hz, p, cost).as_secs_f32() * 1000.0, 1000.0 / hz);
            (1000.0 / ((gap / frame).ceil() * frame)).round()
        };
        for hz in [60.0, 75.0, 120.0, 144.0, 180.0, 240.0, 360.0] {
            assert_eq!(rate(hz, Mains, 0.5), hz);
        }
        assert_eq!(
            (
                rate(180.0, Battery, 0.5),
                rate(120.0, Battery, 0.5),
                rate(60.0, Battery, 0.5)
            ),
            (60.0, 60.0, 60.0)
        );
        assert_eq!((rate(60.0, Saver, 0.5), rate(180.0, Saver, 0.5)), (30.0, 30.0));
        // A picture that takes 12 ms can't come 60 times a second.
        assert!(rate(60.0, Mains, 12.0) <= 45.0);
        assert!(pace(60.0, Mains, 9000.0) <= Duration::from_millis(100));
    }
    #[test]
    fn see_through_parts_let_the_picture_below_show() {
        let mut out = [100, 100, 100, 0, 100, 100, 100, 0, 100, 100, 100, 0];
        lay(&mut out, &[10, 20, 30, 255, 0, 0, 0, 0, 0, 0, 100, 127]);
        assert_eq!(out, [30, 20, 10, 0, 100, 100, 100, 0, 150, 50, 50, 0]);
        assert!(covers((0, 0, 10, 10), (2, 2, 8, 8)) && !covers((0, 0, 9, 10), (2, 2, 8, 8)));
    }
    /// Follows the desktop for SECS seconds; shows nothing. The memory it takes must not grow with every picture.
    #[test]
    #[ignore]
    fn following_takes_no_more_and_more_memory() {
        let live = Arc::new(Mutex::new(Live::Wallpaper((0, 0, 1920, 60))));
        let busy = Arc::new(AtomicBool::new(false));
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (l, b, c) = (live.clone(), busy.clone(), n.clone());
        std::thread::spawn(move || {
            run(l, b.clone(), Default::default(), Duration::ZERO, move |_, _| {
                b.store(false, Ordering::Release);
                c.fetch_add(1, Ordering::Relaxed);
                true
            })
        });
        let secs = std::env::var("SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(25);
        std::thread::sleep(Duration::from_secs(5));
        let (from, first) = (win::memory(), n.load(Ordering::Relaxed));
        for i in 0..secs / 5 {
            std::thread::sleep(Duration::from_secs(5));
            let (kb, k) = (win::memory(), n.load(Ordering::Relaxed) - first);
            println!(
                "MEMORY {} s: {kb} KB, {k} pictures, {:.0} bytes each",
                i * 5 + 5,
                (kb as f64 - from as f64) * 1024.0 / k.max(1) as f64
            );
        }
    }
    /// How old a picture of the moving wallpaper is when the glass gets it; shows nothing.
    #[test]
    #[ignore]
    fn how_late_pictures_are() {
        let live = Arc::new(Mutex::new(Live::Wallpaper((0, 958, 1920, 122))));
        let busy = Arc::new(AtomicBool::new(false));
        let b = busy.clone();
        std::thread::spawn(move || {
            run(live, busy, Default::default(), Duration::ZERO, move |_, _| {
                b.store(false, Ordering::Release);
                true
            })
        });
        std::thread::sleep(Duration::from_secs(3));
        LAGS.lock().unwrap().clear();
        std::thread::sleep(Duration::from_secs(12));
        let all = std::mem::take(&mut *LAGS.lock().unwrap());
        println!("LAG {} pictures in 12 s", all.len());
        for (name, i, j) in [("arrives", 0, 1), ("waits", 1, 2), ("copied", 2, 3), ("in all", 0, 3)] {
            let mut v: Vec<f64> = all.iter().map(|l| (l[j] - l[i]) as f64 / 10_000.0).collect();
            v.sort_by(f64::total_cmp);
            if v.is_empty() {
                return;
            }
            let q = |k: f64| v[((v.len() - 1) as f64 * k) as usize];
            println!(
                "LAG {name}: usual {:.2} ms, 9 of 10 {:.2} ms, 99 of 100 {:.2} ms",
                q(0.5),
                q(0.9),
                q(0.99)
            );
        }
    }
    /// Counts the pictures of another program's window: HWND=… SECS=…
    #[test]
    #[ignore]
    fn frames_of_a_window() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let n = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(5);
        let (bell, rings) = sync_channel(1);
        let f = Follow::new(
            &Device::new().unwrap(),
            n("HWND") as isize,
            bell,
            Duration::from_micros(500),
        )
        .unwrap();
        let (from, mut at) = (Instant::now(), vec![]);
        let mut fine = Fine(false);
        fine.set(true);
        while from.elapsed() < Duration::from_secs(n("SECS") as u64) {
            let _ = rings.recv_timeout(Duration::from_millis(20));
            while let Ok(p) = f.pool.TryGetNextFrame() {
                at.push(p.SystemRelativeTime().unwrap().Duration as f64 / 10_000.0);
            }
        }
        let mut gaps: Vec<f64> = at.windows(2).map(|w| w[1] - w[0]).collect();
        if gaps.is_empty() {
            return println!("FRAMES none");
        }
        gaps.sort_by(f64::total_cmp);
        let q = |k: f64| gaps[((gaps.len() - 1) as f64 * k) as usize];
        println!(
            "FRAMES {} avg {:.1} fps, usual {:.1} ms, slowest 1% {:.1} ms, worst {:.1} ms",
            at.len(),
            1000.0 * gaps.len() as f64 / (at[at.len() - 1] - at[0]),
            q(0.5),
            q(0.99),
            q(1.0)
        );
    }
    /// Shows a small window for a few seconds and times how soon its changes arrive.
    #[test]
    #[ignore]
    fn follows_a_window_in_real_time() {
        use std::sync::mpsc::channel;
        use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
        use windows::core::w;
        extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, a, b) }
        }
        let h = unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: w!("maclarpLive"),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("maclarpLive"),
                w!(""),
                WS_POPUP,
                1660,
                880,
                120,
                50,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let pump = || unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
        };
        let paint = |red: bool| unsafe {
            let dc = GetDC(Some(h));
            let b = CreateSolidBrush(COLORREF(if red { 0xFF } else { 0xFF0000 }));
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 120,
                    bottom: 50,
                },
                b,
            );
            let _ = DeleteObject(b.into());
            ReleaseDC(Some(h), dc);
            pump();
        };
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        paint(true);
        let area = (1600, 870, 300, 80);
        let id = h.0 as isize;
        let live = Arc::new(Mutex::new(Live::Windows(area, vec![(id, win::frame(id).unwrap())])));
        let busy = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (l, b) = (live.clone(), busy.clone());
        std::thread::spawn(move || {
            run(l, b.clone(), Default::default(), Duration::ZERO, move |px, _| {
                b.store(false, Ordering::Release);
                tx.send(px).is_ok()
            })
        });
        // The colour at a place in the picture: 1 red, 2 blue, 0 something else.
        let at = |px: &Option<Vec<u8>>, x: i32| {
            px.as_ref().map_or(0, |p| {
                let i = ((30 * 300 + x - 1600) * 4) as usize;
                if p[i] > 200 && p[i + 2] < 60 {
                    1
                } else if p[i + 2] > 200 && p[i] < 60 {
                    2
                } else {
                    0
                }
            })
        };
        let until = |x: i32, c: i32| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(1) {
                pump();
                if let Ok(px) = rx.recv_timeout(Duration::from_millis(2))
                    && at(&px, x) == c
                {
                    return t.elapsed().as_millis() as i32;
                }
            }
            -1
        };
        println!("first picture after {} ms", until(1700, 1));
        let mut change = vec![];
        for i in 0..8 {
            std::thread::sleep(Duration::from_millis(if i > 5 { 3000 } else { 230 + i * 37 }));
            while rx.try_recv().is_ok() {}
            paint(i % 2 == 1);
            change.push(until(1700, 2 - i as i32 % 2));
        }
        let mut moved = vec![];
        for i in 0..6 {
            std::thread::sleep(Duration::from_millis(210));
            while rx.try_recv().is_ok() {}
            let x = if i % 2 == 0 { 1780 } else { 1620 };
            unsafe {
                let _ = SetWindowPos(h, None, x, 880, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            moved.push(until(x + 60, 1));
        }
        println!("colour changed: {change:?} ms\nmoved: {moved:?} ms");
        unsafe {
            let _ = DestroyWindow(h);
        }
        *live.lock().unwrap() = Live::Wallpaper(area);
        std::thread::sleep(Duration::from_millis(400));
        while rx.try_recv().is_ok() {}
        let (t, mut n) = (Instant::now(), 0);
        while t.elapsed() < Duration::from_secs(3) {
            if rx.recv_timeout(Duration::from_millis(50)).is_ok() {
                n += 1;
            }
        }
        println!(
            "wallpaper: {n} pictures in 3 s, moving {:?}",
            win::moving_wallpaper().is_some()
        );
        assert!(change.iter().chain(&moved).all(|&m| (0..80).contains(&m)));
    }
    /// Counts how many pictures a second arrive, and how old they are, for a strip as wide as the
    /// dock's behind a window that changes or moves with every picture of the monitor.
    #[test]
    #[ignore]
    fn keeps_up_with_the_monitor() {
        use std::sync::mpsc::channel;
        use windows::Win32::{
            Foundation::*,
            Graphics::{Dwm::DwmFlush, Gdi::*},
            UI::WindowsAndMessaging::*,
        };
        use windows::core::w;
        extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, a, b) }
        }
        let h = unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: w!("maclarpPace"),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("maclarpPace"),
                w!(""),
                WS_POPUP,
                1500,
                880,
                100,
                50,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let pump = || unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
        };
        let paint = |c: u32| unsafe {
            let dc = GetDC(Some(h));
            let b = CreateSolidBrush(COLORREF(c));
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 50,
                },
                b,
            );
            let _ = DeleteObject(b.into());
            ReleaseDC(Some(h), dc);
            let _ = GdiFlush();
            pump();
        };
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        paint(0x0000FF);
        let area = (0, 870, 1920, 122);
        let id = h.0 as isize;
        let live = Arc::new(Mutex::new(Live::Windows(area, vec![(id, win::frame(id).unwrap())])));
        let busy = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let b = busy.clone();
        std::thread::spawn(move || {
            run(live, b.clone(), Default::default(), Duration::ZERO, move |px, _| {
                b.store(false, Ordering::Release);
                tx.send((Instant::now(), px)).is_ok()
            })
        });
        std::thread::sleep(Duration::from_millis(700));
        while rx.try_recv().is_ok() {}
        for moving in [false, true] {
            // Red counts up with every step; or the window goes right by 2 px.
            let (t0, mut steps) = (Instant::now(), vec![]);
            while t0.elapsed() < Duration::from_secs(2) {
                unsafe {
                    let _ = DwmFlush();
                }
                let n = steps.len() as i32;
                if moving {
                    unsafe {
                        let _ = SetWindowPos(
                            h,
                            None,
                            1500 + (n % 120) * 2,
                            880,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                } else {
                    paint((n % 200 + 50) as u32);
                }
                steps.push(Instant::now());
            }
            std::thread::sleep(Duration::from_millis(60));
            let row = 30 * 1920 * 4;
            let (mut late, mut seen, mut gaps, mut before) = (vec![], 0, vec![], None::<Instant>);
            while let Ok((t, px)) = rx.try_recv() {
                let Some(px) = px else { continue };
                let red = |x: usize| px[row + x * 4] >= 45 && px[row + x * 4 + 1] < 8 && px[row + x * 4 + 2] < 8;
                let v = if moving {
                    (1500..1760).find(|&x| red(x)).map(|x| (x as i32 - 1500) / 2)
                } else {
                    Some(px[row + 1550 * 4] as i32 - 50)
                };
                let round = if moving { 120 } else { 200 };
                let Some(v) = v else { continue };
                // The newest step before now that looks like this.
                if let Some(k) = (0..steps.len()).rev().find(|&k| k as i32 % round == v && steps[k] <= t) {
                    late.push((t - steps[k]).as_secs_f32() * 1000.0);
                    seen += 1;
                }
                if let Some(b) = before {
                    gaps.push((t - b).as_secs_f32() * 1000.0);
                }
                before = Some(t);
            }
            late.sort_by(f32::total_cmp);
            gaps.sort_by(f32::total_cmp);
            let at = |v: &Vec<f32>, q: f32| v.get(((v.len() as f32 - 1.0) * q) as usize).copied().unwrap_or(-1.0);
            println!(
                "PACE {}: {} steps/s, {} pictures/s, late {:.1} ms (95%: {:.1}), between pictures {:.1} ms (95%: {:.1})",
                if moving { "moving " } else { "changing" },
                steps.len() / 2,
                seen / 2,
                at(&late, 0.5),
                at(&late, 0.95),
                at(&gaps, 0.5),
                at(&gaps, 0.95)
            );
        }
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

/// Watches what the user does and what both monitors show meanwhile. Opens nothing and presses nothing.
#[cfg(test)]
mod recorder {
    use super::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    use windows::Win32::UI::WindowsAndMessaging::*;
    static EVENTS: Mutex<Vec<(Instant, String, bool)>> = Mutex::new(vec![]);
    struct Shot {
        t: Instant,
        w: u32,
        h: u32,
        px: Vec<u8>,
    }

    /// A small copy of a picture.
    fn small(dev: &Device, from: &ID3D11Texture2D) -> Result<(u32, u32, Vec<u8>)> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            from.GetDesc(&mut d);
            let desc = D3D11_TEXTURE2D_DESC {
                MipLevels: 0,
                ArraySize: 1,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                ..d
            };
            let (mut tex, mut view) = (None, None);
            dev.d3d.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let tex = tex.unwrap();
            dev.ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, from, 0, None);
            dev.d3d.CreateShaderResourceView(&tex, None, Some(&mut view))?;
            dev.ctx.GenerateMips(view.as_ref().unwrap());
            let (w, h) = (d.Width >> 3, d.Height >> 3);
            let to = dev.texture(w, h, true)?;
            dev.ctx.CopySubresourceRegion(&to, 0, 0, 0, 0, &tex, 3, None);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            dev.ctx.Map(&to, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let px = (0..h)
                .flat_map(|y| {
                    std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), w as usize * 4)
                        .chunks_exact(4)
                        .flat_map(|p| [p[2], p[1], p[0], 255])
                        .collect::<Vec<u8>>()
                })
                .collect();
            dev.ctx.Unmap(&to, 0);
            Ok((w, h, px))
        }
    }
    fn who(h: isize) -> String {
        format!(
            "{}/{} {h}",
            win::program_of(h).rsplit('\\').next().unwrap_or(""),
            win::class(win::hwnd(h))
        )
    }

    #[test]
    #[ignore = "waits for the user to minimize something"]
    fn what_flashes_when_minimizing() {
        let out = std::path::PathBuf::from(std::env::var("SHOTS").unwrap());
        std::fs::create_dir_all(&out).unwrap();
        let secs = std::env::var("SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(240u64);
        let most = std::env::var("MOST")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(6usize);
        std::thread::spawn(|| unsafe {
            unsafe extern "system" fn heard(_: HWINEVENTHOOK, e: u32, h: HWND, o: i32, c: i32, _: u32, _: u32) {
                if o != 0 || c != 0 {
                    return;
                }
                let what = match e {
                    EVENT_SYSTEM_MINIMIZESTART => "minimize",
                    EVENT_SYSTEM_MINIMIZEEND => "restore",
                    _ => "front",
                };
                let f = win::frame(h.0 as isize);
                EVENTS.lock().unwrap().push((
                    Instant::now(),
                    format!("{what} {} {f:?}", who(h.0 as isize)),
                    e != EVENT_SYSTEM_FOREGROUND,
                ));
            }
            for (a, b) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            ] {
                let _ = SetWinEventHook(a, b, None, Some(heard), 0, 0, WINEVENT_OUTOFCONTEXT);
            }
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        });
        // Our own windows, as they come, go and move.
        std::thread::spawn(|| {
            let mut old: HashMap<isize, (bool, Area)> = HashMap::new();
            loop {
                unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
                    unsafe { (*(l.0 as *mut Vec<isize>)).push(h.0 as isize) };
                    true.into()
                }
                let mut all: Vec<isize> = vec![];
                unsafe {
                    let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
                }
                for h in all {
                    let mut r = RECT::default();
                    let now = unsafe {
                        let _ = GetWindowRect(win::hwnd(h), &mut r);
                        (
                            IsWindowVisible(win::hwnd(h)).as_bool(),
                            (r.left, r.top, r.right, r.bottom),
                        )
                    };
                    let new = old.insert(h, now);
                    if new.is_some_and(|o| o != now && (o.0 || now.0)) {
                        let w = who(h);
                        if !w.starts_with("explorer") {
                            EVENTS.lock().unwrap().push((
                                Instant::now(),
                                format!("window {w} visible {} at {:?}", now.0, now.1),
                                false,
                            ));
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        let shots: Arc<Mutex<HashMap<String, std::collections::VecDeque<Shot>>>> = Default::default();
        for d in win::displays(&[]) {
            let shots = shots.clone();
            std::thread::spawn(move || unsafe {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
                let dev = Device::new().unwrap();
                let m = MonitorFromPoint(
                    POINT {
                        x: (d.rect.0 + d.rect.2) / 2,
                        y: (d.rect.1 + d.rect.3) / 2,
                    },
                    MONITOR_DEFAULTTONEAREST,
                );
                let item: GraphicsCaptureItem = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                    .unwrap()
                    .CreateForMonitor(m)
                    .unwrap();
                let pool =
                    Direct3D11CaptureFramePool::CreateFreeThreaded(&dev.rt, FORMAT, 4, item.Size().unwrap()).unwrap();
                let session = pool.CreateCaptureSession(&item).unwrap();
                let _ = session.SetIsCursorCaptureEnabled(false);
                session.SetIsBorderRequired(false).unwrap();
                let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 40_000 });
                session.StartCapture().unwrap();
                let name = format!("{}x{}", d.rect.2 - d.rect.0, d.rect.3 - d.rect.1);
                loop {
                    let Ok(f) = pool.TryGetNextFrame() else {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    };
                    let tex = f
                        .Surface()
                        .unwrap()
                        .cast::<IDirect3DDxgiInterfaceAccess>()
                        .unwrap()
                        .GetInterface::<ID3D11Texture2D>()
                        .unwrap();
                    let t = Instant::now();
                    let Ok((w, h, px)) = small(&dev, &tex) else {
                        continue;
                    };
                    let mut all = shots.lock().unwrap();
                    let q = all.entry(name.clone()).or_default();
                    q.push_back(Shot { t, w, h, px });
                    while q.front().is_some_and(|s| s.t.elapsed() > Duration::from_millis(2300)) {
                        q.pop_front();
                    }
                }
            });
        }
        let (start, mut done, mut seen) = (Instant::now(), 0, Instant::now());
        println!("RECORDING");
        while start.elapsed() < Duration::from_secs(secs) && done < most {
            std::thread::sleep(Duration::from_millis(30));
            let Some(at) = EVENTS.lock().unwrap().iter().find(|e| e.2 && e.0 > seen).map(|e| e.0) else {
                continue;
            };
            if at.elapsed() < Duration::from_millis(1400) {
                continue;
            }
            seen = at + Duration::from_millis(1300);
            done += 1;
            println!("== {done}");
            let ms = |t: Instant| {
                if t >= at {
                    (t - at).as_secs_f32() * 1000.0
                } else {
                    -((at - t).as_secs_f32() * 1000.0)
                }
            };
            for (t, what, _) in EVENTS
                .lock()
                .unwrap()
                .iter()
                .filter(|e| ms(e.0) > -400.0 && ms(e.0) < 1300.0)
            {
                println!("  {:7.0} ms {what}", ms(*t));
            }
            for (name, q) in shots.lock().unwrap().iter() {
                let v: Vec<&Shot> = q.iter().filter(|s| ms(s.t) > -250.0 && ms(s.t) < 1300.0).collect();
                println!("  monitor {name}: {} pictures", v.len());
                let far = |a: &[u8], b: &[u8]| a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 16);
                let mut kept = 0;
                for i in 1..v.len() {
                    // What changes and is soon as it was before.
                    let back = v[i + 1..]
                        .iter()
                        .take_while(|s| s.t - v[i].t < Duration::from_millis(250))
                        .step_by(2)
                        .map(|s| {
                            v[i].px
                                .chunks_exact(4)
                                .zip(v[i - 1].px.chunks_exact(4))
                                .zip(s.px.chunks_exact(4))
                                .enumerate()
                                .filter(|(_, ((n, o), l))| far(n, o) && !far(o, l))
                                .map(|p| p.0)
                                .collect::<Vec<_>>()
                        })
                        .max_by_key(Vec::len)
                        .unwrap_or_default();
                    let part = back.len() as f32 / (v[i].w * v[i].h) as f32;
                    if part < 0.0015 {
                        continue;
                    }
                    let (xs, ys) = (
                        back.iter().map(|p| *p as u32 % v[i].w),
                        back.iter().map(|p| *p as u32 / v[i].w),
                    );
                    println!(
                        "  FLASH {name} {:.0} ms: {:.1} % at x {}..{} y {}..{}",
                        ms(v[i].t),
                        part * 100.0,
                        xs.clone().min().unwrap() * 8,
                        xs.max().unwrap() * 8,
                        ys.clone().min().unwrap() * 8,
                        ys.max().unwrap() * 8
                    );
                    if kept < 6 {
                        kept += 1;
                        for (k, s) in [("a", v[i - 1]), ("b", v[i])] {
                            let _ = image::RgbaImage::from_raw(s.w, s.h, s.px.clone())
                                .unwrap()
                                .save(out.join(format!("{done}-{name}-{:04.0}{k}.png", ms(v[i].t) + 250.0)));
                        }
                    }
                }
                // One picture for every 25 ms or so, side by side.
                if let Some(f) = v.first() {
                    let mut sheet = image::RgbaImage::new(f.w * 6, f.h * 6);
                    for k in 0..36u32 {
                        let want = k as f32 * 25.0 - 100.0;
                        if let Some(s) = v.iter().rev().find(|s| ms(s.t) <= want) {
                            image::imageops::replace(
                                &mut sheet,
                                &image::RgbaImage::from_raw(s.w, s.h, s.px.clone()).unwrap(),
                                (k % 6 * f.w) as i64,
                                (k / 6 * f.h) as i64,
                            );
                        }
                    }
                    let _ = sheet.save(out.join(format!("{done}-{name}-sheet.png")));
                }
            }
        }
        println!("DONE {done}");
    }
}
