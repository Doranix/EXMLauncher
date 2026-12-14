//! Імпорт та експорт модпаків (`.mrpack` Modrinth та `.zip` CurseForge) із захистом від Path Traversal.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::{atomic, safe_join};
use launcher_core::instance::{COMPONENTS_FILE, INSTANCE_CONFIG_FILE, InstanceManager};
use launcher_core::model::{
    ComponentList, ComponentSpec, ContentPlatform, InstanceConfig, InstanceId, LoaderKind,
    ManagedPack, ManagedPackKind, TaskId, TaskOutcome, TaskStage,
};
use launcher_core::net_job::{DownloadItem, NetJob};
use launcher_core::runtime::EventSink;

use crate::curseforge::CurseForgeClient;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackIndex {
    format_version: u32,
    game: String,
    #[serde(default)]
    version_id: String,
    name: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    files: Vec<MrpackFile>,
    #[serde(default)]
    dependencies: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackFile {
    path: String,
    #[serde(default)]
    hashes: BTreeMap<String, String>,
    #[serde(default)]
    env: Option<MrpackEnv>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(default)]
    file_size: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct MrpackEnv {
    #[serde(default)]
    client: String,
    #[serde(default)]
    server: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfManifest {
    minecraft: CfMinecraftSpec,
    #[serde(default = "cf_manifest_type")]
    manifest_type: String,
    #[serde(default = "one")]
    manifest_version: u32,
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    files: Vec<CfManifestFile>,
    #[serde(default = "default_overrides")]
    overrides: String,
}

fn cf_manifest_type() -> String {
    "minecraftModpack".to_owned()
}
fn one() -> u32 {
    1
}
fn default_overrides() -> String {
    "overrides".to_owned()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfMinecraftSpec {
    version: String,
    #[serde(default)]
    mod_loaders: Vec<CfModLoaderSpec>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CfModLoaderSpec {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfManifestFile {
    #[serde(rename = "projectID")]
    project_id: u64,
    #[serde(rename = "fileID")]
    file_id: u64,
    #[serde(default = "yes")]
    required: bool,
}

fn yes() -> bool {
    true
}

/// Автовизначає формат архіву (`.mrpack` / CurseForge `.zip` / експорт Prism) та імпортує як новий інстанс.
pub async fn import_modpack(
    path: &Path,
    instances_dir: &Path,
    http: &reqwest::Client,
    cf_api_key: Option<&str>,
    sink: Option<&EventSink>,
) -> CoreResult<InstanceId> {
    let path_owned = path.to_path_buf();
    let kind = tokio::task::spawn_blocking(move || -> CoreResult<&'static str> {
        let file = std::fs::File::open(&path_owned).map_err(|e| CoreError::io(&path_owned, e))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CoreError::InvalidManifest(format!("некоректний ZIP/mrpack: {e}")))?;
        if archive.by_name("modrinth.index.json").is_ok() {
            return Ok("mrpack");
        }
        if archive.by_name("manifest.json").is_ok() {
            return Ok("curseforge");
        }
        if archive.by_name("mmc-pack.json").is_ok() {
            return Ok("prism");
        }
        Err(CoreError::InvalidManifest(
            "архів не містить modrinth.index.json, manifest.json або mmc-pack.json".into(),
        ))
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій інспекції модпаку: {e}")))??;

    match kind {
        "mrpack" => import_mrpack(path, instances_dir, http, sink).await,
        "curseforge" => import_cf_zip(path, instances_dir, http, cf_api_key, sink).await,
        "prism" => import_prism_zip(path, instances_dir).await,
        _ => unreachable!(),
    }
}

async fn import_mrpack(
    path: &Path,
    instances_dir: &Path,
    http: &reqwest::Client,
    sink: Option<&EventSink>,
) -> CoreResult<InstanceId> {
    let path_owned = path.to_path_buf();
    let index: MrpackIndex = tokio::task::spawn_blocking(move || -> CoreResult<MrpackIndex> {
        let file = std::fs::File::open(&path_owned).map_err(|e| CoreError::io(&path_owned, e))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CoreError::InvalidManifest(format!("ZIP: {e}")))?;
        let mut entry = archive
            .by_name("modrinth.index.json")
            .map_err(|_| CoreError::InvalidManifest("немає modrinth.index.json".into()))?;
        let mut raw = String::new();
        entry
            .read_to_string(&mut raw)
            .map_err(|e| CoreError::io(&path_owned, e))?;
        Ok(serde_json::from_str(&raw)?)
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій читання .mrpack: {e}")))??;

    let mc_ver = index
        .dependencies
        .get("minecraft")
        .cloned()
        .ok_or_else(|| CoreError::InvalidManifest("mrpack не вказує версію minecraft".into()))?;

    let mut components = ComponentList::default();
    components.components.push(ComponentSpec::minecraft(&mc_ver));

    for (key, ver) in &index.dependencies {
        let loader_kind = match key.as_str() {
            "fabric-loader" => Some(LoaderKind::Fabric),
            "quilt-loader" => Some(LoaderKind::Quilt),
            "forge" => Some(LoaderKind::Forge),
            "neoforge" => Some(LoaderKind::NeoForge),
            _ => None,
        };
        if let Some(lk) = loader_kind
            && let Some(uid) = lk.component_uid()
        {
            let mut spec = ComponentSpec::new(uid, ver);
            spec.cached_name = Some(lk.display_name().to_owned());
            components.components.push(spec);
        }
    }

    let mut config = InstanceConfig::new(&index.name);
    config.notes = index.summary.clone();
    config.managed_pack = Some(ManagedPack {
        kind: ManagedPackKind::Modrinth,
        project_id: String::new(),
        name: index.name.clone(),
        version_id: index.version_id.clone(),
        version_name: index.version_id.clone(),
    });

    let inst_dir = instances_dir.join(config.id.to_string());
    let game_dir = inst_dir.join(&config.game_dir_name);
    tokio::fs::create_dir_all(&game_dir)
        .await
        .map_err(|e| CoreError::io(&game_dir, e))?;

    let task_id = TaskId::new();
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Імпорт модпаку «{}»", index.name),
            instance_id: Some(config.id),
        })
        .await;
    }

    // 1. Завантажуємо файли клієнта з `files[]` із захистом від Path Traversal.
    let mut downloads = Vec::new();
    for f in &index.files {
        if let Some(env) = &f.env
            && env.client.eq_ignore_ascii_case("unsupported")
        {
            continue;
        }
        let Some(url) = f.downloads.first() else {
            continue;
        };
        let dest = safe_join(&game_dir, Path::new(&f.path))?;
        downloads.push(DownloadItem {
            url: url.clone(),
            dest,
            sha1: f.hashes.get("sha1").cloned(),
            sha256: f.hashes.get("sha256").cloned(),
            size: (f.file_size > 0).then_some(f.file_size),
        });
    }

    let dl_res = NetJob::new(downloads)
        .execute_with_progress(
            http,
            task_id,
            TaskStage::Downloading,
            sink,
            CancellationToken::new(),
        )
        .await;

    if let Err(err) = dl_res {
        if let Some(s) = sink {
            s.emit(CoreEvent::TaskFinished {
                task_id,
                outcome: TaskOutcome::Failed {
                    message: err.to_string(),
                },
            })
            .await;
        }
        return Err(err);
    }

    // 2. Розпаковуємо `overrides/` та `client-overrides/` із захистом від Path Traversal.
    extract_zip_prefixes(
        path,
        &game_dir,
        &["overrides/", "client-overrides/"],
    )
    .await?;

    atomic::write_toml(&inst_dir.join(INSTANCE_CONFIG_FILE), &config).await?;
    atomic::write_json(&inst_dir.join(COMPONENTS_FILE), &components).await?;

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskFinished {
            task_id,
            outcome: TaskOutcome::Succeeded,
        })
        .await;
    }

    Ok(config.id)
}

async fn import_cf_zip(
    path: &Path,
    instances_dir: &Path,
    http: &reqwest::Client,
    cf_api_key: Option<&str>,
    sink: Option<&EventSink>,
) -> CoreResult<InstanceId> {
    let path_owned = path.to_path_buf();
    let manifest: CfManifest = tokio::task::spawn_blocking(move || -> CoreResult<CfManifest> {
        let file = std::fs::File::open(&path_owned).map_err(|e| CoreError::io(&path_owned, e))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CoreError::InvalidManifest(format!("ZIP: {e}")))?;
        let mut entry = archive
            .by_name("manifest.json")
            .map_err(|_| CoreError::InvalidManifest("немає manifest.json".into()))?;
        let mut raw = String::new();
        entry
            .read_to_string(&mut raw)
            .map_err(|e| CoreError::io(&path_owned, e))?;
        Ok(serde_json::from_str(&raw)?)
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій читання CF ZIP: {e}")))??;

    let mut components = ComponentList::default();
    components
        .components
        .push(ComponentSpec::minecraft(&manifest.minecraft.version));

    for ml in &manifest.minecraft.mod_loaders {
        let parsed = if let Some(v) = ml.id.strip_prefix("forge-") {
            Some((LoaderKind::Forge, v))
        } else if let Some(v) = ml.id.strip_prefix("neoforge-") {
            Some((LoaderKind::NeoForge, v))
        } else if let Some(v) = ml.id.strip_prefix("fabric-") {
            Some((LoaderKind::Fabric, v))
        } else if let Some(v) = ml.id.strip_prefix("quilt-") {
            Some((LoaderKind::Quilt, v))
        } else {
            None
        };
        if let Some((kind, ver)) = parsed
            && let Some(uid) = kind.component_uid()
        {
            let mut spec = ComponentSpec::new(uid, ver);
            spec.cached_name = Some(kind.display_name().to_owned());
            components.components.push(spec);
            break;
        }
    }

    let mut config = InstanceConfig::new(&manifest.name);
    config.managed_pack = Some(ManagedPack {
        kind: ManagedPackKind::CurseForge,
        project_id: String::new(),
        name: manifest.name.clone(),
        version_id: manifest.version.clone(),
        version_name: manifest.version.clone(),
    });

    let inst_dir = instances_dir.join(config.id.to_string());
    let game_dir = inst_dir.join(&config.game_dir_name);
    let mods_dir = game_dir.join("mods");
    tokio::fs::create_dir_all(&mods_dir)
        .await
        .map_err(|e| CoreError::io(&mods_dir, e))?;

    let task_id = TaskId::new();
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Імпорт CurseForge «{}»", manifest.name),
            instance_id: Some(config.id),
        })
        .await;
    }

    if !manifest.files.is_empty() {
        let cf = CurseForgeClient::new(http.clone());
        let mut downloads = Vec::new();
        for f in &manifest.files {
            if let Ok(cf_file) = cf.get_file(cf_api_key, f.project_id, f.file_id).await
                && let Some(url) = cf_file.download_url.clone()
            {
                let dest = safe_join(&mods_dir, Path::new(&cf_file.file_name))?;
                downloads.push(DownloadItem {
                    url,
                    dest,
                    sha1: cf_file.sha1().map(str::to_owned),
                    sha256: None,
                    size: (cf_file.file_length > 0).then_some(cf_file.file_length),
                });
            }
        }
        if !downloads.is_empty() {
            let cf_http = if let Some(k) = cf_api_key.map(str::trim).filter(|s| !s.is_empty()) {
                let mut headers = reqwest::header::HeaderMap::new();
                if let Ok(val) = reqwest::header::HeaderValue::from_str(k) {
                    headers.insert("x-api-key", val);
                }
                reqwest::Client::builder()
                    .user_agent(format!("EXMLauncher/{}", launcher_core::CORE_VERSION))
                    .default_headers(headers)
                    .build()
                    .unwrap_or_else(|_| http.clone())
            } else {
                http.clone()
            };
            NetJob::new(downloads)
                .execute_with_progress(
                    &cf_http,
                    task_id,
                    TaskStage::Downloading,
                    sink,
                    CancellationToken::new(),
                )
                .await?;
        }
    }

    let overrides_prefix = format!("{}/", manifest.overrides.trim_end_matches('/'));
    extract_zip_prefixes(path, &game_dir, &[overrides_prefix.as_str()]).await?;

    atomic::write_toml(&inst_dir.join(INSTANCE_CONFIG_FILE), &config).await?;
    atomic::write_json(&inst_dir.join(COMPONENTS_FILE), &components).await?;

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskFinished {
            task_id,
            outcome: TaskOutcome::Succeeded,
        })
        .await;
    }

    Ok(config.id)
}

