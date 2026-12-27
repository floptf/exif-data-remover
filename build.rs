use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_windres() -> Option<PathBuf> {
    let candidates = [
        r"C:\mingw64\bin\windres.exe",
        r"C:\msys64\ucrt64\bin\windres.exe",
        r"C:\msys64\mingw64\bin\windres.exe",
        r"C:\msys64\mingw32\bin\windres.exe",
        r"C:\Program Files\mingw-w64\mingw64\bin\windres.exe",
        r"C:\Program Files (x86)\mingw-w64\mingw64\bin\windres.exe",
    ];
    for c in candidates {
        let p = Path::new(c);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
        for name in ["windres.exe", "windres"] {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.join("assets").join("icon.ico");
    if !ico.is_file() {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let Some(windres) = find_windres() else {
        return;
    };
    let ico_rc = ico.to_string_lossy().replace('\\', "/");
    let rc = out.join("app_icon.rc");
    if fs::write(&rc, format!("1 ICON \"{}\"\n", ico_rc)).is_err() {
        return;
    }
    let obj = out.join("app_icon.o");
    let _ = fs::remove_file(&obj);
    let status = Command::new(windres)
        .arg("-i")
        .arg(&rc)
        .arg("-o")
        .arg(&obj)
        .arg("-O")
        .arg("coff")
        .status();
    match status {
        Ok(s) if s.success() && obj.is_file() => {
            println!("cargo:rustc-link-arg-bins={}", obj.display());
        }
        Ok(_) => println!("cargo:warning=windres could not embed the application icon"),
        Err(e) => println!("cargo:warning=windres failed to start: {e}"),
    }
}
