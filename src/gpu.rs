// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! One shared wgpu device, and `GlassSurface`: a see-through window that draws Liquid Glass
//! with egui text and icons on top.
use crate::config::Surface;
use crate::skin::Skin;
use crate::win;
use liquid_rust::{Frame, Renderer as Liquid, Scene};
use std::sync::Arc;
use windows::Win32::Graphics::DirectComposition::*;
use windows::core::Interface;
use winit::window::Window;

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// See `no_gaps`.
    gaps: bool,
}

/// What stands for nothing in a picture that is laid over others, and in what lies behind the glass, whose alpha says
/// that there is no glass. Neither can be seen.
const CLEAR: [u8; 4] = [0, 0, 0, 1];
const BLACK: [u8; 4] = [0, 0, 1, 0];
/// Some of Intel's graphics leave out every 4 x 4 pixels of a picture that are nothing but zeros, and show what the
/// memory held before: red or purple boxes around symbols. So there are none for them. The same as in
/// https://github.com/gfx-rs/wgpu/issues/3552.
fn no_gaps(px: &mut [u8], instead: [u8; 4]) {
    for p in px.chunks_exact_mut(4) {
        if p == [0; 4] {
            p.copy_from_slice(&instead);
        }
    }
}

const GLASS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const SURFACE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

// liquid-rust paints glass over an opaque copy of the backdrop. The backdrop is uploaded with
// alpha 0, so the target's alpha ends up being exactly the glass (and shadow) coverage, and the
// untouched backdrop can be subtracted again. What remains is glass alone, premultiplied.
const COMPOSITE: &str = r#"
@group(0) @binding(0) var glass: texture_2d<f32>;
@group(0) @binding(1) var back: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let t = textureLoad(glass, vec2i(pos.xy), 0);
    // Where a sum has no result, graphics cards of different makers show different colours. Clear is always right.
    if any((bitcast<vec4u>(t) & vec4u(0x7f800000u)) == vec4u(0x7f800000u)) { return vec4f(0.0); }
    let a = clamp(t.a, 0.0, 1.0);
    if a < 0.002 { return vec4f(0.0); }
    let c = textureLoad(back, vec2i(pos.xy), 0).rgb;
    let s = clamp((t.rgb - c * (1.0 - a)) / a, vec3f(0.0), vec3f(1.0));
    let e = select(1.055 * pow(s, vec3f(1.0 / 2.4)) - 0.055, s * 12.92, s <= vec3f(0.0031308));
    return vec4f(e * a, a);
}"#;

/// Glass in the shape of a picture (see `clear::pane`), over whatever the scene has drawn.
const PANES: &str = r#"
struct V { @builtin(position) pos: vec4f, @location(0) uv: vec2f, @location(1) look: vec4f, @location(2) light: vec2f, @location(3) mixin: vec4f }
@group(0) @binding(0) var below: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;
@group(1) @binding(0) var shape: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32, @location(0) rect: vec4f, @location(1) look: vec4f, @location(2) light: vec2f, @location(3) mixin: vec4f) -> V {
    let uv = vec2f(f32(i & 1u), f32(i >> 1u));
    return V(vec4f(mix(rect.xy, rect.zw, uv), 0.0, 1.0), uv, look, light, mixin);
}
// look: how far it bends in px, highlight, opacity, blur in px; mixin: a colour and how much of it
@fragment fn fs(v: V) -> @location(0) vec4f {
    let m = textureSampleLevel(shape, linear, v.uv, 0.0);
    let n = (m.rg * 255.0 - 128.0) / 127.0;
    let steep = length(n);
    let at = v.pos.xy + n * v.look.x;
    let size = vec2f(textureDimensions(below));
    var c = vec3f(0.0);
    for (var i = 0; i < 12; i++) {
        let a = f32(i) * 2.399963;
        c += textureSampleLevel(below, linear, (at + vec2f(cos(a), sin(a)) * sqrt((f32(i) + 0.5) / 12.0) * v.look.w) / size, 0.0).rgb;
    }
    c = pow(max(c / 12.0, vec3f(0.0)), vec3f(1.0 / 2.2));
    // A thin line of light, strongest where the edge faces the light and right opposite.
    let facing = dot(n / max(steep, 0.001), v.light);
    let rim = smoothstep(0.25, 0.85, steep) * (0.22 + 0.78 * facing * facing);
    c = mix(c, v.mixin.rgb, v.mixin.a);
    c = mix(c, vec3f(1.0), clamp(rim * v.look.y, 0.0, 0.95));
    let a = m.a * v.look.z;
    let all = a + (1.0 - a) * m.b * v.look.z * 0.3;
    return vec4f(pow(c, vec3f(2.2)) * a / max(all, 0.001), all);
}"#;

/// Flat colour, or colour and grain over what the glass has blurred, in a rounded rectangle.
const PLATES: &str = r#"
struct V { @builtin(position) pos: vec4f, @location(0) area: vec4f, @location(1) tint: vec4f, @location(2) look: vec4f }
@group(0) @binding(0) var below: texture_2d<f32>;
fn enc(c: vec3f) -> vec3f { return select(1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308)); }
fn dec(c: vec3f) -> vec3f { return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045)); }
@vertex fn vs(@builtin(vertex_index) i: u32, @location(0) area: vec4f, @location(1) tint: vec4f, @location(2) look: vec4f) -> V {
    let p = mix(area.xy - 1.0, area.zw + 1.0, vec2f(f32(i & 1u), f32(i >> 1u))) / vec2f(textureDimensions(below));
    return V(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), area, tint, look);
}
// look: corner radius in px, brightness of the outline, 1 for acrylic, opacity
@fragment fn fs(v: V) -> @location(0) vec4f {
    let p = v.pos.xy;
    let half = (v.area.zw - v.area.xy) * 0.5;
    let r = min(v.look.x, min(half.x, half.y));
    let q = abs(p - (v.area.xy + v.area.zw) * 0.5) - half + r;
    let d = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
    let cov = clamp(0.5 - d, 0.0, 1.0) * v.look.w;
    let ring = clamp(1.0 - abs(d + 0.5), 0.0, 1.0) * 0.13;
    let line = vec3f(v.look.y);
    if v.look.z > 0.5 {
        let b = textureLoad(below, vec2i(p), 0);
        let grain = fract(sin(dot(floor(p), vec2f(12.9898, 78.233))) * 43758.547) - 0.5;
        let c = mix(mix(enc(b.rgb), v.tint.rgb, v.tint.a) + grain * 0.035, line, ring);
        return vec4f(dec(clamp(c, vec3f(0.0), vec3f(1.0))), cov * b.a);
    }
    let a = ring + v.tint.a * (1.0 - ring);
    return vec4f(dec(mix(v.tint.rgb, line, ring / max(a, 0.001))), a * cov);
}"#;

