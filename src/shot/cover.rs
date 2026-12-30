// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What every monitor shows while something is chosen: the picture of it, and the choosing on top of that.
use super::pick::{Area, Pick};
use super::screen::Picture;
use crate::gpu::{self, Gpu, UiSurface};
use crate::win;
use egui::{Color32, Rect, pos2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::{CustomCursor, Window};

/// The window that lies over a whole monitor. One point in it is one pixel, so that everything lies exactly on them.
pub struct Cover {
    pub window: Arc<Window>,
    pub hwnd: isize,
    pub screen: Area,
    /// How large things are on this monitor.
    pub z: f32,
    ctx: egui::Context,
    surface: UiSurface,
    still: Option<(egui::TextureId, wgpu::Texture)>,
    pub stale: bool,
    /// For areas and for windows, and the scale they are made for.
    pointers: Option<(f32, [CustomCursor; 2])>,
    left: Instant,
}
impl Cover {
    pub fn new(gpu: &Gpu, (window, hwnd): (Arc<Window>, isize)) -> Self {
        win::no_menu(hwnd);
        let mut surface = UiSurface::new(gpu, window.clone(), false);
        // What was on the screen has to look exactly the same.
        let options = egui_wgpu::RendererOptions {
            dithering: false,
            ..Default::default()
        };
        surface.egui = egui_wgpu::Renderer::new(&gpu.device, gpu::SURFACE_FORMAT, options);
        Self {
            window,
            hwnd,
            screen: (0, 0, 1, 1),
            z: 1.0,
            ctx: gpu::context(),
            surface,
            still: None,
            stale: true,
            pointers: None,
            left: Instant::now(),
        }
    }
    /// Takes its place over this monitor with its part of the picture, still unseen.
    pub fn take(&mut self, gpu: &Gpu, all: &Picture, (screen, z): (Area, f32)) {
        self.forget();
        (self.screen, self.z, self.stale) = (screen, z, true);
        let (w, h) = ((screen.2 - screen.0) as u32, (screen.3 - screen.1) as u32);
        self.surface.resize(gpu, w, h);
        win::place(self.hwnd, screen.0, screen.1, w as i32, h as i32);
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: gpu::SURFACE_FORMAT,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let row = all.size().0 * 4;
        let first = (screen.1 - all.area.1) as u64 * row as u64 + (screen.0 - all.area.0) as u64 * 4;
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &all.px,
            wgpu::TexelCopyBufferLayout {
                offset: first,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
            size,
        );
        let view = tex.create_view(&Default::default());
        let id = self
            .surface
            .egui
            .register_native_texture(&gpu.device, &view, wgpu::FilterMode::Nearest);
        self.still = Some((id, tex));
    }
    pub fn show(&self, gpu: &Gpu) {
        self.surface.show(gpu);
        win::stay_on_top(self.hwnd);
    }
    /// Nothing of the screen is kept longer than needed.
    pub fn hide(&mut self) {
        win::set_visible(self.hwnd, false);
        self.forget();
        self.left = Instant::now();
    }
    fn forget(&mut self) {
        if let Some((id, tex)) = self.still.take() {
            self.surface.egui.free_texture(&id);
            tex.destroy();
        }
    }
    /// Unused for this long, it gives back the memory of its pictures.
    pub fn rest(&mut self, gpu: &Gpu, after: Duration) {
        if self.still.is_none() && self.left.elapsed() > after {
            self.surface.resize(gpu, 1, 1);
        }
    }
    /// The mouse pointer for areas, or the one for windows and screens.
    pub fn point(&mut self, el: &winit::event_loop::ActiveEventLoop, area: bool) {
        if self.pointers.as_ref().is_none_or(|p| p.0 != self.z) {
            let make = |(px, n, hot): (Vec<u8>, u16, u16)| {
                let source = CustomCursor::from_rgba(px, n, n, hot, hot).expect("a pointer");
                el.create_custom_cursor(source)
            };
            let both = [super::pointer::crosshair(self.z), super::pointer::camera(self.z)].map(make);
            self.pointers = Some((self.z, both));
        }
        if let Some((_, [plus, camera])) = &self.pointers {
            self.window.set_cursor(if area { plus.clone() } else { camera.clone() });
        }
    }
    pub fn paint(&mut self, gpu: &Gpu, pick: &Pick) {
        let still = self.still.as_ref().map(|s| s.0);
        let size = (self.surface.config.width, self.surface.config.height);
        let all = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(size.0 as f32, size.1 as f32));
        let accent = crate::accent::on(true);
        let out = gpu::paint_frame(&self.ctx, size, 1.0, |p| {
            if let Some(id) = still {
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                p.image(id, all, whole, Color32::WHITE);
            }
            pick.paint(p, still, self.screen, self.z, accent);
        });
        self.stale = !self.surface.paint(gpu, &self.ctx, out, gpu::nothing);
    }
}
