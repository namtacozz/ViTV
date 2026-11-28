use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/vitv.rc");
    println!("cargo:rerun-if-changed=assets/vitv.ico");
    println!("cargo:rerun-if-changed=assets/vitv.manifest");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = manifest_dir.join("assets").join("vitv.rc");
    let include_dir = manifest_dir.join("assets");
    let obj_path = out_dir.join("vitv_res.o");

    let windres = find_windres();
    let status = Command::new(&windres)
        .arg("--target=pe-x86-64")
        .arg("--codepage=65001")
        .arg("-I")
        .arg(&include_dir)
        .arg("-i")
        .arg(&rc_path)
        .arg("-o")
        .arg(&obj_path)
        .status()
        .unwrap_or_else(|e| panic!("Failed to invoke `{windres}`: {e}"));

    assert!(
        status.success(),
        "windres failed with exit status {status} while compiling {}",
        rc_path.display()
    );

    println!("cargo:rustc-link-arg-bin=vitv={}", obj_path.display());
}

fn find_windres() -> String {
    let candidates = [
        "windres",
        "x86_64-w64-mingw32-windres",
        r"C:\msys64\ucrt64\bin\windres.exe",
        r"C:\msys64\mingw64\bin\windres.exe",
    ];
    for candidate in candidates {
        if Path::new(candidate).is_file() {
            return candidate.to_string();
        }
        if Command::new(candidate)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            return candidate.to_string();
        }
    }
    "windres".to_string()
}
