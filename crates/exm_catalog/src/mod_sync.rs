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

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::instance::InstanceManager;
use exm_core::model::sync::{SYNC_MANIFEST_FORMAT, is_allowed_shared_config_path};
use exm_core::model::{
    InstanceId, ModSource, NodeId, SyncDiffEntry, SyncManifest, SyncPlan, SyncPlanId, SyncSummary,
    TaskId, TaskOutcome, TaskStage,
};
use exm_net::net_job::{DownloadItem, NetJob};
use exm_core::task::EventSink;
use exm_core::store::sha256_hex_file;
use crate::content_store::ContentStore;
use crate::modrinth::ModrinthClient;

pub use exm_net::sync_manifest::{SYNC_MANIFEST_FILE, generate_sync_manifest};
const ROLLBACK_FILE: &str = ".sync-rollback.json";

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

/// Перевіряє, що шлях конфігу належить дозволеним «спільним правилам світу» (#25)
/// і не виходить за межі `base_dir` (`safe_join`).
fn resolve_allowed_config_path(base_dir: &Path, relative_path: &str) -> CoreResult<PathBuf> {
    let joined = safe_join(base_dir, Path::new(relative_path))?;
    if !is_allowed_shared_config_path(relative_path) {
        return Err(CoreError::SyncConflict(format!(
            "відхилено недозволений шлях спільного конфігу: {relative_path}"
        )));
    }
    Ok(joined)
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
        if rcfg
            .relative_path
            .replace('\\', "/")
            .split('/')
            .any(|seg| seg == "..")
        {
            return Err(CoreError::SyncConflict(format!(
                "відхилено шлях конфігу з `..`: {}",
                rcfg.relative_path
            )));
        }
        if !is_allowed_shared_config_path(&rcfg.relative_path) {
            continue;
        }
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
    p2p_host: Option<(&exm_net::p2p::GlobalP2pNode, [u8; 32])>,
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
                let dest = resolve_allowed_config_path(&game_dir, &remote.relative_path)?;
                if dest.is_file() {
                    let bkp = resolve_allowed_config_path(&backup_dir, &remote.relative_path)?;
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

                let actual = exm_core::store::sha256_hex_bytes(&bytes);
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
        if !is_allowed_shared_config_path(cfg_rel) {
            continue;
        }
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


use std::sync::Arc;
use async_trait::async_trait;
use tokio::sync::RwLock;
use exm_core::paths::AppPaths;
use exm_core::ports::ModSyncPort;
use exm_net::identity::load_friends;
use exm_net::NetHub;

/// Повна реалізація [`ModSyncPort`] (Фаза 3).
pub struct ModSyncService {
    hub: NetHub,
    plans: Arc<RwLock<HashMap<SyncPlanId, SyncPlan>>>,
}

impl Default for ModSyncService {
    fn default() -> Self {
        Self::new()
    }
}

impl ModSyncService {
    pub fn new() -> Self {
        let paths = AppPaths::discover().unwrap_or_else(|_| AppPaths::from_root(PathBuf::from(".")));
        Self::with_hub(NetHub::new(paths))
    }

    pub fn with_hub(hub: NetHub) -> Self {
        Self {
            hub,
            plans: Arc::new(RwLock::new(HashMap::new())),
        }
    }
}

#[async_trait]
impl ModSyncPort for ModSyncService {
    async fn compute_diff(
        &self,
        instance_id: InstanceId,
        host: NodeId,
        manifest: Option<SyncManifest>,
    ) -> CoreResult<SyncPlan> {
        let remote_manifest = match manifest {
            Some(m) => m,
            None => {
                // 1. Первинно — глобальна P2P/Relay мережа `iroh` (#18, #20)!
                let p2p_opt = self.hub.p2p.read().await.clone();
                let mut pub_opt = self.hub.peer_pubkeys.read().await.get(&host).copied();
                if pub_opt.is_none()
                    && let Ok(friends) = load_friends(&self.hub.paths.data_dir.join("friends.json")).await
                    && let Some(f) = friends.into_iter().find(|f| f.node_id == host)
                {
                    self.hub
                        .peer_pubkeys
                        .write()
                        .await
                        .insert(host.clone(), f.public_key);
                    pub_opt = Some(f.public_key);
                }

                let mut p2p_err: Option<CoreError> = None;
                let fetched_p2p = if let (Some(p2p), Some(pk)) = (p2p_opt, pub_opt) {
                    match p2p.fetch_manifest_from_peer(&pk).await {
                        Ok(m) => Some(m),
                        Err(e) => {
                            p2p_err = Some(e);
                            None
                        }
                    }
                } else {
                    None
                };

                if let Some(m) = fetched_p2p {
                    m
                } else if let Some(endpoint) =
                    self.hub.peer_endpoints.read().await.get(&host).cloned()
                {
                    // 2. Додатковий локальний LAN-фолбек
                    fetch_manifest_from_host(&endpoint).await?
                } else if let Some(err) = p2p_err {
                    return Err(err);
                } else {
                    return Err(CoreError::SyncConflict(
                        "Хост недоступний для отримання списку модів — переконайтеся, що друг онлайн і відкрив світ у вкладці «Друзі»."
                            .into(),
                    ));
                }
            }
        };

        let plan = compute_sync_diff(
            &self.hub.paths.instances_dir(),
            instance_id,
            host,
            &remote_manifest,
        )
        .await?;
        self.plans.write().await.insert(plan.id, plan.clone());
        Ok(plan)
    }

    async fn execute_sync(&self, plan_id: SyncPlanId) -> CoreResult<InstanceId> {
        let plan = self
            .plans
            .write()
            .await
            .remove(&plan_id)
            .ok_or_else(|| CoreError::NotFound("план синхронізації не знайдено".into()))?;
        let p2p_opt = self.hub.p2p.read().await.clone();
        let pub_opt = self.hub.peer_pubkeys.read().await.get(&plan.host).copied();
        let endpoint = self.hub.peer_endpoints.read().await.get(&plan.host).cloned();
        let sink = self.hub.sink.read().await.clone();
        let p2p_ref = match (p2p_opt.as_ref(), pub_opt) {
            (Some(p2p), Some(pk)) => Some((p2p, pk)),
            _ => None,
        };

        execute_sync_plan(
            &self.hub.paths.instances_dir(),
            &self.hub.paths.mod_store_dir(),
            &self.hub.http,
            &plan,
            p2p_ref,
            endpoint.as_deref(),
            sink.as_ref(),
        )
        .await
    }

    async fn rollback_sync(&self, instance_id: InstanceId) -> CoreResult<()> {
        rollback_sync(&self.hub.paths.instances_dir(), instance_id).await
    }

    async fn generate_manifest(&self, instance_id: InstanceId) -> CoreResult<(SyncManifest, String)> {
        generate_sync_manifest(&self.hub.paths.instances_dir(), instance_id).await
    }

    async fn attach_sink(&self, sink: EventSink) -> CoreResult<()> {
        *self.hub.sink.write().await = Some(sink);
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use exm_core::model::LoaderKind;
    use exm_core::contract::CreateInstanceRequest;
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

        let http = exm_net::net_job::build_http_client(std::time::Duration::from_secs(5))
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

    #[tokio::test]
    async fn shared_config_validation_blocks_denylist_and_traversal() {
        let root = std::env::temp_dir().join(format!("exm_sync_cfg_test_{}", Uuid::new_v4()));
        let instances = root.join("instances");
        let store = root.join("store/mods");
        let mgr = InstanceManager::new(instances.clone());

        let guest = mgr
            .create(CreateInstanceRequest {
                name: "Guest".into(),
                group: None,
                icon_key: None,
                minecraft_version: "1.21.4".into(),
                loader: Some((LoaderKind::Fabric, "0.16.10".into())),
            })
            .await
            .unwrap();

        let make_cfg = |rel: &str| exm_core::model::SyncedFile {
            relative_path: rel.into(),
            sha256: "0000000000000000000000000000000000000000000000000000000000000000".into(),
            size: 12,
        };

        // 1. compute_sync_diff пропускає denylist та шляхи поза allowlist, але лишає дозволені.
        let manifest_with_denylist = SyncManifest {
            format_version: SYNC_MANIFEST_FORMAT,
            instance_name: "Host".into(),
            generated_at: Utc::now(),
            minecraft_version: "1.21.4".into(),
            loader: LoaderKind::Fabric,
            loader_version: Some("0.16.10".into()),
            mods: Vec::new(),
            configs: vec![
                make_cfg("options.txt"),
                make_cfg("config/sodium-options.json"),
                make_cfg("config/other/personal.toml"),
                make_cfg("defaultconfigs/world-rules.toml"),
                make_cfg("config/shared/loot.json"),
            ],
            excluded_patterns: Vec::new(),
        };
        let plan = compute_sync_diff(
            &instances,
            guest.id,
            NodeId("host-node".into()),
            &manifest_with_denylist,
        )
        .await
        .unwrap();
        assert_eq!(plan.summary.configs_changed, 2);
        assert_eq!(plan.entries.len(), 2);

        // 2. compute_sync_diff відхиляє path traversal (`..`).
        let manifest_with_traversal = SyncManifest {
            configs: vec![make_cfg("config/shared/../../options.txt")],
            ..manifest_with_denylist
        };
        let err = compute_sync_diff(
            &instances,
            guest.id,
            NodeId("host-node".into()),
            &manifest_with_traversal,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains(".."));

        // 3. execute_sync_plan відхиляє denylist і traversal, навіть якщо їх передали напряму в SyncPlan.
        let http = exm_net::net_job::build_http_client(std::time::Duration::from_secs(5)).unwrap();
        for bad_path in [
            "options.txt",
            "config/sodium-options.json",
            "config/other/personal.toml",
            "../escape.txt",
        ] {
            let bad_plan = SyncPlan {
                id: SyncPlanId::new(),
                instance_id: guest.id,
                host: NodeId("host-node".into()),
                entries: vec![SyncDiffEntry::ConfigChanged {
                    remote: make_cfg(bad_path),
                }],
                summary: SyncSummary {
                    configs_changed: 1,
                    ..SyncSummary::default()
                },
            };
            assert!(
                execute_sync_plan(&instances, &store, &http, &bad_plan, None, None, None)
                    .await
                    .is_err(),
                "має відхиляти {bad_path}"
            );
        }

        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
