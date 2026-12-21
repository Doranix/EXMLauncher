//! Вшиває мультирозмірну іконку `assets/exmlauncher.ico` у PE-ресурси `exmlauncher.exe` під Windows (#2).
//! Не потребує додаткових крейтів: шукає `rc.exe` (включно з Windows Kits SDK) / `llvm-rc` або `windres`
//! та виводить явний `cargo:warning`, якщо ресурс не вдалося скомпілювати.

use std::path::{Path, PathBuf};
use std::process::Command;

fn find_windows_sdk_rc() -> Option<PathBuf> {
    if let Ok(sdk_bin) = std::env::var("WindowsSdkVerBinPath") {
        let p = Path::new(&sdk_bin).join("x64").join("rc.exe");
        if p.is_file() {
            return Some(p);
        }
        let p = Path::new(&sdk_bin).join("rc.exe");
        if p.is_file() {
            return Some(p);
        }
    }

    let roots = [
        std::env::var("ProgramFiles(x86)").ok(),
        std::env::var("ProgramFiles").ok(),
        Some(r"C:\Program Files (x86)".to_owned()),
    ];
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    for root in roots.into_iter().flatten() {
        let bin_dir = Path::new(&root).join("Windows Kits").join("10").join("bin");
        let Ok(entries) = std::fs::read_dir(&bin_dir) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for ver_dir in versions.into_iter().rev() {
            let candidate = ver_dir.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn try_run(program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .status()
        .is_ok_and(|s| s.success())
}

fn main() {
    println!("cargo:rerun-if-changed=assets/exmlauncher.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_else(|_| ".".into()));
    let ico_path = manifest_dir.join("assets").join("exmlauncher.ico");
    if !ico_path.is_file() {
        println!(
            "cargo:warning=exm_ui: assets/exmlauncher.ico not found; Windows .exe icon will be missing"
        );
        return;
    }

    let rc_path = out_dir.join("exmlauncher_icon.rc");
    let res_path = out_dir.join("exmlauncher_icon.res");
    // Прямі слеші коректно приймають і rc.exe, і windres, без проблем з екрануванням.
    let ico_norm = ico_path.display().to_string().replace('\\', "/");
    let rc_body = format!("1 ICON \"{ico_norm}\"\n");
    if let Err(err) = std::fs::write(&rc_path, rc_body) {
        println!("cargo:warning=exm_ui: failed to write .rc file: {err}");
        return;
    }

    let rc_str = rc_path.to_str().unwrap_or("");
    let res_str = res_path.to_str().unwrap_or("");
    let env_kind = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    let compiled = if env_kind == "msvc" {
        let ok_path = try_run("rc.exe", &["/nologo", "/fo", res_str, rc_str]);
        let ok_sdk = if !ok_path {
            find_windows_sdk_rc()
                .is_some_and(|rc| try_run(rc, &["/nologo", "/fo", res_str, rc_str]))
        } else {
            false
        };
        let ok_llvm = if !ok_path && !ok_sdk {
            try_run("llvm-rc", &["/fo", res_str, rc_str])
        } else {
            false
        };
        ok_path || ok_sdk || ok_llvm
    } else {
        try_run("windres", &[rc_str, "-O", "coff", "-o", res_str])
            || try_run(
                "x86_64-w64-mingw32-windres",
                &[rc_str, "-O", "coff", "-o", res_str],
            )
    };

    if compiled && res_path.is_file() {
        println!("cargo:rustc-link-arg-bin=exmlauncher={}", res_path.display());
    } else {
        println!(
            "cargo:warning=exm_ui: could not compile Windows icon resource (env={env_kind}); rc.exe/windres not found or failed"
        );
    }
}
