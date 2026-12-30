// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The settings window. Every change applies to the real dock at once.
use crate::config::*;
use crate::control;
use crate::dock::Shared;
use crate::gpu::{self, Gpu, UiSurface};
use crate::search::rank;
use crate::win;
use egui::{
    Align, Align2, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2,
};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;
use winit::window::Window;

mod menus;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    General,
    Looks,
    Material,
    Dock,
    Apps,
    Bar,
    Menus,
    Control,
    Notes,
    Search,
    Clips,
    Emoji,
    Shots,
    Start,
    Tiling,
    Monitors,
}
const PAGES: [(Page, &str, &str); 16] = [
    (Page::General, "General", "\u{E713}"),
    (Page::Start, "Replace Windows", "\u{ECA5}"),
    (Page::Looks, "Appearance", "\u{E771}"),
    (Page::Material, "Glass and materials", "\u{E790}"),
    (Page::Bar, "Menu bar", "\u{E90E}"),
    (Page::Menus, "My menus", "\u{E8FD}"),
    (Page::Dock, "Dock", "\u{E75B}"),
    (Page::Apps, "Dock apps", "\u{E71D}"),
    (Page::Control, "Control Center", "\u{E9E9}"),
    (Page::Notes, "Notifications and popups", "\u{EA8F}"),
    (Page::Search, "Search", "\u{E721}"),
    (Page::Clips, "Clipboard", "\u{E77F}"),
    (Page::Emoji, "Emoji", "\u{E76E}"),
    (Page::Shots, "Screenshots", "\u{E722}"),
    (Page::Tiling, "App windows", "\u{E89F}"),
    (Page::Monitors, "Other monitors", "\u{E7F4}"),
];
/// Headings of the list of pages, and the page each one is above.
const GROUPS: [(Page, &str); 4] = [
    (Page::General, "mac larp"),
    (Page::Looks, "Look"),
    (Page::Bar, "On the screen"),
    (Page::Tiling, "Windows and monitors"),
];
/// Every setting, its symbol and where it is: for the symbols on the cards and for the search.
const ALL: &[(&str, &str, Page)] = &[
    ("Show the dock", "\u{E75B}", Page::Dock),
    ("Icon style", "\u{E771}", Page::Dock),
    ("Icon color", "\u{E790}", Page::Dock),
    ("Use the accent color", "\u{E790}", Page::Dock),
    ("Icon size", "\u{E740}", Page::Dock),
    ("Magnification", "\u{E71E}", Page::Dock),
    ("Magnified size", "\u{E8A3}", Page::Dock),
    ("Space between icons", "\u{E76F}", Page::Dock),
    ("Corner radius", "\u{E71A}", Page::Dock),
    ("Distance from the screen edge", "\u{E74B}", Page::Dock),
    ("Hide the dock", "\u{ED1A}", Page::Dock),
    ("Bounce opening apps", "\u{E768}", Page::Dock),
    ("Minimize into the dock icon", "\u{E73F}", Page::Dock),
    ("Minimize animation", "\u{E768}", Page::Dock),
    ("Show windows on hover", "\u{E7C4}", Page::Dock),
    ("Windows key and a number", "\u{E765}", Page::Dock),
    ("Windows key and T", "\u{E765}", Page::Dock),
    ("Show dots under open apps", "\u{E712}", Page::Dock),
    ("Show names on hover", "\u{E8EC}", Page::Dock),
    ("Show open apps that aren't pinned", "\u{E718}", Page::Dock),
    ("Show the Recycle Bin", "\u{E74D}", Page::Dock),
    ("Show the menu bar", "\u{E90E}", Page::Bar),
    ("Height", "\u{E74A}", Page::Bar),
    ("Text color", "\u{E8D3}", Page::Bar),
    ("App name in lowercase", "\u{E8D2}", Page::Bar),
    ("Logo", "\u{E91B}", Page::Bar),
    ("Logo size", "\u{E91B}", Page::Bar),
    ("White logo", "\u{E793}", Page::Bar),
    ("Hide the menu bar", "\u{ED1A}", Page::Bar),
    ("Show the date", "\u{E787}", Page::Bar),
    ("24-hour time", "\u{E823}", Page::Bar),
    ("Show seconds", "\u{E916}", Page::Bar),
    ("What's playing", "\u{E8D6}", Page::Bar),
    ("Show while paused", "\u{E769}", Page::Bar),
    ("Song name length", "\u{E8D2}", Page::Bar),
    ("Shade behind the bar", "\u{E793}", Page::Bar),
    ("Search icon", "\u{E721}", Page::Bar),
    ("Tray icons", "\u{E71D}", Page::Bar),
    ("Tray icon style", "\u{E771}", Page::Bar),
    ("Tray icon color", "\u{E790}", Page::Bar),
    ("Windows key and B", "\u{E765}", Page::Bar),
    ("Windows key and X", "\u{E765}", Page::Bar),
    ("Network", "\u{E701}", Page::Bar),
    ("Microphone", "\u{E720}", Page::Bar),
    ("Volume", "\u{E767}", Page::Bar),
    ("Battery", "\u{E83F}", Page::Bar),
    ("Battery percentage", "\u{E83F}", Page::Bar),
    ("Dock material", "\u{E75B}", Page::Material),
    ("Menu bar material", "\u{E90E}", Page::Material),
    ("Opacity", "\u{E793}", Page::Material),
    ("Tint", "\u{E790}", Page::Material),
    ("Custom color", "\u{E790}", Page::Material),
    ("Color", "\u{E790}", Page::Material),
    ("Preset", "\u{E771}", Page::Material),
    ("Tint amount", "\u{E793}", Page::Material),
    ("Darken bright wallpapers", "\u{E793}", Page::Material),
    ("Glass tint", "\u{E790}", Page::Material),
    ("Tint color", "\u{E790}", Page::Material),
    ("Tint strength", "\u{E793}", Page::Material),
    ("Blur", "\u{E9CA}", Page::Material),
    ("Show in the menu bar", "\u{E90E}", Page::Control),
    ("Edge lighting", "\u{E706}", Page::Control),
    ("Dim Display brightness", "\u{EC8A}", Page::Control),
    ("Hide Windows' notifications", "\u{ED1A}", Page::Start),
    ("Do Not Disturb in full screen", "\u{E708}", Page::Notes),
    ("Show notification popups", "\u{EA8F}", Page::Notes),
    ("Time on screen", "\u{E823}", Page::Notes),
    ("Show the message", "\u{E8BD}", Page::Notes),
    ("Show over full-screen apps", "\u{E7FC}", Page::Notes),
    ("Test popup", "\u{E768}", Page::Notes),
    ("Replace Windows' Notification Center", "\u{E823}", Page::Start),
    ("Left click on the clock", "\u{E823}", Page::Bar),
    ("Right click on the clock", "\u{E787}", Page::Bar),
    ("Calendar", "\u{E787}", Page::Notes),
    ("Notifications of each app", "\u{E713}", Page::Notes),
    ("Search with a shortcut", "\u{E721}", Page::Start),
    ("Shortcut", "\u{E765}", Page::Search),
    ("Open over full-screen apps", "\u{E7FC}", Page::Search),
    ("All Apps button", "\u{E71D}", Page::Search),
    ("Files and folders", "\u{E8B7}", Page::Search),
    ("Search the web", "\u{E774}", Page::Search),
    ("Run commands", "\u{E756}", Page::Search),
    ("Replace Windows' clipboard history", "\u{E77F}", Page::Clips),
    ("Keep pinned items", "\u{E718}", Page::Clips),
    ("Clear the clipboard history", "\u{E74D}", Page::Clips),
    ("Replace Windows' emoji panel", "\u{E76E}", Page::Emoji),
    ("Skin color", "\u{E771}", Page::Emoji),
    ("Replace Windows' Snipping Tool", "\u{E722}", Page::Shots),
    ("Take part of the screen", "\u{E7A8}", Page::Shots),
    ("Open the screenshot toolbar", "\u{E90F}", Page::Shots),
    ("Take the window in front", "\u{E7C4}", Page::Shots),
    ("Take the whole screen", "\u{E7F4}", Page::Shots),
    ("After a screenshot", "\u{E8C8}", Page::Shots),
    ("Folder for screenshots", "\u{E8B7}", Page::Shots),
    ("Shadow around windows", "\u{E7C4}", Page::Shots),
    ("Show a preview", "\u{E890}", Page::Shots),
    ("Preview stays", "\u{E823}", Page::Shots),
    ("Windows key shows the bar and dock", crate::glyph::WINDOWS, Page::Start),
    ("Replace the volume and brightness popup", "\u{E995}", Page::Start),
    ("Replace Alt + Tab", "\u{E7C4}", Page::Start),
    ("Replace Win + Tab", "\u{E7C4}", Page::Start),
    ("Turn off Win + comma", "\u{E7B3}", Page::Start),
    ("Show windows as", "\u{E8A9}", Page::Tiling),
    ("Show window names", "\u{E8EC}", Page::Tiling),
    ("Minimize all other windows", "\u{E921}", Page::Tiling),
    ("Open from a corner", "\u{E7C2}", Page::Tiling),
    ("Use mac larp on other monitors", "\u{E7F4}", Page::Monitors),
    ("Menu bar on other monitors", "\u{E90E}", Page::Monitors),
    ("Hide the menu bar", "\u{ED1A}", Page::Monitors),
    ("App name on each monitor", "\u{E700}", Page::Monitors),
    ("Control Center on other monitors", "\u{E9E9}", Page::Monitors),
    ("What's playing", "\u{E8D6}", Page::Monitors),
    ("Search icon", "\u{E721}", Page::Monitors),
    ("Tray icons", "\u{E71D}", Page::Monitors),
    ("Network", "\u{E701}", Page::Monitors),
    ("Microphone", "\u{E720}", Page::Monitors),
    ("Volume", "\u{E767}", Page::Monitors),
    ("Battery", "\u{E83F}", Page::Monitors),
    ("Dock on other monitors", "\u{E75B}", Page::Monitors),
    ("Hide the dock", "\u{ED1A}", Page::Monitors),
    ("Show my menus", "\u{E8FD}", Page::Menus),
    ("Monitor for my menus", "\u{E7F4}", Page::Menus),
    ("Preset", "\u{E71D}", Page::Menus),
    ("Theme", "\u{E793}", Page::Looks),
    ("Accent color", "\u{E790}", Page::Looks),
    ("Your color", "\u{E790}", Page::Looks),
    ("Animation speed", "\u{EC4A}", Page::Looks),
    ("Text size", "\u{E8D2}", Page::Looks),
    ("Panels and popups", "\u{E740}", Page::Looks),
    ("Window previews", "\u{E7C4}", Page::Looks),
    ("Reduce motion", "\u{E7AD}", Page::Looks),
    ("Size of this window", "\u{E740}", Page::General),
    ("Hide the Windows taskbar", "\u{E75B}", Page::Start),
    ("Open at login", "\u{E7E8}", Page::General),
    ("Run as administrator", "\u{E7EF}", Page::General),
    ("Version", "\u{E777}", Page::General),
    ("Replace Quick Settings", "\u{E9E9}", Page::Start),
    ("All of these", "\u{ECA5}", Page::Start),
    ("Round corners and a gap", "\u{E922}", Page::Tiling),
    ("Shadow behind windows", "\u{E7C4}", Page::Tiling),
    ("Tile windows side by side", "\u{E89F}", Page::Start),
    ("Windows key and arrows", "\u{E765}", Page::Tiling),
    ("Windows key and Z", "\u{E765}", Page::Tiling),
    ("Drag to an edge", "\u{E7C2}", Page::Tiling),
    ("Preview where it lands", "\u{E890}", Page::Tiling),
    ("Suggest a second window", "\u{E8A9}", Page::Tiling),
    ("Gap around windows", "\u{E922}", Page::Tiling),
    ("Check for updates automatically", "\u{E774}", Page::General),
    ("Detailed log", "\u{E9D9}", Page::General),
    ("Log", "\u{E8A5}", Page::General),
    ("Restore default settings", "\u{E777}", Page::General),
];
const SIZE: (f64, f64) = (1000.0, 700.0);
/// Width of the navigation pane, and the gap beside the page.
const NAV: f32 = 264.0;
const SIDE: f32 = 36.0;
const TITLE: f32 = 44.0;
const BADGE: f32 = 20.0;

/// The app's own icon, `px` pixels large.
fn badge(px: u32) -> Option<egui::ColorImage> {
    let i = image::load_from_memory(include_bytes!("../assets/maclarp.png")).ok()?;
    let i = i
        .resize_exact(px, px, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([px as usize; 2], i.as_raw()))
}

/// Scale of the window, never too large for a screen of `w` x `h` px.
pub fn zoom(cfg: &Config, dpi: f64, w: f64, h: f64) -> f32 {
    cfg.text
        .settings
        .min(((w / SIZE.0).min(h / SIZE.1) / dpi * 0.94) as f32)
}
pub fn size(zoom: f32, dpi: f64) -> winit::dpi::PhysicalSize<i32> {
    winit::dpi::LogicalSize::new(SIZE.0 * zoom as f64, SIZE.1 * zoom as f64).to_physical(dpi)
}

pub struct Settings {
    pub window: Arc<Window>,
    surface: UiSurface,
    pub ctx: egui::Context,
    state: egui_winit::State,
    page: Page,
    search: String,
    held: Option<Held>,
    menus: menus::State,
    /// What is typed into the search of the navigation pane.
    wanted: String,
    /// The softened wallpaper behind the window (Windows' Mica), and what it was made from.
    mica: Option<(usize, bool, TextureHandle, Vec<Color32>)>,
    /// Our own icon beside the title, and how many pixels large it is.
    badge: Option<(u32, TextureHandle)>,
    /// Puts the cursor in the search box of a page that was just opened.
    focus: bool,
    login: bool,
    /// Windows starts us late.
    late: bool,
    /// It was switched, and Windows may still be asking for permission.
    asked: bool,
    textures: HashMap<String, TextureHandle>,
    pub next: std::time::Instant,
    pub closed: bool,
    /// The size chosen, the scale of the monitor and the one the window was told.
    zoom: (f32, f64, f64),
    opened: std::time::Instant,
}

