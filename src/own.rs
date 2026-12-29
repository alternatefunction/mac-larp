// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The menus people make for themselves: what is in them, and how they are kept. They stand in the menu bar beside the
//! name of the app in front, on one monitor, and are the same for every app.
use crate::config::Pin;
use crate::menu::{Act, Entry};
use serde::{Deserialize, Serialize};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// What mac larp itself can do for an entry.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Doing {
    Search,
    ControlCenter,
    Notifications,
    Settings,
    Screenshot,
    Clipboard,
    TaskView,
    Desktop,
    TaskManager,
    PlayPause,
    NextSong,
    LastSong,
    Mute,
    EmptyBin,
    Lock,
    Sleep,
    Restart,
    ShutDown,
}
impl Doing {
    pub const ALL: [(Self, &str); 18] = [
        (Self::Search, "Search"),
        (Self::ControlCenter, "Control Center"),
        (Self::Notifications, "Notification Center"),
        (Self::Settings, "mac larp settings"),
        (Self::Screenshot, "Screenshot"),
        (Self::Clipboard, "Clipboard history"),
        (Self::TaskView, "Task View"),
        (Self::Desktop, "Show the desktop"),
        (Self::TaskManager, "Task Manager"),
        (Self::PlayPause, "Play or pause"),
        (Self::NextSong, "Next song"),
        (Self::LastSong, "Previous song"),
        (Self::Mute, "Mute or unmute"),
        (Self::EmptyBin, "Empty the Recycle Bin"),
        (Self::Lock, "Lock"),
        (Self::Sleep, "Sleep"),
        (Self::Restart, "Restart"),
        (Self::ShutDown, "Shut down"),
    ];
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|d| d.0 == self).map_or("", |d| d.1)
    }
    fn act(self) -> Act {
        let win = |k: VIRTUAL_KEY| Act::Keys(vec![VK_LWIN.0, k.0]);
        let one = |k: VIRTUAL_KEY| Act::Keys(vec![k.0]);
        match self {
            Self::Search => Act::Search,
            Self::ControlCenter => Act::Center(true),
            Self::Notifications => Act::Center(false),
            Self::Settings => Act::Settings,
            Self::Screenshot => Act::Keys(vec![VK_LWIN.0, VK_SHIFT.0, VK_S.0]),
            Self::Clipboard => win(VK_V),
            Self::TaskView => win(VK_TAB),
            Self::Desktop => win(VK_D),
            Self::TaskManager => Act::Open("taskmgr.exe".into()),
            Self::PlayPause => one(VK_MEDIA_PLAY_PAUSE),
            Self::NextSong => one(VK_MEDIA_NEXT_TRACK),
            Self::LastSong => one(VK_MEDIA_PREV_TRACK),
            Self::Mute => one(VK_VOLUME_MUTE),
            Self::EmptyBin => Act::EmptyTrash,
            Self::Lock => Act::Lock,
            Self::Sleep => Act::Sleep,
            Self::Restart => Act::Restart,
            Self::ShutDown => Act::Shutdown,
        }
    }
}

/// What an entry does.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub enum Deed {
    App(Pin),
    /// A file or a folder.
    Open(String),
    Site(String),
    /// Keys for the app in front, in the order they go down.
    Keys(Vec<u16>),
    Do(Doing),
}
impl Deed {
    /// None while something is still missing.
    fn act(&self) -> Option<Act> {
        match self {
            Self::App(p) => (!p.id.is_empty()).then(|| Act::Launch(p.id.clone())),
            Self::Open(p) => {
                let p = p.trim().trim_matches('"');
                (!p.is_empty()).then(|| Act::Open(p.into()))
            }
            Self::Site(s) => site(s).map(Act::Open),
            Self::Keys(k) => (!k.is_empty()).then(|| Act::Keys(k.clone())),
            Self::Do(d) => Some(d.act()),
        }
    }
    /// In a few words, for those who want to know before they use it.
    pub fn says(&self) -> String {
        match self {
            Self::App(p) if p.id.is_empty() => "Opens an app: none chosen yet".into(),
            Self::App(p) => format!("Opens {} ({})", p.name, p.id),
            Self::Open(p) if p.trim().is_empty() => "Opens a file or folder: none chosen yet".into(),
            Self::Open(p) => format!("Opens {}", p.trim()),
            Self::Site(s) => site(s).map_or("Opens a website: none yet".into(), |s| format!("Opens {s}")),
            Self::Keys(k) if k.is_empty() => "Presses a shortcut: none yet".into(),
            Self::Keys(k) => format!("Presses {}", keys(k)),
            Self::Do(d) => d.name().into(),
        }
    }
}
/// The address of a website. Whatever is typed, it never opens anything but a page.
fn site(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.contains(char::is_whitespace) {
        return None;
    }
    let low = s.to_ascii_lowercase();
    if low.starts_with("https://") || low.starts_with("http://") {
        return Some(s.into());
    }
    Some(format!("https://{s}"))
}

