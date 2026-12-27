// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The names of every file and folder on this PC's own drives, for the search.
//!
//! They are read once, slowly and only while nobody else needs the drives. From then on Windows
//! tells which folders change, and just those are read again when the search opens.
use crate::win;
use crate::worker::Event;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::sync::{LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::core::HSTRING;
use winit::event_loop::EventLoopProxy;

const FOLDER: u32 = 1;
const DEAD: u32 = 2;
const NONE: u32 = u32::MAX;
/// `off` is where its name starts, `up` the folder it is in. The rest of `info` is how far away
/// from the user's own things it is.
#[derive(Clone, Copy)]
struct Entry {
    off: u32,
    up: u32,
    info: u32,
}

/// About 50 bytes for each file: names in lower case, one after the other with zeros between
/// them, and one bit for each byte that is a capital letter.
#[derive(Default)]
pub struct Index {
    names: Vec<u8>,
    caps: Vec<u8>,
    entries: Vec<Entry>,
    folders: HashMap<u64, u32>,
    dead: usize,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub score: u32,
    pub path: PathBuf,
    pub folder: bool,
}

fn mix(mut h: u64, s: &str) -> u64 {
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    h
}
const SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// How far away the things in a folder are: 0 near, 1 programs and hidden, 2 Windows' and generated ones.
fn distance(name: &str, top: bool, hidden: bool) -> u32 {
    if top && matches!(name, "windows" | "programdata" | "recovery" | "windows.old")
        || matches!(name, "node_modules" | "__pycache__" | "venv" | "site-packages")
    {
        2
    } else if hidden || name.starts_with('.') || top && name.starts_with("program files") {
        1
    } else {
        0
    }
}

impl Index {
    fn end(&self, i: usize) -> usize {
        self.entries.get(i + 1).map_or(self.names.len(), |e| e.off as usize - 1)
    }
    fn low(&self, i: usize) -> &str {
        std::str::from_utf8(&self.names[self.entries[i].off as usize..self.end(i)]).unwrap_or_default()
    }
    fn name(&self, i: usize) -> String {
        let off = self.entries[i].off as usize;
        self.low(i)
            .char_indices()
            .map(|(k, c)| {
                let at = off + k;
                if self.caps[at / 8] >> (at % 8) & 1 == 1 {
                    c.to_uppercase().next().unwrap_or(c)
                } else {
                    c
                }
            })
            .collect()
    }
    fn add(&mut self, name: &str, up: u32, info: u32) -> u32 {
        self.names.push(0);
        let off = self.names.len();
        self.caps.resize((off + name.len()) / 8 + 1, 0);
        for c in name.chars() {
            let mut l = c.to_lowercase();
            // Only letters that can be turned back.
            let low = match (l.next(), l.next()) {
                (Some(l), None) if l != c && l.to_uppercase().eq([c]) => l,
                _ => c,
            };
            let at = self.names.len();
            if self.caps.len() <= at / 8 {
                self.caps.resize(at / 8 + 1, 0);
            }
            if low != c {
                self.caps[at / 8] |= 1 << (at % 8);
            }
            self.names.extend_from_slice(low.encode_utf8(&mut [0; 4]).as_bytes());
        }
        self.entries.push(Entry {
            off: off as u32,
            up,
            info,
        });
        self.entries.len() as u32 - 1
    }
    fn path(&self, i: u32) -> PathBuf {
        let (mut v, mut i) = (vec![], i);
        while i != NONE {
            v.push(self.name(i as usize));
            i = self.entries[i as usize].up;
        }
        v.reverse();
        // "C:" alone would be the current folder of that drive.
        if v.len() == 1 {
            v[0].push('\\');
        }
        v.join("\\").into()
    }
    fn key(&self, i: u32) -> u64 {
        let (mut v, mut i) = (vec![], i);
        while i != NONE {
            v.push(i as usize);
            i = self.entries[i as usize].up;
        }
        v.iter().rev().fold(SEED, |h, i| mix(mix(h, "\\"), self.low(*i)))
    }
    fn find(&self, path: &str) -> Option<u32> {
        let h = path
            .trim_end_matches('\\')
            .split('\\')
            .fold(SEED, |h, n| mix(mix(h, "\\"), n));
        self.folders
            .get(&h)
            .copied()
            .filter(|i| self.entries[*i as usize].info & DEAD == 0)
    }
    /// Adds what is in a folder; gives the folders among it that can be entered.
    fn fill(&mut self, up: u32, kids: Vec<Kid>) -> Vec<u32> {
        let (above, top, h) = (
            self.entries[up as usize].info >> 2,
            self.entries[up as usize].up == NONE,
            self.key(up),
        );
        kids.into_iter()
            .filter_map(|k| {
                let far = above.max(distance(&k.name.to_lowercase(), top, k.hidden));
                let i = self.add(&k.name, up, far << 2 | if k.folder { FOLDER } else { 0 });
                if k.folder {
                    let h = mix(mix(h, "\\"), self.low(i as usize));
                    self.folders.insert(h, i);
                }
                (k.folder && !k.link).then_some(i)
            })
            .collect()
    }
    /// Brings folders that changed up to date; gives the new folders in them.
    fn change(&mut self, mut now: HashMap<u32, HashMap<String, Kid>>) -> Vec<u32> {
        for i in 0..self.entries.len() {
            let e = self.entries[i];
            if e.info & DEAD != 0 {
                continue;
            }
            // A folder always comes before what is in it.
            let gone = e.up != NONE && self.entries[e.up as usize].info & DEAD != 0;
            let missing = !gone && now.get_mut(&e.up).is_some_and(|k| k.remove(self.low(i)).is_none());
            if gone || missing {
                self.entries[i].info |= DEAD;
                self.dead += 1;
            }
        }
        now.into_iter()
            .flat_map(|(up, kids)| {
                if self.entries[up as usize].info & DEAD != 0 {
                    vec![]
                } else {
                    self.fill(up, kids.into_values().collect())
                }
            })
            .collect()
    }
    /// The best `most` names that have every word of `q`, which is in lower case.
    pub fn search(&self, q: &str, most: usize) -> Vec<Found> {
        let q = q.trim();
        let Some(word) = q.split_whitespace().max_by_key(|w| w.len()) else {
            return vec![];
        };
        // Two letters are in nearly every name, so they only count at the start of one.
        let word = if q.chars().count() < 3 {
            format!("\0{q}")
        } else {
            word.to_string()
        };
        let finder = memchr::memmem::Finder::new(&word);
        let (mut at, mut i, mut out) = (0, 0, vec![]);
        while let Some(p) = finder.find(&self.names[at..]) {
            let p = (at + p + (word.as_bytes()[0] == 0) as usize) as u32;
            i += self.entries[i..].partition_point(|e| e.off <= p) - 1;
            at = self.end(i);
            let (e, n) = (self.entries[i], self.low(i));
            if e.info & DEAD == 0
                && e.up != NONE
                && let Some(r) = crate::search::rank_lower(n, q)
            {
                out.push((
                    r as u32 * 10 + if e.info & FOLDER != 0 { 6 } else { 7 } + (e.info >> 2) * 8,
                    n.len() as u32,
                    i as u32,
                ));
            }
            if at >= self.names.len() {
                break;
            }
        }
        if out.len() > most {
            out.select_nth_unstable(most);
            out.truncate(most);
        }
        out.sort_unstable();
        out.into_iter()
            .map(|(score, _, i)| Found {
                score,
                path: self.path(i),
                folder: self.entries[i as usize].info & FOLDER != 0,
            })
            .collect()
    }
    pub fn len(&self) -> usize {
        self.entries.len() - self.dead
    }
    fn trim(&mut self) {
        self.names.shrink_to_fit();
        self.caps.shrink_to_fit();
        self.entries.shrink_to_fit();
        self.folders.shrink_to_fit();
    }
}

struct Kid {
    name: String,
    folder: bool,
    link: bool,
    hidden: bool,
}
fn read(dir: &Path) -> Vec<Kid> {
    use std::os::windows::fs::MetadataExt;
    let Ok(all) = std::fs::read_dir(dir) else {
        return vec![];
    };
    all.flatten()
        .filter_map(|f| {
            let (name, m) = (f.file_name().into_string().ok()?, f.metadata().ok()?);
            // The bin and Windows' own bookkeeping.
            if name.starts_with('$') || name == "System Volume Information" || name.starts_with("~$") {
                return None;
            }
            let a = m.file_attributes();
            // Links are listed but not followed, or they could lead in circles. Folders that only exist online are none.
            Some(Kid {
                folder: a & 0x10 != 0,
                link: m.is_symlink(),
                hidden: a & 0x6 != 0,
                name,
            })
        })
        .collect()
}

// ------------------------------------------------------------------ keeping it

pub static INDEX: LazyLock<RwLock<Index>> = LazyLock::new(Default::default);
static ON: AtomicBool = AtomicBool::new(false);
/// Folders in lower case in which something came or went.
static CHANGED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// More has changed than could be followed.
static LOST: AtomicBool = AtomicBool::new(false);
static WAKE: OnceLock<Sender<()>> = OnceLock::new();

fn index() -> std::sync::RwLockReadGuard<'static, Index> {
    INDEX.read().unwrap_or_else(|e| e.into_inner())
}
fn change() -> std::sync::RwLockWriteGuard<'static, Index> {
    INDEX.write().unwrap_or_else(|e| e.into_inner())
}