/// Windows 11's colours.
struct Theming {
    dark: bool,
    accent: Color32,
    on_accent: Color32,
    /// The window behind the cards.
    base: Color32,
}
impl Theming {
    fn new(dark: bool) -> Self {
        let accent = crate::accent::on(dark);
        Self {
            dark,
            accent,
            on_accent: if dark { Color32::BLACK } else { Color32::WHITE },
            base: Color32::from_gray(if dark { 32 } else { 243 }),
        }
    }
    /// What the box of a drop-down is filled with.
    fn field(&self) -> Color32 {
        Color32::from_white_alpha(if self.dark { 16 } else { 179 })
    }
    fn pick(&self, d: u8, l: u8) -> Color32 {
        Color32::from_gray(if self.dark { d } else { l })
    }
    /// White over dark, black over light.
    fn over(&self, d: u8, l: u8) -> Color32 {
        if self.dark {
            Color32::from_white_alpha(d)
        } else {
            Color32::from_black_alpha(l)
        }
    }
    fn card(&self) -> Color32 {
        Color32::from_white_alpha(if self.dark { 13 } else { 179 })
    }
    fn line(&self) -> Color32 {
        Color32::from_black_alpha(if self.dark { 40 } else { 15 })
    }
    fn ink(&self) -> Color32 {
        self.over(255, 228)
    }
    fn faint(&self) -> Color32 {
        self.over(200, 155)
    }
}

/// A control on its way with the pointer, which holds it at `grab`. `old` if it was in the Control Center before.
struct Held {
    what: Control,
    grab: egui::Vec2,
    old: bool,
}
/// How round a control of this size is.
fn round(r: egui::Rect) -> f32 {
    if r.height() > control::CELL + 1.0 {
        24.0
    } else if r.width() > control::CELL * 3.0 {
        22.0
    } else {
        r.height() / 2.0
    }
}

impl Settings {
    pub fn new(gpu: &Gpu, window: Arc<Window>, zoom: f32) -> Self {
        let ctx = gpu::context();
        ctx.options_mut(|o| {
            o.zoom_factor = zoom;
            o.zoom_with_keyboard = false;
        });
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        Self {
            surface: UiSurface::new(gpu, window.clone(), false),
            window,
            ctx,
            state,
            page: Page::General,
            search: String::new(),
            wanted: String::new(),
            mica: None,
            badge: None,
            held: None,
            menus: Default::default(),
            focus: false,
            login: crate::login::on(),
            late: crate::login::late(),
            asked: false,
            textures: HashMap::new(),
            next: std::time::Instant::now(),
            closed: false,
            zoom: (0.0, 0.0, 0.0),
            opened: std::time::Instant::now(),
        }
    }
    pub fn forget_icons(&mut self) {
        self.textures.clear();
        self.ctx.request_repaint();
        self.next = std::time::Instant::now();
    }
    /// An app has another icon than before.
    pub fn new_icon(&mut self, id: &str) {
        self.textures.remove(id);
    }
    /// Draws it again, at the size it is to have now.
    pub fn again(&mut self) {
        self.ctx.request_repaint();
        self.next = std::time::Instant::now();
    }
    pub fn show_controls(&mut self) {
        self.page = Page::Control;
        self.ctx.request_repaint();
        self.next = std::time::Instant::now();
    }
    pub fn event(&mut self, e: &winit::event::WindowEvent) {
        let Some(e) = &win::pretend_event(&self.window, e) else {
            return;
        };
        if matches!(e, winit::event::WindowEvent::Moved(_)) {
            self.ctx.request_repaint();
            self.next = std::time::Instant::now();
        }
        if self.state.on_window_event(&self.window, e).repaint {
            self.next = std::time::Instant::now();
        }
    }

    /// What takes text that is pasted.
    pub fn takes(&mut self) -> &mut egui_winit::State {
        self.ctx.request_repaint();
        self.next = std::time::Instant::now();
        &mut self.state
    }

    /// Follows the text size setting: the window grows from its middle and stays on its screen.
    fn rescale(&mut self, cfg: &Config) {
        // What egui goes by is what the window was told, which may be out of date.
        let (m, told) = (win::spot_under(&self.window), self.window.scale_factor());
        let (at, room, dpi) = (m.rect, (m.rect.2 - m.rect.0, m.rect.3 - m.rect.1), m.scale as f64);
        let z = zoom(cfg, dpi, room.0 as f64, room.1 as f64);
        if (z, dpi, told) == self.zoom {
            return;
        }
        self.zoom = (z, dpi, told);
        self.ctx.options_mut(|o| o.zoom_factor = z * (dpi / told) as f32);
        self.ctx.request_repaint();
        let (old, new) = (self.window.outer_size(), size(z, dpi));
        if (old.width as i32 - new.width).abs() < 3 && (old.height as i32 - new.height).abs() < 3 {
            return;
        }
        let place = |p: i32, old: u32, new: i32, from: i32, room: i32| {
            (p + (old as i32 - new) / 2).min(from + room - new).max(from)
        };
        let p = self.window.outer_position().unwrap_or_default();
        let _ = self.window.request_inner_size(new);
        self.window.set_outer_position(winit::dpi::PhysicalPosition::new(
            place(p.x, old.width, new.width, at.0 + win::AWAY, room.0),
            place(p.y, old.height, new.height, at.1, room.1),
        ));
    }

