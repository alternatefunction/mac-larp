// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Menus of any app, read off the screen with the text recognition of Windows. It is for apps that draw their menus
//! themselves and tell nobody about them. It goes by what is there only, never by which app it is.
use crate::config::detail;
use crate::menu::{Act, Entry};
use crate::win;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// How far below the top of a window its menu names are looked for.
const STRIP: f32 = 72.0;
/// Opening submenus one after the other takes no longer than this.
const PATIENCE: Duration = Duration::from_millis(3500);
/// Names of menus that nearly every app has, in the languages Windows is used in most. Three of them side by side are
/// a menu; the names next to them may be anything.
const USUAL: &[&str] = &[
    "file",
    "edit",
    "view",
    "help",
    "window",
    "tools",
    "insert",
    "format",
    "options",
    "selection",
    "go",
    "run",
    "datei",
    "bearbeiten",
    "ansicht",
    "hilfe",
    "fenster",
    "extras",
    "einfügen",
    "optionen", //
    "fichier",
    "edition",
    "édition",
    "affichage",
    "aide",
    "fenêtre",
    "outils",
    "insertion", //
    "archivo",
    "editar",
    "edición",
    "ver",
    "ayuda",
    "ventana",
    "herramientas",
    "insertar", //
    "arquivo",
    "ficheiro",
    "exibir",
    "ajuda",
    "janela",
    "ferramentas",
    "inserir", //
    "modifica",
    "visualizza",
    "aiuto",
    "finestra",
    "strumenti",
    "inserisci", //
    "bestand",
    "bewerken",
    "beeld",
    "venster",
    "plik",
    "edycja",
    "widok",
    "pomoc",
    "okno",
    "narzędzia", //
    "arkiv",
    "redigera",
    "visa",
    "hjälp",
    "dosya",
    "düzen",
    "görünüm",
    "yardım",
    "pencere", //
    "файл",
    "правка",
    "вид",
    "справка",
    "помощь",
    "окно",
    "сервис",
    "инструменты",
];

/// Left, top, right, bottom.
type Area = (i32, i32, i32, i32);
/// Shades of grey, row by row.
struct Picture {
    px: Vec<u8>,
    at: Area,
}
#[derive(Clone, Debug, PartialEq)]
struct Word {
    text: String,
    r: Area,
}
impl Picture {
    fn wide(&self) -> i32 {
        self.at.2 - self.at.0
    }
    /// At a place on the screen.
    fn get(&self, x: i32, y: i32) -> Option<u8> {
        let (l, t, r, b) = self.at;
        ((l..r).contains(&x) && (t..b).contains(&y)).then(|| self.px[((y - t) * (r - l) + x - l) as usize])
    }
    fn of(rgba: &[u8], at: Area) -> Self {
        let px = rgba
            .chunks_exact(4)
            .map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8)
            .collect();
        Self { px, at }
    }
    fn take(at: Area) -> Option<Self> {
        let (w, h) = (at.2 - at.0, at.3 - at.1);
        (win::AWAY == 0 && w > 0 && h > 0).then_some(())?;
        Some(Self::of(&win::look_at(at.0, at.1, w, h)?, at))
    }
    /// How much of an area is different in another picture of the same place, `0..=1`.
    fn change(&self, other: &Self, (l, t, r, b): Area) -> f32 {
        let (mut all, mut new) = (0, 0);
        for y in t..b {
            for x in l..r {
                if let (Some(a), Some(b)) = (self.get(x, y), other.get(x, y)) {
                    all += 1;
                    new += (a.abs_diff(b) > 12) as u32;
                }
            }
        }
        if all == 0 { 0.0 } else { new as f32 / all as f32 }
    }
}

impl Picture {
    /// The part that is new since another picture of the same place, with some room around it.
    fn news(&self, old: &Self, from: i32) -> Option<Self> {
        let (l, t, r, b) = self.at;
        let mut a = (r, b, l, t);
        for y in t..b {
            for x in l.max(from)..r {
                if self
                    .get(x, y)
                    .zip(old.get(x, y))
                    .is_some_and(|(p, q)| p.abs_diff(q) > 12)
                {
                    a = (a.0.min(x), a.1.min(y), a.2.max(x + 1), a.3.max(y + 1));
                }
            }
        }
        let a = (
            (a.0 - 24).max(l),
            (a.1 - 24).max(t),
            (a.2 + 24).min(r),
            (a.3 + 24).min(b),
        );
        // The recognition needs a picture of some size.
        (a.2 - a.0 >= 40 && a.3 - a.1 >= 40).then(|| Self {
            px: (a.1..a.3)
                .flat_map(|y| {
                    let i = ((y - t) * (r - l)) as usize;
                    self.px[i + (a.0 - l) as usize..i + (a.2 - l) as usize].iter().copied()
                })
                .collect(),
            at: a,
        })
    }
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}
fn high(w: &Word) -> i32 {
    (w.r.3 - w.r.1).max(1)
}
fn middle(r: Area) -> (i32, i32) {
    ((r.0 + r.2) / 2, (r.1 + r.3) / 2)
}
fn around(a: Area, b: Area) -> Area {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}
/// What two readings of the same name have in common, even where letters look alike.
fn plain(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| match c {
            '1' | 'i' | '|' => 'l',
            '0' => 'o',
            c => c,
        })
        .collect()
}

