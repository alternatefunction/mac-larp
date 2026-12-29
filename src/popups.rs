// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! New notifications: panes of glass that slide in at the top right, the newest first.
use crate::config::Art;
use crate::dock::Shared;
use crate::float::{Float, MARGIN};
use crate::gpu::{self, Gpu};
use crate::menu::Act;
use crate::notes::{BUTTON, CLEAR, Cmd, DROP, LETTERS, Note, WIDE, corner, open};
use crate::win;
use crate::worker::Icon;
use egui::{Align2, Color32, Rect, TextureHandle, pos2, vec2};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use winit::window::Window;

/// The settings window asks for one to look at.
pub static TRY: AtomicBool = AtomicBool::new(false);

const GAP: f32 = 10.0;
/// Room for each while the window is open.
const ROOM: f32 = 112.0;
/// The pane of the button that clears all.
const ALL: u32 = u32::MAX;

struct Item {
    note: Note,
    high: f32,
    age: f32,
    left: f32,
    leaving: bool,
}
impl Item {
    fn alpha(&self) -> f32 {
        (self.age / 0.15).clamp(0.0, 1.0)
    }
}

pub struct Popups {
    pub float: Float,
    tx: Sender<Cmd>,
    items: Vec<Item>,
    icons: HashMap<String, Option<TextureHandle>>,
    /// The one pointed at, and whether at its cross.
    hover: Option<(u32, bool)>,
    through: bool,
}

/// Where panes of these heights go, from the top.
fn stack(high: impl Iterator<Item = f32>) -> Vec<Rect> {
    let mut y = MARGIN;
    high.map(|h| {
        let r = Rect::from_min_size(pos2(MARGIN, y), vec2(WIDE, h));
        y += h + GAP;
        r
    })
    .collect()
}
/// How many there is room for, with the button below them.
fn fitting(room: f32) -> usize {
    (((room - BUTTON.y - DROP - 10.0) / (ROOM + GAP)) as usize).max(1)
}
/// The button goes below them once there are several.
fn button(v: &[Rect]) -> Option<Rect> {
    (v.len() > 1).then(|| {
        Rect::from_center_size(
            v[v.len() - 1].center_bottom() + vec2(0.0, GAP + DROP + BUTTON.y / 2.0),
            BUTTON,
        )
    })
}
fn cross(r: Rect) -> Rect {
    Rect::from_center_size(r.left_top() + vec2(4.0, 4.0), vec2(22.0, 22.0))
}

impl Popups {
    pub fn new(gpu: &Gpu, window: Arc<Window>, hwnd: isize, tx: Sender<Cmd>) -> Self {
        Self {
            float: Float::new(gpu, window, hwnd),
            tx,
            items: vec![],
            icons: HashMap::new(),
            hover: None,
            through: false,
        }
    }

    pub fn add(&mut self, gpu: &Gpu, sh: &Shared, new: Vec<Note>) {
        let c = &sh.cfg.notes;
        if !c.popups || new.is_empty() || (sh.snap.fullscreen && !c.fullscreen) {
            return;
        }
        for mut n in new {
            // Ours says nothing private.
            if !c.text && n.id != crate::admin::NOTE {
                n.body = "New notification".into();
                if n.title != n.name {
                    n.title = n.name.clone();
                }
            }
            if !self.icons.contains_key(&n.app) {
                self.icons.insert(n.app.clone(), None);
                if !n.app.is_empty() {
                    sh.worker.request_icon(&n.app, Art::Plain);
                }
            }
            // One that comes again takes the place of the old one: two panes can't share a number.
            self.items.retain(|i| i.note.id != n.id);
            self.items.insert(
                0,
                Item {
                    note: n,
                    high: 60.0,
                    age: 0.0,
                    left: c.seconds,
                    leaving: false,
                },
            );
        }
        // The oldest make room. Large ones on a small screen are fewer.
        let at = corner(&mut self.float, sh);
        let many = fitting((win::screen().bottom - at.1) as f32 / self.float.scale).min(c.most as usize);
        for i in self.items.iter_mut().filter(|i| !i.leaving).skip(many) {
            i.leaving = true;
        }
        if !self.float.open {
            let most = vec2(WIDE, (ROOM + GAP) * many as f32 + BUTTON.y + DROP);
            self.float.show_many(gpu, sh, at, most);
            self.draw(gpu);
            self.draw(gpu);
            self.through = true;
            win::set_chrome(self.float.hwnd, true);
            self.float.appear();
        }
        self.float.dirty = true;
    }
    pub fn icon(&mut self, id: &str, i: Option<&Icon>) {
        if self.icons.contains_key(id)
            && let Some(i) = i
        {
            let t = self
                .float
                .ctx
                .load_texture(id, i.art[0].clone(), egui::TextureOptions::LINEAR);
            self.icons.insert(id.into(), Some(t));
            self.float.dirty = true;
        }
    }
    /// All of them go; they stay in the Notification Center.
    pub fn close(&mut self) {
        self.items.clear();
        self.hover = None;
        self.float.close();
    }