    pub fn draw(&mut self, gpu: &Gpu, sh: &mut Shared) {
        self.rescale(&sh.cfg);
        let s = self.window.inner_size();
        if s.width == 0 || s.height == 0 {
            return;
        }
        self.surface.resize(gpu, s.width, s.height);
        let mut look = Theming::new(sh.dark());
        self.soften(sh, look.dark);
        // The colour behind the right side of the window, where the drop-downs are.
        if let (Some(m), Ok(p)) = (&self.mica, self.window.outer_position()) {
            let (s, z) = (win::screen(), self.window.inner_size());
            let part = |at: i32, size: u32, k: f32, from: i32, to: i32, n: usize| {
                (((at - from) as f32 + size as f32 * k) / (to - from).max(1) as f32 * n as f32)
                    .clamp(0.0, n as f32 - 1.0) as usize
            };
            look.base = m.3[part(p.y, z.height, 0.35, s.top, s.bottom, 54) * 96
                + part(p.x - win::AWAY, z.width, 0.86, s.left, s.right, 96)];
        }
        self.ctx.set_theme(if look.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        self.ctx.global_style_mut(|st| style(st, &look));
        let input = self.state.take_egui_input(&self.window);
        let ctx = self.ctx.clone();
        let out = ctx.run_ui(input, |ui| self.ui(ui, sh, &look));
        self.state
            .handle_platform_output(&self.window, out.platform_output.clone());
        let wait = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(std::time::Duration::from_secs(1), |v| v.repaint_delay)
            .min(std::time::Duration::from_secs(1));
        self.next = std::time::Instant::now() + wait;
        let bg = look.pick(32, 243).r() as f64 / 255.0;
        let ok = self.surface.paint(gpu, &ctx, out, |enc, v| {
            drop(gpu::pass(
                enc,
                v,
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: bg,
                    g: bg,
                    b: bg,
                    a: 1.0,
                }),
            ))
        });
        if !ok {
            self.next = std::time::Instant::now() + std::time::Duration::from_millis(50);
        }
    }

    /// Mica: the desktop picture, blurred until only its colours are left, under a thick tint.
    fn soften(&mut self, sh: &Shared, dark: bool) {
        let Some(w) = &sh.wallpaper else { return };
        let from = Arc::as_ptr(w) as usize;
        if self.mica.as_ref().is_some_and(|m| (m.0, m.1) == (from, dark)) {
            return;
        }
        let small = image::imageops::blur(&image::imageops::thumbnail(&**w, 96, 54), 7.0);
        let base = if dark { 32.0 } else { 243.0 };
        let px = small
            .pixels()
            .map(|p| {
                let [r, g, b, _] = p.0.map(|c| (base * 0.84 + c as f32 * 0.16) as u8);
                Color32::from_rgb(r, g, b)
            })
            .collect::<Vec<_>>();
        self.mica = Some((
            from,
            dark,
            self.ctx.load_texture(
                "mica",
                egui::ColorImage::new([96, 54], px.clone()),
                egui::TextureOptions::LINEAR,
            ),
            px,
        ));
    }

    /// Shows a page, by its place in the list; returns its name.
    #[cfg(feature = "offscreen")]
    pub fn turn_to(&mut self, n: usize) -> Option<&'static str> {
        let (page, name, _) = PAGES.get(n)?;
        self.go(*page);
        self.next = std::time::Instant::now();
        Some(name)
    }
    fn go(&mut self, page: Page) {
        if self.page != page {
            self.held = None;
            self.menus.leave();
            self.search.clear();
            self.focus = page == Page::Apps;
        }
        self.page = page;
    }

    fn ui(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming) {
        let full = ui.max_rect();
        if let (Some((_, _, t, _)), Ok(p)) = (&self.mica, self.window.outer_position()) {
            let (s, z) = (win::screen(), self.window.inner_size());
            let (w, h) = ((s.right - s.left) as f32, (s.bottom - s.top) as f32);
            let at = pos2((p.x - win::AWAY - s.left) as f32 / w, (p.y - s.top) as f32 / h);
            ui.painter().image(
                t.id(),
                full,
                egui::Rect::from_min_size(at, vec2(z.width as f32 / w, z.height as f32 / h)),
                Color32::WHITE,
            );
        }
        // The window draws its own title bar: any empty part of it moves the window.
        let top = egui::Rect::from_min_size(full.min, vec2(full.width(), TITLE));
        if ui
            .interact(top, ui.scope_id().with("drag"), Sense::drag())
            .drag_started()
        {
            let _ = self.window.drag_window();
        }
        let logo = pos2(full.left() + 26.0, top.center().y);
        let px = (BADGE * ui.ctx().pixels_per_point()).round() as u32;
        if self.badge.as_ref().is_none_or(|b| b.0 != px) {
            self.badge = badge(px).map(|i| (px, ui.ctx().load_texture("badge", i, egui::TextureOptions::LINEAR)));
        }
        if let Some((_, t)) = &self.badge {
            ui.painter().image(
                t.id(),
                egui::Rect::from_center_size(logo, vec2(BADGE, BADGE)),
                egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        ui.painter().text(
            logo + vec2(20.0, 0.0),
            Align2::LEFT_CENTER,
            "mac larp",
            gpu::font(12.5),
            look.ink(),
        );
        for (i, (glyph, name)) in [("\u{E8BB}", "Close"), ("\u{E921}", "Minimize")]
            .into_iter()
            .enumerate()
        {
            let r = egui::Rect::from_min_size(pos2(full.right() - 46.0 * (i + 1) as f32, full.top()), vec2(46.0, 32.0));
            let b = ui.interact(r, ui.scope_id().with(name), Sense::click());
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if b.hovered() {
                ui.painter().rect_filled(
                    r,
                    0.0,
                    if i == 0 {
                        Color32::from_rgb(196, 43, 28)
                    } else {
                        look.over(6, 6)
                    },
                );
            }
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                glyph,
                gpu::icons(10.0),
                if b.hovered() && i == 0 {
                    Color32::WHITE
                } else {
                    look.ink()
                },
            );
            if b.clicked() {
                if i == 0 {
                    self.closed = true
                } else {
                    self.window.set_minimized(true)
                }
            }
        }

        // Navigation: a search over all settings, and the pages, or what was found instead of them.
        let nav = egui::Rect::from_min_max(
            full.min + vec2(12.0, TITLE + 4.0),
            pos2(full.left() + NAV, full.bottom()),
        );
        let mut box_ui = ui.new_child(egui::UiBuilder::new().max_rect(nav).id_salt("find"));
        find(
            &mut box_ui,
            &mut self.wanted,
            &mut false,
            "Find a setting",
            nav.width(),
            look,
        );
        let entry = |ui: &mut Ui, y: f32, tall: f32, name: &str, id: usize, on: bool| {
            let r = egui::Rect::from_min_size(pos2(nav.left(), y), vec2(nav.width(), tall));
            let resp = ui.interact(r, ui.scope_id().with(("nav", id)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
            if on || resp.hovered() {
                ui.painter()
                    .rect_filled(r, 4.0, look.over(if on { 11 } else { 6 }, if on { 11 } else { 6 }));
            }
            if resp.gained_focus() {
                resp.scroll_to_me(None);
            }
            if resp.has_focus() {
                ui.painter()
                    .rect_stroke(r, 4.0, Stroke::new(2.0, look.ink()), egui::StrokeKind::Inside);
            }
            (r, resp.clicked())
        };
        let q = self.wanted.trim().to_lowercase();
        let mut go = None;
        let pages = egui::Rect::from_min_max(pos2(nav.left(), nav.top() + 48.0), nav.max);
        let mut pages = ui.new_child(egui::UiBuilder::new().max_rect(pages).id_salt("pages"));
        // In a small window there isn't room for all of them.
        let list = egui::ScrollArea::vertical()
            .id_salt(q.is_empty())
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        list.show(&mut pages, |ui| {
            let top = ui.max_rect().top();
            let mut y = top + 4.0;
            if q.is_empty() {
                for (i, (page, name, glyph)) in PAGES.into_iter().enumerate() {
                    let on = self.page == page;
                    if let Some((_, group)) = GROUPS.iter().find(|g| g.0 == page) {
                        if i > 0 {
                            y += 10.0;
                        }
                        ui.painter().text(
                            pos2(nav.left() + 12.0, y + 12.0),
                            Align2::LEFT_CENTER,
                            *group,
                            gpu::bold(12.0),
                            look.faint(),
                        );
                        y += 28.0;
                    }
                    let (r, clicked) = entry(ui, y, 36.0, name, i, on);
                    let grow = ui
                        .ctx()
                        .animate_bool_with_time(ui.scope_id().with(("bar", i)), on, 0.15);
                    if grow > 0.0 {
                        ui.painter().rect_filled(
                            egui::Rect::from_center_size(pos2(r.left() + 1.5, r.center().y), vec2(3.0, 16.0 * grow)),
                            1.5,
                            look.accent,
                        );
                    }
                    ui.painter().text(
                        pos2(r.left() + 24.0, r.center().y),
                        Align2::CENTER_CENTER,
                        glyph,
                        gpu::icons(16.0),
                        look.ink(),
                    );
                    ui.painter().text(
                        pos2(r.left() + 46.0, r.center().y),
                        Align2::LEFT_CENTER,
                        name,
                        gpu::font(14.0),
                        look.ink(),
                    );
                    if page == Page::General && crate::update::found() {
                        let t = (!sh.cfg.reduce_motion).then(|| {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
                            self.opened.elapsed().as_secs_f32()
                        });
                        crate::update::dot(ui.painter(), pos2(r.right() - 16.0, r.center().y), 1.0, look.accent, t);
                    }
                    if clicked {
                        go = Some(page);
                    }
                    y += 40.0;
                }
            } else {
                let found = matching(&q);
                if found.is_empty() {
                    ui.painter().text(
                        pos2(nav.left() + 12.0, y + 12.0),
                        Align2::LEFT_CENTER,
                        "Nothing found",
                        gpu::font(13.0),
                        look.faint(),
                    );
                }
                for (i, (name, glyph, page)) in found.into_iter().take(11).enumerate() {
                    let (r, clicked) = entry(ui, y, 48.0, name, 100 + i, false);
                    let under = PAGES.iter().find(|p| p.0 == *page).map_or("", |p| p.1);
                    symbol(
                        ui.painter(),
                        pos2(r.left() + 24.0, r.center().y),
                        glyph,
                        16.0,
                        look.ink(),
                    );
                    ui.painter().with_clip_rect(r).text(
                        pos2(r.left() + 46.0, r.center().y - 8.5),
                        Align2::LEFT_CENTER,
                        *name,
                        gpu::font(13.5),
                        look.ink(),
                    );
                    ui.painter().text(
                        pos2(r.left() + 46.0, r.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        under,
                        gpu::font(12.0),
                        look.faint(),
                    );
                    if clicked {
                        go = Some(*page);
                        aim(ui.ctx(), name);
                    }
                    y += 50.0;
                }
            }
            ui.allocate_space(vec2(nav.width(), y - top + 8.0));
        });
        if let Some(p) = go {
            self.go(p);
            self.wanted.clear();
        }

        let title = PAGES.iter().find(|p| p.0 == self.page).map_or("", |p| p.1);
        let left = full.left() + NAV + SIDE;
        ui.painter().text(
            pos2(left - 1.0, full.top() + TITLE + 25.0),
            Align2::LEFT_CENTER,
            title,
            gpu::bold(28.0),
            look.ink(),
        );
        let wide = full.right() - left - SIDE;
        let body = egui::Rect::from_min_max(
            pos2(left, full.top() + TITLE + 58.0),
            pos2(full.right() - 10.0, full.bottom()),
        );
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(title));
        // Stays in place while the list under it scrolls.
        if self.page == Page::Apps {
            find(&mut body, &mut self.search, &mut self.focus, "Search apps", wide, look);
        }
        egui::ScrollArea::vertical()
            .id_salt(self.search.is_empty())
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut body, |ui| {
                ui.set_width(wide);
                match self.page {
                    Page::Dock => dock(ui, sh, look),
                    Page::Material => material(ui, sh, look),
                    Page::Bar => bar(ui, sh, look, crate::handle(&self.window)),
                    Page::Menus => self.own_menus(ui, sh, look),
                    Page::Control => self.control(ui, sh, look),
                    Page::Notes => notes(ui, sh, look),
                    Page::Search => search(ui, sh, look),
                    Page::Clips => clipboard(ui, sh, look),
                    Page::Emoji => emoji(ui, sh, look),
                    Page::Shots => shots(ui, sh, look, crate::handle(&self.window)),
                    Page::Start => start(ui, sh, look),
                    Page::Tiling => tiling(ui, sh, look),
                    Page::Apps => self.apps(ui, sh, look),
                    Page::General => self.general(ui, sh, look),
                    Page::Looks => looks(ui, sh, look),
                    Page::Monitors => monitors(ui, sh, look),
                }
                ui.add_space(24.0);
            });
    }

    fn texture(&mut self, ctx: &egui::Context, sh: &mut Shared, id: &str) -> Option<egui::TextureId> {
        if !self.textures.contains_key(id)
            && let Some(i) = sh.icon(id)
        {
            let mut img = (*i.art[0]).clone();
            // There is no real glass in this window, so a hint of white stands in for it.
            if let Some(g) = &i.glass {
                img = egui::ColorImage::new(
                    img.resolution(),
                    img.pixels()
                        .iter()
                        .zip(g[0].pixels())
                        .map(|(p, g)| Color32::from_white_alpha(g.0[3] / 4).blend(*p))
                        .collect(),
                );
            }
            self.textures
                .insert(id.into(), ctx.load_texture(id, img, egui::TextureOptions::LINEAR));
        }
        self.textures.get(id).map(|t| t.id())
    }
    fn icon(&mut self, ui: &mut Ui, sh: &mut Shared, id: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        if ui.is_rect_visible(r) {
            let p = ui.painter().clone();
            self.app_icon(&p, sh, id, r);
        }
    }
    fn app_icon(&mut self, p: &egui::Painter, sh: &mut Shared, id: &str, r: egui::Rect) {
        let t = self.texture(p.ctx(), sh, id);
        // Clear artwork is white, so it needs something behind it here.
        if t.is_none() || sh.cfg.dock.look.glass() {
            p.rect_filled(r, r.width() * 0.23, Color32::from_gray(112));
        }
        // Glass tiles leave room around them for the dock's own drawing.
        let r = if sh.cfg.dock.art() == crate::config::Art::MacGlass {
            r.scale_from_center(crate::clear::BLEED)
        } else {
            r
        };
        if let Some(t) = t {
            p.image(
                t,
                r,
                egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                sh.cfg.dock.colour(),
            );
        }
    }

    fn apps(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming) {
        let q = self.search.to_lowercase();
        let pins = sh.pins().to_vec();
        let mut new = pins.clone();
        let shown: Vec<usize> = (0..pins.len()).filter(|&i| rank(&pins[i].name, &q).is_some()).collect();
        if q.is_empty() || !shown.is_empty() {
            card(ui, look, "In the dock", |ui| {
                if pins.is_empty() {
                    row(ui, look, "No apps yet", "Add some from the list below", |_| {});
                }
                for &i in &shown {
                    let p = &pins[i];
                    list(ui, look, |ui| {
                        self.icon(ui, sh, &p.id);
                        ui.add_space(4.0);
                        ui.label(RichText::new(&p.name).color(look.ink()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if small(ui, "\u{E711}", "Remove", true) {
                                new.remove(i);
                            }
                            // Moving makes no sense while most of the list is out of sight.
                            if !q.is_empty() {
                                return;
                            }
                            if small(ui, "\u{E70D}", "Move down", i + 1 < pins.len()) {
                                new.swap(i, i + 1);
                            }
                            if small(ui, "\u{E70E}", "Move up", i > 0) {
                                new.swap(i, i - 1);
                            }
                        });
                    });
                }
            });
        }
        if new != pins {
            sh.cfg.pins = Some(new);
        }
        let mut found: Vec<_> = sh
            .apps
            .iter()
            .filter(|a| !sh.pins().iter().any(|p| p.id == a.id))
            .filter_map(|a| Some((rank(&a.name, &q)?, a.clone())))
            .collect();
        found.sort_by_key(|f| f.0);
        if found.is_empty() && !shown.is_empty() {
            return;
        }
        card(ui, look, "Add an app", |ui| {
            if found.is_empty() {
                row(ui, look, "Nothing found", "", |_| {});
            }
            for (_, a) in &found {
                list(ui, look, |ui| {
                    self.icon(ui, sh, &a.id);
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(RichText::new(&a.name).color(look.ink())).truncate());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small(ui, "\u{E710}", "Add to Dock", true) {
                            sh.cfg.pins.get_or_insert_default().push(Pin {
                                id: a.id.clone(),
                                name: a.name.clone(),
                            });
                        }
                    });
                });
            }
        });
        caption(
            ui,
            look,
            "You can also drag a program or shortcut onto the dock, and drag icons along it to reorder them.",
        );
    }

    /// The Control Center as it is, to move controls around in, beside everything that can go into it.
    fn control(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming) {
        const PAD: f32 = 18.0;
        const TALL: f32 = 478.0;
        let items = sh.cfg.control.items.clone();
        let mut new = items.clone();
        heading(ui, look, "Controls");
        caption(
            ui,
            look,
            "Drag controls in, out or into another order. The left side is what your Control Center looks like.",
        );
        let full = ui.available_rect_before_wrap();
        let mouse = ui.input(|i| i.pointer.latest_pos()).unwrap_or_default();

        // While one is held, the others make room for it where it would land.
        let mut shown = items.clone();
        let rows = |v: &[Control]| (control::pack(v).1 as f32 * (control::CELL + control::GAP) - control::GAP).max(0.0);
        let mut pane = egui::Rect::from_min_size(
            full.min,
            vec2(control::WIDE + 2.0 * PAD, (rows(&items) + 2.0 * PAD).max(TALL)),
        );
        let origin = pane.min + vec2(PAD, PAD);
        let mut inside = false;
        if let Some(h) = &self.held {
            shown.retain(|c| *c != h.what);
            inside = pane.expand2(vec2(8.0, 60.0)).contains(mouse);
            if inside {
                shown.insert(
                    control::nearest(
                        &shown,
                        &h.what,
                        (mouse - h.grab + control::spot(&h.what, (0, 0)).size() / 2.0 - origin).to_pos2(),
                    ),
                    h.what.clone(),
                );
            }
            pane.max.y = pane.max.y.max(origin.y + rows(&shown) + PAD);
        }
        let side = egui::Rect::from_min_max(
            pos2(pane.right() + 16.0, pane.top()),
            pos2(full.left() + ui.available_width(), pane.bottom()),
        );
        let held = self.held.as_ref().map(|h| h.what.clone());
        for (r, on) in [(pane, held.is_some() && inside), (side, held.is_some() && !inside)] {
            ui.painter().rect(
                r,
                8.0,
                look.card(),
                Stroke::new(if on { 2.0 } else { 1.0 }, if on { look.accent } else { look.line() }),
                egui::StrokeKind::Inside,
            );
        }

        if shown.is_empty() {
            ui.painter().text(
                pane.center(),
                Align2::CENTER_CENTER,
                "Drag a control here",
                gpu::font(14.0),
                look.faint(),
            );
        }
        for (i, (c, at)) in shown.iter().zip(control::pack(&shown).0).enumerate() {
            let id = ui.scope_id().with(("tile", format!("{c:?}")));
            let to = control::spot(c, at);
            let slide = |k: &str, v: f32| {
                ui.ctx()
                    .animate_value_with_time(id.with(k), v, if sh.cfg.reduce_motion { 0.0 } else { 0.14 })
            };
            let r = egui::Rect::from_min_size(origin + vec2(slide("x", to.left()), slide("y", to.top())), to.size());
            if held.as_ref() == Some(c) {
                ui.painter().rect_stroke(
                    to.translate(origin.to_vec2()),
                    round(to),
                    Stroke::new(1.5, look.accent),
                    egui::StrokeKind::Inside,
                );
                continue;
            }
            let resp = ui.interact(r, id, Sense::click_and_drag());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("{}, {} of {}", c.info().0, i + 1, shown.len()),
                )
            });
            let p = ui.painter().clone();
            self.face(&p, sh, c, r, look, resp.hovered());
            if resp.has_focus() {
                p.rect_stroke(
                    r.expand(2.0),
                    round(r) + 2.0,
                    Stroke::new(2.0, look.ink()),
                    egui::StrokeKind::Outside,
                );
            }
            if resp.drag_started() {
                self.held = Some(Held {
                    what: c.clone(),
                    grab: ui.input(|i| i.pointer.press_origin()).unwrap_or(mouse) - r.min,
                    old: true,
                });
            }
            if resp.clicked() {
                resp.request_focus();
            }
            // By keyboard: the arrows move it and Delete takes it out.
            if resp.has_focus() && self.held.is_none() {
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        id,
                        egui::EventFilter {
                            horizontal_arrows: true,
                            ..Default::default()
                        },
                    )
                });
                let (l, r, x) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::ArrowLeft),
                        i.key_pressed(egui::Key::ArrowRight),
                        i.key_pressed(egui::Key::Delete),
                    )
                });
                if x {
                    new.remove(i);
                } else if l && i > 0 {
                    new.swap(i, i - 1);
                } else if r && i + 1 < items.len() {
                    new.swap(i, i + 1);
                }
            }
            let at = r.min
                + if r.height() > r.width() - 1.0 && r.width() <= control::CELL {
                    vec2(7.0, 7.0)
                } else {
                    vec2(9.0, 7.0)
                };
            let cross = egui::Rect::from_center_size(at, vec2(20.0, 20.0));
            if self.held.is_none() && r.union(cross).contains(mouse) && ui.rect_contains_pointer(pane) {
                let b = ui.interact(cross, id.with("out"), Sense::click());
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Remove {}", c.info().0)));
                p.circle(
                    at,
                    9.5,
                    if b.hovered() {
                        Color32::from_rgb(196, 43, 28)
                    } else {
                        look.pick(92, 255)
                    },
                    Stroke::new(1.0, look.over(40, 50)),
                );
                p.text(
                    at,
                    Align2::CENTER_CENTER,
                    "\u{E738}",
                    gpu::icons(9.0),
                    if b.hovered() { Color32::WHITE } else { look.ink() },
                );
                if b.clicked() {
                    new.retain(|n| n != c);
                }
            }
        }

        // Everything that isn't in it yet. Apps only while searching, or the few controls would get lost among them.
        let mut area = ui.new_child(egui::UiBuilder::new().max_rect(side.shrink(12.0)).id_salt("side"));
        let wide = area.available_width();
        find(
            &mut area,
            &mut self.search,
            &mut false,
            "Search controls and apps",
            wide,
            look,
        );
        let q = self.search.trim().to_lowercase();
        let apps = sh.apps.iter().filter(|_| !q.is_empty()).map(|a| {
            Control::App(Pin {
                id: a.id.clone(),
                name: a.name.clone(),
            })
        });
        let found: Vec<_> = Control::ALL
            .into_iter()
            .chain(apps)
            .filter(|c| (q.is_empty() || rank(c.info().0, &q).is_some()) && !items.contains(c))
            .collect();
        if let (Some(h), false) = (&self.held, inside)
            && h.old
        {
            area.painter().text(
                side.center_top() + vec2(0.0, 78.0),
                Align2::CENTER_CENTER,
                "Drop here to remove",
                gpu::font(14.0),
                look.ink(),
            );
        } else {
            if found.is_empty() {
                area.painter().text(
                    side.center(),
                    Align2::CENTER_CENTER,
                    if q.is_empty() {
                        "Every control is in use.\nSearch to add an app."
                    } else {
                        "Nothing found"
                    },
                    gpu::font(13.0),
                    look.faint(),
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("found")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(&mut area, |ui| {
                    const EACH: egui::Vec2 = vec2(100.0, 90.0);
                    let across = ((ui.available_width() / EACH.x) as usize).max(1);
                    let step = ui.available_width() / across as f32;
                    let (all, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), found.len().div_ceil(across) as f32 * EACH.y),
                        Sense::hover(),
                    );
                    for (i, c) in found.iter().enumerate() {
                        let r = egui::Rect::from_min_size(
                            all.min + vec2((i % across) as f32 * step, (i / across) as f32 * EACH.y),
                            vec2(step, EACH.y),
                        );
                        if !ui.is_rect_visible(r) {
                            continue;
                        }
                        let resp = ui.interact(
                            r.shrink(2.0),
                            ui.scope_id().with(format!("{c:?}")),
                            Sense::click_and_drag(),
                        );
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Add {}", c.info().0))
                        });
                        let p = ui.painter().clone();
                        if held.as_ref() == Some(c) {
                            continue;
                        }
                        if resp.hovered() || resp.has_focus() {
                            p.rect_filled(r.shrink(2.0), 6.0, look.over(6, 6));
                        }
                        let k = egui::Rect::from_center_size(pos2(r.center().x, r.top() + 32.0), vec2(44.0, 44.0));
                        p.circle_filled(k.center(), 22.0, look.over(28, 16));
                        if let Control::App(a) = c {
                            self.app_icon(&p, sh, &a.id, k.shrink(8.0));
                        } else {
                            crate::glyph::icon(&p, k.center(), c.info().1, 18.0, look.ink());
                        }
                        let mut job = egui::text::LayoutJob::single_section(
                            c.info().0.into(),
                            egui::TextFormat::simple(gpu::font(11.5), look.ink()),
                        );
                        (job.wrap.max_width, job.wrap.max_rows, job.halign) = (step - 10.0, 2, Align::Center);
                        p.galley(pos2(r.center().x, r.top() + 58.0), p.layout_job(job), look.ink());
                        if resp.hovered() {
                            let at = k.right_top() + vec2(-4.0, 5.0);
                            p.circle_filled(at, 8.5, look.accent);
                            p.text(at, Align2::CENTER_CENTER, "\u{E710}", gpu::icons(9.0), look.on_accent);
                        }
                        if resp.clicked() {
                            new.push(c.clone());
                        }
                        // Held by its middle, since it is another size here.
                        if resp.drag_started() {
                            self.held = Some(Held {
                                what: c.clone(),
                                grab: control::spot(c, (0, 0)).size() / 2.0,
                                old: false,
                            });
                        }
                    }
                });
        }

        if let Some(h) = self.held.take() {
            let (down, stop) = ui.input(|i| (i.pointer.primary_down(), i.key_pressed(egui::Key::Escape)));
            if stop {
            } else if down {
                let r = egui::Rect::from_min_size(mouse - h.grab, control::spot(&h.what, (0, 0)).size());
                let p = ui
                    .ctx()
                    .layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("held")));
                p.add(
                    egui::epaint::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    }
                    .as_shape(r, CornerRadius::same(round(r) as u8)),
                );
                p.rect_filled(r, round(r), look.base);
                self.face(&p, sh, &h.what, r, look, true);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                ui.ctx().request_repaint();
                self.held = Some(h);
            } else if inside {
                new = shown;
            } else {
                new.retain(|c| *c != h.what);
            }
        }
        if new != items {
            sh.cfg.control.items = new;
        }
        ui.allocate_rect(
            egui::Rect::from_min_max(full.min, pos2(side.right(), pane.bottom())),
            Sense::hover(),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    items != ControlCfg::default().items,
                    egui::Button::new("Restore default controls").min_size(vec2(90.0, 32.0)),
                )
                .clicked()
            {
                sh.cfg.control.items = ControlCfg::default().items;
            }
            ui.label(
                RichText::new("Search on the right to add any installed app.")
                    .color(look.faint())
                    .size(12.0),
            );
        });
        ui.add_space(14.0);
        card(ui, look, "Panel", |ui| {
            let c = &mut sh.cfg.control;
            toggle(ui, look, "Show in the menu bar", "", &mut c.enabled);
            toggle(
                ui,
                look,
                "Edge lighting",
                "Light along the edges of each control",
                &mut c.edge,
            );
        });
        card(ui, look, "Dim Display", |ui| {
            let c = &mut sh.cfg.control;
            row(
                ui,
                look,
                "Dim Display brightness",
                "Press the button again to go back",
                |ui| {
                    combo(
                        ui,
                        look,
                        &mut c.dim,
                        &[
                            (0, "0%"),
                            (10, "10%"),
                            (20, "20%"),
                            (30, "30%"),
                            (40, "40%"),
                            (50, "50%"),
                        ],
                    )
                },
            );
        });
    }

    /// Draws a control the way the Control Center does, without its state.
    fn face(&mut self, p: &egui::Painter, sh: &mut Shared, c: &Control, r: egui::Rect, look: &Theming, hot: bool) {
        let ((name, glyph, size), ink, faint) = (c.info(), look.ink(), look.faint());
        p.rect_filled(
            r,
            round(r),
            look.over(if hot { 38 } else { 26 }, if hot { 24 } else { 15 }),
        );
        match c {
            Control::App(a) => self.app_icon(p, sh, &a.id, egui::Rect::from_center_size(r.center(), vec2(34.0, 34.0))),
            Control::Media => {
                let k = egui::Rect::from_min_size(r.min + vec2(14.0, 14.0), vec2(38.0, 38.0));
                p.rect_filled(k, 8.0, look.over(40, 24));
                p.text(k.center(), Align2::CENTER_CENTER, glyph, gpu::icons(17.0), ink);
                p.text(r.min + vec2(14.0, 58.0), Align2::LEFT_TOP, name, gpu::bold(12.5), ink);
                for (x, g, s) in [
                    (-38.0, "\u{F8AC}", 13.0),
                    (0.0, "\u{F5B0}", 17.0),
                    (38.0, "\u{F8AD}", 13.0),
                ] {
                    p.text(
                        pos2(r.center().x + x, r.bottom() - 25.0),
                        Align2::CENTER_CENTER,
                        g,
                        gpu::icons(s),
                        ink,
                    );
                }
            }
            Control::Brightness | Control::Volume => {
                p.text(r.min + vec2(16.0, 9.0), Align2::LEFT_TOP, name, gpu::bold(12.5), ink);
                let y = r.bottom() - 19.0;
                p.text(
                    pos2(r.left() + 24.0, y),
                    Align2::CENTER_CENTER,
                    glyph,
                    gpu::icons(14.0),
                    ink,
                );
                let bar = |to: f32| egui::Rect::from_min_max(pos2(r.left() + 42.0, y - 3.0), pos2(to, y + 3.0));
                let at = r.left() + 42.0 + (r.width() - 60.0) * 0.6;
                p.rect_filled(bar(r.right() - 18.0), 3.0, look.over(50, 34));
                p.rect_filled(bar(at), 3.0, ink);
                p.circle_filled(pos2(at, y), 8.5, look.pick(255, 90));
            }
            _ if size == (2, 1) => {
                let k = pos2(r.left() + control::CELL / 2.0, r.center().y);
                p.circle_filled(k, 20.0, look.over(40, 24));
                crate::glyph::icon(p, k, glyph, 18.0, ink);
                let mut job = egui::text::LayoutJob::simple_singleline(
                    if *c == Control::Focus { "Focus" } else { name }.into(),
                    gpu::bold(12.5),
                    ink,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(r.right() - k.x - 37.0);
                let g = p.layout_job(job);
                p.galley(pos2(k.x + 27.0, k.y - g.size().y / 2.0), g, ink);
            }
            _ => {
                crate::glyph::icon(
                    p,
                    r.center(),
                    glyph,
                    22.0,
                    if hot { ink } else { faint.lerp_to_gamma(ink, 0.6) },
                );
            }
        }
    }

    fn general(&mut self, ui: &mut Ui, sh: &mut Shared, look: &Theming) {
        card(ui, look, "Startup", |ui| {
            let waiting = crate::login::waiting();
            if waiting {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            } else if self.asked {
                (self.login, self.late) = (crate::login::on(), crate::login::late());
            }
            self.asked = waiting;
            let was = waiting || self.login;
            let mut on = was;
            let note = if waiting {
                "Windows asks for permission, once"
            } else if self.late {
                "Starts late, after other apps. To start right away, turn this off and on, and allow it."
            } else {
                "Right when you sign in, before other apps. Windows asks for permission when you turn it on."
            };
            toggle(ui, look, "Open at login", note, &mut on);
            if on != was && !waiting {
                crate::login::set(on);
                (self.login, self.late, self.asked) = (crate::login::on(), false, true);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            }
            if crate::admin::refused() {
                sh.cfg.admin = false;
            }
            let waiting = crate::admin::waiting();
            if waiting {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            }
            let was = sh.cfg.admin;
            let mut on = was;
            let note = if waiting {
                "Windows asks for permission"
            } else if !crate::win::can_be_admin() {
                "Only for accounts with administrator rights"
            } else {
                "Shortcuts also work over apps run as administrator. Windows asks at every start."
            };
            toggle(ui, look, "Run as administrator", note, &mut on);
            if on != was && !waiting && (crate::win::can_be_admin() || !on) {
                sh.cfg.admin = on;
                crate::admin::set(on);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            }
        });
        updates(ui, sh, look);
        window(ui, sh, look);
        logging(ui, sh, look);
        card(ui, look, "Reset", |ui| {
            row(
                ui,
                look,
                "Restore default settings",
                "Keeps the apps in your dock and your own menus",
                |ui| {
                    if button(ui, "Reset") {
                        sh.cfg = Config {
                            pins: sh.cfg.pins.take(),
                            own: std::mem::take(&mut sh.cfg.own),
                            ..Default::default()
                        };
                    }
                },
            )
        });
    }
}