/// Words that are in the menus of most apps. Where the readings of a word differ, one of these is right.
const COMMON: &[&str] = &[
    "new",
    "open",
    "save",
    "close",
    "print",
    "exit",
    "quit",
    "undo",
    "redo",
    "cut",
    "copy",
    "paste",
    "delete",
    "find",
    "replace",
    "select",
    "all",
    "as",
    "recent",
    "file",
    "files",
    "folder",
    "window",
    "windows",
    "tab",
    "in",
    "out",
    "zoom",
    "project",
    "editor",
    "edit",
    "view",
    "help",
    "about",
    "settings",
    "preferences",
    "import",
    "export",
    "next",
    "previous",
    "back",
    "forward",
    "line",
    "word",
    "toggle",
    "show",
    "hide",
    "left",
    "right",
    "up",
    "down",
    "full",
    "screen",
    "page",
    "add",
    "remove",
    "rename",
    "duplicate",
    "move",
    "to",
    "go",
    "run",
    "start",
    "stop",
    "debug",
    "terminal",
    "panel",
    "search",
    "check",
    "for",
    "updates",
    "documentation",
    "keyboard",
    "shortcuts",
    "insert",
    "image",
    "layer",
    "text",
    "format",
    "tools",
    "options",
    "properties",
    "reset",
    "clear",
    "definition",
    "command",
];
/// One can only read one picture at a time.
type Eyes = [OcrEngine; 4];
/// None where Windows has no text recognition for the user's languages.
fn eyes() -> Option<Eyes> {
    let one = || OcrEngine::TryCreateFromUserProfileLanguages().ok();
    Some([one()?, one()?, one()?, one()?])
}
/// Every size of the letters is misread in its own way now and then, so several readings vote on each word.
fn recognise(eyes: &Eyes, p: &Picture) -> windows::core::Result<Vec<Word>> {
    use image::imageops::FilterType::{CatmullRom, Triangle};
    // All at once: whoever clicked is waiting.
    let [engine, rest @ ..] = eyes;
    std::thread::scope(|s| {
        let how = [(3, Triangle), (1, Triangle), (2, CatmullRom)];
        let others: Vec<_> = rest
            .iter()
            .zip(how)
            .map(|(e, (k, f))| s.spawn(move || read_at(e, p, k, f)))
            .collect();
        let first = read_at(engine, p, 2, Triangle);
        let others: Vec<Vec<Word>> = others.into_iter().filter_map(|t| t.join().ok()?.ok()).collect();
        Ok(vote(first?, &others))
    })
}
fn vote(first: Vec<Word>, others: &[Vec<Word>]) -> Vec<Word> {
    let same = |a: &Word, b: &Word| {
        let wide = a.r.2.min(b.r.2) - a.r.0.max(b.r.0);
        wide * 2 > (a.r.2 - a.r.0).min(b.r.2 - b.r.0) && (a.r.1..=a.r.3).contains(&middle(b.r).1)
    };
    let mut out = first;
    // What two of the others see is there, even if the first one missed it.
    for (i, o) in others.iter().enumerate() {
        for w in o {
            if !out.iter().any(|x| same(x, w)) && others[i + 1..].iter().any(|o| o.iter().any(|x| same(x, w))) {
                out.push(w.clone());
            }
        }
    }
    let common = |s: &str| COMMON.contains(&s.trim_end_matches(['.', '…']).to_lowercase().as_str());
    for w in &mut out {
        let mut said = vec![w.text.clone()];
        said.extend(
            others
                .iter()
                .map(|o| {
                    o.iter()
                        .filter(|x| same(w, x) && (x.r.2 - x.r.0) * 5 <= (w.r.2 - w.r.0) * 7 + 10)
                        .map(|x| x.text.as_str())
                        .collect::<String>()
                })
                .filter(|s| !s.is_empty()),
        );
        let keys = |s: &str| s.contains('+') && shortcut(s).is_some();
        let votes = |s: &String| (common(s) || keys(s), said.iter().filter(|o| *o == s).count());
        // The first of the best.
        if let Some(best) = said.iter().rev().max_by_key(|s| votes(s)) {
            w.text = best.clone();
        }
    }
    out
}
/// The key that is held for a shortcut. One letter of it may be misread; nothing else looks like these.
fn held(s: &str) -> Option<&'static str> {
    const HELD: [(&str, &str); 6] = [
        ("ctrl", "Ctrl"),
        ("strg", "Ctrl"),
        ("shift", "Shift"),
        ("alt", "Alt"),
        ("win", "Win"),
        ("super", "Win"),
    ];
    let s: Vec<char> = plain(s).chars().collect();
    HELD.iter()
        .find(|(k, _)| {
            let k: Vec<char> = plain(k).chars().collect();
            let wrong = k.iter().zip(&s).filter(|(a, b)| a != b).count();
            k.len() == s.len() && wrong <= (k.len() > 3) as usize
        })
        .map(|k| k.1)
}
/// The letter O and the number 0 look the same in many fonts. What the entry does tells which it is, or it stays away.
fn round(s: String, label: &str) -> Option<String> {
    let Some(rest) = s.strip_suffix(['O', '0']).filter(|r| r.ends_with('+')) else {
        return Some(s);
    };
    let label = label.to_lowercase();
    let says = |v: &[&str]| v.iter().any(|w| label.contains(w));
    if says(&["open", "symbol", "outline", "output"]) {
        Some(format!("{rest}O"))
    } else if says(&["zoom", "reset", "actual", "fit"]) {
        Some(format!("{rest}0"))
    } else {
        None
    }
}
/// A shortcut as it is written everywhere, or nothing where it wasn't read for sure: a wrong one is worse than none.
fn shortcut(s: &str) -> Option<String> {
    const KEYS: [&str; 20] = [
        "Del",
        "Delete",
        "Esc",
        "Escape",
        "Enter",
        "Tab",
        "Space",
        "Backspace",
        "Home",
        "End",
        "Insert",
        "Ins",
        "PgUp",
        "PgDn",
        "Left",
        "Right",
        "Up",
        "Down",
        "PageUp",
        "PageDown",
    ];
    // Two shortcuts one after the other: "Ctrl+K Ctrl+S".
    let tidy = s
        .replace(" +", "+")
        .replace("+ ", "+")
        .replace(" -", "-")
        .replace("- ", "-");
    // "Ctrl+F 11" is one key that was read in pieces.
    let mut parts: Vec<String> = vec![];
    for part in tidy.split_whitespace() {
        let digits = part.chars().all(|c| "0123456789lI|•".contains(c));
        match parts.last_mut() {
            Some(l)
                if digits
                    && l.rsplit(['+', '-'])
                        .next()
                        .is_some_and(|k| k == "F" || f_key(k).is_some()) =>
            {
                l.push_str(&part.replace('•', ""))
            }
            _ => parts.push(part.into()),
        }
    }
    let mut all = vec![];
    for part in parts.iter().map(String::as_str) {
        // The last key may be a plus or a minus itself.
        let (head, last) = match part.char_indices().rev().nth(1) {
            Some((i, '+' | '-')) => (&part[..i], &part[i + 1..]),
            _ => part.rsplit_once(['+', '-']).unwrap_or(("", part)),
        };
        let mut v: Vec<String> = vec![];
        for h in head.split(['+', '-']).filter(|h| !h.is_empty()) {
            v.push(held(h)?.into());
        }
        let f = f_key(last);
        let known = KEYS.iter().find(|k| k.eq_ignore_ascii_case(last));
        v.push(match (f, known) {
            (Some(f), _) => f,
            (_, Some(k)) => k.to_string(),
            _ if last.chars().count() == 1 && !head.is_empty() => last.to_uppercase(),
            // "Ctrl+K S". A thin line may also be a part of the letter before it.
            _ if last.chars().count() == 1 && !all.is_empty() && !["l", "I", "|", "1", "i"].contains(&last) => {
                last.to_uppercase()
            }
            _ => return None,
        });
        all.push(v.join("+"));
    }
    (!all.is_empty()).then(|| all.join(" "))
}
fn read_at(
    engine: &OcrEngine,
    p: &Picture,
    k: u32,
    how: image::imageops::FilterType,
) -> windows::core::Result<Vec<Word>> {
    // Small letters are read better when they are larger.
    let (w, h) = (p.wide() as u32, (p.at.3 - p.at.1) as u32);
    let k = k.min(OcrEngine::MaxImageDimension()? / w.max(h).max(1)).max(1);
    let img = image::GrayImage::from_raw(w, h, p.px.clone()).unwrap_or_default();
    let img = image::imageops::resize(&img, w * k, h * k, how);
    let to = DataWriter::new()?;
    to.WriteBytes(img.as_raw())?;
    let map = SoftwareBitmap::CreateCopyFromBuffer(
        &to.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        (w * k) as i32,
        (h * k) as i32,
    )?;
    let mut v = vec![];
    for line in engine.RecognizeAsync(&map)?.join()?.Lines()? {
        for x in line.Words()? {
            let (r, k) = (x.BoundingRect()?, k as f32);
            let (l, t) = (p.at.0 + (r.X / k) as i32, p.at.1 + (r.Y / k) as i32);
            v.push(Word {
                text: x.Text()?.to_string(),
                r: (l, t, l + (r.Width / k).ceil() as i32, t + (r.Height / k).ceil() as i32),
            });
        }
    }
    Ok(v)
}
/// A short key that stands alone is overlooked. Three of it side by side are not; two of them have to agree.
fn alone(engine: &Eyes, p: &Picture, (l, t, r, b): Area) -> Option<String> {
    let (l, t, r, b) = (l - 2, t - 2, r + 2, b + 2);
    let own = p.get(l, t)?;
    let (wide, room) = (r - l, (b - t) * 2);
    let gap = (b - t) / 3;
    let at = (0, 0, (wide + gap) * 3 + room * 2, b - t + room * 2);
    let px = (0..at.3)
        .flat_map(|y| (0..at.2).map(move |x| (x - room, y - room)))
        .map(|(x, y)| {
            if x < 0 || y < 0 || y >= b - t || x >= (wide + gap) * 3 || x % (wide + gap) >= wide {
                own
            } else {
                p.get(l + x % (wide + gap), t + y).unwrap_or(own)
            }
        })
        .collect();
    let v = recognise(engine, &Picture { at, px }).ok()?;
    println!(
        "ALONE {:?} {:?}",
        at,
        v.iter().map(|w| (&w.text, w.r)).collect::<Vec<_>>()
    );
    let said: Vec<String> = (0..3)
        .filter_map(|i| {
            let from = room - gap / 2 + i * (wide + gap);
            let its: Vec<&str> = v
                .iter()
                .filter(|w| (from..from + wide + gap).contains(&middle(w.r).0))
                .map(|w| w.text.as_str())
                .collect();
            shortcut(&its.join(" "))
        })
        .collect();
    said.iter()
        .find(|s| said.iter().filter(|o| o == s).count() > 1)
        .cloned()
}
/// Words that stand side by side, from the top down, each row from the left.
fn in_rows(mut v: Vec<Word>) -> Vec<Vec<Word>> {
    v.sort_by_key(|w| middle(w.r).1);
    let mut rows: Vec<Vec<Word>> = vec![];
    for w in v {
        let y = middle(w.r).1;
        match rows.last_mut() {
            Some(r) if (y - r.iter().map(|x| middle(x.r).1).sum::<i32>() / r.len() as i32).abs() * 2 <= high(&w) => {
                r.push(w)
            }
            _ => rows.push(vec![w]),
        }
    }
    for r in &mut rows {
        r.sort_by_key(|w| w.r.0);
    }
    rows
}
/// Puts words together that are no further apart than `gap` times their height.
fn joined(row: &[Word], gap: f32) -> Vec<Word> {
    let tall = row.iter().map(high).max().unwrap_or(1) as f32;
    let mut v: Vec<Word> = vec![];
    for w in row {
        match v.last_mut() {
            // The same word, read twice.
            Some(l) if (l.r.2 - w.r.0) * 2 > w.r.2 - w.r.0 => {}
            Some(l) if (w.r.0 - l.r.2) as f32 <= gap * tall => {
                l.text = format!("{} {}", l.text, w.text);
                l.r = around(l.r, w.r);
            }
            _ => v.push(w.clone()),
        }
    }
    v
}
/// The names of the menus among everything at the top of a window.
fn names(words: Vec<Word>) -> Vec<Word> {
    let usual = |w: &Word| USUAL.contains(&w.text.to_lowercase().as_str());
    for row in in_rows(words) {
        let v = joined(&row, 0.6);
        let (Some(a), Some(b)) = (v.iter().position(usual), v.iter().rposition(usual)) else {
            continue;
        };
        if v[a..=b].iter().filter(|w| usual(w)).count() < 3 {
            continue;
        }
        let mut gaps: Vec<i32> = v[a..=b].windows(2).map(|w| w[1].r.0 - w[0].r.2).collect();
        gaps.sort();
        // They are evenly spaced. What stands further away is a title or a button.
        let near = |l: &Word, r: &Word| {
            (r.r.0 - l.r.2) as f32 <= gaps[gaps.len() / 2] as f32 * 1.6 + 2.0
                && [l, r].iter().all(|w| {
                    w.text.chars().count() <= 20
                        && w.text.chars().any(char::is_alphabetic)
                        && w.text.chars().all(|c| c.is_alphanumeric() || " -&+.'’".contains(c))
                })
        };
        if !v[a..=b].windows(2).all(|w| near(&w[0], &w[1])) {
            continue;
        }
        let (mut a, mut b) = (a, b);
        // One before them is the app's own.
        if a > 0 && near(&v[a - 1], &v[a]) {
            a -= 1;
        }
        while b + 1 < v.len() && near(&v[b], &v[b + 1]) {
            b += 1;
        }
        return v[a..=b].iter().take(16).cloned().collect();
    }
    vec![]
}

