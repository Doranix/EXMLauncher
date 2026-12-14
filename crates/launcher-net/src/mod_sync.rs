//! Протокол синхронізації мод-бази (`Mod Sync`, Фаза 3):
//! - Генерація та валідація `instances/<id>/sync-manifest.json`;
//! - Обчислення diff (`Missing`, `Outdated`, `ExtraToDisable`, `ConfigChanged`);
//! - Гібридне виконання синхронізації (Modrinth/CurseForge CDN + хост-передача) із SHA-256;
//! - Знімок відкату (`.sync-rollback.json`) та повний `rollback_sync`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::{atomic, safe_join};
use launcher_core::instance::InstanceManager;
use launcher_core::model::sync::SYNC_MANIFEST_FORMAT;
use launcher_core::model::{
    InstanceId, LoaderKind, ModSide, ModSource, NodeId, SyncDiffEntry, SyncManifest, SyncPlan,
    SyncPlanId, SyncSummary, SyncedFile, SyncedMod, TaskId, TaskOutcome, TaskStage,
};
use launcher_core::net_job::{DownloadItem, NetJob};
use launcher_core::runtime::EventSink;
use launcher_core::store::sha256_hex_file;
use launcher_modplatform::content_store::ContentStore;
use launcher_modplatform::modrinth::ModrinthClient;

pub const SYNC_MANIFEST_FILE: &str = "sync-manifest.json";
const ROLLBACK_FILE: &str = ".sync-rollback.json";

/// Персональні файли, які ніколи не синхронізуються між гравцями.
const DEFAULT_EXCLUDED: &[&str] = &[
    "options.txt",
    "optionsof.txt",
    "optionsshaders.txt",
    "servers.dat",
    "servers.dat_old",
];

/// Директорії конфігів, які синхронізуються з хостом.
const SYNCED_CONFIG_DIRS: &[&str] = &["config", "kubejs", "defaultconfigs"];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RollbackRecord {
    created_at: chrono::DateTime<Utc>,
    /// Файли, які були вимкнені синхронізацією (треба повернути назад із `.disabled`).
    disabled_mods: Vec<String>,
    /// Файли, які були додані синхронізацією (при відкаті можна видалити).
    added_mods: Vec<String>,
    /// Попередні конфіги, збережені у `.sync-backup/`.
    backed_up_configs: Vec<String>,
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
                Some(launcher_core::model::ContentPlatform::Modrinth),
                Some(pid),
                Some(vid),
            ) => ModSource::Modrinth {
                project_id: pid,
                version_id: vid,
            },
            (
                Some(launcher_core::model::ContentPlatform::CurseForge),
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

    // Скануємо синхронізовані конфіги (`config/`, `kubejs/`, `defaultconfigs/`).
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
        excluded_patterns: DEFAULT_EXCLUDED.iter().map(|s| (*s).to_owned()).collect(),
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
                if DEFAULT_EXCLUDED.iter().any(|ex| rel_str.ends_with(ex)) {
                    continue;
                }
                let size = entry.metadata().await.map(|m| m.len()).unwrap_or(0);
                // Пропускаємо величезні бінарні кеші всередині config/ (> 5 МБ).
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

/// Обчислює детальний diff між локальним інстансом та `remote` маніфестом хоста.
pub async fn compute_sync_diff(
    instances_dir: &Path,
    instance_id: InstanceId,
    host: NodeId,
    remote: &SyncManifest,
) -> CoreResult<SyncPlan> {
    if remote.format_version > SYNC_MANIFEST_FORMAT {
        return Err(CoreError::SyncConflict(format!(
            "непідтримувана версія sync-manifest: v{} (підтримується до v{SYNC_MANIFEST_FORMAT})",
            remote.format_version
        )));
    }

    let mgr = InstanceManager::new(instances_dir.to_path_buf());
    let cfg = mgr.load(instance_id).await?;
    let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);
    let mods_dir = game_dir.join("mods");

    // Локальні увімкнені моди: file_name -> sha256.
    let mut local_by_sha: HashMap<String, String> = HashMap::new();
    let mut local_by_name: HashMap<String, String> = HashMap::new();

    if let Ok(mut rd) = tokio::fs::read_dir(&mods_dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".jar") {
                continue;
            }
            if let Ok(sha) = sha256_hex_file(&entry.path()).await {
                local_by_sha.insert(sha.clone(), name.clone());
                local_by_name.insert(name, sha);
            }
        }
    }

    let mut entries = Vec::new();
    let mut summary = SyncSummary::default();
    let mut matched_local_names: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    for rmod in &remote.mods {
        if let Some(local_name) = local_by_sha.get(&rmod.sha256) {
            matched_local_names.insert(local_name.clone());
            continue;
        }
        if let Some(_old_sha) = local_by_name.get(&rmod.file_name) {
            matched_local_names.insert(rmod.file_name.clone());
            summary.to_update += 1;
            summary.download_bytes += rmod.size;
            entries.push(SyncDiffEntry::Outdated {
                local_file: rmod.file_name.clone(),
                remote: rmod.clone(),
            });
        } else {
            summary.to_add += 1;
            summary.download_bytes += rmod.size;
            entries.push(SyncDiffEntry::Missing {
                remote: rmod.clone(),
            });
        }
    }

    for local_name in local_by_name.keys() {
        if !matched_local_names.contains(local_name) {
            summary.to_disable += 1;
            entries.push(SyncDiffEntry::ExtraToDisable {
                local_file: local_name.clone(),
            });
        }
    }

    for rcfg in &remote.configs {
        let local_path = safe_join(&game_dir, Path::new(&rcfg.relative_path))?;
        let matches = match sha256_hex_file(&local_path).await {
            Ok(sha) => sha.eq_ignore_ascii_case(&rcfg.sha256),
            Err(_) => false,
        };
        if !matches {
            summary.configs_changed += 1;
            summary.download_bytes += rcfg.size;
            entries.push(SyncDiffEntry::ConfigChanged {
                remote: rcfg.clone(),
            });
        }
    }

    Ok(SyncPlan {
        id: SyncPlanId::new(),
        instance_id,
        host,
        entries,
        summary,
    })
}