fn window(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    card(ui, look, "Settings window", |ui| {
        let t = &mut sh.cfg.text;
        row(ui, look, "Size of this window", "", |ui| {
            combo(
                ui,
                look,
                &mut t.settings,
                &[(0.85, "85%"), (1.0, "100%"), (1.25, "125%"), (1.5, "150%")],
            )
        });
    });
}

fn logging(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    card(ui, look, "Log", |ui| {
        toggle(
            ui,
            look,
            "Detailed log",
            "Also notes what you click in mac larp, the apps in front, and what was slow. Never what you type.",
            &mut sh.cfg.detail,
        );
        row(ui, look, "Log", "Copy it to send it when something goes wrong", |ui| {
            if button(ui, "Copy") {
                win::copy_text(&crate::config::report());
            }
            if button(ui, "Show file") {
                win::reveal(&crate::config::log_file().to_string_lossy());
            }
        });
    });
}

/// The version, and the way to the next one.
fn updates(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    use crate::update::{self, State};
    card(ui, look, "Updates", |ui| {
        let state = update::state();
        let note = match &state {
            State::Idle => format!("mac larp {}", update::VERSION),
            State::Checking => "Asking GitHub…".into(),
            State::Latest => format!("mac larp {} is the latest", update::VERSION),
            State::New(r) => format!("{} is out, you have {}", r.version, update::VERSION),
            State::Loading(part) => format!("Downloading, {:.0}%", part * 100.0),
            State::Starting => "Installing; mac larp comes back by itself".into(),
            State::Failed(why) => why.clone(),
        };
        row(ui, look, "Version", &note, |ui| match state {
            State::New(r) => {
                let text = RichText::new("Update").color(look.on_accent);
                let to = egui::Button::new(text).fill(look.accent).min_size(vec2(90.0, 32.0));
                if ui.add(to).clicked() {
                    update::install(sh.worker.proxy(), r.clone());
                }
                if button(ui, "What's new") {
                    win::open(&r.page);
                }
            }
            State::Checking | State::Loading(_) | State::Starting => {
                ui.add(egui::Spinner::new().size(20.0).color(look.accent));
            }
            _ => {
                if button(ui, "Check for updates") {
                    update::check(sh.worker.proxy(), true);
                }
            }
        });
        toggle(
            ui,
            look,
            "Check for updates automatically",
            "Once a day. A dot on the settings tells of a new version.",
            &mut sh.cfg.updates,
        );
    });
}

