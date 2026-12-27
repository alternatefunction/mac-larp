// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Menus of apps that draw their own (WPF, WinUI, Qt), read the way screen readers do. On a thread of its own, as an app may take its time to answer.
use crate::menu::{Act, Entry};
use crate::win;
use crate::worker::Event;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use windows::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, w};
use winit::event_loop::EventLoopProxy;

/// A menu's name and what is in it; None where the app only fills it once it is open.
/// The second is true when these only add to the ordinary menus.
pub type Seen = (Vec<(String, Option<Vec<Entry>>)>, bool);
/// What a menu turned out to be when it was open: one of Windows, by its number, or drawn by the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Got {
    Classic(isize),
    Own(Vec<Entry>),
    Nothing,
}
enum Ask {
    Look(isize, bool),
    Files(isize, String, bool),
    Grab(isize, usize),
    Press(isize, Vec<usize>),
    Pick(isize, String),
    Read(isize, Vec<String>),
}
static TO: OnceLock<Sender<Ask>> = OnceLock::new();

pub fn start(proxy: EventLoopProxy<Event>) {
    let (tx, rx) = channel();
    let _ = TO.set(tx);
    std::thread::spawn(move || {
        let Some(ui) = open() else { return };
        let mut sight = crate::sight::Sight::new();
        // Reading a program's files takes a second or two: once is enough.
        let mut files: std::collections::HashMap<String, Vec<(String, Option<Vec<Entry>>)>> = Default::default();
        while let Ok(a) = rx.recv() {
            match a {
                Ask::Look(h, unknown) => {
                    let mut v = (look(&ui, h), false);
                    // What tells nobody about its menus still shows them.
                    if let Some(s) = &mut sight {
                        if v.0.is_empty() {
                            v.0 = s.look(h);
                        } else {
                            s.forget(h);
                        }
                    }
                    if v.0.is_empty() && unknown {
                        v = (controls(&ui, h), true);
                    }
                    let _ = proxy.send_event(Event::Menus(h, v));
                }
                Ask::Files(h, exe, unknown) => {
                    let v = sight.as_mut().map(|s| s.look(h)).unwrap_or_default();
                    if !v.is_empty() || !unknown {
                        let _ = proxy.send_event(Event::Menus(h, (v, false)));
                        continue;
                    }
                    let v = files
                        .entry(exe)
                        .or_insert_with_key(|e| crate::shipped::menus(e))
                        .clone();
                    let _ = proxy.send_event(Event::Menus(h, (v, true)));
                }
                Ask::Grab(h, i) => {
                    let g = match sight.as_mut().filter(|s| s.knows(h)) {
                        Some(s) => s.read(h, i).map(Got::Own),
                        None => grab(&ui, h, i),
                    }
                    .unwrap_or(Got::Nothing);
                    let _ = proxy.send_event(Event::Grabbed(h, i, g));
                }
                Ask::Pick(h, name) => {
                    pick(&ui, h, &name);
                }
                Ask::Read(h, path) => {
                    if let Some(s) = &mut sight {
                        s.choose(h, &path);
                    }
                }
                Ask::Press(h, path) => {
                    press(&ui, h, &path);
                }
            }
        }
    });
}
fn ask(a: Ask) {
    if let Some(t) = TO.get() {
        let _ = t.send(a);
    }
}
/// Asks for the menus of a window. Browsers would turn on their slow mode for screen readers and have no menu to show; apps built on one bring a list of their shortcuts.
pub fn wanted(h: isize, unknown: bool) {
    let class = win::class(win::hwnd(h));
    if class.starts_with("Chrome_WidgetWin") {
        ask(Ask::Files(h, win::program_of(h), unknown));
    } else if !["Mozilla", "CabinetWClass", "Progman", "WorkerW"]
        .iter()
        .any(|c| class.starts_with(c))
    {
        ask(Ask::Look(h, unknown));
    }
}
/// Opens a menu for a moment to read it.
pub fn fetch(h: isize, i: usize) {
    ask(Ask::Grab(h, i));
}
pub fn choose_control(h: isize, name: String) {
    if win::AWAY != 0 {
        return println!("would pick {name}");
    }
    ask(Ask::Pick(h, name));
}
/// Chooses an entry of a menu that was read off the screen.
pub fn choose_read(h: isize, path: Vec<String>) {
    if win::AWAY != 0 {
        return println!("would choose {path:?}");
    }
    ask(Ask::Read(h, path));
}
/// Chooses an entry, or opens the app's own menu when the path leads only to that.
pub fn choose(h: isize, path: Vec<usize>) {
    if win::AWAY != 0 {
        return println!("would choose {path:?}");
    }
    ask(Ask::Press(h, path));
}

