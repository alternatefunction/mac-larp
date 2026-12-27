// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
// Gives a program its icon, version and manifest, without any tool besides the linker.
// Included by the build scripts of the app and of the installer.
use std::path::Path;

fn words(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}
fn pad(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(4) {
        v.push(0);
    }
}

/// One entry of a `.res` file.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    pad(out);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for n in [kind, id] {
        out.extend(0xFFFFu16.to_le_bytes());
        out.extend(n.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    // Flags, and English (United States).
    out.extend(0x1030u16.to_le_bytes());
    out.extend(0x0409u16.to_le_bytes());
    out.extend([0; 8]);
    out.extend(data);
    pad(out);
}

/// A block of the version information: its name, its value and the blocks inside.
fn block(name: &str, text: bool, value: &[u8], inner: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![0; 6];
    v.extend(words(name));
    pad(&mut v);
    v.extend(value);
    for b in inner {
        pad(&mut v);
        v.extend(b);
    }
    let long = if text { value.len() / 2 } else { value.len() };
    let size = v.len() as u16;
    v[0..2].copy_from_slice(&size.to_le_bytes());
    v[2..4].copy_from_slice(&(long as u16).to_le_bytes());
    v[4..6].copy_from_slice(&(text as u16).to_le_bytes());
    v
}

fn version(file: &str, about: &str) -> Vec<u8> {
    let text = std::env::var("CARGO_PKG_VERSION").unwrap();
    let n: Vec<u32> = text.split(['.', '-']).filter_map(|p| p.parse().ok()).collect();
    let n = |i: usize| n.get(i).copied().unwrap_or(0);
    let (high, low) = (n(0) << 16 | n(1), n(2) << 16);
    let fixed = [
        0xFEEF_04BD,
        0x1_0000,
        high,
        low,
        high,
        low,
        0x3F,
        0,
        0x4_0004,
        1,
        0,
        0,
        0,
    ];
    let fixed: Vec<u8> = fixed.into_iter().flat_map(u32::to_le_bytes).collect();
    let strings = [
        ("CompanyName", "mac larp"),
        ("FileDescription", about),
        ("FileVersion", &text),
        ("InternalName", file),
        ("LegalCopyright", "© 2026 alternatefunction. All rights reserved."),
        ("OriginalFilename", file),
        ("ProductName", "mac larp"),
        ("ProductVersion", &text),
    ]
    .map(|(k, v)| block(k, true, &words(v), &[]));
    let table = block("040904B0", true, &[], &strings);
    let strings = block("StringFileInfo", true, &[], &[table]);
    let language = block("Translation", false, &[0x09, 0x04, 0xB0, 0x04], &[]);
    let language = block("VarFileInfo", true, &[], &[language]);
    block("VS_VERSION_INFO", false, &fixed, &[strings, language])
}

/// Writes the resources and has them linked into the program `bin`.
pub fn link(bin: &str, about: &str, icon: &Path, manifest: Option<&str>) {
    println!("cargo:rerun-if-changed={}", icon.display());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let ico = std::fs::read(icon).expect("the icon");
    let mut out = vec![];
    resource(&mut out, 0, 0, &[]);
    // An empty first entry marks the format.
    out[16..32].fill(0);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let e = &ico[6 + 16 * i as usize..][..16];
        let n = |at: usize| u32::from_le_bytes(e[at..at + 4].try_into().unwrap()) as usize;
        resource(&mut out, 3, i + 1, &ico[n(12)..][..n(8)]);
        group.extend(&e[..12]);
        group.extend((i + 1).to_le_bytes());
    }
    resource(&mut out, 14, 1, &group);
    resource(&mut out, 16, 1, &version(&format!("{bin}.exe"), about));
    if let Some(m) = manifest {
        resource(&mut out, 24, 1, m.as_bytes());
    }
    let file = Path::new(&std::env::var("OUT_DIR").unwrap()).join(format!("{bin}.res"));
    std::fs::write(&file, out).expect("the resources");
    println!("cargo:rustc-link-arg-bin={bin}={}", file.display());
}