/// A tinted or acrylic surface, in points.
pub struct Plate {
    pub rect: egui::Rect,
    pub radius: f32,
    pub skin: Skin,
    pub opacity: f32,
}
impl Plate {
    /// None for skins that have no plate.
    pub fn new(rect: egui::Rect, radius: f32, skin: Skin, opacity: f32) -> Option<Self> {
        matches!(skin.kind, Surface::Tinted | Surface::Acrylic).then_some(Self {
            rect,
            radius,
            skin,
            opacity,
        })
    }
}

/// The graphics card the main monitor is connected to. Laptops often have two: drawn on the other one, every picture
/// has to be carried over first, which costs time and battery and shows.
fn beside_the_screen(instance: &wgpu::Instance) -> Option<wgpu::Adapter> {
    use windows::Win32::Graphics::Dxgi::*;
    // Windows lists the one with the main monitor first.
    let main = unsafe {
        let all: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        all.EnumAdapters1(0).ok()?.GetDesc1().ok()?
    };
    pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12))
        .into_iter()
        .find(|a| {
            let i = a.get_info();
            (i.vendor, i.device) == (main.VendorId, main.DeviceId) && i.device_type != wgpu::DeviceType::Cpu
        })
}

/// The graphics card was reset, its driver updated or it was taken out: nothing can be drawn any more.
pub static LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
impl Gpu {
    pub fn new() -> Self {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12;
        // DirectComposition swapchains are the ones that can be transparent on Windows.
        desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(desc);
        // The full test can be drawn with the processor, to compare two makers' pictures.
        let slow = win::AWAY != 0 && std::env::var_os("MACLARP_PROCESSOR").is_some();
        let near = if slow { None } else { beside_the_screen(&instance) };
        let adapter = near
            .map_or_else(
                || {
                    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                        force_fallback_adapter: slow,
                        power_preference: wgpu::PowerPreference::HighPerformance,
                        ..Default::default()
                    }))
                },
                Ok,
            )
            .or_else(|_| {
                // No graphics card of that kind: Windows can draw it with the processor.
                crate::config::log("no DirectX 12 graphics card; drawing with the processor");
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    force_fallback_adapter: true,
                    ..Default::default()
                }))
            })
            .expect("DirectX 12");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            // Otherwise it sets hundreds of megabytes aside, which is meant for games.
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .expect("a DirectX 12 device");
        device.set_device_lost_callback(|_, _| LOST.store(true, std::sync::atomic::Ordering::Relaxed));
        const INTEL: u32 = 0x8086;
        let forced = win::AWAY != 0 && std::env::var_os("MACLARP_NO_GAPS").is_some();
        let gaps = adapter.get_info().vendor == INTEL || forced;
        Self {
            instance,
            adapter,
            device,
            queue,
            gaps,
        }
    }
    /// Sends one of egui's pictures to the graphics card.
    fn give(&self, to: &mut egui_wgpu::Renderer, id: egui::TextureId, d: &egui::epaint::ImageDelta) {
        let egui::ImageData::Color(img) = &d.image;
        if !self.gaps || !img.pixels().contains(&egui::Color32::TRANSPARENT) {
            return to.update_texture(&self.device, &self.queue, id, d);
        }
        let mut img = egui::ColorImage::clone(img);
        let [r, g, b, a] = CLEAR;
        for p in img.pixels_mut() {
            if *p == egui::Color32::TRANSPARENT {
                *p = egui::Color32::from_rgba_premultiplied(r, g, b, a);
            }
        }
        let d = egui::epaint::ImageDelta {
            image: img.into(),
            ..d.clone()
        };
        to.update_texture(&self.device, &self.queue, id, &d);
    }
}

/// The colour effect that `Blend` tells of.
fn no_overlay(device: &IDCompositionDesktopDevice) -> windows::core::Result<IDCompositionColorMatrixEffect> {
    unsafe {
        let same = device.cast::<IDCompositionDevice3>()?.CreateColorMatrixEffect()?;
        for i in 0..3 {
            // Not quite one, or Windows could see that it does nothing.
            same.SetMatrixElement2(i, i, 0.99999)?;
        }
        Ok(same)
    }
}
/// Puts what is drawn into a see-through window. Windows may hand such a window to the graphics card as a layer of its
/// own (an overlay), and some drivers then lose what is half transparent in it: it is in every screenshot, but not on
/// the monitor. A colour effect is something no overlay can do, so Windows always blends the window itself. This one
/// changes no colour.
pub struct Blend {
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
}
impl Blend {
    fn new(window: isize) -> windows::core::Result<Self> {
        unsafe {
            let device: IDCompositionDesktopDevice = DCompositionCreateDevice3(None)?;
            let target = device.CreateTargetForHwnd(win::hwnd(window), false)?;
            let visual = device.CreateVisual()?;
            visual.SetEffect(&no_overlay(&device)?)?;
            target.SetRoot(&visual)?;
            Ok(Self {
                device,
                _target: target,
                visual,
            })
        }
    }
    /// The same for whoever draws without wgpu.
    pub fn of(window: isize, picture: &windows::core::IUnknown) -> windows::core::Result<Self> {
        let b = Self::new(window)?;
        unsafe {
            b.visual.SetContent(picture)?;
            b.device.Commit()?;
        }
        Ok(b)
    }
}

/// Swapchain plus egui painting; all a normal window needs.
pub struct UiSurface {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    pub egui: egui_wgpu::Renderer,
    window: isize,
    /// These have to stay for as long as the surface does.
    _blend: Option<Blend>,
    _window: Arc<Window>,
    /// Whether its last picture came to the monitor as an overlay, and how many there have been.
    overlay: (bool, u32),
}

