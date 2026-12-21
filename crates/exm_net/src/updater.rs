//! Система автооновлень EXMLauncher через статичний CDN-маніфест GitHub Releases (`latest.json`).
//!
//! Архітектура (за зразком Journal):
//! - Читає `https://github.com/Doranix/EXMLauncher/releases/latest/download/latest.json`
//!   (обходить ліміт 60 req/hr у `api.github.com`!);
//! - Автоматично визначає формат поточної інсталяції (`LinuxAppImage`, `LinuxSelfBinary`,
//!   `LinuxArch` / `LinuxDeb` / `LinuxRpm`, `WindowsNsis` / `WindowsPortableZip`);
//! - Суворо перевіряє SHA-256 під час завантаження та атомарно замінює бінарник або запускає
//!   інсталятор, ніколи не зачіпаючи `data_dir` (`instances/`, `store/`, `skins/`, `config.toml`)
//!   чи portable `UserData/`.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::model::{TaskId, TaskStage};
use exm_core::task::EventSink;

/// Статичний CDN-маніфест останнього релізу на GitHub Releases (без rate-limit API).
pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/Doranix/EXMLauncher/releases/latest/download/latest.json";

pub const RELEASES_PAGE_URL: &str = "https://github.com/Doranix/EXMLauncher/releases/latest";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifest {
    pub version: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub release_url: String,
    #[serde(default, alias = "release_notes", alias = "body")]
    pub notes: String,
    #[serde(default)]
    pub assets: BTreeMap<String, ReleaseAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub filename: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
}

pub use exm_core::model::{AppUpdateInfo, InstallKind, UpdateApplyOutcome};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateTarget {
    LinuxSelfBinary(PathBuf),
    LinuxAppImage(PathBuf),
    LinuxDeb,
    LinuxRpm,
    LinuxArch,
    WindowsNsis,
    WindowsSelfBinary(PathBuf),
    WindowsPortable(PathBuf),
    Generic,
}

/// Парсить semver-рядок (`v0.2.1` → `(0, 2, 1, is_prerelease)`).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, has_pre) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed.split('+').next().unwrap_or(trimmed), false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    Some((major, minor, patch, has_pre))
}

/// Повертає `true`, якщо `latest` — стабільний реліз, строго новіший за `current`.
pub fn is_newer_stable_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some((c1, c2, c3, _)), Some((l1, l2, l3, pre))) => !pre && (l1, l2, l3) > (c1, c2, c3),
        _ => false,
    }
}

