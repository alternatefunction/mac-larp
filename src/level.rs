// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What shows how loud or bright it is now, in place of Windows' own popup. The volume keys are ours, so Windows
//! never hears of them and has nothing to show; a popup it shows for other reasons is hidden, and ours comes instead.
use crate::config::LevelCfg;
use crate::dock::Shared;
use crate::float::Float;
use crate::gpu::{self, Gpu};
use crate::win;
use crate::worker::Event;
use egui::{Align2, Rect, pos2, vec2};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{HANDLE, HWND, RECT};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

/// What Windows changes with one press.
const STEP: f32 = 0.02;
/// The brightness of a laptop's display among the power settings.
const BRIGHTNESS: windows::core::GUID = windows::core::GUID::from_u128(0xaded5e82_b909_4619_9949_f5d71dac0bcb);
const SIZE: egui::Vec2 = vec2(268.0, 62.0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Up,
    Down,
    Mute,
}
#[derive(Clone, PartialEq, Debug)]
pub struct Level {
    /// What it is the level of, such as the speakers; None for the brightness.
    pub device: Option<String>,
    pub value: f32,
    pub muted: bool,
    /// It was at its end already.
    pub end: bool,
}

enum Do {
    Press(Key),
    /// Windows showed its popup; which one, only what changed last can tell.
    Look,
}
static TO: OnceLock<Sender<Do>> = OnceLock::new();
/// Ours shows, and Windows' popup is hidden.
static ON: AtomicBool = AtomicBool::new(false);
static PROXY: OnceLock<EventLoopProxy<Event>> = OnceLock::new();
/// When the brightness was last told of, and when we changed it ourselves.
static BRIGHT: Mutex<(Option<Instant>, Option<Instant>)> = Mutex::new((None, None));

/// A volume key was pressed. Returns false if nobody is there to listen, so that Windows does it.
pub fn press(k: Key) -> bool {
    TO.get().is_some_and(|t| t.send(Do::Press(k)).is_ok())
}
/// Our own slider or the dimmed display changes the brightness; that needs no popup.
pub fn ours() {
    BRIGHT.lock().unwrap().1 = Some(Instant::now());
}

/// Follows the setting. The first time it is on, it starts listening.
pub fn set(proxy: &EventLoopProxy<Event>, on: bool) {
    ON.store(on, Relaxed);
    if !on || win::AWAY != 0 || TO.get().is_some() {
        return;
    }
    let (tx, rx) = channel();
    let _ = (PROXY.set(proxy.clone()), TO.set(tx));
    let _ = std::thread::Builder::new().name("volume".into()).spawn(move || run(rx));
    unsafe {
        let how: &'static _ = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(on_brightness),
            Context: std::ptr::null_mut(),
        }));
        let mut h = std::ptr::null_mut();
        let _ = PowerSettingRegisterNotification(
            &BRIGHTNESS,
            DEVICE_NOTIFY_CALLBACK,
            HANDLE(how as *const _ as *mut c_void),
            &mut h,
        );
    }
}
fn tell(l: Level) {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(Event::Level(l));
    }
}

/// The display of a laptop has another brightness. The first call only says what it is.
unsafe extern "system" fn on_brightness(_: *const c_void, what: u32, data: *const c_void) -> u32 {
    static KNOWN: AtomicBool = AtomicBool::new(false);
    if what != PBT_POWERSETTINGCHANGE || data.is_null() {
        return 0;
    }
    let s = unsafe { &*(data as *const POWERBROADCAST_SETTING) };
    if s.PowerSetting != BRIGHTNESS || s.DataLength < 4 {
        return 0;
    }
    let now = unsafe { (s.Data.as_ptr() as *const u32).read_unaligned() }.min(100);
    let by_us = {
        let mut b = BRIGHT.lock().unwrap();
        b.0 = Some(Instant::now());
        b.1.is_some_and(|t| t.elapsed() < Duration::from_millis(1500))
    };
    if KNOWN.swap(true, Relaxed) && !by_us && ON.load(Relaxed) {
        tell(Level {
            device: None,
            value: now as f32 / 100.0,
            muted: false,
            end: now == 0 || now == 100,
        });
    }
    0
}

