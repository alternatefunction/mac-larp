// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The menus of the app in front: its own ones where Windows lets us read them, else ones made of its shortcuts.
use crate::menu::{Act, Entry, item, keys};
use crate::office::Kind;
use crate::win;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

const CTRL: u16 = 0x11;
const SHIFT: u16 = 0x10;
const ALT: u16 = 0x12;
const INSERT: u16 = 0x2D;
/// More than this is a list of fonts or the like.
const MOST: usize = 60;

// ------------------------------------------------------------------ the real ones

struct Row {
    text: String,
    id: u32,
    sub: HMENU,
    off: bool,
    check: bool,
    line: bool,
}
/// Apps that draw the entries themselves leave their names for screen readers next to them.
fn drawn(h: isize, data: usize) -> Option<String> {
    use windows::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::*};
    if data == 0 {
        return None;
    }
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(win::hwnd(h), Some(&mut pid));
        let p = OpenProcess(PROCESS_VM_READ, false, pid).ok()?;
        let get =
            |at: usize, to: &mut [u8]| ReadProcessMemory(p, at as _, to.as_mut_ptr() as _, to.len(), None).is_ok();
        let mut head = [0u8; 16];
        let n = |i: usize, b: &[u8]| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let text = (get(data, &mut head) && n(0, &head) == 0xAA0DF00D && (1..260).contains(&n(4, &head)))
            .then(|| {
                let mut b = vec![0u8; n(4, &head) as usize * 2];
                get(u64::from_le_bytes(head[8..].try_into().unwrap()) as usize, &mut b).then(|| {
                    String::from_utf16_lossy(
                        &b.chunks(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .collect::<Vec<_>>(),
                    )
                })
            })
            .flatten();
        let _ = windows::Win32::Foundation::CloseHandle(p);
        text
    }
}
fn rows(h: isize, m: HMENU) -> Vec<Row> {
    let n = unsafe { GetMenuItemCount(Some(m)) }.clamp(0, 200) as u32;
    (0..n)
        .filter_map(|i| unsafe {
            let mut b = [0u16; 260];
            let mut x = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_DATA,
                dwTypeData: PWSTR(b.as_mut_ptr()),
                cch: 259,
                ..Default::default()
            };
            GetMenuItemInfoW(m, i, true, &mut x).ok()?;
            let line = x.fType.0 & MFT_SEPARATOR.0 != 0;
            let mut text = String::from_utf16_lossy(&b[..(x.cch as usize).min(259)]);
            if text.is_empty() && !line {
                text = drawn(h, x.dwItemData).unwrap_or_default();
            }
            Some(Row {
                text,
                id: x.wID,
                sub: x.hSubMenu,
                off: x.fState.0 & MFS_DISABLED.0 != 0,
                check: x.fState.0 & MFS_CHECKED.0 != 0,
                line,
            })
        })
        .collect()
}
fn looks_like_keys(s: &str) -> bool {
    let mut v: Vec<&str> = s.split('+').collect();
    let last = v.pop().unwrap_or_default();
    let key = |k: &str| k.chars().count() <= 1 || k.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
    if v.is_empty() {
        return last.starts_with('F') && last.len() > 1 && key(last);
    }
    v.iter().all(|m| ["Ctrl", "Shift", "Alt", "Win", ""].contains(m)) && ["Ctrl", "Shift", "Alt", "Win"].contains(&v[0])
}
/// Name and shortcut, from "&Save As...\tCtrl+S".
pub fn split(s: &str) -> (String, String) {
    // Some only put a space before the shortcut: "&New... Ctrl+N".
    let (name, hint) = s
        .split_once(['\t', '\u{8}'])
        .or_else(|| s.rsplit_once(' ').filter(|(n, k)| !n.is_empty() && looks_like_keys(k)))
        .unwrap_or((s, ""));
    let mut out = String::new();
    let mut it = name.chars().peekable();
    while let Some(c) = it.next() {
        if c != '&' {
            out.push(c);
        } else if it.peek() == Some(&'&') {
            out.push('&');
            it.next();
        }
    }
    (
        out.trim()
            .trim_end_matches("...")
            .trim_end_matches('…')
            .trim_end()
            .into(),
        hint.trim().into(),
    )
}
/// The menu bar of a window: Windows' own kind, or one the app paints itself and keeps the menu of.
fn bar_of(h: isize) -> Option<HMENU> {
    Some(unsafe { GetMenu(win::hwnd(h)) })
        .filter(|m| !m.is_invalid())
        .or_else(|| kept(h))
}
/// Adobe's programs and others take the menu off their window and paint the bar themselves, but the menu is still there.
fn kept(h: isize) -> Option<HMENU> {
    use std::time::Instant;
    type Known = std::collections::HashMap<u32, (Option<isize>, Instant)>;
    static KNOWN: std::sync::Mutex<Option<Known>> = std::sync::Mutex::new(None);
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(win::hwnd(h), Some(&mut pid)) };
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    let mut known = KNOWN.lock().unwrap();
    let known = known.get_or_insert_default();
    match known.get(&pid) {
        Some((Some(m), _)) if unsafe { IsMenu(HMENU(*m as _)) }.as_bool() => {
            return Some(HMENU(*m as _));
        }
        // A program that is starting makes its menu a little later.
        Some((None, t)) if t.elapsed().as_secs() < 3 => return None,
        _ => {}
    }
    // The bars File Explorer has are leftovers nobody sees.
    let shell = win::program(pid).1.to_lowercase().ends_with("\\explorer.exe");
    let m = if shell {
        None
    } else {
        bar_among(&crate::handles::menus(pid))
    };
    known.retain(|_, v| v.1.elapsed().as_secs() < 600);
    known.insert(pid, (m, Instant::now()));
    m.map(|m| HMENU(m as _))
}
/// Which of a program's menus is its bar: all of it opens something, most names have a letter to press with Alt, it is
/// inside no other menu, and it is the one with the most in it.
fn bar_among(all: &[isize]) -> Option<isize> {
    let inside = |m: isize| -> Vec<(String, isize)> {
        rows(0, HMENU(m as _))
            .into_iter()
            .map(|r| (r.text, r.sub.0 as isize))
            .collect()
    };
    let what: Vec<(isize, Vec<(String, isize)>)> = all.iter().map(|&m| (m, inside(m))).collect();
    let below: std::collections::HashSet<isize> = what.iter().flat_map(|w| w.1.iter().map(|r| r.1)).collect();
    what.iter()
        .filter(|(m, v)| {
            let marked = v.iter().filter(|r| r.0.contains('&')).count();
            let open = v.iter().filter(|r| r.1 != 0 && !r.0.is_empty()).count();
            !below.contains(m) && (3..=30).contains(&v.len()) && open + 1 >= v.len() && marked * 2 >= v.len()
        })
        .max_by_key(|(_, v)| {
            v.iter()
                .filter_map(|r| what.iter().find(|w| w.0 == r.1))
                .map(|w| w.1.len())
                .sum::<usize>()
        })
        .map(|w| w.0)
}
/// Names of the menus in the window's own menu bar.
fn tops(h: isize) -> Vec<(usize, String, HMENU)> {
    let Some(m) = bar_of(h) else { return vec![] };
    rows(h, m)
        .into_iter()
        .enumerate()
        .filter(|(_, r)| !r.sub.is_invalid())
        .map(|(i, r)| (i, split(&r.text).0, r.sub))
        .filter(|t| !t.1.is_empty())
        .collect()
}
/// Lets the app fill a menu, as it does right before showing it.
fn ask(h: isize, msg: u32, w: usize, l: isize) {
    unsafe {
        let _ = SendMessageTimeoutW(
            win::hwnd(h),
            msg,
            WPARAM(w),
            LPARAM(l),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            120,
            None,
        );
    }
}
fn read(h: isize, m: HMENU, at: usize, deep: usize) -> Vec<Entry> {
    ask(h, WM_INITMENUPOPUP, m.0 as usize, at as isize);
    let mut info = MENUINFO {
        cbSize: size_of::<MENUINFO>() as u32,
        fMask: MIM_STYLE,
        ..Default::default()
    };
    let by_place = unsafe { GetMenuInfo(m, &mut info) }.is_ok() && info.dwStyle.0 & MNS_NOTIFYBYPOS.0 != 0;
    let mut v = vec![];
    for (i, r) in rows(h, m).into_iter().enumerate() {
        if v.len() >= MOST {
            break;
        }
        if r.line {
            v.push(Entry::Line);
            continue;
        }
        let (label, hint) = split(&r.text);
        if label.is_empty() {
            continue;
        }
        if !r.sub.is_invalid() && !r.off {
            let inner = read(h, r.sub, i, deep + 1);
            // One level opens to the side; what is deeper is listed right there.
            if deep == 0 {
                if !inner.is_empty() {
                    v.push(Entry::More { label, items: inner });
                }
            } else {
                v.push(Entry::Line);
                v.push(Entry::Item {
                    label,
                    hint: "".into(),
                    act: None,
                    check: false,
                });
                v.extend(inner);
                v.push(Entry::Line);
            }
            continue;
        }
        let act = (!r.off).then_some(if by_place {
            Act::Command(h, WM_MENUCOMMAND, i, m.0 as isize)
        } else {
            Act::Command(h, WM_COMMAND, r.id as usize, 0)
        });
        v.push(Entry::Item {
            label,
            hint: hint.into(),
            act,
            check: r.check,
        });
    }
    ask(h, WM_UNINITMENUPOPUP, m.0 as usize, 0);
    tidy(v)
}
/// A menu that an app opened once, by its number; None when it is gone.
pub fn popup(h: isize, m: isize, at: usize) -> Option<Vec<Entry>> {
    let m = HMENU(m as _);
    if !unsafe { IsMenu(m) }.as_bool() {
        return None;
    }
    Some(read(h, m, at, 0)).filter(|v| !v.is_empty())
}
/// Whether we know nothing about an app.
pub fn unknown(id: &str) -> bool {
    which(id) == App::Other
}
/// No lines at the ends, and never two in a row.
pub fn tidy(mut v: Vec<Entry>) -> Vec<Entry> {
    v.dedup_by(|a, b| *a == Entry::Line && *b == Entry::Line);
    if v.first() == Some(&Entry::Line) {
        v.remove(0);
    }
    if v.last() == Some(&Entry::Line) {
        v.pop();
    }
    v
}

