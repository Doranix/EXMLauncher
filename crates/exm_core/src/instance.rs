//! Менеджер інстансів Minecraft (`instances/<id>/instance.toml` + `components.json`).

use std::path::{Path, PathBuf};

use crate::contract::CreateInstanceRequest;
use crate::error::{CoreError, CoreResult};
use crate::fs::atomic;
use crate::model::{
    ComponentList, ComponentSpec, InstanceConfig, InstanceId, InstanceState, InstanceSummary,
    LoaderKind,
};

pub const INSTANCE_CONFIG_FILE: &str = "instance.toml";
pub const COMPONENTS_FILE: &str = "components.json";

/// Сервіс CRUD-операцій над інстансами.
#[derive(Debug, Clone)]
pub struct InstanceManager {
    pub instances_dir: PathBuf,
}

impl InstanceManager {
    pub fn new(instances_dir: PathBuf) -> Self {
        Self { instances_dir }
    }

    pub fn instance_dir(&self, id: InstanceId) -> PathBuf {
        self.instances_dir.join(id.to_string())
    }

    /// Зчитує всі валідні інстанси з `instances/` і повертає їх зведення для UI.
    pub async fn list(&self) -> CoreResult<Vec<InstanceSummary>> {
        let mut entries = match tokio::fs::read_dir(&self.instances_dir).await {
            Ok(rd) => rd,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(CoreError::io(&self.instances_dir, err)),
        };

        let mut summaries = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| CoreError::io(&self.instances_dir, e))?
        {
            let path = entry.path();
            let file_type = match entry.file_type().await {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if !file_type.is_dir() {
                continue;
            }

            let config_path = path.join(INSTANCE_CONFIG_FILE);
            let raw_cfg = match tokio::fs::read_to_string(&config_path).await {
                Ok(s) => s,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => {
                    tracing::warn!(?config_path, %err, "не вдалося прочитати instance.toml");
                    continue;
                }
            };

            let config: InstanceConfig = match toml::from_str(&raw_cfg) {
                Ok(cfg) => cfg,
                Err(err) => {
                    tracing::warn!(?config_path, %err, "некоректний instance.toml, пропущено");
                    continue;
                }
            };

            let components = load_components(&path.join(COMPONENTS_FILE)).await;
            let mod_count = count_mods(&path.join(&config.game_dir_name).join("mods")).await;

            let minecraft_version = components
                .minecraft_version()
                .unwrap_or("unknown")
                .to_owned();
            let loader = components
                .loader()
                .map(|(kind, ver)| (kind, ver.to_owned()));

            summaries.push(InstanceSummary {
                id: config.id,
                name: config.name,
                group: config.group,
                icon_key: config.icon_key,
                minecraft_version,
                loader,
                mod_count,
                last_launch: config.last_launch,
                total_played_secs: config.total_played_secs,
                state: InstanceState::Idle,
            });
        }

        summaries.sort_by(|a, b| {
            b.last_launch
                .cmp(&a.last_launch)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        Ok(summaries)
    }

    /// Створює нову директорію інстансу з базовими `instance.toml` і `components.json`
    /// (без мережевих запитів).
    pub async fn create(&self, request: CreateInstanceRequest) -> CoreResult<InstanceConfig> {
        let name = request.name.trim();
        if name.is_empty() {
            return Err(CoreError::InvalidConfig(
                "назва інстансу не може бути порожньою".into(),
            ));
        }

        let mc_version = request.minecraft_version.trim();
        if mc_version.is_empty() {
            return Err(CoreError::InvalidConfig(
                "версія Minecraft не може бути порожньою".into(),
            ));
        }

        let mut config = InstanceConfig::new(name);
        config.group = request
            .group
            .map(|g| g.trim().to_owned())
            .filter(|g| !g.is_empty());
        config.icon_key = request.icon_key;

        let mut components = ComponentList::default();
        components.components.push(ComponentSpec::minecraft(mc_version));

        if let Some((kind, loader_ver)) = request.loader
            && kind != LoaderKind::Vanilla
            && let Some(uid) = kind.component_uid()
        {
            let ver = loader_ver.trim();
            let mut spec = ComponentSpec::new(uid, if ver.is_empty() { "latest" } else { ver });
            spec.cached_name = Some(kind.display_name().to_owned());
            components.components.push(spec);
        }

        let dir = self.instance_dir(config.id);
        let mods_dir = dir.join(&config.game_dir_name).join("mods");
        tokio::fs::create_dir_all(&mods_dir)
            .await
            .map_err(|e| CoreError::io(&mods_dir, e))?;

        atomic::write_toml(&dir.join(INSTANCE_CONFIG_FILE), &config).await?;
        atomic::write_json(&dir.join(COMPONENTS_FILE), &components).await?;

        Ok(config)
    }

    pub async fn load(&self, id: InstanceId) -> CoreResult<InstanceConfig> {
        let path = self.instance_dir(id).join(INSTANCE_CONFIG_FILE);
        match tokio::fs::read_to_string(&path).await {
            Ok(raw) => Ok(toml::from_str(&raw)?),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Err(CoreError::InstanceNotFound(id.to_string()))
            }
            Err(err) => Err(CoreError::io(&path, err)),
        }
    }

    pub async fn load_components(&self, id: InstanceId) -> CoreResult<ComponentList> {
        let path = self.instance_dir(id).join(COMPONENTS_FILE);
        match tokio::fs::read_to_string(&path).await {
            Ok(raw) => Ok(serde_json::from_str(&raw)?),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Err(CoreError::InstanceNotFound(id.to_string()))
            }
            Err(err) => Err(CoreError::io(&path, err)),
        }
    }