impl UiSurface {
    pub fn new(gpu: &Gpu, window: Arc<Window>, transparent: bool) -> Self {
        let size = window.inner_size();
        let id = crate::handle(&window);
        let blend = transparent.then(|| Blend::new(id)).and_then(|b| {
            b.inspect_err(|e| crate::config::log(&format!("windows are blended the usual way: {e}")))
                .ok()
        });
        let own = blend.as_ref().and_then(|b| {
            let visual = wgpu::SurfaceTargetUnsafe::CompositionVisual(b.visual.as_raw());
            unsafe { gpu.instance.create_surface_unsafe(visual) }.ok()
        });
        let blend = blend.filter(|_| own.is_some());
        let surface = own.unwrap_or_else(|| gpu.instance.create_surface(window.clone()).expect("window surface"));
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .expect("surface config");
        config.format = SURFACE_FORMAT;
        #[cfg(feature = "offscreen")]
        {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        // The clock already draws once per picture, so this is no delay; it only keeps a hiccup of
        // Windows from stopping everything that moves.
        config.desired_maximum_frame_latency = 2;
        config.alpha_mode = if transparent {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else {
            wgpu::CompositeAlphaMode::Auto
        };
        surface.configure(&gpu.device, &config);
        // The surface is in it from here on.
        if let Some(b) = &blend {
            let _ = unsafe { b.device.Commit() };
        }
        let egui = egui_wgpu::Renderer::new(&gpu.device, SURFACE_FORMAT, egui_wgpu::RendererOptions::default());
        Self {
            surface,
            config,
            egui,
            window: id,
            _blend: blend,
            _window: window,
            overlay: (false, 0),
        }
    }
    /// Notes in the log when Windows makes an overlay of this window.
    fn look(&mut self) {
        use windows::Win32::Graphics::Dxgi::*;
        self.overlay.1 = self.overlay.1.wrapping_add(1);
        if win::AWAY != 0 || !self.overlay.1.is_multiple_of(20) {
            return;
        }
        let mut s = DXGI_FRAME_STATISTICS_MEDIA::default();
        let known = unsafe {
            self.surface
                .as_hal::<wgpu::hal::api::Dx12>()
                .and_then(|h| h.swap_chain())
                .and_then(|c| c.cast::<IDXGISwapChainMedia>().ok())
                .is_some_and(|c| c.GetFrameStatisticsMedia(&mut s).is_ok())
        };
        let now = known && s.CompositionMode == DXGI_FRAME_PRESENTATION_MODE_OVERLAY;
        if now != self.overlay.0 {
            self.overlay.0 = now;
            let size = (self.config.width, self.config.height);
            crate::config::log(&format!("the window of {size:?} is an overlay: {now}"));
        }
    }
    pub fn resize(&mut self, gpu: &Gpu, w: u32, h: u32) -> bool {
        let (w, h) = (w.max(1), h.max(1));
        if (self.config.width, self.config.height) == (w, h) {
            return false;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&gpu.device, &self.config);
        true
    }
    /// Shows its window with what was drawn last. Windows shows whatever is in it already, so that has to be done first;
    /// a busy graphics card, as with a game, takes its time.
    pub fn show(&self, gpu: &Gpu) {
        if win::AWAY == 0 {
            let _ = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_millis(60)),
            });
        }
        win::next_picture();
        win::set_visible(self.window, true);
    }
    /// Hides its window and leaves nothing in it: however slow the graphics card is, there is nothing old to be seen
    /// once the window is back.
    pub fn hide(&mut self, gpu: &Gpu, ctx: &egui::Context, scale: f32) {
        win::set_visible(self.window, false);
        self.wipe(gpu, ctx, scale);
    }
    fn wipe(&mut self, gpu: &Gpu, ctx: &egui::Context, scale: f32) {
        let out = paint_frame(ctx, (self.config.width, self.config.height), scale, |_| {});
        self.paint(gpu, ctx, out, nothing);
    }
    /// Shows its window with nothing in it, for one that slides in.
    pub fn show_empty(&mut self, gpu: &Gpu, ctx: &egui::Context, scale: f32) {
        self.wipe(gpu, ctx, scale);
        self.show(gpu);
    }
    /// Draws one frame. `under` records whatever goes below the UI and must fill the view.
    /// Returns false when the swapchain had nothing to draw to; try again next tick.
    pub fn paint(
        &mut self,
        gpu: &Gpu,
        ctx: &egui::Context,
        mut out: egui::FullOutput,
        under: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) -> bool {
        use wgpu::CurrentSurfaceTexture as T;
        // Texture updates come once: apply them even when this frame can't be shown.
        for (id, deltas) in &out.textures_delta.set {
            for d in deltas {
                gpu.give(&mut self.egui, *id, d);
            }
        }
        let next = {
            let _t = crate::clock::timed("wait for display");
            match self.surface.get_current_texture() {
                // Once more at once, or a window that is about to show would show nothing.
                T::Outdated | T::Lost => {
                    self.surface.configure(&gpu.device, &self.config);
                    self.surface.get_current_texture()
                }
                t => t,
            }
        };
        let shown = match next {
            T::Success(t) | T::Suboptimal(t) => Some(t),
            T::Outdated | T::Lost => {
                self.surface.configure(&gpu.device, &self.config);
                None
            }
            _ => None,
        };
        let drawn = shown.is_some();
        if let Some(tex) = shown {
            let view = tex.texture.create_view(&Default::default());
            let _t = crate::clock::timed("draw");
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            under(&mut enc, &view);
            let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.config.width, self.config.height],
                pixels_per_point: out.pixels_per_point,
            };
            let extra = self
                .egui
                .update_buffers(&gpu.device, &gpu.queue, &mut enc, &jobs, &screen);
            {
                let mut pass = pass(&mut enc, &view, wgpu::LoadOp::Load).forget_lifetime();
                self.egui.render(&mut pass, &jobs, &screen);
            }
            #[cfg(feature = "offscreen")]
            let copy = shots::copy(gpu, &mut enc, &tex.texture);
            gpu.queue.submit(extra.into_iter().chain([enc.finish()]));
            #[cfg(feature = "offscreen")]
            shots::keep(gpu, self.window, copy, (self.config.width, self.config.height));
            gpu.queue.present(tex);
            self.look();
            // About to be shown: slower cards may not be done yet, and what was there before would flash up.
            if win::AWAY == 0 && !win::is_shown(self.window) {
                let _t = crate::clock::timed("first picture");
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            }
        }
        for id in &out.textures_delta.free {
            self.egui.free_texture(id);
        }
        out.textures_delta.clear();
        drawn
    }
}