/// The level and whether it is silent after a key, and whether it was at its end already.
fn after(k: Key, v: f32, muted: bool) -> (f32, bool, bool) {
    // Always on whole steps, wherever a slider had left it.
    let at = (v / STEP).round();
    let to = |n: f32| (n * STEP).clamp(0.0, 1.0);
    match k {
        Key::Mute => (v, !muted, false),
        Key::Up => (to(at + 1.0), false, v >= 0.999),
        Key::Down => (to(at - 1.0), false, v <= 0.001),
    }
}
fn speakers() -> windows::core::Result<(IAudioEndpointVolume, String)> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = all.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let name = d
            .OpenPropertyStore(STGM_READ)
            .and_then(|p| p.GetValue(&PKEY_Device_FriendlyName))
            .map(|v| v.to_string())
            .unwrap_or_default();
        Ok((d.Activate(CLSCTX_ALL, None)?, short(&name)))
    }
}
/// "Speakers (Realtek(R) Audio)" is just the speakers.
fn short(name: &str) -> String {
    let n = name.split(" (").next().unwrap_or_default().trim();
    if n.is_empty() { "Sound".into() } else { n.into() }
}
fn run(rx: Receiver<Do>) {
    win::com_init();
    let mut out: Option<(IAudioEndpointVolume, String, Instant)> = None;
    while let Ok(what) = rx.recv() {
        // Another device may be the one to hear by now.
        if out.as_ref().is_none_or(|o| o.2.elapsed() > Duration::from_secs(1)) {
            out = speakers().ok().map(|(v, n)| (v, n, Instant::now()));
        }
        let Some((v, name, _)) = &out else { continue };
        let now = || unsafe { windows::core::Result::Ok((v.GetMasterVolumeLevelScalar()?, v.GetMute()?.as_bool())) };
        let Ok((was, muted)) = now() else {
            out = None;
            continue;
        };
        let (value, muted, end) = match what {
            Do::Press(k) => {
                let (to, mute, end) = after(k, was, muted);
                unsafe {
                    if to != was {
                        let _ = v.SetMasterVolumeLevelScalar(to, std::ptr::null());
                    }
                    if mute != muted {
                        let _ = v.SetMute(mute, std::ptr::null());
                    }
                }
                (to, mute, end)
            }
            Do::Look => {
                std::thread::sleep(Duration::from_millis(40));
                let just = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() < Duration::from_millis(600));
                if just(BRIGHT.lock().unwrap().0) {
                    continue;
                }
                let (v, m) = now().unwrap_or((was, muted));
                (v, m, false)
            }
        };
        tell(Level {
            device: Some(name.clone()),
            value,
            muted,
            end,
        });
    }
}

/// Whether a window of the shell is the popup for volume and brightness: a small bar in the middle at the bottom.
fn is_windows_own(class: &str, title: &str, r: (i32, i32, i32, i32), screen: (i32, i32, i32, i32), scale: f32) -> bool {
    let (w, h) = ((r.2 - r.0) as f32 / scale, (r.3 - r.1) as f32 / scale);
    let middle = (r.0 + r.2 - screen.0 - screen.2).abs() as f32 / 2.0 / scale;
    (class.starts_with("XamlExplorerHostIslandWindow") || class == "Windows.UI.Core.CoreWindow")
        && title != "Task Switching"
        && (120.0..420.0).contains(&w)
        && (30.0..140.0).contains(&h)
        && middle < 12.0
        && r.1 > (screen.1 + screen.3) / 2
}
/// A window came up. If it is Windows' popup it goes at once, and ours takes its place.
pub fn shown(h: HWND, class: &str) {
    if !ON.load(Relaxed) || win::AWAY != 0 || !(class.starts_with("Xaml") || class.starts_with("Windows.UI.Core")) {
        return;
    }
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(h, &mut r) };
    let (r, s) = ((r.left, r.top, r.right, r.bottom), win::screen());
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) } as f32 / 96.0;
    let s = (s.left, s.top, s.right, s.bottom);
    if !is_windows_own(class, &win::text(h), r, s, scale.max(1.0)) {
        return;
    }
    let exe = win::program_of(h.0 as isize).to_lowercase();
    if ["\\explorer.exe", "\\shellhost.exe", "\\shellexperiencehost.exe"]
        .iter()
        .any(|e| exe.ends_with(e))
    {
        let _ = unsafe { ShowWindowAsync(h, SW_HIDE) };
        crate::config::detail(|| "Windows' own popup came up and was hidden".into());
        if let Some(t) = TO.get() {
            let _ = t.send(Do::Look);
        }
    }
}