    pub async fn save(&self, config: &InstanceConfig) -> CoreResult<()> {
        let path = self.instance_dir(config.id).join(INSTANCE_CONFIG_FILE);
        atomic::write_toml(&path, config).await
    }

    pub async fn save_components(
        &self,
        id: InstanceId,
        components: &ComponentList,
    ) -> CoreResult<()> {
        let path = self.instance_dir(id).join(COMPONENTS_FILE);
        atomic::write_json(&path, components).await
    }

    /// Перелік встановлених модів інстансу (із `.index/*.pw.toml` + `.jar` метаданими).
    pub async fn list_mods(&self, id: InstanceId) -> CoreResult<Vec<crate::model::InstalledMod>> {
        self.list_mods_with_cache(id, None).await
    }

    /// Перелік встановлених модів інстансу з парсингом `.jar` маніфестів та іконок у `cache_dir`.
    pub async fn list_mods_with_cache(
        &self,
        id: InstanceId,
        cache_dir: Option<&Path>,
    ) -> CoreResult<Vec<crate::model::InstalledMod>> {
        let cfg = self.load(id).await?;
        let mods_dir = self.instance_dir(id).join(&cfg.game_dir_name).join("mods");
        let index_dir = mods_dir.join(".index");

        // Зчитуємо `.index/*.pw.toml` для зіставлення file_name -> метадані.
        let mut pw_meta: std::collections::HashMap<String, PwIndexSummary> =
            std::collections::HashMap::new();
        if let Ok(mut idx_rd) = tokio::fs::read_dir(&index_dir).await {
            while let Ok(Some(entry)) = idx_rd.next_entry().await {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) != Some("toml") {
                    continue;
                }
                if let Ok(raw) = tokio::fs::read_to_string(&p).await
                    && let Ok(val) = toml::from_str::<toml::Value>(&raw)
                    && let Some(fname) = val.get("filename").and_then(|v| v.as_str())
                {
                    let name = val
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(fname)
                        .to_owned();
                    let modrinth = val.get("update").and_then(|u| u.get("modrinth"));
                    let cf = val.get("update").and_then(|u| u.get("curseforge"));
                    let (platform, project_id, version_id) = if let Some(mr) = modrinth {
                        (
                            Some(crate::model::ContentPlatform::Modrinth),
                            mr.get("mod-id").and_then(|v| v.as_str()).map(str::to_owned),
                            mr.get("version").and_then(|v| v.as_str()).map(str::to_owned),
                        )
                    } else if let Some(c) = cf {
                        (
                            Some(crate::model::ContentPlatform::CurseForge),
                            c.get("project-id").map(|v| v.to_string().trim_matches('"').to_owned()),
                            c.get("file-id").map(|v| v.to_string().trim_matches('"').to_owned()),
                        )
                    } else {
                        (None, None, None)
                    };
                    let sha256 = val
                        .get("download")
                        .and_then(|d| d.get("hash"))
                        .and_then(|h| h.as_str())
                        .map(str::to_owned);
                    pw_meta.insert(
                        fname.to_owned(),
                        PwIndexSummary {
                            display_name: name,
                            platform,
                            project_id,
                            version_id,
                            sha256,
                        },
                    );
                }
            }
        }

