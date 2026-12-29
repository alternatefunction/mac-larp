// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The three power profiles of Windows. Windows 11 has a mode for each, which counts while the power plan is Balanced
//! or made from it; many laptops have no other plan. Where another plan is in use, it stands for the profile of its
//! kind: Windows sorts every plan, also one of the PC's maker, into the same three.
//! https://learn.microsoft.com/windows/win32/api/powrprof/nf-powrprof-powersetuserconfiguredacpowermode
//! https://learn.microsoft.com/windows/win32/power/power-setting-guids
use crate::system::Output;
use std::sync::Mutex;
use windows::Win32::Foundation::{ERROR_NOT_FOUND, HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::*;
use windows::core::{GUID, PCSTR, Result, s, w};

const GUID_MAX_POWER_SAVINGS: GUID = GUID::from_u128(0xa1841308_3541_4fab_bc81_f71556f20b4a);
const GUID_TYPICAL_POWER_SAVINGS: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const GUID_MIN_POWER_SAVINGS: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);
const GUID_POWERSCHEME_PERSONALITY: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);
const NO_SUBGROUP_GUID: GUID = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
/// Every profile with its symbol, its mode and Windows' own plan of that kind. Windows' settings call the first and the
/// last mode Best Power Efficiency and Best Performance.
const ALL: [(&str, &str, GUID, GUID); 3] = [
    (
        "Power Saving",
        "\u{EC48}",
        GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a),
        GUID_MAX_POWER_SAVINGS,
    ),
    ("Balanced", "\u{EC49}", GUID::zeroed(), GUID_TYPICAL_POWER_SAVINGS),
    (
        "High Performance",
        "\u{EC4A}",
        GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238),
        GUID_MIN_POWER_SAVINGS,
    ),
];
const BALANCED: usize = 1;
/// The plans that were in use before a mode was chosen, to go back to with their profile.
static LEFT: Mutex<[Option<GUID>; 3]> = Mutex::new([None; 3]);

