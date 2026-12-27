// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Menus for Word, Excel, PowerPoint and Access. Their ribbon has no menu to read, but they run their commands by name
//! and say which ones can be used right now.
use crate::menu::{Act, Entry};
use crate::win;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::GetActiveObject;
use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH};
use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_USER};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Word,
    Excel,
    PowerPoint,
    Access,
}
/// Label, the command's own name and its shortcut; an empty label is a line.
type Row = (&'static str, &'static str, &'static str);
const LINE: Row = ("", "", "");

pub fn names(k: Kind) -> &'static [&'static str] {
    match k {
        Kind::Word => &["File", "Edit", "View", "Insert", "Format", "Tools", "Table", "Window"],
        Kind::Excel => &["File", "Edit", "View", "Insert", "Format", "Tools", "Data", "Window"],
        Kind::PowerPoint => &[
            "File",
            "Edit",
            "View",
            "Insert",
            "Format",
            "Arrange",
            "Tools",
            "Slide Show",
            "Window",
        ],
        Kind::Access => &["File", "Edit", "Create", "Records", "Tools", "Window"],
    }
}
fn rows(k: Kind, name: &str) -> &'static [Row] {
    match (k, name) {
        (Kind::Access, "File") => &[
            ("New Database", "FileNewDatabase", "Ctrl+N"),
            ("Open", "FileOpenDatabase", "Ctrl+O"),
            LINE,
            ("Save", "FileSave", "Ctrl+S"),
            ("Save As", "FileSaveAs", "F12"),
            ("Print", "PrintDialogAccess", "Ctrl+P"),
            LINE,
            ("Close Database", "FileCloseDatabase", ""),
            LINE,
            ("Options", "ApplicationOptionsDialog", ""),
        ],
        (_, "File") => &[
            ("New", "FileNewDefault", "Ctrl+N"),
            ("Open", "FileOpen", "Ctrl+O"),
            ("Close", "FileClose", "Ctrl+W"),
            LINE,
            ("Save", "FileSave", "Ctrl+S"),
            ("Save As", "FileSaveAs", "F12"),
            LINE,
            ("Print", "PrintPreviewAndPrint", "Ctrl+P"),
            LINE,
            ("Options", "ApplicationOptionsDialog", ""),
        ],
        (Kind::Excel, "Edit") => &[
            ("Undo", "Undo", "Ctrl+Z"),
            ("Redo", "Redo", "Ctrl+Y"),
            LINE,
            ("Cut", "Cut", "Ctrl+X"),
            ("Copy", "Copy", "Ctrl+C"),
            ("Paste", "Paste", "Ctrl+V"),
            ("Paste Special", "PasteSpecialDialog", "Ctrl+Alt+V"),
            ("Clear Contents", "ClearContents", ""),
            LINE,
            ("Find", "FindDialogExcel", "Ctrl+F"),
            ("Replace", "ReplaceDialog", "Ctrl+H"),
            ("Go To", "GoTo", "Ctrl+G"),
            LINE,
            ("Delete Sheet", "SheetDelete", ""),
        ],
        (Kind::Access, "Edit") => &[
            ("Undo", "Undo", "Ctrl+Z"),
            ("Redo", "Redo", "Ctrl+Y"),
            LINE,
            ("Cut", "Cut", "Ctrl+X"),
            ("Copy", "Copy", "Ctrl+C"),
            ("Paste", "Paste", "Ctrl+V"),
            ("Select All", "SelectAllRecords", "Ctrl+A"),
            LINE,
            ("Find", "FindDialog", "Ctrl+F"),
            ("Replace", "ReplaceDialog", "Ctrl+H"),
        ],
        (Kind::PowerPoint, "Edit") => &[
            ("Undo", "Undo", "Ctrl+Z"),
            ("Redo", "Redo", "Ctrl+Y"),
            LINE,
            ("Cut", "Cut", "Ctrl+X"),
            ("Copy", "Copy", "Ctrl+C"),
            ("Paste", "Paste", "Ctrl+V"),
            ("Paste Special", "PasteSpecialDialog", "Ctrl+Alt+V"),
            ("Duplicate", "PasteDuplicate", "Ctrl+D"),
            ("Select All", "SelectAll", "Ctrl+A"),
            LINE,
            ("Find", "FindDialog", "Ctrl+F"),
            ("Replace", "ReplaceDialog", "Ctrl+H"),
            LINE,
            ("Delete Slide", "SlideDelete", ""),
        ],
        (_, "Edit") => &[
            ("Undo", "Undo", "Ctrl+Z"),
            ("Redo", "RedoOrRepeat", "Ctrl+Y"),
            LINE,
            ("Cut", "Cut", "Ctrl+X"),
            ("Copy", "Copy", "Ctrl+C"),
            ("Paste", "Paste", "Ctrl+V"),
            ("Paste Special", "PasteSpecialDialog", "Ctrl+Alt+V"),
            ("Select All", "SelectAll", "Ctrl+A"),
            LINE,
            ("Find", "FindDialog", ""),
            ("Replace", "ReplaceDialog", "Ctrl+H"),
        ],
        (Kind::Word, "View") => &[
            ("Print Layout", "ViewPrintLayoutView", ""),
            ("Web Layout", "ViewWebLayoutView", ""),
            ("Draft", "ViewDraftView", ""),
            LINE,
            ("Navigation Pane", "NavigationPaneShowHide", ""),
            ("Ruler", "ViewRulerWord", ""),
            ("Gridlines", "ViewGridlinesWord", ""),
            LINE,
            ("Zoom to 100%", "Zoom100", ""),
            ("Page Width", "ZoomPageWidth", ""),
            ("Zoom", "ZoomDialog", ""),
        ],
        (Kind::Excel, "View") => &[
            ("Normal", "ViewNormalViewExcel", ""),
            ("Page Layout", "ViewPageLayoutView", ""),
            ("Page Break Preview", "ViewPageBreakPreviewView", ""),
            LINE,
            ("Formula Bar", "ViewFormulaBar", ""),
            ("Freeze Panes", "FreezePanes", ""),
            ("Split", "WindowSplitToggle", ""),
            LINE,
            ("Zoom", "ZoomDialog", ""),
        ],
        (Kind::PowerPoint, "View") => &[
            ("Slide Sorter", "ViewSlideSorterView", ""),
            ("Notes Page", "ViewNotesPageView", ""),
            ("Slide Master", "ViewSlideMasterView", ""),
            ("Reading View", "ViewSlideShowReadingView", ""),
            LINE,
            ("Ruler", "ViewRulerPowerPoint", ""),
            ("Gridlines", "ViewGridlinesPowerPoint", ""),
            ("Guides", "GuidesShowHide", ""),
            LINE,
            ("Fit to Window", "ZoomFitToWindow", ""),
            ("Zoom", "ZoomDialog", ""),
        ],
        (Kind::Word, "Insert") => &[
            ("Page Break", "PageBreakInsertWord", "Ctrl+Enter"),
            ("Blank Page", "BlankPageInsert", ""),
            LINE,
            ("Picture", "PictureInsertFromFile", ""),
            ("Chart", "ChartInsert", ""),
            ("SmartArt", "SmartArtInsert", ""),
            LINE,
            ("Link", "HyperlinkInsert", "Ctrl+K"),
            ("Footnote", "FootnoteInsert", ""),
            ("Comment", "ReviewNewComment", ""),
            LINE,
            ("Date and Time", "DateAndTimeInsert", ""),
            ("Symbol", "SymbolsDialog", ""),
        ],
        (Kind::Excel, "Insert") => &[
            ("Cells", "CellsInsertDialog", ""),
            ("Rows", "SheetRowsInsert", ""),
            ("Columns", "SheetColumnsInsert", ""),
            ("Sheet", "SheetInsert", "Shift+F11"),
            LINE,
            ("Function", "FunctionWizard", "Shift+F3"),
            ("AutoSum", "AutoSum", ""),
            LINE,
            ("Table", "TableInsertExcel", "Ctrl+T"),
            ("PivotTable", "PivotTableInsert", ""),
            ("Chart", "ChartInsert", ""),
            ("Picture", "PictureInsertFromFile", ""),
            LINE,
            ("Link", "HyperlinkInsert", "Ctrl+K"),
            ("Comment", "ReviewNewComment", ""),
        ],
        (Kind::PowerPoint, "Insert") => &[
            ("New Slide", "SlideNew", "Ctrl+M"),
            ("Reuse Slides", "SlidesReuseSlides", ""),
            LINE,
            ("Text Box", "TextBoxInsert", ""),
            ("Picture", "PictureInsertFromFile", ""),
            ("Table", "TableInsertDialog", ""),
            ("Chart", "ChartInsert", ""),
            ("SmartArt", "SmartArtInsert", ""),
            LINE,
            ("Link", "HyperlinkInsert", "Ctrl+K"),
            ("Comment", "ReviewNewComment", ""),
            ("Header and Footer", "HeaderFooterInsert", ""),
        ],
        (Kind::Word, "Format") => &[
            ("Bold", "Bold", "Ctrl+B"),
            ("Italic", "Italic", "Ctrl+I"),
            ("Underline", "Underline", "Ctrl+U"),
            LINE,
            ("Font", "FontDialog", "Ctrl+D"),
            ("Paragraph", "ParagraphDialog", ""),
            ("Tabs", "TabsDialog", ""),
            ("Borders and Shading", "BordersShadingDialogWord", ""),
            LINE,
            ("Page Setup", "PageSetupDialog", ""),
        ],
        (Kind::Excel, "Format") => &[
            ("Bold", "Bold", "Ctrl+B"),
            ("Italic", "Italic", "Ctrl+I"),
            ("Underline", "Underline", "Ctrl+U"),
            LINE,
            ("Cells", "FormatCellsDialog", "Ctrl+1"),
            ("Merge and Center", "MergeCenter", ""),
            LINE,
            ("Row Height", "RowHeight", ""),
            ("Column Width", "ColumnWidth", ""),
            ("AutoFit Column Width", "ColumnWidthAutoFit", ""),
            LINE,
            ("Rename Sheet", "SheetRename", ""),
        ],
        (Kind::PowerPoint, "Format") => &[
            ("Bold", "Bold", "Ctrl+B"),
            ("Italic", "Italic", "Ctrl+I"),
            ("Underline", "Underline", "Ctrl+U"),
            LINE,
            ("Font", "FontDialog", ""),
            ("Paragraph", "ParagraphDialog", ""),
            ("Bullets and Numbering", "BulletsAndNumberingBulletsDialog", ""),
            LINE,
            ("Slide Background", "SlideBackgroundFormatDialog", ""),
        ],
        (Kind::PowerPoint, "Arrange") => &[
            ("Bring to Front", "ObjectBringToFront", ""),
            ("Send to Back", "ObjectSendToBack", ""),
            LINE,
            ("Group", "ObjectsGroup", "Ctrl+G"),
            ("Ungroup", "ObjectsUngroup", ""),
        ],
        (Kind::Word, "Tools") => &[
            ("Spelling and Grammar", "SpellingAndGrammar", "F7"),
            ("Word Count", "WordCount", ""),
            LINE,
            ("Track Changes", "ReviewTrackChanges", ""),
            LINE,
            ("Macros", "MacroPlay", "Alt+F8"),
        ],
        (Kind::Excel, "Tools") => &[
            ("Spelling", "Spelling", "F7"),
            LINE,
            ("Protect Sheet", "SheetProtect", ""),
            ("Goal Seek", "GoalSeek", ""),
            ("Scenarios", "ScenarioManager", ""),
            ("Name Manager", "NameManager", "Ctrl+F3"),
            LINE,
            ("Calculate Now", "CalculateNow", "F9"),
            ("Macros", "MacroPlay", "Alt+F8"),
        ],
        (Kind::PowerPoint, "Tools") => &[("Spelling", "Spelling", "F7"), LINE, ("Macros", "MacroPlay", "Alt+F8")],
        (Kind::Access, "Tools") => &[
            ("Relationships", "DatabaseRelationships", ""),
            ("Compact and Repair Database", "FileCompactAndRepairDatabase", ""),
            LINE,
            ("Spelling", "SpellingAccess", "F7"),
            ("Visual Basic", "VisualBasic", "Alt+F11"),
        ],
        (Kind::Word, "Table") => &[
            ("Insert Table", "TableInsertDialogWord", ""),
            ("Convert Text to Table", "ConvertTextToTable", ""),
            LINE,
            ("Select Table", "TableSelect", ""),
            ("Table Properties", "TablePropertiesDialog", ""),
        ],
        (Kind::Excel, "Data") => &[
            ("Sort Ascending", "SortAscendingExcel", ""),
            ("Sort Descending", "SortDescendingExcel", ""),
            ("Sort", "SortDialog", ""),
            ("Filter", "Filter", "Ctrl+Shift+L"),
            LINE,
            ("Subtotals", "OutlineSubtotals", ""),
            ("Data Validation", "DataValidation", ""),
            ("Remove Duplicates", "RemoveDuplicates", ""),
            LINE,
            ("Refresh All", "RefreshAll", ""),
        ],
        (Kind::PowerPoint, "Slide Show") => &[
            ("Play from Start", "SlideShowFromBeginning", "F5"),
            ("Play from Current Slide", "SlideShowFromCurrent", "Shift+F5"),
            LINE,
            ("Set Up Show", "SlideShowSetUpDialog", ""),
            ("Rehearse Timings", "SlideShowRehearseTimings", ""),
            ("Hide Slide", "SlideHide", ""),
            LINE,
            ("Animation Pane", "AnimationCustom", ""),
        ],
        (Kind::Access, "Create") => &[
            ("Table", "CreateTable", ""),
            ("Table Design", "CreateTableInDesignView", ""),
            LINE,
            ("Query Design", "CreateQueryInDesignView", ""),
            ("Form", "CreateForm", ""),
            ("Report", "CreateReport", ""),
        ],
        (Kind::Access, "Records") => &[
            ("Sort Ascending", "SortUp", ""),
            ("Sort Descending", "SortDown", ""),
            ("Toggle Filter", "FilterToggleFilter", ""),
            LINE,
            ("Delete Record", "RecordsDeleteRecord", ""),
        ],
        _ => &[],
    }
}