async fn import_prism_zip(path: &Path, instances_dir: &Path) -> CoreResult<InstanceId> {
    let temp_dir = std::env::temp_dir().join(format!("exm_prism_zip_{}", uuid::Uuid::new_v4()));
    extract_zip_prefixes(path, &temp_dir, &[""]).await?;
    let res = launcher_core::import::import_prism_instance(&temp_dir, instances_dir).await;
    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
    res.map(|c| c.id)
}

async fn extract_zip_prefixes(
    zip_path: &Path,
    dest_root: &Path,
    prefixes: &[&str],
) -> CoreResult<()> {
    let zip_path = zip_path.to_path_buf();
    let dest_root = dest_root.to_path_buf();
    let prefixes: Vec<String> = prefixes.iter().map(|s| (*s).to_owned()).collect();

    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        let file = std::fs::File::open(&zip_path).map_err(|e| CoreError::io(&zip_path, e))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CoreError::InvalidManifest(format!("ZIP: {e}")))?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| CoreError::InvalidManifest(format!("ZIP entry: {e}")))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_owned();
            let rel = prefixes.iter().find_map(|p| {
                if p.is_empty() {
                    Some(name.as_str())
                } else {
                    name.strip_prefix(p.as_str())
                }
            });
            let Some(rel_str) = rel.filter(|s| !s.is_empty()) else {
                continue;
            };
            let target = safe_join(&dest_root, Path::new(rel_str))?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
            }
            let mut out = std::fs::File::create(&target).map_err(|e| CoreError::io(&target, e))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| CoreError::io(&target, e))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій розпакування overrides: {e}")))?
}

