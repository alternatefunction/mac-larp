//! What the Control Center switches and shows: radios, brightness, sound, media, notifications.
//! Everything runs on one background thread, because Windows can take its time with any of it.
use crate::win;
use crate::worker::Event;
use egui::ColorImage;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Sessions,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
};
use windows::Media::MediaPlaybackAutoRepeatMode as RepeatMode;
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Storage::Streams::DataReader;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Result, w};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Default, PartialEq)]
pub struct State {
    /// None where the PC has no such radio.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub network: Option<String>,
    /// Do not disturb.
    pub focus: Option<bool>,
    pub brightness: Option<f32>,
    /// The brightness from before the display was dimmed.
    pub dim: Option<f32>,
    pub volume: Option<(f32, bool)>,
    /// The microphone is muted.
    pub mic: Option<bool>,
    pub awake: bool,
    pub media: Option<Media>,
    /// The player picked by hand; None follows Windows.
    pub player: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Repeat {
    Off,
    All,
    One,
}
#[derive(Clone, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Small and large cover.
    pub art: Option<[Arc<ColorImage>; 2]>,
    /// App ids of the player shown and of everything that has something to play.
    pub id: String,
    pub players: Vec<String>,
    /// Zero when the player doesn't say.
    pub length: Duration,
    /// Where it was, and when that was.
    pub at: (Duration, Instant),
    pub seek: bool,
    pub next: bool,
    pub previous: bool,
    /// None where the player has no such thing.
    pub shuffle: Option<bool>,
    pub repeat: Option<Repeat>,
    /// Looks at the cover left to take: players often send the new one late.
    pub looks: u8,
}
impl Media {
    pub fn position(&self) -> Duration {
        (self.at.0
            + if self.playing {
                self.at.1.elapsed()
            } else {
                Duration::ZERO
            })
        .min(self.length)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// The Control Center opened or closed; nothing is polled while it is closed.
    Watch(bool),
    Wifi(bool),
    Bluetooth(bool),
    Focus(bool),
    Brightness(f32),
    /// Dims the display to this, or undoes it, in so many seconds.
    Dim(Option<f32>, f32),
    Volume(f32),
    Mute(bool),
    Mic(bool),
    Awake(bool),
    Dark(bool),
    Play(bool),
    Next,
    Previous,
    Seek(Duration),
    Shuffle(bool),
    Repeat(Repeat),
    Player(String),
}

pub fn start(proxy: EventLoopProxy<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    std::thread::spawn(move || run(proxy, rx));
    tx
}

fn run(proxy: EventLoopProxy<Event>, rx: Receiver<Cmd>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    // After a media button, its result is looked for more often.
    let (mut s, mut watching, mut soon) = (State::default(), false, 0);
    let (mut fade, mut looked): (Option<Fade>, _) = (None, Instant::now());
    if win::AWAY == 0 {
        s.dim = before_dim();
    }
    loop {
        // Between two steps of a fade.
        let first = if fade.is_some() {
            rx.recv_timeout(Duration::from_millis(12))
        } else if watching {
            rx.recv_timeout(Duration::from_millis(if soon > 0 { 200 } else { 700 }))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        if first == Err(RecvTimeoutError::Disconnected) {
            return;
        }
        let mut todo: Vec<Cmd> = first.into_iter().chain(rx.try_iter()).collect();
        // A dragged slider sends many values; only the newest of each matters.
        for i in (0..todo.len()).rev() {
            if matches!(todo[i], Cmd::Brightness(_) | Cmd::Volume(_))
                && todo[i + 1..]
                    .iter()
                    .any(|c| std::mem::discriminant(c) == std::mem::discriminant(&todo[i]))
            {
                todo.remove(i);
            }
        }
        if fade.as_mut().is_some_and(|f| !f.step()) {
            fade = None;
        }
        if todo.is_empty() && fade.is_some() && (!watching || looked.elapsed().as_millis() < 700) {
            continue;
        }
        looked = Instant::now();
        let (mut fresh, only_media) = (false, todo.is_empty() && soon > 0);
        soon = if soon > 0 { soon - 1 } else { 0 };
        for c in todo {
            if let Cmd::Watch(on) = c {
                fresh |= on;
                watching = on;
                if !on {
                    s.player = None;
                }
                continue;
            }
            if matches!(
                c,
                Cmd::Play(_)
                    | Cmd::Next
                    | Cmd::Previous
                    | Cmd::Seek(_)
                    | Cmd::Shuffle(_)
                    | Cmd::Repeat(_)
                    | Cmd::Player(_)
            ) {
                soon = 8;
            }
            // Test builds only pretend, so they never change this PC.
            if win::AWAY != 0 {
                println!("would do {c:?}");
                pretend(&mut s, &c);
            } else if let Err(e) = apply(&c, &mut s, &mut fade) {
                eprintln!("{c:?} failed: {e}");
            }
        }
        if watching && (win::AWAY == 0 || fresh) {
            if only_media {
                s.media = media(s.media.take(), s.player.as_deref());
            } else {
                read(&mut s, fresh && fade.is_none());
            }
        }
        if proxy.send_event(Event::Controls(s.clone())).is_err() {
            return;
        }
    }
}

/// The brightness to go back to is kept in a file, so it is known even after a crash.
fn dim_file() -> std::path::PathBuf {
    crate::config::path().with_file_name("dim.txt")
}
fn keep_dim(v: Option<f32>) {
    let _ = match v {
        Some(v) => std::fs::write(dim_file(), v.to_string()),
        None => std::fs::remove_file(dim_file()),
    };
}
fn before_dim() -> Option<f32> {
    let v: f32 = std::fs::read_to_string(dim_file()).ok()?.trim().parse().ok()?;
    // Turned up since then with the display's own buttons: nothing to go back to.
    Monitors::open().filter(|m| m.now < v && v <= 1.0).map(|_| v)
}
static LEAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Quitting takes the dimming back. The helper does it if we were ended or crashed.
pub fn undim() {
    if win::AWAY != 0 || !dim_file().exists() {
        return;
    }
    // A fade still under way must not go on afterwards.
    LEAVING.store(true, std::sync::atomic::Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(30));
    let Some(m) = Monitors::open() else { return };
    if let Some(v) = before_dim() {
        m.set(v);
    }
    keep_dim(None);
}

/// What a command leads to, if it works.
pub fn pretend(s: &mut State, c: &Cmd) {
    match *c {
        Cmd::Wifi(on) => s.wifi = Some(on),
        Cmd::Bluetooth(on) => s.bluetooth = Some(on),
        Cmd::Focus(on) => s.focus = Some(on),
        Cmd::Brightness(v) => (s.brightness, s.dim) = (Some(v), None),
        // Never brighter than it is.
        Cmd::Dim(Some(v), _) => {
            if s.dim.is_none()
                && let Some(now) = s.brightness
            {
                (s.brightness, s.dim) = (Some(now.min(v)), Some(now));
            }
        }
        Cmd::Dim(None, _) => {
            if let Some(v) = s.dim.take() {
                s.brightness = Some(v);
            }
        }
        Cmd::Volume(v) => s.volume = Some((v, false)),
        Cmd::Mute(on) => s.volume = s.volume.map(|v| (v.0, on)),
        Cmd::Mic(on) => s.mic = Some(on),
        Cmd::Awake(on) => s.awake = on,
        Cmd::Play(on) => {
            if let Some(m) = s.media.as_mut().filter(|m| m.playing != on) {
                m.at = (m.position(), Instant::now());
                m.playing = on;
            }
        }
        Cmd::Seek(to) => {
            if let Some(m) = &mut s.media {
                m.at = (to, Instant::now());
            }
        }
        Cmd::Shuffle(on) => {
            if let Some(m) = &mut s.media {
                m.shuffle = Some(on);
            }
        }
        Cmd::Repeat(r) => {
            if let Some(m) = &mut s.media {
                m.repeat = Some(r);
            }
        }
        Cmd::Player(ref id) => {
            s.player = Some(id.clone());
            if let Some(m) = &mut s.media {
                m.id = id.clone();
            }
        }
        _ => {}
    }
}

pub fn read(s: &mut State, all: bool) {
    s.wifi = radio(RadioKind::WiFi)
        .and_then(|r| r.State().ok())
        .map(|x| x == RadioState::On);
    s.bluetooth = radio(RadioKind::Bluetooth)
        .and_then(|r| r.State().ok())
        .map(|x| x == RadioState::On);
    s.network = network();
    s.focus = focus();
    s.volume = endpoint(eRender)
        .and_then(|v| unsafe { Ok((v.GetMasterVolumeLevelScalar()?, v.GetMute()?.as_bool())) })
        .ok();
    s.mic = mic();
    // Asking the monitor takes a while and it rarely changes by itself.
    if all {
        s.brightness = brightness(None);
    }
    s.media = media(s.media.take(), s.player.as_deref());
}

fn apply(c: &Cmd, s: &mut State, fade: &mut Option<Fade>) -> Result<()> {
    let turn = |kind, on: bool| -> Result<()> {
        Radio::RequestAccessAsync()?.join()?;
        if let Some(r) = radio(kind) {
            r.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?
                .join()?;
        }
        Ok(())
    };
    match *c {
        Cmd::Watch(_) => {}
        Cmd::Wifi(on) => turn(RadioKind::WiFi, on)?,
        Cmd::Bluetooth(on) => turn(RadioKind::Bluetooth, on)?,
        Cmd::Focus(on) => set_focus(on)?,
        Cmd::Brightness(v) => {
            *fade = None;
            brightness(Some(v));
            (s.brightness, s.dim) = (Some(v), None);
            keep_dim(None);
        }
        Cmd::Dim(_, secs) => {
            let m = Monitors::open();
            // It may have been changed with the display's own buttons.
            if s.dim.is_none() && fade.is_none() {
                s.brightness = m.as_ref().map(|m| m.now);
            }
            pretend(s, c);
            keep_dim(s.dim);
            *fade = s.brightness.zip(m).map(|(to, m)| Fade {
                from: m.now,
                to,
                start: Instant::now(),
                secs,
                m,
                last: None,
            });
        }
        Cmd::Volume(v) => unsafe {
            let e = endpoint(eRender)?;
            e.SetMasterVolumeLevelScalar(v, std::ptr::null())?;
            if v > 0.0 {
                e.SetMute(false, std::ptr::null())?;
            }
        },
        Cmd::Mute(on) => unsafe { endpoint(eRender)?.SetMute(on, std::ptr::null())? },
        Cmd::Mic(on) => unsafe { endpoint(eCapture)?.SetMute(on, std::ptr::null())? },
        // Lasts as long as this thread, which is as long as mac larp.
        Cmd::Awake(on) => {
            unsafe {
                SetThreadExecutionState(if on {
                    ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                } else {
                    ES_CONTINUOUS
                });
            }
            s.awake = on;
        }
        Cmd::Dark(on) => dark(on),
        Cmd::Play(on) => {
            let p = session(s.player.as_deref())?.0;
            // Not a plain toggle, so a player that already did it doesn't undo it.
            if (p.GetPlaybackInfo()?.PlaybackStatus()? == Playback::Playing) != on
                && !(if on { p.TryPlayAsync() } else { p.TryPauseAsync() })?.join()?
            {
                p.TryTogglePlayPauseAsync()?.join()?;
            }
        }
        Cmd::Next => {
            session(s.player.as_deref())?.0.TrySkipNextAsync()?.join()?;
        }
        Cmd::Previous => {
            session(s.player.as_deref())?.0.TrySkipPreviousAsync()?.join()?;
        }
        Cmd::Seek(to) => {
            let p = session(s.player.as_deref())?.0;
            let start = p.GetTimelineProperties()?.StartTime()?.Duration;
            p.TryChangePlaybackPositionAsync(start + (to.as_nanos() / 100) as i64)?
                .join()?;
        }
        Cmd::Shuffle(on) => {
            session(s.player.as_deref())?
                .0
                .TryChangeShuffleActiveAsync(on)?
                .join()?;
        }
        Cmd::Repeat(r) => {
            session(s.player.as_deref())?
                .0
                .TryChangeAutoRepeatModeAsync(match r {
                    Repeat::Off => RepeatMode::None,
                    Repeat::All => RepeatMode::List,
                    Repeat::One => RepeatMode::Track,
                })?
                .join()?;
        }
        Cmd::Player(ref id) => s.player = Some(id.clone()),
    }
    Ok(())
}

fn radio(kind: RadioKind) -> Option<Radio> {
    let all = Radio::GetRadiosAsync().ok()?.join().ok()?;
    (0..all.Size().ok()?)
        .filter_map(|i| all.GetAt(i).ok())
        .find(|r| r.Kind().is_ok_and(|k| k == kind))
}

/// Name of the network in use, Wi-Fi first.
fn network() -> Option<String> {
    let all = NetworkInformation::GetConnectionProfiles().ok()?;
    let up: Vec<_> = (0..all.Size().ok()?)
        .filter_map(|i| all.GetAt(i).ok())
        .filter(|p| {
            p.GetNetworkConnectivityLevel()
                .is_ok_and(|l| l != NetworkConnectivityLevel::None)
        })
        .collect();
    let p = up
        .iter()
        .find(|p| p.IsWlanConnectionProfile().unwrap_or(false))
        .cloned()
        .or_else(|| NetworkInformation::GetInternetConnectionProfile().ok())?;
    Some(p.ProfileName().ok()?.to_string())
}

/// Whether the microphone is muted; None without one.
pub fn mic() -> Option<bool> {
    endpoint(eCapture)
        .and_then(|v| unsafe { Ok(v.GetMute()?.as_bool()) })
        .ok()
}
fn endpoint(flow: EDataFlow) -> Result<IAudioEndpointVolume> {
    unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)?
            .GetDefaultAudioEndpoint(flow, eMultimedia)?
            .Activate(CLSCTX_ALL, None)
    }
}