/// Whether this is a PC with a battery, such as a laptop.
pub fn has_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    // 128 says there is none, and 255 that Windows can't tell.
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.BatteryFlag & 128 == 0
}
/// Windows keeps one mode for the battery and one for the plug.
fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 0
}
type Any = unsafe extern "system" fn() -> isize;
/// The modes came with Windows 11; without them the app must still start.
fn part(name: PCSTR) -> Option<Any> {
    unsafe { GetProcAddress(LoadLibraryW(w!("powrprof.dll")).ok()?, name) }
}
fn mode() -> Option<GUID> {
    let get = part(if on_battery() {
        s!("PowerGetUserConfiguredDCPowerMode")
    } else {
        s!("PowerGetUserConfiguredACPowerMode")
    })?;
    let mut g = GUID::zeroed();
    let get = unsafe { std::mem::transmute::<Any, unsafe extern "system" fn(*mut GUID) -> u32>(get) };
    (unsafe { get(&mut g) } == 0).then_some(g)
}
fn set_mode(to: GUID) -> Result<()> {
    let set = part(if on_battery() {
        s!("PowerSetUserConfiguredDCPowerMode")
    } else {
        s!("PowerSetUserConfiguredACPowerMode")
    })
    .ok_or(ERROR_NOT_FOUND.to_hresult())?;
    let set = unsafe { std::mem::transmute::<Any, unsafe extern "system" fn(*const GUID) -> u32>(set) };
    WIN32_ERROR(unsafe { set(&to) }).ok()
}
fn plan() -> Option<GUID> {
    let mut p = std::ptr::null_mut();
    unsafe {
        PowerGetActiveScheme(None, &mut p).ok().ok()?;
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p as _)));
        Some(g)
    }
}
fn set_plan(to: GUID) -> Result<()> {
    unsafe { PowerSetActiveScheme(None, Some(&to)) }.ok()
}
fn plans() -> Vec<GUID> {
    let each = |i| {
        let (mut g, mut n) = (GUID::zeroed(), size_of::<GUID>() as u32);
        let to = Some(&mut g as *mut _ as *mut u8);
        let e = unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, i, to, &mut n) };
        e.is_ok().then_some(g)
    };
    (0..64).map_while(each).collect()
}
/// The profile a plan belongs to.
fn kind(plan: GUID) -> usize {
    if let Some(i) = ALL.iter().position(|a| a.3 == plan) {
        return i;
    }
    let (of, what, mut v) = (NO_SUBGROUP_GUID, GUID_POWERSCHEME_PERSONALITY, 2);
    let _ = unsafe { PowerReadACValueIndex(None, Some(&plan), Some(&of), Some(&what), &mut v) };
    match v {
        0 => 0,
        1 => 2,
        _ => BALANCED,
    }
}
/// Windows' own plan of a kind, or else another one.
fn plan_of(i: usize, plans: &[GUID]) -> Option<GUID> {
    let own = plans.iter().find(|&&p| p == ALL[i].3);
    own.or_else(|| plans.iter().find(|&&p| kind(p) == i)).copied()
}
/// The profile in use, by the kind of the plan and the mode.
fn now(kind: usize, mode: Option<GUID>) -> Option<usize> {
    match mode {
        Some(m) if kind == BALANCED => ALL.iter().position(|a| a.2 == m),
        _ => Some(kind),
    }
}
/// The profiles this PC has.
pub fn all() -> Vec<Output> {
    let (mode, plans) = (mode(), plans());
    let on = plan().and_then(|p| now(kind(p), mode));
    let there = |&i: &usize| mode.is_some() || plan_of(i, &plans).is_some();
    let each = |i: usize| Output {
        id: i.to_string(),
        name: ALL[i].0.into(),
        glyph: ALL[i].1,
        on: on == Some(i),
    };
    (0..ALL.len()).filter(there).map(each).collect()
}
/// What a click leads to.
pub fn next(all: &[Output]) -> Option<String> {
    let i = all.iter().position(|o| o.on).map_or(0, |i| (i + 1) % all.len());
    all.get(i).map(|o| o.id.clone())
}
pub fn set(to: &str) -> Result<()> {
    let Some(i) = to.parse().ok().filter(|&i: &usize| i < ALL.len()) else {
        return Ok(());
    };
    let (plans, was) = (plans(), plan());
    let of = was.map_or(BALANCED, kind);
    if mode().is_none() {
        return set_plan(plan_of(i, &plans).ok_or(ERROR_NOT_FOUND.to_hresult())?);
    }
    if of != BALANCED {
        if of == i {
            return Ok(());
        }
        LEFT.lock().unwrap()[of] = was;
    }
    let left = LEFT.lock().unwrap()[i];
    if let Some(p) = left.filter(|p| plans.contains(p)) {
        return set_plan(p);
    }
    if of != BALANCED {
        set_plan(plan_of(BALANCED, &plans).ok_or(ERROR_NOT_FOUND.to_hresult())?)?;
    }
    set_mode(ALL[i].2)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_click_goes_round_the_profiles() {
        let mut v: Vec<Output> = (0..3)
            .map(|i| Output {
                id: i.to_string(),
                name: ALL[i].0.into(),
                glyph: ALL[i].1,
                on: i == 0,
            })
            .collect();
        let mut seen = vec![];
        for _ in 0..3 {
            let to = next(&v).unwrap();
            v.iter_mut().for_each(|o| o.on = o.id == to);
            seen.push(v.iter().find(|o| o.on).unwrap().name.clone());
        }
        assert_eq!(seen, ["Balanced", "High Performance", "Power Saving"]);
        assert_eq!(next(&[]), None);
    }
    #[test]
    fn the_mode_counts_only_with_a_balanced_plan() {
        let fast = Some(ALL[2].2);
        assert_eq!(now(BALANCED, fast), Some(2));
        // Windows remembers a mode that does nothing while the plan is another one.
        assert_eq!((now(0, fast), now(2, Some(ALL[0].2))), (Some(0), Some(2)));
        // Without modes there are only the plans.
        assert_eq!((now(BALANCED, None), now(2, None)), (Some(BALANCED), Some(2)));
    }
    /// Sets what is in use already, so nothing changes.
    #[test]
    #[ignore]
    fn windows_takes_a_profile() {
        let (before, was, kept) = (all(), plan().unwrap(), mode().unwrap());
        for p in plans() {
            // Windows' own plans say themselves what the table says of them.
            let (of, what, mut v) = (NO_SUBGROUP_GUID, GUID_POWERSCHEME_PERSONALITY, 9);
            let e = unsafe { PowerReadACValueIndex(None, Some(&p), Some(&of), Some(&what), &mut v) };
            println!("POWER plan {p:?}: {} {e:?} {v}", ALL[kind(p)].0);
        }
        for o in &before {
            println!("POWER {} {}", o.name, o.on);
        }
        assert_eq!(before.iter().filter(|o| o.on).count(), 1);
        set_plan(was).unwrap();
        set_mode(kept).unwrap();
        assert!(all() == before && plan() == Some(was) && mode() == Some(kept));
        println!("POWER the same");
    }
}