/// Застосовує обчислений [`SyncPlan`]: створює знімок відкату, вимикає зайві моди,
/// завантажує публічні з CDN Modrinth і кастомні/конфіги з вузла хоста (з перевіркою SHA-256).
#[allow(clippy::too_many_arguments)]
pub async fn execute_sync_plan(
    instances_dir: &Path,
    mod_store_dir: &Path,
    http: &reqwest::Client,
    plan: &SyncPlan,
    p2p_host: Option<(&crate::p2p::GlobalP2pNode, [u8; 32])>,
    host_endpoint: Option<&str>,
    sink: Option<&EventSink>,
) -> CoreResult<InstanceId> {
    let mgr = InstanceManager::new(instances_dir.to_path_buf());
    let cfg = mgr.load(plan.instance_id).await?;
    let inst_dir = mgr.instance_dir(plan.instance_id);
    let game_dir = inst_dir.join(&cfg.game_dir_name);
    let mods_dir = game_dir.join("mods");
    let backup_dir = inst_dir.join(".sync-backup");
    tokio::fs::create_dir_all(&mods_dir)
        .await
        .map_err(|e| CoreError::io(&mods_dir, e))?;

    let task_id = TaskId::new();
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Синхронізація модів «{}»", cfg.name),
            instance_id: Some(plan.instance_id),
        })
        .await;
    }

    let mut rollback = RollbackRecord {
        created_at: Utc::now(),
        disabled_mods: Vec::new(),
        added_mods: Vec::new(),
        backed_up_configs: Vec::new(),
    };

    let content_store = ContentStore::new(mod_store_dir.to_path_buf());
    let mr = ModrinthClient::new(http.clone());
    let mut cdn_downloads = Vec::new();
    let mut host_fetches: Vec<(String, PathBuf, String)> = Vec::new();

    for entry in &plan.entries {
        match entry {
            SyncDiffEntry::ExtraToDisable { local_file } => {
                let src = safe_join(&mods_dir, Path::new(local_file))?;
                let dst = safe_join(&mods_dir, Path::new(&format!("{local_file}.disabled")))?;
                if src.is_file() {
                    tokio::fs::rename(&src, &dst)
                        .await
                        .map_err(|e| CoreError::io(&src, e))?;
                    rollback.disabled_mods.push(local_file.clone());
                }
            }
            SyncDiffEntry::Missing { remote } | SyncDiffEntry::Outdated { remote, .. } => {
                // Якщо мод уже є у локальній мод-базі за SHA-256 — беремо миттєво через hardlink!
                if content_store
                    .link_to_dir(&remote.sha256, &remote.file_name, &mods_dir)
                    .await
                    .is_ok()
                {
                    rollback.added_mods.push(remote.file_name.clone());
                    continue;
                }

                let dest = safe_join(&mods_dir, Path::new(&remote.file_name))?;
                let mut queued_cdn = false;
                if let ModSource::Modrinth { version_id, .. } = &remote.source
                    && let Ok(ver) = mr.get_version(version_id).await
                    && let Some(file) = ver.primary_file()
                {
                    cdn_downloads.push(DownloadItem {
                        url: file.url.clone(),
                        dest: dest.clone(),
                        sha1: file.hashes.get("sha1").cloned(),
                        sha256: Some(remote.sha256.clone()),
                        size: Some(remote.size),
                    });
                    queued_cdn = true;
                }

                if !queued_cdn {
                    host_fetches.push((
                        format!("mods/{}", remote.file_name),
                        dest,
                        remote.sha256.clone(),
                    ));
                }
                rollback.added_mods.push(remote.file_name.clone());
            }
            SyncDiffEntry::ConfigChanged { remote } => {
                let dest = safe_join(&game_dir, Path::new(&remote.relative_path))?;
                if dest.is_file() {
                    let bkp = safe_join(&backup_dir, Path::new(&remote.relative_path))?;
                    if let Some(parent) = bkp.parent() {
                        let _ = tokio::fs::create_dir_all(parent).await;
                    }
                    let _ = tokio::fs::copy(&dest, &bkp).await;
                    rollback.backed_up_configs.push(remote.relative_path.clone());
                }
                host_fetches.push((remote.relative_path.clone(), dest, remote.sha256.clone()));
            }
        }
    }

    let sync_res: CoreResult<()> = async {
        if !cdn_downloads.is_empty() {
            NetJob::new(cdn_downloads)
                .execute_with_progress(
                    http,
                    task_id,
                    TaskStage::Syncing,
                    sink,
                    CancellationToken::new(),
                )
                .await?;
        }

        if !host_fetches.is_empty() {
            for (rel_path, dest, expected_sha256) in host_fetches {
                let bytes = if let Some((p2p, pub_key)) = p2p_host {
                    match p2p.fetch_file_from_peer(&pub_key, &rel_path).await {
                        Ok(b) => b,
                        Err(p2p_err) => {
                            if let Some(endpoint) = host_endpoint {
                                fetch_file_from_host(endpoint, &rel_path).await?
                            } else {
                                return Err(p2p_err);
                            }
                        }
                    }
                } else if let Some(endpoint) = host_endpoint {
                    fetch_file_from_host(endpoint, &rel_path).await?
                } else {
                    return Err(CoreError::SyncConflict(
                        "Потрібні кастомні моди/конфіги з хоста, але вузол хоста недоступний через P2P.".into(),
                    ));
                };

                let actual = launcher_core::store::sha256_hex_bytes(&bytes);
                if !actual.eq_ignore_ascii_case(&expected_sha256) {
                    return Err(CoreError::HashMismatch {
                        path: dest,
                        expected: expected_sha256,
                        actual,
                    });
                }
                atomic::write_bytes(&dest, &bytes).await?;
            }
        }

        atomic::write_json(&inst_dir.join(ROLLBACK_FILE), &rollback).await?;
        Ok(())
    }
    .await;

    if let Some(s) = sink {
        let outcome = match &sync_res {
            Ok(()) => TaskOutcome::Succeeded,
            Err(CoreError::Cancelled) => TaskOutcome::Cancelled,
            Err(err) => TaskOutcome::Failed {
                message: err.to_string(),
            },
        };
        s.emit(CoreEvent::TaskFinished { task_id, outcome }).await;
    }

    sync_res?;
    Ok(plan.instance_id)
}

