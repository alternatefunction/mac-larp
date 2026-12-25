//! Pictures of other programs' windows: for windows that shrink into their dock icon and
//! grow back out of it, and for the previews over the dock. Windows itself draws them (as
//! "thumbnails"), live and even for minimized windows, into see-through windows of ours.
use crate::config::Shrink;
use crate::live::{Device, Follow};
use crate::win::{self, hwnd};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_D, VK_DOWN, VK_LBUTTON, VK_LEFT, VK_LWIN, VK_M, VK_RIGHT, VK_RWIN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCSTR, Result, s, w};

/// Left, top, right, bottom on the screen, px.
pub type Area = (i32, i32, i32, i32);

pub struct Thumb(isize);
impl Thumb {
    pub fn new(stage: isize, of: isize) -> Option<Self> {
        unsafe { DwmRegisterThumbnail(hwnd(stage), hwnd(of)).ok().map(Self) }
    }
    /// How large the window it shows is.
    pub fn size(&self) -> (i32, i32) {
        unsafe { DwmQueryThumbnailSourceSize(self.0).map_or((0, 0), |s| (s.cx, s.cy)) }
    }
    /// Relative to the stage.
    pub fn put(&self, r: Area, opacity: f32) {
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
            rcDestination: RECT {
                left: r.0,
                top: r.1,
                right: r.2,
                bottom: r.3,
            },
            opacity: (opacity.clamp(0.0, 1.0) * 255.0) as u8,
            fVisible: BOOL((r.2 > r.0 && r.3 > r.1) as i32),
            ..Default::default()
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(self.0, &p);
        }
    }
}
impl Drop for Thumb {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}

/// An invisible window over the whole screen that lets every click through.
pub fn window() -> isize {
    unsafe extern "system" fn quiet(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    unsafe {
        let me: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(quiet),
            hInstance: me,
            lpszClassName: w!("maclarpStage"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let ex = WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT;
        CreateWindowExW(
            ex,
            w!("maclarpStage"),
            w!("mac larp Stage"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(me),
            None,
        )
        .map_or(0, |h| h.0 as isize)
    }
}
pub fn cover(stage: isize) {
    let s = win::screen();
    win::place(stage, s.left, s.top, s.right - s.left, s.bottom - s.top);
    win::set_visible(stage, true);
}

// ------------------------------------------------------------------ Windows' own animation

/// Windows that may be minimized any moment, until when, and whether their own animation is off.
/// That goes for maximizing and snapping too, so it must never be off for longer than it has to.
static CALM: Mutex<Option<HashMap<isize, (Instant, bool)>>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);

fn still(h: isize, on: bool) -> bool {
    let on = BOOL(on as i32);
    unsafe {
        DwmSetWindowAttribute(
            hwnd(h),
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &on as *const _ as _,
            size_of::<BOOL>() as u32,
        )
        .is_ok()
    }
}
/// Turns off Windows' animation of a window for a moment. False if the window doesn't allow it.
fn calm(h: isize, ms: u64) -> bool {
    if win::AWAY != 0 {
        return false;
    }
    let mut m = CALM.lock().unwrap();
    // Checked with the list in hand: after quitting nobody would turn it on again.
    if !ON.load(Relaxed) {
        return false;
    }
    let m = m.get_or_insert_default();
    if !m.get(&h).is_some_and(|c| c.1) && !still(h, true) {
        return false;
    }
    m.insert(h, (Instant::now() + Duration::from_millis(ms), true));
    true
}
/// It may be minimized soon: a picture of it is needed, but Windows still animates it. Where that is off already
/// it stays so no longer than it was going to, however long this goes on.
fn expect(h: isize, ms: u64) {
    let (mut m, until) = (CALM.lock().unwrap(), Instant::now() + Duration::from_millis(ms));
    let c = m.get_or_insert_default().entry(h).or_insert((until, false));
    if !c.1 {
        c.0 = c.0.max(until);
    }
}
/// It isn't going to be minimized after all.
fn hurry(h: isize, ms: u64) {
    if let Some(c) = CALM.lock().unwrap().as_mut().and_then(|m| m.get_mut(&h)) {
        c.0 = c.0.min(Instant::now() + Duration::from_millis(ms));
    }
}
fn is_expected(h: isize) -> bool {
    CALM.lock().unwrap().as_ref().is_some_and(|m| m.contains_key(&h))
}
fn is_calm(h: isize) -> bool {
    CALM.lock()
        .unwrap()
        .as_ref()
        .is_some_and(|m| m.get(&h).is_some_and(|c| c.1))
}
/// Turns off Windows' animation of a window that is about to come back, unless it is off already. Call what it
/// returns when the window is there.
pub fn still_for(h: isize) -> impl Fn() + Send + 'static {
    let mine = !is_calm(h) && still(h, true);
    move || {
        if mine && !is_calm(h) {
            still(h, false);
        }
    }
}
/// Lets Windows animate again.
fn release(all: bool) {
    if let Some(m) = &mut *CALM.lock().unwrap() {
        m.retain(|h, c| {
            let keep = !all && c.0 > Instant::now();
            if !keep && c.1 {
                still(*h, false);
            }
            keep
        });
    }
}
/// Where windows were at the last look, to leave those alone that move or change their size: Windows is
/// animating them, or will when they are dropped at an edge.
#[derive(Default)]
struct Settled(HashMap<isize, (Area, Option<Instant>)>);
/// How long a window has to be where it is.
const REST: Duration = Duration::from_millis(400);
impl Settled {
    fn look(&mut self, h: isize, at: Area, now: Instant) -> bool {
        if self.0.len() > 100 {
            self.0.clear();
        }
        let w = self.0.entry(h).or_insert((at, None));
        if w.0 != at {
            *w = (at, Some(now));
        }
        w.1.is_none_or(|t| now.duration_since(t) >= REST)
    }
}
/// Being dragged or resized right now, even while the pointer stands still.
fn dragged(h: isize) -> bool {
    unsafe {
        let mut i = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(GetWindowThreadProcessId(hwnd(h), None), &mut i).is_ok() && i.flags.contains(GUI_INMOVESIZE)
    }
}
/// What is held together with the Windows key. The arrows move, snap, maximize and restore: Windows animates all
/// of that. The Down that minimizes never gets here (see `win::catch_arrows`). Only D and M do nothing but minimize.
#[derive(Default)]
struct Keys {
    arrows: bool,
}
#[derive(PartialEq, Debug)]
enum Next {
    Nothing,
    Maybe,
    Minimize,
}
impl Keys {
    fn look(&mut self, win: bool, arrow: bool, minimize: bool) -> Next {
        self.arrows = win && (self.arrows || arrow);
        if !win || self.arrows {
            Next::Nothing
        } else if minimize {
            Next::Minimize
        } else {
            Next::Maybe
        }
    }
}
pub fn set_on(on: bool) {
    static KEYS: std::sync::Once = std::sync::Once::new();
    ON.store(on, Relaxed);
    if on && win::AWAY == 0 && ORDERS.get().is_some() {
        KEYS.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("arrows".into())
                .spawn(win::catch_arrows);
        });
    }
}
pub fn is_on() -> bool {
    ON.load(Relaxed)
}
pub fn quit() {
    ON.store(false, Relaxed);
    release(true);
}

/// A window is being minimized; called for every program.
pub fn heard(h: isize) {
    if is_calm(h) {
        order(Order::Gone(h));
    }
}

