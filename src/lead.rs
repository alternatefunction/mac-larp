// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The keyboard on the dock (Win + T), on the tray icons (Win + B) and in the menu of the logo (Win + X).
use crate::menu::{Anchor, Owner};
use crate::{Main, Ui, keys, win};
use winit::event_loop::ActiveEventLoop;

/// What the arrow keys go through, instead of the pointer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lead {
    /// The icons of the dock, and the one it is on.
    Dock(usize),
    /// The same for the tray icons.
    Tray(usize),
    /// The menu that is open.
    Menu,
}
impl Main {
    /// From now on the arrow keys go there; the same shortcut again ends it.
    pub fn take_lead(&mut self, to: Lead) {
        let same = |a: Lead| std::mem::discriminant(&a) == std::mem::discriminant(&to);
        if self.lead.is_some_and(|l| same(l.0)) {
            return self.end_lead();
        }
        self.end_lead();
        self.close_all();
        self.at = None;
        let Some(u) = &mut self.ui else { return };
        u.search.close();
        let sh = &self.shared;
        let away = match to {
            Lead::Dock(_) => u.dock.unseen(sh),
            _ => u.bar.unseen(sh),
        };
        let out = away && !sh.pinned;
        if out {
            self.summon();
        }
        let Some(u) = &mut self.ui else { return };
        if to == Lead::Menu {
            let Some((x, y)) = u.bar.logo_place() else { return };
            let m = u.bar.menu(0, &self.shared);
            u.popup
                .open(&u.gpu, &self.shared, Owner::Bar(0), Anchor::Below(x, y), m);
            u.popup.step(1);
        }
        self.lead = Some((to, out));
    }
    pub fn end_lead(&mut self) {
        let Some((_, out)) = self.lead.take() else { return };
        if let Some(u) = &mut self.ui {
            u.dock.led = false;
            u.popup.close();
        }
        if out && self.shared.pinned {
            self.summon();
        }
    }
    /// A key while the keyboard is on the dock, the tray icons or a menu.
    pub fn led(&mut self, el: &ActiveEventLoop, key: keys::Switch) {
        use keys::Switch::*;
        let (Some((lead, out)), Some(u)) = (self.lead, &mut self.ui) else {
            return;
        };
        let turn = |i: usize, by: isize, n: usize| (i.min(n - 1) as isize + by).rem_euclid(n as isize) as usize;
        match (lead, key) {
            (_, Cancel) => self.end_lead(),
            (Lead::Dock(i), Step(by)) if u.dock.count() > 0 => {
                self.lead = Some((Lead::Dock(turn(i, by, u.dock.count())), out))
            }
            (Lead::Tray(i), Step(by)) if u.bar.tray_count() > 0 => {
                self.lead = Some((Lead::Tray(turn(i, by, u.bar.tray_count())), out))
            }
            (Lead::Dock(i), Go) => {
                let item = u.dock.nth(i);
                self.end_lead();
                if let Some((item, _)) = item {
                    self.open_item(item);
                }
            }
            (Lead::Dock(i), Row(-1)) => {
                let Some((item, at)) = u.dock.nth(i) else { return };
                let (x, y) = u.dock.above(at);
                let m = self.dock_menu(&item);
                if let Some(u) = &mut self.ui {
                    u.popup.open(&u.gpu, &self.shared, Owner::Dock, Anchor::Above(x, y), m);
                    u.popup.step(1);
                }
                self.lead = Some((Lead::Menu, out));
            }
            (Lead::Tray(i), Go | Row(1)) => {
                let Some((at, dots)) = u.bar.nth(i) else { return };
                if dots {
                    return u.bar.dots();
                }
                let icon = u.bar.tray(at).and_then(|i| self.shared.tray.get(i));
                if let Some(icon) = icon {
                    // Its menu goes by where the pointer is told to be.
                    u.bar.click(icon, key != Go, at);
                }
                // What it opens has the keyboard now, so the bar stays as it is.
                self.lead = None;
            }
            (Lead::Menu, key) => {
                let deep = u.sides.iter().rposition(|s| s.owner.is_some());
                let menu = match deep {
                    Some(i) => &mut u.sides[i],
                    None => &mut u.popup,
                };
                match key {
                    Row(by) => menu.step(by),
                    Step(-1) => match deep {
                        Some(0) => u.popup.back(),
                        Some(i) => u.sides[i - 1].back(),
                        None => {}
                    },
                    Step(_) if !menu.leads_on() => {}
                    Go | Step(_) => {
                        let act = menu.go();
                        if let Some(a) = act {
                            self.end_lead();
                            self.chosen(el, a);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    /// Where the pointer seems to be for the dock and for the menu bar while the keyboard is there.
    pub fn led_to(&mut self, c: (i32, i32)) -> [(i32, i32); 2] {
        // Whoever takes the mouse again, or goes elsewhere, is done with it.
        let menu = |u: &Ui| u.popup.owner.is_some();
        let gone = match (self.lead, &self.ui) {
            (Some((Lead::Menu, _)), Some(u)) => !menu(u),
            (Some(_), _) => win::mouse_down(),
            _ => false,
        };
        if gone {
            self.end_lead();
        }
        let Some(u) = &mut self.ui else { return [c; 2] };
        let lead = self.lead.map(|l| l.0);
        u.dock.led = matches!(lead, Some(Lead::Dock(_)));
        match lead {
            Some(Lead::Dock(i)) => [u.dock.nth(i).map_or(c, |n| n.1), c],
            Some(Lead::Tray(i)) => [c, u.bar.nth(i).map_or(c, |n| n.0)],
            _ => [c; 2],
        }
    }
}