        let mut mods = Vec::new();
        let mut rd = match tokio::fs::read_dir(&mods_dir).await {
            Ok(rd) => rd,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(mods),
            Err(err) => return Err(CoreError::io(&mods_dir, err)),
        };

        while let Some(entry) = rd
            .next_entry()
            .await
            .map_err(|e| CoreError::io(&mods_dir, e))?
        {
            let name_os = entry.file_name();
            let Some(file_name) = name_os.to_str().map(str::to_owned) else {
                continue;
            };
            let (enabled, base_name) = if let Some(stripped) = file_name.strip_suffix(".jar.disabled") {
                (false, format!("{stripped}.jar"))
            } else if file_name.ends_with(".jar") {
                (true, file_name.clone())
            } else {
                continue;
            };
            let size = entry.metadata().await.map(|m| m.len()).unwrap_or(0);
            let meta = pw_meta.get(&base_name);
            let jar_meta = if let Some(cdir) = cache_dir {
                crate::mod_meta::inspect_mod_jar_cached(&entry.path(), cdir).await
            } else {
                crate::mod_meta::JarModMeta::default()
            };
            let display_name = meta
                .map(|m| m.display_name.clone())
                .or(jar_meta.name)
                .unwrap_or_else(|| base_name.trim_end_matches(".jar").to_owned());
            mods.push(crate::model::InstalledMod {
                file_name,
                display_name,
                enabled,
                size,
                mod_id: jar_meta.mod_id,
                version: jar_meta.version,
                description: jar_meta.description,
                icon_path: jar_meta.icon_path,
                platform: meta.and_then(|m| m.platform),
                project_id: meta.and_then(|m| m.project_id.clone()),
                version_id: meta.and_then(|m| m.version_id.clone()),
                sha256: meta.and_then(|m| m.sha256.clone()).or(jar_meta.sha256),
                sha512: jar_meta.sha512,
            });
        }

