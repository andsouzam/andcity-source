use std::path::PathBuf;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="amd64" name="AndCity.GTAVI" type="win32"/>
  <description>GTAVI - AndCity Nativo Click-and-Play</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#;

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
    println!("cargo:rerun-if-env-changed=GTAVI_RELEASE_TAG");
    let tag = std::env::var("GTAVI_RELEASE_TAG")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "v2026.12.26.01".to_owned());
    println!("cargo:rustc-env=GTAVI_RELEASE_TAG={tag}");

    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let gtavi_ico = manifest_dir.join("gtavi.ico");
    let ico_path = if gtavi_ico.is_file() {
        gtavi_ico
    } else {
        PathBuf::from(r"C:\Users\Anderson\darner\apps\darner\darner.ico")
    };
    println!("cargo:rerun-if-changed={}", ico_path.display());
    println!("cargo:rerun-if-changed=build.rs");

    let mut res = Vec::new();
    // Standard 32-byte Win32 .res file header entry.
    push_res_entry(&mut res, 0, 0, &[]);

    // RT_MANIFEST (24), resource ID 1 (CREATEPROCESS_MANIFEST_RESOURCE_ID)
    push_res_entry(&mut res, 24, 1, MANIFEST.as_bytes());

    if let Ok(ico) = std::fs::read(&ico_path) {
        let word = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]) as usize;
        let long = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
        if ico.len() >= 6 && word(0) == 0 && word(2) == 1 && ico.len() >= 6 + 16 * word(4) {
            let count = word(4);
            let mut group = ico[..6].to_vec();
            let mut valid = true;
            for i in 0..count {
                let at = 6 + 16 * i;
                let (size, offset) = (long(at + 8), long(at + 12));
                let Some(picture) = ico.get(offset..offset + size) else {
                    valid = false;
                    break;
                };
                push_res_entry(&mut res, 3, i as u16 + 1, picture);
                group.extend_from_slice(&ico[at..at + 12]);
                group.extend_from_slice(&(i as u16 + 1).to_le_bytes());
            }
            if valid {
                push_res_entry(&mut res, 14, 1, &group);
            }
        }
    }

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("andcity-nativo.res");
    std::fs::write(&out, &res).expect("write .res");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