/// Відкатує останню синхронізацію інстансу (відновлює вимкнені моди та конфіги).
pub async fn rollback_sync(instances_dir: &Path, instance_id: InstanceId) -> CoreResult<()> {
    let mgr = InstanceManager::new(instances_dir.to_path_buf());
    let cfg = mgr.load(instance_id).await?;
    let inst_dir = mgr.instance_dir(instance_id);
    let game_dir = inst_dir.join(&cfg.game_dir_name);
    let mods_dir = game_dir.join("mods");
    let backup_dir = inst_dir.join(".sync-backup");
    let rb_path = inst_dir.join(ROLLBACK_FILE);

    let raw = tokio::fs::read_to_string(&rb_path)
        .await
        .map_err(|_| CoreError::NotFound("немає знімка відкату для цього інстансу".into()))?;
    let record: RollbackRecord = serde_json::from_str(&raw)?;

    for added in &record.added_mods {
        if let Ok(p) = safe_join(&mods_dir, Path::new(added))
            && p.is_file()
        {
            let _ = tokio::fs::remove_file(p).await;
        }
    }

    for disabled in &record.disabled_mods {
        let dis_path = safe_join(&mods_dir, Path::new(&format!("{disabled}.disabled")))?;
        let orig_path = safe_join(&mods_dir, Path::new(disabled))?;
        if dis_path.is_file() {
            let _ = tokio::fs::rename(dis_path, orig_path).await;
        }
    }

    for cfg_rel in &record.backed_up_configs {
        let bkp = safe_join(&backup_dir, Path::new(cfg_rel))?;
        let dst = safe_join(&game_dir, Path::new(cfg_rel))?;
        if bkp.is_file() {
            let _ = tokio::fs::copy(&bkp, &dst).await;
        }
    }

    let _ = tokio::fs::remove_file(&rb_path).await;
    let _ = tokio::fs::remove_dir_all(&backup_dir).await;
    Ok(())
}