fn drives() -> Vec<String> {
    let all = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| all >> i & 1 == 1)
        .map(|i| format!("{}:", (b'A' + i) as char))
        .filter(|d| unsafe { GetDriveTypeW(&HSTRING::from(format!("{d}\\"))) } == 3)
        .collect()
}

/// Goes through folders, the user's own first, and tells `news` now and then.
fn walk(first: Vec<u32>, news: &dyn Fn()) {
    let home = std::env::var("USERPROFILE").unwrap_or_default().to_lowercase();
    let (mut soon, mut later, mut told) = (VecDeque::from(first), VecDeque::new(), Instant::now());
    while let Some(i) = soon.pop_front().or_else(|| later.pop_front()) {
        if !ON.load(Relaxed) {
            return;
        }
        let dir = index().path(i);
        let kids = read(&dir);
        if kids.is_empty() {
            continue;
        }
        let mut x = change();
        for k in x.fill(i, kids) {
            let near = x.entries[k as usize].info >> 2 == 0 && {
                let p = x.path(k).to_string_lossy().to_lowercase();
                home.starts_with(&p) || p.starts_with(&home)
            };
            if near { soon.push_back(k) } else { later.push_back(k) }
        }
        drop(x);
        if told.elapsed() > Duration::from_secs(2) {
            told = Instant::now();
            news();
        }
    }
}