// ------------------------------------------------------------------ made of shortcuts

#[derive(Clone, Copy, PartialEq, Debug)]
enum App {
    Claude,
    Steam,
    Stremio,
    Browser,
    Files,
    Discord,
    Spotify,
    Code,
    Notes,
    Office(Kind),
    Outlook,
    OneNote,
    Acrobat,
    Other,
}
fn which(id: &str) -> App {
    let id = id.to_lowercase();
    let has = |v: &[&str]| v.iter().any(|x| id.contains(x));
    // Web apps of a browser have no tabs.
    if has(&["_crx_"]) {
        App::Other
    } else if id.starts_with("claude") || has(&["\\claude.exe"]) {
        App::Claude
    } else if has(&["\\steam.exe", "steamwebhelper", "valve.steam"]) {
        App::Steam
    } else if has(&["stremio"]) {
        App::Stremio
    } else if id == "chrome"
        || id == "msedge"
        || id.starts_with("brave")
        || has(&["\\chrome.exe", "\\msedge.exe", "\\brave.exe", "chromium", "vivaldi"])
    {
        App::Browser
    } else if has(&["microsoft.windows.explorer", "\\explorer.exe"]) {
        App::Files
    } else if has(&["discord"]) {
        App::Discord
    } else if has(&["spotify"]) {
        App::Spotify
    } else if has(&[
        "zedindustries",
        "\\zed.exe",
        "visualstudiocode",
        "\\code.exe",
        "\\cursor.exe",
    ]) {
        App::Code
    } else if has(&["obsidian"]) {
        App::Notes
    } else if has(&["office.winword", "\\winword.exe"]) {
        App::Office(Kind::Word)
    } else if has(&["office.excel", "\\excel.exe"]) {
        App::Office(Kind::Excel)
    } else if has(&["office.powerpnt", "\\powerpnt.exe"]) {
        App::Office(Kind::PowerPoint)
    } else if has(&["office.msaccess", "\\msaccess.exe"]) {
        App::Office(Kind::Access)
    } else if has(&["office.outlook", "\\outlook.exe", "outlookforwindows", "\\olk.exe"]) {
        App::Outlook
    } else if has(&["onenote"]) {
        App::OneNote
    } else if has(&["acrobat", "\\acrord32.exe"]) {
        App::Acrobat
    } else {
        App::Other
    }
}
fn names(a: App) -> &'static [&'static str] {
    match a {
        App::Claude => &["File", "Edit", "View", "Window", "Help"],
        App::Steam => &["View", "Friends", "Games", "Window", "Help"],
        App::Stremio => &["Edit", "View", "Go", "Window"],
        App::Browser => &["File", "Edit", "View", "History", "Bookmarks", "Tab", "Window"],
        App::Files => &["File", "Edit", "View", "Go", "Window"],
        App::Discord => &["Edit", "View", "Go", "Voice", "Window"],
        App::Spotify => &["Edit", "View", "Go", "Playback", "Window"],
        App::Code => &["File", "Edit", "View", "Go", "Window"],
        App::Notes => &["File", "Edit", "View", "Go", "Window"],
        App::Office(k) => crate::office::names(k),
        App::Outlook => &["File", "Edit", "View", "Message", "Window"],
        App::OneNote => &["File", "Edit", "View", "Insert", "Format", "Window"],
        App::Acrobat => &["File", "Edit", "View", "Go", "Window"],
        App::Other => &["File", "Edit", "View", "Window"],
    }
}
/// The menu `name` of such an app; None where the ordinary one will do.
fn made(a: App, name: &str) -> Option<Vec<Entry>> {
    let k = |l: &str, h: &'static str, v: &[u16]| keys(l, h, v);
    let open = |l: &str, t: &str| item(l, Act::Open(t.into()));
    let l = || Entry::Line;
    Some(match (a, name) {
        // From the menu Claude itself comes with.
        (App::Claude, "File") => vec![
            k("New Session", "Ctrl+N", &[CTRL, 0x4E]),
            k("New Side Chat", "Ctrl+;", &[CTRL, 0xBA]),
            k("New Code Window", "Ctrl+Alt+Shift+N", &[CTRL, ALT, SHIFT, 0x4E]),
            k("Reopen Closed Session", "Ctrl+Shift+T", &[CTRL, SHIFT, 0x54]),
            l(),
            k("Open File", "Ctrl+Alt+Shift+O", &[CTRL, ALT, SHIFT, 0x4F]),
            k("Open Folder", "Ctrl+Shift+O", &[CTRL, SHIFT, 0x4F]),
            l(),
            k("Settings", "Ctrl+,", &[CTRL, 0xBC]),
            l(),
            k("Close", "Ctrl+W", &[CTRL, 0x57]),
        ],
        (App::Claude, "Edit") => vec![
            k("Undo", "Ctrl+Z", &[CTRL, 0x5A]),
            k("Redo", "Ctrl+Y", &[CTRL, 0x59]),
            l(),
            k("Cut", "Ctrl+X", &[CTRL, 0x58]),
            k("Copy", "Ctrl+C", &[CTRL, INSERT]),
            k("Paste", "Ctrl+V", &[SHIFT, INSERT]),
            k("Paste and Match Style", "Ctrl+Shift+V", &[CTRL, SHIFT, 0x56]),
            k("Select All", "Ctrl+A", &[CTRL, 0x41]),
            l(),
            k("Find", "Ctrl+F", &[CTRL, 0x46]),
            k("Find Next", "F3", &[0x72]),
            k("Find Previous", "Shift+F3", &[SHIFT, 0x72]),
        ],
        (App::Claude, "View") => vec![
            k("Command Palette", "Ctrl+K", &[CTRL, 0x4B]),
            k("Sidebar", "Ctrl+B", &[CTRL, 0x42]),
            l(),
            k("Actual Size", "Ctrl+0", &[CTRL, 0x30]),
            k("Zoom In", "Ctrl++", &[CTRL, 0xBB]),
            k("Zoom Out", "Ctrl+-", &[CTRL, 0xBD]),
            l(),
            k("Enter Full Screen", "F11", &[0x7A]),
        ],
        (App::Claude, "Help") => vec![
            k("Claude Help", "F1", &[0x70]),
            k("Keyboard Shortcuts", "Ctrl+/", &[CTRL, 0xBF]),
        ],
        (App::Steam, "View") => vec![
            open("Store", "steam://store"),
            open("Library", "steam://open/games"),
            open("Downloads", "steam://open/downloads"),
            open("Screenshots", "steam://open/screenshots"),
            l(),
            open("Big Picture Mode", "steam://open/bigpicture"),
            l(),
            open("Settings", "steam://open/settings"),
        ],
        (App::Steam, "Friends") => vec![open("Friends List", "steam://open/friends")],
        (App::Steam, "Games") => vec![
            open("View Library", "steam://open/games"),
            open("Activate a Product", "steam://open/activateproduct"),
            open("Game Servers", "steam://open/servers"),
        ],
        (App::Steam, "Help") => vec![open("Steam Support", "https://help.steampowered.com/")],
        (App::Stremio, "Go") => vec![
            open("Board", "stremio:///board"),
            open("Discover", "stremio:///discover"),
            open("Library", "stremio:///library"),
        ],
        (App::Spotify, "Go") => vec![
            open("Home", "spotify:home"),
            open("Search", "spotify:search"),
            open("Liked Songs", "spotify:collection:tracks"),
        ],
        (App::Browser, "File") => vec![
            k("New Tab", "Ctrl+T", &[CTRL, 0x54]),
            k("New Window", "Ctrl+N", &[CTRL, 0x4E]),
            k("New Private Window", "Ctrl+Shift+N", &[CTRL, SHIFT, 0x4E]),
            k("Reopen Closed Tab", "Ctrl+Shift+T", &[CTRL, SHIFT, 0x54]),
            l(),
            k("Open File", "Ctrl+O", &[CTRL, 0x4F]),
            k("Open Location", "Ctrl+L", &[CTRL, 0x4C]),
            l(),
            k("Close Tab", "Ctrl+W", &[CTRL, 0x57]),
            k("Close Window", "Ctrl+Shift+W", &[CTRL, SHIFT, 0x57]),
            l(),
            k("Save Page As", "Ctrl+S", &[CTRL, 0x53]),
            k("Print", "Ctrl+P", &[CTRL, 0x50]),
        ],
        (App::Browser, "View") => vec![
            k("Reload This Page", "Ctrl+R", &[CTRL, 0x52]),
            k("Force Reload", "Ctrl+Shift+R", &[CTRL, SHIFT, 0x52]),
            l(),
            k("Actual Size", "Ctrl+0", &[CTRL, 0x30]),
            k("Zoom In", "Ctrl++", &[CTRL, 0xBB]),
            k("Zoom Out", "Ctrl+-", &[CTRL, 0xBD]),
            l(),
            k("Bookmarks Bar", "Ctrl+Shift+B", &[CTRL, SHIFT, 0x42]),
            k("Enter Full Screen", "F11", &[0x7A]),
            l(),
            k("View Source", "Ctrl+U", &[CTRL, 0x55]),
            k("Developer Tools", "F12", &[0x7B]),
        ],
        (App::Browser, "History") => vec![
            k("Back", "Alt+←", &[ALT, 0x25]),
            k("Forward", "Alt+→", &[ALT, 0x27]),
            k("Home", "Alt+Home", &[ALT, 0x24]),
            l(),
            k("Show Full History", "Ctrl+H", &[CTRL, 0x48]),
            k("Downloads", "Ctrl+J", &[CTRL, 0x4A]),
            k("Clear Browsing Data", "Ctrl+Shift+Del", &[CTRL, SHIFT, 0x2E]),
        ],
        (App::Browser, "Bookmarks") => vec![
            k("Bookmark This Tab", "Ctrl+D", &[CTRL, 0x44]),
            k("Bookmark All Tabs", "Ctrl+Shift+D", &[CTRL, SHIFT, 0x44]),
            l(),
            k("Bookmark Manager", "Ctrl+Shift+O", &[CTRL, SHIFT, 0x4F]),
        ],
        (App::Browser, "Tab") => vec![
            k("Next Tab", "Ctrl+Tab", &[CTRL, 0x09]),
            k("Previous Tab", "Ctrl+Shift+Tab", &[CTRL, SHIFT, 0x09]),
            k("Last Tab", "Ctrl+9", &[CTRL, 0x39]),
            l(),
            k("Search Tabs", "Ctrl+Shift+A", &[CTRL, SHIFT, 0x41]),
        ],
        (App::Files, "File") => vec![
            k("New Tab", "Ctrl+T", &[CTRL, 0x54]),
            k("New Window", "Ctrl+N", &[CTRL, 0x4E]),
            k("New Folder", "Ctrl+Shift+N", &[CTRL, SHIFT, 0x4E]),
            l(),
            k("Rename", "F2", &[0x71]),
            k("Properties", "Alt+Enter", &[ALT, 0x0D]),
            l(),
            k("Close Tab", "Ctrl+W", &[CTRL, 0x57]),
        ],
        (App::Files, "View") => vec![
            k("Extra Large Icons", "Ctrl+Shift+1", &[CTRL, SHIFT, 0x31]),
            k("Large Icons", "Ctrl+Shift+2", &[CTRL, SHIFT, 0x32]),
            k("Medium Icons", "Ctrl+Shift+3", &[CTRL, SHIFT, 0x33]),
            k("List", "Ctrl+Shift+5", &[CTRL, SHIFT, 0x35]),
            k("Details", "Ctrl+Shift+6", &[CTRL, SHIFT, 0x36]),
            l(),
            k("Preview Pane", "Alt+P", &[ALT, 0x50]),
            k("Refresh", "F5", &[0x74]),
            k("Enter Full Screen", "F11", &[0x7A]),
        ],
        (App::Files, "Go") => vec![
            k("Back", "Alt+←", &[ALT, 0x25]),
            k("Forward", "Alt+→", &[ALT, 0x27]),
            k("Enclosing Folder", "Alt+↑", &[ALT, 0x26]),
            l(),
            open("Desktop", "shell:Desktop"),
            open("Documents", "shell:Personal"),
            open("Downloads", "shell:Downloads"),
            open("Pictures", "shell:My Pictures"),
            open("This PC", "shell:MyComputerFolder"),
            open("Recycle Bin", "shell:RecycleBinFolder"),
            l(),
            k("Go to Folder", "Ctrl+L", &[CTRL, 0x4C]),
        ],
        (App::Discord, "Go") => vec![
            k("Quick Switcher", "Ctrl+K", &[CTRL, 0x4B]),
            l(),
            k("Previous Channel", "Alt+↑", &[ALT, 0x26]),
            k("Next Channel", "Alt+↓", &[ALT, 0x28]),
            k("Previous Server", "Ctrl+Alt+↑", &[CTRL, ALT, 0x26]),
            k("Next Server", "Ctrl+Alt+↓", &[CTRL, ALT, 0x28]),
            l(),
            k("Settings", "Ctrl+,", &[CTRL, 0xBC]),
            k("Keyboard Shortcuts", "Ctrl+/", &[CTRL, 0xBF]),
        ],
        (App::Discord, "Voice") => vec![
            k("Mute", "Ctrl+Shift+M", &[CTRL, SHIFT, 0x4D]),
            k("Deafen", "Ctrl+Shift+D", &[CTRL, SHIFT, 0x44]),
        ],
        (App::Spotify, "Playback") => vec![
            k("Play or Pause", "", &[0xB3]),
            k("Next", "", &[0xB0]),
            k("Previous", "", &[0xB1]),
        ],
        (App::Code, "File") => vec![
            k("New File", "Ctrl+N", &[CTRL, 0x4E]),
            k("New Window", "Ctrl+Shift+N", &[CTRL, SHIFT, 0x4E]),
            l(),
            k("Open File", "Ctrl+O", &[CTRL, 0x4F]),
            l(),
            k("Save", "Ctrl+S", &[CTRL, 0x53]),
            k("Save As", "Ctrl+Shift+S", &[CTRL, SHIFT, 0x53]),
            l(),
            k("Settings", "Ctrl+,", &[CTRL, 0xBC]),
            l(),
            k("Close Tab", "Ctrl+W", &[CTRL, 0x57]),
        ],
        (App::Code, "View") => vec![
            k("Command Palette", "Ctrl+Shift+P", &[CTRL, SHIFT, 0x50]),
            l(),
            k("Files", "Ctrl+Shift+E", &[CTRL, SHIFT, 0x45]),
            k("Search in Files", "Ctrl+Shift+F", &[CTRL, SHIFT, 0x46]),
            l(),
            k("Zoom In", "Ctrl++", &[CTRL, 0xBB]),
            k("Zoom Out", "Ctrl+-", &[CTRL, 0xBD]),
            l(),
            k("Enter Full Screen", "F11", &[0x7A]),
        ],
        (App::Code, "Go") => vec![
            k("Go to File", "Ctrl+P", &[CTRL, 0x50]),
            k("Go to Line", "Ctrl+G", &[CTRL, 0x47]),
            k("Go to Definition", "F12", &[0x7B]),
        ],
        (App::Notes, "File") => vec![
            k("New Note", "Ctrl+N", &[CTRL, 0x4E]),
            k("New Tab", "Ctrl+T", &[CTRL, 0x54]),
            l(),
            k("Settings", "Ctrl+,", &[CTRL, 0xBC]),
            l(),
            k("Close Tab", "Ctrl+W", &[CTRL, 0x57]),
        ],
        (App::Notes, "View") => vec![
            k("Command Palette", "Ctrl+P", &[CTRL, 0x50]),
            k("Reading or Editing", "Ctrl+E", &[CTRL, 0x45]),
            k("Graph View", "Ctrl+G", &[CTRL, 0x47]),
            l(),
            k("Zoom In", "Ctrl++", &[CTRL, 0xBB]),
            k("Zoom Out", "Ctrl+-", &[CTRL, 0xBD]),
        ],
        (App::Notes, "Go") => vec![
            k("Open Note", "Ctrl+O", &[CTRL, 0x4F]),
            k("Search in All Notes", "Ctrl+Shift+F", &[CTRL, SHIFT, 0x46]),
        ],
        (App::Outlook, "File") => vec![
            k("New Email", "Ctrl+Shift+M", &[CTRL, SHIFT, 0x4D]),
            k("New Appointment", "Ctrl+Shift+A", &[CTRL, SHIFT, 0x41]),
            k("New Meeting", "Ctrl+Shift+Q", &[CTRL, SHIFT, 0x51]),
            k("New Contact", "Ctrl+Shift+C", &[CTRL, SHIFT, 0x43]),
            l(),
            k("Save", "Ctrl+S", &[CTRL, 0x53]),
            k("Print", "Ctrl+P", &[CTRL, 0x50]),
        ],
        (App::Outlook, "View") => vec![
            k("Mail", "Ctrl+1", &[CTRL, 0x31]),
            k("Calendar", "Ctrl+2", &[CTRL, 0x32]),
            k("People", "Ctrl+3", &[CTRL, 0x33]),
            k("Tasks", "Ctrl+4", &[CTRL, 0x34]),
            l(),
            k("Search", "Ctrl+E", &[CTRL, 0x45]),
            k("Send and Receive", "F9", &[0x78]),
        ],
        (App::Outlook, "Message") => vec![
            k("Reply", "Ctrl+R", &[CTRL, 0x52]),
            k("Reply All", "Ctrl+Shift+R", &[CTRL, SHIFT, 0x52]),
            k("Forward", "Ctrl+F", &[CTRL, 0x46]),
            l(),
            k("Mark as Read", "Ctrl+Q", &[CTRL, 0x51]),
            k("Mark as Unread", "Ctrl+U", &[CTRL, 0x55]),
            k("Move to Folder", "Ctrl+Shift+V", &[CTRL, SHIFT, 0x56]),
        ],
        (App::OneNote, "File") => vec![
            k("New Page", "Ctrl+N", &[CTRL, 0x4E]),
            k("New Section", "Ctrl+T", &[CTRL, 0x54]),
            k("New Window", "Ctrl+M", &[CTRL, 0x4D]),
            l(),
            k("Open Notebook", "Ctrl+O", &[CTRL, 0x4F]),
            k("Sync Now", "Shift+F9", &[SHIFT, 0x78]),
            l(),
            k("Print", "Ctrl+P", &[CTRL, 0x50]),
        ],
        (App::OneNote, "View") => vec![
            k("Full Page View", "F11", &[0x7A]),
            l(),
            k("Zoom In", "Ctrl+Alt+Shift++", &[CTRL, ALT, SHIFT, 0xBB]),
            k("Zoom Out", "Ctrl+Alt+Shift+-", &[CTRL, ALT, SHIFT, 0xBD]),
            l(),
            k("Search All Notebooks", "Ctrl+E", &[CTRL, 0x45]),
        ],
        (App::OneNote, "Insert") => vec![
            k("Link", "Ctrl+K", &[CTRL, 0x4B]),
            k("Date", "Alt+Shift+D", &[ALT, SHIFT, 0x44]),
            k("Date and Time", "Alt+Shift+F", &[ALT, SHIFT, 0x46]),
            l(),
            k("Equation", "Alt+=", &[ALT, 0xBB]),
            k("To Do Tag", "Ctrl+1", &[CTRL, 0x31]),
        ],
        (App::OneNote, "Format") => vec![
            k("Bold", "Ctrl+B", &[CTRL, 0x42]),
            k("Italic", "Ctrl+I", &[CTRL, 0x49]),
            k("Underline", "Ctrl+U", &[CTRL, 0x55]),
            l(),
            k("Bulleted List", "Ctrl+.", &[CTRL, 0xBE]),
            k("Numbered List", "Ctrl+/", &[CTRL, 0xBF]),
            l(),
            k("Check Spelling", "F7", &[0x76]),
        ],
        (App::Acrobat, "File") => vec![
            k("Open", "Ctrl+O", &[CTRL, 0x4F]),
            l(),
            k("Save", "Ctrl+S", &[CTRL, 0x53]),
            k("Save As", "Ctrl+Shift+S", &[CTRL, SHIFT, 0x53]),
            l(),
            k("Document Properties", "Ctrl+D", &[CTRL, 0x44]),
            k("Print", "Ctrl+P", &[CTRL, 0x50]),
            l(),
            k("Settings", "Ctrl+K", &[CTRL, 0x4B]),
            l(),
            k("Close File", "Ctrl+W", &[CTRL, 0x57]),
        ],
        (App::Acrobat, "Edit") => vec![
            k("Undo", "Ctrl+Z", &[CTRL, 0x5A]),
            k("Redo", "Ctrl+Shift+Z", &[CTRL, SHIFT, 0x5A]),
            l(),
            k("Cut", "Ctrl+X", &[CTRL, 0x58]),
            k("Copy", "Ctrl+C", &[CTRL, INSERT]),
            k("Paste", "Ctrl+V", &[SHIFT, INSERT]),
            k("Select All", "Ctrl+A", &[CTRL, 0x41]),
            l(),
            k("Find", "Ctrl+F", &[CTRL, 0x46]),
            k("Advanced Search", "Ctrl+Shift+F", &[CTRL, SHIFT, 0x46]),
        ],
        (App::Acrobat, "View") => vec![
            k("Fit Page", "Ctrl+0", &[CTRL, 0x30]),
            k("Actual Size", "Ctrl+1", &[CTRL, 0x31]),
            k("Fit Width", "Ctrl+2", &[CTRL, 0x32]),
            l(),
            k("Zoom In", "Ctrl++", &[CTRL, 0xBB]),
            k("Zoom Out", "Ctrl+-", &[CTRL, 0xBD]),
            l(),
            k("Rotate Clockwise", "Ctrl+Shift++", &[CTRL, SHIFT, 0xBB]),
            l(),
            k("Read Mode", "Ctrl+H", &[CTRL, 0x48]),
            k("Enter Full Screen", "Ctrl+L", &[CTRL, 0x4C]),
        ],
        (App::Acrobat, "Go") => vec![
            k("First Page", "Home", &[0x24]),
            k("Previous Page", "←", &[0x25]),
            k("Next Page", "→", &[0x27]),
            k("Last Page", "End", &[0x23]),
            l(),
            k("Go to Page", "Ctrl+Shift+N", &[CTRL, SHIFT, 0x4E]),
        ],
        _ => return None,
    })
}