/// Завантажує `sync-manifest.json` напряму з хост-тунелю (протокол префікс `0x02`).
pub async fn fetch_manifest_from_host(endpoint: &str) -> CoreResult<SyncManifest> {
    let mut stream = TcpStream::connect(endpoint)
        .await
        .map_err(|e| CoreError::TunnelFailed(format!("підключення до хоста {endpoint}: {e}")))?;
    stream
        .write_all(&[0x02])
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;

    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > 16 * 1024 * 1024 {
        return Err(CoreError::InvalidManifest("маніфест занадто великий".into()));
    }
    let mut buf = vec![0u8; len];
    stream
        .read_exact(&mut buf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    Ok(serde_json::from_slice(&buf)?)
}

/// Завантажує конкретний файл моду/конфігу з вузла хоста (протокол префікс `0x03`).
pub async fn fetch_file_from_host(endpoint: &str, rel_path: &str) -> CoreResult<Vec<u8>> {
    let mut stream = TcpStream::connect(endpoint)
        .await
        .map_err(|e| CoreError::TunnelFailed(format!("хост {endpoint}: {e}")))?;
    let path_bytes = rel_path.as_bytes();
    let path_len = u16::try_from(path_bytes.len())
        .map_err(|_| CoreError::InvalidConfig("занадто довгий шлях".into()))?;

    stream
        .write_all(&[0x03])
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    stream
        .write_all(&path_len.to_be_bytes())
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    stream
        .write_all(path_bytes)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;

    let mut status = [0u8; 1];
    stream
        .read_exact(&mut status)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    if status[0] != 0 {
        return Err(CoreError::NotFound(format!("хост не має файлу {rel_path}")));
    }

    let mut len_buf = [0u8; 8];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    let len = u64::from_be_bytes(len_buf) as usize;
    if len > 128 * 1024 * 1024 {
        return Err(CoreError::SyncConflict("файл від хоста перевищує 128 МБ".into()));
    }
    let mut data = vec![0u8; len];
    stream
        .read_exact(&mut data)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::contract::CreateInstanceRequest;
    use uuid::Uuid;

    #[tokio::test]
    async fn generate_manifest_compute_diff_and_rollback() {
        let root = std::env::temp_dir().join(format!("exm_sync_test_{}", Uuid::new_v4()));
        let instances = root.join("instances");
        let store = root.join("store/mods");
        let mgr = InstanceManager::new(instances.clone());

        let host_inst = mgr
            .create(CreateInstanceRequest {
                name: "Host".into(),
                group: None,
                icon_key: None,
                minecraft_version: "1.21.4".into(),
                loader: Some((LoaderKind::Fabric, "0.16.10".into())),
            })
            .await
            .unwrap();
        let guest_inst = mgr
            .create(CreateInstanceRequest {
                name: "Guest".into(),
                group: None,
                icon_key: None,
                minecraft_version: "1.21.4".into(),
                loader: Some((LoaderKind::Fabric, "0.16.10".into())),
            })
            .await
            .unwrap();

        let host_mod = mgr.instance_dir(host_inst.id).join("minecraft/mods/shared.jar");
        tokio::fs::write(&host_mod, b"mod-a-bytes").await.unwrap();
        let guest_extra = mgr.instance_dir(guest_inst.id).join("minecraft/mods/extra.jar");
        tokio::fs::write(&guest_extra, b"guest-only").await.unwrap();

        // Попередньо покладемо shared.jar у локальну мод-базу, щоб тест пройшов офлайн.
        let cs = ContentStore::new(store.clone());
        cs.ingest_file(&host_mod, "shared.jar".into(), None, None)
            .await
            .unwrap();

        let (manifest, _sha) = generate_sync_manifest(&instances, host_inst.id)
            .await
            .unwrap();
        assert_eq!(manifest.mods.len(), 1);

        let plan = compute_sync_diff(
            &instances,
            guest_inst.id,
            NodeId("host-node".into()),
            &manifest,
        )
            .await
            .unwrap();
        assert_eq!(plan.summary.to_add, 1);
        assert_eq!(plan.summary.to_disable, 1);

        let http = launcher_core::net_job::build_http_client(std::time::Duration::from_secs(5))
            .unwrap();
        execute_sync_plan(&instances, &store, &http, &plan, None, None, None)
            .await
            .unwrap();

        assert!(mgr.instance_dir(guest_inst.id).join("minecraft/mods/shared.jar").is_file());
        assert!(mgr.instance_dir(guest_inst.id).join("minecraft/mods/extra.jar.disabled").is_file());

        rollback_sync(&instances, guest_inst.id).await.unwrap();
        assert!(!mgr.instance_dir(guest_inst.id).join("minecraft/mods/shared.jar").is_file());
        assert!(mgr.instance_dir(guest_inst.id).join("minecraft/mods/extra.jar").is_file());

        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