/// How far from the right edge the third button is, where a program doesn't say. Nearer is the one that maximizes.
const THIRD: std::ops::Range<f32> = 94.0..150.0;
/// Whether a click at this point of the screen would minimize the window.
pub fn on_button(h: isize, (x, y): (i32, i32)) -> bool {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as _,
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            return false;
        }
        let s = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd(h)).max(96) as f32 / 96.0;
        let (right, down) = ((r.right - x) as f32 / s, (y - r.top) as f32 / s);
        if !(0.0..52.0).contains(&down) || !(0.0..240.0).contains(&right) {
            return false;
        }
        let mut hit = 0usize;
        let at = LPARAM(((y as u16 as u32) << 16 | x as u16 as u32) as isize);
        if SendMessageTimeoutW(
            hwnd(h),
            WM_NCHITTEST,
            WPARAM(0),
            at,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            30,
            Some(&mut hit),
        )
        .0 == 0
        {
            return false;
        }
        // Programs that draw their own buttons may only say "somewhere in the window". Where they say
        // "title bar" a window is dragged by, not minimized.
        hit as u32 == HTMINBUTTON || (hit as u32 == HTCLIENT && THIRD.contains(&right))
    }
}

/// Windows can't be told where a window shrinks to, so its animation is turned off just before
/// ours is needed: while the pointer is on a minimize button, or the Windows key is down.
pub fn start() {
    if win::AWAY != 0 {
        return;
    }
    let (to, orders) = channel();
    let _ = ORDERS.set(Mutex::new(to));
    let _ = std::thread::Builder::new().name("stage".into()).spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        Stage::new().run(orders)
    });
    let _ = std::thread::Builder::new().name("minimize".into()).spawn(|| {
        let (mut keyed, mut settled, mut keys) = (false, Settled::default(), Keys::default());
        // A crash may have left some windows without their animation.
        for h in win::app_windows() {
            still(h, false);
        }
        loop {
            // With the Windows key down the next one decides, and Windows is quick to follow it.
            std::thread::sleep(Duration::from_millis(if keyed {
                2
            } else if ON.load(Relaxed) {
                12
            } else {
                250
            }));
            keyed = false;
            release(false);
            if !ON.load(Relaxed) {
                continue;
            }
            unsafe {
                let mut c = POINT::default();
                let _ = GetCursorPos(&mut c);
                let mine = |h: HWND| {
                    let mut pid = 0;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    pid == std::process::id()
                };
                let key = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
                let win_key = key(VK_LWIN) || key(VK_RWIN);
                let under = GetAncestor(WindowFromPoint(c), GA_ROOT);
                if !under.is_invalid() && !mine(under) {
                    let h = under.0 as isize;
                    let rests = win::frame(h).is_some_and(|f| settled.look(h, f, Instant::now())) && !dragged(h);
                    // With the Windows key down the keyboard decides, wherever the pointer happens to be.
                    if win_key || !rests {
                        if !KEPT.lock().unwrap().contains(&h) {
                            hurry(h, 0);
                        }
                    } else if on_button(h, (c.x, c.y)) {
                        if calm(h, 250) {
                            order(if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
                                Order::Press(h)
                            } else {
                                Order::Watch(h)
                            });
                        }
                    }
                    // On its way to the button next to it, most likely.
                    else if !KEPT.lock().unwrap().contains(&h) {
                        hurry(h, 60);
                    }
                }
                let next = keys.look(
                    win_key,
                    [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].into_iter().any(key),
                    key(VK_D) || key(VK_M),
                );
                if win_key {
                    keyed = true;
                    let f = GetForegroundWindow();
                    if !f.is_invalid() && !mine(f) {
                        let h = f.0 as isize;
                        let rests = win::frame(h).is_some_and(|f| settled.look(h, f, Instant::now()));
                        if next == Next::Nothing || !rests {
                            if !KEPT.lock().unwrap().contains(&h) {
                                hurry(h, 0);
                            }
                        } else {
                            let new = !is_expected(h);
                            expect(h, 250);
                            if new {
                                order(Order::Watch(h));
                            }
                            if next == Next::Minimize {
                                calm(h, 250);
                            }
                        }
                    }
                }
            }
        }
    });
}
/// Windows on their way down or up by our own doing.
static KEPT: Mutex<Vec<isize>> = Mutex::new(vec![]);

// ------------------------------------------------------------------ shrinking and growing

/// How long going down and coming back take, in seconds.
fn times(s: Shrink) -> (f32, f32) {
    match s {
        Shrink::Genie => (0.42, 0.34),
        Shrink::Scale => (0.28, 0.24),
    }
}
fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What the shader needs to know for one step, in px of the screen.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    /// The window's left, top, right and bottom before it is bent, and those of the icon.
    big: [f32; 4],
    small: [f32; 4],
    /// Where its top and foot are now, how far it is bent towards the icon, and how solid it is.
    now: [f32; 4],
    /// Size of the screen, how strong its shadow is, unused.
    more: [f32; 4],
}
/// Where the picture is at `t` (0 the window, 1 the icon).
fn shape(style: Shrink, big: Area, small: Area, t: f32) -> Shape {
    let t = t.clamp(0.0, 1.0);
    let f = |r: Area| [r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32];
    let (b, s) = (f(big), f(small));
    let shadow = 1.0 - smooth(t / 0.5);
    if style == Shrink::Genie {
        // Its foot narrows to the icon, then the rest is pulled after it.
        let (bend, pull) = (smooth(t / 0.5), smooth((t - 0.2) / 0.8));
        return Shape {
            big: b,
            small: s,
            now: [
                mix(b[1], s[1], pull),
                mix(b[3], s[3], bend),
                bend,
                1.0 - smooth((t - 0.88) / 0.12),
            ],
            more: [0.0, 0.0, shadow, 0.0],
        };
    }
    let k = smooth(t);
    let (w, x, y) = (
        mix(b[2] - b[0], s[2] - s[0], k),
        mix(b[0] + b[2], s[0] + s[2], k) / 2.0,
        mix(b[1] + b[3], s[1] + s[3], k) / 2.0,
    );
    let h = w * (b[3] - b[1]) / (b[2] - b[0]).max(1.0);
    let r = [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0];
    Shape {
        big: r,
        small: s,
        now: [r[1], r[3], 0.0, 1.0 - smooth((t - 0.6) / 0.4)],
        more: [0.0, 0.0, shadow, 0.0],
    }
}

/// Every pixel works out which part of the window it shows, so edges are smooth however it is bent.
const SHADER: &str = r#"
cbuffer Shape : register(b0) { float4 big; float4 icon; float4 now; float4 more; };
Texture2D pic : register(t0);
SamplerState soft : register(s0);
float4 vs(uint i : SV_VertexID) : SV_Position {
    float2 lo = float2(min(big.x, icon.x), min(now.x, now.y)) - 32, hi = float2(max(big.z, icon.z), max(now.x, now.y)) + 32;
    float2 p = lerp(lo, hi, float2(i & 1, i >> 1)) / more.xy;
    return float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1);
}
float4 ps(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy;
    float k = smoothstep(0, 1, saturate((clamp(p.y, now.x, now.y) - big.y) / max(icon.y - big.y, 1))) * now.z;
    float l = lerp(big.x, icon.x, k), r = lerp(big.z, icon.z, k);
    float2 uv = float2((p.x - l) / max(r - l, 1), (p.y - now.x) / max(now.y - now.x, 1));
    float4 c = pic.Sample(soft, uv);
    float2 out_by = max(float2(l - p.x, now.x - p.y), float2(p.x - r, p.y - now.y));
    // Slanted edges are measured across, not along the row.
    float inside = -out_by.x / max(length(float2(1, ddy(l - p.x))), 1);
    c *= saturate(min(inside, -out_by.y) + 0.5);
    float far = length(max(out_by, 0)) / 28;
    float dark = 0.2 * more.z * pow(saturate(1 - far), 2);
    return float4(c.rgb, c.a + (1 - c.a) * dark) * now.w;
}"#;

