// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Pictures of other programs' windows: for windows that shrink into their dock icon and
//! grow back out of it, and for the previews over the dock. Windows itself draws them (as
//! "thumbnails"), live and even for minimized windows, into see-through windows of ours.
use crate::config::Shrink;
use crate::fill::{self, Goal, Way};
use crate::live::{Device, Follow};
use crate::win::{self, hwnd};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::*;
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
    /// A part of its picture (left, top, right, bottom) somewhere in the stage, as strong as this of 255.
    pub fn show(&self, to: Area, from: Area, opacity: u8) {
        let rect = |r: Area| RECT {
            left: r.0,
            top: r.1,
            right: r.2,
            bottom: r.3,
        };
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
            rcDestination: rect(to),
            rcSource: rect(from),
            opacity,
            fVisible: BOOL((opacity > 0 && to.2 > to.0 && to.3 > to.1) as i32),
            ..Default::default()
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(self.0, &p);
        }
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
pub fn calm(h: isize, ms: u64) -> bool {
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
/// It may be maximized soon: a picture of it saves time.
pub fn soon(h: isize) {
    // As long as a slow double click takes.
    expect(h, 700);
    order(Order::Ready(h));
}
/// Lets it glide to its other size. False if nobody is there to do it.
pub fn zoom(h: isize, goal: Goal) -> bool {
    win::AWAY == 0 && order(Order::Zoom(h, goal))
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
/// Whether a part of the canvas, whose corner is at `at` on the screen, lies over this place.
fn meets(r: [f32; 4], a: Area, at: (i32, i32)) -> bool {
    let (x, y) = (at.0 as f32, at.1 as f32);
    r[0] + x < a.2 as f32 && r[2] + x > a.0 as f32 && r[1] + y < a.3 as f32 && r[3] + y > a.1 as f32
}
/// Whether all of a place lies in another, but for a few pixels.
fn within(a: Area, b: Area) -> bool {
    a.0 >= b.0 - 3 && a.1 >= b.1 - 3 && a.2 <= b.2 + 3 && a.3 <= b.3 + 3
}
/// Whether a window that turns on its way waits where it is, hidden, until its picture has arrived. The picture that
/// hides it shows the window itself where it was `first`: that must lie below what moves from `now` to its new place.
fn stays(first: Area, place: Area, to: Area, now: Area) -> bool {
    let hidden = |at: Area| {
        let both = (
            at.0.max(first.0),
            at.1.max(first.1),
            at.2.min(first.2),
            at.3.min(first.3),
        );
        both.0 >= both.2 || both.1 >= both.3 || within(both, now) && within(both, to)
    };
    !hidden(to) && hidden(place)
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
/// What a window has at this point of the screen, near its top, and how far that is from its right edge and its top.
pub fn hit(h: isize, (x, y): (i32, i32)) -> Option<(u32, f32, f32)> {
    // Two threads want to know, many times a second. A program that is asked has to stop what it is doing,
    // so where nothing moved it is left alone for a while.
    type Asked = (isize, (i32, i32), Area, Instant, Option<(u32, f32, f32)>);
    static LAST: Mutex<Option<Asked>> = Mutex::new(None);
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
            return None;
        }
        let s = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd(h)).max(96) as f32 / 96.0;
        let (right, down) = ((r.right - x) as f32 / s, (y - r.top) as f32 / s);
        if !(0.0..52.0).contains(&down) || right < 0.0 {
            return None;
        }
        let place = (r.left, r.top, r.right, r.bottom);
        if let Some(l) = *LAST.lock().unwrap()
            && (l.0, l.1, l.2) == (h, (x, y), place)
            && l.3.elapsed() < Duration::from_millis(100)
        {
            return l.4;
        }
        let asked = Instant::now();
        let keep = |v| {
            *LAST.lock().unwrap() = Some((h, (x, y), place, asked, v));
            v
        };
        let Some(mut hit) = hit_of(hwnd(h), (x, y)) else {
            return keep(None);
        };
        // Windows Terminal has its buttons in a window of their own. The one around it calls all of that its title
        // bar, and Windows' own animation would play.
        if right < 240.0
            && matches!(hit, HTCAPTION | HTCLIENT)
            && let Some(b) = button_inside(h, WindowFromPoint(POINT { x, y }), (x, y))
        {
            hit = b;
        }
        keep(Some((hit, right, down)))
    }
}
/// What a window says it has at this point of the screen.
fn hit_of(w: HWND, (x, y): (i32, i32)) -> Option<u32> {
    let mut hit = 0usize;
    let at = LPARAM(((y as u16 as u32) << 16 | x as u16 as u32) as isize);
    let said = unsafe { SendMessageTimeoutW(w, WM_NCHITTEST, WPARAM(0), at, SMTO_ABORTIFHUNG, 30, Some(&mut hit)) };
    (said.0 != 0).then_some(hit as u32)
}
/// The button of the title bar that a window inside `h` has there.
fn button_inside(h: isize, inner: HWND, at: (i32, i32)) -> Option<u32> {
    let is_inside = inner != hwnd(h) && unsafe { GetAncestor(inner, GA_ROOT) } == hwnd(h);
    if !is_inside {
        return None;
    }
    hit_of(inner, at).filter(|b| matches!(*b, HTMINBUTTON | HTMAXBUTTON | HTCLOSE))
}
/// Whether a click at this point of the screen would minimize the window.
pub fn on_button(h: isize, at: (i32, i32)) -> bool {
    hit(h, at).is_some_and(|(hit, right, _)| {
        // Programs that draw their own buttons may only say "somewhere in the window". Where they say
        // "title bar" a window is dragged by, not minimized.
        right < 240.0 && (hit == HTMINBUTTON || (hit == HTCLIENT && THIRD.contains(&right)))
    })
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
        let mut s = Stage::new();
        // Making what it draws with takes longer than anybody would wait for the first window that moves.
        s.canvas();
        s.run(orders)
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
    /// Size of the screen, how strong its shadow is, how round its corners are.
    more: [f32; 4],
    /// Which part of the picture is shown: how much of its width and height, and from where on.
    part: [f32; 4],
}
const WHOLE: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
/// Which part of a picture of this size is seen in a place when it keeps its size: from its left and its top. Letters
/// that grow and jump back would look stretched. Where the place is larger, the picture's edge goes on.
fn fill_part((w, h): (f32, f32), place: [f32; 4]) -> [f32; 4] {
    let (a, b) = ((place[2] - place[0]).max(1.0), (place[3] - place[1]).max(1.0));
    [a / w.max(1.0), b / h.max(1.0), 0.0, 0.0]
}
/// Where the picture is at `t` (0 the window, 1 the icon).
fn shape(style: Shrink, big: Area, small: Area, t: f32) -> Shape {
    let t = t.clamp(0.0, 1.0);
    let f = |r: Area| [r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32];
    let (b, s) = (f(big), f(small));
    let shadow = if win::shaded() { 1.0 - smooth(t / 0.5) } else { 0.0 };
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
            part: WHOLE,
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
        part: WHOLE,
    }
}

/// Under a see-through window lies what is behind it, as blurred as Windows makes it: now.z below 0.
/// Every pixel works out which part of the window it shows, so edges are smooth however it is bent.
const SHADER: &str = r#"
cbuffer Shape : register(b0) { float4 big; float4 icon; float4 now; float4 more; float4 part; };
Texture2D pic : register(t0);
// How strong the shadow above a window is next to its corners, from 14 points outside to 10 inside; measured.
static const float ENDS[25] = { 0, 0.05, 0.09, 0.12, 0.14, 0.17, 0.19, 0.21, 0.24, 0.27, 0.31, 0.36, 0.41, 0.47,
    0.55, 0.61, 0.66, 0.7, 0.75, 0.8, 0.85, 0.89, 0.94, 0.97, 1 };
