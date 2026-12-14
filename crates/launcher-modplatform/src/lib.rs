//! # launcher-modplatform
//!
//! Каталоги модів (Modrinth API v2, CurseForge API v1), локальна мод-база (`store/mods/` +
//! `.index/*.pw.toml`), імпорт/експорт `.mrpack`/CurseForge `.zip` та `download-interceptor` (Фаза 2).

pub mod content_store;
pub mod curseforge;
pub mod instance_watcher;
pub mod interceptor;
pub mod modpack;
pub mod modrinth;
pub mod providers;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::{atomic, safe_join};
use launcher_core::instance::InstanceManager;
use launcher_core::model::{
    ArtifactDestination, ArtifactId, ArtifactKind, ContentPlatform, ContentQuery, ContentSearchHit,
    InstanceId, InstanceSuggestion, InterceptedArtifact, ModSource, ModUpdateInfo, StoredMod,
    TaskId, TaskOutcome, TaskStage,
};
use launcher_core::net_job::{DownloadItem, NetJob, build_http_client};
use launcher_core::paths::AppPaths;
use launcher_core::ports::ModPlatformPort;
use launcher_core::runtime::EventSink;
use launcher_core::task::TaskRegistry;

use crate::content_store::{ContentStore, write_packwiz_index};
use crate::curseforge::CurseForgeClient;
use crate::instance_watcher::{ActiveInstanceWatcherHandle, start_instance_watcher};
use crate::interceptor::{DownloadWatcherHandle, resolve_artifact, start_download_watcher};
use crate::modrinth::ModrinthClient;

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
    paths: AppPaths,
    http: reqwest::Client,
    store: ContentStore,
    cf_api_key: Arc<RwLock<Option<String>>>,
    watched_dirs: Arc<RwLock<Vec<PathBuf>>>,
    interceptor_enabled: Arc<AtomicBool>,
    pending: Arc<RwLock<HashMap<ArtifactId, InterceptedArtifact>>>,
    dismissed_hashes: Arc<RwLock<HashSet<String>>>,
    sink: Arc<RwLock<Option<EventSink>>>,
    tasks: Arc<RwLock<TaskRegistry>>,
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

    async fn install_modrinth_with_deps(
        &self,
        instance_id: InstanceId,
        project_id: String,
        version_id: Option<String>,
    ) -> CoreResult<()> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let comps = mgr.load_components(instance_id).await?;
        let mc_ver = comps.minecraft_version().map(str::to_owned);
        let loader = comps.loader().map(|(k, _)| k);
        let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);

        let mr = ModrinthClient::new(self.http.clone());
        let root_proj = mr.get_project(&project_id).await.ok();
        let root_title = root_proj
            .as_ref()
            .map(|p| p.title.clone())
            .unwrap_or_else(|| project_id.clone());

        let sink = self.sink.read().await.clone();
        let tasks = self.tasks.read().await.clone();
        let task_id = TaskId::new();
        let cancel = tasks.register_for_instance(task_id, Some(instance_id));

        if let Some(s) = &sink {
            s.emit(CoreEvent::TaskStarted {
                task_id,
                title: format!("Встановлення «{root_title}»"),
                instance_id: Some(instance_id),
            })
            .await;
        }

        let res = self
            .install_modrinth_inner(
                &mr,
                &game_dir,
                mc_ver.as_deref(),
                loader,
                project_id,
                version_id,
                root_proj,
                task_id,
                sink.as_ref(),
                cancel,
            )
            .await;

        tasks.unregister(task_id);
        if let Some(s) = &sink {
            let outcome = match &res {
                Ok(()) => TaskOutcome::Succeeded,
                Err(CoreError::Cancelled) => TaskOutcome::Cancelled,
                Err(err) => TaskOutcome::Failed {
                    message: err.to_string(),
                },
            };
            s.emit(CoreEvent::TaskFinished { task_id, outcome }).await;
        }
        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn install_modrinth_inner(
        &self,
        mr: &ModrinthClient,
        game_dir: &Path,
        mc_ver: Option<&str>,
        loader: Option<launcher_core::model::LoaderKind>,
        project_id: String,
        version_id: Option<String>,
        root_proj: Option<crate::modrinth::ModrinthProject>,
        task_id: TaskId,
        sink: Option<&EventSink>,
        cancel: CancellationToken,
    ) -> CoreResult<()> {
        // Рекурсивний BFS-резолвінг обов'язкових залежностей.
        let mut queue: VecDeque<(String, Option<String>)> = VecDeque::new();
        queue.push_back((project_id.clone(), version_id));
        let mut visited_projects: HashSet<String> = HashSet::new();
        let mut resolved = Vec::new();
        let mut root_proj = root_proj;

        while let Some((pid, vid)) = queue.pop_front() {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if !visited_projects.insert(pid.clone()) {
                continue;
            }
            let proj = if pid == project_id {
                root_proj.take()
            } else {
                mr.get_project(&pid).await.ok()
            };
            let proj_type = proj
                .as_ref()
                .map(|p| p.project_type.to_ascii_lowercase())
                .unwrap_or_else(|| "mod".to_owned());
            let display_name = proj
                .as_ref()
                .map(|p| p.title.clone())
                .unwrap_or_else(|| pid.clone());

            // Для ресурспаків, шейдерів і датапаків мод-лоадер (`fabric`/`neoforge`) НЕ передаємо!
            let is_non_mod = matches!(
                proj_type.as_str(),
                "resourcepack" | "shader" | "datapack"
            );
            let effective_loader = if is_non_mod { None } else { loader };

            let ver = if let Some(v) = vid {
                mr.get_version(&v).await?
            } else {
                let mut list = mr
                    .get_project_versions(&pid, mc_ver, effective_loader)
                    .await?;
                // Фолбек для ресурспаків / шейдерів / датапаків (часто ще не тегнуть нову версію MC 26.x).
                if list.is_empty() && is_non_mod {
                    list = mr.get_project_versions(&pid, None, None).await?;
                }
                list.into_iter().next().ok_or_else(|| {
                    let mc_label = mc_ver.unwrap_or("обраної версії");
                    let loader_label = match effective_loader {
                        Some(l) => format!(" ({l:?})"),
                        None => String::new(),
                    };
                    CoreError::NotFound(format!(
                        "Не знайдено сумісну версію «{display_name}» для Minecraft {mc_label}{loader_label}"
                    ))
                })?
            };

            if !is_non_mod {
                for dep in &ver.dependencies {
                    if dep.dependency_type.eq_ignore_ascii_case("required")
                        && let Some(dep_pid) = &dep.project_id
                        && !visited_projects.contains(dep_pid)
                    {
                        queue.push_back((dep_pid.clone(), dep.version_id.clone()));
                    }
                }
            }

            let proj = match proj {
                Some(p) => Some(p),
                None => mr.get_project(&ver.project_id).await.ok(),
            };
            resolved.push((proj, proj_type, ver));
        }

        let staging_dir = self.paths.cache_dir().join("staging");
        let mut dl_items = Vec::new();
        let mut staged_meta = Vec::new();

        for (proj, proj_type, ver) in resolved {
            let Some(file) = ver.primary_file() else {
                continue;
            };
            let target_subdir = match proj_type.as_str() {
                "resourcepack" => "resourcepacks",
                "shader" => "shaderpacks",
                "datapack" => "datapacks",
                _ => "mods",
            };
            let target_dir = game_dir.join(target_subdir);
            tokio::fs::create_dir_all(&target_dir)
                .await
                .map_err(|e| CoreError::io(&target_dir, e))?;

            if target_subdir == "mods"
                && let Some(cached) = self
                    .store
                    .find_cached(
                        ContentPlatform::Modrinth,
                        &ver.project_id,
                        &ver.id,
                        &file.filename,
                    )
                    .await
            {
                let title = proj
                    .as_ref()
                    .map(|p| p.title.clone())
                    .unwrap_or_else(|| ver.name.clone());
                let slug = proj
                    .as_ref()
                    .map(|p| p.slug.clone())
                    .unwrap_or_else(|| ver.project_id.clone());
                let src = ModSource::Modrinth {
                    project_id: ver.project_id.clone(),
                    version_id: ver.id.clone(),
                };
                self.store
                    .link_to_dir(&cached.sha256, &file.filename, &target_dir)
                    .await?;
                write_packwiz_index(
                    &target_dir,
                    &slug,
                    &title,
                    &file.filename,
                    Some(&file.url),
                    &cached.sha256,
                    Some(&src),
                )
                .await?;
                continue;
            }
            let staged_path = safe_join(&staging_dir, Path::new(&file.filename))?;
            dl_items.push(DownloadItem {
                url: file.url.clone(),
                dest: staged_path.clone(),
                sha1: file.hashes.get("sha1").cloned(),
                sha256: file.hashes.get("sha256").cloned(),
                size: (file.size > 0).then_some(file.size),
            });
            staged_meta.push((proj, target_subdir, target_dir, ver, staged_path));
        }

        if !dl_items.is_empty() {
            NetJob::new(dl_items)
                .execute_with_progress(
                    &self.http,
                    task_id,
                    TaskStage::Downloading,
                    sink,
                    cancel,
                )
                .await?;
        }

        for (proj, target_subdir, target_dir, ver, staged_path) in staged_meta {
            let Some(file) = ver.primary_file() else {
                continue;
            };
            if target_subdir == "mods" {
                let title = proj
                    .as_ref()
                    .map(|p| p.title.clone())
                    .unwrap_or_else(|| ver.name.clone());
                let slug = proj
                    .as_ref()
                    .map(|p| p.slug.clone())
                    .unwrap_or_else(|| ver.project_id.clone());
                let src = ModSource::Modrinth {
                    project_id: ver.project_id.clone(),
                    version_id: ver.id.clone(),
                };
                let meta = launcher_core::model::ArtifactMetadata {
                    platform: ContentPlatform::Modrinth,
                    title: title.clone(),
                    slug: Some(slug.clone()),
                    project_id: ver.project_id.clone(),
                    version_id: Some(ver.id.clone()),
                    version_name: Some(ver.version_number.clone()),
                    icon_url: proj.and_then(|p| p.icon_url),
                    game_versions: ver.game_versions.clone(),
                    loaders: ver.parsed_loaders(),
                };

                let stored = self
                    .store
                    .ingest_file(
                        &staged_path,
                        file.filename.clone(),
                        Some(meta),
                        Some(src.clone()),
                    )
                    .await?;
                self.store
                    .link_to_dir(&stored.sha256, &file.filename, &target_dir)
                    .await?;
                write_packwiz_index(
                    &target_dir,
                    &slug,
                    &title,
                    &file.filename,
                    Some(&file.url),
                    &stored.sha256,
                    Some(&src),
                )
                .await?;
                let _ = tokio::fs::remove_file(&staged_path).await;
            } else {
                let dest = safe_join(&target_dir, Path::new(&file.filename))?;
                if tokio::fs::rename(&staged_path, &dest).await.is_err() {
                    tokio::fs::copy(&staged_path, &dest)
                        .await
                        .map_err(|e| CoreError::io(&dest, e))?;
                    let _ = tokio::fs::remove_file(&staged_path).await;
                }
            }
        }

        Ok(())
    }

    async fn install_curseforge_with_deps(
        &self,
        instance_id: InstanceId,
        project_id: String,
        version_id: Option<String>,
    ) -> CoreResult<()> {
        let mod_id: u64 = project_id
            .parse()
            .map_err(|_| CoreError::InvalidConfig(format!("некоректний CurseForge ID: {project_id}")))?;
        let api_key = self.cf_api_key.read().await.clone();
        let cf = CurseForgeClient::new(self.http.clone());

        let mgr = InstanceManager::new(self.paths.instances_dir());
        let cfg = mgr.load(instance_id).await?;
        let comps = mgr.load_components(instance_id).await?;
        let mc_ver = comps.minecraft_version().map(str::to_owned);
        let loader = comps.loader().map(|(k, _)| k);
        let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);

        let root_mod = cf.get_mod(api_key.as_deref(), mod_id).await.ok();
        let root_title = root_mod
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("CurseForge #{mod_id}"));

        let sink = self.sink.read().await.clone();
        let tasks = self.tasks.read().await.clone();
        let task_id = TaskId::new();
        let cancel = tasks.register_for_instance(task_id, Some(instance_id));

        if let Some(s) = &sink {
            s.emit(CoreEvent::TaskStarted {
                task_id,
                title: format!("Встановлення «{root_title}»"),
                instance_id: Some(instance_id),
            })
            .await;
        }

        let res = self
            .install_curseforge_inner(
                &cf,
                api_key.as_deref(),
                &game_dir,
                mc_ver.as_deref(),
                loader,
                mod_id,
                version_id,
                root_mod,
                task_id,
                sink.as_ref(),
                cancel,
            )
            .await;

        tasks.unregister(task_id);
        if let Some(s) = &sink {
            let outcome = match &res {
                Ok(()) => TaskOutcome::Succeeded,
                Err(CoreError::Cancelled) => TaskOutcome::Cancelled,
                Err(err) => TaskOutcome::Failed {
                    message: err.to_string(),
                },
            };
            s.emit(CoreEvent::TaskFinished { task_id, outcome }).await;
        }
        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn install_curseforge_inner(
        &self,
        cf: &CurseForgeClient,
        api_key: Option<&str>,
        game_dir: &Path,
        mc_ver: Option<&str>,
        loader: Option<launcher_core::model::LoaderKind>,
        mod_id: u64,
        version_id: Option<String>,
        root_mod: Option<crate::curseforge::CfMod>,
        task_id: TaskId,
        sink: Option<&EventSink>,
        cancel: CancellationToken,
    ) -> CoreResult<()> {
        let mut queue: VecDeque<(u64, Option<u64>)> = VecDeque::new();
        let parsed_fid = version_id.and_then(|v| v.parse::<u64>().ok());
        queue.push_back((mod_id, parsed_fid));
        let mut visited = HashSet::new();
        let mut resolved = Vec::new();
        let mut root_mod = root_mod;

        while let Some((mid, fid)) = queue.pop_front() {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if !visited.insert(mid) {
                continue;
            }
            let cf_mod = if mid == mod_id {
                root_mod.take()
            } else {
                cf.get_mod(api_key, mid).await.ok()
            };
            let class_id = cf_mod.as_ref().map(|m| m.class_id).unwrap_or(6);
            let display_name = cf_mod
                .as_ref()
                .map(|m| m.name.clone())
                .unwrap_or_else(|| format!("CurseForge #{mid}"));
            let is_non_mod = matches!(class_id, 12 | 6552);
            let effective_loader = if is_non_mod { None } else { loader };

            let file = if let Some(f) = fid {
                cf.get_file(api_key, mid, f).await?
            } else {
                let mut files = cf
                    .get_mod_files(api_key, mid, mc_ver, effective_loader)
                    .await?;
                if files.is_empty() && is_non_mod {
                    files = cf.get_mod_files(api_key, mid, None, None).await?;
                }
                files.into_iter().next().ok_or_else(|| {
                    CoreError::NotFound(format!(
                        "Не знайдено сумісний файл «{display_name}» для Minecraft {}",
                        mc_ver.unwrap_or("обраної версії")
                    ))
                })?
            };

            if !is_non_mod {
                for dep in &file.dependencies {
                    if dep.relation_type == 3 && !visited.contains(&dep.mod_id) {
                        queue.push_back((dep.mod_id, None));
                    }
                }
            }
            resolved.push((cf_mod, class_id, file));
        }

        let cf_http = if let Some(k) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
            let mut headers = reqwest::header::HeaderMap::new();
            if let Ok(val) = reqwest::header::HeaderValue::from_str(k) {
                headers.insert("x-api-key", val);
            }
            reqwest::Client::builder()
                .user_agent(format!("EXMLauncher/{}", launcher_core::CORE_VERSION))
                .default_headers(headers)
                .build()
                .unwrap_or_else(|_| self.http.clone())
        } else {
            self.http.clone()
        };

        let staging_dir = self.paths.cache_dir().join("staging");
        let mut dl_items = Vec::new();
        let mut staged = Vec::new();

        for (cf_mod, class_id, file) in resolved {
            let target_subdir = match class_id {
                12 => "resourcepacks",
                6552 => "shaderpacks",
                _ => "mods",
            };
            let target_dir = game_dir.join(target_subdir);
            tokio::fs::create_dir_all(&target_dir)
                .await
                .map_err(|e| CoreError::io(&target_dir, e))?;

            if target_subdir == "mods"
                && let Some(cached) = self
                    .store
                    .find_cached(
                        ContentPlatform::CurseForge,
                        &file.mod_id.to_string(),
                        &file.id.to_string(),
                        &file.file_name,
                    )
                    .await
            {
                let title = cf_mod
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| file.display_name.clone());
                let slug = cf_mod
                    .as_ref()
                    .map(|m| m.slug.clone())
                    .unwrap_or_else(|| format!("cf-{}", file.mod_id));
                let src = ModSource::CurseForge {
                    project_id: file.mod_id,
                    file_id: file.id,
                };
                self.store
                    .link_to_dir(&cached.sha256, &file.file_name, &target_dir)
                    .await?;
                write_packwiz_index(
                    &target_dir,
                    &slug,
                    &title,
                    &file.file_name,
                    file.download_url.as_deref(),
                    &cached.sha256,
                    Some(&src),
                )
                .await?;
                continue;
            }
            let url = file.download_url.clone().ok_or_else(|| {
                CoreError::LaunchFailed(format!(
                    "Автор «{}» заблокував пряме API-завантаження на CurseForge — завантажте файл у браузері, і Smart Download Watcher перехопить його автоматично",
                    file.display_name
                ))
            })?;
            let staged_path = safe_join(&staging_dir, Path::new(&file.file_name))?;
            dl_items.push(DownloadItem {
                url,
                dest: staged_path.clone(),
                sha1: file.sha1().map(str::to_owned),
                sha256: None,
                size: (file.file_length > 0).then_some(file.file_length),
            });
            staged.push((cf_mod, target_subdir, target_dir, file, staged_path));
        }

        if !dl_items.is_empty() {
            NetJob::new(dl_items)
                .execute_with_progress(
                    &cf_http,
                    task_id,
                    TaskStage::Downloading,
                    sink,
                    cancel,
                )
                .await?;
        }

        for (cf_mod, target_subdir, target_dir, file, staged_path) in staged {
            if target_subdir == "mods" {
                let title = cf_mod
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| file.display_name.clone());
                let slug = cf_mod
                    .as_ref()
                    .map(|m| m.slug.clone())
                    .unwrap_or_else(|| format!("cf-{}", file.mod_id));
                let src = ModSource::CurseForge {
                    project_id: file.mod_id,
                    file_id: file.id,
                };

                let stored = self
                    .store
                    .ingest_file(&staged_path, file.file_name.clone(), None, Some(src.clone()))
                    .await?;
                self.store
                    .link_to_dir(&stored.sha256, &file.file_name, &target_dir)
                    .await?;
                write_packwiz_index(
                    &target_dir,
                    &slug,
                    &title,
                    &file.file_name,
                    file.download_url.as_deref(),
                    &stored.sha256,
                    Some(&src),
                )
                .await?;
                let _ = tokio::fs::remove_file(&staged_path).await;
            } else {
                let dest = safe_join(&target_dir, Path::new(&file.file_name))?;
                if tokio::fs::rename(&staged_path, &dest).await.is_err() {
                    tokio::fs::copy(&staged_path, &dest)
                        .await
                        .map_err(|e| CoreError::io(&dest, e))?;
                    let _ = tokio::fs::remove_file(&staged_path).await;
                }
            }
        }

        Ok(())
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

        let mut hash_to_mod: HashMap<String, launcher_core::model::InstalledMod> = HashMap::new();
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
}