fn looks(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    card(ui, look, "Theme", |ui| {
        row(ui, look, "Theme", "Auto follows Windows", |ui| {
            combo(
                ui,
                look,
                &mut sh.cfg.theme,
                &[(Theme::Auto, "Auto"), (Theme::Light, "Light"), (Theme::Dark, "Dark")],
            )
        });
    });
    card(ui, look, "Accent color", |ui| {
        row(
            ui,
            look,
            "Accent color",
            "Auto takes it from your wallpaper. It is in menus, Control Center, the calendar and here.",
            |ui| {
                combo(ui, look, &mut sh.cfg.accent, &crate::config::Accent::ALL);
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 8.0, look.accent);
            },
        );
        if sh.cfg.accent == crate::config::Accent::Manual {
            row(ui, look, "Your color", "", |ui| {
                ui.color_edit_button_srgb(&mut sh.cfg.accent_rgb);
            });
        }
    });
    card(ui, look, "Motion", |ui| {
        toggle(
            ui,
            look,
            "Reduce motion",
            "No bouncing or sliding",
            &mut sh.cfg.reduce_motion,
        );
        if !sh.cfg.reduce_motion {
            slide(ui, look, "Animation speed", &mut sh.cfg.speed, 0.5..=2.0, 2, "x");
        }
    });
    card(ui, look, "Sizes", |ui| {
        percent(ui, look, "Text size", &mut sh.cfg.text.size, 0.7..=1.6);
        percent(ui, look, "Panels and popups", &mut sh.cfg.popups, 0.7..=1.6);
        percent(ui, look, "Window previews", &mut sh.cfg.previews, 0.6..=1.6);
    });
}

/// The bars and docks of the monitors beside the main one. How they look is set on the Dock and Menu bar pages.
fn monitors(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let m = &mut sh.cfg.monitors;
    card(ui, look, "", |ui| {
        toggle(
            ui,
            look,
            "Use mac larp on other monitors",
            "They look like the ones on the main monitor",
            &mut m.enabled,
        )
    });
    if !m.enabled {
        return;
    }
    card(ui, look, "Connected monitors", |ui| {
        let size = |d: &win::Display| format!("{} x {}, {:.0} Hz", d.rect.2 - d.rect.0, d.rect.3 - d.rect.1, d.hz);
        let others = sh.snap.displays.iter().filter(|d| !d.main).count();
        for (i, d) in sh.snap.displays.iter().enumerate() {
            ui.push_id(i, |ui| {
                if d.main {
                    return row(ui, look, &d.name, &size(d), |ui| {
                        ui.label(RichText::new("Main monitor").color(look.faint()));
                    });
                }
                let was = !m.off.contains(&d.id);
                let mut on = was;
                toggle(ui, look, &d.name, &size(d), &mut on);
                if on != was {
                    m.off.retain(|o| *o != d.id);
                    if !on {
                        m.off.push(d.id.clone());
                    }
                }
            });
        }
        if others == 0 {
            row(
                ui,
                look,
                "No other monitor",
                "Connect one and it gets a menu bar and a dock",
                |_| {},
            );
        }
    });
    card(ui, look, "Menu bar", |ui| {
        toggle(
            ui,
            look,
            "Menu bar on other monitors",
            "With the logo, the time and the icons below",
            &mut m.bar,
        );
        if !m.bar {
            return;
        }
        ui.push_id("bar", |ui| hide(ui, look, "Hide the menu bar", "top", &mut m.bar_hide));
        toggle(
            ui,
            look,
            "App name on each monitor",
            "That of the app used there last",
            &mut m.follow,
        );
        toggle(ui, look, "Control Center on other monitors", "", &mut m.control);
    });
    if m.bar {
        let b = &sh.cfg.bar;
        card(ui, look, "Icons on the right", |ui| {
            for (label, note, main, own) in [
                ("What's playing", "", b.playing, &mut m.playing),
                ("Search icon", "", b.search, &mut m.search),
                (
                    "Tray icons",
                    "In the style and order of the main monitor",
                    b.tray,
                    &mut m.tray,
                ),
                ("Network", "", b.network, &mut m.network),
                (
                    "Microphone",
                    "Shows if it is muted. A click mutes or unmutes it.",
                    b.mic,
                    &mut m.mic,
                ),
                ("Volume", "", b.volume, &mut m.volume),
                ("Battery", "Only on devices that have one", b.battery, &mut m.battery),
            ] {
                let was = own.unwrap_or(main);
                let mut on = was;
                toggle(ui, look, label, note, &mut on);
                // The same as on the main monitor follows that one again.
                if on != was {
                    *own = (on != main).then_some(on);
                }
            }
        });
    }
    card(ui, look, "Dock", |ui| {
        toggle(ui, look, "Dock on other monitors", "With the same apps", &mut m.dock);
        if m.dock {
            ui.push_id("dock", |ui| hide(ui, look, "Hide the dock", "bottom", &mut m.dock_hide));
        }
    });
}

fn dock(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let d = &mut sh.cfg.dock;
    card(ui, look, "", |ui| toggle(ui, look, "Show the dock", "", &mut d.enabled));
    card(ui, look, "Icons", |ui| {
        row(ui, look, "Icon style", "", |ui| {
            combo(ui, look, &mut d.look, &Look::ALL)
        });
        if d.look == Look::MonoTinted {
            toggle(ui, look, "Use the accent color", "", &mut d.icon_accent);
        }
        if d.look.tinted() && !(d.look == Look::MonoTinted && d.icon_accent) {
            row(ui, look, "Icon color", "", |ui| {
                ui.color_edit_button_srgb(&mut d.icon_tint);
            });
        }
        slider(ui, look, "Icon size", &mut d.icon, 24.0..=96.0, 0);
        toggle(
            ui,
            look,
            "Magnification",
            "Icons grow under the pointer",
            &mut d.magnify,
        );
        // Never smaller than the icons, but their size mustn't push this one up for good.
        if d.magnify {
            let was = d.magnified.max(d.icon);
            let mut v = was;
            slider(ui, look, "Magnified size", &mut v, d.icon..=160.0, 0);
            if v != was {
                d.magnified = v;
            }
        }
    });
    card(ui, look, "Size and spacing", |ui| {
        slider(ui, look, "Space between icons", &mut d.spacing, 0.0..=30.0, 0);
        slider(ui, look, "Corner radius", &mut d.radius, 0.0..=60.0, 0);
        slider(ui, look, "Distance from the screen edge", &mut d.gap, 0.0..=40.0, 0);
    });
    card(ui, look, "What it shows", |ui| {
        toggle(ui, look, "Show open apps that aren't pinned", "", &mut d.show_running);
        toggle(ui, look, "Show the Recycle Bin", "", &mut d.show_trash);
        toggle(ui, look, "Show dots under open apps", "", &mut d.indicators);
        toggle(ui, look, "Show names on hover", "", &mut d.labels);
        toggle(
            ui,
            look,
            "Show windows on hover",
            "Point at an open app to see its windows",
            &mut d.peek,
        );
        toggle(
            ui,
            look,
            "Windows key and a number",
            "1 to 0 open the first ten apps. Press it again for the app's next window, or with Shift for a new one.",
            &mut d.numbers,
        );
        toggle(
            ui,
            look,
            "Windows key and T",
            "The arrow keys go through the dock. Enter opens, Up shows the menu, and Esc ends it.",
            &mut d.keys,
        );
    });
    card(ui, look, "Hiding", |ui| {
        hide(ui, look, "Hide the dock", "bottom", &mut d.hide)
    });
    card(ui, look, "Opening and minimizing", |ui| {
        toggle(ui, look, "Bounce opening apps", "", &mut d.bounce);
        toggle(
            ui,
            look,
            "Minimize into the dock icon",
            "Instead of the taskbar",
            &mut d.minimize,
        );
        if d.minimize {
            row(ui, look, "Minimize animation", "", |ui| {
                combo(ui, look, &mut d.shrink, &Shrink::ALL)
            });
        }
    });
}

/// What one surface is made of, and what there is to adjust about it.
fn surface(ui: &mut Ui, look: &Theming, label: &str, note: &str, s: &mut Surface, p: &mut Paint, clear: bool) {
    const KINDS: [(Surface, &str); 5] = [
        (Surface::Clear, "None"),
        (Surface::Liquid, "Liquid Glass"),
        (Surface::Tinted, "Tinted"),
        (Surface::Acrylic, "Acrylic"),
        (Surface::Opaque, "Opaque"),
    ];
    ui.push_id(label, |ui| {
        row(ui, look, label, note, |ui| {
            combo(ui, look, s, &KINDS[!clear as usize..])
        });
        match s {
            Surface::Tinted => percent(ui, look, "Opacity", &mut p.tinted, 0.0..=1.0),
            Surface::Acrylic => percent(ui, look, "Tint", &mut p.acrylic, 0.0..=1.0),
            Surface::Opaque => {}
            _ => return,
        }
        toggle(ui, look, "Custom color", "Off uses the gray of the theme", &mut p.own);
        if p.own {
            row(ui, look, "Color", "", |ui| {
                ui.color_edit_button_srgb(&mut p.rgb);
            });
        }
    });
}

fn material(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let Config {
        dock, bar, glass: g, ..
    } = &mut sh.cfg;
    card(ui, look, "Dock and panels", |ui| {
        surface(
            ui,
            look,
            "Dock material",
            "Menus, names and the Control Center use it too",
            &mut dock.surface,
            &mut dock.paint,
            false,
        )
    });
    card(ui, look, "Menu bar", |ui| {
        surface(
            ui,
            look,
            "Menu bar material",
            "None is fully see-through",
            &mut bar.surface,
            &mut bar.paint,
            true,
        )
    });
    let on = [dock.surface, bar.surface];
    if !on.contains(&Surface::Liquid) {
        return;
    }
    card(ui, look, "Liquid Glass", |ui| {
        let mut p = g.preset;
        row(ui, look, "Preset", "Sets the refraction and light below", |ui| {
            combo(
                ui,
                look,
                &mut p,
                &[
                    (Preset::ClearBar, "Dock"),
                    (Preset::Clear, "Clear"),
                    (Preset::Regular, "Regular"),
                ],
            )
        });
        if p != g.preset {
            g.apply_preset(p);
        }
        slider(ui, look, "Blur", &mut g.frost, 0.0..=40.0, 1);
        percent(ui, look, "Tint amount", &mut g.transparency, 0.0..=1.0);
        percent(ui, look, "Darken bright wallpapers", &mut g.darken, 0.0..=1.0);
        toggle(ui, look, "Glass tint", "", &mut g.tint);
        if g.tint {
            row(ui, look, "Tint color", "", |ui| {
                ui.color_edit_button_srgb(&mut g.tint_rgb);
            });
            percent(ui, look, "Tint strength", &mut g.tint_strength, 0.0..=1.0);
        }
    });
}