/// A see-through window over the whole screen that the graphics card draws to.
struct Canvas {
    dev: Device,
    swap: IDXGISwapChain3,
    wait: HANDLE,
    view: Option<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    soft: ID3D11SamplerState,
    blend: ID3D11BlendState,
    consts: ID3D11Buffer,
    size: (u32, u32),
    // Whatever is shown disappears with these.
    _comp: (IDCompositionDevice, IDCompositionTarget, IDCompositionVisual),
}
impl Canvas {
    fn new(window: isize, (w, h): (u32, u32)) -> Result<Self> {
        unsafe {
            let dev = Device::new()?;
            let factory: IDXGIFactory2 = dev.d3d.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let swap: IDXGISwapChain3 = factory.CreateSwapChainForComposition(&dev.d3d, &desc, None)?.cast()?;
            swap.SetMaximumFrameLatency(1)?;
            let wait = swap.GetFrameLatencyWaitableObject();
            let comp: IDCompositionDevice = DCompositionCreateDevice(&dev.d3d.cast::<IDXGIDevice>()?)?;
            let (target, visual) = (comp.CreateTargetForHwnd(hwnd(window), true)?, comp.CreateVisual()?);
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            comp.Commit()?;
            let build = |entry: PCSTR, kind: PCSTR| -> Result<ID3DBlob> {
                let mut code = None;
                D3DCompile(
                    SHADER.as_ptr() as _,
                    SHADER.len(),
                    None,
                    None,
                    None,
                    entry,
                    kind,
                    0,
                    0,
                    &mut code,
                    None,
                )?;
                Ok(code.unwrap())
            };
            let bytes = |b: &ID3DBlob| std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize());
            let (mut vs, mut ps, mut soft, mut blend, mut consts) = (None, None, None, None, None);
            dev.d3d
                .CreateVertexShader(bytes(&build(s!("vs"), s!("vs_5_0"))?), None, Some(&mut vs))?;
            dev.d3d
                .CreatePixelShader(bytes(&build(s!("ps"), s!("ps_5_0"))?), None, Some(&mut ps))?;
            dev.d3d.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_ANISOTROPIC,
                    MaxAnisotropy: 16,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut soft),
            )?;
            let mut b = D3D11_BLEND_DESC::default();
            b.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: BOOL(1),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            dev.d3d.CreateBlendState(&b, Some(&mut blend))?;
            dev.d3d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Shape>() as u32,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut consts),
            )?;
            Ok(Self {
                dev,
                swap,
                wait,
                view: None,
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                soft: soft.unwrap(),
                blend: blend.unwrap(),
                consts: consts.unwrap(),
                size: (w, h),
                _comp: (comp, target, visual),
            })
        }
    }
    fn resize(&mut self, (w, h): (u32, u32)) -> Result<()> {
        if self.size == (w, h) {
            return Ok(());
        }
        self.view = None;
        unsafe {
            self.dev.ctx.ClearState();
            self.swap.ResizeBuffers(
                0,
                w,
                h,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
            )?;
        }
        self.size = (w, h);
        Ok(())
    }
    /// Keeps a window's picture, with smaller copies so it stays calm while it shrinks.
    fn keep(&self, (from, w, h): &(ID3D11Texture2D, u32, u32)) -> Result<ID3D11ShaderResourceView> {
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: *w,
                Height: *h,
                MipLevels: 0,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            };
            let (mut tex, mut view) = (None, None);
            self.dev.d3d.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let tex = tex.unwrap();
            self.dev.ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, from, 0, None);
            self.dev.d3d.CreateShaderResourceView(&tex, None, Some(&mut view))?;
            let view = view.unwrap();
            self.dev.ctx.GenerateMips(&view);
            Ok(view)
        }
    }
    /// A few dots that stand for the whole picture, to tell whether two look the same.
    fn gist(&self, view: &ID3D11ShaderResourceView) -> Result<Vec<u8>> {
        unsafe {
            let tex: ID3D11Texture2D = view.GetResource()?.cast()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            let level = (0..d.MipLevels)
                .find(|l| (d.Width >> l).max(d.Height >> l) <= 48)
                .unwrap_or(d.MipLevels - 1);
            let (w, h) = ((d.Width >> level).max(1), (d.Height >> level).max(1));
            let to = self.dev.texture(w, h, true)?;
            self.dev.ctx.CopySubresourceRegion(&to, 0, 0, 0, 0, &tex, level, None);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.dev.ctx.Map(&to, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let out = (0..h)
                .flat_map(|y| {
                    std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), w as usize * 4)
                        .to_vec()
                })
                .collect();
            self.dev.ctx.Unmap(&to, 0);
            Ok(out)
        }
    }
    /// Shows these, once the monitor is ready for another step.
    fn draw<'a>(&mut self, all: impl Iterator<Item = (&'a ID3D11ShaderResourceView, Shape)>) -> Result<()> {
        unsafe {
            WaitForSingleObject(self.wait, 100);
            if self.view.is_none() {
                self.dev.d3d.CreateRenderTargetView(
                    &self.swap.GetBuffer::<ID3D11Texture2D>(0)?,
                    None,
                    Some(&mut self.view),
                )?;
            }
            let c = &self.dev.ctx;
            c.ClearRenderTargetView(self.view.as_ref().unwrap(), &[0.0; 4]);
            c.OMSetRenderTargets(Some(std::slice::from_ref(&self.view)), None);
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: self.size.0 as f32,
                Height: self.size.1 as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetSamplers(0, Some(&[Some(self.soft.clone())]));
            for (pic, mut s) in all {
                (s.more[0], s.more[1]) = (self.size.0 as f32, self.size.1 as f32);
                c.UpdateSubresource(&self.consts, 0, None, &s as *const _ as _, 0, 0);
                c.VSSetConstantBuffers(0, Some(&[Some(self.consts.clone())]));
                c.PSSetConstantBuffers(0, Some(&[Some(self.consts.clone())]));
                c.PSSetShaderResources(0, Some(&[Some(pic.clone())]));
                c.Draw(4, 0);
            }
            self.swap.Present(1, DXGI_PRESENT(0)).ok()
        }
    }
}
/// Whether a window has drawn itself again: nearly all of it looks as it did before.
fn alike(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && !a.is_empty()
        && a.chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > 14))
            .count()
            * 4
            <= a.len() / 10
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.wait);
        }
    }
}

