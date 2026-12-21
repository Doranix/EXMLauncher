//! Реалізація [`ModPlatformPort`] (пошук, модпаки, перехоплювач завантажень, оновлення й відкат модів).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{Mutex, RwLock};

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::instance::InstanceManager;
use exm_core::model::{
    ArtifactDestination, ArtifactId, ArtifactKind, ContentPlatform, ContentQuery, ContentSearchHit,
    InstanceId, InstanceSuggestion, InterceptedArtifact, ModSource, ModUpdateInfo, StoredMod,
    TaskId, TaskOutcome, TaskStage,
};
use exm_net::net_job::{DownloadItem, NetJob, build_http_client};
use exm_core::paths::AppPaths;
use exm_core::ports::ModPlatformPort;
use exm_core::task::EventSink;
use exm_core::task::TaskRegistry;

use crate::content_store::{ContentStore, write_packwiz_index};
use crate::curseforge::CurseForgeClient;
use crate::instance_watcher::{ActiveInstanceWatcherHandle, start_instance_watcher};
use crate::interceptor::{DownloadWatcherHandle, resolve_artifact, start_download_watcher};
use crate::modpack;
use crate::modrinth::ModrinthClient;
use crate::opt_pack::{optimization_slots_for, slot_has_conflict_or_present};
use crate::providers;

