// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Ordinary windows of ours on their way out. Windows shows a window fading for a moment after it is closed, with
//! whatever it has at that time: if what was drawn in it is gone by then, all of it turns white. So such a window is
//! only hidden at first and keeps everything until nobody can see it any more.
use crate::win;
use std::any::Any;
use std::time::{Duration, Instant};

/// Longer than Windows takes for it.
const TAKES: Duration = Duration::from_millis(600);

#[derive(Default)]
pub struct Going(Vec<(Instant, Box<dyn Any>)>);
impl Going {
    /// `all` is the window with everything in it.
    pub fn add(&mut self, hwnd: isize, all: impl Any) {
        win::set_visible(hwnd, false);
        self.0.push((Instant::now() + TAKES, Box::new(all)));
    }
    /// Lets go of those that can't be seen any more.
    pub fn tick(&mut self) {
        let now = Instant::now();
        self.0.retain(|g| g.0 > now);
    }
    /// When there is something to let go of.
    pub fn next(&self) -> Option<Instant> {
        self.0.iter().map(|g| g.0).min()
    }
}
