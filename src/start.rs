//! What the Start menu shows below its search field while nothing is typed: every app by name.
//! The window, the text field and the results are those of the search.
use crate::config::Pin;
use crate::dock::Shared;
use crate::gpu;
use crate::icons::{self, Icons};
use crate::menu::Act;
use crate::win::App;
use egui::{Align2, Color32, Key, Modifiers, Rect, Sense, Ui, pos2, vec2};

/// Height of the list, if there is that much room, and the least that also holds the results of a search.
pub const TALL: f32 = 578.0;
pub const LEAST: f32 = 380.0;
/// Between the search field and the list.
pub const GAP: f32 = 8.0;
const ROW: f32 = 42.0;
/// Above the first and below the last row.
const EDGE: f32 = 8.0;
const LINE: f32 = 30.0;
const MENU: f32 = 220.0;

/// An entry of the menu that a right click opens.
type Line = (&'static str, Act);

#[derive(Default)]
pub struct Home {
    items: Vec<Pin>,
    /// Which one the keyboard is on.
    pick: Option<usize>,
    /// How far down it is scrolled.
    scroll: f32,
    menu: Option<(egui::Pos2, usize)>,
}

/// The colors and the shape things are drawn with.
pub struct Style {
    pub ink: Color32,
    pub hot: Color32,
    pub dark: bool,
    pub round: f32,
}

/// Every app once, by name.
fn sorted(apps: &[App]) -> Vec<Pin> {
    let mut v: Vec<(String, &App)> = apps.iter().map(|a| (a.name.to_lowercase(), a)).collect();
    v.retain(|(n, _)| !n.is_empty() && !n.starts_with("uninstall"));
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.dedup_by(|a, b| a.0 == b.0);
    v.into_iter()
        .map(|(_, a)| Pin {
            id: a.id.clone(),
            name: a.name.clone(),
        })
        .collect()
}

/// How far a list of `n` rows can be scrolled in this much room.
fn furthest(n: usize, high: f32) -> f32 {
    (n as f32 * ROW + 2.0 * EDGE - high).max(0.0)
}
/// Scrolls just far enough that row `i` is in view.
fn reveal(scroll: f32, i: usize, n: usize, high: f32) -> f32 {
    let top = i as f32 * ROW;
    let least = (top + ROW + 2.0 * EDGE - high).max(0.0);
    scroll.clamp(least, top.max(least)).min(furthest(n, high))
}

impl Home {
    /// Starts from the top again.
    pub fn open(&mut self) {
        (self.pick, self.scroll, self.menu) = (None, 0.0, None);
    }
    /// Reads the apps again.
    pub fn fill(&mut self, sh: &Shared) {
        self.items = sorted(&sh.apps);
        (self.menu, self.pick) = (None, self.pick.filter(|p| *p < self.items.len()));
    }

    /// The arrow keys, Enter, and Esc to close the menu of an app.
    pub fn keys(&mut self, ctx: &egui::Context, high: f32) -> Option<Act> {
        let (mut by, mut go) = (0, false);
        ctx.input_mut(|i| {
            let mut key = |k| i.count_and_consume_key(Modifiers::NONE, k) as isize;
            by = key(Key::ArrowDown) + key(Key::Tab) - key(Key::ArrowUp);
            by += 10 * (key(Key::PageDown) - key(Key::PageUp));
            go = i.consume_key(Modifiers::NONE, Key::Enter);
            if self.menu.is_some() && i.consume_key(Modifiers::NONE, Key::Escape) {
                self.menu = None;
            }
        });
        let n = self.items.len();
        if by != 0 && n > 0 {
            self.menu = None;
            let to = self
                .pick
                .map_or(0, |p| (p as isize + by).clamp(0, n as isize - 1) as usize);
            (self.pick, self.scroll) = (Some(to), reveal(self.scroll, to, n, high));
        }
        go.then_some(self.pick).flatten().map(|i| self.launch(i))
    }
    fn launch(&self, i: usize) -> Act {
        Act::Launch(self.items[i].id.clone())
    }

    fn lines(&self, sh: &Shared, i: usize) -> Vec<Line> {
        let p = &self.items[i];
        let mut v = vec![("Open", self.launch(i))];
        v.push(if sh.pins().iter().any(|f| f.id == p.id) {
            ("Remove from Dock", Act::Unpin(p.id.clone()))
        } else {
            ("Keep in Dock", Act::Pin(p.id.clone(), p.name.clone()))
        });
        let file = sh.apps.iter().find(|a| a.id == p.id).map(|a| &a.target);
        if let Some(t) = file.filter(|t| std::path::Path::new(t).is_absolute()) {
            v.push(("Show in File Explorer", Act::Reveal(t.clone())));
        }
        v
    }

    /// Draws it into `list`.
    pub fn draw(&mut self, ui: &mut Ui, sh: &Shared, list: Rect, st: &Style, icons: &mut Icons) -> Option<Act> {
        let (n, high) = (self.items.len(), list.height());
        if ui.rect_contains_pointer(list) {
            let by = ui.input(|i| i.smooth_scroll_delta().y);
            if by != 0.0 {
                self.menu = None;
                self.scroll -= by;
            }
        }
        self.scroll = self.scroll.clamp(0.0, furthest(n, high));
        let p = ui.painter().with_clip_rect(list);
        let mut act = None;
        for (i, app) in self.items.iter().enumerate() {
            let at = pos2(list.left() + 8.0, list.top() + EDGE + i as f32 * ROW - self.scroll);
            let row = Rect::from_min_size(at, vec2(list.width() - 16.0, ROW));
            if !row.intersects(list) {
                continue;
            }
            let resp = ui.interact(row.intersect(list), ui.scope_id().with(("app", i)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &app.name));
            if self.menu.is_none() {
                // The pointer chooses only when it moves, or it would fight the arrow keys.
                if resp.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                    self.pick = Some(i);
                }
                if resp.clicked() {
                    act = Some(self.launch(i));
                }
            }
            if resp.secondary_clicked() {
                self.pick = Some(i);
                self.menu = resp.interact_pointer_pos().map(|at| (at, i));
            }
            if self.pick == Some(i) {
                p.rect_filled(row, st.round, st.hot);
            }
            icons.want(&app.id, &sh.worker);
            let at = icons::on_pixels(ui.ctx(), pos2(row.left() + 24.0, row.center().y), 28.0);
            match icons.picture(ui.ctx(), &app.id, 28.0) {
                Some(t) => {
                    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    p.image(t, at, all, Color32::WHITE);
                }
                None => {
                    let faint = st.ink.gamma_multiply(0.6);
                    p.text(at.center(), Align2::CENTER_CENTER, "\u{ECAA}", gpu::icons(18.0), faint);
                }
            }
            let mut job = egui::text::LayoutJob::simple_singleline(app.name.clone(), gpu::font(15.0), st.ink);
            job.wrap = egui::text::TextWrapping::truncate_at_width(row.width() - 72.0);
            let g = p.layout_job(job);
            p.galley(pos2(row.left() + 50.0, row.center().y - g.size().y / 2.0), g, st.ink);
        }
        self.menu(ui, sh, list, st).or(act)
    }

    /// The menu of an app, over everything else.
    fn menu(&mut self, ui: &mut Ui, sh: &Shared, area: Rect, st: &Style) -> Option<Act> {
        let (at, i) = self.menu?;
        let lines = self.lines(sh, i);
        let size = vec2(MENU, lines.len() as f32 * LINE + 10.0);
        let at = pos2(
            at.x.min(area.right() - size.x - 8.0),
            at.y.min(area.bottom() - size.y - 8.0),
        );
        let r = Rect::from_min_size(at, size);
        let p = ui.painter().clone();
        p.rect_filled(r, st.round, Color32::from_gray(if st.dark { 44 } else { 246 }));
        let edge = (1.0, st.ink.gamma_multiply(0.18));
        p.rect_stroke(r, st.round, edge, egui::StrokeKind::Inside);
        let mut act = None;
        for (k, (name, a)) in lines.into_iter().enumerate() {
            let at = pos2(r.left() + 5.0, r.top() + 5.0 + k as f32 * LINE);
            let row = Rect::from_min_size(at, vec2(MENU - 10.0, LINE));
            let resp = ui.interact(row, ui.scope_id().with(("line", k)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if resp.hovered() {
                p.rect_filled(row, st.round * 0.7, st.hot);
            }
            let at = pos2(row.left() + 10.0, row.center().y);
            p.text(at, Align2::LEFT_CENTER, name, gpu::font(13.5), st.ink);
            if resp.clicked() {
                act = Some(a);
            }
        }
        let outside = |i: &egui::InputState| {
            i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.contains(p))
        };
        if act.is_some() || ui.input(outside) {
            self.menu = None;
        }
        act
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Home {
    pub fn names(&self) -> Vec<String> {
        self.items.iter().map(|i| i.name.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_app_is_listed_once_by_name() {
        let app = |id: &str, name: &str| App {
            id: id.into(),
            name: name.into(),
            target: String::new(),
        };
        let v = sorted(&[
            app("1", "zoom"),
            app("2", "Photos"),
            app("3", "Uninstall Zoom"),
            app("4", "photos"),
            app("5", ""),
            app("6", "Calculator"),
        ]);
        let v: Vec<_> = v.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(v, ["Calculator", "Photos", "zoom"]);
    }
    #[test]
    fn the_chosen_row_is_always_in_view() {
        let (n, high) = (100, 500.0);
        let mut at = 0.0;
        for i in (0..n).chain((0..n).rev()) {
            at = reveal(at, i, n, high);
            let top = i as f32 * ROW + EDGE - at;
            assert!(top >= 0.0 && top + ROW <= high, "row {i} is at {top}");
        }
        assert_eq!((at, reveal(0.0, 2, 3, high)), (0.0, 0.0));
        assert_eq!(
            reveal(0.0, n - 1, n, high),
            furthest(n, high),
            "nothing below the last one"
        );
    }
}
