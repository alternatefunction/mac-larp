// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What the Control Center switches and shows: radios, brightness, sound, media, notifications.
//! Everything runs on one background thread, because Windows can take its time with any of it.
use crate::bright::Screen;
use crate::win;
use crate::worker::Event;
use egui::ColorImage;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Sessions,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
};
use windows::Media::{MediaPlaybackAutoRepeatMode as RepeatMode, MediaPlaybackType};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, h, w};
use windows_collections::IIterable;
use winit::event_loop::EventLoopProxy;

/// Something that plays sound.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub glyph: &'static str,
    /// The one in use.
    pub on: bool,
}
#[derive(Clone, Default, PartialEq)]
pub struct State {
    /// None where the PC has no such radio.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub network: Option<String>,
    /// Do not disturb.
    pub focus: Option<bool>,
    pub brightness: Option<f32>,
    /// That of the other displays, by what Windows knows them by.
    pub others: HashMap<String, f32>,
    /// What the sound can come out of.
    pub outputs: Vec<Output>,
    /// The microphones.
    pub inputs: Vec<Output>,
    /// Which of the ways to use the displays is on, as they are in `win::Project`, and how many displays there are.
    pub project: Option<win::Project>,
    pub screens: usize,
    /// Wireless displays, those in use first.
    pub casts: Vec<Output>,
    /// Windows' power profiles.
    pub power: Vec<Output>,
    /// The brightness from before the display was dimmed.
    pub dim: Option<f32>,
    pub volume: Option<(f32, bool)>,
    /// The microphone is muted.
    pub mic: Option<bool>,
    pub awake: bool,
    pub media: Option<Media>,
    /// The player picked by hand.
    pub player: Option<String>,
    /// The player of the app in front, or of the last one that had any; None follows Windows.
    pub auto: Option<String>,
    /// The app in front, by its id.
    pub front: String,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Repeat {
    Off,
    All,
    One,
}
#[derive(Clone, PartialEq)]
pub struct Media {
    /// Empty when the player says nothing about it.
    pub title: String,
    pub artist: String,
    /// A song, not a video or anything else: its artist is worth naming.
    pub song: bool,
    /// Its cover isn't square, as those of videos are.
    pub wide: Option<bool>,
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
    /// How often its cover was looked for, and what tells that one from another.
    pub looks: u8,
    pub seen: u64,
    pub album: String,
}
impl Media {
    /// What the menu bar says of it: artist and song, or else its title, or else the name of its app.
    pub fn line(&self, app: &str) -> String {
        let clean = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let (title, artist) = (clean(&self.title), clean(&self.artist));
        // YouTube calls the channels it makes for musicians that.
        let artist = artist.strip_suffix(" - Topic").unwrap_or(&artist);
        if title.is_empty() {
            app.into()
        } else if !self.song || artist.is_empty() || title.to_lowercase().contains(&artist.to_lowercase()) {
            title
        } else {
            format!("{artist} – {title}")
        }
    }
    /// Nothing one would see in the menu bar is different.
    fn same(&self, o: &Self) -> bool {
        (&self.title, &self.artist, self.song, self.playing, &self.id, &self.art)
            == (&o.title, &o.artist, o.song, o.playing, &o.id, &o.art)
    }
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
    /// The menu bar shows what is playing, so only that is looked at now and then.
    Follow(bool),
    /// Do not disturb for as long as an app fills a screen.
    Quiet(bool),
    /// The app in front, by its id: of several that play, its player counts.
    Front(String),
    Wifi(bool),
    Bluetooth(bool),
    Focus(bool),
    Brightness(f32),
    /// How bright are the other displays?
    Others,
    /// The brightness of one of them.
    Other(String, f32),
    /// Dims the display to this, or undoes it, in so many seconds.
    Dim(Option<f32>, f32),
    Volume(f32),
    Mute(bool),
    /// What can the sound come out of?
    Outputs,
    /// It is to come out of this one.
    Output(String),
    /// What microphones are there?
    Inputs,
    /// This one is to be used.
    Input(String),
    /// How are the displays used?
    Screens,
    /// They are to be used like this.
    Project(win::Project),
    /// Which wireless displays are around? Looks for them until it is told false.
    Casts(bool),
    /// What power profiles are there?
    Powers,
    /// This one is to be used.
    Power(String),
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
    /// Windows says that a player has something new; true if the players themselves changed.
    Heard(bool),
}

impl Cmd {
    /// Both set the same thing, so only the newer one counts.
    pub fn same(&self, o: &Self) -> bool {
        match (self, o) {
            (Self::Other(a, _), Self::Other(b, _)) => a == b,
            _ => std::mem::discriminant(self) == std::mem::discriminant(o),
        }
    }
}

/// A test says itself what there is, so what this PC has isn't told.
#[cfg(feature = "offscreen")]
pub static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn start(proxy: EventLoopProxy<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let me = tx.clone();
    crate::worker::lasting("system", move || run(proxy, rx, me));
    tx
}

fn run(proxy: EventLoopProxy<Event>, rx: Receiver<Cmd>, me: Sender<Cmd>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    // After a media button, its result is looked for more often.
    let (mut s, mut watching, mut follows, mut soon) = (State::default(), false, false, 0);
    let (mut fade, mut looked): (Option<Fade>, _) = (None, Instant::now());
    let (mut bells, mut gap): (Option<Bells>, Option<Instant>) = (None, None);
    let mut paused = Instant::now();
    if win::AWAY == 0 {
        s.dim = before_dim();
        // Left on by a power cut.
        end_quiet();
    }
    loop {
        // Between two steps of a fade.
        let first = if fade.is_some() {
            rx.recv_timeout(Duration::from_millis(12))
        } else if gap.is_some() && (watching || follows) {
            rx.recv_timeout(Duration::from_millis(60))
        } else if watching {
            rx.recv_timeout(Duration::from_millis(if soon > 0 { 200 } else { 700 }))
        } else if follows {
            rx.recv_timeout(Duration::from_millis(if soon > 0 { 200 } else { 1000 }))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        if first == Err(RecvTimeoutError::Disconnected) {
            return;
        }
        // Players tell the title, the artist and the cover one by one.
        if matches!(first, Ok(Cmd::Heard(_))) && fade.is_none() {
            std::thread::sleep(Duration::from_millis(25));
        }
        let mut todo: Vec<Cmd> = first.into_iter().chain(rx.try_iter()).collect();
        let (mut heard, mut others) = (false, false);
        todo.retain(|c| {
            if let Cmd::Heard(players) = c {
                (heard, others) = (true, others | players);
            }
            !matches!(c, Cmd::Heard(_))
        });
        if heard {
            soon = soon.max(3);
            // The cover may be another one, too.
            if let Some(m) = &mut s.media {
                m.looks = 0;
            }
        }
        if others {
            bells = None;
        }
        // A dragged slider sends many values; only the newest of each matters.
        for i in (0..todo.len()).rev() {
            if matches!(todo[i], Cmd::Brightness(_) | Cmd::Other(..) | Cmd::Volume(_))
                && todo[i + 1..].iter().any(|c| c.same(&todo[i]))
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
        let (mut fresh, idle) = (false, todo.is_empty());
        // Tests say themselves what is playing.
        let quiet = win::AWAY != 0
            && !watching
            && todo
                .iter()
                .all(|c| matches!(c, Cmd::Follow(_) | Cmd::Quiet(_) | Cmd::Front(_)));
        let only_front = !idle && todo.iter().all(|c| matches!(c, Cmd::Front(_)));
        let only_media = idle && soon > 0;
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
            if let Cmd::Front(app) = c {
                s.front = app;
                continue;
            }
            if let Cmd::Follow(on) = c {
                follows = on;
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
            // Paused by hand it shows at once.
            if matches!(c, Cmd::Play(_)) {
                paused = Instant::now();
            }
            // Test builds only pretend, so they never change this PC.
            if win::AWAY != 0 {
                println!("would do {c:?}");
                pretend(&mut s, &c);
            } else if let Err(e) = apply(&c, &mut s, &mut fade) {
                eprintln!("{c:?} failed: {e}");
            }
        }
        let before = s.media.clone();
        if win::AWAY == 0 {
            if watching || follows {
                Bells::keep(&mut bells, &me);
            } else {
                (bells, gap) = (None, None);
            }
        }
        if watching && (win::AWAY == 0 || fresh) {
            gap = None;
            if only_media {
                s.look();
            } else {
                read(&mut s, fresh && fade.is_none());
            }
        } else if follows && !watching && win::AWAY == 0 {
            s.look();
            let plays = |m: &Option<Media>| m.as_ref().is_some_and(|m| m.playing);
            if between(plays(&before), plays(&s.media), gap, paused.elapsed()) {
                gap.get_or_insert_with(Instant::now);
                s.media = before.clone();
                if idle || only_front {
                    continue;
                }
            } else {
                gap = None;
            }
            let same = match (&before, &s.media) {
                (Some(a), Some(b)) => a.same(b),
                (None, None) => true,
                _ => false,
            };
            if (idle || only_front) && same {
                continue;
            }
        }
        if quiet || (only_front && !watching && !follows) {
            continue;
        }
        #[cfg(feature = "offscreen")]
        if TOLD.load(std::sync::atomic::Ordering::Relaxed) {
            continue;
        }
        if proxy.send_event(Event::Controls(Box::new(s.clone()))).is_err() {
            return;
        }
    }
}

/// Between two songs many players say for a moment that nothing plays. That would only flicker.
fn between(was: bool, is: bool, since: Option<Instant>, by_hand: Duration) -> bool {
    was && !is
        && by_hand > Duration::from_millis(1500)
        && since.is_none_or(|t| t.elapsed() < Duration::from_millis(250))
}

/// Has Windows tell when a player has a new title, starts or stops, instead of asking now and then.
struct Bells {
    from: Sessions,
    all: [i64; 2],
    each: Vec<(Session, [Option<i64>; 2])>,
}
impl Bells {
    fn new(from: Sessions, to: &Sender<Cmd>) -> Result<Self> {
        let (a, b) = (to.clone(), to.clone());
        let mut new = Self {
            all: [
                from.SessionsChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = a.send(Cmd::Heard(true));
                    Ok(())
                }))?,
                from.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = b.send(Cmd::Heard(false));
                    Ok(())
                }))?,
            ],
            from,
            each: vec![],
        };
        for p in new.from.GetSessions()? {
            let (a, b) = (to.clone(), to.clone());
            let title = p.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = a.send(Cmd::Heard(false));
                Ok(())
            }));
            let plays = p.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = b.send(Cmd::Heard(false));
                Ok(())
            }));
            new.each.push((p, [title.ok(), plays.ok()]));
        }
        Ok(new)
    }
    /// Makes them if there are none yet, or anew once Windows' part of it has started anew.
    fn keep(old: &mut Option<Self>, to: &Sender<Cmd>) {
        let Ok(m) = sessions() else { return };
        if old.as_ref().is_none_or(|b| b.from != m) {
            *old = Self::new(m, to).ok();
        }
    }
}
impl Drop for Bells {
    fn drop(&mut self) {
        let _ = self.from.RemoveSessionsChanged(self.all[0]);
        let _ = self.from.RemoveCurrentSessionChanged(self.all[1]);
        for (p, [title, plays]) in &self.each {
            let _ = title.map(|t| p.RemoveMediaPropertiesChanged(t));
            let _ = plays.map(|t| p.RemovePlaybackInfoChanged(t));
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
    Screen::main().filter(|m| m.now < v && v <= 1.0).map(|_| v)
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
    let Some(m) = Screen::main() else { return };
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
        Cmd::Focus(on) | Cmd::Quiet(on) => s.focus = Some(on),
        Cmd::Brightness(v) => (s.brightness, s.dim) = (Some(v), None),
        Cmd::Other(ref id, v) => {
            s.others.insert(id.clone(), v);
        }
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
        Cmd::Output(ref id) => s.outputs.iter_mut().for_each(|o| o.on = o.id == *id),
        Cmd::Input(ref id) => s.inputs.iter_mut().for_each(|o| o.on = o.id == *id),
        Cmd::Project(p) => s.project = Some(p),
        Cmd::Power(ref id) => s.power.iter_mut().for_each(|o| o.on = o.id == *id),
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
    s.look();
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
        Cmd::Watch(_) | Cmd::Follow(_) | Cmd::Front(_) | Cmd::Heard(_) => {}
        Cmd::Wifi(on) => turn(RadioKind::WiFi, on)?,
        Cmd::Bluetooth(on) => turn(RadioKind::Bluetooth, on)?,
        Cmd::Focus(on) => {
            // Chosen by hand, it stays that way.
            let _ = std::fs::remove_file(quiet_file());
            set_focus(on)?
        }
        Cmd::Quiet(on) => quiet_for_full(on)?,
        Cmd::Brightness(v) => {
            *fade = None;
            brightness(Some(v));
            (s.brightness, s.dim) = (Some(v), None);
            keep_dim(None);
        }
        Cmd::Others => {
            for d in win::displays(&[]).iter().filter(|d| !d.main) {
                if let Some(m) = Screen::open(d) {
                    s.others.insert(d.id.clone(), m.now);
                }
            }
        }
        Cmd::Other(ref id, v) => {
            if let Some(m) = win::displays(&[]).iter().find(|d| d.id == *id).and_then(Screen::open) {
                m.set(v);
                pretend(s, c);
            }
        }
        Cmd::Dim(_, secs) => {
            let m = Screen::main();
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
        Cmd::Outputs => s.outputs = devices(eRender)?,
        Cmd::Inputs => s.inputs = devices(eCapture)?,
        Cmd::Input(ref id) => {
            if win::AWAY == 0 {
                hear(id)?;
            }
            s.inputs = devices(eCapture)?;
        }
        Cmd::Screens => (s.project, s.screens) = win::project(),
        Cmd::Project(p) => {
            let done = win::set_project(p);
            (s.project, s.screens) = win::project();
            done?;
        }
        Cmd::Powers => s.power = crate::power::all(),
        Cmd::Power(ref id) => {
            let done = crate::power::set(id);
            s.power = crate::power::all();
            done?;
        }
        Cmd::Casts(on) => {
            let around = around(on)?;
            s.casts = if on { casts(win::wireless(), around) } else { vec![] };
        }
        Cmd::Output(ref id) => {
            if win::AWAY == 0 {
                hear(id)?;
            }
            s.outputs = devices(eRender)?;
        }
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
            let p = session(s.target())?.0;
            // Not a plain toggle, so a player that already did it doesn't undo it.
            if (p.GetPlaybackInfo()?.PlaybackStatus()? == Playback::Playing) != on
                && !(if on { p.TryPlayAsync() } else { p.TryPauseAsync() })?.join()?
            {
                p.TryTogglePlayPauseAsync()?.join()?;
            }
        }
        Cmd::Next => {
            session(s.target())?.0.TrySkipNextAsync()?.join()?;
        }
        Cmd::Previous => {
            session(s.target())?.0.TrySkipPreviousAsync()?.join()?;
        }
        Cmd::Seek(to) => {
            let p = session(s.target())?.0;
            let start = p.GetTimelineProperties()?.StartTime()?.Duration;
            p.TryChangePlaybackPositionAsync(start + (to.as_nanos() / 100) as i64)?
                .join()?;
        }
        Cmd::Shuffle(on) => {
            session(s.target())?.0.TryChangeShuffleActiveAsync(on)?.join()?;
        }
        Cmd::Repeat(r) => {
            session(s.target())?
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
/// Wireless displays that are around, by what Windows knows them by. It looks for them as long as this is kept.
struct Finder {
    found: Arc<Mutex<HashMap<String, String>>>,
    watcher: DeviceWatcher,
}
impl Finder {
    fn new() -> Result<Self> {
        // What Windows' own list of displays to project to asks for, without those on a cable.
        let ask = h!(
            "System.Devices.DevObjectType:=5 AND System.Devices.Aep.ProtocolId:=\"{0407d24e-53de-4c9a-9ba1-9ced54641188}\" AND System.Devices.WiFiDirect.Services:~=\"Miracast\""
        );
        let none: IIterable<HSTRING> = Vec::<HSTRING>::new().into();
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            ask,
            &none,
            DeviceInformationKind::AssociationEndpoint,
        )?;
        let found: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let (a, b) = (found.clone(), found.clone());
        watcher.Added(&TypedEventHandler::new(move |_, d: Ref<DeviceInformation>| {
            let d = d.ok()?;
            a.lock().unwrap().insert(d.Id()?.to_string(), d.Name()?.to_string());
            Ok(())
        }))?;
        // It only goes on looking while somebody listens to this, too.
        watcher.Updated(&TypedEventHandler::new(|_, _: Ref<DeviceInformationUpdate>| Ok(())))?;
        watcher.Removed(&TypedEventHandler::new(move |_, d: Ref<DeviceInformationUpdate>| {
            b.lock().unwrap().remove(&d.ok()?.Id()?.to_string());
            Ok(())
        }))?;
        watcher.Start()?;
        Ok(Self { found, watcher })
    }
}
impl Drop for Finder {
    fn drop(&mut self) {
        let _ = self.watcher.Stop();
    }
}
thread_local! { static FINDER: RefCell<Option<Finder>> = const { RefCell::new(None) }; }
/// Starts looking for wireless displays and gives those found up to now, or stops.
fn around(on: bool) -> Result<Vec<(String, String)>> {
    FINDER.with_borrow_mut(|f| {
        if !on {
            *f = None;
            return Ok(vec![]);
        }
        if f.is_none() {
            *f = Some(Finder::new()?);
        }
        let all = f.as_ref().unwrap().found.lock().unwrap();
        Ok(all.iter().map(|(id, name)| (id.clone(), name.clone())).collect())
    })
}
/// Those in use, and then the others around; one that is in use is no longer offered.
fn casts(used: Vec<String>, around: Vec<(String, String)>) -> Vec<Output> {
    let one = |id: String, name: String, on| Output {
        id,
        name,
        glyph: "\u{EC15}",
        on,
    };
    let mut rest: Vec<_> = around
        .into_iter()
        .filter(|(_, n)| !n.trim().is_empty() && !used.contains(n))
        .collect();
    rest.sort_by_cached_key(|(id, n)| (n.to_lowercase(), id.clone()));
    let used = used.into_iter().map(|n| one(n.clone(), n, true));
    used.chain(rest.into_iter().map(|(id, n)| one(id, n, false))).collect()
}

/// Everything that is plugged in and plays sound, or hears it, by name.
fn devices(flow: EDataFlow) -> Result<Vec<Output>> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    let id = |d: &IMMDevice| unsafe {
        let p = d.GetId()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        Result::Ok(s)
    };
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let now = all
            .GetDefaultAudioEndpoint(flow, eMultimedia)
            .and_then(|d| id(&d))
            .unwrap_or_default();
        let found = all.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut v = vec![];
        for i in 0..found.GetCount()? {
            let d = found.Item(i)?;
            let (id, p) = (id(&d)?, d.OpenPropertyStore(STGM_READ)?);
            v.push(Output {
                on: id == now,
                name: p.GetValue(&PKEY_Device_FriendlyName)?.to_string(),
                glyph: match p
                    .GetValue(&PKEY_AudioEndpoint_FormFactor)
                    .and_then(|v| u32::try_from(&v))
                {
                    Ok(3) => "\u{E7F6}",
                    Ok(5) => "\u{E95B}",
                    _ if flow == eCapture => "\u{E720}",
                    Ok(8 | 9) => "\u{E7F4}",
                    _ => "\u{E7F5}",
                },
                id,
            });
        }
        v.sort_by_cached_key(|o| (o.name.to_lowercase(), o.id.clone()));
        Ok(v)
    }
}
/// Has the sound come out of that device, or in, if it is a microphone. Windows has no official way; this is what its own settings use.
fn hear(id: &str) -> Result<()> {
    const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const POLICY: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    // It comes after the three that every interface has and ten others.
    const SET_DEFAULT: usize = 13;
    let id: Vec<u16> = id.encode_utf16().chain([0]).collect();
    unsafe {
        let made: IUnknown = CoCreateInstance(&CLIENT, None, CLSCTX_ALL)?;
        let mut p = std::ptr::null_mut();
        made.query(&POLICY, &mut p).ok()?;
        let policy = IUnknown::from_raw(p);
        type Set = unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT;
        let set: Set = std::mem::transmute(*(*(p as *const *const *const c_void)).add(SET_DEFAULT));
        for role in [eConsole, eMultimedia, eCommunications] {
            set(policy.as_raw(), PCWSTR(id.as_ptr()), role).ok()?;
        }
    }
    Ok(())
}
fn endpoint(flow: EDataFlow) -> Result<IAudioEndpointVolume> {
    unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)?
            .GetDefaultAudioEndpoint(flow, eMultimedia)?
            .Activate(CLSCTX_ALL, None)
    }
}