fn open() -> Option<IUIAutomation> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        if let Ok(t) = ui.cast::<IUIAutomation2>() {
            let _ = t.SetConnectionTimeout(800);
            let _ = t.SetTransactionTimeout(800);
        }
        Some(ui)
    }
}
/// Asks programs that draw their own title bar what is at a place in it.
pub struct Asks(IUIAutomation);
impl Asks {
    pub fn new() -> Option<Self> {
        open().map(Self)
    }
    /// Whether the button there maximizes the window.
    pub fn maximizes(&self, at: (i32, i32)) -> bool {
        unsafe {
            let Ok(e) = self.0.ElementFromPoint(POINT { x: at.0, y: at.1 }) else {
                return false;
            };
            kind(&e) == UIA_ButtonControlTypeId
                && [e.CurrentName(), e.CurrentAutomationId(), e.CurrentClassName()]
                    .into_iter()
                    .flatten()
                    .any(|n| says_maximize(&n.to_string()))
        }
    }
}
fn says_maximize(s: &str) -> bool {
    let s: String = s.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect();
    [
        "maximize",
        "maximise",
        "maximieren",
        "agrandir",
        "maximizar",
        "ingrandisci",
        "maximaliseren",
        "maksymalizuj",
        "maximera",
        "развернуть",
        "restoredown",
        "verkleinern",
        "niveauinférieur",
        "ripristina",
        "最大化",
    ]
    .iter()
    .any(|w| s.contains(w))
}
fn kind(e: &IUIAutomationElement) -> UIA_CONTROLTYPE_ID {
    unsafe { e.CurrentControlType() }.unwrap_or_default()
}
fn kids(w: &IUIAutomationTreeWalker, e: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
    let mut v = vec![];
    let mut next = unsafe { w.GetFirstChildElement(e) }.ok();
    while let Some(c) = next {
        next = if v.len() < 80 {
            unsafe { w.GetNextSiblingElement(&c) }.ok()
        } else {
            None
        };
        v.push(c);
    }
    v
}
/// The menu bar, close to the top of the window; looking through everything could take seconds.
fn bar(ui: &IUIAutomation, h: isize) -> Option<(IUIAutomationTreeWalker, Vec<IUIAutomationElement>)> {
    let (w, root) = unsafe { (ui.ControlViewWalker().ok()?, ui.ElementFromHandle(win::hwnd(h)).ok()?) };
    let (mut level, mut left) = (vec![root], 120);
    for _ in 0..5 {
        let mut below = vec![];
        for e in &level {
            for k in kids(&w, e) {
                left -= 1;
                if left == 0 {
                    return None;
                }
                let t = kind(&k);
                if t == UIA_MenuBarControlTypeId || t == UIA_MenuControlTypeId {
                    let v: Vec<_> = kids(&w, &k)
                        .into_iter()
                        .filter(|i| kind(i) == UIA_MenuItemControlTypeId)
                        .collect();
                    // The menu of the window's own icon is called "System".
                    if v.len() > 1
                        || v.first().is_some_and(|i| {
                            unsafe { i.CurrentAutomationId() }.is_ok_and(|a| !a.to_string().starts_with("Item "))
                                && name(i) != "System"
                        })
                    {
                        return Some((w, v));
                    }
                }
                below.push(k);
            }
        }
        level = below;
    }
    None
}
fn name(e: &IUIAutomationElement) -> String {
    crate::appmenu::split(&unsafe { e.CurrentName() }.map(|s| s.to_string()).unwrap_or_default()).0
}
/// The entries below a menu item; some put a menu in between.
fn below(w: &IUIAutomationTreeWalker, e: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
    let v = kids(w, e);
    let v = match v.iter().find(|k| kind(k) == UIA_MenuControlTypeId) {
        Some(m) => kids(w, m),
        None => v,
    };
    // Some give the entry's own label as a child.
    v.into_iter()
        .filter(|k| [UIA_MenuItemControlTypeId, UIA_SeparatorControlTypeId].contains(&kind(k)))
        .collect()
}
fn read(w: &IUIAutomationTreeWalker, h: isize, e: &IUIAutomationElement, path: &[usize]) -> Vec<Entry> {
    read_all(w, h, &below(w, e), path)
}
fn read_all(w: &IUIAutomationTreeWalker, h: isize, all: &[IUIAutomationElement], path: &[usize]) -> Vec<Entry> {
    let mut v = vec![];
    for (i, k) in all.iter().enumerate().take(60) {
        let t = kind(k);
        if t == UIA_SeparatorControlTypeId {
            v.push(Entry::Line);
            continue;
        }
        let label = name(k);
        if t != UIA_MenuItemControlTypeId || label.is_empty() {
            continue;
        }
        let path: Vec<usize> = path.iter().copied().chain([i]).collect();
        let items = if path.len() < 3 { read(w, h, k, &path) } else { vec![] };
        if !items.is_empty() {
            v.push(Entry::More { label, items });
            continue;
        }
        let (on, hint) = unsafe {
            (
                k.CurrentIsEnabled().is_ok_and(|b| b.as_bool()),
                k.CurrentAcceleratorKey().map(|s| s.to_string()).unwrap_or_default(),
            )
        };
        let check = unsafe {
            k.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                .and_then(|t| t.CurrentToggleState())
        }
        .is_ok_and(|s| s == ToggleState_On);
        v.push(Entry::Item {
            label,
            hint: hint.into(),
            act: on.then_some(Act::Choose(h, path)),
            check,
        });
    }
    crate::appmenu::tidy(v)
}
fn look(ui: &IUIAutomation, h: isize) -> Vec<(String, Option<Vec<Entry>>)> {
    let Some((w, tops)) = bar(ui, h) else {
        return vec![];
    };
    tops.iter()
        .enumerate()
        .map(|(i, t)| (name(t), Some(read(&w, h, t, &[i])).filter(|v| !v.is_empty())))
        .filter(|t| !t.0.is_empty())
        .collect()
}
type Expand = IUIAutomationExpandCollapsePattern;
fn expander(e: &IUIAutomationElement) -> Option<Expand> {
    unsafe { e.GetCurrentPatternAs::<Expand>(UIA_ExpandCollapsePatternId) }.ok()
}
fn wait(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}
/// Until it gives something, for at most so many steps of 20 ms.
fn until<T>(steps: usize, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    for _ in 0..steps {
        if let Some(t) = f() {
            return Some(t);
        }
        wait(20);
    }
    None
}
/// The windows a program shows besides one; some open every menu as one of its own.
fn others(h: isize) -> Vec<isize> {
    let (mut v, mut at, mut pid) = (vec![], None, 0);
    unsafe {
        GetWindowThreadProcessId(win::hwnd(h), Some(&mut pid));
        while let Ok(x) = FindWindowExW(None, at, None, None) {
            at = Some(x);
            let mut p = 0;
            GetWindowThreadProcessId(x, Some(&mut p));
            if p == pid && x != win::hwnd(h) && IsWindowVisible(x).as_bool() {
                v.push(x.0 as isize);
            }
        }
    }
    v
}
/// Opens a menu item and gives what is in it then.
fn opened(
    ui: &IUIAutomation,
    w: &IUIAutomationTreeWalker,
    h: isize,
    e: &IUIAutomationElement,
) -> Option<Vec<IUIAutomationElement>> {
    let now = below(w, e);
    if !now.is_empty() {
        return Some(now);
    }
    let had = others(h);
    unsafe { expander(e)?.Expand() }.ok()?;
    until(15, || shown(ui, w, h, e, &had))
}
/// What an opened item shows, in itself or in a new window.
fn shown(
    ui: &IUIAutomation,
    w: &IUIAutomationTreeWalker,
    h: isize,
    e: &IUIAutomationElement,
    had: &[isize],
) -> Option<Vec<IUIAutomationElement>> {
    let v = below(w, e);
    if !v.is_empty() {
        return Some(v);
    }
    others(h)
        .into_iter()
        .filter(|x| !had.contains(x))
        .find_map(|x| Some(below(w, &unsafe { ui.ElementFromHandle(win::hwnd(x)) }.ok()?)).filter(|v| !v.is_empty()))
}
/// The menu window of Windows' own kind that a program has open, and its menu.
fn popped(pid: u32) -> Option<isize> {
    let mut at = None;
    loop {
        unsafe {
            let h = FindWindowExW(None, at, w!("#32768"), None).ok()?;
            at = Some(h);
            let mut p = 0;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p != pid || !IsWindowVisible(h).as_bool() {
                continue;
            }
            let mut m = 0;
            SendMessageTimeoutW(
                h,
                MN_GETHMENU,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut m),
            );
            if m != 0 {
                return Some(m as isize);
            }
        }
    }
}
/// Clicks a point of a window and puts the pointer back. Not while something else is in front there.
fn tap(h: isize, r: RECT) -> Option<()> {
    let at = POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    unsafe {
        // The button that opened this may still be down.
        until(25, || (GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0).then_some(()))?;
        if GetForegroundWindow() != win::hwnd(h) || GetAncestor(WindowFromPoint(at), GA_ROOT) != win::hwnd(h) {
            return None;
        }
        let mut back = POINT::default();
        GetCursorPos(&mut back).ok()?;
        SetCursorPos(at.x, at.y).ok()?;
        for f in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
            SendInput(
                &[INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: f,
                            ..Default::default()
                        },
                    },
                }],
                size_of::<INPUT>() as i32,
            );
            wait(30);
        }
        SetCursorPos(back.x, back.y).ok()
    }
}
fn escape() {
    unsafe {
        for f in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
            keybd_event(VK_ESCAPE.0 as u8, 0, f, 0);
        }
    }
}
fn grab(ui: &IUIAutomation, h: isize, i: usize) -> Option<Got> {
    let (w, tops) = bar(ui, h)?;
    let e = tops.get(i)?;
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(win::hwnd(h), Some(&mut pid));
    }
    let had = others(h);
    if !expander(e).is_some_and(|p| unsafe { p.Expand() }.is_ok()) {
        tap(h, unsafe { e.CurrentBoundingRectangle() }.ok()?)?;
    }
    let got = until(25, || {
        popped(pid)
            .map(Got::Classic)
            .or_else(|| Some(Got::Own(read_open(ui, &w, h, &shown(ui, &w, h, e, &had)?, &[i]))))
    });
    // Entries that are only pictures can't be shown by us: the app's own menu stays open instead.
    if let Some(Got::Classic(m)) = got
        && crate::appmenu::popup(h, m, i).is_none()
    {
        return None;
    }
    if let Some(Got::Own(_)) = got {
        if let Some(p) = expander(e) {
            let _ = unsafe { p.Collapse() };
        }
        // Not all listen to that.
        for _ in 0..3 {
            if others(h).iter().all(|x| had.contains(x)) {
                break;
            }
            escape();
            wait(40);
        }
    } else if got.is_some() {
        until(20, || {
            {
                popped(pid)?;
                escape();
                wait(20);
                None::<()>
            }
            .or((popped(pid).is_none()).then_some(()))
        });
    }
    got
}
/// Like `read`, but opens what is only filled then.
fn read_open(
    ui: &IUIAutomation,
    w: &IUIAutomationTreeWalker,
    h: isize,
    all: &[IUIAutomationElement],
    path: &[usize],
) -> Vec<Entry> {
    let mut v = read_all(w, h, all, path);
    for x in v.iter_mut() {
        let Entry::Item {
            label,
            act: Some(Act::Choose(_, path)),
            ..
        } = x
        else {
            continue;
        };
        let Some(k) = path.last().and_then(|i| all.get(*i)) else {
            continue;
        };
        if !expander(k).is_some_and(|p| {
            unsafe { p.CurrentExpandCollapseState() }.is_ok_and(|s| s == ExpandCollapseState_Collapsed)
        }) {
            continue;
        }
        let Some(inner) = opened(ui, w, h, k) else {
            continue;
        };
        let items = read_all(w, h, &inner, path);
        if let Some(p) = expander(k) {
            let _ = unsafe { p.Collapse() };
        }
        if !items.is_empty() {
            *x = Entry::More {
                label: std::mem::take(label),
                items,
            };
        }
    }
    v
}
fn use_it(e: &IUIAutomationElement) -> Option<()> {
    unsafe {
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            && p.Invoke().is_ok()
        {
            return Some(());
        }
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
            return p.Toggle().ok();
        }
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            return p.Select().ok();
        }
        e.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
            .ok()?
            .DoDefaultAction()
            .ok()
    }
}
fn press(ui: &IUIAutomation, h: isize, path: &[usize]) -> Option<()> {
    let (w, tops) = bar(ui, h)?;
    let mut e = tops.get(*path.first()?)?.clone();
    let had = others(h);
    for (n, i) in path[1..].iter().enumerate() {
        let v = opened(ui, &w, h, &e).or_else(|| {
            if n > 0 {
                return None;
            }
            tap(h, unsafe { e.CurrentBoundingRectangle() }.ok()?)?;
            until(25, || shown(ui, &w, h, &e, &had))
        });
        e = v?.get(*i)?.clone();
    }
    if path.len() == 1
        && let Some(p) = expander(&e)
    {
        return unsafe { p.Expand() }.ok();
    }
    use_it(&e)
}