/// Our own.
pub struct Popup {
    pub float: Float,
    now: Option<Level>,
    /// The level as it is drawn, on its way to the real one.
    drawn: f32,
    /// How much it still gives way at its end.
    push: f32,
    since: Instant,
}
impl Popup {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize) -> Self {
        Self {
            float: Float::new(gpu, window, hwnd),
            now: None,
            drawn: 0.0,
            push: 0.0,
            since: Instant::now(),
        }
    }
    /// Shows a level with its right edge at `under`, a place in the bar. What is open at the top right already
    /// keeps its place: `left` is where that begins.
    pub fn tell(&mut self, gpu: &Gpu, sh: &Shared, l: Level, left: Option<i32>, under: Option<i32>) {
        let c: &LevelCfg = &sh.cfg.level;
        if !c.enabled {
            return;
        }
        let same = self
            .now
            .as_ref()
            .is_some_and(|n| n.device.is_none() == l.device.is_none());
        if !same || !self.float.open {
            self.drawn = if l.muted { 0.0 } else { l.value };
            self.push = 0.0;
        }
        if l.end && !sh.cfg.reduce_motion {
            self.push = 1.0;
        }
        (self.now, self.since) = (Some(l), Instant::now());
        self.float.dirty = true;
        if self.float.open {
            return;
        }
        let (w, scr) = (win::scale(&self.float.window) as f32, win::screen());
        self.float.scale = w * sh.cfg.popups / 0.9;
        self.float.pace = 2.0;
        let s = self.float.scale;
        let bar = if sh.cfg.bar.enabled && !sh.cleared() {
            sh.cfg.bar.height * w
        } else {
            0.0
        };
        let right = left.unwrap_or(scr.right) - (10.0 * w) as i32;
        let right = under.map_or(right, |u| u.min(right));
        let x = (right - (SIZE.x * s) as i32).max(scr.left);
        self.float
            .show(gpu, sh, (x, scr.top + (bar + 10.0 * w) as i32), SIZE, SIZE);
        self.draw(gpu);
        self.float.appear();
        // It is only there to be seen.
        win::let_through(self.float.hwnd, true);
    }
    /// True while anything moves.
    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32) -> bool {
        if self.float.open && self.since.elapsed().as_secs_f32() > sh.cfg.level.seconds {
            self.float.fade_out();
        }
        if !self.float.open && !self.float.fading() {
            return false;
        }
        let to = self.now.as_ref().map_or(0.0, |n| if n.muted { 0.0 } else { n.value });
        let (was, pushed) = (self.drawn, self.push);
        if sh.cfg.reduce_motion {
            self.drawn = to;
        } else {
            (self.drawn, self.push) = (glide(self.drawn, to, dt), glide(self.push, 0.0, dt * 0.6));
        }
        self.float.dirty |= self.drawn != was || self.push != pushed;
        if self.float.step(dt) || self.float.dirty {
            self.draw(gpu);
        }
        true
    }
    fn draw(&mut self, gpu: &Gpu) {
        let Some(l) = &self.now else { return };
        let (fade, ink, pane) = (self.float.fade(), self.float.ink(), self.float.pane());
        let (v, push) = (self.drawn, self.push);
        self.float.paint(gpu, |p| {
            let pale = |a: f32| ink.gamma_multiply(a * fade);
            let line = pane.top() + 20.0;
            let shown = if l.muted {
                "Muted".into()
            } else {
                format!("{}%", (l.value * 100.0).round())
            };
            let n = p.layout_no_wrap(shown, gpu::font(11.0), pale(0.6));
            let mut job = egui::text::LayoutJob::simple_singleline(
                l.device.clone().unwrap_or("Display".into()),
                gpu::bold(12.5),
                pale(1.0),
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(pane.width() - 44.0 - n.size().x);
            let name = p.layout_job(job);
            p.galley(pos2(pane.left() + 17.0, line - name.size().y / 2.0), name, ink);
            p.galley(pos2(pane.right() - 17.0 - n.size().x, line - n.size().y / 2.0), n, ink);
            let y = pane.top() + 42.0;
            let (small, large) = match l.device {
                Some(_) => (crate::bar::speaker(v, l.muted), "\u{E995}"),
                None => ("\u{EC8A}", "\u{E706}"),
            };
            let icon = |x: f32, g: &str, size: f32, a: f32| {
                p.text(pos2(x, y), Align2::CENTER_CENTER, g, gpu::icons(size), pale(a));
            };
            icon(pane.left() + 24.0, small, 14.0, 0.95);
            icon(pane.right() - 24.0, large, 14.0, if l.muted { 0.35 } else { 0.95 });
            // The track gets longer and thinner where one pushes against its end.
            let (a, b) = (pane.left() + 40.0, pane.right() - 40.0);
            let (out, high) = (push * 4.0, 6.0 - push * 1.5);
            let (a, b) = if v < 0.5 { (a - out, b) } else { (a, b + out) };
            let track = Rect::from_min_max(pos2(a, y - high / 2.0), pos2(b, y + high / 2.0));
            p.rect_filled(track, high / 2.0, pale(0.2));
            let mut full = track;
            full.max.x = a + (b - a) * v.clamp(0.0, 1.0);
            if full.width() > 0.0 {
                // Cut off from the round track, so that it is round at its start however short it is.
                p.with_clip_rect(full.expand2(vec2(0.0, 1.0)))
                    .rect_filled(track, high / 2.0, pale(1.0));
            }
        });
    }
    #[cfg(feature = "offscreen")]
    pub fn drawn(&self) -> f32 {
        self.drawn
    }
}
/// A part of the way, by the time that has passed; the last bit is taken at once.
fn glide(from: f32, to: f32, dt: f32) -> f32 {
    let v = to + (from - to) * (-dt * 24.0).exp();
    if (v - to).abs() < 0.001 { to } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_move_it_by_whole_steps_and_stop_at_the_ends() {
        let near = |a: (f32, bool, bool), b: (f32, bool, bool)| (a.0 - b.0).abs() < 0.001 && (a.1, a.2) == (b.1, b.2);
        assert!(near(after(Key::Up, 0.5, false), (0.52, false, false)));
        assert!(near(after(Key::Down, 0.507, false), (0.48, false, false)));
        assert!(near(after(Key::Up, 1.0, false), (1.0, false, true)));
        assert!(near(after(Key::Down, 0.0, false), (0.0, false, true)));
        // Silent, a key makes it heard again.
        assert!(near(after(Key::Up, 0.3, true), (0.32, false, false)));
        assert!(near(after(Key::Mute, 0.37, false), (0.37, true, false)));
        assert!(near(after(Key::Mute, 0.37, true), (0.37, false, false)));
    }
    #[test]
    fn it_glides_alike_at_any_refresh_rate() {
        let at = |hz: f32| (0..(hz * 0.1) as usize).fold(0.0, |v, _| glide(v, 1.0, 1.0 / hz));
        assert!((at(60.0) - at(240.0)).abs() < 0.02 && at(60.0) > 0.85);
        assert_eq!((0..60).fold(0.2, |v, _| glide(v, 0.7, 1.0 / 60.0)), 0.7);
    }
    #[test]
    fn only_that_popup_of_windows_goes() {
        let s = (0, 0, 1920, 1080);
        let own = |class: &str, title: &str, r| is_windows_own(class, title, r, s, 1.0);
        let x = "XamlExplorerHostIslandWindow";
        assert!(own(x, "", (860, 960, 1060, 1010)));
        assert!(!own(x, "Task Switching", (860, 960, 1060, 1010)));
        assert!(!own(x, "", (0, 30, 1920, 1080)) && !own(x, "", (1524, 900, 1910, 1030)));
        assert!(!own(x, "", (860, 60, 1060, 110)) && !own("CabinetWClass", "", (860, 960, 1060, 1010)));
    }
    #[test]
    fn devices_have_short_names() {
        assert_eq!(short("Speakers (Realtek(R) Audio)"), "Speakers");
        assert_eq!((short("AirPods"), short("")), ("AirPods".into(), "Sound".into()));
    }
}