    fn hit(&self, c: (i32, i32)) -> Option<(u32, bool)> {
        if !self.float.open {
            return None;
        }
        let at = self.float.at(c);
        let v: Vec<_> = self.items.iter().filter(|i| !i.leaving).collect();
        let r = stack(v.iter().map(|i| i.high));
        if button(&r).is_some_and(|b| b.contains(at)) {
            return Some((ALL, false));
        }
        v.iter()
            .zip(&r)
            .find(|(_, r)| cross(**r).contains(at))
            .map(|(i, _)| (i.note.id, true))
            .or_else(|| {
                v.iter()
                    .zip(&r)
                    .find(|(_, r)| r.contains(at))
                    .map(|(i, _)| (i.note.id, false))
            })
    }
    pub fn click(&mut self, sh: &Shared, c: (i32, i32)) -> Option<Act> {
        let (id, x) = self.hit(c)?;
        if id == ALL {
            for i in &mut self.items {
                i.leaving = true;
            }
            self.float.dirty = true;
            let _ = self.tx.send(Cmd::RemoveAll);
            return None;
        }
        let i = self.items.iter_mut().find(|i| i.note.id == id)?;
        i.leaving = true;
        let n = i.note.clone();
        self.float.dirty = true;
        // The one from the settings isn't in Windows' list.
        if id == 0 {
            return None;
        }
        if id == crate::admin::NOTE {
            return (!x).then_some(Act::Settings);
        }
        let act = if x { None } else { open(sh, &n) };
        let _ = self.tx.send(Cmd::Remove(vec![id]));
        act
    }

    pub fn tick(&mut self, gpu: &Gpu, sh: &Shared, dt: f32, c: (i32, i32), hide: bool) -> bool {
        if !self.float.open {
            return false;
        }
        if hide || !sh.cfg.notes.popups || ((sh.snap.fullscreen || sh.quiet) && !sh.cfg.notes.fullscreen) {
            self.close();
            return false;
        }
        let hover = self.hit(c);
        self.float.dirty |= hover != self.hover;
        self.hover = hover;
        // Clicks beside them belong to whatever is there.
        if self.through == hover.is_some() {
            self.through = hover.is_none();
            win::set_chrome(self.float.hwnd, self.through);
        }
        for i in &mut self.items {
            self.float.dirty |= i.age < 0.2 || i.leaving;
            i.age += dt;
            if !i.leaving && hover.is_none() {
                i.left -= dt;
                i.leaving = i.left <= 0.0;
            }
        }
        let moving = self.float.step(dt);
        let float = &self.float;
        self.items
            .retain(|i| !i.leaving || float.leaving(i.note.id).is_some() || float.pane_of(i.note.id).is_some());
        if self.items.is_empty() && !self.float.any_leaving() {
            self.close();
            return false;
        }
        if moving || self.float.dirty {
            self.draw(gpu);
        }
        moving || self.float.dirty
    }