pub const CTRL: u16 = VK_CONTROL.0;
pub const SHIFT: u16 = VK_SHIFT.0;
pub const ALT: u16 = VK_MENU.0;
pub const WIN: u16 = VK_LWIN.0;
/// Ctrl, Shift, Alt or the Windows key, whichever side of the keyboard it is on.
pub fn held_with(k: u16) -> Option<u16> {
    match VIRTUAL_KEY(k) {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => Some(CTRL),
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => Some(SHIFT),
        VK_MENU | VK_LMENU | VK_RMENU => Some(ALT),
        VK_LWIN | VK_RWIN => Some(WIN),
        _ => None,
    }
}
/// A shortcut the way people write it.
pub fn keys(k: &[u16]) -> String {
    k.iter().map(|k| key(*k)).collect::<Vec<_>>().join("+")
}
fn key(k: u16) -> String {
    let word = match VIRTUAL_KEY(k) {
        VK_CONTROL => "Ctrl",
        VK_SHIFT => "Shift",
        VK_MENU => "Alt",
        VK_LWIN => "Win",
        VK_RETURN => "Enter",
        VK_ESCAPE => "Esc",
        VK_SPACE => "Space",
        VK_TAB => "Tab",
        VK_BACK => "Backspace",
        VK_DELETE => "Delete",
        VK_INSERT => "Insert",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "Page Up",
        VK_NEXT => "Page Down",
        VK_LEFT => "Left",
        VK_RIGHT => "Right",
        VK_UP => "Up",
        VK_DOWN => "Down",
        VK_SNAPSHOT => "Print Screen",
        VK_PAUSE => "Pause",
        VK_MEDIA_PLAY_PAUSE => "Play",
        VK_MEDIA_NEXT_TRACK => "Next Song",
        VK_MEDIA_PREV_TRACK => "Previous Song",
        VK_VOLUME_MUTE => "Mute",
        VK_VOLUME_UP => "Volume Up",
        VK_VOLUME_DOWN => "Volume Down",
        _ => "",
    };
    if !word.is_empty() {
        return word.into();
    }
    if (VK_F1.0..=VK_F24.0).contains(&k) {
        return format!("F{}", k - VK_F1.0 + 1);
    }
    if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&k) {
        return format!("Num {}", k - VK_NUMPAD0.0);
    }
    // The top bit only says that it is an accent.
    let c = unsafe { MapVirtualKeyW(k as u32, MAPVK_VK_TO_CHAR) } & 0xFFFF;
    char::from_u32(c)
        .filter(|c| !c.is_control())
        .map_or(format!("Key {k}"), |c| c.to_uppercase().to_string())
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub enum Kind {
    /// On the first level it is in the menu bar, below that it opens beside the menu it is in.
    Menu,
    Line,
    Item(Deed),
}
/// One line of the list that all menus of a preset are kept in. What is in a menu follows it, one level further in: so
/// they can go as deep as anybody likes, and the file stays easy to read.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Row {
    pub level: usize,
    #[serde(default)]
    pub name: String,
    pub kind: Kind,
    /// In the settings its content is out of sight.
    #[serde(skip)]
    pub folded: bool,
}
impl Row {
    pub fn new(level: usize, name: &str, kind: Kind) -> Self {
        Self {
            level,
            name: name.into(),
            kind,
            folded: false,
        }
    }
    /// Takes out what can't be made in the settings.
    fn plain(&mut self) {
        plain(&mut self.name);
        match &mut self.kind {
            Kind::Item(Deed::App(p)) => {
                plain(&mut p.id);
                plain(&mut p.name);
            }
            Kind::Item(Deed::Open(s) | Deed::Site(s)) => plain(s),
            // Windows knows keys from 1 to 254. Four can be held, with one more.
            Kind::Item(Deed::Keys(k)) if k.len() > 5 || k.iter().any(|k| !(1..=254).contains(k)) => k.clear(),
            _ => {}
        }
    }
    pub fn is_menu(&self) -> bool {
        self.kind == Kind::Menu
    }
    pub fn title(&self) -> &str {
        match self.name.trim() {
            "" => "Untitled",
            n => n,
        }
    }
}

