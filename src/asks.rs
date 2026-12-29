// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Asks programs that draw their own title bar what is at a place in it, the way screen readers do.
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::core::Interface;

pub struct Asks(IUIAutomation);
impl Asks {
    pub fn new() -> Option<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            // A program may take its time to answer.
            if let Ok(t) = ui.cast::<IUIAutomation2>() {
                let _ = t.SetConnectionTimeout(800);
                let _ = t.SetTransactionTimeout(800);
            }
            Some(Self(ui))
        }
    }
    /// Whether the button there maximizes the window.
    pub fn maximizes(&self, at: (i32, i32)) -> bool {
        unsafe {
            let Ok(e) = self.0.ElementFromPoint(POINT { x: at.0, y: at.1 }) else {
                return false;
            };
            e.CurrentControlType().unwrap_or_default() == UIA_ButtonControlTypeId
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
