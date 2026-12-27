// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Icon, version and manifest, and the programs that `maclarp-setup.exe` carries.
#[path = "../tools/resources.rs"]
mod resources;
use std::path::{Path, PathBuf};

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness></windowsSettings></application>
</assembly>
"#;

fn main() {
    let icon = Path::new("../assets/maclarp.ico");
    resources::link("maclarp-setup", "mac larp Setup", icon, Some(MANIFEST));
    resources::link("uninstall", "mac larp Uninstaller", icon, Some(MANIFEST));
    // `tools/build-installer.ps1` says where they are; without it the installer is empty and says so.
    let nothing = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("nothing");
    std::fs::write(&nothing, []).unwrap();
    for name in ["MACLARP_APP", "MACLARP_UNINSTALL", "MACLARP_LICENSES"] {
        println!("cargo:rerun-if-env-changed={name}");
        let file = std::env::var_os(name).map_or(nothing.clone(), PathBuf::from);
        println!("cargo:rerun-if-changed={}", file.display());
        println!("cargo:rustc-env={name}={}", file.display());
    }
}