/// An entry of an open menu and where it is.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    label: String,
    hint: String,
    /// Has a menu of its own.
    more: bool,
    /// There is a line above it.
    line: bool,
    r: Area,
}
#[derive(Clone, Debug, PartialEq)]
struct Open {
    rows: Vec<Row>,
    area: Area,
}
/// F1 to F24, also where the 1 was read as a letter that looks like it.
fn f_key(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let n: String = s
        .strip_prefix(['F', 'f'])?
        .chars()
        .map(|c| match c {
            'l' | 'I' | 'i' | '|' => '1',
            'O' | 'o' => '0',
            c => c,
        })
        .collect();
    let n = n.parse::<u8>().ok().filter(|n| (1..=24).contains(n))?;
    Some(format!("F{n}"))
}
/// The dots at the end of a name are read in many ways.
fn dotted(s: &str) -> String {
    let name = s.trim_end_matches(['.', ',', '„', '…', '‥', ' ', '·']);
    if name.len() < s.trim_end().len() {
        format!("{name}…")
    } else {
        name.into()
    }
}
fn is_hint(s: &str) -> bool {
    let first = s.split(['+', '-', ' ']).next().unwrap_or_default().to_lowercase();
    f_key(s).is_some()
        || s.contains(['+', '-']) && held(&first).is_some()
        || [
            "del",
            "delete",
            "esc",
            "escape",
            "enter",
            "tab",
            "space",
            "backspace",
            "home",
            "end",
            "insert",
            "ins",
            "pgup",
            "pgdn",
        ]
        .contains(&first.as_str())
}
/// The menu that is in one picture and not in the one before it. Its entries start between `left.0` and `left.1`, and
/// the first is no further than `top.1` below `top.0`.
fn menu(
    before: &Picture,
    after: &Picture,
    words: Vec<Word>,
    left: (i32, i32),
    top: (i32, i32),
    again: &dyn Fn(Area) -> Option<String>,
) -> Option<Open> {
    let new: Vec<Word> = words
        .into_iter()
        .filter(|w| w.r.0 >= left.0 && before.change(after, w.r) > 0.08)
        .collect();
    let mut rows: Vec<Vec<Word>> = in_rows(new).iter().map(|r| joined(r, 1.1)).collect();
    // Most entries start at the same place. What is left of that is a tick or a small picture.
    let starts: Vec<i32> = rows
        .iter()
        .flat_map(|r| r.iter().map(|w| w.r.0))
        .filter(|x| (left.0..=left.1).contains(x))
        .collect();
    let near = |a: i32, b: i32| (a - b).abs() <= 3;
    let l = *starts
        .iter()
        .max_by_key(|a| (starts.iter().filter(|b| near(**a, **b)).count(), -**a))?;
    for r in &mut rows {
        r.retain(|w| w.r.0 >= l - 3);
    }
    rows.retain(|r| r.first().is_some_and(|w| near(w.r.0, l)));
    let first = rows.iter().position(|r| r[0].r.1 >= top.0)?;
    rows.drain(..first);
    if rows[0][0].r.1 > top.0 + top.1 {
        return None;
    }
    let y = |r: &Vec<Word>| middle(r[0].r).1;
    let mut steps: Vec<i32> = rows.windows(2).map(|w| y(&w[1]) - y(&w[0])).collect();
    steps.sort();
    // The usual distance of two entries; lines between them make it larger here and there.
    let step = steps.get(steps.len() / 3).copied().unwrap_or(high(&rows[0][0]) * 3);
    let end = rows
        .windows(2)
        .position(|w| y(&w[1]) - y(&w[0]) > step * 5 / 2)
        .map_or(rows.len(), |i| i + 1);
    rows.truncate(end);
    let tall = rows.iter().map(|r| high(&r[0])).max()?;
    let right = rows
        .iter()
        .flat_map(|r| r.iter().enumerate().filter(|(i, w)| *i == 0 || is_hint(&w.text)))
        .map(|(_, w)| w.r.2)
        .max()?;
    // The menu goes on to the right for as long as there is nothing but its own colour between two entries.
    let mut edges: Vec<i32> = rows
        .iter()
        .filter_map(|r| {
            let at = r[0].r.3 + (step - tall) / 4;
            let own = after.get(right, at)?;
            (right..after.at.2).find(|x| after.get(*x, at).is_none_or(|c| c.abs_diff(own) > 4))
        })
        .filter(|x| *x < right + tall * 14)
        .collect();
    edges.sort();
    let edge = edges.get(edges.len() / 2).copied().unwrap_or(right + tall * 2);
    let mut last = None;
    let out: Vec<Row> = rows
        .iter()
        .map(|r| {
            let arrow = |w: &Word| w.r.0 < edge && [">", "›", "»", "❯", "▶", "▸", "►"].contains(&w.text.trim());
            // How much is drawn between two places of this row, and how wide that is.
            let drawn = |from: i32, to: i32| {
                let (t, b) = (r[0].r.1, r[0].r.3);
                let own = after.get(from, t - 1);
                let on: Vec<i32> = (from..to)
                    .flat_map(|x| (t..b).map(move |y| (x, y)))
                    .filter(|(x, y)| after.get(*x, *y).zip(own).is_some_and(|(a, b)| a.abs_diff(b) > 40))
                    .map(|p| p.0)
                    .collect();
                (
                    on.len() as i32,
                    on.first().copied().zip(on.last().copied()).unwrap_or((from, from - 1)),
                )
            };
            // The arrow is too small to be read as a letter: something narrow is at the right end.
            let (n, (a, b)) = drawn((r[0].r.2 + tall).max(edge - tall * 3), edge - 3);
            let ink = n >= 4 && b - a < tall * 2 / 3;
            // Something after the shortcut wasn't read, so it is only a part of it.
            let hint = r[1..].iter().find(|w| is_hint(&w.text));
            let part = hint.is_some_and(|w| drawn(w.r.2 + tall / 3, edge - 3).0 >= 4);
            let hint = hint.map(|w| w.text.clone()).or_else(|| {
                let (n, (a, b)) = drawn(r[0].r.2 + tall, edge - 3);
                let some = n >= 4 && (tall * 2 / 3..tall * 12).contains(&(b - a + 1));
                some.then(|| again((a, r[0].r.1, b + 1, r[0].r.3))).flatten()
            });
            let at = y(r);
            let line = last.is_some_and(|l| (at - l) * 5 > step * 6);
            last = Some(at);
            let text = r[0].text.trim_end_matches(['>', '›']).trim();
            let (label, own) = crate::appmenu::split(text);
            let label = dotted(&label);
            let read = hint.unwrap_or(own);
            let sure = shortcut(&read).filter(|_| !part).and_then(|s| round(s, &label));
            if sure.is_none() && r.len() > 1 {
                let all: Vec<&str> = r[1..].iter().map(|w| w.text.as_str()).collect();
                detail(|| format!("not sure about the shortcut of {label}: {all:?}, in part: {part}"));
            }
            Row {
                more: read.is_empty() && (r[1..].iter().any(arrow) || ink),
                hint: sure.unwrap_or_default(),
                label,
                line,
                r: r[0].r,
            }
        })
        .filter(|r| !r.label.is_empty())
        .collect();
    let (t, b) = (out.first()?.r.1, out.last()?.r.3);
    Some(Open {
        area: (l - tall, t - tall, edge, b + tall),
        rows: out,
    })
}