fn notes(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let c = &mut sh.cfg.notes;
    card(ui, look, "Popups", |ui| {
        toggle(
            ui,
            look,
            "Show notification popups",
            "New notifications slide in as glass at the top right",
            &mut c.popups,
        );
        if !c.popups {
            return;
        }
        slide(ui, look, "Time on screen", &mut c.seconds, 2.0..=30.0, 0, " s");
        toggle(
            ui,
            look,
            "Show the message",
            "Off shows only which app it is from",
            &mut c.text,
        );
        toggle(
            ui,
            look,
            "Show over full-screen apps",
            "Such as games and videos",
            &mut c.fullscreen,
        );
        row(ui, look, "Test popup", "They are made of the dock's material", |ui| {
            if button(ui, "Show one") {
                crate::popups::TRY.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
    });
    card(ui, look, "Notification Center", |ui| {
        if c.center {
            toggle(ui, look, "Calendar", "Below the notifications", &mut c.calendar);
        }
        row(
            ui,
            look,
            "Notifications of each app",
            "Which apps may send any, in Windows' settings",
            |ui| {
                if button(ui, "Open") {
                    win::open("ms-settings:notifications");
                }
            },
        );
    });
    card(ui, look, "Do Not Disturb", |ui| {
        toggle(
            ui,
            look,
            "Do Not Disturb in full screen",
            "On by itself in games and videos, and off again afterwards",
            &mut c.quiet,
        );
    });
}

/// The windows of apps: switching between them, maximized ones and those side by side.
fn tiling(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let c = &mut sh.cfg;
    if c.switch.enabled {
        let c = &mut c.switch;
        card(ui, look, "Alt + Tab", |ui| {
            row(ui, look, "Show windows as", "", |ui| {
                combo(ui, look, &mut c.look, &crate::config::SwitchLook::ALL)
            });
        });
    }
    if c.mission.enabled {
        let c = &mut c.mission;
        card(ui, look, "Win + Tab, all windows at once", |ui| {
            toggle(ui, look, "Show window names", "", &mut c.names);
            toggle(
                ui,
                look,
                "Minimize all other windows",
                "The window you choose is the only one that stays",
                &mut c.alone,
            );
            row(
                ui,
                look,
                "Open from a corner",
                "Push the pointer into that corner of the main screen",
                |ui| combo(ui, look, &mut c.corner, &crate::config::Corner::ALL),
            );
        });
    }
    card(ui, look, "Maximized windows", |ui| {
        toggle(
            ui,
            look,
            "Round corners and a gap",
            "Maximize a window again to get its old size back",
            &mut c.round,
        );
        if c.round {
            let mut room = c.sides.unwrap_or(c.dock.gap);
            let before = room;
            slider(ui, look, "Gap around windows", &mut room, 0.0..=40.0, 0);
            if room != before {
                c.sides = Some(room);
            }
        }
    });
    card(ui, look, "All windows", |ui| {
        toggle(
            ui,
            look,
            "Shadow behind windows",
            "The one Windows draws. It is back when mac larp quits.",
            &mut c.shadow,
        );
    });
    if !(c.round && c.tiles) {
        return;
    }
    card(ui, look, "Side by side", |ui| {
        toggle(
            ui,
            look,
            "Suggest a second window",
            "Shows your other windows in the free part. Click one, or use the arrow keys and Enter.",
            &mut c.beside,
        );
        toggle(
            ui,
            look,
            "Windows key and arrows",
            "Left and right for halves, then up and down for quarters. Up alone maximizes.",
            &mut c.tiling.keys,
        );
        toggle(
            ui,
            look,
            "Windows key and Z",
            "Shows all places for the window in front. Click one, or use the arrow keys and Enter.",
            &mut c.tiling.places,
        );
        toggle(
            ui,
            look,
            "Drag to an edge",
            "The sides for half of the screen, a corner for a quarter, and the top to maximize",
            &mut c.tiling.drag,
        );
        if c.tiling.drag {
            toggle(
                ui,
                look,
                "Preview where it lands",
                "A light pane, before you let go of the window",
                &mut c.tiling.preview,
            );
        }
    });
}

/// Every part of Windows that ours can take the place of. How ours look is on their own pages.
fn start(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let c = &mut sh.cfg;
    caption(
        ui,
        look,
        "Choose which parts of Windows mac larp takes the place of. All of them come back when you quit or remove it.",
    );
    card(ui, look, "", |ui| {
        row(ui, look, "All of these", "", |ui| {
            let mut all = None;
            if button(ui, "Use mac larp's") {
                all = Some(true);
            }
            if button(ui, "Use Windows'") {
                all = Some(false);
            }
            if let Some(on) = all {
                for x in [
                    &mut c.hide_taskbar,
                    &mut c.start.enabled,
                    &mut c.switch.enabled,
                    &mut c.mission.enabled,
                    &mut c.clips.enabled,
                    &mut c.emoji.enabled,
                    &mut c.shots.enabled,
                    &mut c.level.enabled,
                    &mut c.notes.hide,
                    &mut c.notes.center,
                    &mut c.control.quick,
                    &mut c.search.enabled,
                    &mut c.tiles,
                ] {
                    *x = on;
                }
                // Tiles only go with these.
                c.round |= on;
            }
        });
    });
    card(ui, look, "Taskbar and Start", |ui| {
        toggle(
            ui,
            look,
            "Hide the Windows taskbar",
            match (c.hide_taskbar, c.dock.enabled, c.bar.enabled) {
                (true, false, _) => "Careful: our dock is off as well, so nothing shows your open apps.",
                (true, _, false) => "Careful: our menu bar is off as well, so nothing shows the tray icons.",
                (false, true, _) => "Careful: it is in the same place as our dock.",
                _ => "It comes back when mac larp quits",
            },
            &mut c.hide_taskbar,
        );
        toggle(
            ui,
            look,
            "Windows key shows the bar and dock",
            "Wherever they are hidden, in full-screen games too. Press it again to hide them. Off opens Windows' own Start menu.",
            &mut c.start.enabled,
        );
    });
    card(ui, look, "Shortcuts and keys", |ui| {
        toggle(
            ui,
            look,
            "Replace Alt + Tab",
            "Hold Alt and press Tab, in full-screen games too. Delete closes a window, Esc cancels.",
            &mut c.switch.enabled,
        );
        toggle(
            ui,
            look,
            "Replace Win + Tab",
            "Shows all your open windows at once. Click one, or use the arrow keys and Enter.",
            &mut c.mission.enabled,
        );
        toggle(
            ui,
            look,
            "Turn off Win + comma",
            "Windows hides all windows while you hold it, the menu bar and the dock too",
            &mut c.no_peek,
        );
        toggle(
            ui,
            look,
            "Replace the volume and brightness popup",
            "At the top right when you press the keys. Windows' own stays away.",
            &mut c.level.enabled,
        );
    });
    card(ui, look, "Quick Settings, search and Snap", |ui| {
        let note = if c.control.quick && !c.replaces_quick() {
            "Has no effect now: it needs our menu bar and the Control Center in it."
        } else {
            "Win + A, Win + P, Win + K and Ctrl + Win + V open our Control Center"
        };
        toggle(ui, look, "Replace Quick Settings", note, &mut c.control.quick);
        toggle(
            ui,
            look,
            "Search with a shortcut",
            "Finds apps, files and settings, and does sums",
            &mut c.search.enabled,
        );
        // Tiles only go with round corners.
        let was = c.tiles && c.round;
        let mut on = was;
        toggle(
            ui,
            look,
            "Tile windows side by side",
            "In halves and quarters of the screen. Windows' own Snap is off meanwhile. Turns on the round corners of maximized windows too.",
            &mut on,
        );
        if on != was {
            c.tiles = on;
            c.round |= on;
        }
    });
    card(ui, look, "Notifications", |ui| {
        toggle(
            ui,
            look,
            "Hide Windows' notifications",
            if c.notes.hide && !c.notes.center && !c.notes.popups {
                "Careful: ours are off as well, so you won't see any."
            } else {
                "None of them show while mac larp runs. They are in our Notification Center, and come back when it quits."
            },
            &mut c.notes.hide,
        );
        toggle(
            ui,
            look,
            "Replace Windows' Notification Center",
            "Win + N opens it too. Off opens Windows' own.",
            &mut c.notes.center,
        );
    });
}

fn search(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let c = &mut sh.cfg.search;
    if !c.enabled {
        caption(ui, look, "Our search is off. It is turned on under Replace Windows.");
        return;
    }
    card(ui, look, "Opening", |ui| {
        row(
            ui,
            look,
            "Shortcut",
            if crate::search::taken() {
                "Another program uses this one. Pick another."
            } else {
                "Press it again, or Esc, to close the search"
            },
            |ui| combo(ui, look, &mut c.key, &Hotkey::ALL),
        );
        toggle(
            ui,
            look,
            "Open over full-screen apps",
            "Exclusive full-screen games may minimize",
            &mut c.fullscreen,
        );
    });
    card(ui, look, "Apps", |ui| {
        toggle(
            ui,
            look,
            "All Apps button",
            "A small button below the empty search that lists every app",
            &mut c.apps,
        );
    });
    card(ui, look, "Results", |ui| {
        toggle(
            ui,
            look,
            "Files and folders",
            "By name, on every drive inside this PC. Uses about 50 MB of memory.",
            &mut c.files,
        );
        toggle(
            ui,
            look,
            "Search the web",
            "Offers a Google search. Nothing is sent until you choose it.",
            &mut c.web,
        );
        toggle(
            ui,
            look,
            "Run commands",
            "The same ones as Windows' Run, such as cmd or ipconfig /all. They aren't saved.",
            &mut c.run,
        );
    });
    caption(
        ui,
        look,
        "Up and Down choose a result, Enter opens it, and Ctrl+Enter shows a file in its folder. Ctrl+Shift+Enter runs a command as administrator.",
    );
}

fn clipboard(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    card(ui, look, "", |ui| {
        toggle(
            ui,
            look,
            "Replace Windows' clipboard history",
            "Win + V shows what you copied lately. It stays in memory only and is gone when mac larp ends. Passwords from password managers are left out. Off, Win + V is Windows' own again.",
            &mut sh.cfg.clips.enabled,
        );
        toggle(
            ui,
            look,
            "Keep pinned items",
            "Encrypted, for your Windows account only. Off, they are gone when mac larp ends.",
            &mut sh.cfg.clips.keep,
        );
        row(
            ui,
            look,
            "Clear the clipboard history",
            "All but what is pinned, here and in Windows' own history",
            |ui| {
                if button(ui, "Clear") {
                    crate::clips::clear();
                }
            },
        );
    });
}

fn emoji(ui: &mut Ui, sh: &mut Shared, look: &Theming) {
    let c = &mut sh.cfg.emoji;
    card(ui, look, "", |ui| {
        toggle(
            ui,
            look,
            "Replace Windows' emoji panel",
            "Win + . opens it. Type to search, and choose as many as you like.",
            &mut c.enabled,
        );
        if !c.enabled {
            return;
        }
        row(ui, look, "Skin color", "", |ui| {
            const TONES: [(u8, &str); 6] = [
                (0, "Yellow"),
                (1, "Light"),
                (2, "Medium light"),
                (3, "Medium"),
                (4, "Medium dark"),
                (5, "Dark"),
            ];
            combo(ui, look, &mut c.tone, &TONES);
        });
    });
}

fn shots(ui: &mut Ui, sh: &mut Shared, look: &Theming, window: isize) {
    card(ui, look, "", |ui| {
        toggle(
            ui,
            look,
            "Replace Windows' Snipping Tool",
            "Screenshots with mac larp. Off, all of the shortcuts below are Windows' own again.",
            &mut sh.cfg.shots.enabled,
        );
    });
    if !sh.cfg.shots.enabled {
        return;
    }
    card(ui, look, "Shortcuts", |ui| {
        let c = &mut sh.cfg.shots;
        toggle(
            ui,
            look,
            "Take part of the screen",
            "Win + Shift + S. Drag over what you want, or press Space and click a window. Hold Space to move it, Shift for one direction, Alt to grow it from the middle. Esc cancels.",
            &mut c.area,
        );
        toggle(
            ui,
            look,
            "Open the screenshot toolbar",
            "Print Screen. Whole screen, window or area, with a timer if you like.",
            &mut c.tools,
        );
        toggle(ui, look, "Take the window in front", "Alt + Print Screen", &mut c.front);
        toggle(
            ui,
            look,
            "Take the whole screen",
            "Win + Print Screen, the monitor the mouse is on",
            &mut c.screen,
        );
        caption(ui, look, "A shortcut that is off does what it does in Windows.");
    });
    card(ui, look, "Pictures", |ui| {
        row(ui, look, "After a screenshot", "", |ui| {
            combo(
                ui,
                look,
                &mut sh.cfg.shots.save,
                &[(false, "Copy it"), (true, "Copy and save")],
            );
        });
        row(
            ui,
            look,
            "Folder for screenshots",
            &crate::shot::folder(&sh.cfg.shots),
            |ui| {
                if button(ui, "Change") {
                    sh.worker.ask(window, win::Ask::Shots);
                }
                if sh.cfg.shots.folder.is_some() && button(ui, "Default") {
                    sh.cfg.shots.folder = None;
                }
            },
        );
        toggle(
            ui,
            look,
            "Shadow around windows",
            "In pictures of a single window. Alt while you click leaves it out.",
            &mut sh.cfg.shots.shadow,
        );
    });
    card(ui, look, "Preview", |ui| {
        let c = &mut sh.cfg.shots;
        toggle(
            ui,
            look,
            "Show a preview",
            "In the corner after a screenshot. Click it to crop or draw, or drag it into an app; a click anywhere else sends it away. Going back to a full-screen app saves the picture.",
            &mut c.preview,
        );
        if c.preview {
            row(ui, look, "Preview stays", "", |ui| {
                const TIMES: [(u8, &str); 4] =
                    [(0, "Not set"), (5, "5 seconds"), (10, "10 seconds"), (30, "30 seconds")];
                combo(ui, look, &mut c.seconds, &TIMES);
            });
        }
    });
}

fn bar(ui: &mut Ui, sh: &mut Shared, look: &Theming, window: isize) {
    let (b, notes, worker) = (&mut sh.cfg.bar, &mut sh.cfg.notes, &sh.worker);
    card(ui, look, "", |ui| {
        toggle(ui, look, "Show the menu bar", "", &mut b.enabled)
    });
    card(ui, look, "Look", |ui| {
        slider(ui, look, "Height", &mut b.height, 22.0..=48.0, 0);
        row(
            ui,
            look,
            "Text color",
            "Of the icons too. For Light, the top of a bright wallpaper gets darker.",
            |ui| combo(ui, look, &mut b.text, &crate::config::TextColor::ALL),
        );
        toggle(ui, look, "App name in lowercase", "", &mut b.lowercase);
        if b.text == crate::config::TextColor::Light {
            percent(ui, look, "Shade behind the bar", &mut b.shade, 0.0..=0.8);
        }
    });
    card(ui, look, "Date and time", |ui| {
        toggle(ui, look, "Show the date", "", &mut b.date);
        toggle(ui, look, "24-hour time", "", &mut b.clock_24h);
        toggle(ui, look, "Show seconds", "", &mut b.seconds);
        row(ui, look, "Left click on the clock", "", |ui| {
            combo(ui, look, &mut notes.clock_left, &crate::config::ClockClick::ALL)
        });
        row(ui, look, "Right click on the clock", "", |ui| {
            combo(ui, look, &mut notes.clock_right, &crate::config::ClockClick::ALL)
        });
    });
    card(ui, look, "Music and videos", |ui| {
        toggle(
            ui,
            look,
            "What's playing",
            "Artist and song, or the title. Of several, the one of the app in front. A click opens the player, a right click pauses.",
            &mut b.playing,
        );
        if b.playing {
            toggle(ui, look, "Show while paused", "", &mut b.paused);
            percent(ui, look, "Song name length", &mut b.song, 0.4..=2.5);
        }
    });
    card(ui, look, "Icons on the right", |ui| {
        toggle(ui, look, "Search icon", "", &mut b.search);
        toggle(
            ui,
            look,
            "Tray icons",
            "Of running programs. Left and right click work as in the taskbar.",
            &mut b.tray,
        );
        if b.tray {
            row(
                ui,
                look,
                "Tray icon style",
                "Mono takes the color of the bar's text",
                |ui| combo(ui, look, &mut b.tray_look, &crate::config::TrayLook::ALL),
            );
            if b.tray_look == crate::config::TrayLook::Tint {
                row(ui, look, "Tray icon color", "", |ui| {
                    ui.color_edit_button_srgb(&mut b.tray_rgb);
                });
            }
        }
        toggle(ui, look, "Network", "", &mut b.network);
        toggle(
            ui,
            look,
            "Microphone",
            "Shows if it is muted. A click mutes or unmutes it.",
            &mut b.mic,
        );
        toggle(ui, look, "Volume", "", &mut b.volume);
        toggle(ui, look, "Battery", "Only on devices that have one", &mut b.battery);
        if b.battery {
            row(ui, look, "Battery percentage", "", |ui| {
                combo(ui, look, &mut b.battery_look, &crate::config::BatteryLook::ALL)
            });
        }
    });
    card(ui, look, "Logo", |ui| {
        let name = b.logo.as_ref().map_or("Windows 11".into(), |p| {
            std::path::Path::new(p)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        row(ui, look, "Logo", &name, |ui| {
            if button(ui, "Choose") {
                worker.pick_logo(window);
            }
            if b.logo.is_some() && button(ui, "Windows 11") {
                b.logo = None;
            }
        });
        if b.logo.is_some() {
            toggle(
                ui,
                look,
                "White logo",
                "Also takes off a plain background",
                &mut b.logo_white,
            );
        }
        percent(ui, look, "Logo size", &mut b.logo_size, 0.7..=1.6);
    });
    card(ui, look, "Shortcuts", |ui| {
        toggle(
            ui,
            look,
            "Windows key and B",
            "The arrow keys go through the tray icons. Enter clicks one, Down opens its menu, and Esc ends it.",
            &mut b.keys,
        );
        toggle(
            ui,
            look,
            "Windows key and X",
            "Opens the menu of the logo, with Windows' own tools in it",
            &mut b.logo_key,
        );
    });
    card(ui, look, "Hiding", |ui| {
        hide(ui, look, "Hide the menu bar", "top", &mut b.hide)
    });
}

// ------------------------------------------------------------------ building blocks

/// The settings that fit a search in lower case, best first.
fn matching(q: &str) -> Vec<&'static (&'static str, &'static str, Page)> {
    let mut v: Vec<_> = ALL
        .iter()
        .filter_map(|a| {
            let page = PAGES.iter().find(|p| p.0 == a.2).map_or("", |p| p.1);
            Some((
                rank(a.0, q).or_else(|| rank(&format!("{} {page}", a.0), q).map(|_| 3))?,
                a,
            ))
        })
        .collect();
    v.sort_by_key(|v| v.0);
    v.into_iter().map(|v| v.1).collect()
}

fn style(st: &mut egui::Style, look: &Theming) {
    st.text_styles.insert(egui::TextStyle::Body, gpu::font(14.0));
    st.text_styles.insert(egui::TextStyle::Button, gpu::font(14.0));
    st.spacing.item_spacing = vec2(8.0, 0.0);
    st.spacing.button_padding = vec2(12.0, 5.0);
    st.spacing.interact_size.y = 32.0;
    st.spacing.menu_margin = Margin::same(4);
    st.interaction.selectable_labels = false;
    let v = &mut st.visuals;
    v.selection.bg_fill = look.accent.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, look.accent);
    v.override_text_color = None;
    // A list looks like the box it opens from, only without anything showing through.
    v.window_fill = look.base.blend(look.card()).blend(look.field());
    v.window_stroke = Stroke::new(1.0, look.over(18, 22));
    v.menu_corner_radius = CornerRadius::same(4);
    v.window_corner_radius = CornerRadius::same(8);
    v.text_edit_bg_color = Some(look.card());
    for (w, fill) in [
        (&mut v.widgets.inactive, look.over(16, 0)),
        (&mut v.widgets.hovered, look.over(22, 6)),
        (&mut v.widgets.active, look.over(10, 14)),
        (&mut v.widgets.open, look.over(16, 0)),
    ] {
        w.corner_radius = CornerRadius::same(4);
        w.expansion = 0.0;
        w.bg_fill = fill;
        w.weak_bg_fill = if look.dark {
            fill
        } else {
            Color32::from_white_alpha(179).blend(fill)
        };
        w.bg_stroke = Stroke::new(1.0, look.over(18, 22));
        w.fg_stroke = Stroke::new(1.0, look.ink());
    }
}

fn aim_id() -> egui::Id {
    egui::Id::unique("aim")
}
fn card_id() -> egui::Id {
    egui::Id::unique("card")
}
/// Scrolls to a setting and marks it for a moment.
fn aim(ctx: &egui::Context, name: &str) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.insert_temp(aim_id(), (name.to_string(), now, false)));
    ctx.request_repaint();
}
/// How strongly something is marked, if it is what was asked for; brings it into view the first time.
fn marked(ui: &Ui, name: &str, r: egui::Rect) -> f32 {
    let Some((n, since, seen)) = ui.data(|d| d.get_temp::<(String, f64, bool)>(aim_id())) else {
        return 0.0;
    };
    if ui.input(|i| i.time) - since > 1.6 && !seen {
        ui.data_mut(|d| d.remove::<(String, f64, bool)>(aim_id()));
        return 0.0;
    }
    if n != name {
        return 0.0;
    }
    if !seen {
        ui.scroll_to_rect(r, Some(Align::Center));
        ui.data_mut(|d| d.insert_temp(aim_id(), (n, since, true)));
    }
    let left = 1.0 - (ui.input(|i| i.time) - since) as f32 / 1.6;
    if left <= 0.0 {
        ui.data_mut(|d| d.remove::<(String, f64, bool)>(aim_id()));
        return 0.0;
    }
    ui.ctx().request_repaint();
    left
}
fn heading(ui: &mut Ui, look: &Theming, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).font(gpu::bold(14.0)).color(look.ink()));
    ui.add_space(8.0);
}
/// A section: a heading and one card with its settings, a line between each two.
fn card(ui: &mut Ui, look: &Theming, title: &str, add: impl FnOnce(&mut Ui)) {
    if !title.is_empty() {
        heading(ui, look, title);
    }
    egui::Frame::new()
        .fill(look.card())
        .corner_radius(8)
        .stroke(Stroke::new(1.0, look.line()))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let top = ui.cursor().top();
            ui.data_mut(|d| d.insert_temp(card_id(), top));
            ui.push_id(title, |ui| add(ui));
        });
    ui.add_space(18.0);
}
fn caption(ui: &mut Ui, look: &Theming, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(look.faint()));
    ui.add_space(8.0);
}

