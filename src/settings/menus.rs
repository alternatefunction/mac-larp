// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The page where people make their own menus: all of them as a tree on the left, and what is chosen in it on the right.
use super::*;
use crate::own::{self, Deed, Doing, Kind, OwnCfg, Row, Set};
use crate::win::Ask;
use crate::worker::Event;
use egui::{Rect, Response};
use std::time::{Duration, Instant};

const LINE: f32 = 32.0;
const STEP: f32 = 18.0;
/// Further in than this the tree doesn't move to the right any more, or there would be no room for names.
const DEEPEST: usize = 8;
const TREE: f32 = 312.0;
const LEAST: f32 = 400.0;

/// What the page remembers while the window is open.
#[derive(Default)]
pub struct State {
    /// The row that is chosen.
    pick: Option<usize>,
    /// The row on its way with the pointer.
    held: Option<usize>,
    /// How it was before each change, the newest last.
    undo: Vec<OwnCfg>,
    /// Something was typed just now: a whole word is one change.
    typed: bool,
    /// What is typed to find an app.
    find: String,
    /// Waits for a shortcut since then.
    record: Option<Instant>,
    /// The keyboard is ours for that, until `heeds` gives it back.
    listens: bool,
    /// Menus out of a file, which are only looked at so far; or what was wrong with it.
    import: Option<Result<Set, String>>,
    told: String,
    /// Puts the cursor in the name of a new entry.
    name: bool,
    /// When the last letter was typed.
    word: Option<Instant>,
    /// Undo was pressed.
    back: bool,
    /// This row is to go.
    gone: Option<usize>,
}

/// What is chosen for an entry, without what belongs to it.
#[derive(Clone, Copy, PartialEq)]
enum What {
    App,
    Open,
    Site,
    Keys,
    Do,
}
const WHATS: [(What, &str); 5] = [
    (What::App, "Open an app"),
    (What::Open, "Open a file or folder"),
    (What::Site, "Open a website"),
    (What::Keys, "Press a shortcut"),
    (What::Do, "Do something"),
];
fn what(d: &Deed) -> What {
    match d {
        Deed::App(_) => What::App,
        Deed::Open(_) => What::Open,
        Deed::Site(_) => What::Site,
        Deed::Keys(_) => What::Keys,
        Deed::Do(_) => What::Do,
    }
}
fn blank(w: What) -> Deed {
    match w {
        What::App => Deed::App(Pin {
            id: String::new(),
            name: String::new(),
        }),
        What::Open => Deed::Open(String::new()),
        What::Site => Deed::Site(String::new()),
        What::Keys => Deed::Keys(vec![]),
        What::Do => Deed::Do(Doing::Search),
    }
}
fn glyph(k: &Kind) -> &'static str {
    match k {
        Kind::Menu => "\u{E8FD}",
        Kind::Line => "\u{E738}",
        Kind::Item(d) => match what(d) {
            What::App => "\u{E71D}",
            What::Open => "\u{E8B7}",
            What::Site => "\u{E774}",
            What::Keys => "\u{E765}",
            What::Do => "\u{E768}",
        },
    }
}
/// The same but for what is folded, which nobody wants back.
fn same(a: &OwnCfg, b: &OwnCfg) -> bool {
    let flat = |c: &OwnCfg| {
        let mut c = c.clone();
        c.sets
            .iter_mut()
            .flat_map(|s| &mut s.rows)
            .for_each(|r| r.folded = false);
        c
    };
    a == b || flat(a) == flat(b)
}
/// The rows that can be seen: not those in a menu that is folded.
fn seen(rows: &[Row]) -> Vec<usize> {
    let (mut v, mut i) = (vec![], 0);
    while i < rows.len() {
        v.push(i);
        i = if rows[i].folded { own::end(rows, i) } else { i + 1 };
    }
    v
}
/// Where a row may go that is dropped before the `gap`th of those seen, and as far in as `want`: the row it then comes
/// before, and its level.
fn drop_at(rows: &[Row], seen: &[usize], held: usize, gap: usize, want: usize) -> Option<(usize, usize)> {
    let stop = own::end(rows, held);
    let mine = |i: &usize| (held..stop).contains(i);
    let above = seen[..gap].iter().rev().find(|i| !mine(i)).copied();
    let below = seen[gap..].iter().find(|i| !mine(i)).copied();
    // What is below has to stay in the menu it is in.
    let least = below
        .map_or(0, |i| rows[i].level)
        .max(usize::from(!rows[held].is_menu()));
    let most = above.map_or(0, |i| rows[i].level + usize::from(rows[i].is_menu()));
    let to = below.unwrap_or(rows.len());
    // Below the last one of a menu that is folded, or of the whole list, `to` skips what can't be seen.
    (least <= most).then(|| (to, want.clamp(least, most)))
}
/// Where a new row goes: into the menu that is chosen, or after the row that is.
fn place(rows: &[Row], pick: Option<usize>) -> Option<(usize, usize)> {
    let i = pick.or_else(|| (0..rows.len()).rev().find(|&i| rows[i].level == 0))?;
    let r = &rows[i];
    Some((own::end(rows, i), r.level + usize::from(r.is_menu())))
}