/// What is known of a menu from when it was open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    label: String,
    hint: String,
    line: bool,
    more: bool,
    items: Vec<Kept>,
}
impl Kept {
    fn of(r: &Row) -> Self {
        Self {
            label: r.label.clone(),
            hint: r.hint.clone(),
            line: r.line,
            more: r.more,
            items: vec![],
        }
    }
}
fn entries(h: isize, v: &[Kept], path: &[String]) -> Vec<Entry> {
    let mut out = vec![];
    for k in v {
        if k.line {
            out.push(Entry::Line);
        }
        let path: Vec<String> = path.iter().cloned().chain([k.label.clone()]).collect();
        out.push(if k.items.is_empty() {
            Entry::Item {
                label: k.label.clone(),
                hint: k.hint.clone().into(),
                act: Some(Act::Read(h, path)),
                check: false,
            }
        } else {
            Entry::More {
                label: k.label.clone(),
                items: entries(h, &k.items, &path),
            }
        });
    }
    crate::appmenu::tidy(out)
}

pub struct Sight {
    engine: Eyes,
    /// The names in the windows that were looked at.
    seen: HashMap<isize, Vec<String>>,
    /// What is in the menus, by program and name.
    kept: HashMap<String, Vec<Kept>>,
    /// Menus that can't be read without anybody seeing it. They aren't tried again until the next start.
    shut: std::collections::HashSet<String>,
}
/// A still picture of an app that lies over it while its menus open and close. It is left out of pictures of the
/// screen, so what is under it can be read, and clicks go through it.
struct Cover(HWND);
impl Cover {
    fn over(h: isize) -> Option<Self> {
        let f = win::frame(h)?;
        let spot = win::spot_of(f);
        let (m, k) = (spot.rect, spot.scale);
        // The menus of a small window reach past it.
        let (r, b) = (f.2.max(f.0 + (1000.0 * k) as i32), f.3.max(f.1 + (900.0 * k) as i32));
        let (l, t, r, b) = (f.0.max(m.0), f.1.max(m.1), r.min(m.2), b.min(m.3));
        let (w, tall) = (r - l, b - t);
        if win::AWAY != 0 || w <= 0 || tall <= 0 {
            return None;
        }
        let mut px = win::look_at(l, t, w, tall)?;
        // Blue first, and solid.
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        unsafe {
            let c = CreateWindowExW(
                ex,
                w!("Static"),
                w!("mac larp Still"),
                WS_POPUP,
                l,
                t,
                w,
                tall,
                None,
                None,
                None,
                None,
            )
            .ok()?;
            let c = Self(c);
            // In a picture of the screen it would hide the very thing that is looked for.
            SetWindowDisplayAffinity(c.0, WDA_EXCLUDEFROMCAPTURE).ok()?;
            let mut a = 0;
            GetWindowDisplayAffinity(c.0, &mut a).ok()?;
            if a != WDA_EXCLUDEFROMCAPTURE.0 {
                return None;
            }
            c.paint(&px, (l, t), (w, tall))?;
            let _ = ShowWindow(c.0, SW_SHOWNOACTIVATE);
            c.raise();
            let _ = DwmFlush();
            let _ = DwmFlush();
            Some(c)
        }
    }
    fn paint(&self, px: &[u8], at: (i32, i32), (w, h): (i32, i32)) -> Option<()> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let made = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
            let done = made.ok().filter(|_| !bits.is_null()).and_then(|bmp| {
                std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len().min((w * h * 4) as usize));
                let old = SelectObject(dc, bmp.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                    ..Default::default()
                };
                let ok = UpdateLayeredWindow(
                    self.0,
                    None,
                    Some(&POINT { x: at.0, y: at.1 }),
                    Some(&SIZE { cx: w, cy: h }),
                    Some(dc),
                    Some(&POINT::default()),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
                let _ = DeleteObject(bmp.into());
                ok.ok()
            });
            let _ = DeleteDC(dc);
            done
        }
    }
    /// A menu may be a window of its own, and comes up over everything.
    fn raise(&self) {
        let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.0, Some(HWND_TOPMOST), 0, 0, 0, 0, how) };
    }
}
impl Drop for Cover {
    fn drop(&mut self) {
        unsafe {
            // What was closed under it has to be off the screen first.
            let _ = DwmFlush();
            let _ = DwmFlush();
            let _ = DestroyWindow(self.0);
        }
    }
}
/// The pointer goes back to where it was, however this ends.
struct Pointer {
    back: POINT,
    at: Option<(i32, i32)>,
    /// Clicks are sent to the window itself, and the pointer stays where it is.
    quiet: bool,
    cover: Option<Cover>,
}
impl Pointer {
    fn new(h: isize, quiet: bool) -> Option<Self> {
        let mut back = POINT::default();
        unsafe { GetCursorPos(&mut back) }.ok()?;
        Some(Self {
            back,
            at: None,
            quiet,
            cover: Cover::over(h),
        })
    }
    /// The same as below without the pointer.
    fn tell(&self, h: isize, to: (i32, i32), click: bool) -> Option<()> {
        unsafe {
            let w = WindowFromPoint(POINT { x: to.0, y: to.1 });
            if !in_front(h) || win::owner(w.0 as isize) != win::owner(h) {
                return None;
            }
            let mut p = POINT { x: to.0, y: to.1 };
            ScreenToClient(w, &mut p).ok().ok()?;
            let at = LPARAM(((p.y as u16 as u32) << 16 | p.x as u16 as u32) as isize);
            PostMessageW(Some(w), WM_MOUSEMOVE, WPARAM(0), at).ok()?;
            if click {
                wait(10);
                PostMessageW(Some(w), WM_LBUTTONDOWN, WPARAM(1), at).ok()?;
                wait(15);
                PostMessageW(Some(w), WM_LBUTTONUP, WPARAM(0), at).ok()?;
            }
        }
        Some(())
    }
    /// Whether the user has taken it.
    fn taken(&self) -> bool {
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        self.at.is_some_and(|a| (p.x - a.0).abs() > 3 || (p.y - a.1).abs() > 3)
    }
    /// Only onto something that belongs to this app, and only while it is in front.
    fn go(&mut self, h: isize, to: (i32, i32), click: bool) -> Option<()> {
        if self.quiet {
            return self.tell(h, to, click);
        }
        let at = POINT { x: to.0, y: to.1 };
        unsafe {
            // The button that opened this may still be down.
            for _ in 0..25 {
                if GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 {
                    break;
                }
                wait(20);
            }
            if self.taken() || GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || !in_front(h) {
                return None;
            }
            if win::owner(WindowFromPoint(at).0 as isize) != win::owner(h) {
                return None;
            }
            SetCursorPos(at.x, at.y).ok()?;
            self.at = Some(to);
            if click {
                wait(15);
                for f in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
                    let i = INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dwFlags: f,
                                ..Default::default()
                            },
                        },
                    };
                    SendInput(&[i], size_of::<INPUT>() as i32);
                    wait(25);
                }
            }
        }
        Some(())
    }
}
impl Drop for Pointer {
    fn drop(&mut self) {
        if self.at.is_some() && !self.taken() {
            let _ = unsafe { SetCursorPos(self.back.x, self.back.y) };
        }
    }
}
/// The app in front is this one; its menu may be a window of its own.
fn in_front(h: isize) -> bool {
    win::owner(unsafe { GetForegroundWindow() }.0 as isize) == win::owner(h)
}
fn escape() {
    unsafe {
        for f in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
            keybd_event(VK_ESCAPE.0 as u8, 0, f, 0);
        }
    }
}
fn file() -> std::path::PathBuf {
    crate::config::path().with_file_name("menus.json")
}
/// Another version of a program may have other menus.
fn key(h: isize, name: &str) -> String {
    let exe = win::program_of(h);
    let age = std::fs::metadata(&exe)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    // The number is another one whenever menus are read better, so that they are read anew.
    format!("2|{exe}|{age}|{name}")
}