/// Автоматично визначає формат поточної інсталяції EXMLauncher.
pub fn detect_desktop_target() -> UpdateTarget {
    #[cfg(target_os = "windows")]
    {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent()
                && dir.join(exm_core::paths::PORTABLE_DIR_NAME).is_dir()
            {
                return UpdateTarget::WindowsPortable(exe);
            }
            if is_parent_writable(&exe) {
                return UpdateTarget::WindowsSelfBinary(exe);
            }
        }
        UpdateTarget::WindowsNsis
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(appimage) = std::env::var_os("APPIMAGE") {
            let p = PathBuf::from(appimage);
            if is_parent_writable(&p) {
                return UpdateTarget::LinuxAppImage(p);
            }
        }

        if let Ok(exe) = std::env::current_exe() {
            let canon = std::fs::canonicalize(&exe).unwrap_or(exe);
            if is_parent_writable(&canon) {
                return UpdateTarget::LinuxSelfBinary(canon);
            }
        }

        if Path::new("/etc/arch-release").exists() {
            UpdateTarget::LinuxArch
        } else if Path::new("/etc/debian_version").exists() {
            UpdateTarget::LinuxDeb
        } else if Path::new("/etc/fedora-release").exists()
            || Path::new("/etc/redhat-release").exists()
        {
            UpdateTarget::LinuxRpm
        } else {
            UpdateTarget::Generic
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        UpdateTarget::Generic
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn is_parent_writable(target: &Path) -> bool {
    let Some(parent) = target.parent() else {
        return false;
    };
    let probe = parent.join(format!(".exm_write_probe_{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn select_asset_for_target(
    manifest: &ReleaseManifest,
    target: &UpdateTarget,
) -> Option<(ReleaseAsset, InstallKind)> {
    let lookup = |key: &str| manifest.assets.get(key).cloned();

    match target {
        UpdateTarget::LinuxAppImage(p) => {
            lookup("linux-x86_64-appimage").map(|a| (a, InstallKind::SelfReplaceAppImage(p.clone())))
        }
        UpdateTarget::LinuxSelfBinary(p) => {
            lookup("linux-x86_64-binary").map(|a| (a, InstallKind::SelfReplaceBinary(p.clone())))
        }
        UpdateTarget::LinuxDeb => {
            lookup("linux-x86_64-deb").map(|a| (a, InstallKind::DownloadPackage))
        }
        UpdateTarget::LinuxRpm => {
            lookup("linux-x86_64-rpm").map(|a| (a, InstallKind::DownloadPackage))
        }
        UpdateTarget::LinuxArch => {
            lookup("linux-x86_64-arch-tarball").map(|a| (a, InstallKind::DownloadPackage))
        }
        UpdateTarget::WindowsPortable(p) => {
            lookup("windows-x86_64-zip").map(|a| (a, InstallKind::SelfReplaceBinary(p.clone())))
        }
        UpdateTarget::WindowsSelfBinary(p) => lookup("windows-x86_64-zip")
            .map(|a| (a, InstallKind::SelfReplaceBinary(p.clone())))
            .or_else(|| lookup("windows-x86_64-nsis").map(|a| (a, InstallKind::RunInstaller)))
            .or_else(|| lookup("windows-x86_64-msi").map(|a| (a, InstallKind::RunInstaller))),
        UpdateTarget::WindowsNsis => lookup("windows-x86_64-nsis")
            .map(|a| (a, InstallKind::RunInstaller))
            .or_else(|| lookup("windows-x86_64-msi").map(|a| (a, InstallKind::RunInstaller)))
            .or_else(|| lookup("windows-x86_64-zip").map(|a| (a, InstallKind::DownloadPackage))),
        UpdateTarget::Generic => None,
    }
}

/// Оцінює `ReleaseManifest` для заданої поточної версії та цільової платформи.
pub fn evaluate_manifest(
    current_version: &str,
    manifest: &ReleaseManifest,
    target: &UpdateTarget,
) -> Option<AppUpdateInfo> {
    if !is_newer_stable_version(current_version, &manifest.version) {
        return None;
    }
    let (asset, install_kind) = select_asset_for_target(manifest, target)?;
    let html_url = if manifest.release_url.trim().is_empty() {
        RELEASES_PAGE_URL.to_owned()
    } else {
        manifest.release_url.clone()
    };

    Some(AppUpdateInfo {
        current_version: current_version.to_owned(),
        latest_version: manifest.version.trim_start_matches(['v', 'V']).to_owned(),
        release_notes: manifest.notes.trim().to_owned(),
        html_url,
        download_url: asset.url,
        asset_name: asset.filename,
        asset_size: asset.size,
        sha256: (!asset.sha256.trim().is_empty()).then_some(asset.sha256),
        install_kind,
    })
}

/// Перевіряє статичний `latest.json` на GitHub Releases.
/// Якщо релізів ще немає (HTTP 404) або поточна версія актуальна — повертає `Ok(None)`.
pub async fn check_for_updates(
    http: &reqwest::Client,
    current_version: &str,
) -> CoreResult<Option<AppUpdateInfo>> {
    let resp = http.get(DEFAULT_MANIFEST_URL).send().await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let resp = resp.error_for_status()?;
    let manifest: ReleaseManifest = resp
        .json()
        .await
        .map_err(|e| CoreError::InvalidManifest(format!("latest.json: {e}")))?;

    let target = detect_desktop_target();
    Ok(evaluate_manifest(current_version, &manifest, &target))
}

/// Завантажує асет у `updates_dir`, перевіряє `SHA-256` на льоту та застосовує оновлення
/// відповідно до `info.install_kind`, не пошкоджуючи жодних файлів користувача.
pub async fn download_and_apply_update(
    http: &reqwest::Client,
    info: &AppUpdateInfo,
    updates_dir: &Path,
    task_id: TaskId,
    sink: Option<&EventSink>,
    cancel: CancellationToken,
) -> CoreResult<UpdateApplyOutcome> {
    tokio::fs::create_dir_all(updates_dir)
        .await
        .map_err(|e| CoreError::io(updates_dir, e))?;

    let safe_name = Path::new(&info.asset_name)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CoreError::InvalidManifest("Некоректне ім'я файлу оновлення".into()))?;
    let part_path = updates_dir.join(format!("{safe_name}.part"));
    let final_path = updates_dir.join(safe_name);

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::Downloading,
            bytes_done: 0,
            bytes_total: (info.asset_size > 0).then_some(info.asset_size),
        })
        .await;
    }

    let resp = http.get(&info.download_url).send().await?.error_for_status()?;
    let total = if info.asset_size > 0 {
        Some(info.asset_size)
    } else {
        resp.content_length()
    };

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| CoreError::io(&part_path, e))?;
    let mut hasher = Sha256::new();
    let mut stream = resp.bytes_stream();
    let mut done: u64 = 0;

    while let Some(chunk) = stream.next().await {
        if cancel.is_cancelled() {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(CoreError::Cancelled);
        }
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(e.into());
            }
        };
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(CoreError::io(&part_path, e));
        }
        hasher.update(&chunk);
        done += chunk.len() as u64;
        if let Some(s) = sink {
            s.emit(CoreEvent::TaskProgress {
                task_id,
                stage: TaskStage::Downloading,
                bytes_done: done,
                bytes_total: total,
            })
            .await;
        }
    }

    file.flush().await.map_err(|e| CoreError::io(&part_path, e))?;
    drop(file);

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::Verifying,
            bytes_done: done,
            bytes_total: total,
        })
        .await;
    }

    if let Some(ref expected) = info.sha256 {
        let actual = hex::encode(hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(CoreError::HashMismatch {
                path: PathBuf::from(&info.asset_name),
                expected: expected.clone(),
                actual,
            });
        }
    }

    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| CoreError::io(&final_path, e))?;

    let kind = info.install_kind.clone();
    let asset_name = info.asset_name.clone();
    tokio::task::spawn_blocking(move || apply_downloaded_update(&final_path, &asset_name, &kind))
        .await
        .map_err(|e| CoreError::Internal(format!("Потік застосування оновлення: {e}")))?
}