/// A box to type in, with a name for those who can't see it. True once something was typed.
fn field(ui: &mut Ui, text: &mut String, hint: &str, wide: f32) -> Response {
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .char_limit(2000)
            .desired_width(wide)
            .margin(Margin::symmetric(10, 7)),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, hint));
    r
}
fn small_text(ui: &mut Ui, look: &Theming, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(look.faint()));
}

impl Settings {
    /// Full test only: chooses a row.
    #[cfg(feature = "offscreen")]
    pub fn choose(&mut self, row: Option<usize>) {
        self.menus.pick = row;
    }
    /// A file was chosen.
    pub fn picked(&mut self, sh: &mut Shared, ask: Ask, path: String) {
        self.again();
        match ask {
            Ask::File | Ask::Folder => {
                let before = sh.cfg.own.clone();
                let Some(r) = self
                    .menus
                    .pick
                    .and_then(|i| sh.cfg.own.sets.get_mut(sh.cfg.own.on)?.rows.get_mut(i))
                else {
                    return;
                };
                if !matches!(r.kind, Kind::Item(Deed::Open(_))) {
                    return;
                }
                if r.name.trim().is_empty() {
                    let p = std::path::Path::new(&path);
                    let name = p.file_stem().filter(|_| ask == Ask::File).or(p.file_name());
                    r.name = name.map_or(path.clone(), |n| n.to_string_lossy().into_owned());
                }
                r.kind = Kind::Item(Deed::Open(path));
                self.menus.keep(before, false);
            }
            Ask::Shots => sh.cfg.shots.folder = Some(path),
            Ask::Import => {
                let small = std::fs::metadata(&path).is_ok_and(|m| m.len() < 4_000_000);
                let text = std::fs::read_to_string(&path).ok().filter(|_| small);
                self.menus.import = Some(
                    text.ok_or("That file can't be read.".to_string())
                        .and_then(|t| Set::read(&t)),
                );
            }
            Ask::Export(name) => {
                // Of two with the same name it is the one in use.
                let own = &sh.cfg.own;
                let set = own.set().into_iter().chain(&own.sets).find(|s| s.name == name);
                let ok = set
                    .and_then(|s| serde_json::to_string_pretty(s).ok())
                    .is_some_and(|s| std::fs::write(&path, s).is_ok());
                self.menus.told = if ok {
                    format!("Saved as {path}")
                } else {
                    format!("{path} can't be written.")
                };
            }
        }
    }
    /// A shortcut was pressed while this waited for one.
    pub fn recorded(&mut self, sh: &mut Shared, keys: Option<Vec<u16>>) {
        self.again();
        if self.menus.record.take().is_none() {
            return;
        }
        let before = sh.cfg.own.clone();
        if let Some(keys) = keys
            && let Some(i) = self.menus.pick
            && let Some(r) = sh.cfg.own.sets.get_mut(sh.cfg.own.on).and_then(|s| s.rows.get_mut(i))
            && matches!(r.kind, Kind::Item(Deed::Keys(_)))
        {
            r.kind = Kind::Item(Deed::Keys(keys));
            self.menus.keep(before, false);
        }
    }

