// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Wi-Fi networks and Bluetooth devices around: finding them, joining and pairing. Works on its own
//! thread, and looks around only while one of the two lists is open.
use crate::win;
use crate::worker::Event;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::*;
use windows::Foundation::{Deferral, IReference, TypedEventHandler};
use windows::Win32::Foundation::{HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPSETID_BtAudio,
};
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, Ref, Result, h};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Wifi,
    Bluetooth,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Lock {
    Open,
    Wpa,
    Wpa2,
    Wpa3,
    /// Signing in with an account or something old: left to Windows.
    Other,
}
#[derive(Clone, PartialEq)]
pub struct Net {
    pub name: String,
    ssid: Vec<u8>,
    pub saved: Option<String>,
    pub signal: u32,
    pub lock: Lock,
    pub here: bool,
}
impl Net {
    pub fn key(&self) -> String {
        format!("{}{:?}", hex(&self.ssid), self.lock)
    }
    /// Rings of the symbol, 0 to 2.
    pub fn bars(&self) -> u32 {
        match self.signal {
            0..34 => 0,
            34..67 => 1,
            _ => 2,
        }
    }
}
#[derive(Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    /// Can be connected by hand.
    pub audio: bool,
    pub symbol: &'static str,
}
#[derive(Clone, PartialEq)]
pub enum Note {
    Busy(&'static str),
    Failed(&'static str),
    /// Both sides have to show this.
    Same(String),
    /// To be typed on the device.
    Type(String),
    /// To be typed here.
    Code,
}
#[derive(Clone, Default, PartialEq)]
pub struct Links {
    pub nets: Vec<Net>,
    pub devices: Vec<Device>,
    /// What is going on with which of them.
    pub note: Option<(String, Note)>,
    /// Looked around at least once.
    pub looked: bool,
}

/// No Debug on purpose: passwords must not end up in a log.
pub enum Ask {
    Look(Option<Kind>),
    Join(Net, Option<String>),
    Leave,
    Pair(String),
    /// Yes or no to a pairing, with the code typed.
    Answer(bool, String),
    Connect(String, bool),
    Paired(String, bool),
}

pub fn start(proxy: EventLoopProxy<Event>) -> Sender<Ask> {
    let (tx, rx) = channel();
    let me = tx.clone();
    std::thread::spawn(move || {
        if win::AWAY == 0 {
            run(proxy, rx, me)
        } else {
            sample(proxy, rx)
        }
    });
    tx
}

fn run(proxy: EventLoopProxy<Event>, rx: Receiver<Ask>, me: Sender<Ask>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let (mut l, mut kind, mut wlan, mut around, mut attempt, mut wait) = (
        Links::default(),
        None,
        None::<Wlan>,
        None::<Around>,
        None::<Attempt>,
        None::<(String, bool, Instant)>,
    );
    let mut asked: Arc<Mutex<Option<Question>>> = Default::default();
    let mut scanned = Instant::now();
    loop {
        let busy = kind.is_some() || attempt.is_some() || wait.is_some();
        let ask = if busy {
            rx.recv_timeout(Duration::from_millis(300))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let before = l.clone();
        match ask {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(_) => {}
            Ok(Ask::Look(k)) => {
                kind = k;
                if attempt.is_none() && wait.is_none() {
                    l = Links::default();
                }
                if k != Some(Kind::Bluetooth) {
                    around = None;
                    if let Some(q) = asked.lock().unwrap().take() {
                        q.answer(false, "");
                    }
                }
                match k {
                    Some(Kind::Wifi) => {
                        if wlan.is_none() {
                            wlan = Wlan::open();
                        }
                        if let Some(w) = &wlan {
                            w.scan();
                        }
                        scanned = Instant::now();
                    }
                    Some(Kind::Bluetooth) if around.is_none() => around = Around::new().ok(),
                    Some(Kind::Bluetooth) | None => {}
                }
            }
            Ok(Ask::Join(n, password)) => {
                if let Some(w) = &wlan
                    && attempt.is_none()
                {
                    let key = n.key();
                    l.note = Some(match w.join(&n, password.as_deref()) {
                        Ok(a) => {
                            attempt = Some(a);
                            (key, Note::Busy("Connecting"))
                        }
                        Err(why) => (key, Note::Failed(why)),
                    });
                }
            }
            Ok(Ask::Leave) => {
                if let Some(w) = &wlan {
                    w.leave();
                    l.note = None;
                }
            }
            Ok(Ask::Pair(id)) => {
                if let Some(d) = around.as_ref().and_then(|a| a.get(&id)) {
                    l.note = Some((id.clone(), Note::Busy("Pairing")));
                    asked = Default::default();
                    let (me, asked) = (me.clone(), asked.clone());
                    std::thread::spawn(move || {
                        let ok = pair(&d, &asked).unwrap_or(false);
                        let _ = me.send(Ask::Paired(id, ok));
                    });
                }
            }
            Ok(Ask::Answer(yes, code)) => {
                if let Some(q) = asked.lock().unwrap().take() {
                    q.answer(yes, &code);
                    if let Some(n) = &mut l.note {
                        n.1 = Note::Busy("Pairing");
                    }
                }
            }
            Ok(Ask::Paired(id, ok)) => {
                l.note = (!ok).then_some((id, Note::Failed("Couldn't pair. Is it ready to pair?")));
                // The lists of paired and new devices are only right for a fresh search.
                if kind == Some(Kind::Bluetooth) {
                    around = Around::new().ok();
                }
            }
            Ok(Ask::Connect(id, on)) => {
                if let Some(d) = around.as_ref().and_then(|a| a.get(&id)) {
                    let all = container(&d).map(speakers).unwrap_or_default();
                    let done = all.iter().filter(|k| plug(k, on)).count();
                    l.note = Some((
                        id.clone(),
                        if done == 0 {
                            Note::Failed("Couldn't reach it")
                        } else {
                            wait = Some((id, on, Instant::now()));
                            Note::Busy(if on { "Connecting" } else { "Disconnecting" })
                        },
                    ));
                }
            }
        }
        if let Some(a) = &attempt
            && let Some(w) = &wlan
            && let Some(end) = w.look_after(a)
        {
            attempt = None;
            l.note = end.map(|why| (a_key(&before), Note::Failed(why)));
        }
        match kind {
            Some(Kind::Wifi) => {
                if let Some(w) = &wlan {
                    if scanned.elapsed().as_secs() >= 10 && attempt.is_none() {
                        w.scan();
                        scanned = Instant::now();
                    }
                    l.nets = w.nets();
                    l.looked = true;
                }
            }
            Some(Kind::Bluetooth) => {
                if let Some(a) = &around {
                    l.devices = a.devices();
                    l.looked = a.since.elapsed().as_secs() >= 1;
                }
            }
            None => {}
        }
        if let Some(q) = &*asked.lock().unwrap()
            && let Some(n) = &mut l.note
        {
            n.1 = q.note();
        }
        if let Some((id, on, t)) = &wait {
            let there = l.devices.iter().any(|d| d.id == *id && d.connected == *on);
            if there || t.elapsed().as_secs() > 12 {
                l.note = (!there).then(|| (id.clone(), Note::Failed("Couldn't reach it. Is it turned on?")));
                wait = None;
            }
        }
        if l != before && proxy.send_event(Event::Links(l.clone())).is_err() {
            return;
        }
    }
}
fn a_key(l: &Links) -> String {
    l.note.as_ref().map_or(String::new(), |n| n.0.clone())
}

// ---- Wi-Fi ----

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02X}")).collect()
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn narrow(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// What the router accepts as a password.
pub fn fits(password: &str) -> bool {
    let n = password.len();
    (8..=63).contains(&n) && password.bytes().all(|b| (32..127).contains(&b))
        || n == 64 && password.bytes().all(|b| b.is_ascii_hexdigit())
}
/// What Windows saves for a network.
fn profile(name: &str, ssid: &[u8], lock: Lock, password: Option<&str>) -> String {
    let (how, cipher) = match lock {
        Lock::Open | Lock::Other => ("open", "none"),
        Lock::Wpa => ("WPAPSK", "TKIP"),
        Lock::Wpa2 => ("WPA2PSK", "AES"),
        Lock::Wpa3 => ("WPA3SAE", "AES"),
    };
    let key = password.map_or(String::new(), |p| {
        format!(
            "<sharedKey><keyType>{}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
            if p.len() == 64 { "networkKey" } else { "passPhrase" },
            xml(p)
        )
    });
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{}</name><SSIDConfig><SSID><hex>{}</hex></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{how}</authentication><encryption>{cipher}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>",
        xml(name),
        hex(ssid)
    )
}

/// How the last attempts ended: the profile and the reason, 0 when it worked.
static ENDS: Mutex<Vec<(String, u32)>> = Mutex::new(vec![]);
unsafe extern "system" fn told(d: *mut L2_NOTIFICATION_DATA, _: *mut c_void) {
    unsafe {
        let d = &*d;
        let code = WLAN_NOTIFICATION_ACM(d.NotificationCode as i32);
        if d.NotificationSource != WLAN_NOTIFICATION_SOURCE_ACM
            || d.pData.is_null()
            || (code != wlan_notification_acm_connection_complete
                && code != wlan_notification_acm_connection_attempt_fail)
        {
            return;
        }
        let c = &*(d.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA);
        let name = c.strProfileName;
        ENDS.lock().unwrap().push((narrow(&name), c.wlanReasonCode));
    }
}
/// Joining a network, and how to get back.
struct Attempt {
    name: String,
    since: Instant,
    back: Option<String>,
    /// What was saved under this name before.
    old: Option<(String, u32)>,
    made: bool,
}

struct Wlan {
    h: HANDLE,
    card: GUID,
}
impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.h, None);
        }
    }
}
impl Wlan {
    fn open() -> Option<Self> {
        unsafe {
            let (mut v, mut h, mut l) = (0, HANDLE::default(), std::ptr::null_mut());
            if WlanOpenHandle(2, None, &mut v, &mut h) != 0 {
                return None;
            }
            let mut w = Self {
                h,
                card: GUID::zeroed(),
            };
            if WlanEnumInterfaces(h, None, &mut l) != 0 {
                return None;
            }
            let any = (*l).dwNumberOfItems > 0;
            w.card = (*l).InterfaceInfo[0].InterfaceGuid;
            WlanFreeMemory(l as _);
            WlanRegisterNotification(h, WLAN_NOTIFICATION_SOURCE_ACM, true, Some(told), None, None, None);
            any.then_some(w)
        }
    }
    fn scan(&self) {
        unsafe {
            WlanScan(self.h, &self.card, None, None, None);
        }
    }
    fn nets(&self) -> Vec<Net> {
        unsafe {
            let mut l = std::ptr::null_mut();
            if WlanGetAvailableNetworkList(self.h, &self.card, 0, None, &mut l) != 0 {
                return vec![];
            }
            let all = std::slice::from_raw_parts((*l).Network.as_ptr(), (*l).dwNumberOfItems as usize);
            let v = all
                .iter()
                .filter(|n| n.dot11Ssid.uSSIDLength > 0 && n.bNetworkConnectable.as_bool())
                .map(|n| {
                    let ssid = n.dot11Ssid.ucSSID[..n.dot11Ssid.uSSIDLength.min(32) as usize].to_vec();
                    let saved = narrow(&n.strProfileName);
                    let lock = match (n.bSecurityEnabled.as_bool(), n.dot11DefaultAuthAlgorithm.0) {
                        (false, 1) => Lock::Open,
                        (_, 4) => Lock::Wpa,
                        (_, 7) => Lock::Wpa2,
                        (_, 9) => Lock::Wpa3,
                        _ => Lock::Other,
                    };
                    Net {
                        name: String::from_utf8_lossy(&ssid).into(),
                        ssid,
                        saved: (!saved.is_empty()).then_some(saved),
                        signal: n.wlanSignalQuality,
                        lock,
                        here: n.dwFlags & 1 != 0,
                    }
                })
                .collect();
            WlanFreeMemory(l as _);
            tidy(v)
        }
    }
    /// The profile in use, if connected.
    fn current(&self) -> Option<String> {
        unsafe {
            let (mut n, mut d) = (0, std::ptr::null_mut());
            if WlanQueryInterface(
                self.h,
                &self.card,
                wlan_intf_opcode_current_connection,
                None,
                &mut n,
                &mut d,
                None,
            ) != 0
            {
                return None;
            }
            let c = &*(d as *const WLAN_CONNECTION_ATTRIBUTES);
            let name = (c.isState == wlan_interface_state_connected).then(|| narrow(&c.strProfileName));
            WlanFreeMemory(d);
            name
        }
    }
    fn old(&self, name: &str) -> Option<(String, u32)> {
        unsafe {
            let (mut x, mut f, n) = (PWSTR::null(), 0, wide(name));
            if WlanGetProfile(self.h, &self.card, PCWSTR(n.as_ptr()), None, &mut x, Some(&mut f), None) != 0 {
                return None;
            }
            let s = x.to_string().ok();
            WlanFreeMemory(x.0 as _);
            Some((s?, f))
        }
    }
    fn save(&self, text: &str, flags: u32) -> u32 {
        unsafe {
            let (t, mut why) = (wide(text), 0);
            WlanSetProfile(
                self.h,
                &self.card,
                flags,
                PCWSTR(t.as_ptr()),
                PCWSTR::null(),
                true,
                None,
                &mut why,
            )
        }
    }
    fn forget(&self, name: &str) {
        unsafe {
            let n = wide(name);
            WlanDeleteProfile(self.h, &self.card, PCWSTR(n.as_ptr()), None);
        }
    }
    fn connect(&self, name: &str) -> bool {
        let n = wide(name);
        let p = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(n.as_ptr()),
            dot11BssType: dot11_BSS_type_infrastructure,
            ..Default::default()
        };
        unsafe { WlanConnect(self.h, &self.card, &p, None) == 0 }
    }
    fn leave(&self) {
        unsafe {
            WlanDisconnect(self.h, &self.card, None);
        }
    }
    fn join(&self, n: &Net, password: Option<&str>) -> std::result::Result<Attempt, &'static str> {
        let name = n.saved.clone().unwrap_or_else(|| n.name.clone());
        let mut a = Attempt {
            name,
            since: Instant::now(),
            back: self.current(),
            old: None,
            made: false,
        };
        if password.is_some() || n.saved.is_none() {
            a.old = self.old(&a.name);
            let text = profile(&a.name, &n.ssid, n.lock, password);
            // For this user; one saved for everybody can only be replaced in its place.
            let kinds = a
                .old
                .as_ref()
                .map_or([WLAN_PROFILE_USER, 0], |o| [o.1 & WLAN_PROFILE_USER, WLAN_PROFILE_USER]);
            if kinds.into_iter().all(|f| self.save(&text, f) != 0) {
                return Err("Windows didn't accept this");
            }
            a.made = true;
        }
        ENDS.lock().unwrap().clear();
        if self.connect(&a.name) {
            return Ok(a);
        }
        self.undo(&a);
        Err("Couldn't connect")
    }
    /// Takes back what a failed attempt saved.
    fn undo(&self, a: &Attempt) {
        if a.made {
            match &a.old {
                Some((x, f)) => {
                    self.save(x, f & WLAN_PROFILE_USER);
                }
                None => self.forget(&a.name),
            }
        }
        if let Some(b) = &a.back
            && self.current().is_none()
        {
            self.connect(b);
        }
    }
    /// None while still under way, then what went wrong, if anything.
    fn look_after(&self, a: &Attempt) -> Option<Option<&'static str>> {
        let end = ENDS.lock().unwrap().iter().rev().find(|e| e.0 == a.name).map(|e| e.1);
        let why = match end {
            Some(0) => return Some(None),
            // All that is about security.
            Some(0x40000..0x50000) => "Is the password right?",
            Some(_) => "Couldn't connect",
            None if a.since.elapsed().as_secs() > 25 => "It didn't answer",
            None => return None,
        };
        self.undo(a);
        Some(Some(why))
    }
}
/// One entry for each network: the one in use, else the saved one, else the strongest.
fn tidy(mut v: Vec<Net>) -> Vec<Net> {
    v.sort_by_key(|n| (!n.here, n.saved.is_none(), std::cmp::Reverse(n.signal)));
    let mut seen = std::collections::HashSet::new();
    v.retain(|n| seen.insert((n.ssid.clone(), n.lock)));
    // By rings, not by percent, or the rows would keep changing places.
    v.sort_by_key(|n| {
        (
            !n.here,
            n.saved.is_none(),
            std::cmp::Reverse(n.bars()),
            n.name.to_lowercase(),
        )
    });
    v
}

