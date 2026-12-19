//! Embeds assets/icon.ico as the executable's icon (so shortcuts, Explorer and the
//! taskbar show it). Uses rc.exe from the Windows SDK; if it cannot be found the build
//! still succeeds, just without an embedded icon.

use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RC") {
        return Some(PathBuf::from(p));
    }
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("10.")))
        .collect();
    versions.sort();
    // Prefer the target arch's rc.exe, but any host-runnable one will do.
    for v in versions.iter().rev() {
        for a in [arch, "x64", "x86"] {
            let rc = v.join(a).join("rc.exe");
            if rc.exists() {
                return Some(rc);
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        println!("cargo:warning=icon not embedded: only the MSVC toolchain is supported");
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=icon not embedded: rc.exe (Windows SDK) not found; set RC=path\\to\\rc.exe");
        return;
    };

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("icon.ico");
    let rc_file = out.join("app.rc");
    let res_file = out.join("app.res");
    std::fs::write(&rc_file, format!("1 ICON \"{}\"\n", icon.display().to_string().replace('\\', "\\\\")))
        .unwrap();

    let status = Command::new(&rc).arg("/nologo").arg("/fo").arg(&res_file).arg(&rc_file).status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res_file.display()),
        _ => println!("cargo:warning=icon not embedded: rc.exe failed"),
    }
}