fn apply_downloaded_update(
    downloaded: &Path,
    asset_name: &str,
    kind: &InstallKind,
) -> CoreResult<UpdateApplyOutcome> {
    match kind {
        InstallKind::SelfReplaceBinary(target) | InstallKind::SelfReplaceAppImage(target) => {
            let parent = target
                .parent()
                .ok_or_else(|| CoreError::Internal("Некоректний шлях виконуваного файлу".into()))?;
            let staged = parent.join(".exmlauncher.update.new");

            if asset_name.to_ascii_lowercase().ends_with(".zip") {
                let raw = std::fs::read(downloaded).map_err(|e| CoreError::io(downloaded, e))?;
                let bin = extract_exe_from_zip(raw)?;
                std::fs::write(&staged, bin).map_err(|e| CoreError::io(&staged, e))?;
            } else {
                std::fs::copy(downloaded, &staged).map_err(|e| CoreError::io(&staged, e))?;
            }

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
                    .map_err(|e| CoreError::io(&staged, e))?;
                std::fs::rename(&staged, target).map_err(|e| {
                    let _ = std::fs::remove_file(&staged);
                    CoreError::Internal(format!(
                        "Не вдалося оновити {} (перевірте права запису): {e}",
                        target.display()
                    ))
                })?;
            }

            #[cfg(windows)]
            {
                let default_old = parent.join("exmlauncher.old.exe");
                let old_path = if default_old.exists()
                    && std::fs::remove_file(&default_old).is_err()
                {
                    parent.join(format!("exmlauncher.{}.old.exe", std::process::id()))
                } else {
                    default_old
                };
                std::fs::rename(target, &old_path).map_err(|e| CoreError::io(target, e))?;
                if let Err(e) = std::fs::rename(&staged, target) {
                    let _ = std::fs::rename(&old_path, target);
                    return Err(CoreError::io(target, e));
                }
            }

            let _ = std::fs::remove_file(downloaded);
            Ok(UpdateApplyOutcome::Restarting(target.clone()))
        }
        InstallKind::RunInstaller => {
            #[cfg(windows)]
            {
                let lower = asset_name.to_ascii_lowercase();
                if lower.ends_with(".msi") {
                    std::process::Command::new("msiexec")
                        .args(["/i", &downloaded.display().to_string()])
                        .spawn()
                        .map_err(|e| CoreError::Internal(format!("Запуск MSI-інсталятора: {e}")))?;
                } else {
                    std::process::Command::new(downloaded)
                        .spawn()
                        .map_err(|e| CoreError::Internal(format!("Запуск інсталятора: {e}")))?;
                }
                Ok(UpdateApplyOutcome::InstallerLaunched(downloaded.to_path_buf()))
            }
            #[cfg(not(windows))]
            {
                Ok(UpdateApplyOutcome::DownloadedPackage(downloaded.to_path_buf()))
            }
        }
        InstallKind::DownloadPackage => {
            Ok(UpdateApplyOutcome::DownloadedPackage(downloaded.to_path_buf()))
        }
    }
}