/// What every window drew last, for the full test.
#[cfg(feature = "offscreen")]
pub mod shots {
    use super::*;
    pub static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub static ALL: std::sync::Mutex<std::collections::BTreeMap<isize, image::RgbaImage>> =
        std::sync::Mutex::new(std::collections::BTreeMap::new());
    pub fn copy(gpu: &Gpu, enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture) -> Option<wgpu::Buffer> {
        if !ON.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let row = (tex.width() * 4).next_multiple_of(256);
        let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * tex.height()) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &b,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            tex.size(),
        );
        Some(b)
    }
    pub fn keep(gpu: &Gpu, window: isize, b: Option<wgpu::Buffer>, (w, h): (u32, u32)) {
        let Some(b) = b else { return };
        b.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let row = (w * 4).next_multiple_of(256) as usize;
        let data = b.slice(..).get_mapped_range().unwrap();
        let px: Vec<u8> = data
            .chunks(row)
            .flat_map(|r| r[..w as usize * 4].chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]))
            .collect();
        ALL.lock()
            .unwrap()
            .insert(window, image::RgbaImage::from_raw(w, h, px).unwrap());
    }
}

/// Moves the glass on. A scene takes at most a thirtieth of a second at once, less than one picture of some displays.
pub fn flow(scene: &mut Scene, mut dt: f32) -> bool {
    const MOST: f32 = 1.0 / 30.0;
    while dt > MOST {
        scene.update(MOST);
        dt -= MOST;
    }
    scene.update(dt)
}

/// The same for a window that fades out within `out` seconds. Left to itself its glass takes longer than that: a good
/// part of it would still be there without anything on it, and then go all at once.
pub fn fade_away(scene: &mut Scene, dt: f32, out: f32) {
    // By then less than a hundredth is left.
    const TAKES: f32 = 0.34;
    flow(scene, dt * TAKES / out);
}

/// What is under a window's drawing when nothing is: it starts out clear.
pub fn nothing(enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
    drop(pass(enc, view, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)));
}
pub fn pass<'a>(
    enc: &'a mut wgpu::CommandEncoder,
    view: &'a wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Takes out the thin red and blue edges Windows gives text (ClearType): bent by the glass they