SamplerState soft : register(s0);
float4 vs(uint i : SV_VertexID) : SV_Position {
    float2 lo = float2(min(big.x, icon.x), min(now.x, now.y)) - 32, hi = float2(max(big.z, icon.z), max(now.x, now.y)) + 32;
    float2 p = lerp(lo, hi, float2(i & 1, i >> 1)) / more.xy;
    return float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1);
}
float4 ps(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy;
    float k = smoothstep(0, 1, saturate((clamp(p.y, now.x, now.y) - big.y) / max(icon.y - big.y, 1))) * max(now.z, 0);
    float l = lerp(big.x, icon.x, k), r = lerp(big.z, icon.z, k);
    float2 uv = float2((p.x - l) / max(r - l, 1), (p.y - now.x) / max(now.y - now.x, 1));
    float2 of = uv * part.xy + part.zw, dim;
    pic.GetDimensions(dim.x, dim.y);
    // The very last pixels are the window's border.
    of = lerp(of, min(of, 1 - 4 / dim), step(1.0001, part.xy));
    float4 c = pic.Sample(soft, of);
    if (now.z < 0) {
        c = 0;
        for (int i = 0; i < 24; i++) {
            float turn = i * 2.39996, wide = 90 * sqrt((i + 0.5) / 24);
            c += pic.SampleLevel(soft, of + float2(cos(turn), sin(turn)) * wide / dim, 5) / 24;
        }
        c.a = 1;
    }
    float2 out_by = max(float2(l - p.x, now.x - p.y), float2(p.x - r, p.y - now.y));
    // Slanted edges are measured across, not along the row.
    float inside = -out_by.x / max(length(float2(1, ddy(l - p.x))), 1);
    c *= saturate(min(inside, -out_by.y) + 0.5);
    // Nothing but light, to take a shadow away again.
    if (more.z < 0) {
        float i = clamp(min(p.x - l, r - p.x) / more.w - 0.5, 0, 24);
        float end = lerp(ENDS[(int)i], ENDS[min((int)i + 1, 24)], frac(i));
        return float4(c.rgb * -more.z * end, 0) * now.w;
    }
    if (more.w > 0) {
        float2 mid = float2(l + r, now.x + now.y) / 2, half_size = float2(r - l, now.y - now.x) / 2;
        float2 q = abs(p - mid) - half_size + more.w;
        c *= saturate(0.5 - (length(max(q, 0)) + min(max(q.x, q.y), 0) - more.w));
    }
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
    _comp: crate::gpu::Blend,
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
            // What fades out over a window is half transparent, and so is the shadow around it.
            let comp = crate::gpu::Blend::of(window, &swap.cast()?)?;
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
                _comp: comp,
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
    /// The same into the room of an older picture of that size. False if it has another.
    fn renew(&self, old: &ID3D11ShaderResourceView, (from, w, h): &(ID3D11Texture2D, u32, u32)) -> Result<bool> {
        unsafe {
            let tex: ID3D11Texture2D = old.GetResource()?.cast()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            if (d.Width, d.Height) != (*w, *h) {
                return Ok(false);
            }
            self.dev.ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, from, 0, None);
            self.dev.ctx.GenerateMips(old);
            Ok(true)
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
        }
        self.paint(all)?;
        unsafe { self.swap.Present(1, DXGI_PRESENT(0)).ok() }
    }
    fn paint<'a>(&mut self, all: impl Iterator<Item = (&'a ID3D11ShaderResourceView, Shape)>) -> Result<()> {
        unsafe {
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
        }
        Ok(())
    }
}
fn alike_size(a: (i32, i32), b: (i32, i32)) -> bool {
    (a.0 - b.0).abs() <= 3 && (a.1 - b.1).abs() <= 3
}
/// The same but for the borders nobody sees, which some windows of Windows' own have in their pictures.
fn but_for_borders(a: (i32, i32), b: (i32, i32)) -> bool {
    (a.0 - b.0).abs() <= 20 && (a.1 - b.1).abs() <= 20
}
/// Whether a picture of this size shows a window that has changed since it had one `from` before. What it was told to
/// become doesn't count: terminals only take sizes that whole letters fit in, others have borders nobody sees.
fn has_changed(now: (i32, i32), from: (i32, i32), to: (i32, i32)) -> bool {
    alike_size(now, to) || !alike_size(now, from)
}
/// Not somewhere else altogether, such as where somebody has dragged it meanwhile.
fn near_enough(a: Area, b: Area) -> bool {
    [(a.0, b.0), (a.1, b.1), (a.2, b.2), (a.3, b.3)]
        .iter()
        .all(|(a, b)| (a - b).abs() <= 80)
}
/// Whether one can see through a window, by a small picture of it. Its corners and its shadow don't count.
fn see_through(gist: &[u8]) -> bool {
    let clear = gist.chunks_exact(4).filter(|p| (1..235).contains(&p[3])).count();
    clear * 16 > gist.len()
}
/// Whether there is nothing in it but one color.
fn plain(gist: &[u8]) -> bool {
    let Some(first) = gist.get(gist.len() / 8 * 4..).and_then(|g| g.get(..4)) else {
        return true;
    };
    let other = gist
        .chunks_exact(4)
        .filter(|p| p.iter().zip(first).any(|(x, y)| x.abs_diff(*y) > 14))
        .count();
    other * 4 <= gist.len() / 50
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
    /// Who asked for it to come up, and what was in front then.
    call: Option<win::Call>,
    landed: Option<Landed>,
    /// It comes back in another size, with this part of its old picture.
    part: Option<[f32; 4]>,
    style: Shrink,
    speed: f32,
}
/// The window is back, but may still have to draw itself.
struct Landed {
    asked: Instant,
    since: Instant,
    before: Option<Vec<u8>>,
    look: Option<Follow>,
    drawn: Option<Instant>,
    /// It has the whole monitor, as games do. They take longer to draw again, and never look the same twice.
    whole: bool,
    /// How many pictures in a row had something in them.
    seen: u32,
}
impl Landed {
    /// Whether a game draws again. The first picture is an old one that Windows still had, and then it may be black for
    /// a moment. One that stands still sends no more of them.
    fn plays(&self) -> bool {
        let t = self.since.elapsed();
        self.seen >= 5 && t > Duration::from_millis(150) || self.seen > 0 && t > Duration::from_millis(600)
    }
    /// The longest its picture waits.
    fn hold(&self) -> Duration {
        if self.whole { HOLD * 3 } else { HOLD }
    }
    /// A program that was asleep may need a while to come back at all; until then its picture must not go.
    fn wait(&mut self, minimized: bool, now: Instant) {
        if minimized && now.duration_since(self.asked) < SLEEPY {
            self.since = now;
        }
    }
    /// How solid the picture over it still is.
    fn solid(&self) -> f32 {
        let from = self.drawn.map_or(self.hold(), |d| {
            (d + Duration::from_millis(60))
                .duration_since(self.since)
                .clamp(Duration::from_millis(110), self.hold())
        });
        1.0 - (self.since.elapsed().saturating_sub(from).as_secs_f32() / 0.08).min(1.0)
    }
}
/// The longest a picture waits for its window.
const HOLD: Duration = Duration::from_millis(500);
/// And for a program that doesn't answer.
const SLEEPY: Duration = Duration::from_secs(2);
impl Move {
    fn bring(&mut self) {
        self.call.take().unwrap_or_else(|| win::Call::new(self.hwnd)).bring();
    }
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

/// A picture and its size.
type Sized = (ID3D11ShaderResourceView, (f32, f32));
/// A window on its way to another size. It gets that at the start, so it can draw itself while its picture is over it.
/// A growing one would show all around its picture; there is a picture of everything behind it as well. Without that
/// one it gets its size at the end.
struct Glide {
    hwnd: isize,
    way: Way,
    from: Area,
    since: Instant,
    long: f32,
    picture: Sized,
    look: Follow,
    /// What it looks like at its new size, and since when.
    new: Option<(Sized, Instant)>,
    /// What the monitor showed before, and whether the window has its new size already.
    behind: Option<ID3D11ShaderResourceView>,
    /// Where the window was in that picture, and where it really is by now, hidden below a part of it.
    first: Area,
    place: Area,
    /// The monitor as it was, for a window one can see through: blurred, or its old self would shine through.
    under: Option<ID3D11ShaderResourceView>,
    arrived: bool,
    /// It stays where it is until its new look is there, but not for long.
    asked: Option<Instant>,
    /// When it arrived, and when the window was seen there.
    landed: Option<Instant>,
    drawn: Option<Instant>,
    times: Times,
}
/// What a glide was like, for the detailed log.
struct Times {
    /// When it was asked for, and how long until its picture lay over the window.
    from: Instant,
    ready: Duration,
    /// The last picture of it, how many there were and the longest wait for one, once it moved.
    last: Option<Instant>,
    count: u32,
    longest: Duration,
    /// Until it moved, and until its new look came.
    moved: Option<Duration>,
    new: Option<Duration>,
}
impl Times {
    fn step(&mut self, moves: bool) {
        if !moves {
            return;
        }
        let now = Instant::now();
        self.moved.get_or_insert(now - self.from);
        if let Some(l) = self.last.replace(now) {
            self.longest = self.longest.max(now - l);
        }
        self.count += 1;
    }
    fn tell(&self, h: isize) {
        let ms = |d: Option<Duration>| d.map_or(-1, |d| d.as_millis() as i64);
        crate::config::detail(|| {
            format!(
                "{} glides: picture after {} ms, moves after {} ms, new look after {} ms, {} pictures, longest wait {} ms",
                win::program_of(h),
                self.ready.as_millis(),
                ms(self.moved),
                ms(self.new),
                self.count,
                self.longest.as_millis()
            )
        });
    }
}
/// The longest it waits for a program to draw itself anew. Any longer feels as if the click had got lost.
const STILL: Duration = Duration::from_millis(35);
/// How far it is: quick at first, then softly to a stop, without going too far.
fn ease(t: f32) -> f32 {
    let f = |t: f32| 1.0 - (1.0 + 9.0 * t) * (-9.0 * t).exp();
    f(t.clamp(0.0, 1.0)) / f(1.0)
}
/// How long a window's new look takes to cover the old one.
const LOOKS: Duration = Duration::from_millis(115);
impl Glide {
    fn at(&self) -> f32 {
        (self.since.elapsed().as_secs_f32() / self.long).min(1.0)
    }
    fn area(&self) -> [f32; 4] {
        between(self.from, self.way.to, self.at())
    }
    /// How solid the picture over the window still is.
    fn solid(&self) -> f32 {
        let Some(l) = self.landed else { return 1.0 };
        // A program may need a moment to fill its new size.
        let last = l + Duration::from_millis(320);
        let from = self
            .drawn
            .map_or(last, |d| (d.max(l) + Duration::from_millis(40)).min(last));
        // The same as the window below by now, so it can go at once. Half transparent, some graphics cards would show
        // it darker than both.
        if let Some((_, since)) = &self.new {
            let whole = *since + LOOKS;
            if whole <= last {
                return if Instant::now() < from.max(whole) { 1.0 } else { 0.0 };
            }
        }
        1.0 - (Instant::now().saturating_duration_since(from).as_secs_f32() / 0.11).min(1.0)
    }
}
/// What lies around a place, `by` far and no farther than the screen goes: below, left and right of it. Not above:
/// there is the bar, and in a picture of the screen the dark top behind it isn't as dark as on the monitor.
fn around(r: [f32; 4], by: f32, (w, h): (f32, f32)) -> Vec<[f32; 4]> {
    let o = [(r[0] - by).max(0.0), r[1], (r[2] + by).min(w), (r[3] + by).min(h)];
    let mut v = vec![
        [o[0], r[3], o[2], o[3]],
        [o[0], r[1], r[0], r[3]],
        [r[2], r[1], o[2], r[3]],
    ];
    v.retain(|s| s[2] - s[0] >= 1.0 && s[3] - s[1] >= 1.0);
    v
}
/// How dark Windows' shadow of the window in front is above it, by the distance in points; measured.
const ABOVE: [f32; 13] = [
    0.141, 0.114, 0.103, 0.086, 0.07, 0.054, 0.043, 0.038, 0.027, 0.022, 0.02, 0.005, 0.005,
];
/// How far to each side of a window its shadow above it goes, in points. The shader knows how it fades there.
const ENDS: f32 = 14.0;
/// The rows above a place that has its shadow already, though the window isn't seen there yet, and how much light each
/// needs so that nobody sees it. A picture of what is there would show: the bar's dark top isn't the same in it.
fn lights(r: [f32; 4], scale: f32) -> Vec<([f32; 4], f32)> {
    (0..(ABOVE.len() as f32 * scale) as usize)
        .map(|i| {
            let y = r[1] - 1.0 - i as f32;
            (
                [r[0] - ENDS * scale, y, r[2] + ENDS * scale, y + 1.0],
                ABOVE[(i as f32 / scale) as usize],
            )
        })
        .filter(|(r, _)| r[1] >= 0.0)
        .collect()
}
fn between(a: Area, b: Area, t: f32) -> [f32; 4] {
    let k = ease(t);
    [(a.0, b.0), (a.1, b.1), (a.2, b.2), (a.3, b.3)].map(|(a, b)| mix(a as f32, b as f32, k))
}

enum Order {
    /// It is maximized, goes beside another or gets its old size back.
    Zoom(isize, Goal),
    /// That may happen any moment.
    Ready(isize),
    /// It may be minimized any moment.
    Watch(isize),
    /// The button is held down on its minimize button.
    Press(isize),
    /// It may minimize itself without a word.
    Remember(isize),
    /// Windows has minimized it.
    Gone(isize),
    Lower(isize),
    Raise(isize),
    /// The same, but it comes back somewhere else.
    Land(isize, Area),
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
    // It would only look as if it went, and then still be there.
    if win::is_out_of_reach(h) {
        return;
    }
    if !(ON.load(Relaxed) && win::AWAY == 0 && order(Order::Lower(h))) {
        win::show(h, SW_MINIMIZE);
    }
}
/// Brings a window to the front, out of its icon if it was minimized.
pub fn raise(h: isize) {
    if !(ON.load(Relaxed) && win::AWAY == 0 && win::is_minimized(h) && order(Order::Raise(h))) {
        win::bring(h);
    }
}

/// Brings a minimized window back that has been told another place meanwhile.
pub fn land(h: isize, to: Area) {
    if !(ON.load(Relaxed) && win::AWAY == 0 && order(Order::Land(h, to))) {
        win::bring(h);
    }
}
/// What was visible of a window before it was minimized.
pub fn last_seen(h: isize) -> Option<Area> {
    Stage::icon(h).and_then(|i| i.1)
}
/// The next glide of this window is a short one: somebody waits for it.
pub fn quick(h: isize) {
    QUICK.store(h, Relaxed);
}
/// Somebody may be about to leave a full-screen app. Many games minimize themselves then, and come back black: this
/// is the picture that stays over them until they draw again.
pub fn remember(h: isize) {
    if ON.load(Relaxed) && win::AWAY == 0 && h != 0 && !win::is_minimized(h) {
        order(Order::Remember(h));
    }
}
/// One of our own panes has just left the screen. Pictures of the monitor from before still have it in them, and a
/// window that glides over one would show it for a moment.
pub fn pane_left() {
    *PANE.lock().unwrap() = Some(Instant::now());
}
static PANE: Mutex<Option<Instant>> = Mutex::new(None);
static QUICK: AtomicIsize = AtomicIsize::new(0);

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
    /// What the last full-screen app looked like when one left it.
    last: Option<(isize, ID3D11ShaderResourceView, Area)>,
    moves: Vec<Move>,
    glide: Option<Glide>,
    /// The window whose picture a glide waits for; it stays however long that takes.
    wanted: Option<isize>,
    /// Goes somewhere as soon as it is up from the dock.
    later: Option<(isize, Goal)>,
    /// The whole monitor, for a window that may grow.
    screen: Option<(Follow, isize)>,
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
            last: None,
            moves: vec![],
            glide: None,
            wanted: None,
            later: None,
            screen: None,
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
        self.settle();
        self.over = None;
        self.screen = None;
        self.watch.clear();
        self.kept.clear();
        self.last = None;
        self.moves.retain_mut(|m| {
            if m.up && m.landed.is_none() {
                m.bring();
            }
            false
        });
    }
    /// Ends what glides at once.
    fn settle(&mut self) {
        if let Some(g) = self.glide.take()
            && !g.arrived
        {
            fill::arrive(g.hwnd, &g.way);
        }
    }
    /// Follows the monitor a window is on.
    fn screen(&mut self, h: isize) {
        use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
        let m = unsafe { MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST) };
        if self.screen.as_ref().is_none_or(|s| s.1 != m.0 as isize)
            && let Some(c) = &self.canvas
        {
            self.screen = Follow::monitor(&c.dev, m).ok().map(|f| (f, m.0 as isize));
        }
    }
    fn zoom(&mut self, h: isize, goal: Goal) {
        if self.moves.iter().any(|m| m.hwnd == h && m.up) {
            self.later = Some((h, goal));
            return;
        }
        // Once it is there the next way begins like any other, with new pictures. What is drawn stays until then.
        if self.glide.as_ref().is_some_and(|g| {
            g.hwnd == h && g.landed.is_some() && win::frame(h).is_some_and(|f| near_enough(f, g.way.to))
        }) && let Some(g) = self.glide.take()
        {
            g.times.tell(h);
        }
        // Asked again on its way it turns around where it is.
        if let Some(g) = self.glide.as_mut().filter(|g| g.hwnd == h) {
            let [l, t, r, b] = g.area().map(|v| v.round() as i32);
            let now = (l, t, r, b);
            // Until it has arrived, the window itself may not be where it was told to go.
            let back = g.landed.is_none() && goal == Goal::Toggle;
            let way = if back { Some(g.way.back()) } else { fill::way(h, goal) };
            if let Some(way) = way {
                g.from = now;
                // It never went, so it is there already.
                let there = back && !g.arrived && g.behind.is_none();
                (g.way, g.since, g.landed, g.drawn) = (way, Instant::now(), None, None);
                g.asked = None;
                if let Some((v, _)) = g.new.take() {
                    g.picture = v;
                }
                // In the open it would show at once.
                g.arrived = there
                    || match &g.behind {
                        Some(_) => !stays(g.first, g.place, way.to, now),
                        None => !way.grow,
                    };
                if g.arrived {
                    g.place = way.to;
                }
                if g.arrived && !there {
                    fill::arrive(h, &way);
                } else {
                    fill::plan(h, &way, Duration::from_secs_f32(g.long));
                }
                return;
            }
        }
        self.settle();
        let asked = Instant::now();
        let Some(way) = fill::way(h, goal) else { return };
        let glides = self.moves.is_empty() && {
            expect(h, 300);
            self.wanted = Some(h);
            self.watch(h);
            let left = PANE.lock().unwrap().take();
            if left.is_some_and(|t| t.elapsed() < Duration::from_millis(700)) {
                unsafe {
                    let _ = DwmFlush();
                    let _ = DwmFlush();
                }
                // A new one begins with what is there now.
                self.screen = None;
            }
            self.screen(h);
            let t = Instant::now();
            // Pictures from before belong to another size.
            let size = (way.from.2 - way.from.0, way.from.3 - way.from.1);
            loop {
                self.look();
                let behind = !way.grow || self.screen.as_ref().is_none_or(|s| s.0.picture.is_some());
                // One that moves away needs it more than one that only grows.
                let late = t.elapsed() > Duration::from_millis(if within(way.from, way.to) { 80 } else { 160 });
                // The first picture of a window takes longer than any other.
                let never = t.elapsed() > Duration::from_millis(260);
                match self.watch.get(&h) {
                    None => break false,
                    Some((f, _)) if f.picture.is_some() && but_for_borders(f.size(), size) && (behind || late) => {
                        break true;
                    }
                    // Better one of another size than a jump.
                    _ if never => break self.watch.get(&h).is_some_and(|w| w.0.picture.is_some()),
                    _ => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        };
        self.wanted = None;
        let picture = |s: &mut Self| {
            let (look, _) = s.watch.remove(&h)?;
            let p = look.picture.as_ref()?;
            let v = s.canvas.as_ref()?.keep(p).ok()?;
            Some(((v, (p.1 as f32, p.2 as f32)), look))
        };
        let Some((picture, look)) = glides.then(|| picture(self)).flatten() else {
            let has = self.watch.get(&h).map(|(f, _)| (f.picture.is_some(), f.size()));
            let (what, from) = (win::program_of(h), way.from);
            crate::config::detail(|| format!("{what} changes its size without gliding: {has:?}, not {from:?}"));
            return fill::arrive(h, &way);
        };
        self.go(way.from);
        let s = win::screen();
        let (size, to) = ((s.right - s.left, s.bottom - s.top), way.to);
        // Only if all of it is on this monitor.
        let inside = to.0 >= s.left && to.1 >= s.top && to.2 <= s.right && to.3 <= s.bottom;
        let clear = self
            .canvas
            .as_ref()
            .and_then(|c| c.gist(&picture.0).ok())
            .is_some_and(|g| see_through(&g));
        let screen = self
            .screen
            .take()
            .filter(|_| way.grow && inside || clear)
            .and_then(|(f, _)| {
                let p = f.picture.as_ref().filter(|p| (p.1 as i32, p.2 as i32) == size)?;
                self.canvas.as_ref()?.keep(p).ok()
            });
        let under = screen.clone().filter(|_| clear);
        let behind = screen.filter(|_| way.grow && inside);
        // It would be seen twice: here until the end, and on its way.
        if behind.is_none() && way.grow && inside && !within(way.from, way.to) {
            let what = win::program_of(h);
            crate::config::detail(|| format!("{what} moves without gliding: no picture of the monitor"));
            return fill::arrive(h, &way);
        }
        let early = !way.grow || behind.is_some();
        self.glide = Some(Glide {
            hwnd: h,
            way,
            from: way.from,
            since: Instant::now(),
            long: if QUICK.swap(0, Relaxed) == h { 0.2 } else { 0.34 }
                / (SPEED.load(Relaxed) as f32 / 100.0).clamp(0.25, 2.0),
            picture,
            look,
            new: None,
            behind,
            first: way.from,
            place: way.to,
            under,
            arrived: false,
            asked: None,
            landed: None,
            drawn: None,
            times: Times {
                from: asked,
                ready: Duration::ZERO,
                last: None,
                count: 0,
                longest: Duration::ZERO,
                moved: None,
                new: None,
            },
        });
        // The picture lies over the window before that changes, so nothing flashes.
        self.step();
        let Some(g) = &mut self.glide else { return };
        g.since = Instant::now();
        g.times.ready = asked.elapsed();
        if early {
            unsafe {
                // What was just drawn has to be on the screen, not only on its way there.
                let _ = DwmFlush();
                let _ = DwmFlush();
            }
            fill::arrive(h, &way);
            (g.arrived, g.asked) = (true, Some(Instant::now()));
        }
    }
    /// One step of what glides.
    fn glide(&mut self) {
        let Some(g) = &mut self.glide else { return };
        if !win::exists(g.hwnd) || win::is_minimized(g.hwnd) {
            self.glide = None;
            return;
        }
        // A program needs a moment to draw itself at its new size.
        if let Some(t) = g.asked {
            if g.new.is_none() && t.elapsed() < STILL {
                g.since = Instant::now();
            } else {
                g.asked = None;
            }
        }
        if g.landed.is_none() && g.at() >= 1.0 {
            if !std::mem::replace(&mut g.arrived, true) {
                g.place = g.way.to;
                fill::arrive(g.hwnd, &g.way);
            }
            g.landed = Some(Instant::now());
        }
        let t = g.way.to;
        if let Some(c) = &self.canvas
            && g.arrived
        {
            let came = g.look.pull(&c.dev).unwrap_or(false);
            let size = (t.2 - t.0, t.3 - t.1);
            let old = (g.picture.1.0 as i32, g.picture.1.1 as i32);
            let there = |now| has_changed(now, old, size);
            if there(g.look.size()) {
                g.drawn.get_or_insert_with(Instant::now);
            }
            if came
                && let Some(p) = &g.look.picture
                && there((p.1 as i32, p.2 as i32))
                // A new one for every picture would be hundreds of megabytes a second.
                && !g.new.as_ref().is_some_and(|n| c.renew(&n.0.0, p).unwrap_or(false))
                && let Ok(v) = c.keep(p)
            {
                let since = g.new.as_ref().map_or_else(Instant::now, |n| n.1);
                g.times.new.get_or_insert(g.times.from.elapsed());
                g.new = Some(((v, (p.1 as f32, p.2 as f32)), since));
                // It goes to where the window really ends, or that would be a jump at the end.
                if let Some(f) = win::frame(g.hwnd).filter(|f| near_enough(*f, t)) {
                    (g.way.to, g.place) = (f, f);
                }
            }
        }
        g.times.step(g.asked.is_none() && g.landed.is_none());
        if g.solid() <= 0.0 {
            g.times.tell(g.hwnd);
            self.glide = None;
        }
    }
    /// Works on the monitor this place is on, unless something is still moving on another.
    fn go(&mut self, f: Area) {
        if !self.moves.is_empty() || self.over.is_some() || self.glide.is_some() {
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
        if self.watch.contains_key(&h)
            || self.glide.as_ref().is_some_and(|g| g.hwnd == h)
            || self.moves.iter().any(|m| m.hwnd == h)
        {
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
        self.watch.retain(|h, _| self.wanted == Some(*h) || is_expected(*h));
        if self.last.as_ref().is_some_and(|l| !win::exists(l.0)) {
            self.last = None;
        }
        if self.watch.is_empty() {
            self.screen = None;
        }
        if self.over.as_ref().is_some_and(|b| {
            !self.watch.contains_key(&b.0) || self.held.is_none_or(|h| h.2.elapsed() > Duration::from_millis(100))
        }) {
            self.over = None;
        }
        let Some(c) = &self.canvas else { return };
        if let Some((f, _)) = &mut self.screen {
            let _ = f.pull(&c.dev);
        }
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
                    (Ok(false), _) => l.whole && l.plays(),
                    (Ok(true), Show::Picture(old)) => {
                        if l.before.is_none() {
                            l.before = c.gist(old).ok();
                        }
                        let now = f
                            .picture
                            .as_ref()
                            .and_then(|p| c.keep(p).ok())
                            .and_then(|v| c.gist(&v).ok());
                        if l.whole {
                            l.seen = if now.as_deref().is_none_or(plain) {
                                0
                            } else {
                                l.seen + 1
                            };
                        }
                        let now_drawn = now.as_deref().is_some_and(|n| !plain(n));
                        let same = now.zip(l.before.as_ref()).is_none_or(|(a, b)| alike(&a, b));
                        #[cfg(test)]
                        println!("LANDED {} ms: same {same}", l.since.elapsed().as_millis());
                        if l.whole {
                            l.plays()
                        } else if m.part.is_some() {
                            // It can't look the same at another size.
                            now_drawn
                        } else {
                            same
                        }
                    }
                    _ => true,
                };
                if done {
                    crate::config::detail(|| {
                        format!(
                            "{} is back: asked for {} ms ago, drawn after {} ms, whole monitor: {}",
                            win::program_of(m.hwnd),
                            l.asked.elapsed().as_millis(),
                            l.since.elapsed().as_millis(),
                            l.whole
                        )
                    });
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
        if !self.kept.contains_key(&h)
            && let Some((_, v, big)) = self.last.as_ref().filter(|l| l.0 == h)
        {
            self.kept.insert(h, (v.clone(), *big));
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
            call: None,
            landed: None,
            part: None,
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
    fn remember(&mut self, h: isize) {
        // Nothing that moves may wait for this.
        if !self.moves.is_empty() || self.glide.is_some() {
            return;
        }
        let Some(at) = win::frame(h) else { return };
        self.go(at);
        let Some(c) = self.canvas() else { return };
        let Ok(mut f) = Follow::quietly(&c.dev, h) else { return };
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(80) && !f.pull(&c.dev).unwrap_or(true) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let seen = f.picture.as_ref().and_then(|p| c.keep(p).ok());
        // An older one is better than a black one.
        if let Some(v) = seen.filter(|v| c.gist(v).is_ok_and(|g| !plain(&g))) {
            crate::config::detail(|| {
                format!(
                    "{} is remembered after {} ms",
                    win::program_of(h),
                    t.elapsed().as_millis()
                )
            });
            self.last = Some((h, v, at));
        }
    }
    /// Lays the window's picture exactly over it: whenever the window goes, the picture is there.
    fn press(&mut self, h: isize) {
        self.watch(h);
        self.look();
        if let Some(at) = self.watch.get(&h).map(|w| w.1) {
            self.go(at);
        }
        let Some((f, at)) = self.watch.get(&h) else {
            return;
        };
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
        if matches!(o, Order::Gone(_) | Order::Lower(_) | Order::Raise(_) | Order::Land(..)) {
            self.settle();
        }
        match o {
            Order::Zoom(h, goal) => self.zoom(h, goal),
            #[cfg(test)]
            Order::Press(h) if std::env::var_os("FIRST").is_some() => {
                self.press(h);
                println!("FLICKER press over {}", self.over.is_some());
            }
            Order::Press(h) => self.press(h),
            Order::Watch(h) => self.watch(h),
            Order::Ready(h) => {
                self.watch(h);
                self.screen(h);
            }
            Order::Remember(h) => self.remember(h),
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
            Order::Land(h, to) => {
                let call = win::Call::new(h);
                if !self.add(h, true) {
                    call.bring();
                } else if let Some(m) = self.moves.iter_mut().find(|m| m.hwnd == h) {
                    let old = ((m.big.2 - m.big.0) as f32, (m.big.3 - m.big.1) as f32);
                    // Not stretched: its picture is cut off where the new place ends.
                    m.part = Some(fill_part(old, [to.0, to.1, to.2, to.3].map(|v| v as f32)));
                    (m.big, m.call) = (to, Some(call));
                }
            }
            Order::Raise(h) => {
                let call = win::Call::new(h);
                if !self.add(h, true) {
                    call.bring();
                } else if let Some(m) = self.moves.iter_mut().find(|m| m.hwnd == h) {
                    m.call = Some(call);
                }
            }
        }
    }
    /// One step of everything that moves; true while something does.
    fn step(&mut self) -> bool {
        self.glide();
        self.moves.retain_mut(|m| {
            if m.from.elapsed().as_secs_f32() < m.long() {
                return true;
            }
            if !m.up {
                return false;
            }
            // The picture stays until the window itself has been drawn under it.
            let l = m.landed.get_or_insert_with(|| {
                calm(m.hwnd, 900);
                m.call.take().unwrap_or_else(|| win::Call::new(m.hwnd)).bring();
                Landed {
                    asked: Instant::now(),
                    since: Instant::now(),
                    before: None,
                    look: None,
                    drawn: None,
                    seen: 0,
                    whole: {
                        let (b, all) = (
                            m.big,
                            win::monitor_at(((m.big.0 + m.big.2) / 2, (m.big.1 + m.big.3) / 2)).0,
                        );
                        b.0 <= all.0 && b.1 <= all.1 && b.2 >= all.2 && b.3 >= all.3
                    },
                }
            });
            l.wait(win::is_minimized(m.hwnd), Instant::now());
            l.solid() > 0.0 || {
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
        // One that may only be maximized can wait: a window over everything costs the programs below time.
        let soon = self.over.is_some()
            || self.watch.keys().any(|h| is_calm(*h))
            || !self.watch.is_empty()
                && unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 };
        let need = !self.moves.is_empty() || soon || self.glide.is_some();
        if !self.moves.is_empty() || self.glide.is_some() {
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
            let mut glides = vec![];
            if let Some(g) = &self.glide {
                let (a, t) = (g.area(), g.at());
                let (a, dpi) = (
                    [
                        a[0] - s.left as f32,
                        a[1] - s.top as f32,
                        a[2] - s.left as f32,
                        a[3] - s.top as f32,
                    ],
                    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd(g.hwnd)).max(96) },
                );
                // The window has a shadow of its own at both ends. One that grows needs none on its way.
                let shadow = if g.way.larger() || !win::shaded() {
                    0.0
                } else {
                    smooth(t / 0.2) * smooth((1.0 - t) / 0.25)
                };
                let mut one = Shape {
                    big: a,
                    small: a,
                    now: [a[1], a[3], 0.0, g.solid()],
                    more: [0.0, 0.0, shadow, 8.0 * dpi as f32 / 96.0],
                    part: fill_part(g.picture.1, a),
                };
                let (to, size) = (here(g.place), ((s.right - s.left) as f32, (s.bottom - s.top) as f32));
                let r = [to.0 as f32, to.1 as f32, to.2 as f32, to.3 as f32];
                let still = |r: [f32; 4], solid: f32| Shape {
                    big: r,
                    small: r,
                    now: [r[1], r[3], 0.0, solid],
                    more: [0.0; 4],
                    part: [
                        (r[2] - r[0]) / size.0,
                        (r[3] - r[1]) / size.1,
                        r[0] / size.0,
                        r[1] / size.1,
                    ],
                };
                if let Some(v) = &g.behind {
                    // Until the window itself is there.
                    if g.solid() >= 1.0 {
                        glides.push((v.clone(), still(r, 1.0)));
                    }
                    // It has its full size already, and the shadow of that around it: that only comes at the end, and
                    // at once. Fading, this would be a dark edge beside the window for a moment.
                    if g.way.grow && g.solid() >= 1.0 && win::shaded() {
                        let by = 48.0 * dpi as f32 / 96.0;
                        glides.extend(
                            around(r, by, size)
                                .into_iter()
                                // Where it was itself, the picture still shows it.
                                .filter(|o| g.way.fills() || !meets(*o, g.from, (s.left, s.top)))
                                .map(|r| (v.clone(), still(r, 1.0))),
                        );
                        if g.arrived {
                            glides.extend(lights(r, dpi as f32 / 96.0).into_iter().map(|(r, light)| {
                                let mut s = still(r, 1.0);
                                (s.more[2], s.more[3]) = (-light, dpi as f32 / 96.0);
                                (v.clone(), s)
                            }));
                        }
                    }
                }
                if let Some(v) = &g.under {
                    let mut s = still(a, g.solid());
                    (s.now[2], s.more[3]) = (-1.0, one.more[3]);
                    glides.push((v.clone(), s));
                }
                // What it draws first may not be all of it yet.
                let come = g
                    .new
                    .as_ref()
                    .map_or(0.0, |(_, since)| smooth((since.elapsed().as_secs_f32() - 0.025) / 0.09));
                // The smaller one doesn't fill its place until it is nearly there.
                let come = if g.way.larger() {
                    come
                } else {
                    come.min(smooth((t - 0.4) / 0.25))
                };
                // Once that is all there the old one has to go, or it would shine through again while both fade out.
                if come < 1.0 {
                    glides.push((g.picture.0.clone(), one));
                    one.more[2] = 0.0;
                }
                if let Some(((v, size), _)) = &g.new {
                    one.now[3] *= come;
                    one.part = fill_part(*size, a);
                    glides.push((v.clone(), one));
                }
            }
            let bad = self.canvas().is_some_and(|c| {
                c.draw(
                    moves
                        .iter()
                        .filter_map(|m| match &m.show {
                            Show::Picture(v) => {
                                let mut s = shape(m.style, here(m.big), here(m.small), m.at());
                                s.part = m.part.unwrap_or(WHOLE);
                                if let Some(l) = &m.landed {
                                    s.now[3] *= l.solid();
                                    s.more[2] = 0.0;
                                }
                                Some((v, s))
                            }
                            _ => None,
                        })
                        .chain(over.iter().map(|(_, v, big)| (v, still(*big))))
                        .chain(glides.iter().map(|(v, s)| (v, *s))),
                )
                .is_err()
            });
            (self.moves, self.over) = (moves, over);
            if bad {
                self.lost();
            }
        }
        if need && !self.shown {
            // Only once it is drawn: what a new canvas holds until then differs between graphics cards.
            cover(self.window);
        }
        if !need && self.shown {
            win::set_visible(self.window, false);
        }
        self.shown = need;
        !self.moves.is_empty() || self.glide.is_some()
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
            let calm = self.moves.is_empty() && self.glide.is_none() && !self.watch.is_empty() && self.shown;
            if self.over.is_some() != held || std::mem::take(&mut self.fresh) {
                (held, idle) = (self.over.is_some(), false);
            }
            if !(calm && idle) {
                busy = self.step();
            }
            if self.moves.is_empty()
                && let Some((h, goal)) = self.later.take()
            {
                self.zoom(h, goal);
                busy = true;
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
    fn a_picture_waits_for_a_slow_program() {
        let t = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        let ms = |n| t + Duration::from_millis(n);
        let mut l = Landed {
            asked: t,
            since: t,
            before: None,
            look: None,
            drawn: None,
            whole: false,
            seen: 0,
        };
        l.wait(true, ms(900));
        l.wait(false, ms(1000));
        assert_eq!(l.since, ms(900), "counts from when the window was back");
        l.wait(true, ms(2500));
        assert_eq!(l.since, ms(900), "but not for ever");
        assert_eq!(l.solid(), 0.0);
        (l.since, l.asked) = (Instant::now(), Instant::now());
        assert_eq!(l.solid(), 1.0);
        // A game that has the whole monitor gets longer.
        l.since = Instant::now().checked_sub(Duration::from_millis(900)).unwrap();
        assert_eq!(l.solid(), 0.0);
        l.whole = true;
        assert_eq!(l.solid(), 1.0);
        // Its first picture is an old one. One that stands still sends nothing more.
        let mut at = |ms, seen| {
            (l.since, l.seen) = (Instant::now().checked_sub(Duration::from_millis(ms)).unwrap(), seen);
            l.plays()
        };
        assert!(!at(30, 1) && !at(400, 1) && !at(60, 5) && !at(900, 0));
        assert!(at(200, 5) && at(700, 1));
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
        assert!(plain(&empty) && !plain(&page) && plain(&[]));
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
    #[test]
    fn what_is_around_a_window_is_covered_once() {
        let v = around([5.0, 32.0, 1915.0, 1021.0], 48.0, (1920.0, 1080.0));
        assert_eq!(v.len(), 3);
        for (x, y, n) in [
            (2.5, 500.5, 1),
            (1917.5, 500.5, 1),
            (900.5, 10.5, 0),
            (900.5, 1040.5, 1),
            (900.5, 500.5, 0),
            (900.5, 1075.5, 0),
        ] {
            let on = v
                .iter()
                .filter(|r| x > r[0] && x < r[2] && y > r[1] && y < r[3])
                .count();
            assert_eq!(on, n, "{x} {y}");
        }
        // Where it reaches the edge of the screen there is nothing to cover.
        assert_eq!(around([0.0, 0.0, 1920.0, 1080.0], 48.0, (1920.0, 1080.0)).len(), 0);
    }
    #[test]
    fn the_shadow_above_is_taken_away_row_by_row() {
        for scale in [1.0, 1.5, 2.0] {
            let v = lights([5.0, 60.0, 1915.0, 1021.0], scale);
            assert_eq!(v.len(), (13.0 * scale) as usize);
            let by = ENDS * scale;
            assert!(v[0].0 == [5.0 - by, 59.0, 1915.0 + by, 60.0] && v[0].1 == ABOVE[0]);
            assert!(v.windows(2).all(|w| w[1].1 <= w[0].1 && w[1].0[3] == w[0].0[1]));
        }
        assert_eq!(
            lights([0.0, 4.0, 100.0, 100.0], 1.0).len(),
            4,
            "not past the top of the screen"
        );
    }
    #[test]
    fn a_window_glides_straight_to_its_new_size() {
        let (a, b) = ((300, 200, 1300, 900), (5, 30, 1915, 1020));
        assert_eq!(between(a, b, 0.0), [300.0, 200.0, 1300.0, 900.0]);
        assert_eq!(between(a, b, 1.0), [5.0, 30.0, 1915.0, 1020.0]);
        let mut last = 0.0;
        for i in 1..=100 {
            let k = ease(i as f32 / 100.0);
            // Never back, never too far, and no jump at either end.
            assert!(k > last && k <= 1.0 && k - last < 0.05, "{i}: {last} to {k}");
            last = k;
        }
        assert!(ease(0.01) < 0.01 && 1.0 - ease(0.95) < 0.002);
    }
    #[test]
    fn a_window_is_not_seen_twice_when_it_turns() {
        let (left, right, all) = ((0, 30, 960, 1000), (960, 30, 1920, 1000), (0, 30, 1920, 1000));
        let low = (960, 515, 1920, 1000);
        // Left, right and left again: the picture behind still shows it on the left.
        assert!(stays(left, right, left, (500, 30, 1460, 1000)));
        // On to where it hasn't been it can go at once.
        assert!(!stays(left, right, low, (500, 30, 1460, 1000)));
        // From a part to all of it and back: what moves covers where it was.
        assert!(!stays(left, all, left, (0, 30, 1500, 1000)));
        assert!(!stays(left, right, all, (0, 30, 1000, 1000)));
        assert!(within(low, right) && !within(right, low));
    }
    /// Beside the screen: nothing is stretched, and all around the window is what was there before.
    #[test]
    fn any_size_a_window_takes_will_do() {
        let (small, full) = ((1200, 700), (1910, 991));
        // To the pixel, a row and a column less, and with borders around it.
        for now in [full, (1896, 960), (1924, 1005)] {
            assert!(has_changed(now, small, full), "{now:?}");
        }
        assert!(has_changed(small, full, small) && !has_changed(small, small, full));
        let to = (5, 30, 1915, 1021);
        assert!(near_enough((5, 30, 1860, 1000), to) && !near_enough((300, 200, 2210, 1191), to));
    }
    /// Built like Windows Terminal: the window calls all of its top a title bar, a smaller one in it has the buttons.
    /// On a desktop of its own, where nobody sees it.
    #[test]
    #[ignore]
    fn buttons_in_a_window_of_their_own_are_found() {
        use windows::Win32::System::StationsAndDesktops::*;
        unsafe extern "system" fn outer(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
            match m {
                WM_NCHITTEST => LRESULT(HTCAPTION as isize),
                _ => unsafe { DefWindowProcW(w, m, a, b) },
            }
        }
        unsafe extern "system" fn inner(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
            match m {
                WM_NCHITTEST => LRESULT(HTMAXBUTTON as isize),
                _ => unsafe { DefWindowProcW(w, m, a, b) },
            }
        }
        std::thread::spawn(|| unsafe {
            let d = CreateDesktopW(w!("maclarp buttons"), None, None, Default::default(), 0x10000000, None).unwrap();
            SetThreadDesktop(d).unwrap();
            for (name, call) in [
                (w!("maclarp outer"), outer as unsafe extern "system" fn(_, _, _, _) -> _),
                (w!("maclarp inner"), inner),
            ] {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(call),
                    lpszClassName: name,
                    ..Default::default()
                });
            }
            let make = |name, style, at: Area, parent| {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    name,
                    w!(""),
                    style | WS_VISIBLE,
                    at.0,
                    at.1,
                    at.2,
                    at.3,
                    parent,
                    None,
                    None,
                    None,
                )
                .unwrap()
            };
            let o = make(w!("maclarp outer"), WS_POPUP, (100, 100, 600, 400), None);
            let i = make(w!("maclarp inner"), WS_CHILD, (460, 0, 140, 40), Some(o));
            let h = o.0 as isize;
            assert_eq!(hit_of(o, (630, 115)), Some(HTCAPTION));
            assert_eq!(button_inside(h, i, (630, 115)), Some(HTMAXBUTTON), "the one inside");
            assert_eq!(button_inside(h, o, (300, 115)), None, "the window itself");
            assert_eq!(button_inside(i.0 as isize, o, (630, 115)), None, "another window");
            println!("FOUND {:?}", WindowFromPoint(POINT { x: 630, y: 115 }) == i);
            println!("HIT {:?}", hit(h, (630, 115)));
            let _ = DestroyWindow(o);
        })
        .join()
        .unwrap();
    }
    fn picture(c: &Canvas, w: u32, h: u32, f: &dyn Fn(u32, u32) -> [u8; 4]) -> ID3D11ShaderResourceView {
        let px: Vec<u8> = (0..w * h).flat_map(|i| f(i % w, i / w)).collect();
        let t = c.dev.texture(w, h, false).unwrap();
        unsafe {
            c.dev.ctx.UpdateSubresource(&t, 0, None, px.as_ptr() as _, w * 4, 0);
        }
        c.keep(&(t, w, h)).unwrap()
    }
    /// What is on a canvas of 640 by 360.
    fn drawn(c: &Canvas) -> Vec<u8> {
        unsafe {
            let from: ID3D11Texture2D = c.swap.GetBuffer(0).unwrap();
            let t = c.dev.texture(640, 360, true).unwrap();
            c.dev.ctx.CopyResource(&t, &from);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.dev.ctx.Map(&t, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            (0..360)
                .flat_map(|y| {
                    std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), 640 * 4).to_vec()
                })
                .collect::<Vec<u8>>()
        }
    }
    #[test]
    #[ignore]
    fn the_old_window_does_not_shine_through() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let mut c = Canvas::new(window(), (640, 360)).unwrap();
        // The old window, black with white lines of text, on a grey monitor.
        let old = |x: u32, y: u32| (200..440).contains(&x) && (100..260).contains(&y);
        let all = picture(&c, 640, 360, &|x, y| match old(x, y) {
            true if y % 16 < 8 => [255, 255, 255, 255],
            true => [0, 0, 0, 255],
            false => [120, 120, 120, 255],
        });
        // The window itself is half see-through and has nothing in it.
        let win = picture(&c, 240, 160, &|_, _| [20, 20, 20, 128]);
        assert!(see_through(&c.gist(&win).unwrap()) && !see_through(&c.gist(&all).unwrap()));
        let r = [20.0, 20.0, 620.0, 340.0];
        let of = |r: [f32; 4], part, z| Shape {
            big: r,
            small: r,
            now: [r[1], r[3], z, 1.0],
            more: [0.0; 4],
            part,
        };
        let there = [600.0 / 640.0, 320.0 / 360.0, 20.0 / 640.0, 20.0 / 360.0];
        // The largest step from one dot to the next, across the old window's edges and its text.
        let step = |c: &mut Canvas, z: f32| {
            let front = of(r, fill_part((240.0, 160.0), r), 0.0);
            c.paint([(&all, of(r, there, 0.0)), (&all, of(r, there, z)), (&win, front)].into_iter())
                .unwrap();
            let px = drawn(c);
            let at = |x: usize, y: usize| px[(y * 640 + x) * 4] as i32;
            let down = (40..320).map(|y| (at(320, y) - at(320, y + 1)).abs()).max().unwrap();
            let side = (40..600).map(|x| (at(x, 180) - at(x + 1, 180)).abs()).max().unwrap();
            assert_eq!(px[(180 * 640 + 320) * 4 + 3], 255);
            down.max(side)
        };
        let (sharp, soft) = (step(&mut c, 0.0), step(&mut c, -1.0));
        assert!(sharp > 100 && soft <= 6, "{sharp} without, {soft} with it");
    }
    #[test]
    #[ignore]
    fn a_growing_window_is_not_stretched() {
        for place in [[100.0, 100.0, 500.0, 400.0], [40.0, 30.0, 900.0, 500.0]] {
            for size in [(400.0, 300.0), (1000.0, 500.0), (300.0, 900.0)] {
                let p = fill_part(size, place);
                // Every dot of it stays one dot on the screen.
                let (x, y) = (
                    (place[2] - place[0]) / (size.0 * p[0]),
                    (place[3] - place[1]) / (size.1 * p[1]),
                );
                assert!((x - 1.0).abs() < 0.001 && (y - 1.0).abs() < 0.001 && p[2..] == [0.0, 0.0]);
            }
        }
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let mut c = Canvas::new(window(), (640, 360)).unwrap();
        // The monitor says at every point which one it is; the window has a square in its corner.
        let all = picture(&c, 640, 360, &|x, y| [(x / 4) as u8, (y / 4) as u8, 200, 255]);
        let win = picture(&c, 320, 180, &|x, y| {
            if x < 60 && y < 60 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        let of = |r: [f32; 4], part| Shape {
            big: r,
            small: r,
            now: [r[1], r[3], 0.0, 1.0],
            more: [0.0; 4],
            part,
        };
        let (to, at) = ([20.0, 20.0, 620.0, 340.0], [120.0, 60.0, 600.0, 300.0]);
        let behind = of(to, [600.0 / 640.0, 320.0 / 360.0, 20.0 / 640.0, 20.0 / 360.0]);
        // Light for the rows above it.
        let above: Vec<Shape> = lights(to, 1.0)
            .into_iter()
            .map(|(r, light)| {
                let mut s = of(r, [(r[2] - r[0]) / 640.0, 1.0 / 360.0, r[0] / 640.0, r[1] / 360.0]);
                (s.more[2], s.more[3]) = (-light, 1.0);
                s
            })
            .collect();
        c.paint(
            [(&all, behind), (&win, of(at, fill_part((320.0, 180.0), at)))]
                .into_iter()
                .chain(above.iter().map(|s| (&all, *s))),
        )
        .unwrap();
        let px = drawn(&c);
        let at = |x: usize, y: usize| &px[(y * 640 + x) * 4..][..4];
        assert_eq!(at(5, 5), [0, 0, 0, 0], "nothing where the window won't be");
        // A shadow this dark takes away just what is added here: nothing is covered.
        for (row, dark) in ABOVE.iter().enumerate() {
            let p = at(300, 19 - row);
            assert!(p[3] == 0 && (p[2] as f32 - 200.0 * dark).abs() <= 1.0, "{row}: {p:?}");
        }
        // And where it fades next to a corner, there is just as much less.
        for (x, part) in [
            (8, 0.09),
            (13, 0.21),
            (19, 0.47),
            (20, 0.55),
            (25, 0.8),
            (30, 1.0),
            (619, 0.55),
            (626, 0.21),
        ] {
            let p = at(x, 19);
            assert!(
                p[3] == 0 && (p[2] as f32 - 200.0 * ABOVE[0] * part).abs() <= 1.0,
                "{x}: {p:?}"
            );
        }
        for (x, y) in [(40, 200), (610, 100), (300, 320), (60, 30)] {
            let p = at(x, y);
            assert!(
                p[0].abs_diff((x / 4) as u8) <= 1 && p[1].abs_diff((y / 4) as u8) <= 1 && p[3] == 255,
                "{x}, {y}: {p:?}"
            );
        }
        // As large as it was, and past its end there is what its edge looks like.
        let wide = (120..600)
            .filter(|x| at(*x, 80)[0] > 128 && at(*x, 80)[1] > 128)
            .count();
        let high = (60..300)
            .filter(|y| at(140, *y)[0] > 128 && at(140, *y)[1] > 128)
            .count();
        assert!(wide.abs_diff(60) <= 1 && high.abs_diff(60) <= 1, "{wide} x {high}");
        assert_eq!(at(590, 290), [0, 0, 0, 255], "its edge goes on");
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