fn build(roots: &[String], news: &dyn Fn()) {
    let t = Instant::now();
    let first = {
        let mut x = change();
        *x = Index::default();
        roots
            .iter()
            .map(|r| {
                let i = x.add(r, NONE, FOLDER);
                let h = x.key(i);
                x.folders.insert(h, i);
                i
            })
            .collect()
    };
    // Only while nobody else wants the processor or the drives.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
    walk(first, news);
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
    }
    let mut x = change();
    x.trim();
    if win::AWAY == 0 {
        crate::config::log(&format!(
            "search knows {} files and folders after {} s",
            x.len(),
            t.elapsed().as_secs()
        ));
    }
}

fn catch_up(news: &dyn Fn()) {
    let Some(v) = CHANGED.lock().unwrap().replace(HashSet::new()) else {
        return;
    };
    let ids: Vec<(u32, PathBuf)> = {
        let x = index();
        v.iter().filter_map(|p| x.find(p)).map(|i| (i, x.path(i))).collect()
    };
    if ids.is_empty() {
        return;
    }
    let now = ids
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(i, p)| (i, read(&p).into_iter().map(|k| (lower(&k.name), k)).collect()))
        .collect();
    let new = change().change(now);
    walk(new, news);
}
/// The way names are kept.
fn lower(n: &str) -> String {
    n.chars()
        .map(|c| {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(l), None) if l.to_uppercase().eq([c]) => l,
                _ => c,
            }
        })
        .collect()
}