/// The key codes of "Ctrl+Shift+L".
fn codes(hint: &str) -> Vec<u16> {
    hint.split('+')
        .filter_map(|k| {
            Some(match k {
                "Ctrl" => 0x11,
                "Shift" => 0x10,
                "Alt" => 0x12,
                "Enter" => 0x0D,
                k if k.len() == 1 => k.as_bytes()[0] as u16,
                k => 0x6F + k.strip_prefix('F')?.parse::<u16>().ok()?,
            })
        })
        .collect()
}

/// Whether a command can be used and is switched on; None when the program doesn't know it.
type State = Option<(bool, bool)>;
struct Ask {
    kind: Kind,
    h: isize,
    ids: Vec<&'static str>,
    back: Sender<Option<Vec<State>>>,
}
fn asker() -> &'static Sender<Ask> {
    static TO: OnceLock<Sender<Ask>> = OnceLock::new();
    TO.get_or_init(|| {
        let (tx, rx) = channel::<Ask>();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            while let Ok(a) = rx.recv() {
                let _ = a
                    .back
                    .send(bars(a.kind, a.h).map(|b| a.ids.iter().map(|id| state(&b, id)).collect()));
            }
        });
        tx
    })
}
fn state(b: &IDispatch, id: &str) -> State {
    let yes = |f| {
        call(b, f, DISPATCH_METHOD, Some(id))
            .ok()
            .and_then(|v| bool::try_from(&v).ok())
    };
    Some((yes("GetEnabledMso")?, yes("GetPressedMso").unwrap_or(false)))
}