fn plate(ui: &mut Ui, look: &Theming, id: &str, tall: f32, add: impl FnOnce(&mut Ui)) {
    let r = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), tall));
    if ui
        .data(|d| d.get_temp::<f32>(card_id()))
        .is_some_and(|top| r.top() > top + 1.0)
    {
        ui.painter()
            .hline(r.x_range(), r.top(), Stroke::new(1.0, look.over(20, 18)));
    }
    let on = marked(ui, id, r);
    if on > 0.0 {
        ui.painter()
            .rect_filled(r.shrink(1.0), 7.0, look.accent.gamma_multiply(0.3 * on));
    }
    egui::Frame::new()
        .inner_margin(Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.push_id(id, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(tall);
                    add(ui);
                })
            });
        });
}
/// One line of a list of apps or controls.
fn list(ui: &mut Ui, look: &Theming, add: impl FnOnce(&mut Ui)) {
    plate(ui, look, "line", 48.0, add);
}

/// The symbol of a setting: from the icon font, but for the logo of Windows.
fn symbol(p: &egui::Painter, at: egui::Pos2, glyph: &str, size: f32, ink: Color32) {
    if glyph == crate::glyph::WINDOWS {
        crate::glyph::icon(p, at, glyph, size, ink);
    } else {
        p.text(at, Align2::CENTER_CENTER, glyph, gpu::icons(size), ink);
    }
}
/// The most room the words of a row take from the left.
const WORDS: f32 = 370.0;
/// The height of a row with this note, which may need more than one line.
fn tall(ui: &Ui, note: &str) -> f32 {
    if note.is_empty() {
        return 52.0;
    }
    let of = |text: &str| {
        let font = egui::FontId::proportional(12.0);
        ui.painter().layout(text.into(), font, Color32::WHITE, WORDS).size().y
    };
    66.0 + of(note) - of("x")
}
fn row(ui: &mut Ui, look: &Theming, label: &str, note: &str, add: impl FnOnce(&mut Ui)) {
    if label.is_empty() {
        return caption(ui, look, note);
    }
    let tall = tall(ui, note);
    plate(ui, look, label, tall, |ui| {
        if let Some(a) = ALL.iter().find(|a| a.0 == label) {
            let (r, _) = ui.allocate_exact_size(vec2(20.0, tall), Sense::hover());
            symbol(ui.painter(), r.center(), a.1, 18.0, look.ink());
            ui.add_space(8.0);
        }
        ui.vertical(|ui| {
            ui.set_max_width(WORDS);
            // Above them as much as below.
            ui.add_space(if note.is_empty() { 16.5 } else { 15.0 });
            ui.label(RichText::new(label).color(look.ink()));
            if !note.is_empty() {
                ui.label(RichText::new(note).size(12.0).color(look.faint()));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

fn toggle(ui: &mut Ui, look: &Theming, label: &str, note: &str, on: &mut bool) {
    row(ui, look, label, note, |ui| {
        let (r, mut resp) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
        if resp.clicked() {
            *on = !*on;
            resp.mark_changed();
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
        let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
        let p = ui.painter();
        p.rect_filled(
            r,
            10.0,
            look.over(if resp.hovered() { 20 } else { 8 }, if resp.hovered() { 15 } else { 6 }),
        );
        p.rect_stroke(
            r,
            10.0,
            Stroke::new(1.0, look.over(138, 114).gamma_multiply(1.0 - t)),
            egui::StrokeKind::Inside,
        );
        p.rect_filled(
            r,
            10.0,
            look.accent.gamma_multiply(if resp.hovered() { 0.9 } else { 1.0 } * t),
        );
        if resp.has_focus() {
            p.rect_stroke(
                r.expand(3.0),
                13.0,
                Stroke::new(2.0, look.ink()),
                egui::StrokeKind::Outside,
            );
        }
        let size = if resp.hovered() { 7.0 } else { 6.0 };
        p.circle_filled(
            pos2(egui::lerp(r.left() + 10.0..=r.right() - 10.0, t), r.center().y),
            size,
            look.over(200, 155).lerp_to_gamma(look.on_accent, t),
        );
        ui.add_space(4.0);
        ui.label(RichText::new(if *on { "On" } else { "Off" }).color(look.ink()));
    });
}

fn slider(ui: &mut Ui, look: &Theming, label: &str, v: &mut f32, range: RangeInclusive<f32>, decimals: usize) {
    slide(ui, look, label, v, range, decimals, "")
}
fn slide(
    ui: &mut Ui,
    look: &Theming,
    label: &str,
    v: &mut f32,
    range: RangeInclusive<f32>,
    decimals: usize,
    suffix: &str,
) {
    row(ui, look, label, "", |ui| {
        let (from, span) = (*range.start(), (range.end() - range.start()).max(1e-6));
        let (r, resp) = ui.allocate_exact_size(vec2(200.0, 32.0), Sense::click_and_drag());
        let (l, w) = (r.left() + 10.0, r.width() - 20.0);
        let unit = 10f32.powi(decimals as i32);
        let mut set = |x: f32| *v = ((x * unit).round() / unit).clamp(from, from + span);
        if let Some(p) = resp.interact_pointer_pos() {
            set(from + ((p.x - l) / w).clamp(0.0, 1.0) * span);
        }
        if resp.clicked() || resp.drag_started() {
            resp.request_focus();
        }
        if resp.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    resp.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
            let step =
                ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
            if step != 0.0 {
                let now = *v;
                *v = ((now + step * (span / 100.0).max(1.0 / unit)) * unit).round() / unit;
                *v = v.clamp(from, from + span);
            }
        }
        let shown = *v as f64;
        resp.widget_info(|| egui::WidgetInfo::slider(true, shown, label));
        let (p, y) = (ui.painter(), r.center().y);
        let x = l + ((*v - from) / span).clamp(0.0, 1.0) * w;
        let bar = |a: f32, b: f32| egui::Rect::from_min_max(pos2(a, y - 2.0), pos2(b, y + 2.0));
        p.rect_filled(bar(r.left(), r.right()), 2.0, look.over(62, 70));
        p.rect_filled(bar(r.left(), x), 2.0, look.accent);
        p.circle(
            pos2(x, y),
            10.0,
            look.pick(69, 255),
            Stroke::new(1.0, look.over(24, 32)),
        );
        let to = if resp.is_pointer_button_down_on() {
            5.0
        } else if resp.hovered() {
            7.0
        } else {
            6.0
        };
        p.circle_filled(
            pos2(x, y),
            ui.ctx().animate_value_with_time(resp.id.with("dot"), to, 0.1),
            look.accent,
        );
        ui.add_space(4.0);
        ui.add_sized(
            vec2(58.0, 32.0),
            egui::DragValue::new(v)
                .suffix(suffix)
                .range(range)
                .fixed_decimals(decimals)
                .speed(span / 200.0),
        );
    });
}
fn percent(ui: &mut Ui, look: &Theming, label: &str, v: &mut f32, range: RangeInclusive<f32>) {
    share(ui, look, label, v, range, 0);
}
/// A part of one, shown in percent.
fn share(ui: &mut Ui, look: &Theming, label: &str, v: &mut f32, range: RangeInclusive<f32>, decimals: usize) {
    let mut p = *v * 100.0;
    let range = range.start() * 100.0..=range.end() * 100.0;
    slide(ui, look, label, &mut p, range, decimals, "%");
    if (p - *v * 100.0).abs() > 0.01 {
        *v = p / 100.0;
    }
}

fn hide(ui: &mut Ui, look: &Theming, label: &str, edge: &str, v: &mut Hide) {
    let note = match v {
        Hide::Never => String::new(),
        Hide::Covered => {
            format!("While a window is maximized or overlaps it. The {edge} edge brings it back.")
        }
        Hide::Always => format!("Move the pointer to the {edge} edge to bring it back."),
    };
    row(ui, look, label, &note, |ui| {
        combo(
            ui,
            look,
            v,
            &[
                (Hide::Never, "Never"),
                (Hide::Covered, "When covered"),
                (Hide::Always, "Always"),
            ],
        )
    });
}

/// A drop-down list. The one chosen has a mark in the accent colour.
fn combo<T: PartialEq + Copy>(ui: &mut Ui, look: &Theming, v: &mut T, options: &[(T, &str)]) {
    ui.spacing_mut().button_padding.x = 16.0;
    let now = options.iter().find(|o| o.0 == *v).map_or("", |o| o.1);
    egui::ComboBox::from_id_salt("combo")
        .width(170.0)
        .height(400.0)
        .icon(|ui, r, v, _| {
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "\u{E70D}",
                gpu::icons(11.0),
                v.fg_stroke.color,
            );
        })
        .selected_text(RichText::new(now).color(look.ink()))
        .show_ui(ui, |ui| {
            for (o, name) in options {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let on = *v == *o;
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
                if on || resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(
                        r.shrink2(vec2(0.0, 1.0)),
                        4.0,
                        look.over(if on { 11 } else { 6 }, if on { 11 } else { 6 }),
                    );
                }
                if on {
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(pos2(r.left() + 1.5, r.center().y), vec2(3.0, 16.0)),
                        1.5,
                        look.accent,
                    );
                }
                ui.painter().text(
                    pos2(r.left() + 11.0, r.center().y),
                    Align2::LEFT_CENTER,
                    *name,
                    gpu::font(14.0),
                    look.ink(),
                );
                if resp.clicked() {
                    *v = *o;
                    ui.close();
                }
            }
        });
}

/// A search box. `focus` puts the cursor in it once.
fn find(ui: &mut Ui, text: &mut String, focus: &mut bool, hint: &str, width: f32, look: &Theming) {
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(width)
            .margin(Margin {
                left: 12,
                right: 34,
                top: 7,
                bottom: 7,
            }),
    );
    if std::mem::take(focus) {
        r.request_focus();
    }
    let on = r.has_focus();
    let r = r.rect;
    // Windows marks the box that is typed into with a line under it.
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            pos2(r.left() + 2.0, r.bottom() - if on { 2.0 } else { 1.0 }),
            pos2(r.right() - 2.0, r.bottom()),
        ),
        1.0,
        if on { look.accent } else { look.over(138, 114) },
    );
    let at = pos2(r.right() - 17.0, r.center().y);
    if text.is_empty() {
        ui.painter()
            .text(at, Align2::CENTER_CENTER, "\u{E721}", gpu::icons(13.0), look.faint());
    } else {
        let x = ui
            .interact(
                egui::Rect::from_center_size(at, vec2(24.0, 24.0)),
                ui.scope_id().with("clear"),
                Sense::click(),
            )
            .on_hover_text("Clear");
        x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear search"));
        ui.painter().text(
            at,
            Align2::CENTER_CENTER,
            "\u{E711}",
            gpu::icons(10.0),
            if x.hovered() { look.ink() } else { look.faint() },
        );
        if x.clicked() {
            text.clear();
            *focus = true;
        }
    }
    ui.add_space(12.0);
}

