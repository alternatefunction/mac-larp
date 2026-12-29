// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Commands typed into the search, understood as Windows' own Run does: programs by their name, files, folders and
//! addresses, with whatever else is behind them. What is typed is never written down anywhere.
use crate::win;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::core::HSTRING;

/// What is to be opened, and what it is told.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub file: String,
    pub args: String,
}

/// Every way to part it into a file and the rest, the longest file first: names may have spaces in them.
fn ways(s: &str) -> Vec<Line> {
    let line = |file: &str, args: &str| Line {
        file: file.trim().into(),
        args: args.trim().into(),
    };
    if let Some(rest) = s.strip_prefix('"') {
        return match rest.split_once('"') {
            Some((file, args)) => vec![line(file, args)],
            None => vec![line(rest, "")],
        };
    }
    let spaces = s.char_indices().rev().filter(|(_, c)| c.is_whitespace());
    std::iter::once(line(s, ""))
        .chain(spaces.map(|(i, _)| line(&s[..i], &s[i..])))
        .filter(|l| !l.file.is_empty())
        .collect()
}
/// `%name%` becomes what that stands for.
fn expand(s: &str) -> String {
    if !s.contains('%') {
        return s.into();
    }
    let mut b = vec![0u16; 4096];
    let n = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(s), Some(&mut b)) } as usize;
    if n == 0 || n > b.len() {
        return s.into();
    }
    String::from_utf16_lossy(&b[..n - 1])
}
/// On another computer. Looking there may take many seconds, so it is believed to be there.
fn far(p: &str) -> bool {
    const REMOTE: u32 = 4;
    p.starts_with(r"\\")
        || p.get(..2)
            .is_some_and(|d| d.ends_with(':') && unsafe { GetDriveTypeW(&HSTRING::from(format!("{d}\\"))) } == REMOTE)
}
/// The beginning of an address that some program here opens, such as `ms-settings:` or `shell:`.
fn address(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once(':') else {
        return false;
    };
    let fine = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    if scheme.len() < 2 || !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.chars().all(fine) {
        return false;
    }
    let known = ["http", "https", "shell"]
        .iter()
        .any(|k| scheme.eq_ignore_ascii_case(k));
    if known {
        return rest.trim_matches('/').len() > 1;
    }
    win::has_scheme(scheme)
}
/// A program by the name it goes by in Run.
fn program(name: &str) -> bool {
    if name.contains(['\\', '/', ':', '*', '?', '<', '>', '|', '"']) {
        return false;
    }
    let dots = Path::new(name).extension().is_some();
    let names: Vec<String> = if dots {
        vec![name.into()]
    } else {
        let kinds = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        kinds.split(';').map(|k| format!("{name}{k}")).collect()
    };
    let exe = if dots { name.to_string() } else { format!("{name}.exe") };
    let key = HSTRING::from(format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}"));
    if [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .iter()
        .any(|k| win::has_key(*k, &key))
    {
        return true;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|d| d.is_absolute() && !far(&d.to_string_lossy()))
        .any(|d| names.iter().any(|n| d.join(n).is_file()))
}
fn opens(file: &str) -> bool {
    if far(file) {
        // Just the name of a computer is something, but two strokes aren't.
        return file.trim_start_matches('\\').len() > 1;
    }
    let p = Path::new(file);
    p.is_absolute() && p.exists() || address(file) || program(file) || home().join(file).is_file() && file.contains('.')
}
/// Where Run starts.
fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map_or_else(PathBuf::new, PathBuf::from)
}

/// What Windows' Run would open for this, or None if it would only complain.
pub fn line(typed: &str) -> Option<Line> {
    let s = expand(typed.trim());
    // Nobody types that much, and every part of it is looked for.
    if s.chars().count() < 2 || s.len() > 1000 {
        return None;
    }
    ways(&s)
        .into_iter()
        .take(12)
        .chain(ways(&s).pop())
        .find(|l| opens(&l.file))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parts(s: &str) -> Option<(String, String)> {
        line(s).map(|l| (l.file, l.args))
    }
    fn is(file: &str, args: &str) -> Option<(String, String)> {
        Some((file.into(), args.into()))
    }
    #[test]
    fn commands_are_parted_as_run_does() {
        // All of these come with every Windows.
        assert_eq!(parts("cmd"), is("cmd", ""));
        assert_eq!(parts(" ipconfig /all "), is("ipconfig", "/all"));
        assert_eq!(parts("services.msc"), is("services.msc", ""));
        assert_eq!(parts("cmd /k echo a  b"), is("cmd", "/k echo a  b"));
        let windows = std::env::var("windir").unwrap();
        assert_eq!(parts("%windir%"), is(&windows, ""));
        let pad = format!(r"{windows}\notepad.exe");
        assert_eq!(parts(&format!("\"{pad}\" a b.txt")), is(&pad, "a b.txt"));
        assert_eq!(parts(&format!("{pad} a b.txt")), is(&pad, "a b.txt"));
        assert_eq!(parts("ms-settings:display"), is("ms-settings:display", ""));
        assert_eq!(parts("shell:startup"), is("shell:startup", ""));
        assert_eq!(parts("https://example.com/a"), is("https://example.com/a", ""));
        // It isn't asked whether that computer is there.
        assert_eq!(parts(r"\\nobody\files"), is(r"\\nobody\files", ""));
    }
    #[test]
    fn whatever_is_no_command_is_left_alone() {
        for s in [
            "",
            "c",
            "qqzz",
            "what is this",
            "2*21",
            "a: b",
            "note: buy milk",
            r"C:\not\there",
            r"\\",
            "%nothing here%",
            "\"",
            "https:",
            &"cmd ".repeat(900),
        ] {
            assert_eq!(line(s), None, "{s:?}");
        }
    }
}