/// Pages and buttons of an app without any menu.
fn found(ui: &IUIAutomation, h: isize) -> Option<Vec<(bool, String, String, IUIAutomationElement)>> {
    unsafe {
        let root = ui.ElementFromHandle(win::hwnd(h)).ok()?;
        let is = |t: UIA_CONTROLTYPE_ID| {
            ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(t.0))
                .ok()
        };
        let c = ui
            .CreateOrCondition(&is(UIA_ButtonControlTypeId)?, &is(UIA_TabItemControlTypeId)?)
            .ok()?;
        let c = ui
            .CreateOrCondition(
                &c,
                &ui.CreateAndCondition(
                    &is(UIA_ListItemControlTypeId)?,
                    &ui.CreatePropertyCondition(
                        UIA_ClassNamePropertyId,
                        &VARIANT::from("Microsoft.UI.Xaml.Controls.NavigationViewItem"),
                    )
                    .ok()?,
                )
                .ok()?,
            )
            .ok()?;
        let all = root.FindAll(TreeScope_Descendants, &c).ok()?;
        let title = root.CurrentName().ok().map(|s| s.to_string()).filter(|s| !s.is_empty());
        let mut v: Vec<(bool, String, String, IUIAutomationElement)> = vec![];
        for i in 0..all.Length().ok()?.min(150) {
            let e = all.GetElement(i).ok()?;
            let n = name(&e);
            let own = [
                "Minimize",
                "Maximize",
                "Restore",
                "Restore Down",
                "Close",
                "System",
                "Open Navigation",
                "Close Navigation",
                "Back",
            ]
            .contains(&n.as_str())
                || title.as_deref().is_some_and(|t| {
                    n.ends_with(t)
                        && ["Minimize ", "Maximize ", "Restore ", "Close "]
                            .iter()
                            .any(|p| n.starts_with(p))
                });
            if own
                || !(2..=40).contains(&n.chars().count())
                || !n.chars().any(char::is_alphabetic)
                || v.iter().any(|x| x.1 == n)
                || e.CurrentIsOffscreen().is_ok_and(|b| b.as_bool())
                || !e.CurrentIsEnabled().is_ok_and(|b| b.as_bool())
            {
                continue;
            }
            v.push((
                kind(&e) != UIA_ButtonControlTypeId,
                n,
                e.CurrentAcceleratorKey().map(|s| s.to_string()).unwrap_or_default(),
                e,
            ));
        }
        Some(v)
    }
}
fn controls(ui: &IUIAutomation, h: isize) -> Vec<(String, Option<Vec<Entry>>)> {
    let all = found(ui, h).unwrap_or_default();
    [(true, "Go"), (false, "Actions")]
        .into_iter()
        .filter_map(|(page, name)| {
            let v: Vec<Entry> = all
                .iter()
                .filter(|x| x.0 == page)
                .take(30)
                .map(|x| Entry::Item {
                    label: x.1.clone(),
                    hint: x.2.clone().into(),
                    act: Some(Act::Pick(h, x.1.clone())),
                    check: false,
                })
                .collect();
            // Dozens of buttons are a keypad or a list, not commands.
            (v.len() > 1 && (page || v.len() <= 16)).then(|| (name.to_string(), Some(v)))
        })
        .collect()
}
fn pick(ui: &IUIAutomation, h: isize, name: &str) -> Option<()> {
    use_it(&found(ui, h)?.into_iter().find(|x| x.1 == name)?.3)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// HWND=…: prints the menus of a window, and presses PATH such as 0 or 0,2.
    #[test]
    fn a_maximize_button_says_so() {
        for s in [
            "Maximize",
            "PART_MaximizeButton",
            "Restore Down",
            "Maximieren",
            "最大化",
        ] {
            assert!(says_maximize(s), "{s}");
        }
        for s in ["", "Minimize", "Close", "Restore tabs", "Search", "Max"] {
            assert!(!says_maximize(s), "{s}");
        }
    }
    #[test]
    #[ignore]
    fn see() {
        let h: isize = std::env::var("HWND").unwrap().parse().unwrap();
        let ui = open().unwrap();
        let t = std::time::Instant::now();
        let v = look(&ui, h);
        println!("SEE {} menus in {} ms", v.len(), t.elapsed().as_millis());
        for (n, e) in &v {
            println!(
                "SEE {n}: {}",
                e.as_ref().map_or("fills when opened".into(), |e| e
                    .iter()
                    .map(|e| match e {
                        Entry::Line => "|".into(),
                        Entry::More { label, items } => format!("{label} >{}", items.len()),
                        Entry::Item {
                            label,
                            hint,
                            act,
                            check,
                        } => format!(
                            "{label}[{hint}]{}{}",
                            if act.is_some() { "" } else { " off" },
                            if *check { " checked" } else { "" }
                        ),
                    })
                    .collect::<Vec<_>>()
                    .join(", "))
            );
        }
        if let Ok(p) = std::env::var("PATH_TO") {
            let p: Vec<usize> = p.split(',').map(|x| x.parse().unwrap()).collect();
            println!("SEE pressed {:?}", press(&ui, h, &p));
            let v = look(&ui, h);
            println!(
                "SEE then {:?}",
                v.iter()
                    .map(|x| x.1.as_ref().map_or(0, |e| e.len()))
                    .collect::<Vec<_>>()
            );
            if p.len() == 1 {
                press(&ui, h, &p);
            }
        }
    }
    /// HWND=…: opens every menu for a moment and prints what was read; TOP=n only that one.
    #[test]
    #[ignore]
    fn grabbed() {
        let h: isize = std::env::var("HWND").unwrap().parse().unwrap();
        let only: Option<usize> = std::env::var("TOP").ok().and_then(|n| n.parse().ok());
        let ui = open().unwrap();
        win::activate(h);
        wait(700);
        for (i, (n, had)) in look(&ui, h).into_iter().enumerate() {
            if only.is_some_and(|o| o != i) {
                continue;
            }
            let t = std::time::Instant::now();
            let g = grab(&ui, h, i);
            let took = t.elapsed().as_millis();
            let (how, v) = match g {
                Some(Got::Classic(m)) => ("classic", crate::appmenu::popup(h, m, i).unwrap_or_default()),
                Some(Got::Own(v)) => ("own", v),
                _ => ("nothing", vec![]),
            };
            let say = |v: &[Entry]| {
                v.iter()
                    .map(|e| match e {
                        Entry::Line => "|".into(),
                        Entry::More { label, items } => format!("{label} >{}", items.len()),
                        Entry::Item { label, hint, act, .. } => {
                            format!("{label}[{hint}]{}", if act.is_some() { "" } else { " off" })
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            println!(
                "GRAB {n} {how} in {took} ms (known before: {}): {}",
                had.is_some(),
                say(&v)
            );
            if how == "nothing" {
                println!("GRAB   left open: {}", {
                    let mut p = 0;
                    unsafe {
                        GetWindowThreadProcessId(win::hwnd(h), Some(&mut p));
                    }
                    popped(p).is_some()
                });
                escape();
            }
            wait(150);
        }
    }
    /// HWND=…: what an app without a menu would get.
    #[test]
    #[ignore]
    fn made_up() {
        let h: isize = std::env::var("HWND").unwrap().parse().unwrap();
        let t = std::time::Instant::now();
        let v = controls(&open().unwrap(), h);
        println!(
            "MADE in {} ms: {}",
            t.elapsed().as_millis(),
            v.iter()
                .map(|(n, e)| format!(
                    "{n}: {}",
                    e.iter()
                        .flatten()
                        .map(|e| match e {
                            Entry::Item { label, .. } => label.as_str(),
                            _ => "",
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
                .collect::<Vec<_>>()
                .join(" / ")
        );
    }
}