// ---- Bluetooth ----

/// A question of a device that wants to pair.
struct Question {
    args: DevicePairingRequestedEventArgs,
    wait: Deferral,
    note: Note,
}
impl Question {
    fn note(&self) -> Note {
        self.note.clone()
    }
    fn answer(self, yes: bool, code: &str) {
        if yes {
            let _ = if self.note == Note::Code {
                self.args.AcceptWithPin(&HSTRING::from(code))
            } else {
                self.args.Accept()
            };
        }
        let _ = self.wait.Complete();
    }
}
fn pair(d: &DeviceInformation, asked: &Arc<Mutex<Option<Question>>>) -> Result<bool> {
    let c = d.Pairing()?.Custom()?;
    let q = asked.clone();
    c.PairingRequested(&TypedEventHandler::new(
        move |_, a: Ref<DevicePairingRequestedEventArgs>| {
            let a = a.ok()?;
            let pin = || a.Pin().map(|p| p.to_string()).unwrap_or_default();
            let note = match a.PairingKind()? {
                // The click was the yes.
                DevicePairingKinds::ConfirmOnly => return a.Accept(),
                DevicePairingKinds::DisplayPin => Note::Type(pin()),
                DevicePairingKinds::ConfirmPinMatch => Note::Same(pin()),
                _ => Note::Code,
            };
            let show = matches!(note, Note::Type(_));
            *q.lock().unwrap() = Some(Question {
                wait: a.GetDeferral()?,
                args: a.clone(),
                note,
            });
            // Typing it there is the answer, but the code has to be seen first.
            if show {
                let q = q.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(600));
                    if let Some(q) = &*q.lock().unwrap() {
                        let _ = q.args.Accept();
                        let _ = q.wait.Complete();
                    }
                });
            }
            Ok(())
        },
    ))?;
    let kinds = DevicePairingKinds::ConfirmOnly
        | DevicePairingKinds::DisplayPin
        | DevicePairingKinds::ConfirmPinMatch
        | DevicePairingKinds::ProvidePin;
    let end = c.PairAsync(kinds)?.join()?.Status()?;
    asked.lock().unwrap().take();
    Ok(matches!(
        end,
        DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired
    ))
}