/// Reads the main display's brightness, or sets it.
fn brightness(set: Option<f32>) -> Option<f32> {
    let m = Screen::main()?;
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
    m: Screen,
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

/// Is there while do not disturb is on only because of a full-screen app, so it goes off again even after a crash.
fn quiet_file() -> std::path::PathBuf {
    crate::config::path().with_file_name("quiet.txt")
}
pub fn quieted() -> bool {
    quiet_file().exists()
}
/// Turns it on or off until Windows says so too. Right after a change it may still tell what was before.
fn settle(on: bool, get: impl Fn() -> Option<bool>, set: impl Fn(bool) -> bool, wait: impl Fn()) -> bool {
    for _ in 0..8 {
        let done = set(on);
        wait();
        if done && get() == Some(on) {
            return true;
        }
    }
    false
}
fn quiet_for_full(on: bool) -> Result<()> {
    let wait = || std::thread::sleep(Duration::from_millis(60));
    let set = |on| settle(on, focus, |on| set_focus(on).is_ok(), wait);
    if on {
        // Already on: that was the user or Windows, and stays theirs.
        if !quieted() && focus() == Some(false) && std::fs::write(quiet_file(), "").is_ok() {
            let done = set(true);
            crate::config::detail(|| format!("do not disturb for a full-screen app: {done}"));
        }
    } else if quieted() {
        // The note stays until it is really off, so that the next time tries again.
        if set(false) {
            let _ = std::fs::remove_file(quiet_file());
            crate::config::detail(|| "do not disturb is off again".into());
        } else {
            crate::config::log("do not disturb could not be turned off");
        }
    }
    Ok(())
}
/// mac larp ends: nothing stays quiet because of it.
pub fn end_quiet() {
    if win::AWAY == 0 && quieted() {
        win::com_init();
        let _ = quiet_for_full(false);
    }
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

impl State {
    /// The player that is shown and obeys; None is the one Windows would control.
    fn target(&self) -> Option<&str> {
        self.player.as_deref().or(self.auto.as_deref())
    }
    fn look(&mut self) {
        if self.player.is_none() {
            let all = playing().unwrap_or_default();
            self.auto = pick(&all, &self.front, self.auto.as_deref());
        }
        let id = self.target().map(String::from);
        self.media = media(self.media.take(), id.as_deref());
    }
}
/// Windows' list of players. Every one that is asked for leaves something behind, so there is one for good.
fn sessions() -> Result<Sessions> {
    thread_local! { static ONE: std::cell::RefCell<Option<Sessions>> = const { std::cell::RefCell::new(None) }; }
    ONE.with_borrow_mut(|one| {
        // It is no use any more once Windows' part of it has started anew.
        if let Some(m) = one.as_ref().filter(|m| m.GetSessions().is_ok()) {
            return Ok(m.clone());
        }
        Ok(one.insert(Sessions::RequestAsync()?.join()?).clone())
    })
}
/// Every player and whether it plays.
fn playing() -> Result<Vec<(String, bool)>> {
    let m = sessions()?;
    let mut all = vec![];
    for p in m.GetSessions()? {
        let on = p.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()) == Ok(Playback::Playing);
        all.push((p.SourceAppUserModelId()?.to_string(), on));
    }
    Ok(all)
}
/// Whether an app is the one behind a player. Players give the id of their app or just its file.
pub fn is_of(app: &str, player: &str) -> bool {
    let name = |s: &str| {
        let s = s.rsplit(['\\', '/']).next().unwrap_or(s).to_lowercase();
        s.strip_suffix(".exe").map(String::from).unwrap_or(s)
    };
    !app.is_empty() && name(app) == name(player)
}
/// Which of the players counts: the one of the app in front, or else the last one that did, for as long as it plays.
fn pick(all: &[(String, bool)], front: &str, last: Option<&str>) -> Option<String> {
    let nobody = all.iter().all(|p| !p.1);
    all.iter()
        .find(|p| is_of(front, &p.0) && (p.1 || nobody))
        .or_else(|| all.iter().find(|p| p.1 && Some(p.0.as_str()) == last))
        .map(|p| p.0.clone())
}

/// The player asked for, or else the one Windows would control, and the ids of all of them.
fn session(id: Option<&str>) -> Result<(Session, Vec<String>)> {
    let m = sessions()?;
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
    let p = s.TryGetMediaPropertiesAsync().and_then(|p| p.join());
    let p = p.as_ref().ok();
    let word = |w: Option<Result<windows::core::HSTRING>>| w.and_then(|w| w.ok()).unwrap_or_default().to_string();
    let (title, artist, id) = (
        word(p.map(|p| p.Title())),
        word(p.map(|p| p.Artist())),
        s.SourceAppUserModelId().ok()?.to_string(),
    );
    let info = s.GetPlaybackInfo().ok()?;
    let playing = info.PlaybackStatus().is_ok_and(|x| x == Playback::Playing);
    // Something without a name only counts while one hears it.
    if title.trim().is_empty() && !playing {
        return None;
    }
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
    let (album, length) = (word(p.map(|p| p.AlbumTitle())), ticks(length));
    // The next one may have the same name.
    let looks = last
        .as_ref()
        .filter(|m| m.album == album && m.length == length)
        .map_or(0, |m| next_look(m.looks));
    let (mut art, mut wide, mut seen) = last.map_or((None, None, 0), |m| (m.art, m.wide, m.seen));
    if due(looks)
        && let Some(b) = picture(&p.and_then(|p| p.Thumbnail().ok()))
    {
        let mut h = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&b, &mut h);
        let now = std::hash::Hasher::finish(&h);
        if (art.is_none() || now != seen)
            && let Some((new, w)) = cover(&b)
        {
            (art, wide, seen) = (Some(new), Some(w), now);
        }
    }
    let kind = p.and_then(|p| p.PlaybackType().ok()?.Value().ok());
    Some(Media {
        song: song(kind == Some(MediaPlaybackType::Video), !album.is_empty(), wide, &id),
        title,
        artist,
        wide,
        playing,
        art,
        id,
        players,
        at: (ticks(at), Instant::now()),
        looks,
        seen,
        album,
        length,
        seek: !length.is_zero() && can.IsPlaybackPositionEnabled().unwrap_or(false),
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
/// Browsers call everything music, so there the album or the shape of the cover has to tell.
fn song(video: bool, album: bool, wide: Option<bool>, app: &str) -> bool {
    let app = app.to_lowercase();
    let browser = [
        "chrome",
        "chromium",
        "edge",
        "firefox",
        "308046b0af4a39cb",
        "brave",
        "opera",
        "vivaldi",
    ]
    .iter()
    .any(|b| app.contains(b));
    !video && (album || !wide.unwrap_or(browser))
}
/// Players often send the new cover late, and may change it without another name. So it is looked for each time at first,
/// and then every third time.
fn due(looks: u8) -> bool {
    looks < 4 || looks == 6
}
fn next_look(looks: u8) -> u8 {
    if looks >= 6 { 4 } else { looks + 1 }
}
/// The file of a cover or another picture.
pub fn picture(from: &Option<windows::Storage::Streams::IRandomAccessStreamReference>) -> Option<Vec<u8>> {
    let stream = from.as_ref()?.OpenReadAsync().ok()?.join().ok()?;
    let n = stream.Size().ok()? as u32;
    if n == 0 || n > 20_000_000 {
        return None;
    }
    let r = DataReader::CreateDataReader(&stream).ok()?;
    r.LoadAsync(n).ok()?.join().ok()?;
    let mut b = vec![0; n as usize];
    r.ReadBytes(&mut b).ok()?;
    Some(b)
}
/// The cover, small and large, and whether it is wider than high.
type Cover = ([Arc<ColorImage>; 2], bool);
fn cover(file: &[u8]) -> Option<Cover> {
    let i = image::load_from_memory(file).ok()?;
    let art = [96, 360].map(|s| {
        Arc::new(ColorImage::from_rgb(
            [s as usize; 2],
            &i.resize_to_fill(s, s, image::imageops::FilterType::Triangle).to_rgb8(),
        ))
    });
    Some((art, i.width() as f32 > i.height() as f32 * 1.15))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Chooses the device that is in use already, so nothing changes.
    #[test]
    #[ignore]
    fn windows_lets_us_choose_the_output() {
        win::com_init();
        let all = devices(eRender).unwrap();
        println!("OUTPUTS {all:?}");
        let role = |r| unsafe {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let d = e.GetDefaultAudioEndpoint(eRender, r).unwrap();
            d.GetId().unwrap().to_string().unwrap()
        };
        let now = role(eMultimedia);
        if role(eConsole) != now || role(eCommunications) != now {
            return println!("OUTPUTS calls go to another device: left alone");
        }
        hear(&now).unwrap();
        assert!(devices(eRender).unwrap() == all);
        println!("OUTPUTS chosen");
    }
    /// Only reads and looks around; nothing is chosen.
    #[test]
    #[ignore]
    fn windows_tells_of_microphones_and_displays() {
        win::com_init();
        let mics = devices(eCapture).unwrap();
        println!("INPUTS {}, {} in use", mics.len(), mics.iter().filter(|m| m.on).count());
        assert!(mics.is_empty() || mics.iter().filter(|m| m.on).count() == 1);
        let (how, n) = win::project();
        println!("SCREENS {n}, {how:?}, {} wireless", win::wireless().len());
        assert!(n > 0);
        for p in win::Project::ALL {
            println!("SCREENS {p:?} possible: {}", win::can_project(p));
        }
        around(true).unwrap();
        std::thread::sleep(Duration::from_secs(12));
        println!("CASTS {}", around(true).unwrap().len());
        assert!(around(false).unwrap().is_empty());
    }
    #[test]
    fn a_wireless_display_in_use_is_listed_once_and_first() {
        let around = [("2", "TV"), ("1", "bedroom"), ("3", " "), ("4", "Projector")];
        let around = around.map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
        let v = casts(vec!["TV".into()], around);
        let v: Vec<_> = v.iter().map(|o| (o.name.as_str(), o.on)).collect();
        assert_eq!(v, [("TV", true), ("bedroom", false), ("Projector", false)]);
    }
    #[test]
    fn nothing_flickers_between_two_songs() {
        let (long, just) = (Duration::from_secs(9), Duration::from_millis(100));
        let ago = |ms| Instant::now().checked_sub(Duration::from_millis(ms));
        assert!(between(true, false, None, long) && between(true, false, ago(100), long));
        // It really stopped, somebody paused it, or it plays again.
        assert!(!between(true, false, ago(400), long) && !between(true, false, None, just));
        assert!(!between(true, true, None, long) && !between(false, false, None, long));
    }
    #[test]
    fn do_not_disturb_goes_off_even_if_windows_is_late() {
        use std::cell::Cell;
        // What it tells is what was before, for as many looks.
        for late in [0, 1, 3] {
            let (is, told, looks) = (Cell::new(true), Cell::new(false), Cell::new(0));
            let get = || {
                looks.set(looks.get() + 1);
                if looks.get() > late {
                    told.set(is.get());
                }
                Some(told.get())
            };
            assert!(settle(
                false,
                get,
                |on| {
                    is.set(on);
                    true
                },
                || {}
            ));
            assert!(!is.get());
        }
        // It says so if it doesn't work, so that it is tried again later.
        assert!(!settle(false, || Some(true), |_| true, || {}));
        assert!(!settle(false, || None, |_| false, || {}));
    }
    #[test]
    fn a_cover_is_looked_for_again_and_again() {
        let (mut l, mut v) = (0, vec![]);
        for _ in 0..13 {
            v.push(due(l));
            l = next_look(l);
        }
        assert!(
            v[..4].iter().all(|d| *d) && v[4..].iter().filter(|d| **d).count() == 3,
            "{v:?}"
        );
    }
    #[test]
    fn the_player_in_front_counts() {
        let (tube, song) = ("Chrome", "Spotify.exe");
        let all = |a, b| [(tube.to_string(), a), (song.to_string(), b)];
        let pick = |all: &[(String, bool)], front: &str, last| pick(all, front, last);
        let spotify = r"C:\Users\me\Spotify\Spotify.exe";
        let both = all(true, true);
        assert_eq!(pick(&both, spotify, Some(tube)).as_deref(), Some(song));
        assert_eq!(pick(&both, "Chrome", Some(song)).as_deref(), Some(tube));
        assert_eq!(pick(&both, r"C:\Chrome\chrome.exe", None).as_deref(), Some(tube));
        // Something else in front: it stays.
        assert_eq!(pick(&both, "notepad", Some(song)).as_deref(), Some(song));
        assert_eq!((pick(&both, "notepad", None), pick(&both, "", None)), (None, None));
        // Paused in front, while another one plays, or nothing does.
        assert_eq!(pick(&all(false, true), "Chrome", Some(song)).as_deref(), Some(song));
        assert_eq!(pick(&all(false, false), "Chrome", Some(song)).as_deref(), Some(tube));
        assert_eq!(pick(&all(false, false), "notepad", Some(song)), None);
    }
    #[test]
    fn songs_name_their_artist_and_the_rest_only_a_title() {
        let line = |title: &str, artist: &str, song: bool| {
            Media {
                title: title.into(),
                artist: artist.into(),
                song,
                wide: None,
                playing: true,
                art: None,
                id: "a".into(),
                players: vec![],
                length: Duration::ZERO,
                at: (Duration::ZERO, Instant::now()),
                seek: false,
                next: false,
                previous: false,
                shuffle: None,
                repeat: None,
                looks: 0,
                seen: 0,
                album: String::new(),
            }
            .line("Player")
        };
        assert_eq!(line("Song", "Band", true), "Band – Song");
        assert_eq!(line("Song", "Band - Topic", true), "Band – Song");
        assert_eq!(line("BAND - Song", "Band", true), "BAND - Song");
        assert_eq!(line("A\nvideo ", "Channel", false), "A video");
        assert_eq!(line("Song", "", true), "Song");
        assert_eq!(line(" ", "Band", true), "Player");
        assert!(song(false, false, None, "Spotify.exe") && song(false, false, Some(false), "Chrome"));
        assert!(song(false, true, Some(true), "firefox.exe"));
        assert!(!song(false, false, Some(true), "Chrome") && !song(false, false, None, "MSEdge"));
        assert!(!song(true, true, Some(false), "vlc.exe"));
    }
    /// What the bar would say now, and what looking costs. Changes nothing.
    #[test]
    #[ignore]
    fn what_is_playing() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut m = None;
        for _ in 0..8 {
            let t = Instant::now();
            m = media(m.take(), None);
            println!("looked in {:?}", t.elapsed());
        }
        match m {
            Some(m) => println!(
                "\"{}\", playing {}, song {}, wide {:?}, cover {}, of {} players",
                m.line("the app"),
                m.playing,
                m.song,
                m.wide,
                m.art.is_some(),
                m.players.len()
            ),
            None => println!("nothing"),
        }
    }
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
    /// Asks what is playing over and over, as the menu bar does all day.
    #[test]
    #[ignore]
    fn asking_takes_no_more_and_more_memory() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut s = State::default();
        for i in 0..7 {
            let t = Instant::now();
            for _ in 0..200 {
                s.look();
            }
            let each = t.elapsed() / 200;
            println!("MEMORY {} times: {} KB, {each:?} each", (i + 1) * 200, win::memory());
        }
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
    fn every_display_has_a_brightness_of_its_own() {
        let (a, b) = (Cmd::Other("a".into(), 0.4), Cmd::Other("b".into(), 0.9));
        assert!(!a.same(&b) && a.same(&Cmd::Other("a".into(), 0.1)) && !a.same(&Cmd::Brightness(0.4)));
        let mut s = State {
            brightness: Some(0.7),
            ..Default::default()
        };
        pretend(&mut s, &a);
        pretend(&mut s, &b);
        assert_eq!((s.brightness, s.others["a"], s.others["b"]), (Some(0.7), 0.4, 0.9));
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
                m: Screen::main().unwrap(),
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