/// What Windows has for those who look after a PC, in the menu of the logo.
pub fn tools() -> Vec<Row> {
    let line = || Row::new(0, "", Kind::Line);
    let open = |name: &str, what: &str| Row::new(0, name, Kind::Item(Deed::Open(what.into())));
    vec![
        open("Installed Apps", "ms-settings:appsfeatures"),
        open("Power Options", "ms-settings:powersleep"),
        open("Network Connections", "ncpa.cpl"),
        line(),
        open("Device Manager", "devmgmt.msc"),
        open("Disk Management", "diskmgmt.msc"),
        open("Computer Management", "compmgmt.msc"),
        open("Event Viewer", "eventvwr.msc"),
        open("Services", "services.msc"),
        open("Registry Editor", "regedit.exe"),
        line(),
        open("Terminal", "wt.exe"),
        Row::new(0, "Run\u{2026}", Kind::Item(Deed::Keys(vec![WIN, VK_R.0]))),
    ]
}
/// Where what belongs to a row ends: the first row after it that doesn't.
pub fn end(rows: &[Row], i: usize) -> usize {
    let level = rows[i].level;
    (i + 1..rows.len())
        .find(|&j| rows[j].level <= level)
        .unwrap_or(rows.len())
}
/// Puts right what can't be: a level that nothing leads to, or something else than a menu in the menu bar.
pub fn tidy(rows: &mut Vec<Row>) {
    while rows.first().is_some_and(|r| !r.is_menu()) {
        rows.remove(0);
    }
    let mut most = 0;
    for r in rows.iter_mut() {
        r.level = r.level.min(most);
        if !r.is_menu() {
            // The first one is a menu, so there always is one to be in.
            r.level = r.level.max(1);
        }
        most = r.level + usize::from(r.is_menu());
    }
}
/// Moves a row, with everything in it, before the row that is at `to` now, to this level. Returns where it is then.
pub fn shift(rows: &mut Vec<Row>, from: usize, to: usize, level: usize) -> usize {
    let stop = end(rows, from);
    if (from + 1..stop).contains(&to) {
        return from;
    }
    let was = rows[from].level;
    let mut part: Vec<Row> = rows.drain(from..stop).collect();
    for r in &mut part {
        r.level = r.level - was + level;
    }
    let at = if to >= stop { to - part.len() } else { to };
    rows.splice(at..at, part);
    tidy(rows);
    at
}
/// The entries of a menu, from the rows in it. The menus in that one are only looked at once they open.
pub fn entries(rows: &[Row]) -> Vec<Entry> {
    let (mut v, mut i) = (vec![], 0);
    while i < rows.len() {
        let (r, next) = (&rows[i], end(rows, i));
        v.push(match &r.kind {
            Kind::Line => Entry::Line,
            Kind::Menu => Entry::More {
                label: r.title().into(),
                rows: rows[i + 1..next].to_vec(),
            },
            Kind::Item(d) => Entry::Item {
                label: r.title().into(),
                hint: match d {
                    Deed::Keys(k) => keys(k).into(),
                    _ => "".into(),
                },
                act: d.act(),
                check: false,
            },
        });
        i = next;
    }
    if v.is_empty() {
        v.push(Entry::Item {
            label: "Empty".into(),
            hint: "".into(),
            act: None,
            check: false,
        });
    }
    v
}