/// Devices Windows sees, kept up to date while this lives.
struct Around {
    all: Arc<Mutex<HashMap<String, DeviceInformation>>>,
    watchers: Vec<DeviceWatcher>,
    since: Instant,
    audio: Mutex<HashMap<String, bool>>,
}
impl Drop for Around {
    fn drop(&mut self) {
        for w in &self.watchers {
            let _ = w.Stop();
        }
    }
}
impl Around {
    fn new() -> Result<Self> {
        let all: Arc<Mutex<HashMap<String, DeviceInformation>>> = Default::default();
        let props: windows_collections::IIterable<HSTRING> = vec![
            h!("System.Devices.Aep.IsConnected").clone(),
            h!("System.Devices.Aep.ContainerId").clone(),
            h!("System.Devices.Aep.Category").clone(),
        ]
        .into();
        let mut watchers = vec![];
        for q in [
            BluetoothDevice::GetDeviceSelectorFromPairingState(true)?,
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?,
            BluetoothDevice::GetDeviceSelectorFromPairingState(false)?,
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(false)?,
        ] {
            let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
                &q,
                &props,
                DeviceInformationKind::AssociationEndpoint,
            )?;
            let (a, b, c) = (all.clone(), all.clone(), all.clone());
            w.Added(&TypedEventHandler::new(move |_, d: Ref<DeviceInformation>| {
                let d = d.ok()?;
                a.lock().unwrap().insert(d.Id()?.to_string(), d.clone());
                Ok(())
            }))?;
            w.Updated(&TypedEventHandler::new(move |_, u: Ref<DeviceInformationUpdate>| {
                let u = u.ok()?;
                if let Some(d) = b.lock().unwrap().get(&u.Id()?.to_string()) {
                    d.Update(u)?;
                }
                Ok(())
            }))?;
            w.Removed(&TypedEventHandler::new(move |_, u: Ref<DeviceInformationUpdate>| {
                c.lock().unwrap().remove(&u.ok()?.Id()?.to_string());
                Ok(())
            }))?;
            w.Start()?;
            watchers.push(w);
        }
        Ok(Self {
            all,
            watchers,
            since: Instant::now(),
            audio: Default::default(),
        })
    }
    fn get(&self, id: &str) -> Option<DeviceInformation> {
        self.all.lock().unwrap().get(id).cloned()
    }
    fn devices(&self) -> Vec<Device> {
        let all: Vec<_> = self
            .all
            .lock()
            .unwrap()
            .iter()
            .map(|(k, d)| (k.clone(), d.clone()))
            .collect();
        let v = all
            .into_iter()
            .filter_map(|(id, d)| {
                let name = d.Name().ok()?.to_string();
                let paired = d.Pairing().and_then(|p| p.IsPaired()).unwrap_or(false);
                if name.trim().is_empty() {
                    return None;
                }
                let connected = value::<bool>(&d, h!("System.Devices.Aep.IsConnected")).unwrap_or(false);
                let audio = paired
                    && *self
                        .audio
                        .lock()
                        .unwrap()
                        .entry(id.clone())
                        .or_insert_with(|| container(&d).is_some_and(|c| !speakers(c).is_empty()));
                Some(Device {
                    symbol: symbol(&kinds(&d), audio),
                    id,
                    name,
                    paired,
                    connected,
                    audio,
                })
            })
            .collect();
        sort(v)
    }
}
fn value<T: windows::core::RuntimeType + 'static>(d: &DeviceInformation, key: &HSTRING) -> Option<T> {
    d.Properties()
        .ok()?
        .Lookup(key)
        .ok()?
        .cast::<IReference<T>>()
        .ok()?
        .Value()
        .ok()
}
fn container(d: &DeviceInformation) -> Option<GUID> {
    value(d, h!("System.Devices.Aep.ContainerId"))
}
/// What Windows takes it for, such as "Audio.Headphone".
fn kinds(d: &DeviceInformation) -> String {
    let get = || -> Result<String> {
        let mut v = windows::core::Array::<HSTRING>::new();
        d.Properties()?
            .Lookup(h!("System.Devices.Aep.Category"))?
            .cast::<windows::Foundation::IPropertyValue>()?
            .GetStringArray(&mut v)?;
        Ok(v.iter()
            .map(|s| s.to_string().to_lowercase())
            .collect::<Vec<_>>()
            .join(" "))
    };
    get().unwrap_or_default()
}
fn symbol(kinds: &str, audio: bool) -> &'static str {
    for (word, s) in [
        ("headphone", "\u{E7F6}"),
        ("headset", "\u{E95B}"),
        ("speaker", "\u{E7F5}"),
        ("keyboard", "\u{E765}"),
        ("mouse", "\u{E962}"),
        ("gamepad", "\u{E7FC}"),
        ("gaming", "\u{E7FC}"),
        ("phone", "\u{E8EA}"),
        ("computer", "\u{E7F8}"),
        ("display", "\u{E7F4}"),
        ("television", "\u{E7F4}"),
        ("printer", "\u{E749}"),
        ("audio", "\u{E7F6}"),
    ] {
        if kinds.contains(word) {
            return s;
        }
    }
    if audio { "\u{E7F6}" } else { "\u{E702}" }
}
/// Many devices show up twice, once for each kind of Bluetooth, with the same address at the end.
fn sort(mut v: Vec<Device>) -> Vec<Device> {
    let address = |d: &Device| d.id.rsplit('-').next().unwrap_or_default().to_string();
    v.sort_by_key(|d| (!d.paired, !d.connected, d.id.starts_with("BluetoothLE")));
    let mut seen = std::collections::HashSet::new();
    v.retain(|d| seen.insert(address(d)));
    v.sort_by_key(|d| (!d.paired, !d.connected, d.name.to_lowercase(), d.id.clone()));
    v
}
/// The Bluetooth sound outputs and microphones that are part of a device. Only those can be connected
/// by a program; everything else calls the PC by itself.
fn speakers(device: GUID) -> Vec<IKsControl> {
    const CONTAINER: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
        pid: 2,
    };
    let list = || -> Result<Vec<IKsControl>> {
        unsafe {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let all = e.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))?;
            let one = |i: u32| -> Result<Option<IKsControl>> {
                let d = all.Item(i)?;
                let v = d.OpenPropertyStore(STGM_READ)?.GetValue(&CONTAINER)?;
                let id = v.Anonymous.Anonymous.Anonymous.puuid;
                if id.is_null() || *id != device {
                    return Ok(None);
                }
                let to = d
                    .Activate::<IDeviceTopology>(CLSCTX_ALL, None)?
                    .GetConnector(0)?
                    .GetDeviceIdConnectedTo()?;
                let bth = to.to_string().unwrap_or_default().to_lowercase().contains("bth");
                let k = if bth {
                    Some(e.GetDevice(PCWSTR(to.0))?.Activate::<IKsControl>(CLSCTX_ALL, None)?)
                } else {
                    None
                };
                CoTaskMemFree(Some(to.0 as _));
                Ok(k)
            };
            Ok((0..all.GetCount()?).filter_map(|i| one(i).ok().flatten()).collect())
        }
    };
    list().unwrap_or_default()
}
fn plug(k: &IKsControl, on: bool) -> bool {
    // KSPROPERTY_ONESHOT_RECONNECT and _DISCONNECT, asked for as KSPROPERTY_TYPE_GET.
    let p = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: KSPROPSETID_BtAudio,
                Id: !on as u32,
                Flags: 1,
            },
        },
    };
    unsafe {
        k.KsProperty(&p, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut 0)
            .is_ok()
    }
}