        mods.sort_by(|a, b| {
            b.enabled
                .cmp(&a.enabled)
                .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
        });
        Ok(mods)
    }

    /// Сканує `saves/` (із `level.dat` + `icon.png`), `servers.dat`, `resourcepacks/`, `shaderpacks/`, `screenshots/`.
    pub async fn list_assets(&self, id: InstanceId) -> CoreResult<crate::model::InstanceAssets> {
        self.list_assets_with_cache(id, None).await
    }

    /// Перелічує світи, сервери, ресурспаки, шейдери й скріншоти інстансу;
    /// при наявності `cache_dir` додатково витягує `pack.png` із `.zip` ресурспаків/шейдерів.
    pub async fn list_assets_with_cache(
        &self,
        id: InstanceId,
        cache_dir: Option<&Path>,
    ) -> CoreResult<crate::model::InstanceAssets> {
        let cfg = self.load(id).await?;
        let game_dir = self.instance_dir(id).join(&cfg.game_dir_name);

        let mut worlds = Vec::new();
        if let Ok(mut rd) = tokio::fs::read_dir(game_dir.join("saves")).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                if let Ok(ft) = entry.file_type().await
                    && ft.is_dir()
                {
                    let folder_name = entry.file_name().to_string_lossy().into_owned();
                    let world_dir = entry.path();
                    let level_dat_path = world_dir.join("level.dat");
                    let icon_file = world_dir.join("icon.png");
                    let icon_path = icon_file.is_file().then_some(icon_file);
                    let ld_clone = level_dat_path.clone();
                    let nbt_info = tokio::task::spawn_blocking(move || {
                        crate::nbt::read_level_dat(&ld_clone)
                    })
                    .await
                    .ok()
                    .flatten();

                    let meta = tokio::fs::metadata(&level_dat_path)
                        .await
                        .or_else(|_| std::fs::metadata(&world_dir));
                    let last_modified = nbt_info
                        .as_ref()
                        .and_then(|i| i.last_played_ms)
                        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
                        .or_else(|| {
                            meta.ok()
                                .and_then(|m| m.modified().ok())
                                .map(chrono::DateTime::<chrono::Utc>::from)
                        });
                    worlds.push(crate::model::WorldEntry {
                        folder_name,
                        display_name: nbt_info.as_ref().and_then(|i| i.level_name.clone()),
                        game_mode: nbt_info.as_ref().and_then(|i| i.game_mode.clone()),
                        version_name: nbt_info.as_ref().and_then(|i| i.version_name.clone()),
                        icon_path,
                        size_bytes: dir_size_shallow(&world_dir).await,
                        last_modified,
                    });
                }
            }
        }
        worlds.sort_by_key(|a| std::cmp::Reverse(a.last_modified));

        let servers_dat = game_dir.join("servers.dat");
        let saved_servers = tokio::task::spawn_blocking(move || {
            crate::nbt::read_servers_dat(&servers_dat)
                .into_iter()
                .map(|s| crate::model::SavedServerEntry {
                    name: s.name,
                    ip: s.ip,
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();

        let pack_icon_cache = cache_dir.map(|d| d.join("pack_icons"));
        let resourcepacks = scan_asset_files(
            &game_dir.join("resourcepacks"),
            &["zip"],
            pack_icon_cache.as_deref(),
            false,
        )
        .await;
        let shaderpacks = scan_asset_files(
            &game_dir.join("shaderpacks"),
            &["zip"],
            pack_icon_cache.as_deref(),
            false,
        )
        .await;
        let screenshots = scan_asset_files(
            &game_dir.join("screenshots"),
            &["png", "jpg", "jpeg"],
            None,
            true,
        )
        .await;

        Ok(crate::model::InstanceAssets {
            worlds,
            saved_servers,
            resourcepacks,
            shaderpacks,
            screenshots,
        })
    }

    /// Клонує інстанс (Ідея #11): копіює `instance.toml`, `components.json`, `config/`,
    /// прокидає `mods/` через hardlink (або фолбек-копію), і опційно копіює `saves/`.
    pub async fn duplicate(
        &self,
        source_id: InstanceId,
        new_name: String,
        copy_saves: bool,
    ) -> CoreResult<InstanceConfig> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidConfig(
                "назва копії інстансу не може бути порожньою".into(),
            ));
        }

        let src_cfg = self.load(source_id).await?;
        let src_comps = self.load_components(source_id).await?;
        let src_dir = self.instance_dir(source_id);

        let mut new_cfg = src_cfg.clone();
        new_cfg.id = InstanceId::new();
        new_cfg.name = trimmed.to_owned();
        new_cfg.created_at = chrono::Utc::now();
        new_cfg.last_launch = None;
        new_cfg.total_played_secs = 0;

        let dst_dir = self.instance_dir(new_cfg.id);
        let src_game = src_dir.join(&src_cfg.game_dir_name);
        let dst_game = dst_dir.join(&new_cfg.game_dir_name);

        tokio::fs::create_dir_all(dst_game.join("mods"))
            .await
            .map_err(|e| CoreError::io(&dst_game, e))?;

        atomic::write_toml(&dst_dir.join(INSTANCE_CONFIG_FILE), &new_cfg).await?;
        atomic::write_json(&dst_dir.join(COMPONENTS_FILE), &src_comps).await?;

        tokio::task::spawn_blocking(move || -> CoreResult<()> {
            // 1. Моди — через hardlink (0 МБ зайвого місця на одній ФС), `.index/` — копією.
            if src_game.join("mods").is_dir() {
                copy_tree_sync(&src_game.join("mods"), &dst_game.join("mods"), true)?;
            }
            // 2. Конфіги, ресурспаки, шейдери, options.txt, servers.dat
            for sub in ["config", "resourcepacks", "shaderpacks"] {
                let s = src_game.join(sub);
                if s.is_dir() {
                    copy_tree_sync(&s, &dst_game.join(sub), sub != "config")?;
                }
            }
            for file in ["options.txt", "servers.dat"] {
                let s = src_game.join(file);
                if s.is_file() {
                    let _ = std::fs::copy(&s, dst_game.join(file));
                }
            }
            // 3. Світи — опційно
            if copy_saves && src_game.join("saves").is_dir() {
                copy_tree_sync(&src_game.join("saves"), &dst_game.join("saves"), false)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| CoreError::Internal(format!("збій клонування інстансу: {e}")))??;

        Ok(new_cfg)
    }

    pub async fn delete(&self, id: InstanceId) -> CoreResult<()> {
        let dir = self.instance_dir(id);
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Err(CoreError::InstanceNotFound(id.to_string()))
            }
            Err(err) => Err(CoreError::io(&dir, err)),
        }
    }
}

