// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! What a notification does when it is clicked. Windows doesn't tell other programs, but keeps
//! it in its own list of notifications, which is only ever read here, one entry at a time.
use std::ffi::{CString, c_char, c_int, c_void};

type Db = *mut c_void;
#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "system" {
    fn sqlite3_open_v2(file: *const c_char, db: *mut Db, flags: c_int, vfs: *const c_char) -> c_int;
    fn sqlite3_close(db: Db) -> c_int;
    fn sqlite3_busy_timeout(db: Db, ms: c_int) -> c_int;
    fn sqlite3_prepare_v2(db: Db, sql: *const c_char, len: c_int, out: *mut Db, tail: *mut *const c_char) -> c_int;
    fn sqlite3_bind_int64(s: Db, at: c_int, v: i64) -> c_int;
    fn sqlite3_step(s: Db) -> c_int;
    fn sqlite3_column_blob(s: Db, at: c_int) -> *const u8;
    fn sqlite3_column_bytes(s: Db, at: c_int) -> c_int;
    fn sqlite3_finalize(s: Db) -> c_int;
}

fn payload(id: u32) -> Option<String> {
    let file = CString::new(format!(
        r"{}\Microsoft\Windows\Notifications\wpndatabase.db",
        std::env::var("LOCALAPPDATA").ok()?
    ))
    .ok()?;
    unsafe {
        let (mut db, mut s, mut out) = (std::ptr::null_mut(), std::ptr::null_mut(), None);
        // 1: only for reading.
        if sqlite3_open_v2(file.as_ptr(), &mut db, 1, std::ptr::null()) == 0 {
            sqlite3_busy_timeout(db, 100);
            if sqlite3_prepare_v2(
                db,
                c"SELECT Payload FROM Notification WHERE Id = ?1".as_ptr(),
                -1,
                &mut s,
                std::ptr::null_mut(),
            ) == 0
            {
                sqlite3_bind_int64(s, 1, id as i64);
                // 100: there is a row.
                if sqlite3_step(s) == 100 {
                    let (p, n) = (sqlite3_column_blob(s, 0), sqlite3_column_bytes(s, 0));
                    if !p.is_null() && n > 0 {
                        out = Some(String::from_utf8_lossy(std::slice::from_raw_parts(p, n as usize)).into_owned());
                    }
                }
            }
            sqlite3_finalize(s);
        }
        sqlite3_close(db);
        out
    }
}

/// The link in `<toast activationType="protocol" launch="…">`.
fn target(xml: &str) -> Option<String> {
    let i = xml.find("<toast")?;
    let tag = &xml[i..i + xml[i..].find('>')?];
    let get = |name: &str| {
        let i = tag.find(&format!(" {name}="))? + name.len() + 2;
        let q = tag[i..].chars().next().filter(|c| matches!(c, '"' | '\''))?;
        Some(&tag[i + 1..i + 1 + tag[i + 1..].find(q)?])
    };
    if get("activationType")? != "protocol" {
        return None;
    }
    let link = get("launch")?
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    let scheme = link.split_once(':')?.0.to_ascii_lowercase();
    // A link, never a program or a folder on the disk.
    let fine = scheme.len() > 1
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        && !matches!(scheme.as_str(), "file" | "shell");
    fine.then_some(link)
}

/// The link this notification opens. Has to be asked before the notification is cleared.
pub fn link(id: u32) -> Option<String> {
    if crate::win::AWAY != 0 {
        None
    } else {
        target(&payload(id)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_come_out_of_notifications() {
        let snip = r#"<toast activationType="protocol" launch="ms-screensketch:edit?filePath=C%3A%5Ca%20b.png&amp;source=Toast"><visual/></toast>"#;
        assert_eq!(
            target(snip).as_deref(),
            Some("ms-screensketch:edit?filePath=C%3A%5Ca%20b.png&source=Toast")
        );
        for no in [
            r#"<toast launch="ms-settings:about"/>"#,
            r#"<toast activationType="protocol" launch="C:\Windows\notepad.exe"/>"#,
            r#"<toast activationType="protocol" launch="file:///C:/a.exe"/>"#,
            r#"<toast><a activationType="protocol" launch="x-y:z"/></toast>"#,
            "",
        ] {
            assert_eq!(target(no), None, "{no}");
        }
    }
    /// Which of the notifications that are there now have a link; says nothing about them.
    #[test]
    #[ignore]
    fn links_now() {
        for a in std::env::var("IDS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|a| a.parse().ok())
        {
            println!(
                "LINK {a}: payload {} link {:?}",
                payload(a).is_some(),
                target(&payload(a).unwrap_or_default())
            );
        }
    }
}