fn button(ui: &mut Ui, text: &str) -> bool {
    ui.add(egui::Button::new(text).min_size(vec2(90.0, 32.0))).clicked()
}
fn small(ui: &mut Ui, glyph: &str, name: &str, on: bool) -> bool {
    let r = ui.add_enabled(
        on,
        egui::Button::new(RichText::new(glyph).font(gpu::icons(12.0)))
            .frame_when_inactive(false)
            .min_size(vec2(32.0, 32.0)),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, name));
    r.on_hover_text(name).clicked()
}

/// For the full test: one frame of a page with this input, and everything on it that can be used.
#[cfg(feature = "offscreen")]
impl Settings {
    pub fn pages() -> Vec<&'static str> {
        PAGES.iter().map(|p| p.1).collect()
    }
    /// Whether choosing this one in the search shows it, with the rows there are now.
    pub fn finds(&mut self, sh: &mut Shared, i: usize, size: egui::Vec2, time: f64) -> bool {
        self.go(ALL[i].2);
        aim(&self.ctx, ALL[i].0);
        self.try_out(sh, size, time, vec![]);
        self.ctx.data_mut(|d| {
            let a = d.get_temp::<(String, f64, bool)>(aim_id());
            d.remove::<(String, f64, bool)>(aim_id());
            a.is_some_and(|a| a.2)
        })
    }
    /// The middle of every box to type in that is in view, and its ID.
    pub fn boxes(&self) -> Vec<(egui::Pos2, egui::Id)> {
        let all: Vec<_> = self.ctx.viewport(|v| {
            let layers = v.prev_pass.widgets.layers();
            let all = layers.flat_map(|(_, w)| w.iter());
            all.map(|w| (w.interact_rect, w.id)).collect()
        });
        let typed = |id| egui::widgets::text_edit::TextEditState::load(&self.ctx, id).is_some();
        let seen = all.into_iter().filter(|w| w.0.is_positive() && typed(w.1));
        seen.map(|w| (w.0.center(), w.1)).collect()
    }
    /// Where the cursor is in the box that is typed into, if it is this one.
    pub fn cursor(&self, id: egui::Id) -> Option<usize> {
        let s = egui::widgets::text_edit::TextEditState::load(&self.ctx, id)?;
        let on = self.ctx.memory(|m| m.has_focus(id));
        s.cursor.char_range().filter(|_| on).map(|r| r.primary.index.into())
    }
    /// A click into one of them.
    pub fn seek(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let all = [egui::Event::PointerMoved(pos), button(true), button(false)];
        self.takes().egui_input_mut().events.extend(all);
    }
    pub fn names() -> Vec<&'static str> {
        ALL.iter().map(|a| a.0).collect()
    }
    pub fn turn(&mut self, p: usize) {
        self.go(PAGES[p].0);
    }
    pub fn try_out(
        &mut self,
        sh: &mut Shared,
        size: egui::Vec2,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Vec<(egui::Rect, egui::Id, egui::Sense, bool, String)> {
        let look = Theming::new(sh.dark());
        self.ctx.global_style_mut(|st| style(st, &look));
        let ctx = self.ctx.clone();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), size)),
            time: Some(time),
            focused: true,
            events,
            ..Default::default()
        };
        ctx.enable_accesskit();
        let mut out = ctx.run_ui(input, |ui| self.ui(ui, sh, &look));
        out.textures_delta.clear();
        // Release builds of egui tell names to screen readers only.
        let names: std::collections::HashMap<_, _> = out
            .platform_output
            .accesskit_update
            .into_iter()
            .flat_map(|u| u.nodes)
            .filter_map(|(id, n)| Some((id, n.label()?.to_string())))
            .collect();
        ctx.viewport(|v| {
            v.prev_pass
                .widgets
                .layers()
                .flat_map(|(_, w)| w.iter())
                .filter(|w| w.sense != Sense::hover())
                .map(|w| {
                    (
                        w.interact_rect,
                        w.id,
                        w.sense,
                        w.enabled,
                        names.get(&w.id.accesskit_id()).cloned().unwrap_or_default(),
                    )
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton};

    /// Runs the size slider and returns its value after dragging from one x to another.
    fn drag(from: f32, to: f32) -> f32 {
        let ctx = gpu::context();
        let look = Theming::new(true);
        let mut v = 50.0;
        let mut frame = |events: Vec<Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(552.0, 200.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                style(ui.style_mut(), &look);
                slider(ui, &look, "Size", &mut v, 24.0..=96.0, 0);
            });
            out.textures_delta.clear();
        };
        let press = |x: f32, pressed| Event::PointerButton {
            pos: pos2(x, 26.0),
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![]);
        frame(vec![Event::PointerMoved(pos2(from, 26.0))]);
        frame(vec![press(from, true)]);
        for i in 1..=4 {
            frame(vec![Event::PointerMoved(pos2(
                from + (to - from) * i as f32 / 4.0,
                26.0,
            ))]);
        }
        frame(vec![press(to, false)]);
        v
    }

    #[test]
    fn the_search_box_takes_whole_words_and_clears() {
        let (ctx, look, mut text, mut focus) = (gpu::context(), Theming::new(true), String::new(), true);
        let mut frame = |events: Vec<Event>, text: &mut String| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(552.0, 200.0))),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                style(ui.style_mut(), &look);
                find(ui, text, &mut focus, "Search", 500.0, &look);
                egui::ScrollArea::vertical()
                    .id_salt(text.is_empty())
                    .show(ui, |ui| ui.label("list"));
            })
            .textures_delta
            .clear();
        };
        frame(vec![], &mut text);
        for c in ["p", "h", "o"] {
            frame(vec![Event::Text(c.into())], &mut text);
            frame(vec![], &mut text);
        }
        assert_eq!(text, "pho");
        let x = pos2(8.0 + 500.0 - 17.0, 8.0 + 17.0);
        let press = |pressed| Event::PointerButton {
            pos: x,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for e in [Event::PointerMoved(x), press(true), press(false)] {
            frame(vec![e], &mut text);
        }
        assert_eq!(text, "");
        frame(vec![], &mut text);
        frame(vec![Event::Text("z".into())], &mut text);
        assert_eq!(text, "z", "ready for the next search");
    }
    #[test]
    fn every_setting_can_be_found() {
        assert_eq!(matching("blur")[0].0, "Blur");
        assert_eq!(
            (matching("dock hide")[0].0, matching("shortcut")[0].2),
            ("Hide the dock", Page::Search)
        );
        assert!(matching("zzz").is_empty());
        // A card without a symbol would be missing from the search as well.
        // Long calls have every argument on a line of its own.
        let here: String = include_str!("settings.rs").lines().map(str::trim).collect();
        let here = here.replace("(ui,look,", "(ui, look, ");
        for part in here
            .split("#[cfg(test)]")
            .next()
            .unwrap()
            .split("(ui, look, \"")
            .skip(1)
        {
            let (before, label) = (here.split(part).next().unwrap(), part.split('"').next().unwrap());
            if label.is_empty()
                || !["row", "toggle", "slider", "percent", "slide", "share"]
                    .iter()
                    .any(|f| before.trim_end_matches("(ui, look, \"").ends_with(f))
            {
                continue;
            }
            assert!(
                ALL.iter().any(|a| a.0 == label)
                    || ["No apps yet", "Nothing found", "No controls", "No other monitor"].contains(&label),
                "{label} is not listed"
            );
        }
    }
    #[test]
    fn every_symbol_has_a_picture() {
        let ctx = gpu::context();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let all = ALL.iter().map(|a| (a.0, a.1)).chain(PAGES.iter().map(|p| (p.1, p.2)));
        for (name, glyph) in all.filter(|a| a.1 != crate::glyph::WINDOWS) {
            assert!(
                ctx.fonts_mut(|f| f.has_glyphs(&gpu::icons(18.0), glyph)),
                "{name} shows an empty box"
            );
        }
        assert!(!ctx.fonts_mut(|f| f.has_glyphs(&gpu::icons(18.0), "\u{E782}")));
    }
    #[test]
    fn sliders_follow_the_pointer() {
        let (low, high) = (drag(400.0, 330.0), drag(400.0, 470.0));
        assert!(low < 45.0 && high > 70.0, "{low} {high}");
    }
    #[test]
    fn long_notes_get_a_taller_row() {
        let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
            let (none, one, two) = (tall(ui, ""), tall(ui, "Short"), tall(ui, &"word ".repeat(20)));
            assert!(none < one && one == 66.0 && two > one + 10.0, "{none} {one} {two}");
        });
        out.textures_delta.clear();
    }
    #[test]
    fn the_title_has_our_icon() {
        let i = badge(25).expect("it can be read");
        assert_eq!(i.resolution(), [25, 25]);
        assert!(i.pixels()[12 * 25 + 12].a() == 255 && i.pixels()[0].a() < 40);
    }
    #[test]
    fn every_page_has_its_place() {
        for (p, name, _) in PAGES {
            assert!(
                ALL.iter().any(|a| a.2 == p) || p == Page::Apps,
                "nothing to find on {name}"
            );
        }
        for (p, _) in GROUPS {
            assert!(PAGES.iter().any(|x| x.0 == p));
        }
        assert_eq!(matching("theme")[0].2, Page::Looks);
    }
}