/// Whether the window has a menu of the classic kind.
pub fn classic(h: isize) -> bool {
    !tops(h).is_empty()
}
/// What the bar shows after the app's name. `seen` is what else could be read of the app.
pub fn bar(front: Option<(isize, &str)>, seen: &crate::uimenu::Seen) -> Vec<String> {
    let Some((h, id)) = front else {
        return names(App::Other).iter().map(|s| s.to_string()).collect();
    };
    let mut v: Vec<String> = tops(h).into_iter().map(|t| t.1).collect();
    if v.is_empty() && !seen.1 {
        v = seen.0.iter().map(|s| s.0.clone()).collect();
    }
    if v.is_empty() {
        // What was found in the app goes between the ordinary menus.
        let mut v: Vec<String> = names(which(id)).iter().map(|s| s.to_string()).collect();
        for (n, _) in &seen.0 {
            if !v.contains(n) {
                v.insert(v.len() - 1, n.clone());
            }
        }
        return v;
    }
    if !v.iter().any(|n| n == "Window") {
        v.push("Window".into());
    }
    v
}
/// The entries of one of them; None for one of the ordinary menus.
pub fn entries(front: Option<(isize, &str)>, name: &str, seen: &crate::uimenu::Seen) -> Option<Vec<Entry>> {
    let (h, id) = front?;
    match tops(h).into_iter().find(|t| t.1 == name) {
        Some((i, _, m)) => {
            ask(h, WM_INITMENU, bar_of(h).map_or(0, |m| m.0 as usize), 0);
            let v = read(h, m, i, 0);
            Some(if v.is_empty() {
                vec![Entry::Item {
                    label: "Nothing Here".into(),
                    hint: "".into(),
                    act: None,
                    check: false,
                }]
            } else {
                v
            })
        }
        None if !seen.0.is_empty() => seen.0.iter().find(|s| s.0 == name).and_then(|s| s.1.clone()),
        None => match which(id) {
            App::Office(k) => crate::office::entries(h, k, name),
            a => made(a, name),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A bar that is on no window is found among everything else a program has.
    #[test]
    fn a_bar_on_no_window_is_found() {
        use windows::core::{HSTRING, w};
        unsafe {
            let menu = |names: &[&str]| {
                let m = CreatePopupMenu().unwrap();
                for (i, n) in names.iter().enumerate() {
                    AppendMenuW(m, MF_STRING, 100 + i, &HSTRING::from(*n)).unwrap();
                }
                m
            };
            let bar = |names: &[&str], entries: &[&str]| {
                let m = CreateMenu().unwrap();
                for n in names {
                    AppendMenuW(m, MF_POPUP, menu(entries).0 as usize, &HSTRING::from(*n)).unwrap();
                }
                m
            };
            let small = bar(&["&File", "&Edit", "&Help"], &["One"]);
            let real = bar(&["&File", "&Edit", "Effe&ct", "&Help"], &["One", "Two", "Three"]);
            // Lists inside a menu, and one without letters, are none.
            let brushes = bar(
                &["&Arrows", "&Artistic", "&Borders", "&Images"],
                &["1", "2", "3", "4", "5"],
            );
            AppendMenuW(GetSubMenu(real, 0), MF_POPUP, brushes.0 as usize, w!("Brushes")).unwrap();
            let others = bar(
                &["Other Text", "Other Object", "Other Panel"],
                &["1", "2", "3", "4", "5", "6"],
            );
            let all = crate::handles::menus(std::process::id());
            for m in [small, real, brushes, others] {
                assert!(all.contains(&(m.0 as isize)), "the table lacks one of {}", all.len());
            }
            let found = bar_among(&all);
            for m in [small, real, others] {
                let _ = DestroyMenu(m);
            }
            assert_eq!(found, Some(real.0 as isize));
            assert!(!crate::handles::menus(std::process::id()).contains(&(real.0 as isize)));
        }
    }
    /// EXE=…: prints the menus of an open program as the bar would have them. Chooses nothing.
    #[test]
    #[ignore]
    fn of_an_open_program() {
        let exe = std::env::var("EXE").unwrap().to_lowercase();
        let t = std::time::Instant::now();
        let all = win::list_windows(&[], &mut Default::default());
        for w in all
            .iter()
            .filter(|w| win::program_of(w.hwnd).to_lowercase().ends_with(&exe))
        {
            let front = Some((w.hwnd, w.app.as_str()));
            let seen = Default::default();
            println!(
                "BAR {} {:?} after {:?}",
                win::class(win::hwnd(w.hwnd)),
                bar(front, &seen),
                t.elapsed()
            );
            for n in bar(front, &seen) {
                let v = entries(front, &n, &seen).unwrap_or_default();
                println!("  {n}: {} entries", v.len());
                for e in v.iter().take(6) {
                    println!("      {}", format!("{e:?}").chars().take(150).collect::<String>());
                }
            }
        }
    }
    #[test]
    fn names_lose_their_marks() {
        assert_eq!(
            split("Save &As...\tCtrl+Shift+S"),
            ("Save As".into(), "Ctrl+Shift+S".into())
        );
        assert_eq!(split("Black && &White"), ("Black & White".into(), "".into()));
        assert_eq!(split("Einstellungen…"), ("Einstellungen".into(), "".into()));
    }
    #[test]
    fn every_menu_holds_something() {
        for a in [
            App::Claude,
            App::Steam,
            App::Stremio,
            App::Browser,
            App::Files,
            App::Discord,
            App::Spotify,
            App::Code,
            App::Notes,
            App::Outlook,
            App::OneNote,
            App::Acrobat,
            App::Other,
        ] {
            for n in names(a) {
                let v = made(a, n);
                assert!(
                    v.as_ref().is_some_and(|v| !v.is_empty() && *v == tidy(v.clone()))
                        || ["File", "Edit", "View", "Window"].contains(n),
                    "{a:?} {n}"
                );
            }
        }
    }
    #[test]
    fn apps_are_told_apart() {
        for (id, a) in [
            ("Chrome", App::Browser),
            ("MSEdge", App::Browser),
            ("Chrome._crx_abc", App::Other),
            ("com.squirrel.Discord.Discord", App::Discord),
            ("C:\\Users\\me\\AppData\\Roaming\\Spotify\\Spotify.exe", App::Spotify),
            ("Microsoft.Windows.Explorer", App::Files),
            ("Microsoft.Office.WINWORD.EXE.15", App::Office(Kind::Word)),
            ("Microsoft.Office.ONENOTE.EXE.15", App::OneNote),
            ("AcrobatReader", App::Acrobat),
            ("ZedIndustries.Zed", App::Code),
            ("Claude_x!Claude", App::Claude),
            ("{7C5A40EF}\\Steam\\steam.exe", App::Steam),
            ("C:\\x\\steamapps\\common\\Game\\game.exe", App::Other),
        ] {
            assert_eq!(which(id), a, "{id}");
        }
    }
    /// HWND=… of a window of ours: prints its menus, and runs the entry RUN.
    #[test]
    #[ignore]
    fn look_into() {
        let h: isize = std::env::var("HWND").unwrap().parse().unwrap();
        let run = std::env::var("RUN").unwrap_or_default();
        for n in bar(Some((h, "x")), &Default::default()) {
            println!("MENU {n}");
            fn show(v: Vec<Entry>, run: &str, pad: &str) {
                for e in v {
                    match e {
                        Entry::More { label, items } => {
                            println!("MENU {pad}{label} >");
                            show(items, run, &format!("{pad}  "));
                        }
                        Entry::Line => println!("MENU {pad}--"),
                        Entry::Item {
                            label,
                            hint,
                            act,
                            check,
                        } => {
                            println!("MENU {pad}{label} [{hint}] on {} check {check}", act.is_some());
                            if label == run
                                && let Some(Act::Command(h, m, w, l)) = act
                            {
                                win::command(h, m, w, l);
                                println!("MENU ran {label}");
                            }
                        }
                    }
                }
            }
            show(
                entries(Some((h, "x")), &n, &Default::default()).unwrap_or_default(),
                &run,
                "  ",
            );
        }
    }
}
