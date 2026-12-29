// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What is behind the glass, as it happens. Windows hands over a window's new picture whenever it
//! changes (Windows.Graphics.Capture), so nothing is copied while nothing moves. The glass itself
//! is never in it, and stays visible in everyone's screenshots.
//!
//! One thread does it for every piece of glass, so a window is followed once however many of them
//! show it, and the graphics card is waited for once.
use crate::win;
use crate::worker::{Live, Picture, Place};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, TrySendError, channel, sync_channel};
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
    /// How long the graphics card was waited for since this was last asked.
    waited: std::cell::Cell<Duration>,
}
impl Device {
    pub fn new() -> Result<Self> {
        let (mut d3d, mut ctx) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                // The driver's own threads are for games with thousands of commands; for our few they only cost.
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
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
                waited: Default::default(),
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
    /// Often at first, then ever more rarely: Windows draws nothing else while the wallpaper is copied.
    fn due(&self) -> bool {
        self.ok && self.at.elapsed() > self.pause()
    }
    fn pause(&self) -> Duration {
        Duration::from_millis(match self.looks {
            _ if self.bad > 0 => 700,
            0..5 => 700,
            5..10 => 15_000,
            _ => 120_000,
        })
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
    since: Instant,
    frames: u32,
    /// The least time between two pictures, as Windows was told.
    gap: Duration,
    /// Since when it has been needed this time, and how many pictures have come since.
    asked: (Instant, u32),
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
            since: Instant::now(),
            frames: 0,
            gap,
            asked: (Instant::now(), 0),
            #[cfg(test)]
            made: (0, 0),
        })
    }
    /// There is at least this between two pictures.
    fn pace(&mut self, gap: Duration) {
        if self.gap == gap {
            return;
        }
        self.gap = gap;
        let _ = self.session.SetMinUpdateInterval(windows::Foundation::TimeSpan {
            Duration: gap.as_micros() as i64 * 10,
        });
    }
    /// While an app has the whole monitor for itself, Windows shows its pictures without taking part in it. The first one
    /// handed over after that is from before, and only those that follow are of now. One that stands still sends no more.
    fn old(&self) -> bool {
        self.asked.1 < 2 && self.asked.0.elapsed() < Duration::from_millis(300)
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
            self.asked.1 += 1;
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
}
impl Drop for Follow {
    fn drop(&mut self) {
        self.picture = None;
        self.give_back();
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// A part of a window's picture on its way from the graphics card into normal memory.
#[derive(Default)]
struct Part {
    to: Option<(ID3D11Texture2D, u32, u32)>,
    /// Which part of which picture is in it, counted from when the window was followed.
    of: Option<(Area, Instant, u32)>,
}
impl Part {
    /// Has the graphics card hand over what `area` shows of the window while that is at `frame`: left, top, right and
    /// bottom on the screen. It takes a moment; ask for all windows first, then `draw`.
    fn fetch(&mut self, dev: &Device, f: &Follow, area: Area, frame: Area) -> Result<()> {
        let Some((tex, w, h)) = &f.picture else { return Ok(()) };
        let Some((l, t, r, b)) = shown(area, frame, (*w, *h)) else {
            self.of = None;
            return Ok(());
        };
        let (n, rows) = ((r - l) as u32, (b - t) as u32);
        let want = ((l - frame.0, t - frame.1, r - frame.0, b - frame.1), f.since, f.frames);
        if self.of == Some(want) {
            return Ok(());
        }
        if self.to.as_ref().is_none_or(|s| (s.1, s.2) != (n, rows)) {
            self.to = Some((dev.texture(n, rows, true)?, n, rows));
        }
        let from = D3D11_BOX {
            left: want.0.0 as u32,
            top: want.0.1 as u32,
            front: 0,
            right: want.0.2 as u32,
            bottom: want.0.3 as u32,
            back: 1,
        };
        unsafe {
            dev.ctx
                .CopySubresourceRegion(&self.to.as_ref().unwrap().0, 0, 0, 0, 0, tex, 0, Some(&from));
        }
        self.of = Some(want);
        Ok(())
    }
    /// Lays the part that was fetched over `out`, a picture of `area`.
    fn draw(&self, dev: &Device, out: &mut [u8], area: Area, frame: Area) -> Result<()> {
        let (Some((to, n, rows)), Some((at, ..))) = (&self.to, self.of) else {
            return Ok(());
        };
        let n = *n as usize * 4;
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            let asked = Instant::now();
            dev.ctx.Map(to, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            dev.waited.set(dev.waited.get() + asked.elapsed());
            let step = m.RowPitch as usize;
            let px = std::slice::from_raw_parts(m.pData as *const u8, step * (*rows as usize - 1) + n);
            let (x, y) = ((frame.0 + at.0 - area.0) as usize, (frame.1 + at.1 - area.1) as usize);
            for j in 0..*rows as usize {
                let at = ((y + j) * area.2 as usize + x) * 4;
                lay(&mut out[at..at + n], &px[j * step..][..n]);
            }
            dev.ctx.Unmap(to, 0);
        }
        Ok(())
    }
}
/// What `area` shows of a window at `frame` that has a picture of this size.
fn shown(area: Area, frame: Area, (w, h): (u32, u32)) -> Option<Area> {
    let (l, t) = (frame.0.max(area.0), frame.1.max(area.1));
    let (r, b) = (
        frame.2.min(area.0 + area.2).min(frame.0 + w as i32),
        frame.3.min(area.1 + area.3).min(frame.1 + h as i32),
    );
    (l < r && t < b).then_some((l, t, r, b))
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

/// Windows that sent no picture in time. A game that is still loading, or one that just changed the display, has none
/// at first; given up for good, the glass would go on showing what was there before it.
#[derive(Default)]
struct Missed(HashMap<isize, (Instant, u32)>);
impl Missed {
    /// The first picture may take this long. Nobody waits for the later tries.
    fn patience(&self, h: isize) -> Duration {
        Duration::from_millis(if self.0.contains_key(&h) { 1500 } else { 300 })
    }
    fn note(&mut self, h: isize, now: Instant) {
        let m = self.0.entry(h).or_insert((now, 0));
        *m = (now, m.1 + 1);
    }
    /// Whether to try it again: soon at first, then every few seconds.
    fn due(&self, h: isize, now: Instant) -> bool {
        self.0.get(&h).is_none_or(|(at, n)| {
            now.saturating_duration_since(*at) >= Duration::from_millis((250u64 << (*n).min(5)).min(5000))
        })
    }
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

/// One piece of glass that wants to know what is behind it.
pub struct Eye {
    pub live: Arc<Mutex<Live>>,
    /// Set for every picture that is sent and cleared by whoever has used it, so pictures never pile up.
    pub busy: Arc<AtomicBool>,
    /// The same picture is to be sent once more.
    pub again: Arc<AtomicBool>,
    /// There is at least this between two pictures.
    pub least: Duration,
    /// Takes a picture and what it was made for; false once nobody wants any more.
    pub send: Box<dyn FnMut(Picture, Area, &Live) -> bool + Send>,
}

type Job = Box<dyn FnOnce() + Send>;
/// Does what may take Windows long on a thread of its own, so that no glass stands still meanwhile.
struct Helper {
    jobs: Option<Sender<Job>>,
    bell: SyncSender<()>,
}
impl Helper {
    fn ask<T: Send + 'static>(&mut self, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
        let ((tx, rx), bell) = (channel(), self.bell.clone());
        let jobs = self.jobs.get_or_insert_with(|| {
            let (tx, rx) = channel::<Job>();
            let _ = std::thread::Builder::new().name("glass copies".into()).spawn(move || {
                for job in rx {
                    job();
                }
            });
            tx
        });
        let _ = jobs.send(Box::new(move || {
            if tx.send(work()).is_ok() {
                let _ = bell.try_send(());
            }
        }));
        rx
    }
}
/// The answer to a question, once it is there. One that never comes counts as nothing.
fn answer<T>(q: &mut Option<Receiver<Option<T>>>) -> Option<Option<T>> {
    let a = match q.as_ref()?.try_recv() {
        Ok(a) => a,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => None,
    };
    *q = None;
    Some(a)
}

/// A copy of a window that can't be followed.
struct Drawn {
    asked: Instant,
    /// Where it was then.
    at: Area,
    coming: Option<Receiver<Option<(Area, Vec<u8>)>>>,
    px: Option<(Area, Vec<u8>)>,
    /// The first one is there, or there is none.
    known: bool,
}

/// Buffers for pictures, used again once nobody looks at them: Windows takes longer to hand out a fresh
/// megabyte than it takes to fill it.
#[derive(Default)]
struct Spare(Vec<Arc<Vec<u8>>>);
impl Spare {
    fn take(&mut self, len: usize) -> Arc<Vec<u8>> {
        self.0.retain(|b| b.len() == len);
        let free = self.0.iter_mut().position(|b| Arc::get_mut(b).is_some());
        free.map_or_else(|| Arc::new(vec![0; len]), |i| self.0.swap_remove(i))
    }
    fn keep(&mut self, b: Arc<Vec<u8>>) {
        // One is shown, one is on its way and one is being made.
        if self.0.len() < 4 {
            self.0.push(b);
        }
    }
}

/// What is known about one piece of glass.
struct Seer {
    eye: Eye,
    want: Live,
    area: Area,
    /// The windows in its area, from the back to the front, and whether one of them hides the desktop.
    places: Vec<Place>,
    hidden: bool,
    /// Other than what was sent; None before the first one.
    last: Option<Picture>,
    spare: Spare,
    due: bool,
    sent: Instant,
    /// When something last happened, and when a window last moved.
    active: Instant,
    moving: Instant,
    looked: Option<Instant>,
    /// Its monitor sets the pace, and may have a moving wallpaper of its own.
    spot: Option<win::Spot>,
    wall: Option<isize>,
    /// What one picture costs in ms, and how long to wait between two.
    cost: f32,
    gap: Duration,
    parts: HashMap<isize, Part>,
    drawn: HashMap<isize, Drawn>,
    /// Whether the desktop's picture moves along with the wallpaper.
    along: Along,
    along_asked: Option<(Receiver<Option<Vec<u8>>>, Instant, u32)>,
    /// Copies of the wallpaper for where it doesn't, of which area, and how long they take.
    copy: Option<(Area, Option<Vec<u8>>)>,
    copying: Option<(Receiver<Option<Vec<u8>>>, Area)>,
    copied: Instant,
    took: Duration,
}
impl Seer {
    fn new(eye: Eye) -> Self {
        let now = Instant::now();
        Self {
            eye,
            want: Live::Off,
            area: (0, 0, 0, 0),
            places: vec![],
            hidden: false,
            last: None,
            spare: Spare::default(),
            due: true,
            sent: now,
            active: now,
            moving: now,
            looked: None,
            spot: None,
            wall: None,
            cost: 0.0,
            gap: Duration::from_millis(4),
            parts: HashMap::new(),
            drawn: HashMap::new(),
            along: Along::new(),
            along_asked: None,
            copy: None,
            copying: None,
            copied: now,
            took: Duration::ZERO,
        }
    }
    fn off(&self) -> bool {
        self.want == Live::Off
    }
    fn glance(&self) -> bool {
        matches!(self.want, Live::Glance(_))
    }
    /// Only wants to know about a wallpaper that doesn't move.
    fn idle(&self) -> bool {
        self.off() || self.glance() && self.looked.is_some() && self.wall.is_none()
    }
    /// Something goes on, so it has to look several times per picture of the monitor, which Windows' usual clock is
    /// too coarse for.
    fn lively(&self, down: bool) -> bool {
        !self.idle()
            && !self.glance()
            && (self.active.elapsed() < Duration::from_millis(400) || down && self.has_windows())
    }
    fn has_windows(&self) -> bool {
        matches!(&self.want, Live::Windows(_, w) if !w.is_empty())
    }
    /// How long it can do without a look. A new picture ends that; a moved window sends none and has to be noticed.
    fn wait(&self, down: bool) -> Duration {
        let ms = Duration::from_millis;
        let left = self.gap.saturating_sub(self.sent.elapsed());
        if self.idle() {
            ms(500)
        } else if self.glance() {
            if self.due { left } else { self.gap }.max(ms(5))
        } else if self.due && self.eye.busy.load(Ordering::Acquire) {
            ms(1)
        } else if self.due {
            // A picture is waiting until its time has come.
            left.clamp(Duration::from_micros(500), ms(8))
        } else if self.has_windows() && down || self.lively(down) && self.moving.elapsed() < ms(400) {
            (self.gap / 2).clamp(ms(2), ms(8))
        } else {
            ms(8)
        }
    }
    /// Takes note of what it is to show from now on. False if that is nothing.
    fn ask(&mut self) -> bool {
        let want = self.eye.live.lock().unwrap().clone();
        let new = want != self.want;
        if new && matches!(want, Live::Glance(_)) != self.glance() {
            self.looked = None;
        }
        self.want = want;
        self.area = match &self.want {
            Live::Off => {
                if new {
                    (self.last, self.copy, self.along.last) = (None, None, None);
                    (self.spare, self.places) = (Spare::default(), vec![]);
                    self.parts.clear();
                    self.drawn.clear();
                }
                return false;
            }
            Live::Wallpaper(a) | Live::Glance(a) | Live::Windows(a, _) => *a,
        };
        let a = self.area;
        if new || self.stale() {
            self.spot = Some(win::spot_of((a.0, a.1, a.0 + a.2, a.1 + a.3)));
        }
        self.due |= new;
        if self.eye.again.swap(false, Ordering::AcqRel) {
            (self.last, self.due) = (None, true);
        }
        true
    }
    fn stale(&self) -> bool {
        self.looked.is_none_or(|l| l.elapsed() > Duration::from_secs(2))
    }
    /// What hardly ever changes: the wallpaper and the pace.
    fn look(&mut self, t: Instant) {
        self.looked = Some(t);
        win::here(self.spot);
        let wall = win::moving_wallpaper();
        if wall != self.wall {
            // What is known is about the one before.
            (self.wall, self.along, self.along_asked) = (wall, Along::new(), None);
        }
        self.gap = if self.glance() {
            GLANCE
        } else {
            pace(win::refresh_rate(), win::power(), self.cost).max(self.eye.least)
        };
        #[cfg(test)]
        println!(
            "PACE monitor {} Hz, {:?}, a picture costs {:.2} ms, gap {:?}",
            win::refresh_rate(),
            win::power(),
            self.cost,
            self.gap
        );
    }
    /// Where its windows are now.
    fn find(&mut self, frame: &mut impl FnMut(isize) -> Option<Area>, t: Instant) {
        let a = self.area;
        let places: Vec<Place> = match &self.want {
            Live::Windows(_, w) => w
                .iter()
                .filter_map(|w| Some((w.0, frame(w.0)?)))
                .filter(|(_, f)| f.0 < a.0 + a.2 && f.2 > a.0 && f.1 < a.1 + a.3 && f.3 > a.1)
                .collect(),
            _ => vec![],
        };
        // Our own glass hides nothing: there is something to see around it. Nor is there anything to see of the
        // windows below one that hides all.
        let top = places.iter().rposition(|p| covers(p.1, a) && !win::is_glass(p.0));
        let places = places[top.unwrap_or(0)..].to_vec();
        self.hidden = top.is_some();
        if places != self.places {
            (self.active, self.moving, self.due) = (t, t, true);
            self.places = places;
        }
    }
    /// Sends one, unless that is what it has already.
    fn give(&mut self, px: Picture) -> bool {
        if self.last.as_ref() == Some(&px) {
            if let Some(b) = px {
                self.spare.keep(b);
            }
            return true;
        }
        // What was behind the glass may have changed again while this was put together.
        if *self.eye.live.lock().unwrap() != self.want {
            self.due = true;
            return true;
        }
        if let Some(Some(old)) = self.last.replace(px.clone()) {
            self.spare.keep(old);
        }
        self.sent = Instant::now();
        self.active = self.sent;
        self.eye.busy.store(true, Ordering::Release);
        (self.eye.send)(px, self.area, &self.want)
    }
    /// Has everything copied that can't be followed. True if a picture can be put together.
    fn copies(&mut self, follow: &Follows, below: Option<Place>, helper: &mut Helper) -> bool {
        let area = self.area;
        let desk = below.filter(|_| !self.hidden);
        // Does the desktop's picture move along with the wallpaper?
        if let (Some(w), Some(f)) = (self.wall, desk.and_then(|d| follow.get(&d.0)?.as_ref())) {
            let was = self.along.ok;
            if let Some((q, since, frames)) = self.along_asked.take() {
                let mut q = Some(q);
                match answer(&mut q) {
                    // A picture that came meanwhile says that it does.
                    Some(px) => self
                        .along
                        .look(px.filter(|_| (since, frames) == (f.since, f.frames)), since, frames),
                    None => self.along_asked = q.map(|q| (q, since, frames)),
                }
            } else if self.along.due() {
                let q = helper.ask(move || win::grab_wallpaper(w, area));
                self.along_asked = Some((q, f.since, f.frames));
            } else if !self.along.ok {
                self.along.again(f.since, f.frames);
            }
            if was != self.along.ok {
                let how = if was {
                    "stands still, so the wallpaper is copied"
                } else {
                    "moves again"
                };
                crate::config::detail(|| format!("the desktop's picture {how}"));
            }
        }
        if let Some((q, of)) = self.copying.take() {
            let mut q = Some(q);
            match answer(&mut q) {
                Some(px) => {
                    self.took = self.copied.elapsed();
                    self.due |= self.copy.as_ref().is_none_or(|c| c.0 != of || c.1 != px);
                    self.copy = Some((of, px));
                }
                None => self.copying = q.map(|q| (q, of)),
            }
        }
        if self.needs_copies(follow, below) {
            let stale = self.copy.as_ref().is_none_or(|c| c.0 != area);
            let lively = self.active.elapsed() < Duration::from_millis(200);
            let least = Duration::from_millis(if lively { 15 } else { 33 })
                .max(if self.glance() { self.gap } else { Duration::ZERO })
                // Never more than a quarter of the time: Windows draws nothing else meanwhile.
                .max(self.took * 4);
            if self.copying.is_none() && (stale || self.copied.elapsed() > least) {
                let w = self.wall.unwrap();
                self.copied = Instant::now();
                self.copying = Some((helper.ask(move || win::grab_wallpaper(w, area)), area));
            }
            if stale {
                return false;
            }
        }
        // Windows that can't be followed are drawn now and then instead.
        let places = &self.places;
        self.drawn
            .retain(|h, _| places.iter().any(|p| p.0 == *h) && !followed(follow, *h));
        for &(h, at) in places.iter().filter(|p| !followed(follow, p.0)) {
            let ask = |helper: &mut Helper| Some(helper.ask(move || win::window_part(h, area)));
            let d = self.drawn.entry(h).or_insert_with(|| Drawn {
                asked: Instant::now(),
                at,
                coming: ask(helper),
                px: None,
                known: false,
            });
            if let Some(px) = answer(&mut d.coming) {
                self.due |= !d.known || d.px != px;
                (d.px, d.known) = (px, true);
            }
            let old = d.asked.elapsed();
            if d.coming.is_none() && (old > Duration::from_millis(100) || d.at != at) {
                (d.asked, d.at, d.coming) = (Instant::now(), at, ask(helper));
            }
            // A program that hangs doesn't answer.
            d.known |= old > Duration::from_millis(500);
        }
        self.drawn.values().all(|d| d.known)
    }
    /// The wallpaper moves and the desktop's own picture doesn't show it.
    fn needs_copies(&self, follow: &Follows, below: Option<Place>) -> bool {
        self.wall.is_some() && !self.hidden && !(self.along.ok && below.is_some_and(|d| followed(follow, d.0)))
    }
    /// The windows that make up its picture, from the back to the front. The desktop, with the wallpaper in it, is one
    /// too.
    fn layers(&self, copies: bool, below: Option<Place>) -> Vec<Place> {
        let desk = below.filter(|_| !self.hidden && !copies);
        desk.into_iter().chain(self.places.iter().copied()).collect()
    }
    fn fetch(&mut self, dev: &Device, follow: &Follows, layers: &[Place]) -> Result<()> {
        let area = self.area;
        self.parts.retain(|h, _| layers.iter().any(|l| l.0 == *h));
        for (h, frame) in layers {
            if let Some(Some(f)) = follow.get(h) {
                self.parts.entry(*h).or_default().fetch(dev, f, area, *frame)?;
            }
        }
        Ok(())
    }
    /// None: nothing could be copied, and the picture there is does better than a black one.
    fn draw(
        &mut self,
        dev: Option<&Device>,
        follow: &Follows,
        layers: &[Place],
        copies: bool,
    ) -> Result<Option<Picture>> {
        let area = self.area;
        let mut out = self.spare.take((area.2 * area.3 * 4) as usize);
        let px = &mut Arc::get_mut(&mut out).unwrap()[..];
        let copy = self
            .copy
            .as_ref()
            .filter(|c| copies && c.0 == area)
            .and_then(|c| c.1.as_ref());
        match copy {
            Some(c) => px.copy_from_slice(c),
            None => px.fill(0),
        }
        let mut any = copy.is_some();
        for (h, frame) in layers {
            if let (true, Some(dev), Some(p)) = (followed(follow, *h), dev, self.parts.get(h)) {
                any = true;
                p.draw(dev, px, area, *frame)?;
            } else if let Some((at, part)) = self.drawn.get(h).and_then(|d| d.px.as_ref()) {
                any = true;
                win::lay_part(px, area, *at, part);
            }
        }
        if any {
            return Ok(Some(Some(out)));
        }
        self.spare.keep(out);
        // Windows lets nobody follow the desktop here: only then the still wallpaper has to do.
        Ok(self.places.is_empty().then_some(None))
    }
}

/// The windows that are followed; None for one that can't be, and is copied now and then instead.
type Follows = HashMap<isize, Option<Follow>>;
fn followed(follow: &Follows, h: isize) -> bool {
    matches!(follow.get(&h), Some(Some(f)) if f.picture.is_some())
}

/// Runs for every piece of glass that comes, until there is none left and none can come any more.
pub fn run(new: Receiver<Eye>) {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let (bell, rings) = sync_channel(1);
    BELLS.lock().unwrap().push(bell.clone());
    let mut helper = Helper {
        jobs: None,
        bell: bell.clone(),
    };
    let mut seers: Vec<Seer> = vec![];
    let (mut dev, mut broken) = (None::<Device>, None::<Instant>);
    let (mut follow, mut rest, mut missed) = (Follows::new(), Rest::default(), Missed::default());
    // The desktop's own window, which hardly ever changes.
    let mut below = None;
    let (mut used, mut fine) = (Instant::now(), Fine(false));
    loop {
        for e in new.try_iter() {
            seers.push(Seer::new(e));
            // It doesn't wait for anything else to happen first.
            let _ = bell.try_send(());
        }
        if seers.is_empty() {
            match new.recv() {
                Ok(e) => seers.push(Seer::new(e)),
                Err(_) => return,
            }
            let _ = bell.try_send(());
        }
        // Wakes up for a new picture, a moved window or another wish, and often enough for the rest.
        let down = win::mouse_down();
        fine.set(seers.iter().any(|s| s.lively(down)));
        let wait = seers.iter().map(|s| s.wait(down)).min().unwrap_or_default();
        let _ = rings.recv_timeout(wait);

        let t = Instant::now();
        let on: Vec<bool> = seers.iter_mut().map(Seer::ask).collect();
        if !on.contains(&true) {
            follow.clear();
            // What isn't shown for a while needs no graphics card either.
            if used.elapsed() > Duration::from_secs(45) {
                dev = None;
            }
            continue;
        }
        used = t;
        for s in seers.iter_mut().filter(|s| !s.off() && s.stale()) {
            s.look(t);
            below = win::desktop();
            // It may only have failed for the moment, while the desktop was starting anew.
            if let Some(d) = below
                && matches!(follow.get(&d.0), Some(None))
            {
                follow.remove(&d.0);
            }
        }
        // What stands still is known already.
        seers.retain_mut(|s| s.off() || !s.idle() || s.eye.busy.load(Ordering::Acquire) || s.give(None));
        let busy = |s: &&mut Seer| !s.idle();
        if dev.is_none()
            && broken.is_none_or(|b| b.elapsed() > Duration::from_secs(5))
            && seers.iter().any(|s| !s.idle())
        {
            match Device::new() {
                Ok(d) => dev = Some(d),
                Err(e) => {
                    broken = Some(t);
                    eprintln!("no live capture: {e}");
                }
            }
        }
        // Several pieces of glass ask for the same windows.
        let mut frames = HashMap::new();
        let mut frame = |h: isize| *frames.entry(h).or_insert_with(|| win::frame(h));
        for s in seers.iter_mut().filter(busy) {
            s.find(&mut frame, t);
        }
        // Every window that is needed, and the shortest time between two pictures that somebody wants.
        let mut needed: HashMap<isize, Duration> = HashMap::new();
        for s in seers.iter().filter(|s| !s.idle()) {
            for h in s.layers(false, below).iter().map(|p| p.0) {
                let g = needed.entry(h).or_insert(s.gap);
                *g = s.gap.min(*g);
            }
        }
        // One without a picture has nothing to keep.
        follow.retain(|h, f| needed.contains_key(h) || f.as_ref().is_some_and(|f| f.picture.is_some()));
        let have: Vec<isize> = follow.keys().copied().collect();
        let (_, back) = rest.look(&have, |h| needed.contains_key(&h), t);
        for h in back {
            if let Some(Some(f)) = follow.get_mut(&h) {
                f.asked = (t, 0);
            }
        }
        follow.retain(|h, _| needed.contains_key(h) || rest.has(*h));
        missed.0.retain(|h, _| needed.contains_key(h));
        for (h, f) in &mut follow {
            if let Some(f) = f {
                f.pace(needed.get(h).copied().unwrap_or(Rest::GAP));
            }
        }
        // Those that fill their monitor. The desktop does as well, but it never has it for itself.
        let whole: HashSet<isize> = seers
            .iter()
            .flat_map(|s| s.places.iter().filter_map(|p| Some((p, s.spot?.rect))))
            .filter(|(p, m)| win::spans(p.1, *m))
            .map(|(p, _)| p.0)
            .collect();
        let (mut fresh, mut waiting) = (HashSet::new(), HashSet::new());
        if let Some(d) = &dev {
            // Only so that theirs is a new one: nothing shows it.
            follow.retain(|h, f| !rest.has(*h) || f.as_mut().is_some_and(|f| f.pull(d).is_ok()));
            for (&h, &gap) in &needed {
                if matches!(follow.get(&h), Some(None)) && missed.due(h, t) {
                    follow.remove(&h);
                }
                let f = follow
                    .entry(h)
                    .or_insert_with(|| Follow::new(d, h, bell.clone(), gap).ok());
                let Some(x) = f else {
                    if missed.due(h, t) {
                        missed.note(h, t);
                    }
                    continue;
                };
                match x.pull(d) {
                    Ok(true) => {
                        fresh.insert(h);
                    }
                    Ok(false) => {}
                    Err(_) => {
                        *f = None;
                        missed.note(h, t);
                        continue;
                    }
                }
                // The first picture takes a moment. Windows off the screen never send one.
                if x.picture.is_none() {
                    if x.since.elapsed() >= missed.patience(h) {
                        *f = None;
                        missed.note(h, t);
                        fresh.insert(h);
                    } else if !missed.0.contains_key(&h) {
                        waiting.insert(h);
                    }
                } else {
                    if whole.contains(&h) && x.old() {
                        waiting.insert(h);
                    }
                    if missed.0.remove(&h).is_some() {
                        crate::config::detail(|| format!("{} can be followed after all", win::program_of(h)));
                    }
                }
            }
        }
        let any = |s: &Seer, of: &HashSet<isize>| s.layers(false, below).iter().any(|l| of.contains(&l.0));
        let began = Instant::now();
        // First have everything handed over, then wait for the graphics card only once.
        let (mut now, mut failed) = (vec![], false);
        for (i, s) in seers.iter_mut().enumerate().filter(|(_, s)| !s.idle()) {
            s.due |= any(s, &fresh);
            if any(s, &waiting)
                || !s.copies(&follow, below, &mut helper)
                || !s.due
                || s.eye.busy.load(Ordering::Acquire)
                || s.sent.elapsed() < s.gap
            {
                continue;
            }
            let copies = s.needs_copies(&follow, below);
            let layers = s.layers(copies, below);
            if let Some(d) = &dev {
                failed |= s.fetch(d, &follow, &layers).is_err();
            }
            s.due = false;
            now.push((i, layers, copies));
        }
        let (mut gone, mut drew) = (vec![], vec![]);
        for (i, layers, copies) in now {
            let s = &mut seers[i];
            match s.draw(dev.as_ref(), &follow, &layers, copies) {
                Ok(Some(px)) => {
                    if !s.give(px) {
                        gone.push(i);
                    }
                    #[cfg(test)]
                    if s.sent >= began
                        && let Some(Some(f)) = below.and_then(|d| follow.get(&d.0))
                    {
                        let start = ticks() - began.elapsed().as_micros() as i64 * 10;
                        LAGS.lock().unwrap().push([f.made.0, f.made.1, start, ticks()]);
                    }
                }
                Ok(None) => {}
                Err(_) => failed = true,
            }
            drew.push(i);
        }
        // They wait for each other here, so what all of them take is what counts. Not that the graphics card was busy with
        // a game: it costs nothing to wait for it, and with longer breaks on top the glass would fall behind that game.
        let waited = dev.as_ref().map_or(Duration::ZERO, |d| d.waited.take());
        let ms = began.elapsed().saturating_sub(waited).as_secs_f32() * 1000.0;
        for i in drew {
            seers[i].cost += (ms - seers[i].cost) * 0.1;
        }
        for i in gone.into_iter().rev() {
            seers.remove(i);
        }
        // The graphics card was reset, or went to sleep.
        if failed {
            follow.clear();
            dev = None;
            for s in &mut seers {
                s.parts.clear();
                s.due = true;
            }
            // A graphics card that starts anew isn't ready at once, and every attempt costs a lot.
            std::thread::sleep(Duration::from_millis(250));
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

/// Has everything drawn from now on keep the graphics card as busy as a game does; the more `load`, the longer.
#[cfg(test)]
fn heavy(dev: &Device, load: u32, wide: i32, high: i32) {
    use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile};
    use windows::core::{PCSTR, s};
    let code = format!(
        "float4 vs(uint i:SV_VertexID):SV_Position{{return float4((i>>1)*4.0-1,(i&1)*4.0-1,0,1);}}\
         float4 ps(float4 p:SV_Position):SV_Target{{float a=p.x;[loop]for(uint i=0;i<{load};i++)a=sin(a+p.y);\
         return float4(0.1+a*0.0001,0.1,0.1,1);}}"
    );
    let made = |entry: PCSTR, kind: PCSTR| unsafe {
        let mut b = None;
        let (at, len) = (code.as_ptr() as _, code.len());
        D3DCompile(at, len, None, None, None, entry, kind, 0, 0, &mut b, None).unwrap();
        let b = b.unwrap();
        std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec()
    };
    let (mut vs, mut ps) = (None, None);
    unsafe {
        let (v, p) = (made(s!("vs"), s!("vs_5_0")), made(s!("ps"), s!("ps_5_0")));
        dev.d3d.CreateVertexShader(&v, None, Some(&mut vs)).unwrap();
        dev.d3d.CreatePixelShader(&p, None, Some(&mut ps)).unwrap();
        dev.ctx.VSSetShader(vs.as_ref().unwrap(), None);
        dev.ctx.PSSetShader(ps.as_ref().unwrap(), None);
        dev.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        dev.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: wide as f32,
            Height: high as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]));
    }
}

/// A game that nobody sees: it keeps the graphics card busy until this is dropped, and tells how fast it went.
#[cfg(test)]
struct Game(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);
#[cfg(test)]
impl Game {
    fn new(load: u32) -> Self {
        let on = Arc::new(AtomicBool::new(true));
        let go = on.clone();
        let work = std::thread::spawn(move || unsafe {
            let dev = Device::new().unwrap();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 1920,
                Height: 1080,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let (mut t, mut v, mut q) = (None, None, std::collections::VecDeque::new());
            dev.d3d.CreateTexture2D(&desc, None, Some(&mut t)).unwrap();
            dev.d3d
                .CreateRenderTargetView(t.as_ref().unwrap(), None, Some(&mut v))
                .unwrap();
            dev.ctx.OMSetRenderTargets(Some(&[v]), None);
            heavy(&dev, load, 1920, 1080);
            let (began, mut n) = (Instant::now(), 0);
            while go.load(Ordering::Acquire) {
                dev.ctx.Draw(3, 0);
                let mut e = None;
                let ask = D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                };
                dev.d3d.CreateQuery(&ask, Some(&mut e)).unwrap();
                let e = e.unwrap();
                dev.ctx.End(&e);
                dev.ctx.Flush();
                q.push_back(e);
                // Games prepare up to three pictures ahead.
                while q.len() > 3 {
                    let mut done = 0i32;
                    let _ = dev.ctx.GetData(&q[0], Some(&mut done as *mut _ as _), 4, 0);
                    if done != 0 {
                        q.pop_front();
                        n += 1;
                    } else {
                        std::thread::sleep(Duration::from_micros(300));
                    }
                }
            }
            println!("GAME {:.0} pictures/s", n as f32 / began.elapsed().as_secs_f32());
        });
        Self(on, Some(work))
    }
}
#[cfg(test)]
impl Drop for Game {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
        let _ = self.1.take().unwrap().join();
    }
}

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
    /// Follows for one piece of glass alone.
    fn alone(
        live: Arc<Mutex<Live>>,
        busy: Arc<AtomicBool>,
        least: Duration,
        mut send: impl FnMut(Picture, Area) -> bool + Send + 'static,
    ) {
        let (tx, rx) = channel();
        let _ = tx.send(Eye {
            live,
            busy,
            again: Default::default(),
            least,
            send: Box::new(move |px, area, _| send(px, area)),
        });
        drop(tx);
        run(rx);
    }
    /// Glass that lies over the darker top shows that as dark as it is. Shows it behind all windows for a moment.
    #[test]
    #[ignore]
    fn glass_sees_the_darker_top() {
        let at = (0, 0, 1920, 150);
        let mut top = crate::fade::Fade::new();
        let seen = Arc::new(Mutex::new(None));
        let (s, busy) = (seen.clone(), Arc::new(AtomicBool::new(false)));
        let live = Arc::new(Mutex::new(Live::Wallpaper(at)));
        let (l, b) = (live.clone(), busy.clone());
        std::thread::spawn(move || {
            alone(l, b.clone(), Duration::ZERO, move |px, _| {
                *s.lock().unwrap() = px;
                b.store(false, Ordering::Release);
                true
            })
        });
        let pump = || {
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(900) {
                use windows::Win32::UI::WindowsAndMessaging::*;
                let mut m = MSG::default();
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&m) };
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let light = |px: &[u8]| px[..1920 * 4 * 4].chunks_exact(4).map(|p| p[1] as u64).sum::<u64>() / (1920 * 4);
        pump();
        let plain = seen.lock().unwrap().as_ref().map(|p| light(p));
        top.show(at, 1.0, 30.0, 3.0, 0.0, None, &[]);
        *live.lock().unwrap() = Live::Wallpaper(at).above_wallpaper(top.place().unwrap());
        moved();
        pump();
        let dark = seen.lock().unwrap().as_ref().map(|p| light(p));
        println!("GLASS sees {plain:?} without the darker top and {dark:?} with it");
        *live.lock().unwrap() = Live::Off;
    }
    #[test]
    fn buffers_are_used_again_once_nobody_looks_at_them() {
        let mut s = Spare::default();
        let a = s.take(8);
        let (at, shown) = (a.as_ptr(), a.clone());
        s.keep(a);
        // It is still shown, so there is another one.
        let b = s.take(8);
        assert_ne!(b.as_ptr(), at);
        drop(shown);
        assert_eq!(s.take(8).as_ptr(), at);
        s.keep(b);
        assert!(s.take(4).len() == 4 && s.0.is_empty());
    }
    #[test]
    fn only_what_the_window_has_is_shown() {
        let area = (100, 100, 50, 20);
        assert_eq!(shown(area, (90, 90, 120, 110), (30, 20)), Some((100, 100, 120, 110)));
        // Its picture is still the smaller one from before.
        assert_eq!(shown(area, (90, 90, 200, 200), (30, 15)), Some((100, 100, 120, 105)));
        assert_eq!(shown(area, (0, 0, 100, 200), (100, 200)), None);
    }
    #[test]
    fn it_knows_where_the_windows_are() {
        let (area, t) = ((0, 900, 1920, 180), Instant::now());
        let mut s = Seer::new(Eye {
            live: Default::default(),
            busy: Default::default(),
            again: Default::default(),
            least: Duration::ZERO,
            send: Box::new(|_, _, _| true),
        });
        let (desk, a, b, c) = (Some((1, (0, 0, 1920, 1080))), 0x7FFF_0001, 0x7FFF_0002, 0x7FFF_0003);
        let ids = |s: &Seer, copies| s.layers(copies, desk).iter().map(|l| l.0).collect::<Vec<_>>();
        s.want = Live::Windows(area, vec![(a, area), (b, area), (c, area)]);
        s.area = area;
        // One is minimized, one is above the area.
        s.due = false;
        s.find(
            &mut |h| {
                [(a, (10, 800, 500, 1000)), (b, (0, 0, 1920, 900))]
                    .iter()
                    .find(|w| w.0 == h)
                    .map(|w| w.1)
            },
            t,
        );
        assert!(s.due && !s.hidden && ids(&s, false) == [1, a] && ids(&s, true) == [a]);
        // Nothing moved, then it did.
        s.due = false;
        s.find(&mut |h| (h == a).then_some((10, 800, 500, 1000)), t);
        assert!(!s.due);
        s.find(&mut |h| (h == a).then_some((12, 800, 502, 1000)), t);
        assert!(s.due && s.places == [(a, (12, 800, 502, 1000))]);
        // One in front hides the desktop and whatever is below it, but not what is above.
        s.find(
            &mut |h| {
                Some(if h == b {
                    (0, 0, 1920, 1080)
                } else {
                    (10, 800, 500, 1000)
                })
            },
            t,
        );
        assert!(s.hidden && ids(&s, false) == [b, c]);
    }
    #[test]
    fn nothing_to_show_wakes_it_rarely() {
        let mut s = Seer::new(Eye {
            live: Arc::new(Mutex::new(Live::Off)),
            busy: Default::default(),
            again: Default::default(),
            least: Duration::ZERO,
            send: Box::new(|_, _, _| true),
        });
        assert!(!s.ask() && !s.lively(true) && s.wait(true) == Duration::from_millis(500));
        // A wallpaper that stands still is known once, and one that moves is glanced at.
        *s.eye.live.lock().unwrap() = Live::Glance((0, 0, 100, 30));
        assert!(s.ask() && !s.idle());
        (s.looked, s.wall) = (Some(Instant::now()), None);
        assert!(s.idle());
        s.wall = Some(5);
        assert!(!s.idle() && !s.lively(true));
        // While something is shown it notices a window that moves in time.
        *s.eye.live.lock().unwrap() = Live::Wallpaper((0, 0, 100, 30));
        assert!(s.ask() && s.looked.is_none() && s.wait(false) <= Duration::from_millis(8));
    }
    #[test]
    fn slow_work_is_done_elsewhere() {
        let (bell, rings) = sync_channel(1);
        let mut h = Helper { jobs: None, bell };
        let mut q = Some(h.ask(|| Some(std::thread::current().id())));
        rings.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(answer(&mut q).unwrap(), Some(std::thread::current().id()));
        assert!(q.is_none() && answer(&mut q).is_none());
        // Work that fails counts as nothing.
        let (tx, rx) = channel::<Option<u8>>();
        drop(tx);
        assert_eq!(answer(&mut Some(rx)), Some(None));
    }
    #[test]
    fn a_window_without_a_picture_gets_another_try() {
        let (mut m, t) = (Missed::default(), Instant::now());
        let ms = |n| t + Duration::from_millis(n);
        assert!(m.due(7, t) && m.patience(7) < Duration::from_millis(500));
        m.note(7, t);
        assert!(!m.due(7, ms(400)) && m.due(7, ms(500)) && m.due(8, t));
        // Never given up, but not asked all the time either.
        for _ in 0..40 {
            m.note(7, t);
        }
        assert!(!m.due(7, ms(4900)) && m.due(7, ms(5000)));
    }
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
            alone(l, b.clone(), Duration::ZERO, move |_, _| {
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
            alone(live, busy, Duration::ZERO, move |_, _| {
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
    /// Windows come and go all day, and each one is followed for a while.
    #[test]
    #[ignore]
    fn following_many_windows_takes_no_memory_for_good() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let (dev, desk) = (Device::new().unwrap(), win::desktop().unwrap().0);
        let mut first = 0;
        for i in 0..=120 {
            let mut f = Follow::quietly(&dev, desk).unwrap();
            let t = Instant::now();
            while f.picture.is_none() && t.elapsed() < Duration::from_millis(400) {
                let _ = f.pull(&dev);
                std::thread::sleep(Duration::from_millis(2));
            }
            drop(f);
            if i % 20 == 0 {
                let now = win::memory() / 1024;
                println!("KEPT after {i} windows: {now} MB");
                if i == 20 {
                    first = now;
                }
            }
        }
        assert!(win::memory() / 1024 < first + 20);
    }
    /// Windows gives pictures of those too that are in no list of apps, such as a page an app lays over its window. All of
    /// these are off the screen, where Windows lets them paint nothing.
    #[test]
    #[ignore]
    fn windows_of_every_kind_can_be_followed() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::w;
        let make = |ex, owner| unsafe {
            let (x, y, w, h) = (-9100, 50, 800, 600);
            let style = WS_POPUP | WS_VISIBLE;
            CreateWindowExW(
                ex | WS_EX_NOACTIVATE,
                w!("Static"),
                w!(""),
                style,
                x,
                y,
                w,
                h,
                owner,
                None,
                None,
                None,
            )
            .unwrap()
        };
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let main = make(WS_EX_APPWINDOW, None);
        let dev = Device::new().unwrap();
        for (ex, owner) in [
            (WS_EX_TOOLWINDOW, None),
            (WINDOW_EX_STYLE(0), Some(main)),
            (WS_EX_TOOLWINDOW, Some(main)),
        ] {
            let h = make(ex, owner);
            assert!(win::is_piece(h));
            let mut f = Follow::quietly(&dev, h.0 as isize).unwrap();
            let t = Instant::now();
            while f.picture.is_none() && t.elapsed() < Duration::from_secs(2) {
                let _ = f.pull(&dev);
                std::thread::sleep(Duration::from_millis(3));
            }
            assert_eq!(f.size(), (800, 600));
        }
        // What clicks go through has nothing behind it covered.
        assert!(!win::is_piece(make(WS_EX_TRANSPARENT | WS_EX_LAYERED, Some(main))));
        assert!(!win::is_piece(make(WS_EX_TOPMOST, None)));
    }
    /// What is put together for glass over most of the screen, against what the monitor shows there. Shows nothing.
    #[test]
    #[ignore]
    fn the_same_as_on_the_screen() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let area = (0, 40, 1920, 900);
        let (apps, pieces) = win::list_all(&[], &mut HashMap::new());
        let mut all: Vec<_> = apps
            .into_iter()
            .filter_map(|w| Some((w.z, w.hwnd, w.frame?)))
            .chain(pieces.into_iter().map(|p| (p.z, p.hwnd, p.frame)))
            .collect();
        all.sort_by_key(|w| std::cmp::Reverse(w.0));
        let windows: Vec<Place> = all.iter().map(|w| (w.1, w.2)).collect();
        let (tx, rx) = channel();
        let busy = Arc::new(AtomicBool::new(false));
        let (live, b) = (Arc::new(Mutex::new(Live::Windows(area, windows.clone()))), busy.clone());
        std::thread::spawn(move || {
            alone(live, busy, Duration::ZERO, move |px, _| {
                b.store(false, Ordering::Release);
                tx.send(px).is_ok()
            })
        });
        let dev = Device::new().unwrap();
        let monitor = unsafe {
            use windows::Win32::{Foundation::POINT, Graphics::Gdi::*};
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut f = Follow::monitor(&dev, monitor).unwrap();
        let (from, mut ours, mut part) = (Instant::now(), None, Part::default());
        while from.elapsed() < Duration::from_secs(2) {
            f.pull(&dev).unwrap();
            ours = rx.recv_timeout(Duration::from_millis(5)).ok().flatten().or(ours);
        }
        let screen = (0, 0, f.size().0, f.size().1);
        let mut real = vec![0u8; (area.2 * area.3 * 4) as usize];
        part.fetch(&dev, &f, area, screen).unwrap();
        part.draw(&dev, &mut real, area, screen).unwrap();
        let ours = ours.expect("no picture");
        let same = ours
            .chunks_exact(4)
            .zip(real.chunks_exact(4))
            .filter(|(a, b)| (0..3).all(|i| a[i].abs_diff(b[i]) <= 12))
            .count() as f32
            / (area.2 * area.3) as f32;
        println!("SCREEN {} windows, {:.1}% the same", windows.len(), same * 100.0);
        assert!(same > 0.85);
    }
    /// What following the wallpaper costs for a bar, the darker strip behind it and a dock; shows nothing.
    #[test]
    #[ignore]
    fn what_the_glass_costs() {
        use std::sync::atomic::AtomicUsize;
        let spent = || {
            use windows::Win32::{Foundation::FILETIME, System::Threading::*};
            let mut t = [FILETIME::default(); 4];
            let [a, b, k, u] = &mut t;
            unsafe { GetProcessTimes(GetCurrentProcess(), a, b, k, u) }.unwrap();
            let ms = |f: &FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 10_000.0;
            ms(k) + ms(u)
        };
        let from = win::memory();
        let (tx, rx) = channel();
        std::thread::spawn(move || run(rx));
        let counts: Vec<_> = [((0, 0, 1920, 34), 0), ((0, 0, 1920, 80), 31), ((0, 958, 1920, 122), 0)]
            .into_iter()
            .map(|(area, least)| {
                let (n, busy) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
                let (c, b) = (n.clone(), busy.clone());
                let _ = tx.send(Eye {
                    live: Arc::new(Mutex::new(Live::Wallpaper(area))),
                    busy,
                    again: Default::default(),
                    least: Duration::from_millis(least),
                    send: Box::new(move |_, _, _| {
                        b.store(false, Ordering::Release);
                        c.fetch_add(1, Ordering::Relaxed);
                        true
                    }),
                });
                n
            })
            .collect();
        std::thread::sleep(Duration::from_secs(4));
        for _ in 0..3 {
            let (t, ms) = (Instant::now(), spent());
            counts.iter().for_each(|c| c.store(0, Ordering::Relaxed));
            std::thread::sleep(Duration::from_secs(6));
            let secs = t.elapsed().as_secs_f64();
            let n: Vec<_> = counts
                .iter()
                .map(|c| (c.load(Ordering::Relaxed) as f64 / secs).round())
                .collect();
            println!(
                "COST {:.1}% of a core, {n:?} pictures a second, {} MB",
                (spent() - ms) / secs / 10.0,
                (win::memory() - from) / 1024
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
            alone(l, b.clone(), Duration::ZERO, move |px, _| {
                b.store(false, Ordering::Release);
                tx.send(px).is_ok()
            })
        });
        // The colour at a place in the picture: 1 red, 2 blue, 0 something else.
        let at = |px: &Picture, x: i32| {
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
        let _game = std::env::var("LOAD").ok().map(|l| Game::new(l.parse().unwrap()));
        let area = (0, 870, 1920, 122);
        let id = h.0 as isize;
        let live = Arc::new(Mutex::new(Live::Windows(area, vec![(id, win::frame(id).unwrap())])));
        let busy = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let b = busy.clone();
        std::thread::spawn(move || {
            alone(live, b.clone(), Duration::ZERO, move |px, _| {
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

    /// The same kind of window under the mac larp that runs, with real Alt + Tabs, filmed. It slowly gets brighter, so
    /// that an old picture of it shows. Takes about twelve seconds and the keyboard; the film goes to FILM.
    #[test]
    #[ignore]
    fn switching_away_from_a_game() {
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::Win32::Graphics::Dxgi::*;
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let (wide, high) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let game = CreateWindowExW(
                WS_EX_APPWINDOW,
                windows::core::w!("STATIC"),
                windows::core::w!("Test game"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                wide,
                high,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let (h, on, began) = (game.0 as isize, Arc::new(AtomicBool::new(true)), Instant::now());
            let go = on.clone();
            let load: u32 = std::env::var("LOAD").ok().and_then(|l| l.parse().ok()).unwrap_or(1600);
            let work = std::thread::spawn(move || {
                let dev = Device::new().unwrap();
                let f: IDXGIFactory2 = CreateDXGIFactory1().unwrap();
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: wide as u32,
                    Height: high as u32,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 3,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32,
                    ..Default::default()
                };
                let chain = f
                    .CreateSwapChainForHwnd(&dev.d3d, win::hwnd(h), &desc, None, None)
                    .unwrap();
                heavy(&dev, load, wide, high);
                while go.load(Ordering::Acquire) {
                    let t: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
                    let mut v = None;
                    dev.d3d.CreateRenderTargetView(&t, None, Some(&mut v)).unwrap();
                    // From light to very light and back, so that it is never as it was when one switched the last time.
                    let g = 0.8 - 0.18 * (began.elapsed().as_secs_f32() * 1.283).cos();
                    let v = v.unwrap();
                    dev.ctx.OMSetRenderTargets(Some(&[Some(v.clone())]), None);
                    dev.ctx.Draw(3, 0);
                    dev.ctx.ClearRenderTargetView(&v, &[g, g, g, 1.0]);
                    drop((v, t));
                    let _ = chain.Present(0, DXGI_PRESENT_ALLOW_TEARING);
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let pump = |ms: u64| {
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(ms) {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(Duration::from_millis(3));
                }
            };
            let press = |k: VIRTUAL_KEY, up: bool| {
                let i = INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: k,
                            dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                            ..Default::default()
                        },
                    },
                };
                SendInput(&[i], size_of::<INPUT>() as i32);
            };
            pump(100);
            SwitchToThisWindow(game, true);
            pump(2000);
            let front = GetForegroundWindow() == game;
            println!("in front: {front}");
            if front {
                let film = film();
                let from = Instant::now();
                pump(300);
                for n in 0..6 {
                    println!("SWITCH {n} at {} ms", from.elapsed().as_millis());
                    press(VK_MENU, false);
                    pump(30);
                    press(VK_TAB, false);
                    pump(30);
                    press(VK_TAB, true);
                    pump(60);
                    press(VK_MENU, true);
                    pump(1100);
                    println!("  the game is in front: {}", GetForegroundWindow() == game);
                }
                let mut out = vec![];
                for (t, px) in film.stop(from) {
                    out.extend(t.to_le_bytes());
                    out.extend(px);
                }
                std::fs::write(std::env::var("FILM").unwrap(), out).unwrap();
            }
            on.store(false, Ordering::Release);
            work.join().unwrap();
            let _ = DestroyWindow(game);
        }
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
