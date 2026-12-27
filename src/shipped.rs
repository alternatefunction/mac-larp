// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Menus of apps built on a browser. They hide theirs on Windows, but the shortcuts are listed in the program they ship with.
use crate::menu::{Act, Entry};
use std::path::Path;

/// Names of the menus, in order, and words that put an entry there.
const SORTS: [(&str, &[&str]); 6] = [
    (
        "Help",
        &["help", "shortcut", "about", "documentation", "feedback", "what's new"],
    ),
    (
        "Edit",
        &[
            "undo",
            "redo",
            "cut",
            "copy",
            "paste",
            "select",
            "find",
            "replace",
            "delete",
            "duplicate",
        ],
    ),
    (
        "View",
        &[
            "zoom",
            "actual size",
            "reload",
            "refresh",
            "full screen",
            "fullscreen",
            "sidebar",
            "panel",
            "toggle",
            "show",
            "hide",
            "tools",
            "devtools",
            "view",
            "theme",
            "palette",
            "terminal",
        ],
    ),
    (
        "Go",
        &["back", "forward", "next", "previous", "go to", "switch", "search"],
    ),
    (
        "File",
        &[
            "new",
            "open",
            "close",
            "save",
            "print",
            "settings",
            "preferences",
            "export",
            "import",
            "reopen",
            "quit",
            "exit",
            "lock",
        ],
    ),
    ("Actions", &[""]),
];
fn sort(label: &str) -> &'static str {
    let l = label.to_lowercase();
    // The first word says most: "Open Search" opens, it doesn't search.
    let first = l.split_whitespace().next().unwrap_or_default();
    SORTS
        .iter()
        .find(|(_, w)| w.contains(&first))
        .or_else(|| SORTS.iter().find(|(_, w)| w.iter().any(|w| l.contains(w))))
        .unwrap()
        .0
}

/// "CmdOrCtrl+Shift+N" as key codes and as it is written on Windows. None for keys of a Mac, or none we know.
fn keys(s: &str) -> Option<(Vec<u16>, String)> {
    let (mut codes, mut shown) = (vec![], vec![]);
    // The plus key itself is written "Ctrl++" or "Ctrl+Plus".
    let s = s.strip_suffix("++").map_or(s.to_string(), |s| format!("{s}+Plus"));
    for k in s.split('+') {
        let (c, n): (u16, &str) = match k.to_lowercase().as_str() {
            "cmdorctrl" | "commandorcontrol" | "ctrl" | "control" => (0x11, "Ctrl"),
            "shift" => (0x10, "Shift"),
            "alt" | "option" | "altgr" => (0x12, "Alt"),
            "plus" | "=" => (0xBB, "+"),
            "-" => (0xBD, "-"),
            "," => (0xBC, ","),
            "." => (0xBE, "."),
            "/" => (0xBF, "/"),
            ";" => (0xBA, ";"),
            "[" => (0xDB, "["),
            "]" => (0xDD, "]"),
            "\\" => (0xDC, "\\"),
            "`" => (0xC0, "`"),
            "'" => (0xDE, "'"),
            "tab" => (0x09, "Tab"),
            "enter" | "return" => (0x0D, "Enter"),
            "space" => (0x20, "Space"),
            "delete" => (0x2E, "Del"),
            "backspace" => (0x08, "Backspace"),
            "left" => (0x25, "←"),
            "up" => (0x26, "↑"),
            "right" => (0x27, "→"),
            "down" => (0x28, "↓"),
            "home" => (0x24, "Home"),
            "end" => (0x23, "End"),
            l if l.len() == 1 && l.as_bytes()[0].is_ascii_alphanumeric() => {
                let c = l.as_bytes()[0].to_ascii_uppercase();
                codes.push(c as u16);
                shown.push((c as char).to_string());
                continue;
            }
            l => {
                let n: u16 = l.strip_prefix('f')?.parse().ok().filter(|n| (1..=12).contains(n))?;
                codes.push(0x6F + n);
                shown.push(format!("F{n}"));
                continue;
            }
        };
        codes.push(c);
        shown.push(n.into());
    }
    // A lone letter would be typed.
    (codes.len() > 1 || codes[0] >= 0x70 && codes[0] < 0x7C).then(|| (codes, shown.join("+")))
}