/// Reads the main display's brightness, or sets it, over the monitor cable (DDC/CI).
/// The displays whose brightness can be set from here.
struct Monitors {
    all: Vec<PHYSICAL_MONITOR>,
    range: Vec<(HANDLE, u32, u32)>,
    now: f32,
}
impl Monitors {
    fn open() -> Option<Self> {
        unsafe {
            let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut n = 0;
            GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
            let mut all = vec![PHYSICAL_MONITOR::default(); n as usize];
            GetPhysicalMonitorsFromHMONITOR(m, &mut all).ok()?;
            let mut out = Self {
                all,
                range: vec![],
                now: -1.0,
            };
            for p in &out.all {
                let h = { p.hPhysicalMonitor };
                let (mut lo, mut now, mut hi) = (0, 0, 0);
                if GetMonitorBrightness(h, &mut lo, &mut now, &mut hi) == 0 || hi <= lo {
                    continue;
                }
                if out.range.is_empty() {
                    out.now = (now - lo) as f32 / (hi - lo) as f32;
                }
                out.range.push((h, lo, hi));
            }
            (!out.range.is_empty()).then_some(out)
        }
    }
    fn set(&self, to: f32) {
        for &(h, lo, hi) in &self.range {
            unsafe {
                SetMonitorBrightness(h, lo + ((hi - lo) as f32 * to.clamp(0.0, 1.0)).round() as u32);
            }
        }
    }
}
impl Drop for Monitors {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyPhysicalMonitors(&self.all);
        }
    }
}
fn brightness(set: Option<f32>) -> Option<f32> {
    let m = Monitors::open()?;
    if let Some(to) = set {
        m.set(to);
    }
    Some(m.now)
}