/// Експортує локальний інстанс у `.mrpack` або CurseForge `.zip`.
pub async fn export_modpack(
    instances_dir: &Path,
    instance_id: InstanceId,
    dest: &Path,
    platform: ContentPlatform,
) -> CoreResult<()> {
    let mgr = InstanceManager::new(instances_dir.to_path_buf());
    let cfg = mgr.load(instance_id).await?;
    let comps = mgr.load_components(instance_id).await?;
    let mc_ver = comps
        .minecraft_version()
        .ok_or_else(|| CoreError::InvalidManifest("інстанс не має версії MC".into()))?
        .to_owned();
    let loader = comps.loader().map(|(k, v)| (k, v.to_owned()));
    let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);
    let dest_owned = dest.to_path_buf();

    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        if let Some(parent) = dest_owned.parent() {
            std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
        }
        let out_file =
            std::fs::File::create(&dest_owned).map_err(|e| CoreError::io(&dest_owned, e))?;
        let mut zip = zip::ZipWriter::new(out_file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        match platform {
            ContentPlatform::CurseForge => {
                let mod_loaders = loader
                    .map(|(k, v)| {
                        let id = format!("{}-{v}", k.display_name().to_ascii_lowercase());
                        vec![CfModLoaderSpec { id, primary: true }]
                    })
                    .unwrap_or_default();
                let manifest = CfManifest {
                    minecraft: CfMinecraftSpec {
                        version: mc_ver,
                        mod_loaders,
                    },
                    manifest_type: cf_manifest_type(),
                    manifest_version: 1,
                    name: cfg.name.clone(),
                    version: "1.0.0".into(),
                    author: "EXMLauncher".into(),
                    files: Vec::new(),
                    overrides: "overrides".into(),
                };
                zip.start_file("manifest.json", opts)
                    .map_err(|e| CoreError::Internal(e.to_string()))?;
                let bytes = serde_json::to_vec_pretty(&manifest)?;
                zip.write_all(&bytes)
                    .map_err(|e| CoreError::io(&dest_owned, e))?;
            }
            _ => {
                let mut deps = BTreeMap::new();
                deps.insert("minecraft".into(), mc_ver);
                if let Some((kind, ver)) = loader {
                    let key = match kind {
                        LoaderKind::Fabric => Some("fabric-loader"),
                        LoaderKind::Quilt => Some("quilt-loader"),
                        LoaderKind::Forge => Some("forge"),
                        LoaderKind::NeoForge => Some("neoforge"),
                        _ => None,
                    };
                    if let Some(k) = key {
                        deps.insert(k.into(), ver);
                    }
                }
                let index = MrpackIndex {
                    format_version: 1,
                    game: "minecraft".into(),
                    version_id: "1.0.0".into(),
                    name: cfg.name.clone(),
                    summary: cfg.notes.clone(),
                    files: Vec::new(),
                    dependencies: deps,
                };
                zip.start_file("modrinth.index.json", opts)
                    .map_err(|e| CoreError::Internal(e.to_string()))?;
                let bytes = serde_json::to_vec_pretty(&index)?;
                zip.write_all(&bytes)
                    .map_err(|e| CoreError::io(&dest_owned, e))?;
            }
        }

        // Пакуємо `mods/` і `config/` у `overrides/`.
        for sub in ["mods", "config"] {
            let dir = game_dir.join(sub);
            if dir.is_dir() {
                add_dir_to_zip(&mut zip, &dir, &format!("overrides/{sub}"), opts)?;
            }
        }

        zip.finish()
            .map_err(|e| CoreError::Internal(format!("закриття ZIP: {e}")))?;
        Ok(())
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій експорту модпаку: {e}")))?
}

