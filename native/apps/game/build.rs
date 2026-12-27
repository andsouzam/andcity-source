use std::path::PathBuf;

fn push_res_entry(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    for n in [0xFFFFu16, kind, 0xFFFF, id] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0x1030u16.to_le_bytes());
    out.extend_from_slice(&0x0409u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-env-changed=DARNER_ICON");
    let ico_path = std::env::var_os("DARNER_ICON")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("..").join("..").join("..").join("apps").join("darner").join("darner.ico"));
    if !ico_path.is_file() {
        return;
    }
    println!("cargo:rerun-if-changed={}", ico_path.display());
    println!("cargo:rerun-if-changed=build.rs");
    let Ok(ico) = std::fs::read(&ico_path) else {
        return;
    };
    let word = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]) as usize;
    let long = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    if ico.len() < 6 || word(0) != 0 || word(2) != 1 || ico.len() < 6 + 16 * word(4) {
        return;
    }
    let mut res = Vec::new();
    push_res_entry(&mut res, 0, 0, &[]);
    let count = word(4);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let at = 6 + 16 * i;
        let (size, offset) = (long(at + 8), long(at + 12));
        let Some(picture) = ico.get(offset..offset + size) else {
            return;
        };
        push_res_entry(&mut res, 3, i as u16 + 1, picture);
        group.extend_from_slice(&ico[at..at + 12]);
        group.extend_from_slice(&(i as u16 + 1).to_le_bytes());
    }
    push_res_entry(&mut res, 14, 1, &group);

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("darner-native-icon.res");
    std::fs::write(&out, &res).expect("write .res");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
