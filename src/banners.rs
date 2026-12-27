// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Windows' own notification popups: turned off app by app, and put back the way they were.
//! The notifications themselves still reach Windows' list, which is where ours come from.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR, w};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

/// What was there before, None being nothing, and the program that changed it.
#[derive(Default, Serialize, Deserialize, PartialEq, Debug)]
struct Before {
    by: u32,
    apps: BTreeMap<String, Option<u32>>,
}

fn load(store: &Path) -> Option<Before> {
    serde_json::from_str(&std::fs::read_to_string(store).ok()?).ok()
}
fn save(store: &Path, b: &Before) -> bool {
    serde_json::to_string_pretty(b).is_ok_and(|s| std::fs::write(store, s).is_ok())
}

/// Every app with settings here. One named by its path is a key within keys, one for each folder.
fn apps(key: &str) -> Vec<String> {
    let mut out = vec![];
    walk(key, "", 0, &mut out);
    out
}
fn walk(root: &str, at: &str, deep: u8, out: &mut Vec<String>) {
    let (mut k, mut subs, mut values) = (HKEY::default(), vec![], 0u32);
    let path = if at.is_empty() {
        root.to_string()
    } else {
        format!("{root}\\{at}")
    };
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_READ, &mut k).is_err() {
            return;
        }
        let _ = RegQueryInfoKeyW(
            k,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        );
        loop {
            let (mut b, mut n) = ([0u16; 512], 512);
            if RegEnumKeyExW(
                k,
                subs.len() as u32,
                Some(PWSTR(b.as_mut_ptr())),
                &mut n,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            subs.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        let _ = RegCloseKey(k);
    }
    // Mere folders have no settings of their own.
    if deep > 0 && (values > 0 || (deep == 1 && subs.is_empty())) {
        out.push(at.to_string());
    }
    if deep < 16 {
        for n in subs {
            walk(
                root,
                &if at.is_empty() { n } else { format!("{at}\\{n}") },
                deep + 1,
                out,
            );
        }
    }
}
fn get(key: &str, app: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(format!("{key}\\{app}")),
            w!("ShowBanner"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        )
    }
    .is_ok()
    .then_some(v)
}
fn put(key: &str, app: &str, v: Option<u32>) {
    let k = HSTRING::from(format!("{key}\\{app}"));
    unsafe {
        let _ = match v {
            Some(v) => RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &k,
                w!("ShowBanner"),
                REG_DWORD.0,
                Some(&v as *const _ as _),
                4,
            ),
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, &k, w!("ShowBanner")),
        };
    }
}

/// Turns the popups of all known apps and of `more` off. What was there is written down first.
fn off_in(key: &str, store: &Path, by: u32, more: &[&str]) {
    let mut b = load(store).unwrap_or_default();
    let mut todo = vec![];
    for a in apps(key)
        .into_iter()
        .chain(more.iter().filter(|a| !a.is_empty()).map(|a| a.to_string()))
    {
        // Switched off by the user: that stays theirs.
        if get(key, &a) == Some(0) {
            continue;
        }
        if !b.apps.contains_key(&a) {
            b.apps.insert(a.clone(), get(key, &a));
        }
        todo.push(a);
    }
    if todo.is_empty() && b.by == by {
        return;
    }
    b.by = by;
    if save(store, &b) {
        for a in todo {
            put(key, &a, Some(0));
        }
    }
}
/// Puts everything back; `by` only what that program changed.
fn on_in(key: &str, store: &Path, by: Option<u32>) {
    let Some(b) = load(store) else { return };
    if by.is_some_and(|p| p != b.by) {
        return;
    }
    for (a, v) in &b.apps {
        if get(key, a) == Some(0) {
            put(key, a, *v);
        }
    }
    let _ = std::fs::remove_file(store);
}
/// Whether the user has switched this app's popups off.
fn unwanted_in(key: &str, store: &Path, app: &str) -> bool {
    get(key, app) == Some(0) && !load(store).is_some_and(|b| b.apps.contains_key(app))
}

fn store() -> std::path::PathBuf {
    crate::config::path().with_file_name("windows-popups.json")
}
pub fn off(more: &[&str]) {
    if crate::win::AWAY == 0 {
        off_in(KEY, &store(), std::process::id(), more);
    }
}
pub fn on(by: Option<u32>) {
    if crate::win::AWAY == 0 {
        on_in(KEY, &store(), by);
    }
}
pub fn unwanted(app: &str) -> bool {
    crate::win::AWAY == 0 && unwanted_in(KEY, &store(), app)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn everything_goes_back_the_way_it_was() {
        let key = format!(r"Software\maclarp-test-{}", std::process::id());
        let store = std::env::temp_dir().join(format!("maclarp-banners-{}.json", std::process::id()));
        for (a, v) in [("one", Some(1)), ("theirs", Some(0))] {
            put(&key, a, v);
        }
        unsafe {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(format!("{key}\\none")),
                w!("Other"),
                REG_DWORD.0,
                Some(&7u32 as *const _ as _),
                4,
            );
        }
        let deep = r"C:\Some Folder\app.exe";
        unsafe {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(format!("{key}\\{deep}")),
                w!("Other"),
                REG_DWORD.0,
                Some(&7u32 as *const _ as _),
                4,
            );
        }
        off_in(&key, &store, 5, &["new", r"D:\new.exe"]);
        assert_eq!(
            ["one", "theirs", "none", "new", deep, r"D:\new.exe"].map(|a| get(&key, a)),
            [Some(0); 6]
        );
        assert_eq!(
            ["C:", r"C:\Some Folder", "D:"].map(|a| get(&key, a)),
            [None; 3],
            "folders aren't apps"
        );
        assert!(unwanted_in(&key, &store, "theirs") && !unwanted_in(&key, &store, "one"));
        // A restart after a crash must not take the zeros for what the user wanted.
        off_in(&key, &store, 6, &[]);
        on_in(&key, &store, Some(5));
        assert_eq!(get(&key, "one"), Some(0), "someone else's by now");
        on_in(&key, &store, Some(6));
        assert_eq!(
            ["one", "theirs", "none", "new"].map(|a| get(&key, a)),
            [Some(1), Some(0), None, None]
        );
        assert_eq!([deep, r"D:\new.exe"].map(|a| get(&key, a)), [None; 2]);
        assert!(!store.exists());
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&key));
        }
    }
}