/// turn into coloured smears. Brightness stays as sharp as it is; colour is averaged over a few
/// pixels along the row, where those edges cancel each other out and real colours don't change.
pub fn plain_text(px: &[u8], width: usize, out: &mut Vec<u8>) {
    out.clear();
    out.extend_from_slice(px);
    if width > 0 {
        in_bands(px, out, width * 4, |px, out| plain_rows(px, out, width));
    }
}
/// The same into a picture of its own.
#[cfg(test)]
pub fn plain_copy(px: &[u8], width: usize) -> Vec<u8> {
    let mut out = vec![];
    plain_text(px, width, &mut out);
    out
}
/// Large pictures are worked on in four parts at once, or one would take longer than the display shows it.
pub fn in_bands(px: &[u8], out: &mut [u8], row: usize, work: impl Fn(&[u8], &mut [u8]) + Sync) {
    let rows = px.len() / row;
    if px.len() < 300_000 || rows < 4 {
        return work(px, out);
    }
    let part = rows.div_ceil(4) * row;
    let work = &work;
    together(
        px.chunks(part)
            .zip(out.chunks_mut(part))
            .map(|(a, b)| Box::new(move || work(a, b)) as Job)
            .collect(),
    );
}
type Job<'a> = Box<dyn FnOnce() + Send + 'a>;
/// Does all of these at once, on threads that stay: graphics drivers keep something for every thread there ever was,
/// and with some for every picture that became gigabytes.
fn together(mut jobs: Vec<Job>) {
    use std::sync::mpsc::{Receiver, Sender, channel};
    type Work = (Job<'static>, Sender<()>);
    static HANDS: std::sync::OnceLock<Vec<std::sync::Mutex<Sender<Work>>>> = std::sync::OnceLock::new();
    let hands = HANDS.get_or_init(|| {
        let hand = |_| {
            let (tx, rx) = channel::<Work>();
            let _ = std::thread::Builder::new().name("pictures".into()).spawn(move || {
                for (job, done) in rx {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    drop(done);
                }
            });
            std::sync::Mutex::new(tx)
        };
        (0..3).map(hand).collect()
    });
    /// Waits until everybody is done, whatever happens here.
    struct Wait(Receiver<()>);
    impl Drop for Wait {
        fn drop(&mut self) {
            while self.0.recv().is_ok() {}
        }
    }
    let mine = jobs.pop();
    let (done, all) = channel();
    let wait = Wait(all);
    for (i, job) in jobs.into_iter().enumerate() {
        // SAFETY: `wait` lets nobody leave before every job is over and dropped, so what they borrow is still there.
        let job = unsafe { std::mem::transmute::<Job<'_>, Job<'static>>(job) };
        let to = hands[i % hands.len()].lock().unwrap_or_else(|e| e.into_inner());
        // Without that thread it is done here.
        if let Err(e) = to.send((job, done.clone())) {
            (e.0.0)();
        }
    }
    drop(done);
    if let Some(job) = mine {
        job();
    }
    drop(wait);
}
fn plain_rows(px: &[u8], out: &mut [u8], width: usize) {
    const R: usize = 4;
    // How far red and blue are from the brightness, with the row's ends repeated around it.
    let (mut y, mut u, mut v) = (vec![0i16; width], vec![0i16; width + 2 * R], vec![0i16; width + 2 * R]);
    let (mut mu, mut mv) = (vec![0i16; width], vec![0i16; width]);
    let soften = |from: &[i16], to: &mut [i16]| {
        for (t, w) in to.iter_mut().zip(from.windows(2 * R + 1)) {
            *t = (w[0] + w[8] + 2 * (w[1] + w[2] + w[3] + w[4] + w[5] + w[6] + w[7]) + 8) >> 4;
        }
    };
    for (row, to) in px.chunks_exact(width * 4).zip(out.chunks_exact_mut(width * 4)) {
        for (x, p) in row.chunks_exact(4).enumerate() {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            let l = (77 * r + 150 * g + 29 * b) >> 8;
            (y[x], u[x + R], v[x + R]) = (l as i16, (r - l) as i16, (b - l) as i16);
        }
        for c in [&mut u, &mut v] {
            let (a, z) = (c[R], c[width + R - 1]);
            c[..R].fill(a);
            c[width + R..].fill(z);
        }
        soften(&u, &mut mu);
        soften(&v, &mut mv);
        for (o, (l, (a, b))) in to.chunks_exact_mut(4).zip(y.iter().zip(mu.iter().zip(&mv))) {
            let (l, a, b) = (*l as i32, *a as i32, *b as i32);
            o[0] = (l + a).clamp(0, 255) as u8;
            o[1] = (l - ((131 * a + 49 * b) >> 8)).clamp(0, 255) as u8;
            o[2] = (l + b).clamp(0, 255) as u8;
        }
    }
}

struct Layers {
    size: (u32, u32),
    content: wgpu::Texture,
    content_view: wgpu::TextureView,
    glass: wgpu::Texture,
    glass_view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    /// A copy of the glass so far, for panes to bend, and its bind group.
    below: wgpu::Texture,
    below_bind: wgpu::BindGroup,
    plate_bind: wgpu::BindGroup,
}

/// A picture-shaped piece of glass: its shape from `GlassSurface::shape` and where it goes.
pub struct Pane {
    pub shape: wgpu::BindGroup,
    pub rect: egui::Rect,
    pub bend: f32,
    pub highlight: f32,
    pub angle: f32,
    pub opacity: f32,
    pub blur: f32,
    pub mixin: [f32; 4],
}

pub struct GlassSurface {
    pub ui: UiSurface,
    liquid: Liquid,
    composite: wgpu::RenderPipeline,
    panes: wgpu::RenderPipeline,
    plates: wgpu::RenderPipeline,
    /// Stands in for the scene where nothing is made of glass.
    empty: Scene,
    layers: Layers,
    content_changed: bool,
    /// Shows what is behind it just as it is, text too.
    pub exact: bool,
    /// Used for every picture: Windows takes long to hand out a fresh megabyte.
    scratch: Vec<u8>,
    /// When it was last drawn.
    used: std::time::Instant,
}

impl GlassSurface {
    pub fn new(gpu: &Gpu, window: Arc<Window>) -> Self {
        let ui = UiSurface::new(gpu, window, true);
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("composite"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE.into()),
        });
        let composite = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("composite"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(SURFACE_FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("panes"),
            source: wgpu::ShaderSource::Wgsl(PANES.into()),
        });
        let blend = |src, dst| wgpu::BlendComponent {
            src_factor: src,
            dst_factor: dst,
            operation: wgpu::BlendOperation::Add,
        };
        use wgpu::BlendFactor::{One, OneMinusSrcAlpha, SrcAlpha};
        let panes = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("panes"), layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 56, step_mode: wgpu::VertexStepMode::Instance, attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x2, 3 => Float32x4] })] },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: GLASS_FORMAT, blend: Some(wgpu::BlendState { color: blend(SrcAlpha, OneMinusSrcAlpha), alpha: blend(One, OneMinusSrcAlpha) }), write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() }, depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
        });
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plates"),
            source: wgpu::ShaderSource::Wgsl(PLATES.into()),
        });
        let plates = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("plates"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 48,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: GLASS_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: blend(SrcAlpha, OneMinusSrcAlpha),
                        alpha: blend(One, OneMinusSrcAlpha),
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let layers = Self::layers(gpu, &composite, &panes, &plates, (ui.config.width, ui.config.height));
        Self {
            liquid: Liquid::new(&gpu.device, GLASS_FORMAT),
            ui,
            composite,
            panes,
            plates,
            empty: Scene::new(),
            layers,
            content_changed: true,
            exact: false,
            scratch: vec![],
            used: std::time::Instant::now(),
        }
    }

    fn layers(
        gpu: &Gpu,
        pipeline: &wgpu::RenderPipeline,
        panes: &wgpu::RenderPipeline,
        plates: &wgpu::RenderPipeline,
        size: (u32, u32),
    ) -> Layers {
        let make = |format, usage| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let content = make(wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureUsages::COPY_DST);
        let content_view = content.create_view(&Default::default());
        let glass = make(
            GLASS_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let glass_view = glass.create_view(&Default::default());
        let below = make(GLASS_FORMAT, wgpu::TextureUsages::COPY_DST);
        let linear = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let below_bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &panes.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&below.create_view(&Default::default())),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&linear),
                },
            ],
        });
        let plate_bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &plates.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&below.create_view(&Default::default())),
            }],
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&glass_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&content_view),
                },
            ],
        });
        Layers {
            size,
            content,
            content_view,
            glass,
            glass_view,
            bind,
            below,
            below_bind,
            plate_bind,
        }
    }

    /// Uploads the shape of a pane.
    pub fn shape(&self, gpu: &Gpu, img: &image::RgbaImage) -> wgpu::BindGroup {
        let size = wgpu::Extent3d {
            width: img.width(),
            height: img.height(),
            depth_or_array_layers: 1,
        };
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut px = std::borrow::Cow::Borrowed(img.as_raw().as_slice());
        if gpu.gaps {
            no_gaps(px.to_mut(), CLEAR);
        }
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &px,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(img.width() * 4),
                rows_per_image: None,
            },
            size,
        );
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.panes.get_bind_group_layout(1),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&tex.create_view(&Default::default())),
            }],
        })
    }

    /// Runs one empty frame so text can be measured before the first real one.
    pub fn warm(mut self, gpu: &Gpu, ctx: &egui::Context, scale: f32) -> Self {
        let mut out = paint_frame(ctx, (8, 8), scale, |_| {});
        for (id, deltas) in &out.textures_delta.set {
            for d in deltas {
                gpu.give(&mut self.ui.egui, *id, d);
            }
        }
        out.textures_delta.clear();
        self
    }

    pub fn size(&self) -> (u32, u32) {
        self.layers.size
    }

    /// Returns true when the size changed, which also empties the backdrop.
    pub fn resize(&mut self, gpu: &Gpu, w: u32, h: u32) -> bool {
        if !self.ui.resize(gpu, w, h) {
            return false;
        }
        self.layers = Self::layers(
            gpu,
            &self.composite,
            &self.panes,
            &self.plates,
            (self.ui.config.width, self.ui.config.height),
        );
        self.content_changed = true;
        true
    }

    /// For one that nobody sees: gives back all of its pictures, once it wasn't drawn for this long. They are made anew
    /// when it opens, as they are for every other size.
    pub fn rest(&mut self, gpu: &Gpu, ctx: &egui::Context, scale: f32, after: std::time::Duration) {
        if self.used.elapsed() < after || !self.resize(gpu, 1, 1) {
            return;
        }
        self.scratch = vec![];
        // The glass keeps its own until it is drawn in another size.
        let out = paint_frame(ctx, (1, 1), scale, |_| {});
        self.paint(gpu, ctx, out, &Scene::new(), scale, &[], &[]);
    }

    /// `rgba` is `size()` pixels with alpha 0 (see `COMPOSITE`).
    pub fn set_backdrop(&mut self, gpu: &Gpu, rgba: &[u8]) {
        self.set_part(gpu, rgba, 0, self.layers.size.0);
    }
    /// The same for a part of it, `w` pixels wide and as high as it is; the rest stays.
    pub fn set_part(&mut self, gpu: &Gpu, rgba: &[u8], x: u32, w: u32) {
        let (all, h) = self.layers.size;
        if x + w > all || rgba.len() != (w * h * 4) as usize {
            return;
        }
        let own = &mut self.scratch;
        if !self.exact {
            plain_text(rgba, w as usize, own);
        } else if gpu.gaps {
            own.clear();
            own.extend_from_slice(rgba);
        }
        if gpu.gaps {
            no_gaps(own, BLACK);
        }
        let rgba = if self.exact && !gpu.gaps { rgba } else { own };
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y: 0, z: 0 },
                ..self.layers.content.as_image_copy()
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.content_changed = true;
    }

    pub fn paint(
        &mut self,
        gpu: &Gpu,
        ctx: &egui::Context,
        out: egui::FullOutput,
        scene: &Scene,
        scale: f32,
        plates: &[Plate],
        panes: &[Pane],
    ) -> bool {
        self.used = std::time::Instant::now();
        let Self {
            ui,
            liquid,
            composite,
            panes: pipeline,
            plates: plating,
            empty,
            layers,
            content_changed,
            ..
        } = self;
        // A tinted surface has no glass under it.
        let scene = if plates.iter().any(|p| p.skin.kind == Surface::Tinted) {
            empty
        } else {
            scene
        };
        let flat: Vec<u8> = plates
            .iter()
            .flat_map(|p| {
                let (r, [a, b, c]) = (p.rect * scale, p.skin.rgb);
                [
                    r.min.x,
                    r.min.y,
                    r.max.x,
                    r.max.y,
                    a,
                    b,
                    c,
                    p.skin.strength,
                    p.radius * scale,
                    if p.skin.dark { 1.0 } else { 0.0 },
                    if p.skin.kind == Surface::Acrylic { 1.0 } else { 0.0 },
                    p.opacity,
                ]
            })
            .flat_map(f32::to_ne_bytes)
            .collect();
        let flat = (!plates.is_empty()).then(|| {
            let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: flat.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&b, 0, &flat);
            b
        });
        let (w, h) = (layers.size.0 as f32 / scale, layers.size.1 as f32 / scale);
        let data: Vec<u8> = panes
            .iter()
            .flat_map(|p| {
                let (x, y, a) = (
                    |x: f32| x / w * 2.0 - 1.0,
                    |y: f32| 1.0 - y / h * 2.0,
                    p.angle.to_radians(),
                );
                [
                    x(p.rect.min.x),
                    y(p.rect.min.y),
                    x(p.rect.max.x),
                    y(p.rect.max.y),
                    p.bend * scale,
                    p.highlight,
                    p.opacity,
                    p.blur * scale,
                    a.sin(),
                    -a.cos(),
                    p.mixin[0],
                    p.mixin[1],
                    p.mixin[2],
                    p.mixin[3],
                ]
            })
            .flat_map(f32::to_ne_bytes)
            .collect();
        let places = (!panes.is_empty()).then(|| {
            let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: data.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&b, 0, &data);
            b
        });
        let drawn = ui.paint(gpu, ctx, out, |enc, view| {
            liquid.render(
                &gpu.device,
                &gpu.queue,
                enc,
                &Frame {
                    content: &layers.content_view,
                    target: &layers.glass_view,
                    size: layers.size,
                    scale,
                    content_changed: *content_changed,
                },
                scene,
            );
            if let Some(b) = &flat {
                enc.copy_texture_to_texture(
                    layers.glass.as_image_copy(),
                    layers.below.as_image_copy(),
                    layers.glass.size(),
                );
                let mut p = pass(enc, &layers.glass_view, wgpu::LoadOp::Load);
                p.set_pipeline(plating);
                p.set_bind_group(0, &layers.plate_bind, &[]);
                p.set_vertex_buffer(0, b.slice(..));
                p.draw(0..4, 0..plates.len() as u32);
            }
            if let Some(b) = &places {
                enc.copy_texture_to_texture(
                    layers.glass.as_image_copy(),
                    layers.below.as_image_copy(),
                    layers.glass.size(),
                );
                let mut p = pass(enc, &layers.glass_view, wgpu::LoadOp::Load);
                p.set_pipeline(pipeline);
                p.set_bind_group(0, &layers.below_bind, &[]);
                p.set_vertex_buffer(0, b.slice(..));
                for (i, one) in panes.iter().enumerate() {
                    p.set_bind_group(1, &one.shape, &[]);
                    p.draw(0..4, i as u32..i as u32 + 1);
                }
            }
            let mut p = pass(enc, view, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
            p.set_pipeline(composite);
            p.set_bind_group(0, &layers.bind, &[]);
            p.draw(0..3, 0..1);
        });
        if drawn {
            *content_changed = false;
        }
        drawn
    }
}