/// A menu that is open now, and what was there before.
struct Shown {
    before: Picture,
    now: Picture,
    open: Open,
}
impl Sight {
    /// None where Windows has no text recognition for the user's languages.
    pub fn new() -> Option<Self> {
        let kept = (win::AWAY == 0).then(|| std::fs::read(file()).ok()).flatten();
        Some(Self {
            engine: eyes()?,
            seen: HashMap::new(),
            kept: kept.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(),
            shut: Default::default(),
        })
    }
    pub fn forget(&mut self, h: isize) {
        self.seen.remove(&h);
    }
    /// Whether the menus of a window were found this way.
    pub fn knows(&self, h: isize) -> bool {
        self.seen.get(&h).is_some_and(|v| !v.is_empty())
    }
    fn strip(&self, h: isize) -> Vec<Word> {
        let Some((l, t, r, b)) = win::frame(h) else {
            return vec![];
        };
        let tall = (STRIP * win::spot_of((l, t, r, b)).scale) as i32;
        Picture::take((l, t, r, b.min(t + tall)))
            .and_then(|p| recognise(&self.engine, &p).ok())
            .map(names)
            .unwrap_or_default()
    }
    /// The names of a window's menus, with what is in them where that is known already.
    pub fn look(&mut self, h: isize) -> Vec<(String, Option<Vec<Entry>>)> {
        if win::AWAY != 0 {
            return vec![];
        }
        // Behind another window nothing can be seen; it still has what it had.
        if in_front(h) {
            let mut v = self.strip(h);
            if v.is_empty() && !self.seen.contains_key(&h) {
                // It may only just be on its way to the screen.
                wait(500);
                if in_front(h) {
                    v = self.strip(h);
                }
            }
            self.seen.retain(|h, _| win::exists(*h));
            let v: Vec<String> = v.into_iter().map(|w| w.text).collect();
            if self.seen.get(&h) != Some(&v) {
                detail(|| format!("menus read off {}: {v:?}", win::program_of(h)));
            }
            self.seen.insert(h, v);
        }
        let Some(v) = self.seen.get(&h) else {
            return vec![];
        };
        v.iter()
            .map(|n| {
                let k = self.kept.get(&key(h, n)).filter(|k| !k.is_empty());
                (n.clone(), k.map(|k| entries(h, k, std::slice::from_ref(n))))
            })
            .collect()
    }
    /// Until a menu is there and doesn't move any more.
    fn wait_for(&self, p: &Pointer, before: &Picture, left: (i32, i32), top: (i32, i32)) -> Option<(Picture, Open)> {
        let mut old: Option<Picture> = None;
        let box_ = (left.0, top.0, left.1 + 60, top.0 + top.1 * 3);
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(if p.quiet { 350 } else { 700 }) {
            wait(12);
            if let Some(c) = &p.cover {
                c.raise();
            }
            let now = Picture::take(before.at)?;
            if before.change(&now, box_) > 0.01 && old.as_ref().is_some_and(|o| o.change(&now, box_) < 0.002) {
                let words = recognise(&self.engine, &now.news(before, left.0)?).ok()?;
                if let Some(o) = menu(before, &now, words, left, top, &|a| alone(&self.engine, &now, a)) {
                    return Some((now, o));
                }
            }
            old = Some(now);
        }
        None
    }
    fn open(&self, h: isize, name: &str, p: &mut Pointer) -> Option<Shown> {
        let w = self.strip(h).into_iter().find(|w| w.text == name)?;
        let (tall, m) = (high(&w), win::spot_of(w.r).rect);
        let before = Picture::take((m.0, w.r.3 + tall / 2, m.2, m.3))?;
        p.go(h, middle(w.r), true)?;
        let left = (w.r.0 - tall * 3, w.r.0 + tall * 6);
        let (now, open) = self.wait_for(p, &before, left, (before.at.1, tall * 5))?;
        Some(Shown { before, now, open })
    }
    /// Opens a menu without anything to be seen. Some apps only listen to the real pointer: that is moved for what
    /// somebody has chosen, and never just to read.
    fn start(&self, h: isize, name: &str, read: bool) -> Option<(Shown, Pointer)> {
        let w = self.strip(h).into_iter().find(|w| w.text == name)?;
        let (tall, m) = (high(&w), win::spot_of(w.r).rect);
        // Where even a small menu would be.
        let under = (
            w.r.0,
            w.r.3 + tall,
            (w.r.0 + tall * 6).min(m.2),
            (w.r.3 + tall * 4).min(m.3),
        );
        let rest = Picture::take(under)?;
        let mut p = Pointer::new(h, true)?;
        if read && p.cover.is_none() && win::AWAY == 0 {
            return None;
        }
        if let Some(s) = self.open(h, name, &mut p) {
            return Some((s, p));
        }
        // It may be open all the same, and stays so: clicking its name again would close it.
        let now = Picture::take(rest.at)?;
        let came = rest.change(&now, under) > 0.3;
        if read {
            // Under the picture it goes away again.
            if came && in_front(h) {
                escape();
                self.gone(&rest);
            }
            return None;
        }
        if came {
            return None;
        }
        p.quiet = false;
        self.open(h, name, &mut p).map(|s| (s, p))
    }
    /// Opens what is behind an entry.
    fn deeper(&self, h: isize, s: &Shown, r: &Row, p: &mut Pointer) -> Option<Shown> {
        p.go(h, middle(r.r), false)?;
        let (tall, edge) = (r.r.3 - r.r.1, s.open.area.2);
        let before = Picture {
            px: s.now.px.clone(),
            at: s.now.at,
        };
        let top = (r.r.1 - tall * 2, tall * 6);
        let (now, open) = self.wait_for(p, &before, (edge - tall, edge + tall * 6), top)?;
        Some(Shown { before, now, open })
    }
    /// Until our own menu has faded away: it may be where the app's will be.
    fn at_rest(&self, h: isize) {
        let Some(at) = win::frame(h) else { return };
        let mut old = Picture::take(at);
        for _ in 0..12 {
            wait(20);
            let now = Picture::take(at);
            if old
                .as_ref()
                .zip(now.as_ref())
                .is_none_or(|(a, b)| a.change(b, at) < 0.0005)
            {
                return;
            }
            old = now;
        }
    }
    /// Until a menu has faded away, or the last of it would show when the still picture goes.
    fn gone(&self, rest: &Picture) {
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(400) {
            wait(12);
            if Picture::take(rest.at).is_none_or(|p| rest.change(&p, rest.at) < 0.002) {
                return;
            }
        }
    }
    /// Closes what was opened, and nothing else.
    fn close(&self, h: isize, s: &Shown) {
        for _ in 0..3 {
            if !in_front(h) || Picture::take(s.before.at).is_none_or(|p| s.before.change(&p, s.open.area) < 0.04) {
                return;
            }
            escape();
            let from = Instant::now();
            while from.elapsed() < Duration::from_millis(90) {
                wait(12);
                if Picture::take(s.before.at).is_none_or(|p| s.before.change(&p, s.open.area) < 0.04) {
                    return;
                }
            }
        }
    }
    fn keep(&mut self, h: isize, name: &str, mut v: Vec<Kept>) {
        let key = key(h, name);
        if let Some(old) = self.kept.get(&key) {
            // Submenus that weren't opened this time are still known.
            for k in v.iter_mut().filter(|k| k.more && k.items.is_empty()) {
                if let Some(o) = old.iter().find(|o| o.label == k.label) {
                    k.items = o.items.clone();
                }
            }
        }
        self.kept.insert(key, v);
        self.save();
    }
    fn save(&self) {
        if win::AWAY == 0
            && let Ok(b) = serde_json::to_vec(&self.kept)
        {
            let _ = std::fs::write(file(), b);
        }
    }
    /// Opens a menu for a moment to read it, with the menus in it.
    pub fn read(&mut self, h: isize, i: usize) -> Option<Vec<Entry>> {
        let name = self.seen.get(&h)?.get(i)?.clone();
        let from = Instant::now();
        if self.shut.contains(&key(h, &name)) {
            return None;
        }
        let Some((s, mut p)) = self.start(h, &name, true) else {
            detail(|| format!("the menu {name} can't be read unseen, and stays as it is"));
            // Somebody who went elsewhere meanwhile says nothing about the menu.
            if in_front(h) {
                self.shut.insert(key(h, &name));
            }
            return None;
        };
        let mut v: Vec<Kept> = s.open.rows.iter().map(Kept::of).collect();
        for (r, k) in s.open.rows.iter().zip(&mut v).filter(|(r, _)| r.more) {
            if from.elapsed() > PATIENCE || p.taken() {
                break;
            }
            if let Some(d) = self.deeper(h, &s, r, &mut p) {
                k.items = d.open.rows.iter().map(Kept::of).collect();
            }
        }
        self.close(h, &s);
        self.gone(&s.before);
        drop(p);
        detail(|| {
            let inner = v.iter().filter(|k| !k.items.is_empty()).count();
            format!(
                "the menu {name}: {} entries, {inner} with more, {} ms, unseen",
                v.len(),
                from.elapsed().as_millis()
            )
        });
        self.keep(h, &name, v);
        Some(entries(h, self.kept.get(&key(h, &name))?, &[name]))
    }
    /// Clicks an entry in the app itself, if it says the same there as when it was read. Else the app's menu stays open.
    pub fn choose(&mut self, h: isize, path: &[String]) -> Option<()> {
        let (name, rest) = path.split_first()?;
        self.at_rest(h);
        let (mut s, mut p) = self.start(h, name, false)?;
        let rows = s.open.rows.iter().map(Kept::of).collect();
        self.keep(h, name, rows);
        for (n, want) in rest.iter().enumerate() {
            let mut same = s.open.rows.iter().filter(|r| plain(&r.label) == plain(want));
            let (Some(r), None) = (same.next().cloned(), same.next()) else {
                detail(|| format!("{want} is not in the menu {name} any more; it stays open in the app"));
                // It has changed: it is read anew the next time.
                self.kept.remove(&key(h, name));
                self.save();
                return None;
            };
            if n + 1 == rest.len() {
                p.go(h, middle(r.r), true)?;
                // The menu goes away under the picture.
                wait(60);
                return Some(());
            }
            let mut d = self.deeper(h, &s, &r, &mut p);
            if d.is_none() && p.quiet {
                p.quiet = false;
                d = self.deeper(h, &s, &r, &mut p);
            }
            s = d?;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::core::w;

    /// Draws text and boxes the way an app would, in no window.
    struct Drawn {
        dc: HDC,
        k: f32,
    }
    impl Drawn {
        fn fill(&self, (l, t, r, b): (f32, f32, f32, f32), grey: u32) {
            let r = [l, t, r, b].map(|v| (v * self.k) as i32);
            unsafe {
                let brush = CreateSolidBrush(COLORREF(grey * 0x010101));
                let r = RECT {
                    left: r[0],
                    top: r[1],
                    right: r[2],
                    bottom: r[3],
                };
                FillRect(self.dc, &r, brush);
                let _ = DeleteObject(brush.into());
            }
        }
        /// Returns where it ends.
        fn text(&self, s: &str, x: f32, y: f32, grey: u32) -> f32 {
            let wide: Vec<u16> = s.encode_utf16().collect();
            let mut size = Default::default();
            unsafe {
                SetTextColor(self.dc, COLORREF(grey * 0x010101));
                let _ = TextOutW(self.dc, (x * self.k) as i32, (y * self.k) as i32, &wide);
                let _ = GetTextExtentPoint32W(self.dc, &wide, &mut size);
            }
            x + size.cx as f32 / self.k
        }
    }
    fn drawn(w: i32, h: i32, k: f32, f: impl Fn(&Drawn)) -> Picture {
        let px = win::picture(w, h, |dc| unsafe {
            let tall = -(13.0 * k) as i32;
            let font = CreateFontW(
                tall,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let old = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            f(&Drawn { dc, k });
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            true
        })
        .unwrap();
        Picture::of(&px, (0, 0, w, h))
    }
    fn engine() -> Option<Eyes> {
        eyes()
    }
    const BAR: [&str; 9] = [
        "Zed",
        "File",
        "Edit",
        "Selection",
        "View",
        "Go",
        "Run",
        "Window",
        "Help",
    ];
    fn strip(d: &Drawn, back: u32, ink: u32, names: &[&str]) {
        d.fill((0.0, 0.0, 1200.0, 40.0), back);
        let mut x = 14.0;
        for n in names {
            x = d.text(n, x, 11.0, ink) + 14.0;
        }
        d.text("my project", x + 160.0, 11.0, ink);
    }

    #[test]
    fn menu_names_are_found_in_any_app() {
        let Some(e) = engine() else { return };
        for k in [1.0, 1.25, 1.5, 2.0] {
            for (back, ink) in [(30, 210), (245, 30)] {
                let read = |v: &[&str]| -> Vec<String> {
                    let p = drawn((1200.0 * k) as i32, (40.0 * k) as i32, k, |d| strip(d, back, ink, v));
                    names(recognise(&e, &p).unwrap()).into_iter().map(|w| w.text).collect()
                };
                assert_eq!(read(&BAR), BAR, "scale {k}, on {back}");
                let own = ["File", "Edit", "Object", "Type", "Effect", "View", "Help"];
                assert_eq!(read(&own), own, "scale {k}, on {back}");
                // Buttons and tabs of an app without a menu are none.
                assert!(read(&["Home", "Library", "Search", "Friends"]).is_empty());
                assert!(read(&["Edit", "Share", "Run"]).is_empty());
            }
        }
    }
    #[test]
    fn usual_shortcuts_are_read() {
        let Some(e) = engine() else { return };
        let want = [
            ("Undo", "Ctrl+Z"),
            ("Redo", "Ctrl+Y"),
            ("Cut", "Ctrl+X"),
            ("Copy", "Ctrl+C"),
            ("Paste", "Ctrl+V"),
            ("Find", "Ctrl+F"),
            ("Select All", "Ctrl+A"),
            ("Expand Selection", "Alt+Shift+Right"),
            ("Next Occurrence", "Ctrl+D"),
            ("Save All", "Ctrl+K S"),
            ("Go to Definition", "F12"),
            ("Toggle Breakpoint", "F9"),
            ("Continue", "F5"),
            ("Step Into", "Ctrl+F11"),
            ("Minimize", ""),
        ];
        let mut left = 0;
        for (sheet, ink, dim, end) in [(44, 210, 128, false), (44, 210, 128, true), (242, 30, 120, true)] {
            let (w, h) = (700, 420);
            let before = drawn(w, h, 1.0, |d| d.fill((0.0, 0.0, 700.0, 420.0), 30));
            let after = drawn(w, h, 1.0, |d| {
                d.fill((0.0, 0.0, 700.0, 420.0), 30);
                d.fill((40.0, 4.0, 380.0, 380.0), sheet);
                for (i, (name, hint)) in want.iter().enumerate() {
                    let y = 12.0 + 24.0 * i as f32;
                    d.text(name, 60.0, y, ink);
                    // At the right end, or all from one place.
                    let x = if end { 365.0 - 7.0 * hint.len() as f32 } else { 250.0 };
                    d.text(hint, x, y, dim);
                }
            });
            let o = menu(&before, &after, recognise(&e, &after).unwrap(), (0, w), (0, h), &|a| {
                alone(&e, &after, a)
            })
            .expect("a menu");
            for (name, hint) in want {
                let r = o.rows.iter().find(|r| r.label == name);
                let r = r.unwrap_or_else(|| panic!("{name} is missing: {:?}", o.rows));
                assert!(
                    r.hint == hint || r.hint.is_empty(),
                    "{name}: {} read as {}",
                    hint,
                    r.hint
                );
                assert!(!r.more, "{name} has nothing more");
                if r.hint != hint {
                    left += 1;
                    println!("LEFT {sheet} {end} {name} {hint}");
                }
            }
        }
        assert!(left <= 6, "{left} of 42 shortcuts were left out");
    }
    #[test]
    fn dots_at_the_end_are_the_same() {
        for s in ["Open File...", "Open File.", "Open File„.", "Open File…"] {
            assert_eq!(dotted(s), "Open File…");
        }
        assert_eq!(dotted("Edit tasks.json"), "Edit tasks.json");
    }
    #[test]
    fn an_open_menu_is_read() {
        if engine().is_none() {
            return;
        }
        // Name, shortcut, whether it has more, and whether a line is above it.
        let want = [
            ("New", "Ctrl+N", false, false),
            ("New Window", "Ctrl+Shift+N", false, false),
            ("Open File", "Ctrl+O", false, true),
            ("Open Recent", "", true, false),
            ("Save", "Ctrl+S", false, true),
            ("Save As", "Ctrl+Shift+S", false, false),
            ("Save All", "", false, false),
            ("Close Editor", "Ctrl+W", false, true),
        ];
        let one = |k: f32| {
            let (e, mut left) = (engine().unwrap(), 0);
            for (back, sheet, ink) in [(30, 44, 210), (255, 242, 30)] {
                let (w, h) = ((900.0 * k) as i32, (420.0 * k) as i32);
                let page = |d: &Drawn| {
                    d.fill((0.0, 0.0, 900.0, 420.0), back);
                    for i in 0..18 {
                        d.text(
                            "let value = compute(first, second) + rest;",
                            30.0,
                            4.0 + 23.0 * i as f32,
                            128,
                        );
                    }
                };
                let before = drawn(w, h, k, page);
                let after = drawn(w, h, k, |d| {
                    page(d);
                    d.fill((40.0, 4.0, 320.0, 270.0), sheet);
                    let mut y = 10.0;
                    for (name, hint, more, line) in want {
                        if line {
                            d.fill((40.0, y + 3.0, 320.0, y + 4.0), 90);
                            y += 8.0;
                        }
                        let name = if name == "Open File" { "Open File..." } else { name };
                        d.text(name, 60.0, y + 4.0, ink);
                        d.text(hint, 220.0, y + 4.0, 128);
                        if more {
                            for i in 0..4 {
                                let (x, i) = (300.0 + i as f32, i as f32);
                                d.fill((x, y + 9.0 + i, x + 1.5, y + 10.5 + i), ink);
                                d.fill((x, y + 15.0 - i, x + 1.5, y + 16.5 - i), ink);
                            }
                        }
                        y += 28.0;
                    }
                });
                let words = recognise(&e, &after.news(&before, 0).unwrap()).unwrap();
                let px = |v: f32| (v * k) as i32;
                let o = menu(&before, &after, words, (px(20.0), px(120.0)), (0, px(60.0)), &|a| {
                    alone(&e, &after, a)
                })
                .expect("a menu");
                let got: Vec<_> = o.rows.iter().map(|r| (r.label.as_str(), r.more, r.line)).collect();
                let names: Vec<_> = want.iter().map(|w| (w.0, w.2, w.3)).collect();
                assert_eq!(got, names, "scale {k}, on {sheet}: {:?}", o.rows);
                for (r, w) in o.rows.iter().zip(want) {
                    // It may be left out, but never be a wrong one.
                    assert!(
                        r.hint == w.1 || r.hint.is_empty(),
                        "scale {k}, on {sheet}: {:?}",
                        r.hint
                    );
                    left += (r.hint != w.1) as u32;
                }
                // Nothing opened: nothing is read.
                assert!(before.news(&before, 0).is_none());
                let words = recognise(&e, &before).unwrap();
                assert_eq!(
                    menu(&before, &before, words, (0, w), (0, h), &|a| alone(&e, &before, a)),
                    None
                );
            }
            left
        };
        let left: u32 = std::thread::scope(|s| {
            let v = [1.0, 1.25, 1.5, 2.0].map(|k| s.spawn(move || one(k)));
            v.into_iter()
                .map(|t| t.join().expect("a menu that is read right"))
                .sum()
        });
        assert!(left <= 12, "{left} of 48 shortcuts were left out");
    }
    #[test]
    fn readings_vote() {
        let w = |t: &str, l| Word {
            text: t.into(),
            r: (l, 0, l + 30, 10),
        };
        let others = [
            vec![w("New", 1), w("Object", 50), w("Help", 90)],
            vec![w("Flew", 0), w("Object", 50), w("Help", 91)],
            vec![w("Flew", 0), w("0bject", 50)],
        ];
        let v = vote(vec![w("Flew", 0), w("Ohject", 50)], &others);
        let v: Vec<&str> = v.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(v, ["New", "Object", "Help"]);
    }
    #[test]
    fn only_sure_shortcuts_are_shown() {
        for (from, to) in [
            ("ctrl+Shift+N", Some("Ctrl+Shift+N")),
            ("Ctrl + s", Some("Ctrl+S")),
            ("Ctrl-Alt-Delete", Some("Ctrl+Alt+Delete")),
            ("Ctrl+K Ctrl+S", Some("Ctrl+K Ctrl+S")),
            ("Ctrl+-", Some("Ctrl+-")),
            ("Ctrl++", Some("Ctrl++")),
            ("F11", Some("F11")),
            ("Cti1+Shlft+S", Some("Ctrl+Shift+S")),
            ("Ctrl+lI", None),
            ("ctrlShlfls", None),
            ("FII", Some("F11")),
            ("Shift+Fl2", Some("Shift+F12")),
            ("Ctrl+K S", Some("Ctrl+K S")),
            ("Ctrl+l I", None),
            ("Ctrl+F 11", Some("Ctrl+F11")),
            ("Ctrl+F •l •l", Some("Ctrl+F11")),
            ("", None),
        ] {
            assert_eq!(shortcut(from).as_deref(), to, "{from}");
        }
        let round = |s: &str, l| round(s.into(), l);
        assert_eq!(round("Ctrl+0", "Open File").as_deref(), Some("Ctrl+O"));
        assert_eq!(round("Ctrl+O", "Reset Zoom").as_deref(), Some("Ctrl+0"));
        assert_eq!(round("Ctrl+O", "Other"), None);
        assert_eq!(round("Ctrl+N", "New").as_deref(), Some("Ctrl+N"));
    }
    #[test]
    fn entries_keep_the_way_to_them() {
        let k = |label: &str, line, items| Kept {
            label: label.into(),
            hint: "".into(),
            line,
            more: false,
            items,
        };
        let v = entries(
            7,
            &[k("New", true, vec![]), k("Recent", true, vec![k("One", false, vec![])])],
            &["File".into()],
        );
        assert_eq!(v.len(), 3);
        let Entry::More { items, .. } = &v[2] else {
            panic!("{v:?}")
        };
        let Entry::Item { act, .. } = &items[0] else {
            panic!("{items:?}")
        };
        assert_eq!(
            *act,
            Some(Act::Read(7, ["File", "Recent", "One"].map(String::from).to_vec()))
        );
        assert!(plain("Zoom In") == plain("Zoom ln") && plain("Level 1") != plain("Level 2"));
    }
}