    pub(super) fn own_menus(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming) {
        let before = sh.cfg.own.clone();
        let owner = crate::handle(&self.window);
        let focused = ui.input(|i| i.focused);
        let st = &mut self.menus;
        // It gives up by itself, too, and never goes on behind another window.
        if st
            .record
            .is_some_and(|t| t.elapsed() > crate::keys::RECORDS || !focused)
        {
            st.record = None;
        }
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        let undo = !typing && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z));
        card(ui, look, "", |ui| {
            toggle(
                ui,
                look,
                "Show my menus",
                "Beside the name of the app in front, the same for every app",
                &mut sh.cfg.own.shown,
            );
            row(
                ui,
                look,
                "Monitor for my menus",
                "Whenever it has no menu bar, they are on the main monitor",
                |ui| {
                    let others = if sh.cfg.monitors.bar {
                        crate::screens::wanted(&sh.cfg, &sh.snap.displays)
                    } else {
                        vec![]
                    };
                    // Two of the same kind are told apart by a number.
                    let names: Vec<String> = others
                        .iter()
                        .enumerate()
                        .map(|(i, d)| match others[..i].iter().filter(|o| o.name == d.name).count() {
                            0 => d.name.clone(),
                            n => format!("{} ({})", d.name, n + 1),
                        })
                        .collect();
                    let was = crate::screens::for_menus(&sh.cfg, &sh.snap.displays)
                        .and_then(|d| others.iter().position(|o| o.id == d.id));
                    let mut options = vec![(None, "Main monitor")];
                    options.extend(names.iter().enumerate().map(|(i, n)| (Some(i), n.as_str())));
                    let mut at = was;
                    combo(ui, look, &mut at, &options);
                    if at != was {
                        sh.cfg.own.monitor = at.map(|i| others[i].id.clone());
                    }
                },
            );
            let own = &mut sh.cfg.own;
            let note = if own.sets.is_empty() {
                "A preset is a whole set of menus. Make your first one, or import one from somebody else."
            } else {
                "A whole set of menus. The one chosen here is in the menu bar."
            };
            row(ui, look, "Preset", note, |ui| {
                if button(ui, "Import") {
                    sh.worker.ask(owner, Ask::Import);
                }
                if button(ui, "New") {
                    own.sets.push(Set {
                        name: own.fresh("My menus"),
                        rows: vec![Row::new(0, "Menu", Kind::Menu)],
                    });
                    own.on = own.sets.len() - 1;
                    st.pick = Some(0);
                }
                if own.sets.len() > 1 {
                    let names: Vec<_> = own.sets.iter().enumerate().map(|(i, s)| (i, s.name.as_str())).collect();
                    let mut on = own.on;
                    combo(ui, look, &mut on, &names);
                    if on != own.on {
                        (own.on, st.pick) = (on, None);
                    }
                }
            });
            let on = own.on;
            if on < own.sets.len() {
                row(ui, look, "Preset name", "", |ui| {
                    if small(ui, "\u{E74D}", "Delete this preset", true) {
                        own.sets.remove(on);
                        (own.on, st.pick) = (on.min(own.sets.len().saturating_sub(1)), None);
                        return;
                    }
                    if small(ui, "\u{EDE1}", "Export to a file", true) {
                        sh.worker.ask(owner, Ask::Export(own.sets[on].name.clone()));
                    }
                    if small(ui, "\u{E8C8}", "Copy this preset", true) {
                        let mut s = own.sets[on].clone();
                        s.name = own.fresh(&format!("{} copy", s.name));
                        own.sets.push(s);
                        (own.on, st.pick) = (own.sets.len() - 1, None);
                        return;
                    }
                    if field(ui, &mut own.sets[on].name, "Name of this preset", 190.0).changed() {
                        st.typed = true;
                    }
                });
            }
        });
        if !st.told.is_empty() {
            caption(ui, look, &st.told);
        }
        if let Some(i) = &st.import {
            match offer(ui, look, i) {
                Some(true) => {
                    if let Some(Ok(mut s)) = st.import.take() {
                        let own = &mut sh.cfg.own;
                        s.name = own.fresh(if s.name.trim().is_empty() {
                            "Imported"
                        } else {
                            s.name.trim()
                        });
                        own.sets.push(s);
                        (own.on, st.pick) = (own.sets.len() - 1, None);
                    }
                }
                Some(false) => st.import = None,
                None => {}
            }
        }
        if sh.cfg.own.set().is_some() {
            self.editor(ui, sh, look, owner);
        }
        let st = &mut self.menus;
        if st.held.is_none() && (undo || st.wants_back()) {
            if let Some(old) = st.undo.pop() {
                sh.cfg.own = old;
                st.pick = None;
            }
        } else if !same(&before, &sh.cfg.own) {
            st.keep(before, st.typed);
        }
        st.typed = false;
        if st.heeds(sh.cfg.own.set().and_then(|s| s.rows.get(st.pick?))) {
            crate::keys::stop_recording();
        }
    }

    fn editor(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming, owner: isize) {
        let on = sh.cfg.own.on;
        let mut rows = std::mem::take(&mut sh.cfg.own.sets[on].rows);
        self.menus.pick = self.menus.pick.filter(|&i| i < rows.len());
        // What can be added, and what takes back the last change.
        ui.horizontal(|ui| {
            for (name, kind) in [
                ("Menu", Some(Kind::Menu)),
                ("Submenu", Some(Kind::Menu)),
                ("Item", Some(Kind::Item(blank(What::App)))),
                ("Line", Some(Kind::Line)),
                ("Undo", None),
            ] {
                let st = &mut self.menus;
                let top = name == "Menu";
                let to = if top {
                    // After the menu that is chosen, or the one that this is in.
                    let i = st.pick.and_then(|p| (0..=p).rev().find(|&i| rows[i].level == 0));
                    Some((i.map_or(rows.len(), |i| own::end(&rows, i)), 0))
                } else {
                    place(&rows, st.pick)
                };
                let on = if kind.is_some() {
                    to.is_some()
                } else {
                    !st.undo.is_empty()
                };
                let sign = if kind.is_some() { "\u{E710}" } else { "\u{E7A7}" };
                let words = RichText::new(name);
                let b = ui.add_enabled(
                    on,
                    egui::Button::new((RichText::new(sign).font(gpu::icons(11.0)), words)).min_size(vec2(0.0, 32.0)),
                );
                let says = if kind.is_some() {
                    format!("Add: {name}")
                } else {
                    "Undo".into()
                };
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, &says));
                if !b.clicked() {
                    continue;
                }
                let (Some(kind), Some((at, level))) = (kind, to) else {
                    st.back = true;
                    continue;
                };
                // It has to be seen.
                if let Some(p) = st.pick {
                    rows[p].folded = false;
                }
                let name = if kind == Kind::Menu { name } else { "" };
                st.name = kind != Kind::Line;
                rows.insert(at, Row::new(level, name, kind));
                st.pick = Some(at);
                st.find.clear();
            }
        });
        ui.add_space(10.0);
        let shown = seen(&rows);
        let tall = (shown.len() as f32 * LINE + 24.0).max(LEAST);
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
        let left = Rect::from_min_size(all.min, vec2(TREE, tall));
        let right = Rect::from_min_max(pos2(left.right() + 12.0, all.top()), all.max);
        for r in [left, Rect::from_min_size(right.min, vec2(right.width(), LEAST))] {
            ui.painter().rect(
                r,
                8.0,
                look.card(),
                Stroke::new(1.0, look.line()),
                egui::StrokeKind::Inside,
            );
        }
        self.tree(ui, look, left, &mut rows, &shown);
        let inner = right.shrink2(vec2(16.0, 14.0));
        let mut side = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt("entry"));
        side.set_width(inner.width());
        match self.menus.pick {
            Some(i) => self.entry(&mut side, sh, look, &mut rows, i, owner),
            None => {
                ui.painter().text(
                    pos2(right.center().x, right.top() + LEAST / 2.0),
                    Align2::CENTER_CENTER,
                    if rows.is_empty() {
                        "Add a menu to start"
                    } else {
                        "Choose something on the left to change it.\nDrag it to move it."
                    },
                    gpu::font(13.0),
                    look.faint(),
                );
            }
        }
        sh.cfg.own.sets[on].rows = rows;
    }

    fn tree(&mut self, ui: &mut Ui, look: &Theming, area: Rect, rows: &mut Vec<Row>, shown: &[usize]) {
        let st = &mut self.menus;
        let top = area.top() + 8.0;
        let indent = |level: usize| area.left() + 10.0 + level.min(DEEPEST) as f32 * STEP;
        let admin = win::is_admin();
        let mut fold = None;
        for (n, &i) in shown.iter().enumerate() {
            let r = Rect::from_min_size(
                pos2(area.left() + 6.0, top + n as f32 * LINE),
                vec2(area.width() - 12.0, LINE),
            );
            let row = &rows[i];
            let resp = ui.interact(r, ui.scope_id().with(("row", i)), Sense::click_and_drag());
            let on = st.pick == Some(i);
            let name = if row.kind == Kind::Line { "Line" } else { row.title() };
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
            let away = st.held.is_some_and(|h| (h..own::end(rows, h)).contains(&i));
            let ink = look.ink().gamma_multiply(if away { 0.35 } else { 1.0 });
            let p = ui.painter().with_clip_rect(area);
            if on || resp.hovered() {
                p.rect_filled(
                    r.shrink2(vec2(0.0, 1.0)),
                    4.0,
                    look.over(if on { 16 } else { 7 }, if on { 13 } else { 6 }),
                );
            }
            if on {
                let bar = Rect::from_center_size(pos2(r.left() + 1.5, r.center().y), vec2(3.0, 16.0));
                p.rect_filled(bar, 1.5, look.accent);
            }
            let (x, y) = (indent(row.level), r.center().y);
            if row.is_menu() && i + 1 < own::end(rows, i) {
                let a = Rect::from_center_size(pos2(x + 6.0, y), vec2(20.0, 24.0));
                let b = ui.interact(a, ui.scope_id().with(("fold", i)), Sense::click());
                let says = if row.folded { "Unfold" } else { "Fold" };
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{says} {name}")));
                p.text(
                    a.center(),
                    Align2::CENTER_CENTER,
                    if row.folded { "\u{E76C}" } else { "\u{E70D}" },
                    gpu::icons(9.0),
                    ink,
                );
                if b.clicked() {
                    fold = Some(i);
                }
            }
            if row.kind == Kind::Line {
                p.hline(x + 18.0..=r.right() - 12.0, y, Stroke::new(1.0, look.over(90, 80)));
            } else {
                p.text(
                    pos2(x + 25.0, y),
                    Align2::CENTER_CENTER,
                    glyph(&row.kind),
                    gpu::icons(13.0),
                    ink,
                );
                // It can't reach every app.
                let warns = !admin && matches!(row.kind, Kind::Item(Deed::Keys(_)));
                let room = r.right() - x - 48.0 - if warns { 22.0 } else { 0.0 };
                let font = if row.level == 0 {
                    gpu::bold(13.5)
                } else {
                    gpu::font(13.5)
                };
                let mut job = egui::text::LayoutJob::simple_singleline(name.into(), font, ink);
                job.wrap = egui::text::TextWrapping::truncate_at_width(room);
                let g = p.layout_job(job);
                p.galley(pos2(x + 40.0, y - g.size().y / 2.0), g, ink);
                if warns {
                    p.text(
                        pos2(r.right() - 14.0, y),
                        Align2::CENTER_CENTER,
                        "\u{E7BA}",
                        gpu::icons(12.0),
                        WARN,
                    );
                }
            }
            if resp.clicked() {
                (st.pick, st.record) = (Some(i), None);
                st.find.clear();
                resp.request_focus();
            }
            if resp.drag_started() {
                (st.held, st.pick, st.record) = (Some(i), Some(i), None);
            }
            // A line has nothing to change, so this is the only quick way to get rid of one.
            if resp.has_focus() && ui.input(|k| k.key_pressed(egui::Key::Delete)) {
                st.gone = Some(i);
            }
        }
        if let Some(i) = fold {
            rows[i].folded = !rows[i].folded;
            // What is chosen must not be out of sight.
            if st.pick.is_some_and(|p| (i + 1..own::end(rows, i)).contains(&p)) {
                st.pick = Some(i);
            }
            return;
        }
        if let Some(i) = st.gone.take() {
            remove(rows, i);
            st.pick = None;
            return;
        }
        let Some(held) = st.held.take().filter(|h| *h < rows.len()) else {
            return;
        };
        let (at, down, stop) = ui.input(|i| {
            (
                i.pointer.latest_pos().unwrap_or_default(),
                i.pointer.primary_down(),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if stop {
            return;
        }
        let gap = (((at.y - top) / LINE).round().max(0.0) as usize).min(shown.len());
        let want = ((at.x - area.left() - 30.0) / STEP).round().max(0.0) as usize;
        // A little outside of the tree still counts, far away doesn't.
        let to = area
            .expand(40.0)
            .contains(at)
            .then(|| drop_at(rows, shown, held, gap, want))
            .flatten();
        if down {
            let p = ui
                .ctx()
                .layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("held")));
            if let Some((_, level)) = to {
                let y = top + gap as f32 * LINE;
                p.circle_stroke(pos2(indent(level) + 18.0, y), 3.5, Stroke::new(2.0, look.accent));
                p.hline(
                    indent(level) + 22.0..=area.right() - 10.0,
                    y,
                    Stroke::new(2.0, look.accent),
                );
            }
            let name = if rows[held].kind == Kind::Line {
                "Line"
            } else {
                rows[held].title()
            };
            let g = p.layout_no_wrap(name.chars().take(40).collect(), gpu::font(13.0), look.ink());
            let tag = Rect::from_min_size(at + vec2(12.0, 6.0), g.size() + vec2(20.0, 12.0));
            p.rect(
                tag,
                6.0,
                look.base,
                Stroke::new(1.0, look.over(30, 40)),
                egui::StrokeKind::Inside,
            );
            p.galley(tag.min + vec2(10.0, 6.0), g, look.ink());
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();
            st.held = Some(held);
        } else if let Some((to, level)) = to {
            // Dropped onto a folded menu it would be gone.
            if let Some(a) = (0..to)
                .rev()
                .find(|&i| rows[i].level < level && !(held..own::end(rows, held)).contains(&i))
            {
                rows[a].folded = false;
            }
            st.pick = Some(own::shift(rows, held, to, level));
        }
    }

    /// What is chosen in the tree.
    fn entry(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming, rows: &mut Vec<Row>, i: usize, owner: isize) {
        let wide = ui.available_width();
        let level = rows[i].level;
        let title = match &rows[i].kind {
            Kind::Menu if level == 0 => "Menu",
            Kind::Menu => "Submenu",
            Kind::Line => "Line",
            Kind::Item(_) => "Item",
        };
        ui.label(RichText::new(title).font(gpu::bold(15.0)).color(look.ink()));
        ui.add_space(12.0);
        if rows[i].kind != Kind::Line {
            small_text(ui, look, "Name");
            ui.add_space(4.0);
            let r = field(ui, &mut rows[i].name, "Name", wide - 20.0);
            if std::mem::take(&mut self.menus.name) {
                r.request_focus();
            }
            if r.changed() {
                self.menus.typed = true;
            }
            ui.add_space(12.0);
        }
        let mut chosen = None;
        if let Kind::Item(d) = &mut rows[i].kind {
            small_text(ui, look, "What it does");
            ui.add_space(4.0);
            let mut w = what(d);
            ui.push_id("what", |ui| combo(ui, look, &mut w, &WHATS));
            if w != what(d) {
                *d = blank(w);
                self.menus.find.clear();
                self.menus.record = None;
            }
            ui.add_space(12.0);
            chosen = self.deed(ui, sh, look, d, owner);
        } else if rows[i].is_menu() {
            let n = own::end(rows, i) - i - 1;
            let text = match n {
                0 => "Nothing is in it yet. Item, Submenu and Line above add to it.".into(),
                1 => "One thing is in it.".into(),
                n => format!("{n} things are in it."),
            };
            small_text(ui, look, &text);
        }
        // An entry without a name takes that of its app.
        if let Some(n) = chosen.filter(|_| rows[i].name.trim().is_empty()) {
            rows[i].name = n;
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if let Kind::Item(d) = &rows[i].kind {
                let act = own::entries(&[Row::new(0, "", Kind::Item(d.clone()))]);
                let act = act.into_iter().next().and_then(|e| match e {
                    crate::menu::Entry::Item { act, .. } => act,
                    _ => None,
                });
                // A shortcut would only reach this window.
                let on = act.is_some() && !matches!(d, Deed::Keys(_));
                if ui
                    .add_enabled(on, egui::Button::new("Try").min_size(vec2(70.0, 32.0)))
                    .on_disabled_hover_text(if act.is_some() {
                        "Shortcuts go to the app in front. Try it from the menu bar."
                    } else {
                        "Something is still missing"
                    })
                    .clicked()
                    && let Some(a) = act
                {
                    let _ = sh.worker.proxy().send_event(Event::Do(a));
                }
            }
            if small(ui, "\u{E8C8}", "Copy", true) {
                let stop = own::end(rows, i);
                let part = rows[i..stop].to_vec();
                rows.splice(stop..stop, part);
                self.menus.pick = Some(stop);
            }
            if small(ui, "\u{E74D}", "Delete", true) {
                self.menus.gone = Some(i);
            }
        });
        if let Some(i) = self.menus.gone.take() {
            remove(rows, i);
            self.menus.pick = None;
        }
    }

    /// What belongs to a kind of entry. Returns the name of an app that was just chosen.
    fn deed(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming, d: &mut Deed, owner: isize) -> Option<String> {
        let wide = ui.available_width();
        match d {
            Deed::App(pin) => {
                if !pin.id.is_empty() {
                    ui.horizontal(|ui| {
                        self.icon(ui, sh, &pin.id);
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(&pin.name).color(look.ink())).truncate());
                    });
                    ui.add_space(8.0);
                }
                let hint = if pin.id.is_empty() {
                    "Find an app"
                } else {
                    "Find another app"
                };
                field(ui, &mut self.menus.find, hint, wide - 20.0);
                let q = self.menus.find.trim().to_lowercase();
                if q.is_empty() {
                    return None;
                }
                let mut found: Vec<_> = sh
                    .apps
                    .iter()
                    .filter_map(|a| Some((rank(&a.name, &q)?, a.id.clone(), a.name.clone())))
                    .collect();
                found.sort_by_key(|f| f.0);
                ui.add_space(4.0);
                if found.is_empty() {
                    small_text(ui, look, "Nothing found");
                }
                for (_, id, name) in found.into_iter().take(4) {
                    let (r, resp) = ui.allocate_exact_size(vec2(wide, 34.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                    if resp.hovered() || resp.has_focus() {
                        ui.painter().rect_filled(r, 4.0, look.over(9, 7));
                    }
                    let p = ui.painter().with_clip_rect(r);
                    let k = Rect::from_center_size(pos2(r.left() + 18.0, r.center().y), vec2(22.0, 22.0));
                    self.app_icon(&p, sh, &id, k);
                    p.text(
                        pos2(r.left() + 38.0, r.center().y),
                        Align2::LEFT_CENTER,
                        &name,
                        gpu::font(13.5),
                        look.ink(),
                    );
                    if resp.clicked() {
                        *pin = Pin { id, name: name.clone() };
                        self.menus.find.clear();
                        return Some(name);
                    }
                }
            }
            Deed::Open(p) => {
                if field(ui, p, "Path of a file or folder", wide - 20.0).changed() {
                    self.menus.typed = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, "Choose a file") {
                        sh.worker.ask(owner, Ask::File);
                    }
                    if button(ui, "Choose a folder") {
                        sh.worker.ask(owner, Ask::Folder);
                    }
                });
            }
            Deed::Site(s) => {
                if field(ui, s, "example.com", wide - 20.0).changed() {
                    self.menus.typed = true;
                }
            }
            Deed::Keys(k) => {
                let waits = self.menus.record.is_some();
                let text = if waits {
                    "Press the keys now. Esc stops.".into()
                } else if k.is_empty() {
                    "Click and press the keys".into()
                } else {
                    own::keys(k)
                };
                let b = egui::Button::new(RichText::new(text).color(if waits { look.accent } else { look.ink() }))
                    .min_size(vec2(wide, 36.0));
                let b = ui.add(b);
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Shortcut"));
                if b.clicked() {
                    self.menus.record = (!waits).then(Instant::now);
                    if !waits {
                        crate::keys::record(sh.worker.proxy());
                    }
                }
                if waits {
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
                ui.add_space(6.0);
                small_text(ui, look, "The app in front gets them.");
                if !win::is_admin() {
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        ui.painter()
                            .text(r.center(), Align2::CENTER_CENTER, "\u{E7BA}", gpu::icons(14.0), WARN);
                        ui.vertical(|ui| {
                            ui.set_max_width(wide - 30.0);
                            small_text(
                                ui,
                                look,
                                "Won't work in apps that run as administrator, unless mac larp does too.",
                            );
                        });
                    });
                    ui.add_space(8.0);
                    let can = win::can_be_admin() && !crate::admin::waiting();
                    let b = egui::Button::new("Run as administrator").min_size(vec2(90.0, 32.0));
                    if ui.add_enabled(can, b).clicked() {
                        sh.cfg.admin = true;
                        crate::admin::set(true);
                    }
                }
            }
            Deed::Do(d) => {
                ui.push_id("do", |ui| combo(ui, look, d, &Doing::ALL));
            }
        }
        None
    }
}
const WARN: Color32 = Color32::from_rgb(235, 160, 40);
/// Takes a row out, with all that is in it.
fn remove(rows: &mut Vec<Row>, i: usize) {
    let stop = own::end(rows, i);
    rows.drain(i..stop);
    own::tidy(rows);
}