struct PwIndexSummary {
    display_name: String,
    platform: Option<crate::model::ContentPlatform>,
    project_id: Option<String>,
    version_id: Option<String>,
    sha256: Option<String>,
}

async fn scan_asset_files(
    dir: &Path,
    exts: &[&str],
    icon_cache_dir: Option<&Path>,
    self_as_icon: bool,
) -> Vec<crate::model::AssetFileEntry> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else {
        return out;
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with('.') {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let is_dir = entry.file_type().await.is_ok_and(|t| t.is_dir());
        if !is_dir
            && ext
                .as_deref()
                .is_none_or(|e| !exts.contains(&e))
        {
            continue;
        }
        let meta = entry.metadata().await.ok();
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta
            .and_then(|m| m.modified().ok())
            .map(chrono::DateTime::<chrono::Utc>::from);

        let icon_path = if self_as_icon && !is_dir {
            Some(path.clone())
        } else if is_dir {
            let direct = path.join("pack.png");
            direct.is_file().then_some(direct)
        } else if let Some(cache_root) = icon_cache_dir {
            let zip_path = path.clone();
            let cache_root = cache_root.to_path_buf();
            let mtime_secs = modified.map(|d| d.timestamp()).unwrap_or(0);
            tokio::task::spawn_blocking(move || {
                extract_pack_icon_sync(&zip_path, &cache_root, size_bytes, mtime_secs)
            })
            .await
            .ok()
            .flatten()
        } else {
            None
        };

        out.push(crate::model::AssetFileEntry {
            file_name,
            full_path: path,
            size_bytes,
            modified,
            icon_path,
        });
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.modified));
    out
}