/// The display on its way to another brightness.
struct Fade {
    from: f32,
    to: f32,
    start: Instant,
    secs: f32,
    m: Monitors,
    last: Option<f32>,
}
pub fn faded(from: f32, to: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    from + (to - from) * t * t * (3.0 - 2.0 * t)
}
impl Fade {
    /// Goes on; false once it is there. Displays take a moment for every step, so only whole percents count.
    fn step(&mut self) -> bool {
        if LEAVING.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        let t = if self.secs > 0.0 {
            self.start.elapsed().as_secs_f32() / self.secs
        } else {
            1.0
        };
        let v = if t >= 1.0 {
            self.to
        } else {
            (faded(self.from, self.to, t) * 100.0).round() / 100.0
        };
        if self.last != Some(v) {
            self.m.set(v);
            self.last = Some(v);
        }
        t < 1.0
    }
}

/// Windows' own switch for do not disturb. It has no documented way in, so every step may fail.
fn quiet<T>(f: impl FnOnce(*mut c_void, &[usize]) -> Result<T>) -> Result<T> {
    unsafe {
        let u: IUnknown = CoCreateInstance(
            &GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf),
            None,
            CLSCTX_LOCAL_SERVER,
        )?;
        let mut p = std::ptr::null_mut();
        u.query(&GUID::from_u128(0x6bff4732_81ec_4ffb_ae67_b6c1bc29631f), &mut p)
            .ok()?;
        let q = IUnknown::from_raw(p);
        f(p, std::slice::from_raw_parts(*(p as *const *const usize), 5)).inspect(|_| drop(q))
    }
}
pub fn focus() -> Option<bool> {
    quiet(|p, table| unsafe {
        let get: unsafe extern "system" fn(*mut c_void, *mut PWSTR) -> HRESULT = std::mem::transmute(table[3]);
        let mut s = PWSTR::null();
        get(p, &mut s).ok()?;
        let name = s.to_string().unwrap_or_default();
        CoTaskMemFree(Some(s.0 as _));
        Ok(!name.ends_with("Unrestricted"))
    })
    .ok()
}
fn set_focus(on: bool) -> Result<()> {
    quiet(|p, table| unsafe {
        let put: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT = std::mem::transmute(table[4]);
        put(
            p,
            if on {
                w!("Microsoft.QuietHoursProfile.PriorityOnly")
            } else {
                w!("Microsoft.QuietHoursProfile.Unrestricted")
            },
        )
        .ok()
    })
}