/// Runs a paint-only egui frame of `w` x `h` pixels.
pub fn paint_frame(
    ctx: &egui::Context,
    (w, h): (u32, u32),
    scale: f32,
    mut draw: impl FnMut(&egui::Painter),
) -> egui::FullOutput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(w as f32, h as f32) / scale,
        )),
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(scale);
    ctx.run_ui(input, |ui| draw(ui.painter()))
}

/// Draws on nothing, without a window, and gives the picture: blue, green, red and alpha, the colours multiplied by it.
/// None if the graphics card can't make one this large.
pub fn layer(gpu: &Gpu, (w, h): (u32, u32), draw: impl FnMut(&egui::Painter)) -> Option<Vec<u8>> {
    let most = gpu.device.limits().max_texture_dimension_2d;
    if w == 0 || h == 0 || w > most || h > most {
        return None;
    }
    let ctx = context();
    let mut egui = egui_wgpu::Renderer::new(&gpu.device, SURFACE_FORMAT, egui_wgpu::RendererOptions::default());
    let mut out = paint_frame(&ctx, (w, h), 1.0, draw);
    for (id, deltas) in &out.textures_delta.set {
        for d in deltas {
            gpu.give(&mut egui, *id, d);
        }
    }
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
        format: SURFACE_FORMAT,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: row as u64 * h as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let jobs = ctx.tessellate(std::mem::take(&mut out.shapes), 1.0);
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [w, h],
        pixels_per_point: 1.0,
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let extra = egui.update_buffers(&gpu.device, &gpu.queue, &mut enc, &jobs, &screen);
    {
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let mut pass = pass(&mut enc, &view, clear).forget_lifetime();
        egui.render(&mut pass, &jobs, &screen);
    }
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        size,
    );
    gpu.queue.submit(extra.into_iter().chain([enc.finish()]));
    out.textures_delta.clear();
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
    let data = buf.slice(..).get_mapped_range().ok()?;
    Some(
        data.chunks(row as usize)
            .flat_map(|r| &r[..w as usize * 4])
            .copied()
            .collect(),
    )
}