/// Витягує `pack.png` (або `icon.png`) із `.zip`-архіву ресурспаку/шейдеру в кеш-файл PNG.
fn extract_pack_icon_sync(
    zip_path: &Path,
    cache_root: &Path,
    size_bytes: u64,
    mtime_secs: i64,
) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut hasher = Sha256::new();
    hasher.update(zip_path.to_string_lossy().as_bytes());
    hasher.update(size_bytes.to_le_bytes());
    hasher.update(mtime_secs.to_le_bytes());
    let key = &hex::encode(hasher.finalize())[..20];
    let cached = cache_root.join(format!("{key}.png"));
    if cached.is_file() {
        return Some(cached);
    }
    let sentinel = cache_root.join(format!("{key}.none"));
    if sentinel.is_file() {
        return None;
    }

    let file = std::fs::File::open(zip_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut matched_idx: Option<usize> = None;
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().trim_start_matches("./");
        if name.eq_ignore_ascii_case("pack.png")
            || name.eq_ignore_ascii_case("icon.png")
            || name.eq_ignore_ascii_case("logo.png")
        {
            matched_idx = Some(i);
            break;
        }
    }

    let _ = std::fs::create_dir_all(cache_root);
    let Some(idx) = matched_idx else {
        let _ = std::fs::write(&sentinel, b"");
        return None;
    };

    let mut entry = archive.by_index(idx).ok()?;
    if entry.size() > 4 * 1024 * 1024 {
        let _ = std::fs::write(&sentinel, b"");
        return None;
    }
    let mut buf = Vec::with_capacity(entry.size().min(256 * 1024) as usize);
    entry.read_to_end(&mut buf).ok()?;
    let img = image::load_from_memory(&buf).ok()?;
    let thumb = if img.width() > 96 || img.height() > 96 {
        img.thumbnail(96, 96)
    } else {
        img
    };
    thumb.save_with_format(&cached, image::ImageFormat::Png).ok()?;
    Some(cached)
}

fn copy_tree_sync(src: &Path, dst: &Path, prefer_hardlink: bool) -> CoreResult<()> {
    std::fs::create_dir_all(dst).map_err(|e| CoreError::io(dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| CoreError::io(src, e))? {
        let entry = entry.map_err(|e| CoreError::io(src, e))?;
        let ty = entry.file_type().map_err(|e| CoreError::io(entry.path(), e))?;
        let name = entry.file_name();
        let target = dst.join(&name);
        if ty.is_dir() {
            let sub_hardlink = prefer_hardlink && name.to_str() != Some(".index");
            copy_tree_sync(&entry.path(), &target, sub_hardlink)?;
        } else if ty.is_file() {
            if prefer_hardlink && std::fs::hard_link(entry.path(), &target).is_ok() {
                continue;
            }
            std::fs::copy(entry.path(), &target).map_err(|e| CoreError::io(&target, e))?;
        }
    }
    Ok(())
}

async fn dir_size_shallow(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else {
        return 0;
    };
    while let Ok(Some(e)) = rd.next_entry().await {
        if let Ok(m) = e.metadata().await
            && m.is_file()
        {
            total = total.saturating_add(m.len());
        }
    }
    total
}

async fn load_components(path: &Path) -> ComponentList {
    match tokio::fs::read_to_string(path).await {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => ComponentList::default(),
    }
}

async fn count_mods(mods_dir: &Path) -> u32 {
    let mut rd = match tokio::fs::read_dir(mods_dir).await {
        Ok(rd) => rd,
        Err(_) => return 0,
    };

    let mut count = 0u32;
    while let Ok(Some(entry)) = rd.next_entry().await {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.ends_with(".jar") || name_str.ends_with(".jar.disabled") {
            count = count.saturating_add(1);
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn create_list_and_delete_instance() {
        let temp_root = std::env::temp_dir().join(format!("exm_test_{}", Uuid::new_v4()));
        let mgr = InstanceManager::new(temp_root.join("instances"));

        let created = mgr
            .create(CreateInstanceRequest {
                name: "Fabric 1.21".into(),
                group: Some("Survival".into()),
                icon_key: None,
                minecraft_version: "1.21.4".into(),
                loader: Some((LoaderKind::Fabric, "0.16.10".into())),
            })
            .await
            .expect("create instance");

        let list = mgr.list().await.expect("list instances");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, created.id);
        assert_eq!(list[0].name, "Fabric 1.21");
        assert_eq!(list[0].minecraft_version, "1.21.4");
        assert_eq!(
            list[0].loader,
            Some((LoaderKind::Fabric, "0.16.10".to_owned()))
        );

        let loaded = mgr.load(created.id).await.expect("load instance");
        assert_eq!(loaded.name, "Fabric 1.21");

        mgr.delete(created.id).await.expect("delete instance");
        let list_after = mgr.list().await.expect("list after delete");
        assert!(list_after.is_empty());

        let _ = tokio::fs::remove_dir_all(&temp_root).await;
    }
}
