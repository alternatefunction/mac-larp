// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The brightness of every display, whatever kind it is: over its cable (DDC/CI) for monitors, over Windows' own way
//! for the built-in display of a laptop, and with a dark veil over the picture for all that offer neither.
use crate::win::{self, Display};
use std::cell::RefCell;
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, MONITOR_DEFAULTTONULL, MonitorFromRect};
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Variant::{VARIANT, VT_ARRAY};
use windows::Win32::System::Wmi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, PCWSTR, Result, w};

pub struct Screen {
    id: String,
    way: Way,
    pub now: f32,
}
enum Way {
    Cable(Cable),
    BuiltIn(BuiltIn),
    Veil,
}
/// Displays that could be set for real; they never get a veil, even if they don't answer for a moment.
static REAL: Mutex<Vec<String>> = Mutex::new(vec![]);
fn is_real(id: &str) -> bool {
    REAL.lock().unwrap().iter().any(|r| r == id)
}

impl Screen {
    /// The main display.
    pub fn main() -> Option<Self> {
        Self::open(win::displays(&[]).iter().find(|d| d.main)?)
    }
    pub fn open(d: &Display) -> Option<Self> {
        let real = Self::real(d).or_else(|| {
            // Some monitors miss the first question after waking up.
            if win::AWAY != 0 || is_real(&d.id) || under_veil(&d.id) < 100 {
                return None;
            }
            std::thread::sleep(Duration::from_millis(150));
            Self::real(d)
        });
        if let Some(s) = real {
            if !is_real(&d.id) {
                REAL.lock().unwrap().push(d.id.clone());
            }
            veil(&d.id, 1.0);
            return Some(s);
        }
        (win::AWAY == 0 && !is_real(&d.id)).then(|| Self {
            id: d.id.clone(),
            way: Way::Veil,
            now: under_veil(&d.id) as f32 / 100.0,
        })
    }
    fn real(d: &Display) -> Option<Self> {
        let id = d.id.clone();
        if let Ok(b) = BuiltIn::open(&id) {
            return Some(Self {
                id,
                now: b.now,
                way: Way::BuiltIn(b),
            });
        }
        let (c, now) = Cable::open(d.rect)?;
        Some(Self {
            id,
            way: Way::Cable(c),
            now,
        })
    }
    pub fn set(&self, to: f32) {
        crate::level::ours();
        let to = to.clamp(0.0, 1.0);
        match &self.way {
            Way::Cable(c) => c.set(to),
            Way::BuiltIn(b) => {
                if let Err(e) = b.set(to) {
                    crate::config::log(&format!("the built-in display stays as bright as it is: {e}"));
                }
            }
            Way::Veil => veil(&self.id, to),
        }
    }
}

/// Monitors on a cable.
struct Cable {
    all: Vec<PHYSICAL_MONITOR>,
    range: Vec<(HANDLE, u32, u32)>,
}
impl Cable {
    fn open((left, top, right, bottom): (i32, i32, i32, i32)) -> Option<(Self, f32)> {
        unsafe {
            let r = RECT {
                left,
                top,
                right,
                bottom,
            };
            let m = MonitorFromRect(&r, MONITOR_DEFAULTTONULL);
            let mut n = 0;
            GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
            let mut all = vec![PHYSICAL_MONITOR::default(); n as usize];
            GetPhysicalMonitorsFromHMONITOR(m, &mut all).ok()?;
            let (mut out, mut bright) = (Self { all, range: vec![] }, None);
            for p in &out.all {
                let h = { p.hPhysicalMonitor };
                let (mut lo, mut now, mut hi) = (0, 0, 0);
                if GetMonitorBrightness(h, &mut lo, &mut now, &mut hi) == 0 || hi <= lo {
                    continue;
                }
                bright.get_or_insert(now.saturating_sub(lo) as f32 / (hi - lo) as f32);
                out.range.push((h, lo, hi));
            }
            bright.map(|b| (out, b))
        }
    }
    fn set(&self, to: f32) {
        for &(h, lo, hi) in &self.range {
            unsafe {
                SetMonitorBrightness(h, lo + ((hi - lo) as f32 * to).round() as u32);
            }
        }
    }
}
impl Drop for Cable {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyPhysicalMonitors(&self.all);
        }
    }
}