/// Notes which folders of a drive change. Windows collects while this sleeps.
fn listen(drive: String) {
    let root = HSTRING::from(format!("{drive}\\"));
    let Ok(h) = (unsafe {
        CreateFileW(
            &root,
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }) else {
        return;
    };
    let mut buf = vec![0u32; 64 * 1024];
    loop {
        let mut n = 0;
        if unsafe {
            ReadDirectoryChangesW(
                h,
                buf.as_mut_ptr() as _,
                (buf.len() * 4) as u32,
                true,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME,
                Some(&mut n),
                None,
                None,
            )
        }
        .is_err()
        {
            LOST.store(true, Relaxed);
            return;
        }
        if ON.load(Relaxed) {
            if n == 0 {
                LOST.store(true, Relaxed);
            }
            let mut c = CHANGED.lock().unwrap();
            let c = c.get_or_insert_default();
            let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n as usize) };
            let mut at = 0;
            while at + 12 <= bytes.len() {
                let word = |o: usize| u32::from_le_bytes(bytes[at + o..at + o + 4].try_into().unwrap());
                let (next, len) = (word(0) as usize, word(8) as usize);
                let name: Vec<u16> = bytes[at + 12..(at + 12 + len).min(bytes.len())]
                    .chunks_exact(2)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect();
                let full = format!("{drive}\\{}", String::from_utf16_lossy(&name));
                if let Some((dir, _)) = full.rsplit_once('\\') {
                    c.insert(lower(dir));
                }
                if next == 0 {
                    break;
                }
                at += next;
            }
            if c.len() > 20_000 {
                c.clear();
                LOST.store(true, Relaxed);
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Switches it on or off; does nothing when it already is.
pub fn set(proxy: &EventLoopProxy<Event>, on: bool) {
    if ON.swap(on, Relaxed) != on
        && let Some(w) = WAKE.get()
    {
        let _ = w.send(());
    }
    if !on || WAKE.get().is_some() {
        return;
    }
    let (tx, rx) = channel();
    let _ = WAKE.set(tx);
    // Test builds look at the user's own folders only.
    let roots = if win::AWAY != 0 {
        win::own_folders()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    } else {
        drives()
    };
    if win::AWAY == 0 {
        for d in roots.clone() {
            let _ = std::thread::Builder::new()
                .name("changes".into())
                .spawn(move || listen(d));
        }
    }
    let proxy = proxy.clone();
    let _ = std::thread::Builder::new().name("files".into()).spawn(move || {
        let news = || {
            let _ = proxy.send_event(Event::Files);
        };
        let mut built: Option<Instant> = None;
        loop {
            if !ON.load(Relaxed) {
                *change() = Index::default();
                built = None;
            } else {
                let worn = {
                    let x = index();
                    x.dead > 50_000 && x.dead * 3 > x.entries.len()
                };
                // What was lost is found again, but not over and over.
                let again =
                    built.is_none_or(|t| t.elapsed() > Duration::from_secs(600) && (worn || LOST.load(Relaxed)));
                if again || win::AWAY != 0 {
                    LOST.store(false, Relaxed);
                    *CHANGED.lock().unwrap() = Some(HashSet::new());
                    build(&roots, &news);
                    built = Some(Instant::now());
                } else {
                    catch_up(&news);
                }
                news();
            }
            if rx.recv().is_err() {
                return;
            }
            while rx.try_recv().is_ok() {}
        }
    });
}
/// The search opened: brings the names up to date.
pub fn wake() {
    if let Some(w) = WAKE.get() {
        let _ = w.send(());
    }
}
pub fn search(q: &str, most: usize) -> Vec<Found> {
    index().search(q, most)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn kid(name: &str, folder: bool) -> Kid {
        Kid {
            name: name.into(),
            folder,
            link: false,
            hidden: false,
        }
    }
    fn names(x: &Index, q: &str) -> Vec<String> {
        x.search(q, 20)
            .iter()
            .map(|f| f.path.to_string_lossy().into_owned())
            .collect()
    }
    #[test]
    fn names_come_back_as_they_were() {
        let mut x = Index::default();
        let c = x.add("C:", NONE, FOLDER);
        let h = x.key(c);
        x.folders.insert(h, c);
        let v = x.fill(
            c,
            vec![
                kid("Users", true),
                kid("Windows", true),
                kid("Straße İzmir ÉTÉ.TXT", false),
            ],
        );
        let v = x.fill(v[0], vec![kid("Report Final.docx", false), kid("Old Reports", true)]);
        x.fill(v[0], vec![kid("report.txt", false)]);
        assert_eq!(
            names(&x, "report"),
            [
                r"C:\Users\Old Reports\report.txt",
                r"C:\Users\Report Final.docx",
                r"C:\Users\Old Reports"
            ]
        );
        assert_eq!(names(&x, "final rep"), [r"C:\Users\Report Final.docx"]);
        assert_eq!(names(&x, "été"), [r"C:\Straße İzmir ÉTÉ.TXT"]);
        assert_eq!(names(&x, "re").len(), 2, "two letters count only at the start");
        assert!(names(&x, "nothing").is_empty() && names(&x, "").is_empty());
        assert_eq!(x.path(c), PathBuf::from("C:\\"));
        // A folder is renamed, a file goes, and one comes.
        let u = x.find(r"c:\users").unwrap();
        let now = [kid("Report Final.docx", false), kid("Archive", true)]
            .into_iter()
            .map(|k| (lower(&k.name), k))
            .collect();
        let new = x.change(HashMap::from([(u, now)]));
        assert_eq!(
            (new.len(), names(&x, "report")),
            (1, vec![r"C:\Users\Report Final.docx".to_string()])
        );
        assert!(x.find(r"c:\users\old reports").is_none() && x.find(r"c:\users\archive") == Some(new[0]));
    }
    #[test]
    fn follows_real_folders() {
        let d = std::env::temp_dir().join(format!("maclarp-index-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Deep/er")).unwrap();
        std::fs::write(d.join("Deep/er/Zebra One.txt"), "").unwrap();
        ON.store(true, Relaxed);
        let root = d.to_string_lossy().into_owned();
        build(std::slice::from_ref(&root), &|| {});
        assert_eq!(search("zebra", 9).len(), 1);
        std::fs::rename(d.join("Deep/er/Zebra One.txt"), d.join("Deep/Zebra Two.txt")).unwrap();
        std::fs::create_dir_all(d.join("New/Zebra")).unwrap();
        // The root of this test is one name, so its folders are looked up the way they were added.
        let (a, b, c) = {
            let x = index();
            let at = |n: &str| (0..x.entries.len()).find(|i| x.low(*i) == n).unwrap() as u32;
            (0, at("deep"), at("er"))
        };
        let now = [a, b, c]
            .into_iter()
            .map(|i| {
                (
                    i,
                    read(&index().path(i))
                        .into_iter()
                        .map(|k| (lower(&k.name), k))
                        .collect(),
                )
            })
            .collect();
        let new = change().change(now);
        walk(new, &|| {});
        let v: Vec<_> = search("zebra", 9)
            .into_iter()
            .map(|f| (f.path.strip_prefix(&d).unwrap().to_path_buf(), f.folder))
            .collect();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(
            v,
            [
                (PathBuf::from(r"New\Zebra"), true),
                (PathBuf::from(r"Deep\Zebra Two.txt"), false)
            ]
        );
    }
    /// The whole PC, read-only: `cargo test --release whole_pc -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn whole_pc() {
        ON.store(true, Relaxed);
        for d in drives() {
            std::thread::spawn(move || listen(d));
        }
        let (t, c) = (Instant::now(), win::cpu_time());
        build(&drives(), &|| {});
        let x = index();
        println!(
            "INDEX {} names in {:?}, {:?} of processor, {} MB",
            x.len(),
            t.elapsed(),
            win::cpu_time() - c,
            (x.names.capacity() + x.caps.capacity() + x.entries.capacity() * 12 + x.folders.capacity() * 17)
                / 1_000_000
        );
        for q in ["re", "report", "ing", "config json", "e.t", "zzzqqq"] {
            let t = Instant::now();
            let n = x.search(q, 60).len();
            println!("INDEX {q}: {n} in {:?}", t.elapsed());
        }
        drop(x);
        let c = win::cpu_time();
        std::thread::sleep(Duration::from_secs(10));
        println!(
            "INDEX changed folders in 10 s and before: {:?}, {:?} of processor",
            CHANGED.lock().unwrap().as_ref().map(|c| c.len()),
            win::cpu_time() - c
        );
        let d = std::env::temp_dir().join("maclarp-index-new");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("qqzzmaclarp.txt"), "").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let t = Instant::now();
        catch_up(&|| {});
        println!("INDEX caught up in {:?}: {:?}", t.elapsed(), search("qqzzmaclarp", 5));
        std::fs::remove_dir_all(&d).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        catch_up(&|| {});
        println!("INDEX after deleting: {:?}", search("qqzzmaclarp", 5).len());
    }
}