/// egui context with Segoe UI (regular as Proportional, semibold as "bold") and the Windows icon font as "icons".
pub fn context() -> egui::Context {
    context_with(&[], &[])
}

/// The same for the menu bar and menus, in Apple's SF Pro when it is installed. It can't be
/// shipped with the app, so Inter, its closest free relative, stands in.
pub fn mac_context() -> egui::Context {
    context_with(
        &[
            "SF-Pro-Text-Regular.otf",
            "SF-Pro-Text-Regular.ttf",
            "SF-Pro-Display-Regular.otf",
            "SF-Pro-Display-Regular.ttf",
            "SF-Pro.ttf",
            "Inter-Regular.ttf",
        ],
        &[
            "SF-Pro-Text-Semibold.otf",
            "SF-Pro-Text-Semibold.ttf",
            "SF-Pro-Display-Semibold.otf",
            "SF-Pro-Display-Semibold.ttf",
            "Inter-SemiBold.ttf",
        ],
    )
}

/// A font file. They are large and never change, so all windows share one copy: Windows' own, where only what is
/// really used of it takes room.
fn font_file(path: &std::path::Path) -> Option<&'static [u8]> {
    type Files = std::collections::HashMap<std::path::PathBuf, &'static [u8]>;
    static READ: std::sync::Mutex<Option<Files>> = std::sync::Mutex::new(None);
    let mut all = READ.lock().unwrap();
    let all = all.get_or_insert_default();
    if let Some(d) = all.get(path) {
        return Some(d);
    }
    let d = win::whole_file(path).or_else(|| Some(&*std::fs::read(path).ok()?.leak()))?;
    all.insert(path.into(), d);
    Some(d)
}
fn context_with(regular: &[&str], semibold: &[&str]) -> egui::Context {
    use egui::{FontData, FontFamily};
    let ctx = egui::Context::default();
    let mut f = egui::FontDefinitions::default();
    // Fonts installed for everyone, then for this user only.
    let folders = [("WINDIR", "Fonts"), ("LOCALAPPDATA", "Microsoft\\Windows\\Fonts")]
        .map(|(v, d)| std::path::PathBuf::from(std::env::var_os(v).unwrap_or_default()).join(d));
    let mut prop = f.families[&FontFamily::Proportional].clone();
    // Song and window titles come in every script.
    let others = ["segoeui.ttf", "msyh.ttc", "malgun.ttf", "seguisym.ttf"]
        .into_iter()
        .filter_map(|n| Some((n, font_file(&folders[0].join(n))?)));
    for (i, (name, data)) in others.enumerate() {
        f.font_data
            .insert(name.to_string(), Arc::new(FontData::from_static(data)));
        prop.insert(i, name.to_string());
    }
    for (name, first, files) in [
        ("ui", regular, &["segoeui.ttf"][..]),
        ("bold", semibold, &["seguisb.ttf", "segoeuib.ttf"]),
        ("icons", &[], &["SegoeIcons.ttf", "segmdl2.ttf"]),
    ] {
        let mut list = prop.clone();
        if let Some(d) = first
            .iter()
            .chain(files)
            .find_map(|n| folders.iter().find_map(|d| font_file(&d.join(n))))
        {
            f.font_data.insert(name.into(), Arc::new(FontData::from_static(d)));
            list.insert(0, name.into());
        }
        let fam = if name == "ui" {
            FontFamily::Proportional
        } else {
            FontFamily::Name(name.into())
        };
        f.families.insert(fam, list);
    }
    ctx.set_fonts(f);
    ctx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_pictures_are_whole() {
        // Several at a time, as the bar, the dock and a panel ask for them.
        std::thread::scope(|s| {
            for k in 0..4u8 {
                s.spawn(move || {
                    let px: Vec<u8> = (0..1000 * 301 * 4).map(|i| (i % 251) as u8 ^ k).collect();
                    for _ in 0..20 {
                        let mut out = vec![0; px.len()];
                        in_bands(&px, &mut out, 4000, |a, b| {
                            b.iter_mut().zip(a).for_each(|(b, a)| *b = a.wrapping_add(1))
                        });
                        assert!(out.iter().zip(&px).all(|(b, a)| *b == a.wrapping_add(1)));
                    }
                });
            }
        });
    }
    /// Which of the things every picture needs leaves something behind: WHICH=0…8
    #[test]
    #[ignore]
    fn what_a_picture_leaves_behind() {
        let g = Gpu::new();
        let which: u32 = std::env::var("WHICH").unwrap().parse().unwrap();
        let d = &g.device;
        let size = wgpu::Extent3d {
            width: 256,
            height: 128,
            depth_or_array_layers: 1,
        };
        let tex = d.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SURFACE_FORMAT,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let keep = tex.create_view(&Default::default());
        let buf = |n| {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: n,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::UNIFORM,
                mapped_at_creation: false,
            })
        };
        let kept = buf(256);
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let px = vec![7u8; 256 * 128 * 4];
        let mut last = 0;
        // A window nobody sees.
        let shown = (which >= 10).then(|| {
            use wgpu::rwh::*;
            let h = std::num::NonZeroIsize::new(crate::stage::window()).unwrap();
            let s = unsafe {
                g.instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
                        raw_window_handle: RawWindowHandle::Win32(Win32WindowHandle::new(h)),
                    })
                    .unwrap()
            };
            let mut c = s.get_default_config(&g.adapter, 256, 128).unwrap();
            c.format = SURFACE_FORMAT;
            c.present_mode = wgpu::PresentMode::Immediate;
            s.configure(d, &c);
            s
        });
        for round in 0..5 {
            for _ in 0..2000 {
                let mut enc = d.create_command_encoder(&Default::default());
                match which {
                    1 => g.queue.write_texture(
                        tex.as_image_copy(),
                        &px,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(1024),
                            rows_per_image: None,
                        },
                        size,
                    ),
                    2 => g.queue.write_buffer(&kept, 0, &px[..256]),
                    3 => drop(buf(256)),
                    4 => drop(tex.create_view(&Default::default())),
                    5 => nothing(&mut enc, &keep),
                    6 => drop(d.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&keep),
                        }],
                    })),
                    7 => drop(buf(200_000)),
                    9 => std::thread::spawn(|| {}).join().unwrap(),
                    8 => nothing(&mut enc, &tex.create_view(&Default::default())),
                    _ => {}
                }
                if let Some(s) = &shown {
                    let t = match s.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
                        _ => panic!("nothing to draw to"),
                    };
                    if which > 10 {
                        nothing(&mut enc, &t.texture.create_view(&Default::default()));
                    }
                    g.queue.submit([enc.finish()]);
                    g.queue.present(t);
                    if which == 12 {
                        let _ = d.poll(wgpu::PollType::wait_indefinitely());
                    }
                    continue;
                }
                g.queue.submit([enc.finish()]);
                let _ = d.poll(wgpu::PollType::wait_indefinitely());
            }
            let now = win::memory();
            println!(
                "MEMORY {which} round {round}: {now} KB, {} bytes each",
                (now as i64 - last as i64) * 1024 / 2000
            );
            last = now;
        }
    }
    #[test]
    fn nothing_is_left_out_of_a_picture() {
        let mut px = vec![0, 0, 0, 0, 9, 8, 7, 0, 0, 0, 0, 255];
        super::no_gaps(&mut px, super::CLEAR);
        assert_eq!(px, [0, 0, 0, 1, 9, 8, 7, 0, 0, 0, 0, 255]);
        let mut px = vec![0; 8];
        super::no_gaps(&mut px, super::BLACK);
        // What lies behind the glass must not count as glass.
        assert_eq!(px, [0, 0, 1, 0, 0, 0, 1, 0]);
    }
    #[test]
    fn titles_in_other_scripts_have_letters() {
        let ctx = super::mac_context();
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        for font in [super::font(12.0), super::bold(12.0)] {
            for t in ["Besties – Zoë", "夜に駆ける", "晴天", "봄날", "Кино", "مرحبا"] {
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, t)), "{t}");
            }
        }
    }
}