/// Menus under a name.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Set {
    pub name: String,
    pub rows: Vec<Row>,
}
impl Set {
    /// The places of the menus that stand in the bar.
    pub fn menus(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.rows[i].level == 0).collect()
    }
    /// What a file from somebody else holds. Nothing in it does anything before it is used.
    pub fn read(s: &str) -> Result<Self, String> {
        let mut set: Self = serde_json::from_str(s.trim_start_matches('\u{feff}'))
            .map_err(|_| "That file doesn't hold menus of mac larp.".to_string())?;
        if set.rows.len() > MOST {
            return Err("There is far too much in that file.".into());
        }
        plain(&mut set.name);
        set.rows.iter_mut().for_each(Row::plain);
        tidy(&mut set.rows);
        Ok(set)
    }
}
const MOST: usize = 5000;
/// One line of text that isn't too long, like what can be typed.
fn plain(s: &mut String) {
    if s.contains(char::is_control) || s.len() > 2000 {
        *s = s.chars().filter(|c| !c.is_control()).take(2000).collect();
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct OwnCfg {
    pub shown: bool,
    /// The preset in use.
    pub on: usize,
    /// There are none until somebody makes one.
    pub sets: Vec<Set>,
    /// The monitor whose menu bar they are in; None is the main one.
    pub monitor: Option<String>,
}
impl Default for OwnCfg {
    fn default() -> Self {
        Self {
            shown: true,
            on: 0,
            sets: vec![],
            monitor: None,
        }
    }
}
impl OwnCfg {
    pub fn sane(&mut self) {
        self.sets.iter_mut().for_each(|s| tidy(&mut s.rows));
        self.on = self.on.min(self.sets.len().saturating_sub(1));
    }
    pub fn set(&self) -> Option<&Set> {
        self.sets.get(self.on)
    }
    /// The names in the menu bar.
    pub fn names(&self) -> Vec<String> {
        let Some(s) = self.set().filter(|_| self.shown) else {
            return vec![];
        };
        s.menus().into_iter().map(|i| s.rows[i].title().into()).collect()
    }
    /// What the menus from the one with this number on have in them.
    pub fn from(&self, n: usize) -> Vec<Entry> {
        let Some(s) = self.set() else { return vec![] };
        s.menus().get(n).map_or(vec![], |&i| entries(&s.rows[i..]))
    }
    pub fn menu(&self, n: usize) -> Vec<Entry> {
        let Some(s) = self.set() else { return vec![] };
        s.menus()
            .get(n)
            .map_or(vec![], |&i| entries(&s.rows[i + 1..end(&s.rows, i)]))
    }
    /// A name no other preset has.
    pub fn fresh(&self, name: &str) -> String {
        let taken = |n: &str| self.sets.iter().any(|s| s.name == n);
        if !taken(name) {
            return name.into();
        }
        (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn menu(level: usize, name: &str) -> Row {
        Row::new(level, name, Kind::Menu)
    }
    fn go(level: usize, name: &str) -> Row {
        Row::new(level, name, Kind::Item(Deed::Do(Doing::Lock)))
    }
    fn look(r: &[Row]) -> String {
        r.iter()
            .map(|r| format!("{}{}", r.name, r.level))
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn some() -> Vec<Row> {
        vec![
            menu(0, "a"),
            go(1, "b"),
            menu(1, "c"),
            go(2, "d"),
            menu(0, "e"),
            go(1, "f"),
        ]
    }
    #[test]
    fn a_row_moves_with_all_that_is_in_it() {
        let mut r = some();
        assert_eq!(shift(&mut r, 2, 6, 1), 4);
        assert_eq!(look(&r), "a0 b1 e0 f1 c1 d2");
        // Into the bar and back, further in than before.
        let at = shift(&mut r, 4, 0, 0);
        assert_eq!((at, look(&r).as_str()), (0, "c0 d1 a0 b1 e0 f1"));
        let at = shift(&mut r, 2, 6, 1);
        assert_eq!((at, look(&r).as_str()), (4, "c0 d1 e0 f1 a1 b2"));
        // Never into itself.
        let was = r.clone();
        assert_eq!(shift(&mut r, 4, 5, 2), 4);
        assert_eq!(r, was);
    }
    #[test]
    fn whatever_is_in_a_file_can_be_shown() {
        let mut r = vec![
            go(3, "x"),
            menu(7, "a"),
            go(0, "b"),
            go(9, "c"),
            menu(9, "d"),
            go(9, "e"),
        ];
        tidy(&mut r);
        assert_eq!(look(&r), "a0 b1 c1 d1 e2");
        assert!(Set::read("{}").is_err() && Set::read("[1]").is_err());
        let s = Set {
            name: "n".into(),
            rows: some(),
        };
        assert_eq!(Set::read(&serde_json::to_string(&s).unwrap()).unwrap(), s);
    }
    #[test]
    fn a_file_brings_only_what_could_be_made_here() {
        let s = Set {
            name: "a\nb".into(),
            rows: vec![
                menu(0, "m\r\nn"),
                Row::new(1, "k", Kind::Item(Deed::Keys(vec![CTRL, 700]))),
                Row::new(1, "k", Kind::Item(Deed::Keys(vec![VK_T.0; 6]))),
                Row::new(1, "k", Kind::Item(Deed::Keys(vec![CTRL, VK_T.0]))),
                Row::new(1, &"x".repeat(9000), Kind::Item(Deed::Open("C:\\a\n".into()))),
            ],
        };
        let r = Set::read(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!((r.name.as_str(), r.rows[0].name.as_str()), ("ab", "mn"));
        let kinds: Vec<_> = r.rows[1..].iter().map(|r| r.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                Kind::Item(Deed::Keys(vec![])),
                Kind::Item(Deed::Keys(vec![])),
                Kind::Item(Deed::Keys(vec![CTRL, VK_T.0])),
                Kind::Item(Deed::Open("C:\\a".into())),
            ]
        );
        assert_eq!(r.rows[4].name.len(), 2000);
    }
    #[test]
    fn menus_go_as_deep_as_anybody_likes() {
        let rows: Vec<Row> = (0..300).map(|i| menu(i, "m")).collect();
        let own = OwnCfg {
            sets: vec![Set {
                name: "deep".into(),
                rows,
            }],
            ..Default::default()
        };
        let s = serde_json::to_string(&own).unwrap();
        assert_eq!(serde_json::from_str::<OwnCfg>(&s).unwrap(), own);
        let (mut e, mut deep) = (own.menu(0), 0);
        while let [Entry::More { rows, .. }] = &e[..] {
            deep += 1;
            e = entries(rows);
        }
        assert_eq!(deep, 299);
        assert!(
            matches!(&e[..], [Entry::Item { act: None, .. }]),
            "the last one says that it is empty"
        );
    }
    #[test]
    fn a_website_is_never_a_program() {
        for (s, want) in [
            ("example.com", Some("https://example.com")),
            (" http://a.b ", Some("http://a.b")),
            ("calc.exe", Some("https://calc.exe")),
            ("file:///c:/x.exe", Some("https://file:///c:/x.exe")),
            ("", None),
            ("two words", None),
        ] {
            assert_eq!(site(s).as_deref(), want, "{s}");
        }
    }
    #[test]
    fn shortcuts_have_names() {
        assert_eq!(keys(&[CTRL, SHIFT, VK_T.0]), "Ctrl+Shift+T");
        assert_eq!(keys(&[ALT, VK_F4.0]), "Alt+F4");
        assert_eq!(held_with(VK_RWIN.0), Some(WIN));
        assert_eq!(held_with(VK_T.0), None);
    }
}