/// The display of a laptop or an all-in-one, which Windows itself can set.
struct BuiltIn {
    wmi: IWbemServices,
    name: String,
    now: f32,
    /// What it can be set to, in percent; most can do all of 0 to 100.
    levels: Vec<u8>,
}
/// Whether what WMI calls a display is the one with this device path.
fn is_same(instance: &str, path: &str) -> bool {
    let name = instance.to_lowercase();
    let name = name.rsplit_once('_').map_or(name.as_str(), |n| n.0);
    !name.is_empty() && path.to_lowercase().replace('#', "\\").contains(name)
}
fn nearest(levels: &[u8], to: f32) -> u8 {
    let to = (to * 100.0).round() as u8;
    levels.iter().copied().min_by_key(|l| l.abs_diff(to)).unwrap_or(to)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn get(o: &IWbemClassObject, name: &str) -> Result<VARIANT> {
    let mut v = VARIANT::default();
    unsafe { o.Get(PCWSTR(wide(name).as_ptr()), 0, &mut v, None, None)? };
    Ok(v)
}
fn bytes(v: &VARIANT) -> Vec<u8> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        let array = inner.Anonymous.parray;
        if inner.vt.0 & VT_ARRAY.0 == 0 || array.is_null() || (*array).cbElements != 1 {
            return vec![];
        }
        let (Ok(last), mut p) = (SafeArrayGetUBound(array, 1), std::ptr::null_mut()) else {
            return vec![];
        };
        if last < 0 || SafeArrayAccessData(array, &mut p).is_err() {
            return vec![];
        }
        let out = std::slice::from_raw_parts(p as *const u8, last as usize + 1).to_vec();
        let _ = SafeArrayUnaccessData(array);
        out
    }
}
impl BuiltIn {
    fn open(id: &str) -> Result<Self> {
        unsafe {
            let to: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let none = BSTR::new();
            let wmi = to.ConnectServer(
                &BSTR::from("ROOT\\WMI"),
                &none,
                &none,
                &none,
                WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
                &none,
                None,
            )?;
            // 10 and 0 are Windows' own sign-in and no further rights.
            CoSetProxyBlanket(
                &wmi,
                10,
                0,
                None,
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )?;
            let all = wmi.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT * FROM WmiMonitorBrightness WHERE Active = TRUE"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )?;
            loop {
                let (mut one, mut n) = ([None], 0);
                all.Next(3000, &mut one, &mut n).ok()?;
                let Some(o) = one[0].take().filter(|_| n == 1) else {
                    return Err(ERROR_NOT_FOUND.into());
                };
                let name = get(&o, "InstanceName")?.to_string();
                if !is_same(&name, id) {
                    continue;
                }
                let now = get(&o, "CurrentBrightness")?
                    .to_string()
                    .parse::<f32>()
                    .unwrap_or(100.0);
                return Ok(Self {
                    wmi,
                    name,
                    now: (now / 100.0).clamp(0.0, 1.0),
                    levels: get(&o, "Level").map(|v| bytes(&v)).unwrap_or_default(),
                });
            }
        }
    }
    fn set(&self, to: f32) -> Result<()> {
        let (class, method) = (BSTR::from("WmiMonitorBrightnessMethods"), "WmiSetBrightness");
        unsafe {
            let (mut kind, mut asks) = (None, None);
            self.wmi
                .GetObject(&class, WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut kind), None)?;
            let kind = kind.ok_or(ERROR_NOT_FOUND)?;
            kind.GetMethod(PCWSTR(wide(method).as_ptr()), 0, &mut asks, std::ptr::null_mut())?;
            let with = asks.ok_or(ERROR_NOT_FOUND)?.SpawnInstance(0)?;
            // At once: the display fades by itself where it can.
            with.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
            with.Put(w!("Brightness"), 0, &VARIANT::from(nearest(&self.levels, to)), 0)?;
            let which = format!("{class}.InstanceName=\"{}\"", self.name.replace('\\', "\\\\"));
            self.wmi.ExecMethod(
                &BSTR::from(which),
                &BSTR::from(method),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &with,
                None,
                None,
            )
        }
    }
}