pub fn font(size: f32) -> egui::FontId {
    egui::FontId::proportional(size)
}
pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("bold".into()))
}
pub fn icons(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("icons".into()))
}

#[cfg(test)]
mod text_tests {
    use super::*;
    #[test]
    fn text_loses_its_coloured_edges_and_colours_stay() {
        // A plain colour is left alone.
        let red: Vec<u8> = [200, 30, 40, 255].repeat(40);
        assert!(
            plain_copy(&red, 20)
                .chunks(4)
                .all(|p| p[0].abs_diff(200) < 3 && p[1].abs_diff(30) < 3 && p[2].abs_diff(40) < 3 && p[3] == 255)
        );
        // A white stem on black with a blue and an orange edge.
        let mut row = [0, 0, 0, 255].repeat(20);
        row[36..40].copy_from_slice(&[0, 100, 255, 255]);
        row[40..44].copy_from_slice(&[255, 155, 0, 255]);
        let out = plain_copy(&row, 20);
        assert!(out.chunks(4).all(|p| p[0].abs_diff(p[2]) < 12), "{out:?}");
        assert!(out[37] > 60 && out[41] > 120 && out[4 * 4] < 12);
    }
    /// Cleans a picture file (IN to OUT) and says how long that takes for one as wide as the dock.
    #[test]
    #[ignore]
    fn clean_a_picture() {
        if let (Ok(i), Ok(o)) = (std::env::var("IN"), std::env::var("OUT")) {
            let p = image::open(i).unwrap().to_rgba8();
            image::RgbaImage::from_raw(p.width(), p.height(), plain_copy(&p, p.width() as usize))
                .unwrap()
                .save(o)
                .unwrap();
        }
        let px = vec![90; 1920 * 122 * 4];
        let t = std::time::Instant::now();
        for _ in 0..50 {
            std::hint::black_box(plain_copy(&px, 1920));
        }
        println!("CLEAN {:.2} ms", t.elapsed().as_secs_f32() * 20.0);
    }
}
