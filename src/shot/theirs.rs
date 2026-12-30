// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Windows' setting that has Print Screen open the Snipping Tool: off while that key is ours, and put back the way it
//! was.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const KEY: &str = r"Control Panel\Keyboard";
const NAME: PCWSTR = w!("PrintScreenKeyForSnippingEnabled");

/// What was there before, None being nothing, and the program that changed it.
#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Before {
    by: u32,
    was: Option<u32>,
}

fn store() -> PathBuf {
    crate::config::path().with_file_name("print-screen.json")
}
fn load(store: &Path) -> Option<Before> {
    serde_json::from_str(&std::fs::read_to_string(store).ok()?).ok()
}
fn get(key: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let to = Some(&mut v as *mut _ as _);
    let key = HSTRING::from(key);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, NAME, RRF_RT_REG_DWORD, None, to, Some(&mut n)) }
        .is_ok()
        .then_some(v)
}
fn put(key: &str, v: Option<u32>) -> bool {
    let key = HSTRING::from(key);
    unsafe {
        match v {
            Some(v) => {
                let from = Some(&v as *const _ as _);
                RegSetKeyValueW(HKEY_CURRENT_USER, &key, NAME, REG_DWORD.0, from, 4)
            }
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, NAME),
        }
    }
    .is_ok()
}

/// What was there is written down first; if that can't be, nothing is changed.
fn off_in(key: &str, store: &Path, by: u32) {
    // After a crash it still says how it was before that.
    let was = load(store).map_or_else(|| get(key), |b| b.was);
    let written = serde_json::to_string(&Before { by, was }).is_ok_and(|s| std::fs::write(store, s).is_ok());
    if written && get(key) != Some(0) {
        put(key, Some(0));
    }
}
/// `by` only what that copy of us changed.
fn back_in(key: &str, store: &Path, by: Option<u32>) {
    let Some(b) = load(store).filter(|b| by.is_none_or(|by| b.by == by)) else {
        return;
    };
    // Whoever turned it on again meanwhile wanted it so.
    if get(key) != Some(0) || b.was == Some(0) || put(key, b.was) {
        let _ = std::fs::remove_file(store);
    }
}

/// Whether the key is ours. Only a change does anything.
pub fn keep_off(off: bool) {
    static NOW: Mutex<Option<bool>> = Mutex::new(None);
    if crate::win::AWAY != 0 || NOW.lock().unwrap().replace(off) == Some(off) {
        return;
    }
    if off {
        off_in(KEY, &store(), std::process::id());
    } else {
        back_in(KEY, &store(), None);
    }
}
pub fn give_back(by: Option<u32>) {
    if crate::win::AWAY == 0 {
        back_in(KEY, &store(), by);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_setting_goes_back_the_way_it_was() {
        let id = std::process::id();
        let key = format!(r"Software\maclarp-test-print-{id}");
        let store = std::env::temp_dir().join(format!("maclarp-print-{id}.json"));
        for was in [None, Some(1), Some(0)] {
            put(&key, was);
            off_in(&key, &store, 1);
            assert_eq!(get(&key), Some(0));
            // Started again after a crash.
            off_in(&key, &store, 2);
            back_in(&key, &store, Some(1));
            assert_eq!(get(&key), Some(0), "another copy has it now");
            back_in(&key, &store, Some(2));
            assert_eq!(get(&key), was);
            assert!(!store.exists());
        }
        off_in(&key, &store, 1);
        put(&key, Some(1));
        back_in(&key, &store, None);
        assert_eq!(get(&key), Some(1), "turned on by hand meanwhile");
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&key)) };
    }
}