/// What moves: its picture, or what Windows still has of it when there was no time to take one.
enum Show {
    Picture(ID3D11ShaderResourceView),
    Thumb(Thumb),
}
struct Move {
    hwnd: isize,
    show: Show,
    big: Area,
    small: Area,
    from: Instant,
    up: bool,
    landed: Option<Landed>,
    style: Shrink,
    speed: f32,
}
/// The window is back, but may still have to draw itself.
struct Landed {
    since: Instant,
    before: Option<Vec<u8>>,
    look: Option<Follow>,
    drawn: Option<Instant>,
}
impl Landed {
    /// How solid the picture over it still is.
    fn solid(&self) -> f32 {
        let from = self.drawn.map_or(HOLD, |d| {
            (d + Duration::from_millis(60))
                .duration_since(self.since)
                .clamp(Duration::from_millis(110), HOLD)
        });
        1.0 - (self.since.elapsed().saturating_sub(from).as_secs_f32() / 0.08).min(1.0)
    }
}
/// The longest a picture waits for its window.
const HOLD: Duration = Duration::from_millis(500);
impl Move {
    fn long(&self) -> f32 {
        let t = times(self.style);
        (if self.up { t.1 } else { t.0 }) / self.speed
    }
    /// 0 the window, 1 the icon.
    fn at(&self) -> f32 {
        let t = (self.from.elapsed().as_secs_f32() / self.long()).min(1.0);
        if self.up { 1.0 - t } else { t }
    }
    fn turn(&mut self, up: bool) {
        if self.up == up {
            return;
        }
        let at = self.at();
        (self.up, self.landed) = (up, None);
        self.from = Instant::now()
            .checked_sub(Duration::from_secs_f32((if up { 1.0 - at } else { at }) * self.long()))
            .unwrap_or_else(Instant::now);
    }
}

enum Order {
    /// It may be minimized any moment.
    Watch(isize),
    /// The button is held down on its minimize button.
    Press(isize),
    /// Windows has minimized it.
    Gone(isize),
    Lower(isize),
    Raise(isize),
}
static ORDERS: OnceLock<Mutex<Sender<Order>>> = OnceLock::new();
fn order(o: Order) -> bool {
    ORDERS.get().is_some_and(|s| s.lock().unwrap().send(o).is_ok())
}
/// Where each window's icon is and where the window was last seen.
static PLACES: Mutex<Option<HashMap<isize, (Area, Option<Area>)>>> = Mutex::new(None);
static SCALE: AtomicBool = AtomicBool::new(false);
/// How fast, in percent.
static SPEED: AtomicU32 = AtomicU32::new(100);
pub fn set_style(s: Shrink, speed: f32) {
    SCALE.store(s == Shrink::Scale, Relaxed);
    SPEED.store((speed * 100.0) as u32, Relaxed);
}
/// Remembers where windows and their icons are, for when they are gone.
pub fn follow(all: impl Iterator<Item = (isize, Area, Option<Area>)>) {
    let mut p = PLACES.lock().unwrap();
    let old = p.take().unwrap_or_default();
    *p = Some(
        all.map(|(h, icon, f)| (h, (icon, f.or_else(|| old.get(&h).and_then(|o| o.1)))))
            .collect(),
    );
}
/// Minimizes a window into its icon.
pub fn lower(h: isize) {
    if !(ON.load(Relaxed) && win::AWAY == 0 && order(Order::Lower(h))) {
        win::show(h, SW_MINIMIZE);
    }
}
/// Brings a window to the front, out of its icon if it was minimized.
pub fn raise(h: isize) {
    if !(ON.load(Relaxed) && win::AWAY == 0 && win::is_minimized(h) && order(Order::Raise(h))) {
        win::activate(h);
    }
}