    fn draw(&mut self, gpu: &Gpu) {
        // Those that go slide off the screen, and the button after the last of them.
        let mut off: Vec<u32> = self
            .items
            .iter()
            .filter(|i| i.leaving && self.float.pane_of(i.note.id).is_some())
            .map(|i| i.note.id)
            .collect();
        if !off.is_empty() && self.items.iter().all(|i| i.leaving) {
            off.push(ALL);
        }
        self.float.leave(&off);
        let stay: Vec<&Item> = self.items.iter().filter(|i| !i.leaving).collect();
        let rects = stack(stay.iter().map(|i| i.high));
        let at: Vec<(u32, Rect)> = stay
            .iter()
            .map(|i| i.note.id)
            .zip(rects.iter().copied())
            .chain(button(&rects).map(|b| (ALL, b)))
            .collect();
        self.float.arrange(&at, false, false);
        let (ink, round) = (self.float.ink(), self.float.radius());
        let place: Vec<Option<Rect>> = self
            .items
            .iter()
            .map(|i| {
                if i.leaving {
                    self.float.leaving(i.note.id)
                } else {
                    self.float.pane_of(i.note.id)
                }
            })
            .collect();
        let (items, icons, hover) = (&self.items, &self.icons, self.hover);
        let alphas: HashMap<u32, f32> = items.iter().map(|i| (i.note.id, i.alpha())).collect();
        let mut high = vec![0.0; items.len()];
        let all = self.float.pane_of(ALL).or_else(|| self.float.leaving(ALL));
        self.float.paint_many(gpu, &alphas, |p| {
            if let Some(b) = all {
                if hover == Some((ALL, false)) {
                    p.rect_filled(b, b.height() / 2.0, ink.gamma_multiply(crate::skin::marks().pointed));
                }
                p.text(b.center(), Align2::CENTER_CENTER, CLEAR, gpu::bold(LETTERS), ink);
            }
            for (k, i) in items.iter().enumerate() {
                let pale = |a: f32| ink.gamma_multiply(a * i.alpha());
                let text = |t: &str, font: egui::FontId, c: Color32, rows: usize, wide: f32| {
                    let mut job = egui::text::LayoutJob::single_section(t.into(), egui::TextFormat::simple(font, c));
                    job.wrap = egui::text::TextWrapping {
                        max_width: wide,
                        max_rows: rows,
                        break_anywhere: false,
                        overflow_character: Some('…'),
                    };
                    p.layout_job(job)
                };
                let wide = WIDE - 76.0;
                let n = &i.note;
                let lines: Vec<_> = [
                    (n.title != n.name && !n.name.is_empty())
                        .then(|| text(&n.name, gpu::font(11.5), pale(0.62), 1, wide)),
                    (!n.title.is_empty()).then(|| text(&n.title, gpu::bold(13.5), pale(1.0), 1, wide)),
                    (!n.body.is_empty()).then(|| text(&n.body, gpu::font(13.0), pale(0.92), 3, wide)),
                ]
                .into_iter()
                .flatten()
                .collect();
                let tall = lines.iter().map(|g| g.size().y + 2.0).sum::<f32>() - 2.0;
                high[k] = (tall + 26.0).max(60.0);
                let Some(r) = place[k] else { continue };
                if hover == Some((n.id, false)) {
                    p.rect_filled(r, round.min(r.height() / 2.0), pale(crate::skin::marks().pointed));
                }
                let pic = Rect::from_center_size(pos2(r.left() + 32.0, r.center().y), vec2(36.0, 36.0));
                match icons.get(&n.app).and_then(|i| i.as_ref()) {
                    Some(t) => {
                        p.image(
                            t.id(),
                            pic,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE.gamma_multiply(i.alpha()),
                        );
                    }
                    None => {
                        p.rect_filled(pic, 9.0, pale(0.15));
                        p.text(
                            pic.center(),
                            Align2::CENTER_CENTER,
                            "\u{EA8F}",
                            gpu::icons(17.0),
                            pale(0.9),
                        );
                    }
                }
                let mut y = r.center().y - tall / 2.0;
                for g in lines {
                    let h = g.size().y + 2.0;
                    p.galley(pos2(r.left() + 62.0, y), g, ink);
                    y += h;
                }
                if hover.is_some_and(|h| h.0 == n.id) {
                    let x = cross(r);
                    p.circle_filled(x.center(), 10.0, crate::skin::cross(hover == Some((n.id, true))));
                    p.text(
                        x.center(),
                        Align2::CENTER_CENTER,
                        "\u{E711}",
                        gpu::icons(8.5),
                        Color32::WHITE,
                    );
                }
            }
        });
        // Heights are known once the text is laid out.
        for (i, h) in self.items.iter_mut().zip(high) {
            if (i.high - h).abs() > 0.5 {
                i.high = h;
                self.float.dirty = true;
            }
        }
    }
}

