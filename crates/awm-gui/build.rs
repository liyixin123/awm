use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon_path = manifest_dir.join("../../pack/windows/AppIcon.ico");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon_path.display());
    println!("cargo:rerun-if-env-changed=AWM_RC_PATH");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let icon_path = icon_path.canonicalize().unwrap_or(icon_path);
    if !icon_path.is_file() {
        panic!("Windows GUI icon not found: {}", icon_path.display());
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("app_icon.rc");
    // Strip extended-length path prefix (`\\?\`) if canonicalize added it on Windows,
    // and escape backslashes for rc.exe / windres string syntax.
    let raw_icon = icon_path.to_string_lossy();
    let clean_icon = raw_icon.strip_prefix(r"\\?\").unwrap_or(&raw_icon);
    let escaped_icon = clean_icon.replace('\\', "\\\\");
    fs::write(&rc_path, format!("1 ICON \"{escaped_icon}\"\n"))
        .expect("failed to write app_icon.rc");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let res_path = out_dir.join("app_icon.res");
        let rc = find_windows_rc()
            .expect("Windows SDK rc.exe not found (install Windows SDK or set AWM_RC_PATH)");
        let status = Command::new(&rc)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {}: {e}", rc.display()));
        if !status.success() {
            panic!("rc.exe failed with status {status}");
        }
        println!("cargo:rustc-link-arg-bin=awm-gui={}", res_path.display());
    } else {
        let obj_path = out_dir.join("app_icon.o");
        let windres = find_windres().expect("windres not found in PATH");
        let status = Command::new(&windres)
            .args(["-i"])
            .arg(&rc_path)
            .args(["-O", "coff", "-o"])
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {}: {e}", windres.display()));
        if !status.success() {
            panic!("windres failed with status {status}");
        }
        println!("cargo:rustc-link-arg-bin=awm-gui={}", obj_path.display());
    }
}

fn find_windows_rc() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("AWM_RC_PATH") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(in_path) = find_in_path("rc.exe") {
        return Some(in_path);
    }

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if !kits_bin.is_dir() {
        return None;
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    let mut versions: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for entry in fs::read_dir(kits_bin).ok()?.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let parts: Option<Vec<u32>> = name_str.split('.').map(|s| s.parse::<u32>().ok()).collect();
        if let Some(nums) = parts {
            let candidate = entry.path().join(arch).join("rc.exe");
            if candidate.is_file() {
                versions.push((nums, candidate));
            }
        }
    }
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    versions.pop().map(|(_, p)| p)
}

fn find_windres() -> Option<PathBuf> {
    for name in ["windres.exe", "windres", "x86_64-w64-mingw32-windres"] {
        if let Some(p) = find_in_path(name) {
            return Some(p);
        }
    }
    None
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