/// Draws everything that moves, on a thread of its own so nothing else can hold it up.
struct Stage {
    window: isize,
    /// Windows' own pictures need another window.
    spare: isize,
    canvas: Option<Canvas>,
    failed: Option<Instant>,
    watch: HashMap<isize, (Follow, Area)>,
    /// Pictures of minimized windows, for when they come back.
    kept: HashMap<isize, (ID3D11ShaderResourceView, Area)>,
    moves: Vec<Move>,
    /// Its picture is already in place, exactly over it.
    over: Option<(isize, ID3D11ShaderResourceView, Area)>,
    /// Where the window was when the button went down on it, and the last time it was down.
    held: Option<(isize, Area, Instant)>,
    /// It has changed since it was drawn.
    fresh: bool,
    shown: bool,
}
impl Stage {
    fn new() -> Self {
        Self {
            window: window(),
            spare: window(),
            canvas: None,
            failed: None,
            watch: HashMap::new(),
            kept: HashMap::new(),
            moves: vec![],
            over: None,
            held: None,
            fresh: false,
            shown: false,
        }
    }
    fn canvas(&mut self) -> Option<&mut Canvas> {
        let s = win::screen();
        let size = ((s.right - s.left).max(1) as u32, (s.bottom - s.top).max(1) as u32);
        if self.canvas.as_mut().is_some_and(|c| c.resize(size).is_err()) {
            self.lost();
        }
        if self.canvas.is_none() && self.failed.is_none_or(|f| f.elapsed() > Duration::from_secs(5)) {
            match Canvas::new(self.window, size) {
                Ok(c) => self.canvas = Some(c),
                Err(e) => {
                    self.failed = Some(Instant::now());
                    crate::config::log(&format!("no smooth minimizing: {e}"));
                }
            }
        }
        self.canvas.as_mut()
    }
    /// The graphics card was reset; everything on it is gone.
    fn lost(&mut self) {
        (self.canvas, self.failed) = (None, Some(Instant::now()));
        self.over = None;
        self.watch.clear();
        self.kept.clear();
        self.moves.retain(|m| {
            if m.up && m.landed.is_none() {
                win::activate(m.hwnd);
            }
            false
        });
    }
    /// Works on the monitor this place is on, unless something is still moving on another.
    fn go(&mut self, f: Area) {
        if !self.moves.is_empty() || self.over.is_some() {
            return;
        }
        let s = win::spot_of(f);
        let old = win::here(Some(s));
        if old.is_none_or(|o| o.rect != s.rect) {
            // What it showed last must not come along to the other monitor.
            if std::mem::take(&mut self.shown) {
                if let Some(c) = &mut self.canvas {
                    let _ = c.draw(std::iter::empty());
                }
                win::set_visible(self.window, false);
            }
        }
    }
    fn watch(&mut self, h: isize) {
        if self.watch.contains_key(&h) || self.moves.iter().any(|m| m.hwnd == h) {
            return;
        }
        let Some(f) = win::frame(h) else { return };
        self.go(f);
        let Some(c) = self.canvas() else { return };
        if let Ok(x) = Follow::quietly(&c.dev, h) {
            self.watch.insert(h, (x, f));
        }
    }
    /// Newer pictures, and out with those nobody needs.
    fn look(&mut self) {
        self.watch.retain(|h, _| is_expected(*h));
        if self.over.as_ref().is_some_and(|b| {
            !self.watch.contains_key(&b.0) || self.held.is_none_or(|h| h.2.elapsed() > Duration::from_millis(100))
        }) {
            self.over = None;
        }
        let Some(c) = &self.canvas else { return };
        // A minimized window's picture would be of nothing.
        for (h, (f, at)) in &mut self.watch {
            if let Some(now) = win::frame(*h) {
                let new = f.pull(&c.dev).unwrap_or(false);
                *at = now;
                if let Some(o) = self.over.as_mut().filter(|o| o.0 == *h) {
                    if o.2 != now {
                        self.over = None;
                    } else if new && let Some(v) = f.picture.as_ref().and_then(|p| c.keep(p).ok()) {
                        o.1 = v;
                        self.fresh = true;
                    }
                }
            }
        }
        for m in &mut self.moves {
            if let Some(l) = &mut m.landed
                && l.drawn.is_none()
                && !win::is_minimized(m.hwnd)
            {
                if l.look.is_none() {
                    l.look = Follow::quietly(&c.dev, m.hwnd).ok();
                }
                let Some(f) = &mut l.look else { continue };
                // Many programs come back empty and fill their window a moment later.
                let done = match (f.pull(&c.dev), &m.show) {
                    (Ok(false), _) => false,
                    (Ok(true), Show::Picture(old)) => {
                        if l.before.is_none() {
                            l.before = c.gist(old).ok();
                        }
                        let now = f
                            .picture
                            .as_ref()
                            .and_then(|p| c.keep(p).ok())
                            .and_then(|v| c.gist(&v).ok());
                        let same = now.zip(l.before.as_ref()).is_none_or(|(a, b)| alike(&a, b));
                        #[cfg(test)]
                        println!("LANDED {} ms: same {same}", l.since.elapsed().as_millis());
                        same
                    }
                    _ => true,
                };
                if done {
                    (l.drawn, l.look) = (Some(Instant::now()), None);
                }
            }
        }
    }
    fn icon(h: isize) -> Option<(Area, Option<Area>)> {
        PLACES.lock().unwrap().as_ref().and_then(|p| p.get(&h).copied())
    }
    fn add(&mut self, h: isize, up: bool) -> bool {
        if let Some(m) = self.moves.iter_mut().find(|m| m.hwnd == h) {
            m.turn(up);
            return true;
        }
        let Some((small, seen)) = Self::icon(h) else {
            return false;
        };
        if let Some(f) = win::frame(h)
            .or(self.watch.get(&h).map(|w| w.1))
            .or(self.kept.get(&h).map(|k| k.1))
            .or(seen)
        {
            self.go(f);
        }
        if !up
            && let Some((f, big)) = self.watch.remove(&h)
            && let (Some(p), Some(c)) = (&f.picture, &self.canvas)
            && let Ok(v) = c.keep(p)
        {
            self.kept.insert(h, (v, big));
        }
        let style = if SCALE.load(Relaxed) {
            Shrink::Scale
        } else {
            Shrink::Genie
        };
        let new = |show, big, style| Move {
            hwnd: h,
            show,
            big,
            small,
            from: Instant::now(),
            up,
            landed: None,
            style,
            speed: (SPEED.load(Relaxed) as f32 / 100.0).clamp(0.25, 2.0),
        };
        if let Some((v, big)) = self.kept.get(&h) {
            self.moves.push(new(Show::Picture(v.clone()), *big, style));
            return true;
        }
        let (Some(big), Some(t)) = (seen, Thumb::new(self.spare, h)) else {
            return false;
        };
        // Some programs leave nothing to show of a minimized window.
        if t.size().0 * 2 < big.2 - big.0 {
            return false;
        }
        cover(self.spare);
        self.moves.push(new(Show::Thumb(t), big, Shrink::Scale));
        true
    }
    /// Lays the window's picture exactly over it: whenever the window goes, the picture is there.
    fn press(&mut self, h: isize) {
        self.watch(h);
        self.look();
        if let Some(at) = self.watch.get(&h).map(|w| w.1) {
            self.go(at);
        }
        let Some((f, at)) = self.watch.get(&h) else { return };
        let from = match self.held {
            Some((w, a, t)) if w == h && t.elapsed() < Duration::from_millis(100) => a,
            _ => *at,
        };
        self.held = Some((h, from, Instant::now()));
        // Being dragged, not minimized.
        if from != *at {
            self.over = None;
            return;
        }
        if !self.moves.is_empty() || self.over.is_some() {
            return;
        }
        if let (Some(p), Some(c)) = (&f.picture, &self.canvas)
            && let Ok(v) = c.keep(p)
        {
            self.over = Some((h, v, from));
        }
    }
    fn obey(&mut self, o: Order) {
        match o {
            #[cfg(test)]
            Order::Press(h) if std::env::var_os("FIRST").is_some() => {
                self.press(h);
                println!("FLICKER press over {}", self.over.is_some());
            }
            Order::Press(h) => self.press(h),
            Order::Watch(h) => self.watch(h),
            Order::Gone(h) => {
                if !self.moves.iter().any(|m| m.hwnd == h && !m.up) {
                    self.add(h, false);
                }
            }
            Order::Lower(h) => {
                KEPT.lock().unwrap().push(h);
                calm(h, 900);
                self.watch(h);
                // Its picture is there within a few steps of the monitor.
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(80)
                    && self.watch.get(&h).is_some_and(|w| w.0.picture.is_none())
                {
                    self.look();
                    std::thread::sleep(Duration::from_millis(1));
                }
                // The picture lies over the window before that goes, so nothing flashes.
                if self.watch.contains_key(&h) && self.add(h, false) {
                    self.step();
                    if let Some(m) = self.moves.iter_mut().find(|m| m.hwnd == h) {
                        m.from = Instant::now();
                    }
                }
                win::show(h, SW_MINIMIZE);
            }
            Order::Raise(h) => {
                if !self.add(h, true) {
                    win::activate(h);
                }
            }
        }
    }
    /// One step of everything that moves; true while something does.
    fn step(&mut self) -> bool {
        self.moves.retain_mut(|m| {
            if m.from.elapsed().as_secs_f32() < m.long() {
                return true;
            }
            if !m.up {
                return false;
            }
            // The picture stays until the window itself has been drawn under it.
            m.landed
                .get_or_insert_with(|| {
                    calm(m.hwnd, 900);
                    win::activate(m.hwnd);
                    Landed {
                        since: Instant::now(),
                        before: None,
                        look: None,
                        drawn: None,
                    }
                })
                .solid()
                > 0.0
                || {
                    hurry(m.hwnd, 0);
                    false
                }
        });
        *KEPT.lock().unwrap() = self.moves.iter().map(|m| m.hwnd).collect();
        if self.moves.is_empty() {
            self.kept.retain(|h, _| win::is_minimized(*h));
        }
        let s = win::screen();
        let here = |r: Area| (r.0 - s.left, r.1 - s.top, r.2 - s.left, r.3 - s.top);
        let mut thumbs = false;
        for m in &self.moves {
            if let Show::Thumb(t) = &m.show {
                thumbs = true;
                let f = shape(Shrink::Scale, here(m.big), here(m.small), m.at());
                let solid = m.landed.as_ref().map_or(1.0, Landed::solid);
                t.put(
                    (
                        f.big[0].round() as i32,
                        f.big[1].round() as i32,
                        f.big[2].round() as i32,
                        f.big[3].round() as i32,
                    ),
                    f.now[3] * solid,
                );
            }
        }
        if !thumbs {
            win::set_visible(self.spare, false);
        }
        // Already there while a window may be about to go, so its picture can take over at once.
        let need = !self.moves.is_empty() || !self.watch.is_empty();
        if need && !self.shown {
            cover(self.window);
        }
        if !self.moves.is_empty() {
            self.over = None;
        }
        // A window that comes back must not come before its picture.
        if self
            .moves
            .iter()
            .any(|m| m.landed.as_ref().is_some_and(|l| l.drawn.is_none()))
        {
            unsafe {
                let _ = SetWindowPos(
                    hwnd(self.window),
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        if need || self.shown {
            let (moves, over) = (std::mem::take(&mut self.moves), self.over.take());
            // The window still has its own shadow.
            let still = |big: Area| {
                let mut s = shape(Shrink::Scale, here(big), here(big), 0.0);
                s.more[2] = 0.0;
                s
            };
            let bad = self.canvas().is_some_and(|c| {
                c.draw(
                    moves
                        .iter()
                        .filter_map(|m| match &m.show {
                            Show::Picture(v) => {
                                let mut s = shape(m.style, here(m.big), here(m.small), m.at());
                                if let Some(l) = &m.landed {
                                    s.now[3] *= l.solid();
                                    s.more[2] = 0.0;
                                }
                                Some((v, s))
                            }
                            _ => None,
                        })
                        .chain(over.iter().map(|(_, v, big)| (v, still(*big)))),
                )
                .is_err()
            });
            (self.moves, self.over) = (moves, over);
            if bad {
                self.lost();
            }
        }
        if !need && self.shown {
            win::set_visible(self.window, false);
        }
        self.shown = need;
        !self.moves.is_empty()
    }
    fn run(mut self, orders: Receiver<Order>) {
        let (mut busy, mut idle, mut held) = (false, false, false);
        loop {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            }
            if ON.load(Relaxed) && self.canvas.is_none() {
                self.canvas();
            }
            let first = if busy {
                orders.try_recv().ok()
            } else {
                match orders.recv_timeout(Duration::from_millis(if !self.watch.is_empty() {
                    8
                } else if ON.load(Relaxed) {
                    100
                } else {
                    500
                })) {
                    Ok(o) => Some(o),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(_) => return,
                }
            };
            for o in first.into_iter().chain(orders.try_iter()) {
                self.obey(o);
            }
            self.look();
            // While only waiting one picture is enough.
            let calm = self.moves.is_empty() && !self.watch.is_empty() && self.shown;
            if self.over.is_some() != held || std::mem::take(&mut self.fresh) {
                (held, idle) = (self.over.is_some(), false);
            }
            if !(calm && idle) {
                busy = self.step();
            }
            idle = calm;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Maximizing, restoring and snapping are left to Windows.
    #[test]
    fn only_minimizing_is_ours() {
        let mut k = Keys::default();
        assert_eq!(k.look(true, false, false), Next::Maybe);
        assert_eq!(k.look(true, true, false), Next::Nothing, "an arrow");
        // One after the other with the Windows key held all the time, also between two of them.
        for i in 0..20 {
            assert_eq!(k.look(true, i % 2 == 0, false), Next::Nothing);
        }
        assert_eq!(k.look(false, false, false), Next::Nothing);
        assert_eq!(k.look(true, false, true), Next::Minimize, "Win + D or M");
        // Off stays off no longer than planned, even if the key is held for ever.
        CALM.lock()
            .unwrap()
            .get_or_insert_default()
            .insert(78, (Instant::now() + Duration::from_millis(5), true));
        for _ in 0..5 {
            expect(78, 250);
        }
        assert!(CALM.lock().unwrap().as_ref().unwrap()[&78].0 <= Instant::now() + Duration::from_millis(5));
        CALM.lock().unwrap().as_mut().unwrap().remove(&78);
        // Buttons of the usual width: close, maximize, minimize.
        for (right, third) in [
            (23.0, false),
            (47.0, false),
            (69.0, false),
            (91.0, false),
            (96.0, true),
            (115.0, true),
            (137.0, true),
        ] {
            assert_eq!(THIRD.contains(&right), third, "{right}");
        }
        let at = |h| CALM.lock().unwrap().as_ref().and_then(|m| m.get(&h).copied());
        expect(77, 250);
        assert!(
            is_expected(77) && !is_calm(77),
            "a picture is taken, but Windows still animates"
        );
        hurry(77, 0);
        assert!(at(77).unwrap().0 <= Instant::now());
        release(false);
        assert!(!is_expected(77));
    }
    /// Dragging, snapping, maximizing: until a window rests, its animation is Windows' own.
    #[test]
    fn windows_that_move_are_left_alone() {
        let (mut s, t) = (Settled::default(), Instant::now());
        let at = |ms| t + Duration::from_millis(ms);
        assert!(s.look(1, (0, 0, 100, 100), at(0)), "just met, standing still");
        for i in 1..20 {
            assert!(!s.look(1, (i, 0, 100 + i, 100), at(i as u64 * 12)), "on its way");
        }
        assert!(!s.look(1, (19, 0, 119, 100), at(400)), "just dropped");
        // Maximized by the drop, with the pointer near the buttons.
        assert!(!s.look(1, (0, 0, 1920, 1080), at(450)) && !s.look(1, (0, 0, 1920, 1080), at(840)));
        assert!(s.look(1, (0, 0, 1920, 1080), at(860)) && s.look(2, (5, 5, 50, 50), at(860)));
    }
    #[test]
    fn an_empty_window_is_not_the_same_as_before() {
        let page: Vec<u8> = (0..48 * 27)
            .flat_map(|i| {
                if i % 5 == 0 {
                    [200, 200, 200, 255]
                } else {
                    [30, 30, 30, 255]
                }
            })
            .collect();
        let empty: Vec<u8> = (0..48 * 27).flat_map(|_| [30, 30, 30, 255]).collect();
        // Something small may have changed meanwhile, like a clock.
        let mut later = page.clone();
        later[..200].fill(120);
        assert!(alike(&page, &page) && alike(&page, &later) && !alike(&page, &empty) && !alike(&page, &page[4..]));
    }
    #[test]
    fn a_window_ends_in_its_icon_and_keeps_its_shape() {
        let (big, icon) = ((100, 100, 900, 700), (1000, 1000, 1040, 1040));
        for (style, name) in Shrink::ALL {
            let s = shape(style, big, icon, 0.0);
            assert_eq!(
                (s.big, s.now),
                ([100.0, 100.0, 900.0, 700.0], [100.0, 700.0, 0.0, 1.0]),
                "{name}"
            );
            let s = shape(style, big, icon, 1.0);
            assert!(
                (s.now[0] + s.now[1]) / 2.0 == 1020.0 && s.now[1] - s.now[0] <= 41.0 && s.now[3] < 0.01,
                "{name} {s:?}"
            );
            // Never upside down, and always on its way.
            let v: Vec<_> = (0..=50).map(|i| shape(style, big, icon, i as f32 / 50.0)).collect();
            assert!(
                v.iter().all(|s| s.now[1] > s.now[0])
                    && v.windows(2)
                        .all(|w| w[1].now[0] >= w[0].now[0] && w[1].now[3] <= w[0].now[3]),
                "{name}"
            );
        }
        let s = shape(Shrink::Scale, big, icon, 0.5);
        assert!(((s.big[2] - s.big[0]) / (s.now[1] - s.now[0]) - 4.0 / 3.0).abs() < 0.01);
    }
    /// Shows a big window of its own, sends it down and back in both styles and counts the steps shown.
    #[test]
    #[ignore]
    fn on_screen() {
        use windows::Win32::Graphics::Gdi::*;
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let me: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            unsafe extern "system" fn lines(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
                unsafe {
                    if m == WM_PAINT {
                        let mut p = PAINTSTRUCT::default();
                        let dc = BeginPaint(h, &mut p);
                        let b = CreateSolidBrush(COLORREF(0x303030));
                        for y in (0..1000).step_by(24) {
                            FillRect(
                                dc,
                                &RECT {
                                    left: 30,
                                    top: y,
                                    right: 30 + 300 + (y * 37) % 900,
                                    bottom: y + 8,
                                },
                                b,
                            );
                        }
                        let _ = DeleteObject(b.into());
                        let _ = EndPaint(h, &p);
                    }
                    DefWindowProcW(h, m, w, l)
                }
            }
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(lines),
                hInstance: me,
                lpszClassName: w!("maclarpTest"),
                hbrBackground: CreateSolidBrush(COLORREF(0xF0E0D0)),
                ..Default::default()
            });
            let w = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("maclarpTest"),
                w!("mac larp test"),
                WS_OVERLAPPEDWINDOW,
                200,
                90,
                1500,
                850,
                None,
                None,
                Some(me),
                None,
            )
            .unwrap();
            let h = w.0 as isize;
            let pump = |ms: u64| {
                let t = Instant::now();
                loop {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    if t.elapsed() >= Duration::from_millis(ms) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            let _ = ShowWindow(w, SW_SHOWNOACTIVATE);
            pump(500);
            set_on(true);
            follow([(h, (940, 1030, 980, 1070), win::frame(h))].into_iter());
            let mut s = Stage::new();
            let film = std::env::var("SHOTS").ok();
            for (style, name) in Shrink::ALL {
                set_style(style, std::env::var("SPEED").map_or(1.0, |v| v.parse().unwrap()));
                for up in [false, true] {
                    let c = Instant::now();
                    s.obey(if up { Order::Raise(h) } else { Order::Lower(h) });
                    let begin = c.elapsed().as_secs_f32() * 1000.0;
                    let picture = matches!(s.moves.first().map(|m| &m.show), Some(Show::Picture(_)));
                    if film.is_some() {
                        for m in &mut s.moves {
                            m.from = Instant::now();
                        }
                    }
                    let (mut gaps, mut last, mut shots) = (vec![], Instant::now(), vec![]);
                    loop {
                        // Filming stops the clock at each step.
                        if film.is_some()
                            && let Some(m) = s.moves.first_mut()
                            && m.landed.is_none()
                        {
                            let long = m.long();
                            m.from = Instant::now()
                                .checked_sub(Duration::from_secs_f32(long * shots.len() as f32 / 7.0))
                                .unwrap();
                        }
                        if !s.step() {
                            break;
                        }
                        pump(0);
                        if film.is_some() && shots.len() < 8 {
                            let _ = DwmFlush();
                            let _ = DwmFlush();
                            shots.push(win::grab(0, 0, 1920, 1080));
                        }
                        gaps.push(last.elapsed().as_secs_f32() * 1000.0);
                        last = Instant::now();
                    }
                    let total: f32 = gaps.iter().sum();
                    gaps.sort_by(f32::total_cmp);
                    println!(
                        "STAGE {name} up {up}, {total:.0} ms: picture {picture}, starts in {begin:.0} ms, {:.0} per second, usual gap {:.1} ms, longest {:.1} ms, minimized {}",
                        gaps.len() as f32 / total * 1000.0,
                        gaps[gaps.len() / 2],
                        gaps[gaps.len() - 1],
                        win::is_minimized(h)
                    );
                    if let Some(dir) = &film {
                        for (i, px) in shots.into_iter().flatten().enumerate() {
                            let mut img = image::RgbaImage::from_raw(1920, 1080, px).unwrap();
                            img.pixels_mut().for_each(|p| p[3] = 255);
                            let _ = img.save(format!("{dir}/st-{name}-{up}-{i}.png"));
                        }
                    }
                    pump(400);
                }
            }
            quit();
            let _ = DestroyWindow(w);
        }
    }
    /// Watches one spot of a window on the screen: it has to go once and come back once, without a gap.
    #[test]
    #[ignore]
    fn no_flicker() {
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        unsafe {
            let me: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            unsafe extern "system" fn quiet(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
                unsafe { DefWindowProcW(h, m, w, l) }
            }
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(quiet),
                hInstance: me,
                lpszClassName: w!("maclarpTestF"),
                hbrBackground: CreateSolidBrush(COLORREF(0x20D040)),
                ..Default::default()
            });
            let w = CreateWindowExW(
                if std::env::var_os("TOP").is_some() {
                    WS_EX_TOPMOST
                } else {
                    WINDOW_EX_STYLE(0)
                },
                w!("maclarpTestF"),
                w!("mac larp test"),
                WS_OVERLAPPEDWINDOW,
                300,
                120,
                1200,
                700,
                None,
                None,
                Some(me),
                None,
            )
            .unwrap();
            let h = w.0 as isize;
            let pump = |ms: u64| {
                let t = Instant::now();
                loop {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    if t.elapsed() >= Duration::from_millis(ms) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            };
            // Once the window is gone, this one becomes the active one.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(quiet),
                hInstance: me,
                lpszClassName: w!("maclarpTestN"),
                hbrBackground: CreateSolidBrush(COLORREF(0x3030C0)),
                ..Default::default()
            });
            let next = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("maclarpTestN"),
                w!("mac larp test 2"),
                WS_OVERLAPPEDWINDOW,
                280,
                100,
                1300,
                760,
                None,
                None,
                Some(me),
                None,
            )
            .unwrap();
            let _ = ShowWindow(next, SW_SHOWNOACTIVATE);
            win::activate(next.0 as isize);
            pump(200);
            let _ = ShowWindow(w, SW_SHOWNOACTIVATE);
            win::activate(h);
            pump(500);
            set_on(true);
            follow([(h, (940, 1030, 980, 1070), win::frame(h))].into_iter());
            let (to, orders) = channel();
            std::thread::spawn(move || {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
                Stage::new().run(orders)
            });
            pump(600);
            // One spot, some 200 times a second.
            let (tell, seen) = channel();
            std::thread::spawn(move || {
                loop {
                    if let Some(p) = win::grab(1400, 400, 2, 2)
                        && tell
                            .send((Instant::now(), p[1] > 150 && p[0] < 110 && p[2] < 90))
                            .is_err()
                    {
                        return;
                    }
                }
            });
            for (style, name) in Shrink::ALL {
                set_style(style, 1.0);
                for how in ["button", "dock", "up", "button", "up"] {
                    if how == "dock" {
                        let _ = to.send(Order::Raise(h));
                        pump(1500);
                    }
                    while seen.try_recv().is_ok() {}
                    let t = Instant::now();
                    let before = how == "up" || win::foreground() == h;
                    match how {
                        "button" => {
                            calm(h, 250);
                            let _ = to.send(Order::Watch(h));
                            pump(80);
                            calm(h, 250);
                            for _ in 0..6 {
                                let _ = to.send(Order::Press(h));
                                pump(12);
                            }
                            let _ = ShowWindow(w, SW_MINIMIZE);
                            win::activate(next.0 as isize);
                            let _ = to.send(Order::Gone(h));
                        }
                        "dock" => {
                            let _ = to.send(Order::Lower(h));
                        }
                        _ => {
                            let _ = to.send(Order::Raise(h));
                        }
                    }
                    pump(1000);
                    // Somebody using the PC may put another window over it.
                    let last = {
                        let mut l = LASTINPUTINFO {
                            cbSize: size_of::<LASTINPUTINFO>() as u32,
                            dwTime: 0,
                        };
                        let _ = GetLastInputInfo(&mut l);
                        windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(l.dwTime)
                    };
                    let alone = before && (how != "up" || win::foreground() == h);
                    let v: Vec<_> = seen.try_iter().collect();
                    let changes: Vec<String> = v
                        .windows(2)
                        .filter(|p| p[0].1 != p[1].1)
                        .map(|p| {
                            format!(
                                "{}@{:.0}",
                                if p[1].1 { "there" } else { "gone" },
                                (p[1].0 - t).as_secs_f32() * 1000.0
                            )
                        })
                        .collect();
                    if std::env::var_os("FIRST").is_some() {
                        println!(
                            "FLICKER first {} at the end {} {}",
                            changes.join(" "),
                            win::is_minimized(h),
                            if alone { "alone" } else { "covered" }
                        );
                        quit();
                        let _ = DestroyWindow(w);
                        let _ = DestroyWindow(next);
                        return;
                    }
                    println!(
                        "FLICKER {name} {how}: {} ({} looks) {}",
                        if last < 1300 {
                            "somebody uses the PC"
                        } else if !alone {
                            "covered by another window"
                        } else if changes.len() == 1 {
                            "ok"
                        } else {
                            "BAD"
                        },
                        v.len(),
                        changes.join(" ")
                    );
                }
            }
            // Dragged by its title bar near the button: the picture must not stay behind.
            let _ = SetWindowPos(w, None, 300, 120, 0, 0, SWP_NOSIZE);
            win::activate(h);
            pump(300);
            calm(h, 900);
            let _ = to.send(Order::Watch(h));
            pump(80);
            for i in 0..20 {
                let _ = to.send(Order::Press(h));
                pump(12);
                if i == 5 {
                    let _ = SetWindowPos(w, None, 300, 620, 0, 0, SWP_NOSIZE);
                }
                if i == 8 {
                    while seen.try_recv().is_ok() {}
                }
            }
            let v: Vec<_> = seen.try_iter().collect();
            println!(
                "FLICKER dragged: {} of {} looks still show it at the old place",
                v.iter().filter(|x| x.1).count(),
                v.len()
            );
            quit();
            let _ = DestroyWindow(w);
            let _ = DestroyWindow(next);
        }
    }
    /// Sends another program's window (HWND=…) down and back without touching the mouse, and looks
    /// at every picture the monitor shows for ones that flash up and are gone again.
    #[test]
    #[ignore]
    fn flashes() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let h: isize = std::env::var("HWND").unwrap().parse().unwrap();
        set_on(true);
        set_style(Shrink::Scale, 1.0);
        let icon = (905, 1035, 935, 1065);
        follow([(h, icon, win::frame(h))].into_iter());
        let (to, orders) = channel();
        std::thread::spawn(move || {
            unsafe {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
            }
            Stage::new().run(orders)
        });
        std::thread::sleep(Duration::from_millis(700));
        let film = crate::live::film();
        let t0 = Instant::now();
        let mut marks = vec![];
        let mut mark = |what: &'static str| marks.push((t0.elapsed().as_secs_f32() * 1000.0, what));
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        wait(200);
        for _ in 0..2 {
            mark("hover");
            for _ in 0..30 {
                if calm(h, 250) {
                    let _ = to.send(Order::Watch(h));
                }
                wait(12);
            }
            mark("press");
            for _ in 0..6 {
                calm(h, 250);
                let _ = to.send(Order::Press(h));
                wait(12);
            }
            mark("gone");
            win::show(h, SW_MINIMIZE);
            wait(3);
            let _ = to.send(Order::Gone(h));
            wait(700);
            mark("raise");
            let _ = to.send(Order::Raise(h));
            wait(1100);
            mark("lower");
            let _ = to.send(Order::Lower(h));
            wait(700);
            mark("raise");
            let _ = to.send(Order::Raise(h));
            wait(1100);
        }
        mark("own flash");
        let mine = window();
        unsafe {
            let mut c = Canvas::new(mine, (1920, 1080)).unwrap();
            let tex = c.dev.texture(64, 64, false).unwrap();
            let v = c.keep(&(tex, 64, 64)).unwrap();
            cover(mine);
            let _ = c.draw(std::iter::once((&v, {
                let mut s = shape(Shrink::Scale, (0, 0, 1, 1), (0, 0, 1, 1), 0.0);
                s.more[2] = 0.0;
                s
            })));
            let _ = SetWindowPos(hwnd(mine), Some(HWND_TOPMOST), 300, 200, 900, 600, SWP_NOACTIVATE);
            wait(30);
            c.dev
                .ctx
                .ClearRenderTargetView(c.view.as_ref().unwrap(), &[0.9, 0.1, 0.1, 1.0]);
            let _ = c.swap.Present(0, DXGI_PRESENT(0));
            let _ = DwmFlush();
            let _ = DwmFlush();
            let _ = ShowWindow(hwnd(mine), SW_HIDE);
        }
        wait(300);
        quit();
        let v = film.stop(t0);
        println!(
            "FLASH {} pictures; {}",
            v.len(),
            marks
                .iter()
                .map(|m| format!("{} {:.0}", m.1, m.0))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let off = |a: &[u8], b: &[u8]| {
            a.chunks_exact(4)
                .zip(b.chunks_exact(4))
                .filter(|(p, q)| (0..3).any(|i| p[i].abs_diff(q[i]) > 24))
                .count()
                * 400
                / a.len()
        };
        for i in 1..v.len() {
            // Different from the one before, and a little later it is like before again.
            let d = off(&v[i].1, &v[i - 1].1);
            if d < 6 {
                continue;
            }
            if let Some(k) = (i + 1..v.len())
                .take_while(|k| v[*k].0 - v[i].0 < 260.0)
                .find(|k| off(&v[*k].1, &v[i - 1].1) * 3 < d)
            {
                let last = marks
                    .iter()
                    .rev()
                    .find(|m| m.0 <= v[i].0)
                    .map_or(("", 0.0), |m| (m.1, v[i].0 - m.0));
                println!(
                    "FLASH {}% at {:.0} ms ({:.0} after {}), over after {:.0} ms",
                    d,
                    v[i].0,
                    last.1,
                    last.0,
                    v[k].0 - v[i].0
                );
                if let Ok(dir) = std::env::var("SHOTS") {
                    for (n, j) in [i - 1, i, k].into_iter().enumerate() {
                        let mut im = image::RgbaImage::from_raw(120, 67, v[j].1.clone()).unwrap();
                        im.pixels_mut().for_each(|p| {
                            p.0.swap(0, 2);
                            p[3] = 255;
                        });
                        let _ = image::imageops::resize(&im, 480, 268, image::imageops::FilterType::Triangle)
                            .save(format!("{dir}/flash-{:05.0}-{n}.png", v[i].0));
                    }
                }
            }
        }
    }
    /// Only asks open windows what is where their minimize button should be.
    #[test]
    #[ignore]
    fn buttons_of_open_windows() {
        for w in win::list_windows(&[], &mut HashMap::new()) {
            let Some(f) = w.frame else { continue };
            let v: Vec<i32> = (0..240)
                .step_by(4)
                .filter(|x| on_button(w.hwnd, (f.2 - x, f.1 + 14)))
                .collect();
            println!(
                "BUTTON {} {:?}..{:?}",
                w.app.chars().take(40).collect::<String>(),
                v.first(),
                v.last()
            );
        }
    }
}