/// What an import holds, all of it, before anything of it can be used. True adds it, false doesn't.
fn offer(ui: &mut Ui, look: &Theming, import: &Result<Set, String>) -> Option<bool> {
    let mut out = None;
    let set = match import {
        Ok(s) => s,
        Err(e) => {
            card(ui, look, "Import", |ui| {
                list(ui, look, |ui| {
                    ui.label(RichText::new(e).color(look.ink()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, "OK") {
                            out = Some(false);
                        }
                    });
                });
            });
            return out;
        }
    };
    card(ui, look, "Import", |ui| {
        list(ui, look, |ui| {
            let name: String = set.name.chars().take(40).collect();
            ui.label(RichText::new(name).font(gpu::bold(14.0)).color(look.ink()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Add and use") {
                    out = Some(true);
                }
                if button(ui, "Cancel") {
                    out = Some(false);
                }
            });
        });
        egui::Frame::new()
            .inner_margin(Margin::symmetric(16, 8))
            .show(ui, |ui| {
                small_text(
                    ui,
                    look,
                    "This is everything in it. Only add it if you trust who made it: its entries can open programs.",
                );
                ui.add_space(8.0);
                let tall = 20.0;
                egui::ScrollArea::vertical()
                    .id_salt("import")
                    .max_height(220.0)
                    .show_rows(ui, tall, set.rows.len(), |ui, seen| {
                        for r in &set.rows[seen] {
                            let text = match &r.kind {
                                Kind::Menu => r.title().to_string(),
                                Kind::Line => "Line".into(),
                                Kind::Item(d) => format!("{}: {}", r.title(), d.says()),
                            };
                            let (at, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
                            let x = at.left() + r.level.min(DEEPEST) as f32 * STEP;
                            let ink = if r.is_menu() { look.ink() } else { look.faint() };
                            let font = if r.is_menu() { gpu::bold(12.5) } else { gpu::font(12.5) };
                            let mut job = egui::text::LayoutJob::simple_singleline(text.clone(), font, ink);
                            job.wrap = egui::text::TextWrapping::truncate_at_width(at.right() - x);
                            let g = ui.painter().layout_job(job);
                            ui.painter().galley(pos2(x, at.center().y - g.size().y / 2.0), g, ink);
                            resp.on_hover_text(text);
                        }
                    });
            });
    });
    out
}