// ---- Test builds ----

/// Made-up networks and devices, so a test build never touches this PC's own.
fn sample(proxy: EventLoopProxy<Event>, rx: Receiver<Ask>) {
    let net = |name: &str, signal, lock, saved: bool, here| Net {
        name: name.into(),
        ssid: name.into(),
        saved: saved.then(|| name.into()),
        signal,
        lock,
        here,
    };
    let dev = |name: &str, paired, connected, audio, symbol| Device {
        id: name.into(),
        name: name.into(),
        paired,
        connected,
        audio,
        symbol,
    };
    let nets = vec![
        net("Home", 95, Lock::Wpa3, true, true),
        net("Home 2.4", 80, Lock::Wpa2, true, false),
        net("Cafe Guest", 50, Lock::Open, false, false),
        net("Neighbour with quite a long network name", 45, Lock::Wpa2, false, false),
        net("Office", 60, Lock::Other, false, false),
        net("Printer Setup", 20, Lock::Wpa2, false, false),
    ];
    let devices = vec![
        dev("Headphones", true, true, true, "\u{E7F6}"),
        dev("Mouse", true, false, false, "\u{E962}"),
        dev("Speaker", true, false, true, "\u{E7F5}"),
        dev("Keyboard", false, false, false, "\u{E765}"),
        dev("Phone", false, false, false, "\u{E8EA}"),
    ];
    let mut l = Links {
        nets,
        devices,
        note: None,
        looked: true,
    };
    let mut last = String::new();
    while let Ok(a) = rx.recv() {
        let show = |l: &Links| {
            let _ = proxy.send_event(Event::Links(l.clone()));
        };
        let busy = |l: &mut Links, key: String, s| {
            l.note = Some((key, Note::Busy(s)));
            show(l);
            std::thread::sleep(Duration::from_millis(700));
            l.note = None;
        };
        match a {
            Ask::Look(k) => {
                println!("would look for {k:?}");
                l.note = None;
            }
            Ask::Join(n, p) => {
                println!(
                    "would join {} with a password of {} letters",
                    n.name,
                    p.as_ref().map_or(0, |p| p.len())
                );
                busy(&mut l, n.key(), "Connecting");
                if p.as_deref() == Some("wrongpass") {
                    l.note = Some((n.key(), Note::Failed("Is the password right?")));
                } else {
                    for m in &mut l.nets {
                        m.here = m.key() == n.key();
                        if m.here {
                            m.saved = Some(m.name.clone());
                        }
                    }
                    l.nets = tidy(std::mem::take(&mut l.nets));
                }
            }
            Ask::Leave => {
                println!("would disconnect");
                for m in &mut l.nets {
                    m.here = false;
                }
            }
            Ask::Pair(id) => {
                println!("would pair {id}");
                busy(&mut l, id.clone(), "Pairing");
                l.note = Some((
                    id.clone(),
                    if id == "Phone" {
                        Note::Same("482913".into())
                    } else {
                        Note::Code
                    },
                ));
                last = id;
            }
            Ask::Answer(yes, code) => {
                println!("would answer {yes} with a code of {} letters", code.len());
                l.note = None;
                if yes {
                    for d in &mut l.devices {
                        if d.id == last {
                            (d.paired, d.connected) = (true, true);
                        }
                    }
                    l.devices = sort(std::mem::take(&mut l.devices));
                }
            }
            Ask::Connect(id, on) => {
                println!("would connect {id}: {on}");
                busy(&mut l, id.clone(), if on { "Connecting" } else { "Disconnecting" });
                for d in &mut l.devices {
                    if d.id == id {
                        d.connected = on;
                    }
                }
            }
            Ask::Paired(..) => {}
        }
        show(&l);
    }
}