/// Знімок модів перед масовим оновленням (для 1-клік відкоту).

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ModsSnapshot {
    created_at: chrono::DateTime<chrono::Utc>,
    entries: Vec<ModsSnapshotEntry>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ModsSnapshotEntry {
    file_name: String,
    sha256: String,
    enabled: bool,
}

/// Повна реалізація [`ModPlatformPort`] (Фаза 2).
pub struct ModPlatformService {
    pub(crate) paths: AppPaths,
    pub(crate) http: reqwest::Client,
    pub(crate) store: ContentStore,
    pub(crate) cf_api_key: Arc<RwLock<Option<String>>>,
    watched_dirs: Arc<RwLock<Vec<PathBuf>>>,
    interceptor_enabled: Arc<AtomicBool>,
    pending: Arc<RwLock<HashMap<ArtifactId, InterceptedArtifact>>>,
    dismissed_hashes: Arc<RwLock<HashSet<String>>>,
    pub(crate) sink: Arc<RwLock<Option<EventSink>>>,
    pub(crate) tasks: Arc<RwLock<TaskRegistry>>,
    watcher: Arc<Mutex<Option<DownloadWatcherHandle>>>,
    instance_watcher: Arc<Mutex<Option<ActiveInstanceWatcherHandle>>>,
}

impl Default for ModPlatformService {
    fn default() -> Self {
        Self::new()
    }
}

impl ModPlatformService {
    pub fn new() -> Self {
        let paths = AppPaths::discover().unwrap_or_else(|_| AppPaths::from_root(PathBuf::from(".")));
        Self::with_paths(paths)
    }

    pub fn with_paths(paths: AppPaths) -> Self {
        let http = build_http_client(Duration::from_secs(15))
            .unwrap_or_else(|_| reqwest::Client::new());
        let store = ContentStore::new(paths.mod_store_dir());

        let dismissed_path = paths.cache_dir().join("dismissed_artifacts.json");
        let dismissed_initial: HashSet<String> = std::fs::read_to_string(&dismissed_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        Self {
            paths,
            http,
            store,
            cf_api_key: Arc::new(RwLock::new(None)),
            watched_dirs: Arc::new(RwLock::new(Vec::new())),
            interceptor_enabled: Arc::new(AtomicBool::new(true)),
            pending: Arc::new(RwLock::new(HashMap::new())),
            dismissed_hashes: Arc::new(RwLock::new(dismissed_initial)),
            sink: Arc::new(RwLock::new(None)),
            tasks: Arc::new(RwLock::new(TaskRegistry::new())),
            watcher: Arc::new(Mutex::new(None)),
            instance_watcher: Arc::new(Mutex::new(None)),
        }
    }

    async fn restart_watcher_if_ready(&self) {
        let sink_opt = self.sink.read().await.clone();
        let Some(sink) = sink_opt else {
            return;
        };
        let extra = self.watched_dirs.read().await.clone();
        let handle = start_download_watcher(
            extra,
            self.paths.instances_dir(),
            self.http.clone(),
            Arc::clone(&self.cf_api_key),
            Arc::clone(&self.interceptor_enabled),
            Arc::clone(&self.dismissed_hashes),
            Arc::clone(&self.pending),
            sink,
        );
        match handle {
            Ok(h) => {
                *self.watcher.lock().await = Some(h);
            }
            Err(err) => {
                tracing::warn!(%err, "не вдалося запустити Smart Download Watcher");
            }
        }
    }

    async fn save_dismissed(&self) {
        let set = self.dismissed_hashes.read().await.clone();
        let path = self.paths.cache_dir().join("dismissed_artifacts.json");
        let _ = atomic::write_json(&path, &set).await;
    }
}

#[async_trait]
impl ModPlatformPort for ModPlatformService {
    async fn search_content(&self, query: ContentQuery) -> CoreResult<(Vec<ContentSearchHit>, u32)> {
        match query.platform {
            ContentPlatform::Modrinth | ContentPlatform::Unknown => {
                ModrinthClient::new(self.http.clone()).search(&query).await
            }
            ContentPlatform::CurseForge => {
                let key = self.cf_api_key.read().await.clone();
                CurseForgeClient::new(self.http.clone())
                    .search(key.as_deref(), &query)
                    .await
            }
            ContentPlatform::Ftb => providers::search_ftb(&self.http, &query).await,
            ContentPlatform::GitHub => providers::search_github(&self.http, &query).await,
            ContentPlatform::Hangar => providers::search_hangar(&self.http, &query).await,
        }
    }

    async fn install_content(
        &self,
        instance_id: InstanceId,
        platform: ContentPlatform,
        project_id: String,
        version_id: Option<String>,
    ) -> CoreResult<()> {
        let sink = self.sink.read().await.clone();
        match platform {
            ContentPlatform::Modrinth | ContentPlatform::Unknown => {
                self.install_modrinth_with_deps(instance_id, project_id, version_id)
                    .await
            }
            ContentPlatform::CurseForge => {
                self.install_curseforge_with_deps(instance_id, project_id, version_id)
                    .await
            }
            ContentPlatform::Ftb => {
                let _ = providers::install_ftb_pack(
                    &self.http,
                    &self.paths,
                    &project_id,
                    sink.as_ref(),
                )
                .await?;
                Ok(())
            }
            ContentPlatform::GitHub => {
                providers::install_github_release(
                    &self.http,
                    &self.paths,
                    &self.store,
                    instance_id,
                    &project_id,
                    sink.as_ref(),
                )
                .await
            }
            ContentPlatform::Hangar => {
                providers::install_hangar_plugin(
                    &self.http,
                    &self.paths,
                    &self.store,
                    instance_id,
                    &project_id,
                    sink.as_ref(),
                )
                .await
            }
        }
    }

    async fn toggle_instance_mod(
        &self,
        instance_id: InstanceId,
        file_name: String,
        enabled: bool,
    ) -> CoreResult<()> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let mods_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name).join("mods");

        let current_path = safe_join(&mods_dir, Path::new(&file_name))?;
        let base_name = file_name.strip_suffix(".disabled").unwrap_or(&file_name);
        let target_name = if enabled {
            base_name.to_owned()
        } else {
            format!("{base_name}.disabled")
        };
        let target_path = safe_join(&mods_dir, Path::new(&target_name))?;

        if current_path == target_path {
            return Ok(());
        }
        tokio::fs::rename(&current_path, &target_path)
            .await
            .map_err(|e| CoreError::io(&current_path, e))
    }

    async fn remove_instance_mod(
        &self,
        instance_id: InstanceId,
        file_name: String,
    ) -> CoreResult<()> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let mods_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name).join("mods");
        let target = safe_join(&mods_dir, Path::new(&file_name))?;
        if target.is_file() {
            tokio::fs::remove_file(&target)
                .await
                .map_err(|e| CoreError::io(&target, e))?;
        }
        // Видаляємо відповідний `.index/*.pw.toml`, якщо знайдеться.
        let base_name = file_name.strip_suffix(".disabled").unwrap_or(&file_name);
        let index_dir = mods_dir.join(".index");
        if let Ok(mut rd) = tokio::fs::read_dir(&index_dir).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                if let Ok(raw) = tokio::fs::read_to_string(entry.path()).await
                    && raw.contains(&format!("filename = \"{base_name}\""))
                {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
        Ok(())
    }

    async fn install_stored_mod(
        &self,
        sha256: String,
        instance_id: InstanceId,
    ) -> CoreResult<()> {
        let Some(stored) = self.store.get(&sha256).await? else {
            return Err(CoreError::NotFound(format!(
                "мод {sha256} не знайдено у локальній мод-базі"
            )));
        };
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let mods_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name).join("mods");
        self.store
            .link_to_dir(&stored.sha256, &stored.file_name, &mods_dir)
            .await?;
        let slug = stored
            .metadata
            .as_ref()
            .and_then(|m| m.slug.clone())
            .unwrap_or_else(|| stored.file_name.trim_end_matches(".jar").to_owned());
        let title = stored
            .metadata
            .as_ref()
            .map(|m| m.title.clone())
            .unwrap_or_else(|| stored.file_name.clone());
        let _ = write_packwiz_index(
            &mods_dir,
            &slug,
            &title,
            &stored.file_name,
            None,
            &stored.sha256,
            stored.source.as_ref(),
        )
        .await;
        Ok(())
    }

    async fn refresh_mod_library(&self) -> CoreResult<Vec<StoredMod>> {
        self.store.list_with_usage(&self.paths.instances_dir()).await
    }

    async fn import_modpack(&self, path: PathBuf) -> CoreResult<InstanceId> {
        let cf_key = self.cf_api_key.read().await.clone();
        let sink = self.sink.read().await.clone();
        modpack::import_modpack(
            &path,
            &self.paths.instances_dir(),
            &self.http,
            cf_key.as_deref(),
            sink.as_ref(),
        )
        .await
    }

    async fn export_modpack(
        &self,
        instance_id: InstanceId,
        dest: PathBuf,
        platform: ContentPlatform,
    ) -> CoreResult<()> {
        modpack::export_modpack(&self.paths.instances_dir(), instance_id, &dest, platform).await
    }

    async fn resolve_download_artifact(
        &self,
        path: PathBuf,
    ) -> CoreResult<(InterceptedArtifact, Vec<InstanceSuggestion>)> {
        let cf_key = self.cf_api_key.read().await.clone();
        let (artifact, suggestions) = resolve_artifact(
            &path,
            &self.paths.instances_dir(),
            &self.http,
            cf_key.as_deref(),
        )
        .await?;
        self.pending
            .write()
            .await
            .insert(artifact.id, artifact.clone());
        Ok((artifact, suggestions))
    }

    async fn apply_intercepted_artifact(
        &self,
        artifact_id: ArtifactId,
        destination: ArtifactDestination,
        delete_source: bool,
    ) -> CoreResult<()> {
        let artifact = self
            .pending
            .write()
            .await
            .remove(&artifact_id)
            .ok_or_else(|| CoreError::NotFound("артефакт уже оброблено або не знайдено".into()))?;

        match destination {
            ArtifactDestination::NewInstance { .. } => {
                let _ = self.import_modpack(artifact.file_path.clone()).await?;
            }
            ArtifactDestination::LocalLibrary => {
                let source = artifact_to_mod_source(&artifact);
                self.store
                    .ingest_file(
                        &artifact.file_path,
                        artifact.file_name.clone(),
                        artifact.metadata.clone(),
                        source,
                    )
                    .await?;
            }
            ArtifactDestination::Instance { instance_id } => {
                let mgr = InstanceManager::new(self.paths.instances_dir());
                let cfg = mgr.load(instance_id).await?;
                let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);

                let sub_dir = match artifact.kind {
                    ArtifactKind::ResourcePack => "resourcepacks",
                    ArtifactKind::ShaderPack => "shaderpacks",
                    _ => "mods",
                };
                let target_dir = game_dir.join(sub_dir);

                if sub_dir == "mods" {
                    let source = artifact_to_mod_source(&artifact);
                    let stored = self
                        .store
                        .ingest_file(
                            &artifact.file_path,
                            artifact.file_name.clone(),
                            artifact.metadata.clone(),
                            source.clone(),
                        )
                        .await?;
                    self.store
                        .link_to_dir(&stored.sha256, &artifact.file_name, &target_dir)
                        .await?;
                    let slug = artifact
                        .metadata
                        .as_ref()
                        .and_then(|m| m.slug.clone())
                        .unwrap_or_else(|| {
                            artifact.file_name.trim_end_matches(".jar").to_owned()
                        });
                    let title = artifact
                        .metadata
                        .as_ref()
                        .map(|m| m.title.clone())
                        .unwrap_or_else(|| artifact.file_name.clone());
                    let _ = write_packwiz_index(
                        &target_dir,
                        &slug,
                        &title,
                        &artifact.file_name,
                        artifact.origin.host_url.as_deref(),
                        &stored.sha256,
                        source.as_ref(),
                    )
                    .await;
                } else {
                    tokio::fs::create_dir_all(&target_dir)
                        .await
                        .map_err(|e| CoreError::io(&target_dir, e))?;
                    let dest = safe_join(&target_dir, Path::new(&artifact.file_name))?;
                    tokio::fs::copy(&artifact.file_path, &dest)
                        .await
                        .map_err(|e| CoreError::io(&dest, e))?;
                }
            }
        }

        if delete_source && artifact.file_path.is_file() {
            let _ = tokio::fs::remove_file(&artifact.file_path).await;
        }

        Ok(())
    }

    async fn dismiss_intercepted_artifact(
        &self,
        artifact_id: ArtifactId,
        remember: bool,
    ) -> CoreResult<()> {
        if let Some(artifact) = self.pending.write().await.remove(&artifact_id)
            && remember
            && let Some(sha) = artifact.hashes.sha256
        {
            self.dismissed_hashes.write().await.insert(sha);
            self.save_dismissed().await;
        }
        Ok(())
    }

    async fn set_interceptor_enabled(&self, enabled: bool) -> CoreResult<()> {
        self.interceptor_enabled.store(enabled, Ordering::Relaxed);
        Ok(())
    }

    async fn configure(
        &self,
        curseforge_api_key: Option<String>,
        watched_dirs: Vec<PathBuf>,
        interceptor_enabled: bool,
    ) -> CoreResult<()> {
        *self.cf_api_key.write().await = curseforge_api_key;
        *self.watched_dirs.write().await = watched_dirs;
        self.interceptor_enabled
            .store(interceptor_enabled, Ordering::Relaxed);
        self.restart_watcher_if_ready().await;
        Ok(())
    }

    async fn attach_sink(&self, sink: EventSink) -> CoreResult<()> {
        *self.sink.write().await = Some(sink);
        self.restart_watcher_if_ready().await;
        Ok(())
    }

    async fn attach_tasks(&self, tasks: TaskRegistry) -> CoreResult<()> {
        *self.tasks.write().await = tasks;
        Ok(())
    }

    async fn install_online_modpack(
        &self,
        platform: ContentPlatform,
        project_id: String,
        version_id: Option<String>,
        title: Option<String>,
    ) -> CoreResult<InstanceId> {
        let sink = self.sink.read().await.clone();
        let tasks = self.tasks.read().await.clone();
        let pack_label = title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&project_id)
            .to_owned();

        match platform {
            ContentPlatform::Ftb => {
                providers::install_ftb_pack(
                    &self.http,
                    &self.paths,
                    &project_id,
                    sink.as_ref(),
                )
                .await
            }
            ContentPlatform::Modrinth | ContentPlatform::Unknown => {
                let mr = ModrinthClient::new(self.http.clone());
                let task_id = TaskId::new();
                let cancel = tasks.register(task_id);
                if let Some(s) = &sink {
                    s.emit(CoreEvent::TaskStarted {
                        task_id,
                        title: format!("Завантаження модпаку «{pack_label}»"),
                        instance_id: None,
                    })
                    .await;
                }

                let dl_res: CoreResult<PathBuf> = async {
                    let ver = if let Some(vid) = version_id {
                        mr.get_version(&vid).await?
                    } else {
                        let list = mr.get_project_versions(&project_id, None, None).await?;
                        list.into_iter().next().ok_or_else(|| {
                            CoreError::NotFound(format!(
                                "Не знайдено жодної версії модпаку «{pack_label}» на Modrinth"
                            ))
                        })?
                    };
                    let file = ver.primary_file().ok_or_else(|| {
                        CoreError::NotFound(format!(
                            "У версії модпаку «{pack_label}» відсутній .mrpack файл"
                        ))
                    })?;
                    let cache_dir = self.paths.cache_dir().join("modpacks");
                    tokio::fs::create_dir_all(&cache_dir)
                        .await
                        .map_err(|e| CoreError::io(&cache_dir, e))?;
                    let dest = safe_join(&cache_dir, Path::new(&file.filename))?;
                    NetJob::new(vec![DownloadItem {
                        url: file.url.clone(),
                        dest: dest.clone(),
                        sha1: file.hashes.get("sha1").cloned(),
                        sha256: file.hashes.get("sha256").cloned(),
                        size: (file.size > 0).then_some(file.size),
                    }])
                    .execute_with_progress(
                        &self.http,
                        task_id,
                        TaskStage::Downloading,
                        sink.as_ref(),
                        cancel,
                    )
                    .await?;
                    Ok(dest)
                }
                .await;

                tasks.unregister(task_id);
                if let Some(s) = &sink {
                    let outcome = match &dl_res {
                        Ok(_) => TaskOutcome::Succeeded,
                        Err(CoreError::Cancelled) => TaskOutcome::Cancelled,
                        Err(err) => TaskOutcome::Failed {
                            message: err.to_string(),
                        },
                    };
                    s.emit(CoreEvent::TaskFinished { task_id, outcome }).await;
                }

                let pack_path = dl_res?;
                self.import_modpack(pack_path).await
            }
            ContentPlatform::CurseForge => {
                let mod_id: u64 = project_id.parse().map_err(|_| {
                    CoreError::InvalidConfig(format!("Некоректний ID модпаку CurseForge: {project_id}"))
                })?;
                let api_key = self.cf_api_key.read().await.clone();
                let cf = CurseForgeClient::new(self.http.clone());
                let task_id = TaskId::new();
                let cancel = tasks.register(task_id);
                if let Some(s) = &sink {
                    s.emit(CoreEvent::TaskStarted {
                        task_id,
                        title: format!("Завантаження модпаку «{pack_label}»"),
                        instance_id: None,
                    })
                    .await;
                }

                let dl_res: CoreResult<PathBuf> = async {
                    let file = if let Some(fid) = version_id.and_then(|v| v.parse::<u64>().ok()) {
                        cf.get_file(api_key.as_deref(), mod_id, fid).await?
                    } else {
                        let files = cf.get_mod_files(api_key.as_deref(), mod_id, None, None).await?;
                        files.into_iter().next().ok_or_else(|| {
                            CoreError::NotFound(format!(
                                "Не знайдено файлу модпаку «{pack_label}» на CurseForge"
                            ))
                        })?
                    };
                    let url = file.download_url.clone().ok_or_else(|| {
                        CoreError::LaunchFailed(format!(
                            "Автор модпаку «{pack_label}» заблокував пряме API-завантаження на CurseForge — завантажте .zip у браузері, і Smart Download Watcher підхопить його автоматично"
                        ))
                    })?;
                    let cache_dir = self.paths.cache_dir().join("modpacks");
                    tokio::fs::create_dir_all(&cache_dir)
                        .await
                        .map_err(|e| CoreError::io(&cache_dir, e))?;
                    let dest = safe_join(&cache_dir, Path::new(&file.file_name))?;
                    NetJob::new(vec![DownloadItem {
                        url,
                        dest: dest.clone(),
                        sha1: file.sha1().map(str::to_owned),
                        sha256: None,
                        size: (file.file_length > 0).then_some(file.file_length),
                    }])
                    .execute_with_progress(
                        &self.http,
                        task_id,
                        TaskStage::Downloading,
                        sink.as_ref(),
                        cancel,
                    )
                    .await?;
                    Ok(dest)
                }
                .await;

                tasks.unregister(task_id);
                if let Some(s) = &sink {
                    let outcome = match &dl_res {
                        Ok(_) => TaskOutcome::Succeeded,
                        Err(CoreError::Cancelled) => TaskOutcome::Cancelled,
                        Err(err) => TaskOutcome::Failed {
                            message: err.to_string(),
                        },
                    };
                    s.emit(CoreEvent::TaskFinished { task_id, outcome }).await;
                }

                let pack_path = dl_res?;
                self.import_modpack(pack_path).await
            }
            _ => Err(CoreError::InvalidConfig(
                "Ця платформа не підтримує автоматичне встановлення модпаків".into(),
            )),
        }
    }

    async fn check_mod_updates(
        &self,
        instance_id: InstanceId,
    ) -> CoreResult<(Vec<ModUpdateInfo>, bool)> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let comps = mgr.load_components(instance_id).await?;
        let mc_ver = comps.minecraft_version().map(str::to_owned);
        let loader = comps.loader().map(|(k, _)| k);
        let mods = mgr
            .list_mods_with_cache(instance_id, Some(&self.paths.cache_dir()))
            .await?;

        let snapshot_path = mgr.instance_dir(instance_id).join("mods_snapshot.json");
        let has_snapshot = snapshot_path.is_file();

        let mut hash_to_mod: HashMap<String, exm_core::model::InstalledMod> = HashMap::new();
        for m in mods {
            if let Some(h) = m.sha512.clone() {
                hash_to_mod.insert(h, m);
            }
        }
        let hashes: Vec<String> = hash_to_mod.keys().cloned().collect();
        if hashes.is_empty() {
            return Ok((Vec::new(), has_snapshot));
        }

        let mr = ModrinthClient::new(self.http.clone());
        let resp = mr
            .check_updates_bulk(&hashes, loader, mc_ver.as_deref())
            .await?;

        let mut updates = Vec::new();
        for (old_sha512, latest_ver) in resp {
            let Some(installed) = hash_to_mod.get(&old_sha512) else {
                continue;
            };
            let Some(primary) = latest_ver.primary_file() else {
                continue;
            };
            // Якщо новий SHA-512 збігається з поточним — мод уже актуальний.
            if primary
                .hashes
                .get("sha512")
                .is_some_and(|h| h.eq_ignore_ascii_case(&old_sha512))
            {
                continue;
            }
            updates.push(ModUpdateInfo {
                file_name: installed.file_name.clone(),
                display_name: installed.display_name.clone(),
                project_id: latest_ver.project_id.clone(),
                current_version: installed.version.clone(),
                latest_version_id: latest_ver.id.clone(),
                latest_version_number: latest_ver.version_number.clone(),
                download_url: primary.url.clone(),
                new_file_name: primary.filename.clone(),
                sha1: primary.hashes.get("sha1").cloned(),
                sha512: primary.hashes.get("sha512").cloned(),
                size: primary.size,
            });
        }
        updates.sort_by_key(|u| u.display_name.to_lowercase());
        Ok((updates, has_snapshot))
    }

    async fn update_instance_mods(
        &self,
        instance_id: InstanceId,
        updates: Vec<ModUpdateInfo>,
    ) -> CoreResult<usize> {
        if updates.is_empty() {
            return Ok(0);
        }
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let inst_dir = mgr.instance_dir(instance_id);
        let mods_dir = inst_dir.join(&cfg.game_dir_name).join("mods");

        // 1. Зберігаємо snapshot поточних модів перед оновленням (усі старі файли інжестимо в store/mods/).
        let current_mods = mgr
            .list_mods_with_cache(instance_id, Some(&self.paths.cache_dir()))
            .await?;
        let mut snap_entries = Vec::new();
        for m in &current_mods {
            let p = mods_dir.join(&m.file_name);
            if p.is_file()
                && let Ok(stored) = self
                    .store
                    .ingest_file(&p, m.file_name.clone(), None, None)
                    .await
            {
                snap_entries.push(ModsSnapshotEntry {
                    file_name: m.file_name.clone(),
                    sha256: stored.sha256,
                    enabled: m.enabled,
                });
            }
        }
        let snapshot = ModsSnapshot {
            created_at: chrono::Utc::now(),
            entries: snap_entries,
        };
        let _ = atomic::write_json(&inst_dir.join("mods_snapshot.json"), &snapshot).await;

        // 2. Завантажуємо нові файли у staging.
        let staging_dir = self.paths.cache_dir().join("staging");
        let mut dl_items = Vec::new();
        let mut staged: Vec<(ModUpdateInfo, PathBuf)> = Vec::new();
        for u in updates {
            let dest = safe_join(&staging_dir, Path::new(&u.new_file_name))?;
            dl_items.push(DownloadItem {
                url: u.download_url.clone(),
                dest: dest.clone(),
                sha1: u.sha1.clone(),
                sha256: None,
                size: (u.size > 0).then_some(u.size),
            });
            staged.push((u, dest));
        }

        let task_id = TaskId::new();
        let sink = self.sink.read().await.clone();
        let tasks = self.tasks.read().await.clone();
        let cancel = tasks.register_for_instance(task_id, Some(instance_id));
        if let Some(s) = &sink {
            s.emit(CoreEvent::TaskStarted {
                task_id,
                title: format!("Оновлення {} модів", staged.len()),
                instance_id: Some(instance_id),
            })
            .await;
        }
        let dl_res = NetJob::new(dl_items)
            .execute_with_progress(
                &self.http,
                task_id,
                TaskStage::Downloading,
                sink.as_ref(),
                cancel,
            )
            .await;
        tasks.unregister(task_id);
        if let Err(err) = dl_res {
            if let Some(s) = &sink {
                s.emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: match &err {
                        CoreError::Cancelled => TaskOutcome::Cancelled,
                        _ => TaskOutcome::Failed {
                            message: err.to_string(),
                        },
                    },
                })
                .await;
            }
            return Err(err);
        }

        let mut updated = 0usize;
        for (u, staged_path) in staged {
            let was_disabled = u.file_name.ends_with(".disabled");
            // Видаляємо старий файл
            if let Ok(old_path) = safe_join(&mods_dir, Path::new(&u.file_name)) {
                let _ = tokio::fs::remove_file(old_path).await;
            }
            let src = ModSource::Modrinth {
                project_id: u.project_id.clone(),
                version_id: u.latest_version_id.clone(),
            };
            let stored = self
                .store
                .ingest_file(&staged_path, u.new_file_name.clone(), None, Some(src.clone()))
                .await?;
            let target_name = if was_disabled {
                format!("{}.disabled", u.new_file_name)
            } else {
                u.new_file_name.clone()
            };
            self.store
                .link_to_dir(&stored.sha256, &target_name, &mods_dir)
                .await?;
            let _ = write_packwiz_index(
                &mods_dir,
                &u.project_id,
                &u.display_name,
                &u.new_file_name,
                Some(&u.download_url),
                &stored.sha256,
                Some(&src),
            )
            .await;
            let _ = tokio::fs::remove_file(&staged_path).await;
            updated += 1;
        }

        if let Some(s) = &sink {
            s.emit(CoreEvent::TaskFinished {
                task_id,
                outcome: TaskOutcome::Succeeded,
            })
            .await;
        }
        Ok(updated)
    }

    async fn rollback_mods_snapshot(&self, instance_id: InstanceId) -> CoreResult<usize> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let inst_dir = mgr.instance_dir(instance_id);
        let snap_path = inst_dir.join("mods_snapshot.json");
        let raw = tokio::fs::read_to_string(&snap_path)
            .await
            .map_err(|_| CoreError::NotFound("точка відкоту модів не знайдена".into()))?;
        let snapshot: ModsSnapshot = serde_json::from_str(&raw)?;
        let mods_dir = inst_dir.join(&cfg.game_dir_name).join("mods");

        // Прибираємо поточні `.jar`/`.jar.disabled`
        if let Ok(mut rd) = tokio::fs::read_dir(&mods_dir).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(".jar") || name.ends_with(".jar.disabled") {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }

        // Відновлюємо файли зі сховища `store/mods/<sha256>.jar`
        let mut restored = 0usize;
        for e in &snapshot.entries {
            if self
                .store
                .link_to_dir(&e.sha256, &e.file_name, &mods_dir)
                .await
                .is_ok()
            {
                restored += 1;
            }
        }
        let _ = tokio::fs::remove_file(&snap_path).await;
        Ok(restored)
    }

    async fn import_packwiz_url(
        &self,
        url: String,
        name: Option<String>,
    ) -> CoreResult<InstanceId> {
        let sink = self.sink.read().await.clone();
        providers::import_packwiz_url(&self.http, &self.paths, &self.store, &url, name, sink.as_ref())
            .await
    }

    async fn watch_active_instance(&self, instance_id: Option<InstanceId>) -> CoreResult<()> {
        let mut guard = self.instance_watcher.lock().await;
        *guard = None;
        let Some(id) = instance_id else {
            return Ok(());
        };
        let Some(sink) = self.sink.read().await.clone() else {
            return Ok(());
        };
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(id).await?;
        let game_dir = mgr.instance_dir(id).join(&cfg.game_dir_name);
        if let Ok(handle) = start_instance_watcher(self.paths.clone(), id, game_dir, sink) {
            *guard = Some(handle);
        }
        Ok(())
    }

    async fn remove_stored_mod(&self, sha256: String) -> CoreResult<()> {
        self.store.remove(&sha256).await
    }

    async fn prune_unused_stored_mods(&self) -> CoreResult<usize> {
        self.store.prune_unused(&self.paths.instances_dir()).await
    }

    async fn install_optimization_pack(
        &self,
        instance_id: InstanceId,
    ) -> CoreResult<(Vec<String>, usize, usize)> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let comps = mgr.load_components(instance_id).await?;
        let Some((loader, _)) = comps.loader() else {
            return Err(CoreError::InvalidManifest(
                "Пакет оптимізації FPS потребує мод-лоадер (Fabric, NeoForge, Quilt або Forge). Оберіть його у вкладці «Версія».".into(),
            ));
        };
        let mc_version = comps.minecraft_version();
        let slots = optimization_slots_for(mc_version, loader);
        if slots.is_empty() {
            return Err(CoreError::InvalidManifest(
                "Для обраного мод-лоадера немає готового пакета оптимізації.".into(),
            ));
        }

        let existing = mgr.list_mods(instance_id).await.unwrap_or_default();
        let mut installed = Vec::new();
        let mut already_present = 0usize;
        let mut unavailable = 0usize;

        for slot in slots {
            // Перевіряємо конфлікти та наявність будь-якого аналога в цьому слоті (напр. OptiFine / VulkanMod / Sodium).
            if slot_has_conflict_or_present(&existing, slot.conflict_keys) {
                already_present += 1;
                continue;
            }
            let modrinth_client = ModrinthClient::new(self.http.clone());
            let mut slot_ok = false;
            for (slug, display) in slot.candidates {
                // Тиха попередня перевірка сумісності (#22): не запускаємо задачу й не спамимо тости, якщо версії немає.
                let Ok(versions) = modrinth_client
                    .get_project_versions(slug, mc_version, Some(loader))
                    .await
                else {
                    continue;
                };
                if versions.is_empty() {
                    continue;
                }
                if self
                    .install_modrinth_with_deps(instance_id, (*slug).to_owned(), None)
                    .await
                    .is_ok()
                {
                    installed.push((*display).to_owned());
                    slot_ok = true;
                    break;
                }
            }
            if !slot_ok {
                unavailable += 1;
            }
        }

        Ok((installed, already_present, unavailable))
    }

    async fn plan_batch_install(
        &self,
        instance_id: InstanceId,
        requests: Vec<exm_core::model::BatchInstallRequestItem>,
    ) -> CoreResult<exm_core::model::BatchInstallPlan> {
        ModPlatformService::plan_batch_install(self, instance_id, &requests).await
    }

    async fn execute_batch_install(
        &self,
        plan: exm_core::model::BatchInstallPlan,
    ) -> CoreResult<usize> {
        let root_items: Vec<exm_core::model::BatchInstallRequestItem> = plan
            .items
            .iter()
            .filter(|i| !i.is_dependency)
            .map(|i| exm_core::model::BatchInstallRequestItem {
                platform: i.platform,
                project_id: i.project_id.clone(),
                version_id: Some(i.version_id.clone()),
            })
            .collect();
        let reqs = if root_items.is_empty() {
            plan.items
                .iter()
                .map(|i| exm_core::model::BatchInstallRequestItem {
                    platform: i.platform,
                    project_id: i.project_id.clone(),
                    version_id: Some(i.version_id.clone()),
                })
                .collect()
        } else {
            root_items
        };
        let count = reqs.len();
        ModPlatformService::execute_batch_install(self, plan.instance_id, &reqs).await?;
        Ok(count)
    }

    async fn preview_optimization_plan(
        &self,
        instance_id: InstanceId,
        profile: exm_core::model::OptProfile,
    ) -> CoreResult<exm_core::model::OptimizationPlan> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let comps = mgr.load_components(instance_id).await?;
        let Some((loader, _)) = comps.loader() else {
            return Err(CoreError::InvalidManifest(
                "Пакет оптимізації FPS потребує мод-лоадер (Fabric, NeoForge, Quilt або Forge). Оберіть його у вкладці «Версія».".into(),
            ));
        };
        let mc_version = comps.minecraft_version();
        let existing = mgr.list_mods(instance_id).await.unwrap_or_default();
        Ok(crate::opt_pack::build_optimization_plan(
            mc_version,
            loader,
            &existing,
            profile,
        ))
    }

    async fn apply_optimization_plan(
        &self,
        instance_id: InstanceId,
        plan: exm_core::model::OptimizationPlan,
        apply_config_patches: bool,
    ) -> CoreResult<(Vec<String>, usize, usize)> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let comps = mgr.load_components(instance_id).await?;
        let Some((loader, _)) = comps.loader() else {
            return Err(CoreError::InvalidManifest(
                "Пакет оптимізації FPS потребує мод-лоадер (Fabric, NeoForge, Quilt або Forge). Оберіть його у вкладці «Версія».".into(),
            ));
        };
        let mc_version = comps.minecraft_version();
        let modrinth_client = ModrinthClient::new(self.http.clone());

        let mut installed = Vec::new();
        let already_present = plan.skipped_slots.len();
        let mut unavailable = 0usize;

        for slot in &plan.slots_to_install {
            let Ok(versions) = modrinth_client
                .get_project_versions(&slot.primary_slug, mc_version, Some(loader))
                .await
            else {
                unavailable += 1;
                continue;
            };
            if versions.is_empty() {
                unavailable += 1;
                continue;
            }
            if self
                .install_modrinth_with_deps(instance_id, slot.primary_slug.clone(), None)
                .await
                .is_ok()
            {
                installed.push(slot.display_name.clone());
            } else {
                unavailable += 1;
            }
        }

        if apply_config_patches && !plan.config_patches.is_empty() {
            let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);
            crate::opt_pack::apply_config_patches_with_backup(&game_dir, &plan.config_patches)
                .await?;
        }

        Ok((installed, already_present, unavailable))
    }

    async fn restore_optimization_backup(&self, instance_id: InstanceId) -> CoreResult<usize> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);
        crate::opt_pack::restore_config_backup(&game_dir).await
    }

    async fn find_mod_synergies(
        &self,
        query: exm_core::model::SynergyQuery,
    ) -> CoreResult<Vec<exm_core::model::SynergySuggestion>> {
        let slug = query.slug.as_deref().unwrap_or(&query.project_id);
        let title = query.slug.as_deref().unwrap_or(&query.project_id);
        if query.online {
            Ok(crate::synergy::find_synergies(
                &self.http,
                slug,
                title,
                query.minecraft_version.as_deref(),
                query.loader,
                10,
            )
            .await)
        } else {
            Ok(crate::synergy::curated_synergies_for(slug, title))
        }
    }
}

fn artifact_to_mod_source(artifact: &InterceptedArtifact) -> Option<ModSource> {
    let meta = artifact.metadata.as_ref()?;
    match meta.platform {
        ContentPlatform::Modrinth => Some(ModSource::Modrinth {
            project_id: meta.project_id.clone(),
            version_id: meta.version_id.clone().unwrap_or_default(),
        }),
        ContentPlatform::CurseForge => Some(ModSource::CurseForge {
            project_id: meta.project_id.parse().unwrap_or(0),
            file_id: meta
                .version_id
                .as_deref()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        }),
        ContentPlatform::Ftb
        | ContentPlatform::GitHub
        | ContentPlatform::Hangar
        | ContentPlatform::Unknown => None,
    }
}

