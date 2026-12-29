// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! New versions: asks GitHub for the latest release, and on a click fetches its installer and lets that take over.
use crate::win;
use crate::worker::Event;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR, w};
use winit::event_loop::EventLoopProxy;

const LATEST: &str = "https://api.github.com/repos/alternatefunction/mac-larp/releases/latest";
/// Nothing from anywhere else is ever opened or run.
const RELEASES: &str = "https://github.com/alternatefunction/mac-larp/releases/";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    pub version: String,
    /// Its page, with what is new.
    pub page: String,
    file: String,
    size: usize,
    sha256: String,
}
#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    Checking,
    Latest,
    New(Release),
    /// How much of it has arrived.
    Loading(f32),
    Starting,
    Failed(String),
}
static STATE: Mutex<State> = Mutex::new(State::Idle);
/// There is a new version; stays so while it is fetched, or if that fails.
static FOUND: AtomicBool = AtomicBool::new(false);

pub fn state() -> State {
    STATE.lock().unwrap().clone()
}
pub fn found() -> bool {
    FOUND.load(Relaxed)
}
fn set(proxy: &EventLoopProxy<Event>, s: State) {
    match s {
        State::New(_) => FOUND.store(true, Relaxed),
        State::Latest => FOUND.store(false, Relaxed),
        _ => {}
    }
    *STATE.lock().unwrap() = s;
    let _ = proxy.send_event(Event::Update);
}
#[cfg(feature = "offscreen")]
pub fn pretend(version: Option<&str>) {
    FOUND.store(version.is_some(), Relaxed);
    *STATE.lock().unwrap() = version.map_or(State::Idle, |v| {
        State::New(Release {
            version: v.into(),
            page: RELEASES.into(),
            file: String::new(),
            size: 17_000_000,
            sha256: String::new(),
        })
    });
}

/// The dot that tells of a new version: it pops up, and a ring runs out of it now and then. `t` is how long it has been
/// there, or None if nothing is to move.
pub fn dot(p: &egui::Painter, at: egui::Pos2, z: f32, c: egui::Color32, t: Option<f32>) {
    let mut r = 3.5 * z;
    if let Some(t) = t {
        let x = (t / 0.45).min(1.0) - 1.0;
        r *= (1.0 + 2.7 * x * x * x + 1.7 * x * x).max(0.0);
        let k = ((t - 0.3).max(0.0) / 1.8).fract();
        if t > 0.3 && k < 0.7 {
            let k = k / 0.7;
            let far = 1.0 - (1.0 - k).powi(3);
            p.circle_filled(at, (3.5 + 5.5 * far) * z, c.gamma_multiply(0.4 * (1.0 - k)));
        }
    }
    p.circle_filled(at, r, c);
}