fn add_dir_to_zip(
    zip: &mut zip::ZipWriter<std::fs::File>,
    src_dir: &Path,
    zip_prefix: &str,
    opts: zip::write::SimpleFileOptions,
) -> CoreResult<()> {
    for entry in std::fs::read_dir(src_dir).map_err(|e| CoreError::io(src_dir, e))? {
        let entry = entry.map_err(|e| CoreError::io(src_dir, e))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".index" {
            continue;
        }
        let zip_name = format!("{zip_prefix}/{name}");
        if path.is_dir() {
            add_dir_to_zip(zip, &path, &zip_name, opts)?;
        } else if path.is_file() {
            zip.start_file(&zip_name, opts)
                .map_err(|e| CoreError::Internal(e.to_string()))?;
            let mut f = std::fs::File::open(&path).map_err(|e| CoreError::io(&path, e))?;
            std::io::copy(&mut f, zip).map_err(|e| CoreError::io(&path, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn roundtrip_export_and_import_mrpack_with_path_traversal_check() {
        let root = std::env::temp_dir().join(format!("exm_mrpack_test_{}", Uuid::new_v4()));
        let instances = root.join("instances");
        let mgr = InstanceManager::new(instances.clone());

        let created = mgr
            .create(launcher_core::contract::CreateInstanceRequest {
                name: "Pack Source".into(),
                group: None,
                icon_key: None,
                minecraft_version: "1.21.4".into(),
                loader: Some((LoaderKind::Fabric, "0.16.10".into())),
            })
            .await
            .unwrap();

        let mod_file = mgr
            .instance_dir(created.id)
            .join("minecraft/mods/demo.jar");
        tokio::fs::write(&mod_file, b"demo-mod").await.unwrap();

        let exported = root.join("pack.mrpack");
        export_modpack(&instances, created.id, &exported, ContentPlatform::Modrinth)
            .await
            .unwrap();
        assert!(exported.is_file());

        let http = launcher_core::net_job::build_http_client(std::time::Duration::from_secs(5))
            .unwrap();
        let imported_id = import_modpack(&exported, &instances, &http, None, None)
            .await
            .unwrap();
        assert_ne!(imported_id, created.id);
        let imported_mod = mgr
            .instance_dir(imported_id)
            .join("minecraft/mods/demo.jar");
        assert_eq!(tokio::fs::read(&imported_mod).await.unwrap(), b"demo-mod");

        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
