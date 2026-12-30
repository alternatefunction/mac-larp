// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The Wi-Fi and Bluetooth lists inside the Control Center.
use crate::glyph;
use crate::gpu;
use crate::links::{Ask, Kind, Links, Lock, Net, Note, fits};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, pos2, vec2};
use std::collections::HashMap;

pub const HEAD: f32 = 52.0;
pub const FOOT: f32 = 38.0;
const ROW: f32 = 42.0;

#[derive(Clone, PartialEq, Debug)]
enum Line {
    Section(&'static str),
    Net(usize),
    Device(usize),
    Field,
    Buttons([&'static str; 2]),
    Text(String),
}
impl Line {
    fn high(&self) -> f32 {
        match self {
            Line::Section(_) => 26.0,
            Line::Net(_) | Line::Device(_) => ROW,
            Line::Field => 40.0,
            Line::Buttons(_) => 40.0,
            Line::Text(_) => 30.0,
        }
    }
}
#[derive(Clone, PartialEq, Debug)]
pub enum Spot {
    Switch,
    Row(usize),
    Eye,
    Button(&'static str),
    Settings,
}
/// What a click asks for.
pub enum Do {
    Switch(Kind, bool),
    Ask(Ask),
    Settings(Kind),
}

pub struct List {
    pub kind: Kind,
    pub links: Links,
    /// The row that is open, by its key.
    picked: Option<String>,
    typed: String,
    clear: bool,
    scroll: f32,
    over: Option<Spot>,
    /// Where each line is on its way to its place, below the head, and how much of it shows.
    rows: HashMap<String, (f32, f32)>,
}

/// One step of `dt` seconds from `v` towards `to`, landing softly.
pub fn ease(v: f32, to: f32, dt: f32) -> f32 {
    let v = v + (to - v) * (1.0 - (-14.0 * dt.max(0.0)).exp());
    if (to - v).abs() < 0.3 { to } else { v }
}

/// The way to Windows' own settings at the bottom of a page.
pub fn foot(card: Rect) -> Rect {
    Rect::from_min_max(
        pos2(card.left() + 8.0, card.bottom() - FOOT + 2.0),
        card.max - vec2(8.0, 6.0),
    )
}
/// The title of a page and what is at its bottom.
pub fn frame(p: &Painter, card: Rect, title: &str, below: &str, hot: bool, ink: Color32) {
    p.text(
        pos2(card.left() + 18.0, card.top() + 27.0),
        Align2::LEFT_CENTER,
        title,
        gpu::bold(14.0),
        ink,
    );
    let foot = foot(card);
    p.line_segment(
        [
            pos2(card.left() + 16.0, foot.top() - 2.0),
            pos2(card.right() - 16.0, foot.top() - 2.0),
        ],
        (1.0, ink.gamma_multiply(0.12)),
    );
    if hot {
        p.rect_filled(foot, 9.0, ink.gamma_multiply(0.1));
    }
    p.text(
        pos2(card.left() + 18.0, foot.center().y),
        Align2::LEFT_CENTER,
        below,
        gpu::font(12.5),
        ink,
    );
}

impl List {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            links: Links::default(),
            picked: None,
            typed: String::new(),
            clear: false,
            scroll: 0.0,
            over: None,
            rows: HashMap::new(),
        }
    }
    pub fn update(&mut self, l: Links) {
        // A refused password can be corrected right away.
        if let Some((k, Note::Failed(_))) = &l.note
            && l.note != self.links.note
            && l.nets.iter().any(|n| n.key() == *k && n.lock != Lock::Open)
        {
            self.pick(Some(k.clone()));
        }
        if let Some((k, Note::Same(_) | Note::Code | Note::Type(_))) = &l.note
            && l.note != self.links.note
        {
            self.pick(Some(k.clone()));
        }
        if l.note.is_none() && self.links.note.is_some() {
            self.pick(None);
        }
        self.links = l;
    }
    fn pick(&mut self, k: Option<String>) {
        self.picked = k;
        self.typed.clear();
        self.clear = false;
    }
    fn note(&self, key: &str) -> Option<&Note> {
        self.links.note.as_ref().filter(|n| n.0 == key).map(|n| &n.1)
    }
    fn busy(&self) -> bool {
        matches!(self.links.note, Some((_, Note::Busy(_))))
    }
    /// The network whose password is being typed.
    fn wants(&self) -> Option<&Net> {
        let n = self
            .links
            .nets
            .iter()
            .find(|n| self.kind == Kind::Wifi && Some(n.key()) == self.picked)?;
        (!n.here
            && matches!(n.lock, Lock::Wpa | Lock::Wpa2 | Lock::Wpa3)
            && !matches!(self.note(&n.key()), Some(Note::Busy(_))))
        .then_some(n)
    }
    fn code(&self) -> bool {
        self.kind == Kind::Bluetooth && matches!(self.links.note, Some((_, Note::Code)))
    }
    #[cfg(feature = "offscreen")]
    pub fn one_with_password() -> Self {
        let mut l = Self::new(Kind::Wifi);
        l.links.nets = vec![crate::links::test_net("New", Lock::Wpa2, false, false)];
        l.pick(Some(l.links.nets[0].key()));
        l
    }
    #[cfg(feature = "offscreen")]
    pub fn typed(&self) -> &str {
        &self.typed
    }
    /// Whether there is something to type into.
    pub fn typing(&self) -> bool {
        self.wants().is_some() || self.code()
    }

    fn lines(&self, on: Option<bool>) -> Vec<Line> {
        let mut v = vec![];
        let word = if self.kind == Kind::Wifi { "Wi-Fi" } else { "Bluetooth" };
        match on {
            None => return vec![Line::Text(format!("This PC has no {word}."))],
            Some(false) => return vec![Line::Text(format!("{word} is off."))],
            _ => {}
        }
        if self.kind == Kind::Wifi {
            let mut last = None;
            for (i, n) in self.links.nets.iter().enumerate() {
                let known = n.here || n.saved.is_some();
                if last != Some(known) {
                    v.push(Line::Section(if known { "Known Networks" } else { "Other Networks" }));
                    last = Some(known);
                }
                v.push(Line::Net(i));
                if self.picked.as_ref() != Some(&n.key()) {
                    continue;
                }
                if n.here {
                    v.push(Line::Buttons(["", "Disconnect"]));
                } else if self.wants().is_some() {
                    v.extend([Line::Field, Line::Buttons(["Cancel", "Join"])]);
                }
            }
        } else {
            let mut last = None;
            for (i, d) in self.links.devices.iter().enumerate() {
                if last != Some(d.paired) {
                    v.push(Line::Section(if d.paired { "My Devices" } else { "Nearby Devices" }));
                    last = Some(d.paired);
                }
                v.push(Line::Device(i));
                if self.picked.as_ref() != Some(&d.id) {
                    continue;
                }
                match self.note(&d.id) {
                    Some(Note::Same(c)) => v.extend([
                        Line::Text(format!("Does it show {c}, too?")),
                        Line::Buttons(["No", "Yes"]),
                    ]),
                    Some(Note::Type(c)) => v.push(Line::Text(format!("Type {c} on it, then Enter."))),
                    Some(Note::Code) => v.extend([Line::Field, Line::Buttons(["Cancel", "Pair"])]),
                    Some(_) => {}
                    None if d.connected && d.audio => v.push(Line::Buttons(["", "Disconnect"])),
                    None if d.connected => v.push(Line::Text("Turn it off to disconnect it.".into())),
                    None => v.push(Line::Text("It connects when you turn it on.".into())),
                }
            }
            if !self.links.devices.iter().any(|d| !d.paired) && self.links.looked {
                v.extend([
                    Line::Section("Nearby Devices"),
                    Line::Text("Turn on pairing on your device.".into()),
                ]);
            }
        }
        if v.is_empty() {
            v.push(Line::Text("Looking around".into()));
        }
        v
    }
    /// How high the card would like to be.
    pub fn high(&self, on: Option<bool>) -> f32 {
        HEAD + self.lines(on).iter().map(Line::high).sum::<f32>() + 6.0 + FOOT
    }

    fn switch(card: Rect) -> Rect {
        Rect::from_min_size(pos2(card.right() - 16.0 - 40.0, card.top() + 15.0), vec2(40.0, 24.0))
    }
    fn view(card: Rect) -> Rect {
        Rect::from_min_max(
            pos2(card.left(), card.top() + HEAD),
            pos2(card.right(), card.bottom() - FOOT),
        )
    }
    fn buttons(r: Rect) -> [Rect; 2] {
        let (w, y) = (92.0, r.top() + 5.0);
        [1.0, 0.0].map(|k| Rect::from_min_size(pos2(r.right() - 16.0 - w - k * (w + 8.0), y), vec2(w, 28.0)))
    }
    fn field(r: Rect) -> Rect {
        Rect::from_min_max(r.min + vec2(16.0, 4.0), r.max - vec2(16.0, 4.0))
    }
    fn eye(r: Rect) -> Rect {
        let f = Self::field(r);
        f.with_min_x(f.right() - 32.0)
    }
    /// Every line and where it is.
    fn places(&self, card: Rect, on: Option<bool>) -> Vec<(Line, Rect)> {
        let v = Self::view(card);
        let mut y = v.top() - self.scroll;
        self.lines(on)
            .into_iter()
            .map(|l| {
                let r = Rect::from_min_size(pos2(v.left(), y), vec2(v.width(), l.high()));
                y += l.high();
                (l, r)
            })
            .collect()
    }
    /// What a line is called while others come and go around it.
    fn name(&self, l: &Line) -> String {
        match l {
            Line::Net(i) => format!("n{}", self.links.nets[*i].key()),
            Line::Device(i) => format!("d{}", self.links.devices[*i].id),
            l => format!("{l:?}"),
        }
    }
    /// Lets lines slide to their places and new ones fade in; true while something moves.
    pub fn flow(&mut self, on: Option<bool>, dt: f32, still: bool) -> bool {
        // What is there from the start comes in with the panel itself.
        let still = still || self.rows.is_empty();
        let (mut y, mut moving, mut rows) = (0.0, false, HashMap::new());
        for l in self.lines(on) {
            let n = self.name(&l);
            let old = self.rows.get(&n).copied();
            let (at, seen) = if still {
                (y, 1.0)
            } else {
                let (at, seen) = old.unwrap_or((y, 0.0));
                (ease(at, y, dt), (seen + dt.max(0.0) / 0.18).min(1.0))
            };
            moving |= old != Some((at, seen)) || (at, seen) != (y, 1.0);
            rows.insert(n, (at, seen));
            y += l.high();
        }
        moving |= rows.len() != self.rows.len();
        self.rows = rows;
        moving
    }
    fn hit(&self, card: Rect, on: Option<bool>, p: Pos2) -> Option<Spot> {
        if on.is_some() && Self::switch(card).expand(4.0).contains(p) {
            return Some(Spot::Switch);
        }
        if foot(card).contains(p) {
            return Some(Spot::Settings);
        }
        if !Self::view(card).contains(p) {
            return None;
        }
        let (l, r) = self.places(card, on).into_iter().find(|l| l.1.contains(p))?;
        match l {
            Line::Net(i) | Line::Device(i) => Some(Spot::Row(i)),
            Line::Field if Self::eye(r).contains(p) => Some(Spot::Eye),
            Line::Buttons(b) => Self::buttons(r)
                .into_iter()
                .zip(b)
                .find(|x| !x.1.is_empty() && x.0.contains(p))
                .map(|x| Spot::Button(x.1)),
            _ => None,
        }
    }
    /// The pointer moved; true when something looks different now.
    pub fn hover(&mut self, card: Rect, on: Option<bool>, p: Pos2) -> bool {
        let most = (self.high(on) - card.height()).max(0.0);
        let old = (self.over.take(), self.scroll);
        self.scroll = self.scroll.clamp(0.0, most);
        self.over = self.hit(card, on, p);
        old != (self.over.clone(), self.scroll)
    }
    pub fn wheel(&mut self, lines: f32) {
        self.scroll -= lines * 48.0;
    }

    pub fn click(&mut self, card: Rect, on: Option<bool>, p: Pos2) -> Option<Do> {
        match self.hit(card, on, p)? {
            Spot::Switch => {
                self.pick(None);
                Some(Do::Switch(self.kind, !on?))
            }
            Spot::Settings => Some(Do::Settings(self.kind)),
            Spot::Eye => {
                self.clear = !self.clear;
                None
            }
            Spot::Button(b) => self.button(b),
            Spot::Row(_)
                if self.busy() || matches!(self.links.note, Some((_, Note::Same(_) | Note::Code | Note::Type(_)))) =>
            {
                None
            }
            Spot::Row(i) if self.kind == Kind::Wifi => {
                let n = self.links.nets.get(i)?.clone();
                let key = n.key();
                if self.picked.as_ref() == Some(&key) {
                    self.pick(None);
                    return None;
                }
                self.pick(None);
                // Known and open ones need nothing more; the rest is asked for first.
                if !n.here
                    && (n.saved.is_some() && !matches!(self.note(&key), Some(Note::Failed(_))) || n.lock == Lock::Open)
                {
                    return Some(Do::Ask(Ask::Join(n, None)));
                }
                if !n.here && n.lock == Lock::Other {
                    return Some(Do::Settings(Kind::Wifi));
                }
                self.pick(Some(key));
                None
            }
            Spot::Row(i) => {
                let d = self.links.devices.get(i)?.clone();
                if self.picked.as_ref() == Some(&d.id) {
                    self.pick(None);
                    return None;
                }
                self.pick(None);
                if !d.paired {
                    return Some(Do::Ask(Ask::Pair(d.id)));
                }
                if d.audio && !d.connected {
                    return Some(Do::Ask(Ask::Connect(d.id, true)));
                }
                // An old failure would hide the hint.
                if matches!(self.note(&d.id), Some(Note::Failed(_))) {
                    self.links.note = None;
                }
                self.pick(Some(d.id));
                None
            }
        }
    }
    fn button(&mut self, b: &str) -> Option<Do> {
        let code = std::mem::take(&mut self.typed);
        match b {
            "Join" => {
                let n = self.wants()?.clone();
                if !fits(&code) {
                    self.typed = code;
                    return None;
                }
                self.pick(None);
                Some(Do::Ask(Ask::Join(n, Some(code))))
            }
            "Pair" if code.is_empty() => None,
            "Yes" | "Pair" => {
                self.pick(None);
                Some(Do::Ask(Ask::Answer(true, code)))
            }
            "No" => {
                self.pick(None);
                Some(Do::Ask(Ask::Answer(false, String::new())))
            }
            "Cancel" => {
                let ask = self.code();
                self.pick(None);
                ask.then(|| Do::Ask(Ask::Answer(false, String::new())))
            }
            "Disconnect" => {
                let id = self.picked.clone()?;
                self.pick(None);
                Some(Do::Ask(if self.kind == Kind::Wifi {
                    Ask::Leave
                } else {
                    Ask::Connect(id, false)
                }))
            }
            _ => None,
        }
    }
    pub fn insert(&mut self, s: &str) {
        for c in s.chars().filter(|c| !c.is_control()) {
            if self.typed.chars().count() < 64 {
                self.typed.push(c);
            }
        }
    }
    pub fn back(&mut self) {
        self.typed.pop();
    }
    pub fn enter(&mut self) -> Option<Do> {
        let b = if self.code() { "Pair" } else { "Join" };
        self.button(b)
    }

    pub fn draw(&self, p: &Painter, card: Rect, on: Option<bool>, (ink, accent): (Color32, Color32), fade: f32) {
        let (faint, white) = (ink.gamma_multiply(0.62), Color32::WHITE.gamma_multiply(fade));
        let (title, below) = if self.kind == Kind::Wifi {
            ("Wi-Fi", "Wi-Fi Settings")
        } else {
            ("Bluetooth", "Bluetooth Settings")
        };
        frame(p, card, title, below, self.over == Some(Spot::Settings), ink);
        if let Some(on) = on {
            let r = Self::switch(card);
            p.rect_filled(
                r,
                12.0,
                if on {
                    accent.gamma_multiply(fade)
                } else {
                    ink.gamma_multiply(0.22)
                },
            );
            p.circle_filled(
                pos2(if on { r.right() - 12.0 } else { r.left() + 12.0 }, r.center().y),
                9.5,
                white,
            );
        }
        let view = Self::view(card);
        let p = &p.with_clip_rect(view);
        for (l, r) in self.places(card, on) {
            // On its way there, and fading in if it is new.
            let (at, seen) = self
                .rows
                .get(&self.name(&l))
                .copied()
                .unwrap_or((r.top() - view.top() + self.scroll, 1.0));
            let r = r.translate(vec2(0.0, at - (r.top() - view.top() + self.scroll)));
            if !r.intersects(view) {
                continue;
            }
            let (ink, faint, white, fade) = (
                ink.gamma_multiply(seen),
                faint.gamma_multiply(seen),
                white.gamma_multiply(seen),
                fade * seen,
            );
            let y = r.center().y;
            match l {
                Line::Section(s) => {
                    p.text(
                        pos2(r.left() + 16.0, r.bottom() - 5.0),
                        Align2::LEFT_BOTTOM,
                        s,
                        gpu::bold(11.0),
                        faint,
                    );
                }
                Line::Text(s) => line(
                    p,
                    pos2(r.left() + 18.0, y),
                    &s,
                    gpu::font(12.0),
                    faint,
                    r.width() - 36.0,
                ),
                Line::Net(i) | Line::Device(i) => {
                    if self.over == Some(Spot::Row(i)) {
                        p.rect_filled(
                            r.shrink2(vec2(8.0, 1.0)),
                            9.0,
                            ink.gamma_multiply(crate::skin::marks().pointed),
                        );
                    }
                    let (key, name, live, state) = if self.kind == Kind::Wifi {
                        let n = &self.links.nets[i];
                        (n.key(), &n.name, n.here, "")
                    } else {
                        let d = &self.links.devices[i];
                        (
                            d.id.clone(),
                            &d.name,
                            d.connected,
                            if d.paired { "Not connected" } else { "" },
                        )
                    };
                    let below = match self.note(&key) {
                        Some(Note::Busy(s) | Note::Failed(s)) => *s,
                        _ if live => "Connected",
                        _ => state,
                    };
                    let c = pos2(r.left() + 32.0, y);
                    p.circle_filled(c, 14.0, if live { white } else { ink.gamma_multiply(0.14) });
                    let tint = if live { accent.gamma_multiply(fade) } else { ink };
                    let mut right = r.right() - 18.0;
                    if self.kind == Kind::Wifi {
                        let n = &self.links.nets[i];
                        if n.bars() < 2 {
                            glyph::icon(p, c, glyph::WIFI, 13.5, tint.gamma_multiply(0.35));
                        }
                        glyph::icon(
                            p,
                            c,
                            [glyph::WIFI_LOW, glyph::WIFI_MID, glyph::WIFI][n.bars() as usize],
                            13.5,
                            tint,
                        );
                        if n.lock != Lock::Open {
                            p.text(
                                pos2(right - 5.0, y),
                                Align2::CENTER_CENTER,
                                "\u{E72E}",
                                gpu::icons(11.0),
                                faint,
                            );
                            right -= 18.0;
                        }
                    } else {
                        p.text(
                            c,
                            Align2::CENTER_CENTER,
                            self.links.devices[i].symbol,
                            gpu::icons(14.0),
                            tint,
                        );
                    }
                    let (x, up) = (c.x + 24.0, if below.is_empty() { 0.0 } else { 7.5 });
                    line(p, pos2(x, y - up), name, gpu::font(12.5), ink, right - x);
                    if !below.is_empty() {
                        line(p, pos2(x, y + 7.5), below, gpu::font(11.0), faint, right - x);
                    }
                }
                Line::Field => {
                    let f = Self::field(r);
                    p.rect_filled(f, 8.0, ink.gamma_multiply(0.12));
                    p.rect_stroke(f, 8.0, (1.5, accent.gamma_multiply(fade)), egui::StrokeKind::Inside);
                    let code = self.code();
                    let empty = self.typed.is_empty();
                    let s = if empty {
                        if code {
                            "Code shown on the device".into()
                        } else {
                            "Password".into()
                        }
                    } else if self.clear || code {
                        self.typed.clone()
                    } else {
                        "\u{2022}".repeat(self.typed.chars().count())
                    };
                    let g = p.layout_no_wrap(s, gpu::font(13.0), if empty { faint } else { ink });
                    // The end is what is being typed, so that stays in view.
                    let room = Rect::from_min_max(f.min + vec2(10.0, 0.0), pos2(Self::eye(r).left(), f.bottom()));
                    let x = if empty {
                        room.left()
                    } else {
                        room.left().min(room.right() - g.size().x - 4.0)
                    };
                    let end = if empty { x } else { x + g.size().x + 1.0 };
                    p.with_clip_rect(room.intersect(view))
                        .galley(pos2(x, y - g.size().y / 2.0), g, ink);
                    p.line_segment([pos2(end, y - 8.0), pos2(end, y + 8.0)], (1.2, ink));
                    if !code {
                        p.text(
                            Self::eye(r).center(),
                            Align2::CENTER_CENTER,
                            if self.clear { "\u{ED1A}" } else { "\u{E7B3}" },
                            gpu::icons(13.0),
                            if self.over == Some(Spot::Eye) { ink } else { faint },
                        );
                    }
                }
                Line::Buttons(names) => {
                    for (b, n) in Self::buttons(r).into_iter().zip(names).filter(|b| !b.1.is_empty()) {
                        let ready = match n {
                            "Join" => fits(&self.typed),
                            "Pair" => !self.typed.is_empty(),
                            _ => true,
                        };
                        let main = matches!(n, "Join" | "Pair" | "Yes") && ready;
                        p.rect_filled(
                            b,
                            14.0,
                            if main {
                                accent.gamma_multiply(fade)
                            } else {
                                ink.gamma_multiply(if ready && self.over == Some(Spot::Button(n)) {
                                    0.14 + crate::skin::marks().pointed
                                } else {
                                    0.14
                                })
                            },
                        );
                        p.text(
                            b.center(),
                            Align2::CENTER_CENTER,
                            n,
                            gpu::bold(12.0),
                            if main {
                                white
                            } else if ready {
                                ink
                            } else {
                                faint
                            },
                        );
                    }
                }
            }
        }
    }
}

/// One line, left at `at.x` and centred on `at.y`, cut off with dots when it is too long.
fn line(p: &Painter, at: Pos2, s: &str, font: FontId, c: Color32, width: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(s.into(), font, c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let g = p.layout_job(job);
    p.galley(at - vec2(0.0, g.size().y / 2.0), g, c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::{Device, test_net};
    const CARD: Rect = Rect {
        min: pos2(0.0, 0.0),
        max: pos2(284.0, 430.0),
    };
    fn at(l: &List, what: &Line) -> Pos2 {
        l.places(CARD, Some(true))
            .into_iter()
            .find(|x| x.0 == *what)
            .unwrap()
            .1
            .center()
    }
    fn wifi() -> List {
        let mut l = List::new(Kind::Wifi);
        l.links.nets = vec![
            test_net("Here", Lock::Wpa3, true, true),
            test_net("Saved", Lock::Wpa2, true, false),
            test_net("Open", Lock::Open, false, false),
            test_net("New", Lock::Wpa2, false, false),
            test_net("Work", Lock::Other, false, false),
        ];
        l
    }
    #[test]
    fn a_click_on_a_network_does_the_right_thing() {
        let mut l = wifi();
        // The one in use is never left with a single click.
        assert!(l.click(CARD, Some(true), at(&l, &Line::Net(0))).is_none());
        let r = l
            .places(CARD, Some(true))
            .into_iter()
            .find(|x| x.0 == Line::Buttons(["", "Disconnect"]))
            .unwrap()
            .1;
        assert!(matches!(
            l.click(CARD, Some(true), List::buttons(r)[1].center()),
            Some(Do::Ask(Ask::Leave))
        ));
        for i in [1, 2] {
            assert!(
                matches!(l.click(CARD, Some(true), at(&l, &Line::Net(i))), Some(Do::Ask(Ask::Join(n, None))) if n.key() == l.links.nets[i].key())
            );
        }
        assert!(matches!(
            l.click(CARD, Some(true), at(&l, &Line::Net(4))),
            Some(Do::Settings(Kind::Wifi))
        ));
        assert!(!l.typing() && l.click(CARD, Some(true), at(&l, &Line::Net(3))).is_none() && l.typing());
        l.insert("short");
        assert!(l.enter().is_none() && l.typed == "short");
        l.insert(" but\nlonger");
        assert!(matches!(l.enter(), Some(Do::Ask(Ask::Join(n, Some(p)))) if n.name == "New" && p == "short butlonger"));
        assert!(!l.typing() && l.typed.is_empty());
    }
    #[test]
    fn a_wrong_password_can_be_typed_again_and_is_not_kept() {
        let mut l = wifi();
        l.insert("secret");
        let mut n = l.links.clone();
        n.note = Some((n.nets[1].key(), Note::Failed("no")));
        l.update(n);
        // Also for a saved network, whose password may have changed.
        assert!(l.typing() && l.typed.is_empty());
        let mut n = l.links.clone();
        n.note = None;
        l.update(n);
        assert!(!l.typing());
        // Choosing another network forgets it, too.
        l.click(CARD, Some(true), at(&l, &Line::Net(3)));
        l.insert("secret");
        l.click(CARD, Some(true), at(&l, &Line::Net(0)));
        assert!(l.typed.is_empty());
    }
    #[test]
    fn pairing_waits_for_an_answer() {
        let mut l = List::new(Kind::Bluetooth);
        let d = |id: &str, paired, connected, audio| Device {
            id: id.into(),
            name: id.into(),
            paired,
            connected,
            audio,
            symbol: "",
        };
        l.links.devices = vec![
            d("on", true, true, true),
            d("off", true, false, true),
            d("mouse", true, false, false),
            d("new", false, false, false),
        ];
        assert!(
            matches!(l.click(CARD, Some(true), at(&l, &Line::Device(1))), Some(Do::Ask(Ask::Connect(i, true))) if i == "off")
        );
        assert!(l.click(CARD, Some(true), at(&l, &Line::Device(0))).is_none());
        assert!(matches!(l.button("Disconnect"), Some(Do::Ask(Ask::Connect(i, false))) if i == "on"));
        assert!(
            matches!(l.click(CARD, Some(true), at(&l, &Line::Device(3))), Some(Do::Ask(Ask::Pair(i))) if i == "new")
        );
        let mut n = l.links.clone();
        n.note = Some(("new".into(), Note::Same("123456".into())));
        l.update(n);
        assert!(l.lines(Some(true)).contains(&Line::Buttons(["No", "Yes"])) && !l.typing());
        // Nothing else can be started meanwhile.
        assert!(l.click(CARD, Some(true), at(&l, &Line::Device(1))).is_none());
        assert!(matches!(l.button("No"), Some(Do::Ask(Ask::Answer(false, _)))));
    }
    #[test]
    fn a_new_network_fades_in_while_the_others_make_room() {
        let mut l = wifi();
        let on = Some(true);
        l.flow(on, 0.016, false);
        let work = l.rows[&l.name(&Line::Net(4))];
        assert!(
            work.1 == 1.0 && !l.flow(on, 0.016, false),
            "all there at the start, and at rest"
        );
        l.links.nets.insert(4, test_net("Late", Lock::Open, false, false));
        assert!(l.flow(on, 0.016, false));
        let (late, moved) = (l.rows[&l.name(&Line::Net(4))], l.rows[&l.name(&Line::Net(5))]);
        assert!(late.0 == work.0 && late.1 < 0.2, "new: in its place, hardly visible");
        assert!(
            moved.1 == 1.0 && moved.0 > work.0 && moved.0 < work.0 + ROW,
            "old: visible, on its way"
        );
        for _ in 0..90 {
            l.flow(on, 0.016, false);
        }
        assert_eq!(
            (l.rows[&l.name(&Line::Net(4))], l.rows[&l.name(&Line::Net(5))]),
            ((work.0, 1.0), (work.0 + ROW, 1.0))
        );
        assert!(!l.flow(on, 0.016, false));
        // Without motion it is simply there.
        l.links.nets.remove(4);
        l.flow(on, 0.016, true);
        assert_eq!(l.rows[&l.name(&Line::Net(4))], work);
    }
    #[test]
    fn nothing_shows_while_it_is_off() {
        let l = wifi();
        assert_eq!(l.lines(Some(false)), [Line::Text("Wi-Fi is off.".into())]);
        assert!(l.high(Some(false)) < l.high(Some(true)));
        assert!(l.hit(CARD, None, List::switch(CARD).center()).is_none());
    }
}