/// A dark window over a display that can't be set, and how bright the picture under it still is, in percent.
/// It is gone whenever mac larp is.
struct Veil {
    id: String,
    percent: u32,
    window: isize,
}
static VEILS: Mutex<Vec<Veil>> = Mutex::new(vec![]);
fn under_veil(id: &str) -> u32 {
    let all = VEILS.lock().unwrap();
    all.iter().find(|v| v.id == id).map_or(100, |v| v.percent)
}
/// How dark the veil is; even at 0 % one can still see something.
fn darkness(bright: f32) -> u8 {
    ((1.0 - bright.clamp(0.0, 1.0)) * 0.85 * 255.0).round() as u8
}
fn veil(id: &str, to: f32) {
    if win::AWAY != 0 {
        return;
    }
    let to = (to * 100.0).round() as u32;
    let mut all = VEILS.lock().unwrap();
    let Some(v) = all.iter_mut().find(|v| v.id == id) else {
        if to < 100 {
            all.push(Veil {
                id: id.into(),
                percent: to,
                window: 0,
            });
            let id = id.to_string();
            let _ = std::thread::Builder::new().name("veil".into()).spawn(|| hang(id));
        }
        return;
    };
    if v.percent != to && v.window != 0 {
        let _ = unsafe { PostMessageW(Some(win::hwnd(v.window)), WM_APP, WPARAM(0), LPARAM(0)) };
    }
    v.percent = to;
}
thread_local! {
    /// The display the veil of this thread belongs to, and all there are.
    static OVER: RefCell<(String, Vec<Display>)> = const { RefCell::new((String::new(), vec![])) };
}
/// Its window lets everything through, and isn't in pictures of the screen.
fn hang(id: String) {
    unsafe extern "system" fn on(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            if [WM_APP, WM_TIMER, WM_DISPLAYCHANGE].contains(&m) {
                let (id, old) = OVER.with_borrow(|o| o.clone());
                let v = under_veil(&id) as f32 / 100.0;
                let all = win::displays(if m == WM_DISPLAYCHANGE { &[] } else { &old });
                // A display that was unplugged takes its veil along.
                let at = all.iter().find(|d| d.id == id).map(|d| d.rect);
                OVER.with_borrow_mut(|o| o.1 = all);
                if let Some(r) = at.filter(|_| v < 1.0) {
                    let _ = SetLayeredWindowAttributes(h, COLORREF(0), darkness(v), LWA_ALPHA);
                    let how = SWP_NOACTIVATE | SWP_SHOWWINDOW;
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), r.0, r.1, r.2 - r.0, r.3 - r.1, how);
                } else {
                    let _ = ShowWindow(h, SW_HIDE);
                }
                return LRESULT(0);
            }
            DefWindowProcW(h, m, w, l)
        }
    }
    OVER.with_borrow_mut(|o| o.0 = id.clone());
    unsafe {
        let me: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        // Only the first one gets to do this, which is enough.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on),
            hInstance: me,
            lpszClassName: w!("maclarpVeil"),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        });
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let title = w!("mac larp Brightness");
        let Ok(h) = CreateWindowExW(
            ex,
            w!("maclarpVeil"),
            title,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(me),
            None,
        ) else {
            // The next change tries again.
            return VEILS.lock().unwrap().retain(|v| v.id != id);
        };
        let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
        if let Some(v) = VEILS.lock().unwrap().iter_mut().find(|v| v.id == id) {
            v.window = h.0 as isize;
        }
        // Other windows that stay on top come up after it.
        SetTimer(Some(h), 1, 1000, None);
        let _ = PostMessageW(Some(h), WM_APP, WPARAM(0), LPARAM(0));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_built_in_display_is_told_from_others() {
        let path = "\\\\?\\DISPLAY#BOE0A1C#4&1a2b3c4d&0&UID265988#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert!(is_same("DISPLAY\\BOE0A1C\\4&1a2b3c4d&0&UID265988_0", path));
        assert!(!is_same("DISPLAY\\LGD0567\\4&1a2b3c4d&0&UID265988_0", path));
        assert!(!is_same("", path) && !is_same("DISPLAY\\BOE0A1C\\4&1a2b3c4d&0&UID265988_0", ""));
    }
    #[test]
    fn it_takes_the_nearest_step_the_display_has() {
        assert_eq!((nearest(&[], 0.43), nearest(&[], 1.0)), (43, 100));
        assert_eq!((nearest(&[0, 25, 50, 100], 0.43), nearest(&[10, 20], 0.0)), (50, 10));
    }
    #[test]
    fn the_veil_never_hides_everything() {
        assert_eq!(darkness(1.0), 0);
        assert!(darkness(0.5) > 90 && darkness(0.0) < 220);
    }
}
