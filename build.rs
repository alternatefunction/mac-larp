// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Gives `maclarp.exe` its icon and version.
#[path = "tools/resources.rs"]
mod resources;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tools/resources.rs");
    let icon = std::path::Path::new("assets/maclarp.ico");
    resources::link("maclarp", "mac larp", icon, None);
}