/// Asks for the latest version. Nobody hears of it if it wasn't by hand and fails.
pub fn check(proxy: &EventLoopProxy<Event>, by_hand: bool) {
    if win::AWAY != 0 {
        return println!("would ask for updates");
    }
    if matches!(state(), State::Checking | State::Loading(_) | State::Starting) {
        return;
    }
    let (proxy, before) = (proxy.clone(), state());
    if by_hand {
        set(&proxy, State::Checking);
    }
    std::thread::spawn(move || {
        let found = fetch(LATEST, 2_000_000, |_| {}).and_then(|b| newer(&b, VERSION));
        // An update that was started meanwhile goes on.
        if !by_hand && matches!(state(), State::Loading(_) | State::Starting) {
            return;
        }
        set(
            &proxy,
            match found {
                Ok(Some(r)) => State::New(r),
                Ok(None) => State::Latest,
                Err(e) if by_hand => State::Failed(e),
                Err(_) => before,
            },
        );
    });
}
/// Fetches the installer, makes sure that it is the one that was released, and starts it. It closes us, keeps the
/// settings, and opens the new version.
pub fn install(proxy: &EventLoopProxy<Event>, r: Release) {
    if win::AWAY != 0 {
        return println!("would update to {}", r.version);
    }
    if matches!(state(), State::Loading(_) | State::Starting) {
        return;
    }
    let proxy = proxy.clone();
    set(&proxy, State::Loading(0.0));
    std::thread::spawn(move || {
        let run = || -> Result<(), String> {
            let mut last = 0.0;
            let data = fetch(&r.file, r.size, |n| {
                let part = n as f32 / r.size.max(1) as f32;
                if part - last > 0.01 {
                    last = part;
                    set(&proxy, State::Loading(part));
                }
            })?;
            if data.len() != r.size || sha256(&data)? != r.sha256 {
                return Err("The download is damaged, so it wasn't opened".into());
            }
            let dir = std::env::temp_dir().join(format!("{FOLDER}{}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(|_| "It can't be saved")?;
            let file = dir.join(format!("mac-larp-setup-{}.exe", r.version));
            std::fs::write(&file, data).map_err(|_| "It can't be saved")?;
            set(&proxy, State::Starting);
            // The installer never needs administrator rights, and mustn't get them from us.
            let opened = if win::is_admin() {
                win::open_as_user(&file.to_string_lossy(), "--quiet", "").is_ok()
            } else {
                std::process::Command::new(&file).arg("--quiet").spawn().is_ok()
            };
            if !opened {
                return Err("Windows didn't let the installer open".into());
            }
            Ok(())
        };
        if let Err(e) = run() {
            crate::config::log(&format!("the update failed: {e}"));
            set(&proxy, State::Failed(e));
        }
    });
}

/// Where an installer is put, with a number after it.
const FOLDER: &str = "mac-larp-update-";
/// Takes away the installers of earlier updates. One that still runs stays until the next start.
pub fn tidy() {
    for f in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        if is_ours(&f.file_name().to_string_lossy()) {
            let _ = std::fs::remove_dir_all(f.path());
        }
    }
}
fn is_ours(folder: &str) -> bool {
    folder.strip_prefix(FOLDER).is_some_and(|n| n.parse::<u32>().is_ok())
}

fn number(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let n = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(n)
}
/// The release GitHub tells of, if it is newer than `than`.
fn newer(answer: &[u8], than: &str) -> Result<Option<Release>, String> {
    let odd = || "GitHub's answer makes no sense".to_string();
    let j: serde_json::Value = serde_json::from_slice(answer).map_err(|_| odd())?;
    let tag = j["tag_name"].as_str().ok_or_else(odd)?;
    let new = number(tag).ok_or_else(odd)?;
    if Some(new) <= number(than) {
        return Ok(None);
    }
    let version = tag.trim_start_matches('v').to_string();
    let name = format!("mac-larp-setup-{version}.exe");
    let file = j["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"] == name.as_str()))
        .ok_or("The new version has no installer yet")?;
    let (url, page) = (
        file["browser_download_url"].as_str().unwrap_or_default(),
        j["html_url"].as_str().unwrap_or_default(),
    );
    let sha256 = file["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .unwrap_or_default();
    let size = file["size"].as_u64().unwrap_or(0) as usize;
    if !url.starts_with(RELEASES)
        || !page.starts_with(RELEASES)
        || sha256.len() != 64
        || size == 0
        || size > 200_000_000
    {
        return Err(odd());
    }
    Ok(Some(Release {
        version,
        page: page.into(),
        file: url.into(),
        size,
        sha256: sha256.to_lowercase(),
    }))
}

