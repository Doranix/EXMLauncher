//! Встановлення проєктів і графу залежностей із Modrinth та CurseForge.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use tokio_util::sync::CancellationToken;

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::safe_join;
use exm_core::instance::InstanceManager;
use exm_core::model::{ContentPlatform, InstanceId, ModSource, TaskId, TaskOutcome, TaskStage};
pub use exm_core::model::{
    BatchConflict, BatchInstallPlan, BatchInstallRequestItem, PlannedInstallItem,
};
use exm_core::task::EventSink;
use exm_net::net_job::{DownloadItem, NetJob};

use crate::content_store::write_packwiz_index;
use crate::curseforge::CurseForgeClient;
use crate::modrinth::ModrinthClient;
use crate::service::ModPlatformService;

impl ModPlatformService {

    pub(crate) async fn install_modrinth_with_deps(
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
        loader: Option<exm_core::model::LoaderKind>,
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
                let meta = exm_core::model::ArtifactMetadata {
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

    pub(crate) async fn install_curseforge_with_deps(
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
        loader: Option<exm_core::model::LoaderKind>,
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
                .user_agent(format!("EXMLauncher/{}", exm_core::CORE_VERSION))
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

    /// Будує попередній план пакетного встановлення («Корзина збірки», #22)
    /// без завантаження файлів: резолвить дерево залежностей, виявляє дублікати/конфлікти,
    /// підраховує фактичний трафік (з урахуванням `ContentStore`) та оцінює потребу в RAM.
    pub async fn plan_batch_install(
        &self,
        instance_id: InstanceId,
        requested: &[BatchInstallRequestItem],
    ) -> CoreResult<BatchInstallPlan> {
        let mgr = InstanceManager::new(self.paths.instances_dir());
        let comps = mgr.load_components(instance_id).await?;
        let mc_ver = comps.minecraft_version().map(str::to_owned);
        let loader = comps.loader().map(|(k, _)| k);

        let mr = ModrinthClient::new(self.http.clone());
        let cf = CurseForgeClient::new(self.http.clone());
        let cf_api_key = self.cf_api_key.read().await.clone();

        let mut items: Vec<PlannedInstallItem> = Vec::new();
        let mut conflicts: Vec<BatchConflict> = Vec::new();
        // (platform, project_id) -> індекс у `items`
        let mut index_by_key: HashMap<(ContentPlatform, String), usize> = HashMap::new();
        let mut requested_seen: HashSet<(ContentPlatform, String)> = HashSet::new();
        // Відкладені Modrinth incompatible-зв'язки: (source_title, target_project_id)
        let mut mr_incompatibles: Vec<(String, String)> = Vec::new();

        for req in requested {
            let key = (req.platform, req.project_id.clone());
            if !requested_seen.insert(key.clone()) {
                let title = index_by_key
                    .get(&key)
                    .and_then(|&i| items.get(i))
                    .map(|it| it.title.clone())
                    .unwrap_or_else(|| req.project_id.clone());
                conflicts.push(BatchConflict::DuplicateProject {
                    platform: req.platform,
                    project_id: req.project_id.clone(),
                    title,
                });
                continue;
            }

            match req.platform {
                ContentPlatform::Modrinth => {
                    let mut queue: VecDeque<(String, Option<String>, Option<String>)> =
                        VecDeque::new();
                    queue.push_back((req.project_id.clone(), req.version_id.clone(), None));

                    while let Some((pid, vid, parent_title)) = queue.pop_front() {
                        let k = (ContentPlatform::Modrinth, pid.clone());
                        if let Some(&existing_idx) = index_by_key.get(&k) {
                            if let Some(ref req_vid) = vid
                                && items[existing_idx].version_id != *req_vid
                            {
                                conflicts.push(BatchConflict::VersionConflict {
                                    platform: ContentPlatform::Modrinth,
                                    project_id: pid.clone(),
                                    title: items[existing_idx].title.clone(),
                                    requested_versions: vec![
                                        items[existing_idx].version_id.clone(),
                                        req_vid.clone(),
                                    ],
                                });
                            }
                            if let Some(pt) = parent_title
                                && !items[existing_idx].required_by.contains(&pt)
                            {
                                items[existing_idx].required_by.push(pt);
                            }
                            continue;
                        }

                        let proj = mr.get_project(&pid).await.ok();
                        let proj_type = proj
                            .as_ref()
                            .map(|p| p.project_type.to_ascii_lowercase())
                            .unwrap_or_else(|| "mod".to_owned());
                        let title = proj
                            .as_ref()
                            .map(|p| p.title.clone())
                            .unwrap_or_else(|| pid.clone());
                        let is_non_mod =
                            matches!(proj_type.as_str(), "resourcepack" | "shader" | "datapack");
                        let effective_loader = if is_non_mod { None } else { loader };

                        let ver_res = if let Some(v) = vid {
                            mr.get_version(&v).await
                        } else {
                            let mut list = mr
                                .get_project_versions(&pid, mc_ver.as_deref(), effective_loader)
                                .await?;
                            if list.is_empty() && is_non_mod {
                                list = mr.get_project_versions(&pid, None, None).await?;
                            }
                            list.into_iter().next().ok_or_else(|| {
                                CoreError::NotFound(format!(
                                    "Не знайдено сумісну версію «{title}» для Minecraft {}",
                                    mc_ver.as_deref().unwrap_or("обраної версії")
                                ))
                            })
                        };

                        let ver = match ver_res {
                            Ok(v) => v,
                            Err(err) => {
                                conflicts.push(BatchConflict::IncompatibleMod {
                                    platform: ContentPlatform::Modrinth,
                                    project_id: pid,
                                    title,
                                    reason: err.to_string(),
                                });
                                continue;
                            }
                        };

                        let Some(file) = ver.primary_file() else {
                            continue;
                        };
                        let target_subdir = match proj_type.as_str() {
                            "resourcepack" => "resourcepacks",
                            "shader" => "shaderpacks",
                            "datapack" => "datapacks",
                            _ => "mods",
                        };
                        let already_cached = target_subdir == "mods"
                            && self
                                .store
                                .find_cached(
                                    ContentPlatform::Modrinth,
                                    &ver.project_id,
                                    &ver.id,
                                    &file.filename,
                                )
                                .await
                                .is_some();

                        let is_dependency = parent_title.is_some();
                        let required_by = parent_title.into_iter().collect();

                        if !is_non_mod {
                            for dep in &ver.dependencies {
                                if let Some(dep_pid) = &dep.project_id {
                                    if dep.dependency_type.eq_ignore_ascii_case("required") {
                                        queue.push_back((
                                            dep_pid.clone(),
                                            dep.version_id.clone(),
                                            Some(title.clone()),
                                        ));
                                    } else if dep
                                        .dependency_type
                                        .eq_ignore_ascii_case("incompatible")
                                    {
                                        mr_incompatibles.push((title.clone(), dep_pid.clone()));
                                    }
                                }
                            }
                        }

                        let idx = items.len();
                        items.push(PlannedInstallItem {
                            platform: ContentPlatform::Modrinth,
                            project_id: ver.project_id.clone(),
                            version_id: ver.id.clone(),
                            title,
                            file_name: file.filename.clone(),
                            size_bytes: file.size,
                            target_subdir: target_subdir.to_owned(),
                            is_dependency,
                            already_cached,
                            required_by,
                            download_url: Some(file.url.clone()),
                        });
                        index_by_key.insert((ContentPlatform::Modrinth, ver.project_id.clone()), idx);
                    }
                }
                ContentPlatform::CurseForge => {
                    let Ok(root_mid) = req.project_id.parse::<u64>() else {
                        conflicts.push(BatchConflict::IncompatibleMod {
                            platform: ContentPlatform::CurseForge,
                            project_id: req.project_id.clone(),
                            title: req.project_id.clone(),
                            reason: "некоректний CurseForge ID".into(),
                        });
                        continue;
                    };
                    let root_fid = req.version_id.as_deref().and_then(|v| v.parse::<u64>().ok());
                    let mut queue: VecDeque<(u64, Option<u64>, Option<String>)> = VecDeque::new();
                    queue.push_back((root_mid, root_fid, None));

                    while let Some((mid, fid, parent_title)) = queue.pop_front() {
                        let pid_str = mid.to_string();
                        let k = (ContentPlatform::CurseForge, pid_str.clone());
                        if let Some(&existing_idx) = index_by_key.get(&k) {
                            if let Some(req_fid) = fid
                                && items[existing_idx].version_id != req_fid.to_string()
                            {
                                conflicts.push(BatchConflict::VersionConflict {
                                    platform: ContentPlatform::CurseForge,
                                    project_id: pid_str,
                                    title: items[existing_idx].title.clone(),
                                    requested_versions: vec![
                                        items[existing_idx].version_id.clone(),
                                        req_fid.to_string(),
                                    ],
                                });
                            }
                            if let Some(pt) = parent_title
                                && !items[existing_idx].required_by.contains(&pt)
                            {
                                items[existing_idx].required_by.push(pt);
                            }
                            continue;
                        }

                        let cf_mod = cf.get_mod(cf_api_key.as_deref(), mid).await.ok();
                        let class_id = cf_mod.as_ref().map(|m| m.class_id).unwrap_or(6);
                        let title = cf_mod
                            .as_ref()
                            .map(|m| m.name.clone())
                            .unwrap_or_else(|| format!("CurseForge #{mid}"));
                        let is_non_mod = matches!(class_id, 12 | 6552);
                        let effective_loader = if is_non_mod { None } else { loader };

                        let file_res = if let Some(f) = fid {
                            cf.get_file(cf_api_key.as_deref(), mid, f).await
                        } else {
                            let mut files = cf
                                .get_mod_files(
                                    cf_api_key.as_deref(),
                                    mid,
                                    mc_ver.as_deref(),
                                    effective_loader,
                                )
                                .await?;
                            if files.is_empty() && is_non_mod {
                                files = cf
                                    .get_mod_files(cf_api_key.as_deref(), mid, None, None)
                                    .await?;
                            }
                            files.into_iter().next().ok_or_else(|| {
                                CoreError::NotFound(format!(
                                    "Не знайдено сумісний файл «{title}» для Minecraft {}",
                                    mc_ver.as_deref().unwrap_or("обраної версії")
                                ))
                            })
                        };

                        let file = match file_res {
                            Ok(f) => f,
                            Err(err) => {
                                conflicts.push(BatchConflict::IncompatibleMod {
                                    platform: ContentPlatform::CurseForge,
                                    project_id: pid_str,
                                    title,
                                    reason: err.to_string(),
                                });
                                continue;
                            }
                        };

                        let target_subdir = match class_id {
                            12 => "resourcepacks",
                            6552 => "shaderpacks",
                            _ => "mods",
                        };
                        let already_cached = target_subdir == "mods"
                            && self
                                .store
                                .find_cached(
                                    ContentPlatform::CurseForge,
                                    &pid_str,
                                    &file.id.to_string(),
                                    &file.file_name,
                                )
                                .await
                                .is_some();

                        if file.download_url.is_none() && !already_cached {
                            conflicts.push(BatchConflict::DownloadBlocked {
                                platform: ContentPlatform::CurseForge,
                                project_id: pid_str.clone(),
                                title: title.clone(),
                                reason: "автор заблокував пряме API-завантаження".into(),
                            });
                        }

                        if !is_non_mod {
                            for dep in &file.dependencies {
                                if dep.relation_type == 3 {
                                    queue.push_back((dep.mod_id, None, Some(title.clone())));
                                }
                            }
                        }

                        let idx = items.len();
                        items.push(PlannedInstallItem {
                            platform: ContentPlatform::CurseForge,
                            project_id: pid_str.clone(),
                            version_id: file.id.to_string(),
                            title,
                            file_name: file.file_name.clone(),
                            size_bytes: file.file_length,
                            target_subdir: target_subdir.to_owned(),
                            is_dependency: parent_title.is_some(),
                            already_cached,
                            required_by: parent_title.into_iter().collect(),
                            download_url: file.download_url.clone(),
                        });
                        index_by_key.insert((ContentPlatform::CurseForge, pid_str), idx);
                    }
                }
                other => {
                    conflicts.push(BatchConflict::IncompatibleMod {
                        platform: other,
                        project_id: req.project_id.clone(),
                        title: req.project_id.clone(),
                        reason: format!("платформа {other:?} не підтримується у пакетному кошику"),
                    });
                }
            }
        }

        // Перевіряємо перехресні Modrinth `incompatible`-декларації всередині кошика.
        for (source_title, target_pid) in mr_incompatibles {
            if let Some(&idx) = index_by_key.get(&(ContentPlatform::Modrinth, target_pid.clone())) {
                let target_title = items[idx].title.clone();
                conflicts.push(BatchConflict::IncompatibleMod {
                    platform: ContentPlatform::Modrinth,
                    project_id: target_pid,
                    title: target_title,
                    reason: format!("позначено несумісним із «{source_title}»"),
                });
            }
        }

        Ok(build_plan_summary(instance_id, items, conflicts))
    }

    /// Виконує пакетне встановлення елементів із кошика (#22).
    pub async fn execute_batch_install(
        &self,
        instance_id: InstanceId,
        requested: &[BatchInstallRequestItem],
    ) -> CoreResult<()> {
        let mut seen: HashSet<(ContentPlatform, String)> = HashSet::new();
        for req in requested {
            if !seen.insert((req.platform, req.project_id.clone())) {
                continue;
            }
            match req.platform {
                ContentPlatform::Modrinth => {
                    self.install_modrinth_with_deps(
                        instance_id,
                        req.project_id.clone(),
                        req.version_id.clone(),
                    )
                    .await?;
                }
                ContentPlatform::CurseForge => {
                    self.install_curseforge_with_deps(
                        instance_id,
                        req.project_id.clone(),
                        req.version_id.clone(),
                    )
                    .await?;
                }
                other => {
                    return Err(CoreError::InvalidConfig(format!(
                        "платформа {other:?} не підтримується у пакетному кошику"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Повертає кількість модів (без ресурспаків/шейдерів/датапаків) у плані встановлення.
pub fn count_plan_mods(plan: &BatchInstallPlan) -> usize {
    plan.items
        .iter()
        .filter(|i| i.target_subdir == "mods")
        .count()
}

/// Евристична оцінка рекомендованої RAM (у МБ) за кількістю та вагою модів.
pub fn estimate_ram_mb(items: &[PlannedInstallItem]) -> u64 {
    let mut mod_count = 0u64;
    let mut mod_bytes = 0u64;
    for item in items {
        if item.target_subdir == "mods" {
            mod_count += 1;
            mod_bytes = mod_bytes.saturating_add(item.size_bytes);
        }
    }
    if mod_count == 0 {
        return 2048;
    }
    let mod_mb = mod_bytes / (1024 * 1024);
    let raw = 2048u64 + mod_count * 38 + mod_mb * 2;
    let rounded = raw.div_ceil(256) * 256;
    rounded.clamp(2048, 16_384)
}

/// Формує підсумок [`BatchInstallPlan`] із підрахунком розмірів та евристики RAM.
pub fn build_plan_summary(
    instance_id: InstanceId,
    items: Vec<PlannedInstallItem>,
    conflicts: Vec<BatchConflict>,
) -> BatchInstallPlan {
    let total_size_bytes = items.iter().map(|i| i.size_bytes).fold(0u64, u64::saturating_add);
    let download_size_bytes = items
        .iter()
        .filter(|i| !i.already_cached)
        .map(|i| i.size_bytes)
        .fold(0u64, u64::saturating_add);
    let estimated_ram_mb = estimate_ram_mb(&items);
    BatchInstallPlan {
        instance_id,
        items,
        total_size_bytes,
        download_size_bytes,
        estimated_ram_mb,
        conflicts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mod(id: &str, size_mb: u64, cached: bool) -> PlannedInstallItem {
        PlannedInstallItem {
            platform: ContentPlatform::Modrinth,
            project_id: id.into(),
            version_id: "v1".into(),
            title: id.into(),
            file_name: format!("{id}.jar"),
            size_bytes: size_mb * 1024 * 1024,
            target_subdir: "mods".into(),
            is_dependency: false,
            already_cached: cached,
            required_by: Vec::new(),
            download_url: Some("https://cdn.modrinth.com/mod.jar".into()),
        }
    }

    #[test]
    fn batch_plan_calculates_sizes_ram_and_conflicts() {
        let mut items = vec![
            sample_mod("create", 20, false),
            sample_mod("flywheel", 5, true),
            sample_mod("jei", 3, false),
        ];
        items.push(PlannedInstallItem {
            target_subdir: "shaderpacks".into(),
            size_bytes: 10 * 1024 * 1024,
            ..sample_mod("complementary", 10, false)
        });

        let plan = build_plan_summary(
            InstanceId::new(),
            items,
            vec![BatchConflict::DuplicateProject {
                platform: ContentPlatform::Modrinth,
                project_id: "jei".into(),
                title: "jei".into(),
            }],
        );
        assert_eq!(count_plan_mods(&plan), 3);
        assert_eq!(plan.total_size_bytes, 38 * 1024 * 1024);
        assert_eq!(plan.download_size_bytes, 33 * 1024 * 1024);
        // 3 моди (28 МБ): 2048 + 3*38 + 28*2 = 2218 -> округляється до 2304 МБ.
        assert_eq!(plan.estimated_ram_mb, 2304);
        assert!(!plan.has_blocking_conflicts());

        let blocking = build_plan_summary(
            InstanceId::new(),
            vec![sample_mod("a", 1, false)],
            vec![BatchConflict::IncompatibleMod {
                platform: ContentPlatform::Modrinth,
                project_id: "a".into(),
                title: "a".into(),
                reason: "conflict".into(),
            }],
        );
        assert!(blocking.has_blocking_conflicts());
    }

    #[test]
    fn ram_heuristic_scales_and_clamps() {
        assert_eq!(estimate_ram_mb(&[]), 2048);
        let heavy: Vec<_> = (0..400).map(|i| sample_mod(&format!("m{i}"), 10, false)).collect();
        assert_eq!(estimate_ram_mb(&heavy), 16_384);
    }
}