/// The text in quotes right after `at`.
fn quoted(s: &str) -> Option<&str> {
    let q = s.chars().next().filter(|c| ['"', '\'', '`'].contains(c))?;
    let s = &s[1..];
    Some(&s[..s.find(q)?])
}
fn collect(b: &[u8]) -> Vec<(String, Vec<u16>, String)> {
    let mut v: Vec<(String, Vec<u16>, String)> = vec![];
    for at in memchr::memmem::find_iter(b, b"accelerator:") {
        let near = String::from_utf8_lossy(&b[at.saturating_sub(180)..at]).into_owned();
        let after = String::from_utf8_lossy(&b[at + 12..(at + 80).min(b.len())]).into_owned();
        let Some((codes, hint)) = quoted(after.trim_start()).and_then(keys) else {
            continue;
        };
        // Not past the entry before this one.
        let near = near.rsplit_once("accelerator:").map_or(near.as_str(), |x| x.1);
        let label = ["defaultMessage:", "label:"]
            .iter()
            .filter_map(|k| near.rfind(k).map(|i| (i, near[i + k.len()..].trim_start())))
            .max_by_key(|x| x.0)
            .and_then(|x| quoted(x.1));
        let Some(label) = label else { continue };
        let label = crate::appmenu::split(&label.replace("\\u2026", "…")).0;
        if !(2..=40).contains(&label.chars().count())
            || label.contains(['{', '$', '(', '\\'])
            || v.iter().any(|x| x.0 == label || x.1 == codes)
        {
            continue;
        }
        v.push((label, codes, hint));
    }
    v
}
pub fn menus(exe: &str) -> Vec<(String, Option<Vec<Entry>>)> {
    let file = Path::new(exe).with_file_name("resources").join("app.asar");
    // Bigger ones hold films or the like; the list itself is always near the program's code.
    if std::fs::metadata(&file).map_or(true, |m| m.len() > 400 << 20) {
        return vec![];
    }
    let all = std::fs::read(&file).map(|b| collect(&b)).unwrap_or_default();
    ["File", "Edit", "View", "Go", "Actions", "Help"]
        .into_iter()
        .filter_map(|n| {
            let v: Vec<Entry> = all
                .iter()
                .filter(|x| sort(&x.0) == n)
                .take(24)
                .map(|(l, k, h)| Entry::Item {
                    label: l.clone(),
                    hint: h.clone().into(),
                    act: Some(Act::Keys(k.clone())),
                    check: false,
                })
                .collect();
            // With only one or two of its own the ordinary menu is better.
            (v.len() > if n == "Edit" { 4 } else { 1 }).then(|| (n.to_string(), Some(v)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_entries_in_packed_code() {
        let js = br#"x={label:"New Chat",accelerator:"CmdOrCtrl+N",click:a},{label:t.f({defaultMessage:"Zoom In",id:"q"}),accelerator:"CmdOrCtrl+Plus"},{label:e,accelerator:"F5"},{label:"Mac",accelerator:"Command+Q"},{label:"Full Screen",accelerator:"F11"}"#;
        let v = collect(js);
        assert_eq!(
            v.iter().map(|x| (x.0.as_str(), x.2.as_str())).collect::<Vec<_>>(),
            [("New Chat", "Ctrl+N"), ("Zoom In", "Ctrl++"), ("Full Screen", "F11")]
        );
        assert_eq!(
            (
                sort("New Chat"),
                sort("Zoom In"),
                sort("Paste and Match Style"),
                sort("Keyboard Shortcuts"),
                sort("Mute")
            ),
            ("File", "View", "Edit", "Help", "Actions")
        );
        assert!(keys("N").is_none() && keys("Command+Q").is_none());
    }
    /// EXE=…: what an app's own files give.
    #[test]
    #[ignore]
    fn of() {
        let t = std::time::Instant::now();
        let v = menus(&std::env::var("EXE").unwrap());
        println!("SHIPPED in {} ms", t.elapsed().as_millis());
        for (n, e) in v {
            println!(
                "SHIPPED {n}: {}",
                e.iter()
                    .flatten()
                    .map(|e| match e {
                        Entry::Item { label, hint, .. } => format!("{label} [{hint}]"),
                        _ => "".into(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
}