fn sha256(data: &[u8]) -> Result<String, String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }
        .ok()
        .map_err(|_| "The download can't be checked")?;
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Result<Self, String> {
        if h.is_null() { Err(offline()) } else { Ok(Self(h)) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn offline() -> String {
    "GitHub can't be reached".into()
}
/// What is at an https address, up to `most` bytes; `so_far` hears how many have come.
fn fetch(url: &str, most: usize, mut so_far: impl FnMut(usize)) -> Result<Vec<u8>, String> {
    let (host, path) = url
        .strip_prefix("https://")
        .and_then(|u| u.split_once('/'))
        .ok_or_else(offline)?;
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("mac-larp"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 20_000);
        let server = Handle::new(WinHttpConnect(
            session.0,
            &HSTRING::from(host),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        // Redirects are followed, but never away from https.
        let ask = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &HSTRING::from(format!("/{path}")),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(ask.0, None, None, 0, 0, 0).map_err(|_| offline())?;
        WinHttpReceiveResponse(ask.0, std::ptr::null_mut()).map_err(|_| offline())?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(
            ask.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut code as *mut _ as _),
            &mut n,
            std::ptr::null_mut(),
        )
        .map_err(|_| offline())?;
        if code != 200 {
            return Err(match code {
                403 | 429 => "GitHub was asked too often; try again in an hour".into(),
                c => format!("GitHub answered with error {c}"),
            });
        }
        let (mut all, mut part) = (vec![], vec![0u8; 65536]);
        loop {
            let mut n = 0;
            WinHttpReadData(ask.0, part.as_mut_ptr() as _, part.len() as u32, &mut n).map_err(|_| offline())?;
            if n == 0 {
                return Ok(all);
            }
            all.extend_from_slice(&part[..n as usize]);
            if all.len() > most {
                return Err("GitHub sent more than it should".into());
            }
            so_far(all.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn answer(tag: &str, url: &str, digest: &str) -> Vec<u8> {
        let v = tag.trim_start_matches('v');
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("{RELEASES}tag/{tag}"),
            "assets": [
                { "name": format!("mac-larp-setup-{v}.exe.sha256"), "size": 91 },
                { "name": format!("mac-larp-setup-{v}.exe"), "size": 5, "browser_download_url": url, "digest": digest },
            ],
        })
        .to_string()
        .into_bytes()
    }
    #[test]
    fn only_folders_of_updates_are_taken_away() {
        assert!(is_ours(&format!("{FOLDER}{}", std::process::id())));
        for other in [
            "",
            "mac-larp",
            FOLDER,
            "mac-larp-update-notes",
            "my-mac-larp-update-1",
            "mac-larp-update-1.txt",
        ] {
            assert!(!is_ours(other), "{other}");
        }
    }
    #[test]
    fn only_a_newer_release_of_ours_counts() {
        let (ours, sum) = (
            format!("{RELEASES}download/x.exe"),
            format!("sha256:{}", "AB".repeat(32)),
        );
        let ask = |tag: &str, url: &str, sum: &str| newer(&answer(tag, url, sum), "0.9.0");
        let r = ask("v0.10.0", &ours, &sum).unwrap().expect("0.10 is newer than 0.9");
        assert_eq!((r.version.as_str(), r.sha256), ("0.10.0", "ab".repeat(32)));
        for old in ["v0.9.0", "v0.8.12", "v0.0.1"] {
            assert_eq!(ask(old, &ours, &sum), Ok(None), "{old}");
        }
        assert!(
            ask("v1.0.0", "https://example.com/x.exe", &sum).is_err(),
            "from elsewhere"
        );
        assert!(ask("v1.0.0", &ours, "").is_err(), "nothing to check it with");
        assert!(ask("soon", &ours, &sum).is_err() && newer(b"<html>", "0.9.0").is_err());
        assert!(newer(br#"{"tag_name":"v2.0.0","html_url":"","assets":[]}"#, "0.9.0").is_err());
    }
    #[test]
    fn downloads_are_checked() {
        assert_eq!(
            sha256(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    /// Asks the real GitHub, and fetches the installer without running it.
    #[test]
    #[ignore = "uses the network"]
    fn the_real_release() {
        let answer = fetch(LATEST, 2_000_000, |_| {}).unwrap();
        assert_eq!(newer(&answer, "99.0.0"), Ok(None));
        let r = newer(&answer, "0.0.1").unwrap().unwrap();
        let mut steps = 0;
        let data = fetch(&r.file, r.size, |_| steps += 1).unwrap();
        println!("{} has {} bytes in {steps} parts", r.version, data.len());
        assert_eq!((data.len(), sha256(&data).unwrap()), (r.size, r.sha256));
    }
}
