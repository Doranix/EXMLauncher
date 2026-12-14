//! Вшиває іконку `assets/exmlauncher.ico` у PE-ресурси `exmlauncher.exe` під Windows (#28).
//! Не потребує жодних додаткових крейтів — використовує системний `rc.exe` (MSVC) або `windres` (GNU).

fn main() {
    println!("cargo:rerun-if-changed=assets/exmlauncher.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()),
    );
    let out_dir = std::path::PathBuf::from(
        std::env::var("OUT_DIR").unwrap_or_else(|_| ".".into()),
    );
    let ico_path = manifest_dir.join("assets").join("exmlauncher.ico");
    if !ico_path.is_file() {
        return;
    }

    let rc_path = out_dir.join("exmlauncher_icon.rc");
    let res_path = out_dir.join("exmlauncher_icon.res");
    let ico_escaped = ico_path.display().to_string().replace('\\', "\\\\");
    if std::fs::write(&rc_path, format!("1 ICON \"{ico_escaped}\"\n")).is_err() {
        return;
    }

    let env_kind = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let compiled = if env_kind == "msvc" {
        std::process::Command::new("rc.exe")
            .args([
                "/nologo",
                "/fo",
                res_path.to_str().unwrap_or(""),
                rc_path.to_str().unwrap_or(""),
            ])
            .status()
            .is_ok_and(|s| s.success())
    } else {
        std::process::Command::new("windres")
            .args([
                rc_path.to_str().unwrap_or(""),
                "-O",
                "coff",
                "-o",
                res_path.to_str().unwrap_or(""),
            ])
            .status()
            .is_ok_and(|s| s.success())
    };

    if compiled && res_path.is_file() {
        println!("cargo:rustc-link-arg-bin=exmlauncher={}", res_path.display());
    }
}