/// Взаємовиключний слот оптимізації: обирається перший сумісний кандидат із `candidates`,
/// і слот пропускається цілком, якщо вже встановлено будь-який мод із `conflict_keys`.
struct OptSlot {
    candidates: &'static [(&'static str, &'static str)],
    conflict_keys: &'static [&'static str],
}

fn parse_mc_major_minor(mc_version: Option<&str>) -> (u32, u32) {
    let Some(v) = mc_version else {
        return (1, 21);
    };
    let mut parts = v.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
    let minor = parts
        .next()
        .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    (major, minor)
}

fn slot_has_conflict_or_present(
    existing: &[launcher_core::model::InstalledMod],
    conflict_keys: &[&str],
) -> bool {
    existing.iter().any(|m| {
        let hay = format!(
            "{} {} {}",
            m.file_name.to_ascii_lowercase(),
            m.display_name.to_ascii_lowercase(),
            m.mod_id.as_deref().unwrap_or("").to_ascii_lowercase()
        );
        conflict_keys.iter().any(|k| hay.contains(k))
    })
}

/// Повертає підібраний безконфліктний набір оптимізаційних слотів під конкретну версію MC та лоадер.
fn optimization_slots_for(
    mc_version: Option<&str>,
    loader: launcher_core::model::LoaderKind,
) -> Vec<OptSlot> {
    use launcher_core::model::LoaderKind;

    let (major, minor) = parse_mc_major_minor(mc_version);
    // У MC 1.20+ (та 26.x+) рушій освітлення вже переписаний (Starlight не потрібен).
    let needs_starlight = major == 1 && (16..20).contains(&minor);
    let is_legacy_112 = major == 1 && minor <= 12;

    if is_legacy_112 {
        return match loader {
            LoaderKind::Forge => vec![
                OptSlot {
                    candidates: &[("vintagefix", "VintageFix")],
                    conflict_keys: &["vintagefix", "foamfix"],
                },
                OptSlot {
                    candidates: &[("phosphor", "Phosphor")],
                    conflict_keys: &["phosphor", "alfheim", "starlight"],
                },
            ],
            _ => Vec::new(),
        };
    }

    let mut slots = Vec::new();

    match loader {
        LoaderKind::Fabric | LoaderKind::Quilt => {
            slots.push(OptSlot {
                candidates: &[("sodium", "Sodium")],
                conflict_keys: &["sodium", "embeddium", "rubidium", "optifine", "vulkanmod"],
            });
            slots.push(OptSlot {
                candidates: &[("lithium", "Lithium")],
                conflict_keys: &["lithium", "radium", "canary"],
            });
            if needs_starlight {
                slots.push(OptSlot {
                    candidates: &[("starlight", "Starlight")],
                    conflict_keys: &["starlight", "phosphor", "scalablelux"],
                });
            }
            slots.push(OptSlot {
                candidates: &[("ferrite-core", "FerriteCore")],
                conflict_keys: &["ferritecore", "ferrite-core"],
            });
            slots.push(OptSlot {
                candidates: &[("modernfix", "ModernFix")],
                conflict_keys: &["modernfix"],
            });
            slots.push(OptSlot {
                candidates: &[("immediatelyfast", "ImmediatelyFast")],
                conflict_keys: &["immediatelyfast"],
            });
            slots.push(OptSlot {
                candidates: &[("entityculling", "Entity Culling")],
                conflict_keys: &["entityculling"],
            });
            slots.push(OptSlot {
                candidates: &[("moreculling", "More Culling")],
                conflict_keys: &["moreculling"],
            });
            slots.push(OptSlot {
                candidates: &[("badoptimizations", "BadOptimizations")],
                conflict_keys: &["badoptimizations"],
            });
            slots.push(OptSlot {
                candidates: &[("dynamic-fps", "Dynamic FPS")],
                conflict_keys: &["dynamic-fps", "dynamicfps"],
            });
        }
        LoaderKind::NeoForge => {
            slots.push(OptSlot {
                candidates: &[("sodium", "Sodium"), ("embeddium", "Embeddium")],
                conflict_keys: &["sodium", "embeddium", "rubidium", "optifine", "vulkanmod"],
            });
            slots.push(OptSlot {
                candidates: &[("lithium", "Lithium"), ("radium", "Radium")],
                conflict_keys: &["lithium", "radium", "canary"],
            });
            slots.push(OptSlot {
                candidates: &[("ferrite-core", "FerriteCore")],
                conflict_keys: &["ferritecore", "ferrite-core"],
            });
            slots.push(OptSlot {
                candidates: &[("modernfix", "ModernFix")],
                conflict_keys: &["modernfix"],
            });
            slots.push(OptSlot {
                candidates: &[("immediatelyfast", "ImmediatelyFast")],
                conflict_keys: &["immediatelyfast"],
            });
            slots.push(OptSlot {
                candidates: &[("entityculling", "Entity Culling")],
                conflict_keys: &["entityculling"],
            });
            slots.push(OptSlot {
                candidates: &[("moreculling", "More Culling")],
                conflict_keys: &["moreculling"],
            });
            slots.push(OptSlot {
                candidates: &[("badoptimizations", "BadOptimizations")],
                conflict_keys: &["badoptimizations"],
            });
            slots.push(OptSlot {
                candidates: &[("dynamic-fps", "Dynamic FPS")],
                conflict_keys: &["dynamic-fps", "dynamicfps"],
            });
        }
        LoaderKind::Forge => {
            slots.push(OptSlot {
                candidates: &[("embeddium", "Embeddium"), ("rubidium", "Rubidium")],
                conflict_keys: &["embeddium", "sodium", "rubidium", "optifine", "vulkanmod"],
            });
            slots.push(OptSlot {
                candidates: &[("radium", "Radium"), ("canary", "Canary")],
                conflict_keys: &["radium", "lithium", "canary"],
            });
            if needs_starlight {
                slots.push(OptSlot {
                    candidates: &[("starlight-forge", "Starlight")],
                    conflict_keys: &["starlight", "phosphor", "scalablelux"],
                });
            }
            slots.push(OptSlot {
                candidates: &[("ferrite-core", "FerriteCore")],
                conflict_keys: &["ferritecore", "ferrite-core"],
            });
            slots.push(OptSlot {
                candidates: &[("modernfix", "ModernFix")],
                conflict_keys: &["modernfix"],
            });
            slots.push(OptSlot {
                candidates: &[("immediatelyfast", "ImmediatelyFast")],
                conflict_keys: &["immediatelyfast"],
            });
            slots.push(OptSlot {
                candidates: &[("entityculling", "Entity Culling")],
                conflict_keys: &["entityculling"],
            });
            slots.push(OptSlot {
                candidates: &[("badoptimizations", "BadOptimizations")],
                conflict_keys: &["badoptimizations"],
            });
            slots.push(OptSlot {
                candidates: &[("dynamic-fps", "Dynamic FPS")],
                conflict_keys: &["dynamic-fps", "dynamicfps"],
            });
        }
        LoaderKind::Vanilla | LoaderKind::LiteLoader => {}
    }

    slots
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

#[cfg(test)]
mod opt_pack_tests {
    use super::*;
    use launcher_core::model::LoaderKind;

    #[test]
    fn optimization_slots_are_version_aware_and_conflict_free() {
        // 1.19.2 Fabric має Starlight (до рерайту освітлення 1.20)
        let f119 = optimization_slots_for(Some("1.19.2"), LoaderKind::Fabric);
        assert!(f119.iter().any(|s| s.candidates[0].0 == "starlight"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "sodium"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "moreculling"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "badoptimizations"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "dynamic-fps"));

        // 26.4 Fabric НЕ додає Starlight (освітлення вже в ванілі з 1.20)
        let f26 = optimization_slots_for(Some("26.4"), LoaderKind::Fabric);
        assert!(!f26.iter().any(|s| s.candidates[0].0 == "starlight"));
        assert_eq!(f26.len(), 9);

        // 1.20.1 Forge використовує Embeddium + Radium (не Sodium + Lithium)
        let fg120 = optimization_slots_for(Some("1.20.1"), LoaderKind::Forge);
        assert!(fg120.iter().any(|s| s.candidates[0].0 == "embeddium"));
        assert!(fg120.iter().any(|s| s.candidates[0].0 == "radium"));
        assert!(!fg120.iter().any(|s| s.candidates[0].0 == "starlight-forge"));

        // 1.12.2 Forge використовує ретро-набір VintageFix + Phosphor
        let fg112 = optimization_slots_for(Some("1.12.2"), LoaderKind::Forge);
        assert!(fg112.iter().any(|s| s.candidates[0].0 == "vintagefix"));

        // Захист від конфліктів: якщо вже стоїть VulkanMod або OptiFine, слот Sodium пропускається
        let existing = vec![launcher_core::model::InstalledMod {
            file_name: "VulkanMod-1.21.4.jar".into(),
            display_name: "VulkanMod".into(),
            enabled: true,
            size: 1024,
            mod_id: Some("vulkanmod".into()),
            version: None,
            description: None,
            icon_path: None,
            platform: None,
            project_id: None,
            version_id: None,
            sha256: None,
            sha512: None,
        }];
        let renderer_slot = &f26[0];
        assert!(slot_has_conflict_or_present(&existing, renderer_slot.conflict_keys));
    }
}