impl State {
    /// Remembers how it was before a change.
    fn keep(&mut self, before: OwnCfg, typed: bool) {
        // The letters of a word belong together, until there is a pause.
        let goes_on = typed && self.word.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        self.word = typed.then(Instant::now);
        if !goes_on {
            self.undo.push(before);
            if self.undo.len() > 50 {
                self.undo.remove(0);
            }
        }
        self.told.clear();
    }
    /// Whether nobody waits for a shortcut any more, with this row chosen: then the next key belongs to others again.
    fn heeds(&mut self, chosen: Option<&Row>) -> bool {
        if !chosen.is_some_and(|r| matches!(r.kind, Kind::Item(Deed::Keys(_)))) {
            self.record = None;
        }
        let was = std::mem::replace(&mut self.listens, self.record.is_some());
        was && !self.listens
    }
    fn wants_back(&mut self) -> bool {
        std::mem::take(&mut self.back)
    }
    /// Another page is shown.
    pub fn leave(&mut self) {
        if self.record.take().is_some() {
            crate::keys::stop_recording();
        }
        (self.held, self.import) = (None, None);
        self.told.clear();
    }
}

/// The window was closed: whoever types next is not to be kept from it.
impl Drop for State {
    fn drop(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows() -> Vec<Row> {
        let go = |l, n| Row::new(l, n, Kind::Line);
        let menu = |l, n| Row::new(l, n, Kind::Menu);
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
    fn it_can_be_dropped_where_it_can_be() {
        let r = rows();
        let all = seen(&r);
        assert_eq!(all, [0, 1, 2, 3, 4, 5]);
        // After d: in c, or in a; never in the bar, and no further in.
        assert_eq!(drop_at(&r, &all, 1, 4, 9), Some((4, 2)));
        assert_eq!(drop_at(&r, &all, 1, 4, 0), Some((4, 1)));
        // A menu may go into the bar there.
        assert_eq!(drop_at(&r, &all, 2, 6, 0), Some((6, 0)));
        // Above everything there only is the bar.
        assert_eq!(drop_at(&r, &all, 1, 0, 0), None);
        assert_eq!(drop_at(&r, &all, 4, 0, 5), Some((0, 0)));
        // Between c and d it has to be in c.
        assert_eq!(drop_at(&r, &all, 5, 3, 0), Some((3, 2)));
        // What is in the row itself is no place.
        assert_eq!(drop_at(&r, &all, 0, 2, 3), Some((4, 0)));
    }
    #[test]
    fn a_folded_menu_hides_what_is_in_it() {
        let mut r = rows();
        r[0].folded = true;
        assert_eq!(seen(&r), [0, 4, 5]);
        // Right below it, it can go into it: at its end.
        assert_eq!(drop_at(&r, &seen(&r), 5, 1, 1), Some((4, 1)));
        assert_eq!(place(&r, Some(0)), Some((4, 1)));
        assert_eq!(place(&r, Some(3)), Some((4, 2)));
        assert_eq!(place(&r, None), Some((6, 1)));
        assert_eq!(place(&[], None), None);
    }
    #[test]
    fn the_keyboard_is_given_back() {
        let keys = Row::new(1, "k", Kind::Item(Deed::Keys(vec![])));
        let site = Row::new(1, "s", Kind::Item(Deed::Site(String::new())));
        let mut s = State::default();
        // Another row was chosen, or none, or the entry does something else now.
        for (chosen, forgotten) in [(Some(&keys), true), (None, false), (Some(&site), false)] {
            s.record = Some(Instant::now());
            assert!(!s.heeds(Some(&keys)) && !s.heeds(Some(&keys)));
            if forgotten {
                s.record = None;
            }
            assert!(s.heeds(chosen) && s.record.is_none());
            assert!(!s.heeds(chosen), "only once");
        }
    }
    #[test]
    fn a_word_is_taken_back_at_once() {
        let mut s = State::default();
        for _ in 0..5 {
            s.keep(OwnCfg::default(), true);
        }
        assert_eq!(s.undo.len(), 1);
        s.keep(OwnCfg::default(), false);
        s.keep(OwnCfg::default(), false);
        assert_eq!(s.undo.len(), 3);
    }
}