/// A program busy with something else doesn't hold up the menu: then all of it looks usable.
pub fn entries(h: isize, k: Kind, name: &str) -> Option<Vec<Entry>> {
    let rows = rows(k, name);
    if rows.is_empty() {
        return None;
    }
    let (back, got) = channel();
    let _ = asker().send(Ask {
        kind: k,
        h,
        ids: rows.iter().filter(|r| !r.1.is_empty()).map(|r| r.1).collect(),
        back,
    });
    let states = got.recv_timeout(Duration::from_millis(250)).ok().flatten();
    Some(build(h, k, rows, states))
}
fn build(h: isize, k: Kind, rows: &'static [Row], states: Option<Vec<State>>) -> Vec<Entry> {
    let mut at = states.map(|s| s.into_iter());
    crate::appmenu::tidy(
        rows.iter()
            .filter_map(|&(label, id, hint)| {
                if id.is_empty() {
                    return Some(Entry::Line);
                }
                let (on, check) = match &mut at {
                    Some(s) => s.next()??,
                    None => (true, false),
                };
                Some(Entry::Item {
                    label: label.into(),
                    hint: hint.into(),
                    act: on.then_some(Act::Office(h, k, id, hint)),
                    check,
                })
            })
            .collect(),
    )
}

/// Runs a command, or presses its shortcut if the program can't be reached. It may show a dialog and only return after that.
pub fn run(h: isize, k: Kind, id: &'static str, hint: &'static str) {
    if win::AWAY != 0 {
        return println!("would run {id}");
    }
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        match bars(k, h) {
            Some(b) => {
                if let Err(e) = call(&b, "ExecuteMso", DISPATCH_METHOD, Some(id)) {
                    crate::config::log(&format!("{k:?} didn't run {id}: {e}"));
                }
            }
            None => {
                let c = codes(hint);
                if !c.is_empty() {
                    win::send_keys(&c);
                }
            }
        }
    });
}

