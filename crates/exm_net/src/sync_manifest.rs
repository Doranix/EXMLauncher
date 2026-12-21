//! Генерація та валідація `instances/<id>/sync-manifest.json` (без залежності від каталогів модів).

use std::path::Path;

use chrono::Utc;

use exm_core::error::CoreResult;
use exm_core::fs::atomic;
use exm_core::instance::InstanceManager;
use exm_core::model::sync::{
    SHARED_CONFIG_DENYLIST, SYNC_MANIFEST_FORMAT, is_allowed_shared_config_path,
};
use exm_core::model::{
    InstanceId, LoaderKind, ModSide, ModSource, SyncManifest, SyncedFile, SyncedMod,
};
use exm_core::store::sha256_hex_file;

pub const SYNC_MANIFEST_FILE: &str = "sync-manifest.json";

/// Директорії «спільних правил світу», які дозволено синхронізувати з хостом (#25).
pub const SYNCED_CONFIG_DIRS: &[&str] = &["defaultconfigs", "config/shared"];

/// Формує список виключень для `sync-manifest.json` на основі контракту `exm_core`.
fn default_excluded_patterns() -> Vec<String> {
    let mut out: Vec<String> = SHARED_CONFIG_DENYLIST
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    if !out.iter().any(|s| s == "servers.dat_old") {
        out.push("servers.dat_old".to_owned());
    }
    out
}

/// Генерує й атомарно зберігає `instances/<id>/sync-manifest.json` для інстансу-хоста.
pub async fn generate_sync_manifest(
    instances_dir: &Path,
    instance_id: InstanceId,
) -> CoreResult<(SyncManifest, String)> {
    let mgr = InstanceManager::new(instances_dir.to_path_buf());
    let cfg = mgr.load(instance_id).await?;
    let comps = mgr.load_components(instance_id).await?;
    let mc_version = comps
        .minecraft_version()
        .unwrap_or("1.21.4")
        .to_owned();
    let (loader, loader_version) = comps
        .loader()
        .map(|(k, v)| (k, Some(v.to_owned())))
        .unwrap_or((LoaderKind::Vanilla, None));

    let inst_dir = mgr.instance_dir(instance_id);
    let game_dir = inst_dir.join(&cfg.game_dir_name);
    let mods_dir = game_dir.join("mods");

    // Зчитуємо метадані з `.index/*.pw.toml`, щоб знати джерела (Modrinth / CurseForge).
    let installed_mods = mgr.list_mods(instance_id).await?;
    let mut mods = Vec::new();

    for m in installed_mods {
        if !m.enabled {
            continue;
        }
        let path = mods_dir.join(&m.file_name);
        if !path.is_file() {
            continue;
        }
        let sha256 = sha256_hex_file(&path).await?;
        let source = match (m.platform, m.project_id, m.version_id) {
            (
                Some(exm_core::model::ContentPlatform::Modrinth),
                Some(pid),
                Some(vid),
            ) => ModSource::Modrinth {
                project_id: pid,
                version_id: vid,
            },
            (
                Some(exm_core::model::ContentPlatform::CurseForge),
                Some(pid),
                Some(fid),
            ) => {
                if let (Ok(p), Ok(f)) = (pid.parse::<u64>(), fid.parse::<u64>()) {
                    ModSource::CurseForge {
                        project_id: p,
                        file_id: f,
                    }
                } else {
                    ModSource::CustomHostOnly
                }
            }
            _ => ModSource::CustomHostOnly,
        };

        mods.push(SyncedMod {
            file_name: m.file_name,
            sha256,
            size: m.size,
            required: true,
            source,
            side: ModSide::Both,
        });
    }

    // Скануємо лише дозволені «спільні правила світу» (`defaultconfigs/`, `config/shared/`, #25).
    let mut configs = Vec::new();
    for dir_name in SYNCED_CONFIG_DIRS {
        let dir = game_dir.join(dir_name);
        if dir.is_dir() {
            collect_synced_files(&game_dir, &dir, &mut configs).await?;
        }
    }

    let manifest = SyncManifest {
        format_version: SYNC_MANIFEST_FORMAT,
        instance_name: cfg.name,
        generated_at: Utc::now(),
        minecraft_version: mc_version,
        loader,
        loader_version,
        mods,
        configs,
        excluded_patterns: default_excluded_patterns(),
    };

    let manifest_path = inst_dir.join(SYNC_MANIFEST_FILE);
    atomic::write_json(&manifest_path, &manifest).await?;
    let manifest_sha256 = sha256_hex_file(&manifest_path).await?;

    Ok((manifest, manifest_sha256))
}

async fn collect_synced_files(
    game_dir: &Path,
    dir: &Path,
    out: &mut Vec<SyncedFile>,
) -> CoreResult<()> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&cur).await else {
            continue;
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let path = entry.path();
            let Ok(ft) = entry.file_type().await else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let Ok(rel) = path.strip_prefix(game_dir) else {
                    continue;
                };
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if !is_allowed_shared_config_path(&rel_str) {
                    continue;
                }
                let size = entry.metadata().await.map(|m| m.len()).unwrap_or(0);
                // Пропускаємо величезні бінарні кеші всередині конфігів (> 5 МБ).
                if size > 5 * 1024 * 1024 {
                    continue;
                }
                let sha256 = sha256_hex_file(&path).await?;
                out.push(SyncedFile {
                    relative_path: rel_str,
                    sha256,
                    size,
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn collect_synced_files_keeps_only_allowed_shared_configs() {
        let root = std::env::temp_dir().join(format!("exm_sync_filter_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let shared = root.join("config/shared");
        let defaults = root.join("defaultconfigs");
        let other = root.join("config/other");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::create_dir_all(&defaults).unwrap();
        std::fs::create_dir_all(&other).unwrap();

        std::fs::write(shared.join("difficulty.json"), br#"{"hard":true}"#).unwrap();
        std::fs::write(defaults.join("create-server.toml"), b"k=1").unwrap();
        std::fs::write(shared.join("options.txt"), b"fov:1.0").unwrap();
        std::fs::write(root.join("config/sodium-options.json"), br#"{"a":1}"#).unwrap();
        std::fs::write(other.join("personal.toml"), b"p=1").unwrap();
        std::fs::write(root.join("options.txt"), b"fov:1.0").unwrap();

        let mut out = Vec::new();
        for dir_name in SYNCED_CONFIG_DIRS {
            let dir = root.join(dir_name);
            if dir.is_dir() {
                collect_synced_files(&root, &dir, &mut out).await.unwrap();
            }
        }

        let mut paths: Vec<&str> = out.iter().map(|f| f.relative_path.as_str()).collect();
        paths.sort();
        assert_eq!(
            paths,
            vec!["config/shared/difficulty.json", "defaultconfigs/create-server.toml"]
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}