fn extract_exe_from_zip(raw: Vec<u8>) -> CoreResult<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(raw))
        .map_err(|e| CoreError::InvalidManifest(format!("zip оновлення: {e}")))?;
    for i in 0..archive.len() {
        let mut f = archive
            .by_index(i)
            .map_err(|e| CoreError::InvalidManifest(format!("zip entry: {e}")))?;
        let fname = Path::new(f.name())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if fname.eq_ignore_ascii_case("exmlauncher.exe") {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut out)
                .map_err(|e| CoreError::Internal(format!("читання з zip: {e}")))?;
            return Ok(out);
        }
    }
    Err(CoreError::InvalidManifest(
        "В архіві оновлення не знайдено exmlauncher.exe".into(),
    ))
}

/// Прибирає тимчасові файли попереднього оновлення (`exmlauncher.old.exe`,
/// `exmlauncher.<pid>.old.exe`, `.exmlauncher.update.new`).
pub fn cleanup_old_update_artifacts() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        cleanup_old_update_artifacts_in(dir);
    }
}

fn cleanup_old_update_artifacts_in(dir: &Path) {
    let _ = std::fs::remove_file(dir.join("exmlauncher.old.exe"));
    let _ = std::fs::remove_file(dir.join(".exmlauncher.update.new"));
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else {
                continue;
            };
            if let Some(mid) = s
                .strip_prefix("exmlauncher.")
                .and_then(|rest| rest.strip_suffix(".old.exe"))
                && !mid.is_empty()
                && mid.bytes().all(|b| b.is_ascii_digit())
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_ignores_prereleases_and_orders_correctly() {
        assert!(is_newer_stable_version("0.1.0", "v0.1.1"));
        assert!(is_newer_stable_version("0.1.0", "0.2.0"));
        assert!(is_newer_stable_version("0.9.9", "v1.0.0"));
        assert!(!is_newer_stable_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_stable_version("0.2.0", "0.1.9"));
        assert!(!is_newer_stable_version("0.1.0", "0.2.0-beta.1"));
    }

    #[test]
    fn evaluate_manifest_picks_correct_linux_and_windows_targets() {
        let mut assets = BTreeMap::new();
        assets.insert(
            "linux-x86_64-binary".into(),
            ReleaseAsset {
                filename: "EXMLauncher-linux-x86_64".into(),
                url: "https://example.invalid/EXMLauncher-linux-x86_64".into(),
                sha256: "a".repeat(64),
                size: 1024,
            },
        );
        assets.insert(
            "windows-x86_64-nsis".into(),
            ReleaseAsset {
                filename: "EXMLauncher_0.2.0_x64-setup.exe".into(),
                url: "https://example.invalid/setup.exe".into(),
                sha256: "b".repeat(64),
                size: 2048,
            },
        );
        let manifest = ReleaseManifest {
            version: "0.2.0".into(),
            published_at: "2026-12-14T00:00:00Z".into(),
            release_url: "https://github.com/Doranix/EXMLauncher/releases/tag/v0.2.0".into(),
            notes: "Release 0.2.0".into(),
            assets,
        };

        let linux = evaluate_manifest(
            "0.1.0",
            &manifest,
            &UpdateTarget::LinuxSelfBinary(PathBuf::from("/home/u/.local/bin/exmlauncher")),
        )
        .expect("linux update");
        assert_eq!(linux.asset_name, "EXMLauncher-linux-x86_64");
        assert!(matches!(linux.install_kind, InstallKind::SelfReplaceBinary(_)));

        let win = evaluate_manifest("0.1.0", &manifest, &UpdateTarget::WindowsNsis)
            .expect("windows update");
        assert_eq!(win.asset_name, "EXMLauncher_0.2.0_x64-setup.exe");
        assert_eq!(win.install_kind, InstallKind::RunInstaller);
    }

    #[test]
    fn windows_self_binary_prefers_zip_swap_and_falls_back_to_nsis() {
        let exe_path = PathBuf::from(r"C:\Users\u\AppData\Local\EXMLauncher\exmlauncher.exe");

        let mut assets_with_zip = BTreeMap::new();
        assets_with_zip.insert(
            "windows-x86_64-zip".into(),
            ReleaseAsset {
                filename: "EXMLauncher-windows-x86_64.zip".into(),
                url: "https://example.invalid/win.zip".into(),
                sha256: "c".repeat(64),
                size: 3000,
            },
        );
        assets_with_zip.insert(
            "windows-x86_64-nsis".into(),
            ReleaseAsset {
                filename: "EXMLauncher_0.3.0_x64-setup.exe".into(),
                url: "https://example.invalid/setup.exe".into(),
                sha256: "d".repeat(64),
                size: 4000,
            },
        );
        let manifest_with_zip = ReleaseManifest {
            version: "0.3.0".into(),
            published_at: "2026-12-21T00:00:00Z".into(),
            release_url: String::new(),
            notes: "  - Безшовне оновлення Windows  ".into(),
            assets: assets_with_zip,
        };
        let picked = evaluate_manifest(
            "0.2.0",
            &manifest_with_zip,
            &UpdateTarget::WindowsSelfBinary(exe_path.clone()),
        )
        .expect("windows self update");
        assert_eq!(picked.asset_name, "EXMLauncher-windows-x86_64.zip");
        assert_eq!(picked.install_kind, InstallKind::SelfReplaceBinary(exe_path.clone()));
        assert_eq!(picked.release_notes, "- Безшовне оновлення Windows");

        let mut assets_nsis_only = BTreeMap::new();
        assets_nsis_only.insert(
            "windows-x86_64-nsis".into(),
            ReleaseAsset {
                filename: "EXMLauncher_0.3.0_x64-setup.exe".into(),
                url: "https://example.invalid/setup.exe".into(),
                sha256: "d".repeat(64),
                size: 4000,
            },
        );
        let manifest_nsis_only = ReleaseManifest {
            version: "0.3.0".into(),
            published_at: "2026-12-21T00:00:00Z".into(),
            release_url: String::new(),
            notes: String::new(),
            assets: assets_nsis_only,
        };
        let fallback = evaluate_manifest(
            "0.2.0",
            &manifest_nsis_only,
            &UpdateTarget::WindowsSelfBinary(exe_path),
        )
        .expect("windows fallback update");
        assert_eq!(fallback.asset_name, "EXMLauncher_0.3.0_x64-setup.exe");
        assert_eq!(fallback.install_kind, InstallKind::RunInstaller);
        assert_eq!(fallback.release_notes, "");
    }

    #[test]
    fn release_manifest_accepts_notes_aliases_and_defaults_empty() {
        let from_body: ReleaseManifest =
            serde_json::from_str(r#"{"version":"0.4.0","body":"Hello from GH"}"#).unwrap();
        assert_eq!(from_body.notes, "Hello from GH");

        let from_alias: ReleaseManifest =
            serde_json::from_str(r#"{"version":"0.4.0","release_notes":"Changelog text"}"#)
                .unwrap();
        assert_eq!(from_alias.notes, "Changelog text");

        let missing: ReleaseManifest =
            serde_json::from_str(r#"{"version":"0.4.0"}"#).unwrap();
        assert_eq!(missing.notes, "");
    }

    #[test]
    fn cleanup_old_update_artifacts_removes_numbered_old_files() {
        let tmp = std::env::temp_dir().join(format!("exm_upd_clean_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let old1 = tmp.join("exmlauncher.old.exe");
        let old2 = tmp.join("exmlauncher.12345.old.exe");
        let staged = tmp.join(".exmlauncher.update.new");
        let keep = tmp.join("exmlauncher.exe");

        for p in [&old1, &old2, &staged, &keep] {
            std::fs::write(p, b"test").unwrap();
        }

        cleanup_old_update_artifacts_in(&tmp);
        assert!(!old1.exists());
        assert!(!old2.exists());
        assert!(!staged.exists());
        assert!(keep.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extract_exe_from_zip_finds_nested_windows_binary() {
        use std::io::Write;
        let mut buf = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default();
            writer.start_file("README.txt", opts).unwrap();
            writer.write_all(b"readme").unwrap();
            writer.start_file("bin/EXMLauncher.exe", opts).unwrap();
            writer.write_all(b"MZ-fake-exe").unwrap();
            writer.finish().unwrap();
        }
        let extracted = extract_exe_from_zip(buf).expect("should extract exe");
        assert_eq!(extracted, b"MZ-fake-exe");
    }
}
