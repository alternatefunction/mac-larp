// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The menus a program has, from the table of handles that Windows shows every program in its own memory. It isn't
//! documented, so it is only used where our own menus are in it the way we expect.
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
use windows::Win32::UI::WindowsAndMessaging::{CreateMenu, DestroyMenu};
use windows::core::{s, w};

#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    _what: u64,
    owner: u32,
    _more: [u32; 3],
    kind: u8,
    _flags: u8,
    /// The upper half of the handle; the lower one is the place in the table.
    turn: u16,
    _rest: u32,
}
const MENU: u8 = 2;

/// Where the table is and how many entries can be read. Asked anew each time, as it grows.
fn table() -> Option<(*const Entry, usize)> {
    unsafe {
        let at = GetProcAddress(GetModuleHandleW(w!("user32.dll")).ok()?, s!("gSharedInfo"))? as *const u64;
        let (list, size) = (at.add(1).read() as *const Entry, at.add(2).cast::<u32>().read());
        if size as usize != size_of::<Entry>() || list.is_null() || !list.is_aligned() {
            return None;
        }
        let mut m = MEMORY_BASIC_INFORMATION::default();
        if VirtualQuery(Some(list.cast()), &mut m, size_of_val(&m)) == 0
            || m.State != MEM_COMMIT
            || m.Protect.0 & (PAGE_NOACCESS.0 | PAGE_GUARD.0) != 0
        {
            return None;
        }
        let room = m.BaseAddress as usize + m.RegionSize - list as usize;
        Some((list, (room / size_of::<Entry>()).min(0x10000)))
    }
}
/// Every menu of a program; none where the table isn't what we take it for.
fn read(pid: u32) -> Vec<isize> {
    let Some((list, n)) = table() else {
        return vec![];
    };
    (0..n)
        .filter_map(|i| {
            // Others change it while we read.
            let e = unsafe { list.add(i).read_volatile() };
            // Handles are 32 bits wide, and their sign goes on above that.
            (e.kind == MENU && e.owner == pid).then_some((((e.turn as u32) << 16) | i as u32) as i32 as isize)
        })
        .collect()
}
fn trusted() -> bool {
    static YES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *YES.get_or_init(|| unsafe {
        let mine: Vec<_> = (0..3).filter_map(|_| CreateMenu().ok()).collect();
        let there = read(std::process::id());
        let ok = mine.len() == 3 && mine.iter().all(|m| there.contains(&(m.0 as isize)));
        for m in mine {
            let _ = DestroyMenu(m);
        }
        if !ok {
            crate::config::log("menus that apps paint themselves can't be found on this Windows");
        }
        ok
    })
}
pub fn menus(pid: u32) -> Vec<isize> {
    if trusted() { read(pid) } else { vec![] }
}