/// The command bars of the running program.
fn bars(k: Kind, h: isize) -> Option<IDispatch> {
    let id = match k {
        Kind::Word => "Word",
        Kind::Excel => "Excel",
        Kind::PowerPoint => "PowerPoint",
        Kind::Access => "Access",
    };
    let app = || unsafe {
        let c = CLSIDFromProgID(&HSTRING::from(format!("{id}.Application"))).ok()?;
        let mut u = None;
        GetActiveObject(&c, None, &mut u).ok()?;
        u?.cast::<IDispatch>().ok()
    };
    let a = app().or_else(|| {
        // Office only makes itself known once it has been in the background, or when asked like this.
        unsafe {
            let _ = SendMessageTimeoutW(
                win::hwnd(h),
                WM_USER + 18,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                100,
                None,
            );
        }
        app()
    })?;
    let v = call(&a, "CommandBars", DISPATCH_PROPERTYGET, None).ok()?;
    unsafe {
        let v = &v.Anonymous.Anonymous;
        (v.vt == VT_DISPATCH).then(|| (*v.Anonymous.pdispVal).clone()).flatten()
    }
}
fn call(d: &IDispatch, name: &str, how: DISPATCH_FLAGS, arg: Option<&str>) -> Result<VARIANT> {
    unsafe {
        let name = HSTRING::from(name);
        let (mut id, mut out) = (0, VARIANT::default());
        d.GetIDsOfNames(&GUID::zeroed(), &PCWSTR(name.as_ptr()), 1, 0x409, &mut id)?;
        let mut args: Vec<VARIANT> = arg.map(VARIANT::from).into_iter().collect();
        let p = DISPPARAMS {
            rgvarg: args.as_mut_ptr(),
            cArgs: args.len() as u32,
            ..Default::default()
        };
        d.Invoke(id, &GUID::zeroed(), 0x409, how, &p, Some(&mut out), None, None)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: [Kind; 4] = [Kind::Word, Kind::Excel, Kind::PowerPoint, Kind::Access];
    #[test]
    fn every_menu_has_entries_and_shortcuts_make_sense() {
        for k in ALL {
            for n in names(k) {
                if *n == "Window" {
                    continue;
                }
                assert!(!rows(k, n).is_empty(), "{k:?} {n}");
                for r in rows(k, n) {
                    assert_eq!(
                        codes(r.2).len(),
                        r.2.split('+').filter(|x| !x.is_empty()).count(),
                        "{r:?}"
                    );
                }
            }
        }
        assert_eq!(codes("Ctrl+Shift+L"), [0x11, 0x10, 0x4C]);
        assert_eq!(codes("F12"), [0x7B]);
    }
    #[test]
    fn unknown_commands_go_and_unusable_ones_turn_gray() {
        const R: &[Row] = &[("A", "a", ""), LINE, ("B", "b", ""), ("C", "c", "")];
        let v = build(
            1,
            Kind::Word,
            R,
            Some(vec![Some((false, false)), None, Some((true, true))]),
        );
        let e = |l: &str, id, check| Entry::Item {
            label: l.into(),
            hint: "".into(),
            act: id,
            check,
        };
        assert_eq!(
            v,
            [
                e("A", None, false),
                Entry::Line,
                e("C", Some(Act::Office(1, Kind::Word, "c", "")), true)
            ]
        );
        assert_eq!(build(1, Kind::Word, R, None).len(), 4);
    }
    /// Asks the open Office programs about every command, and runs none.
    #[test]
    #[ignore]
    fn known() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for k in ALL {
            let Some(b) = bars(k, 0) else {
                println!("KNOWN {k:?} not reachable");
                continue;
            };
            let t = std::time::Instant::now();
            for n in names(k) {
                for r in rows(k, n).iter().filter(|r| !r.1.is_empty()) {
                    if state(&b, r.1).is_none() {
                        println!("KNOWN {k:?} lacks {}", r.1);
                    }
                }
            }
            println!("KNOWN {k:?} checked in {} ms", t.elapsed().as_millis());
        }
    }
}