#[cfg(any(test, feature = "offscreen"))]
pub fn test_net(name: &str, lock: Lock, saved: bool, here: bool) -> Net {
    Net {
        name: name.into(),
        ssid: name.into(),
        saved: saved.then(|| name.into()),
        signal: 80,
        lock,
        here,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_network_and_device_is_listed_once() {
        let n = |name: &str, saved: Option<&str>, signal, here| Net {
            name: name.into(),
            ssid: name.into(),
            saved: saved.map(|s| s.into()),
            signal,
            lock: Lock::Wpa2,
            here,
        };
        let v = tidy(vec![
            n("b", None, 99, false),
            n("a", None, 90, false),
            n("a", Some("a"), 90, false),
            n("c", None, 20, false),
            n("d", None, 94, false),
            n("d", Some("d"), 94, true),
        ]);
        assert_eq!(
            v.iter()
                .map(|n| (n.name.as_str(), n.saved.is_some()))
                .collect::<Vec<_>>(),
            [("d", true), ("a", true), ("b", false), ("c", false)]
        );
        let d = |id: &str, paired| Device {
            id: id.into(),
            name: "x".into(),
            paired,
            connected: false,
            audio: false,
            symbol: "",
        };
        let v = sort(vec![
            d("BluetoothLE#BluetoothLE00:11-22:33", false),
            d("Bluetooth#Bluetooth00:11-22:33", true),
            d("Bluetooth#Bluetooth00:11-44:55", false),
        ]);
        assert_eq!(
            v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["Bluetooth#Bluetooth00:11-22:33", "Bluetooth#Bluetooth00:11-44:55"]
        );
    }
    #[test]
    fn passwords_and_names_survive_in_what_is_saved() {
        assert!(fits("12345678") && fits(&"a".repeat(63)) && fits(&"aF".repeat(32)));
        assert!(!fits("1234567") && !fits(&"z".repeat(64)) && !fits("p\u{e4}ssword1") && !fits(""));
        let t = profile("Tom & <Co>", b"\xF0\x01", Lock::Wpa2, Some("a<b&c\"d'e"));
        assert!(
            t.contains("<name>Tom &amp; &lt;Co&gt;</name>")
                && t.contains("<hex>F001</hex>")
                && t.contains("<keyMaterial>a&lt;b&amp;c&quot;d&apos;e</keyMaterial>")
        );
        assert!(!profile("x", b"x", Lock::Open, None).contains("sharedKey"));
    }
    /// Reads only: what is around, without names.
    #[test]
    #[ignore]
    fn around_here() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let w = Wlan::open().unwrap();
        let a = Around::new().unwrap();
        w.scan();
        std::thread::sleep(Duration::from_secs(12));
        for n in w.nets() {
            println!(
                "LINK net {} letters, {}%, {:?}, saved {}, here {}",
                n.name.chars().count(),
                n.signal,
                n.lock,
                n.saved.is_some(),
                n.here
            );
        }
        for d in a.devices() {
            println!(
                "LINK device {} letters, paired {}, connected {}, audio {}, symbol {:X}",
                d.name.chars().count(),
                d.paired,
                d.connected,
                d.audio,
                d.symbol.chars().next().unwrap() as u32
            );
        }
        println!("LINK in use known {}", w.current().is_some());
    }
    /// Windows checks what we would save, for networks that don't exist. Never connects.
    #[test]
    #[ignore]
    fn windows_takes_our_profiles() {
        let w = Wlan::open().unwrap();
        let was = w.current();
        for (i, (lock, p)) in [
            (Lock::Open, None),
            (Lock::Wpa, Some("12345678")),
            (Lock::Wpa2, Some("a<b&c\"d'e")),
            (Lock::Wpa2, Some(&*"aF".repeat(32))),
            (Lock::Wpa3, Some("correct horse")),
        ]
        .into_iter()
        .enumerate()
        {
            let name = format!("maclarp & test {i} 7f3a");
            assert!(w.old(&name).is_none());
            // Not joined by itself, should somebody have such a network.
            let e = w.save(
                &profile(&name, name.as_bytes(), lock, p).replace(">auto<", ">manual<"),
                WLAN_PROFILE_USER,
            );
            let old = w.old(&name);
            // What was there comes back the way it was.
            let again = old.as_ref().map(|(x, f)| w.save(x, f & WLAN_PROFILE_USER));
            w.forget(&name);
            println!(
                "LINK {lock:?}: saved {e}, read back {}, put back {again:?}, gone {}",
                old.is_some(),
                w.old(&name).is_none()
            );
            assert!(e == 0 && again == Some(0) && w.old(&name).is_none());
        }
        assert!(w.current() == was);
    }
}