fn dark(on: bool) {
    let (key, light) = (
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        !on as u32,
    );
    unsafe {
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                name,
                REG_DWORD.0,
                Some(&light as *const _ as _),
                4,
            );
        }
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").0 as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
}

/// The player asked for, or else the one Windows would control, and the ids of all of them.
fn session(id: Option<&str>) -> Result<(Session, Vec<String>)> {
    let m = Sessions::RequestAsync()?.join()?;
    let (mut ids, mut found) = (vec![], None);
    for p in m.GetSessions()? {
        let name = p.SourceAppUserModelId()?.to_string();
        if Some(name.as_str()) == id {
            found = Some(p);
        }
        if !ids.contains(&name) {
            ids.push(name);
        }
    }
    Ok((
        match found {
            Some(p) => p,
            None => m.GetCurrentSession()?,
        },
        ids,
    ))
}
fn media(last: Option<Media>, id: Option<&str>) -> Option<Media> {
    let (s, players) = session(id).ok()?;
    let p = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let (title, artist, id) = (
        p.Title().ok()?.to_string(),
        p.Artist().unwrap_or_default().to_string(),
        s.SourceAppUserModelId().ok()?.to_string(),
    );
    if title.is_empty() {
        return None;
    }
    let info = s.GetPlaybackInfo().ok()?;
    let playing = info.PlaybackStatus().is_ok_and(|x| x == Playback::Playing);
    let can = info.Controls().ok()?;
    // Windows only hears about the position now and then; the rest is counted from there.
    let (mut at, mut length) = (0, 0);
    if let Ok(t) = s.GetTimelineProperties()
        && let (Ok(a), Ok(b), Ok(p), Ok(when)) = (t.StartTime(), t.EndTime(), t.Position(), t.LastUpdatedTime())
    {
        (at, length) = (p.Duration - a.Duration, (b.Duration - a.Duration).max(0));
        let rate = info.PlaybackRate().and_then(|r| r.Value()).unwrap_or(1.0);
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?
            .as_nanos() as i64
            / 100
            + 116_444_736_000_000_000;
        if playing && when.UniversalTime > 0 {
            at += ((now - when.UniversalTime).max(0) as f64 * rate) as i64;
        }
        at = at.clamp(0, length);
    }
    let ticks = |t: i64| Duration::from_nanos(t as u64 * 100);
    let last = last.filter(|m| m.title == title && m.artist == artist && m.id == id);
    let looks = last.as_ref().map_or(4, |m| m.looks.saturating_sub(1));
    let old = last.and_then(|m| m.art);
    let art = if looks == 0 {
        old
    } else {
        cover(&p.Thumbnail().ok())
            .map(|new| old.clone().filter(|o| o[0] == new[0]).unwrap_or(new))
            .or(old)
    };
    Some(Media {
        title,
        artist,
        playing,
        art,
        id,
        players,
        length: ticks(length),
        at: (ticks(at), Instant::now()),
        looks,
        seek: length > 0 && can.IsPlaybackPositionEnabled().unwrap_or(false),
        next: can.IsNextEnabled().unwrap_or(false),
        previous: can.IsPreviousEnabled().unwrap_or(false),
        shuffle: can
            .IsShuffleEnabled()
            .unwrap_or(false)
            .then(|| info.IsShuffleActive().and_then(|v| v.Value()).unwrap_or(false)),
        repeat: can
            .IsRepeatEnabled()
            .unwrap_or(false)
            .then(|| match info.AutoRepeatMode().and_then(|v| v.Value()) {
                Ok(RepeatMode::List) => Repeat::All,
                Ok(RepeatMode::Track) => Repeat::One,
                _ => Repeat::Off,
            }),
    })
}
fn cover(from: &Option<windows::Storage::Streams::IRandomAccessStreamReference>) -> Option<[Arc<ColorImage>; 2]> {
    let stream = from.as_ref()?.OpenReadAsync().ok()?.join().ok()?;
    let n = stream.Size().ok()? as u32;
    if n == 0 || n > 20_000_000 {
        return None;
    }
    let r = DataReader::CreateDataReader(&stream).ok()?;
    r.LoadAsync(n).ok()?.join().ok()?;
    let mut b = vec![0; n as usize];
    r.ReadBytes(&mut b).ok()?;
    let i = image::load_from_memory(&b).ok()?;
    Some([96, 360].map(|s| {
        Arc::new(ColorImage::from_rgb(
            [s as usize; 2],
            &i.resize_to_fill(s, s, image::imageops::FilterType::Triangle).to_rgb8(),
        ))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Reads everything, then sets each thing to what it already is, so nothing changes.
    #[test]
    #[ignore]
    fn this_pc_answers() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut s = State::default();
        let t = std::time::Instant::now();
        read(&mut s, true);
        println!(
            "wifi {:?}, bluetooth {:?}, network known {}, focus {:?}, brightness {:?}, volume {:?}, mic muted {:?}, media {:?} in {:?}",
            s.wifi,
            s.bluetooth,
            s.network.is_some(),
            s.focus,
            s.brightness,
            s.volume,
            s.mic,
            s.media.as_ref().map(|m| (m.playing, m.art.is_some())),
            t.elapsed()
        );
        let mut same = vec![];
        same.extend(s.wifi.map(Cmd::Wifi));
        same.extend(s.bluetooth.map(Cmd::Bluetooth));
        same.extend(s.focus.map(Cmd::Focus));
        same.extend(s.brightness.map(Cmd::Brightness));
        same.extend(s.mic.map(Cmd::Mic));
        if let Some((v, m)) = s.volume {
            same.push(Cmd::Volume(v));
            same.push(Cmd::Mute(m));
        }
        same.push(Cmd::Awake(false));
        for c in same {
            println!("{c:?}: {:?}", apply(&c, &mut s.clone(), &mut None));
        }
        let mut after = State::default();
        read(&mut after, true);
        if std::env::var_os("FLIP").is_some()
            && let Some(was) = s.focus
        {
            set_focus(!was).unwrap();
            let there = focus();
            set_focus(was).unwrap();
            println!("do not disturb went {was} -> {there:?} -> {:?}", focus());
            assert!(there == Some(!was) && focus() == Some(was));
        }
        assert!(
            after.wifi == s.wifi
                && after.bluetooth == s.bluetooth
                && after.focus == s.focus
                && after.volume.map(|v| v.1) == s.volume.map(|v| v.1),
            "nothing changed"
        );
    }
    /// Plays, pauses and seeks a player named by PLAYER, one that was started for this test.
    #[test]
    #[ignore]
    fn a_player_obeys() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let want = std::env::var("PLAYER").unwrap();
        let ids = session(None).unwrap().1;
        let id = ids
            .iter()
            .find(|i| i.to_lowercase().contains(&want))
            .unwrap_or_else(|| panic!("not among the {} players", ids.len()))
            .clone();
        let mut s = State {
            player: Some(id.clone()),
            ..Default::default()
        };
        let mut go = |c: Cmd| {
            let r = apply(&c, &mut s, &mut None);
            std::thread::sleep(Duration::from_millis(600));
            let m = media(None, Some(&id)).unwrap();
            println!(
                "{c:?} {r:?}: playing {}, at {:?} of {:?}, seek {}, shuffle {:?}, repeat {:?}",
                m.playing,
                m.position(),
                m.length,
                m.seek,
                m.shuffle,
                m.repeat
            );
            assert_eq!(m.id, id);
            m
        };
        assert!(!go(Cmd::Play(false)).playing);
        assert!(!go(Cmd::Play(false)).playing, "asking twice changes nothing");
        assert!(go(Cmd::Play(true)).playing);
        go(Cmd::Seek(Duration::from_secs(60)));
        std::thread::sleep(Duration::from_secs(6));
        let at = media(None, Some(&id)).unwrap().position();
        println!("later at {at:?}");
    }
    #[test]
    fn dimming_goes_back_to_where_it_was() {
        let mut s = State {
            brightness: Some(0.7),
            ..Default::default()
        };
        pretend(&mut s, &Cmd::Dim(Some(0.2), 1.0));
        pretend(&mut s, &Cmd::Dim(Some(0.2), 1.0));
        assert_eq!((s.brightness, s.dim), (Some(0.2), Some(0.7)));
        pretend(&mut s, &Cmd::Dim(None, 1.0));
        assert_eq!((s.brightness, s.dim), (Some(0.7), None));
        s.brightness = Some(0.1);
        pretend(&mut s, &Cmd::Dim(Some(0.5), 1.0));
        assert_eq!(s.brightness, Some(0.1), "never brighter");
        pretend(&mut s, &Cmd::Brightness(0.6));
        assert_eq!((s.brightness, s.dim), (Some(0.6), None));
    }
    #[test]
    fn fades_start_and_end_where_they_should() {
        assert_eq!((faded(0.7, 0.1, 0.0), faded(0.7, 0.1, 5.0)), (0.7, 0.7 + (0.1 - 0.7)));
        let v: Vec<f32> = (0..=20).map(|i| faded(0.7, 0.1, i as f32 / 20.0)).collect();
        assert!(v.windows(2).all(|w| w[1] <= w[0]));
    }
    /// Says how bright this display is, after setting it to SET if that is given.
    #[test]
    #[ignore]
    fn brightness_now() {
        if let Ok(v) = std::env::var("SET") {
            brightness(Some(v.parse().unwrap()));
            std::thread::sleep(Duration::from_millis(200));
        }
        println!("BRIGHTNESS {:.2}", brightness(None).expect("a display that can be set"));
    }
    /// Dims this display by a little for a second and goes back.
    #[test]
    #[ignore]
    fn real_fade() {
        let now = brightness(None).expect("a display that can be set");
        for to in [(now - 0.1).max(0.0), now] {
            let mut f = Fade {
                from: brightness(None).unwrap(),
                to,
                start: Instant::now(),
                secs: 1.0,
                m: Monitors::open().unwrap(),
                last: None,
            };
            let (t, mut n) = (Instant::now(), 0);
            loop {
                let l = f.last;
                let on = f.step();
                n += (l != f.last) as u32;
                if !on {
                    break;
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            drop(f);
            println!(
                "FADE to {to:.2} in {:?}, {n} steps, now {:?}",
                t.elapsed(),
                brightness(None)
            );
        }
    }
}