/// For the full test.
#[cfg(feature = "offscreen")]
impl Popups {
    pub fn showing(&self) -> usize {
        self.items.iter().filter(|i| !i.leaving).count()
    }
    pub fn first(&self) -> Option<Note> {
        self.items.iter().find(|i| !i.leaving).map(|i| i.note.clone())
    }
    /// The middle of that one on screen.
    pub fn middle(&self) -> Option<(i32, i32)> {
        let r = stack(self.items.iter().filter(|i| !i.leaving).map(|i| i.high));
        let r = self.float.on_screen(*r.first()?);
        Some(((r.0 + r.2) / 2, (r.1 + r.3) / 2))
    }
    pub fn lowest(&self) -> f32 {
        let r = stack(self.items.iter().filter(|i| !i.leaving).map(|i| i.high));
        self.float.place().1 as f32 + button(&r).or(r.last().copied()).map_or(0.0, |r| r.bottom()) * self.float.scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popups_never_overlap() {
        let v = stack([60.0, 98.0, 74.0].into_iter());
        assert!(
            v.windows(2).all(|w| w[1].top() == w[0].bottom() + GAP) && v[2].bottom() <= MARGIN + 3.0 * (ROOM + GAP)
        );
        let b = button(&stack([ROOM; 3].into_iter())).unwrap();
        assert!(b.bottom() <= MARGIN + 3.0 * (ROOM + GAP) + BUTTON.y + DROP && button(&v[..1]).is_none());
    }
}

#[cfg(all(test, not(feature = "offscreen")))]
mod on_the_screen {
    use super::*;
    use crate::picker::tests::{picture, shared};
    use crate::worker::Event;
    use std::time::{Duration, Instant};
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::platform::windows::EventLoopBuilderExtWindows;
    use winit::window::WindowId;

    struct Show {
        sh: Shared,
        all: Option<(Gpu, Popups)>,
        since: Instant,
        last: Instant,
    }
    impl ApplicationHandler<Event> for Show {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            let gpu = Gpu::new();
            let (w, h) = crate::chrome(el, "mac larp Notifications", false);
            let mut p = Popups::new(&gpu, w, h, std::sync::mpsc::channel().0);
            let mut v = crate::notes::sample();
            v.truncate(3);
            p.add(&gpu, &self.sh, v);
            win::stay_on_top(h);
            self.all = Some((gpu, p));
            el.set_control_flow(ControlFlow::Poll);
        }
        fn user_event(&mut self, _: &ActiveEventLoop, e: Event) {
            if let (Event::Icon(id, _, i), Some((_, p))) = (e, &mut self.all) {
                p.icon(&id, i.as_ref());
            }
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            let dt = self.last.elapsed().as_secs_f32();
            self.last = Instant::now();
            let (gpu, p) = self.all.as_mut().unwrap();
            // As if the first one were pointed at.
            let first = stack(p.items.iter().map(|i| i.high))[0];
            let r = p.float.on_screen(first);
            p.tick(gpu, &self.sh, dt, ((r.0 + r.2) / 2, (r.1 + r.3) / 2), false);
            std::thread::sleep(Duration::from_millis(8));
            if self.since.elapsed().as_secs() >= 4 {
                picture();
                el.exit();
            }
        }
    }
    /// Shows made-up notifications for a picture.
    #[test]
    #[ignore]
    fn some_on_the_screen() {
        assert!(
            std::env::var_os("MACLARP_CONFIG").is_some(),
            "not with the real settings"
        );
        let mut b = EventLoop::<Event>::with_user_event();
        let el = b.with_any_thread(true).build().unwrap();
        let mut cfg = crate::config::Config::load();
        (cfg.notes.popups, cfg.notes.text) = (true, true);
        let mut show = Show {
            sh: shared(cfg, el.create_proxy()),
            all: None,
            since: Instant::now(),
            last: Instant::now(),
        };
        el.run_app(&mut show).unwrap();
    }
}
