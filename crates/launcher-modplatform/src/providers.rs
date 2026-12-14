//! Додаткові джерела контенту (Ідея #5):
//! - **FTB** (`api.feed-the-beast.com/v1/modpacks`) — модпаки Feed The Beast;
//! - **GitHub Releases** (`api.github.com`) — пошук репозиторіїв або прямий `owner/repo` + скачування `.jar`;
//! - **Hangar** (`hangar.papermc.io/api/v1`) — плагіни Paper/Purpur/Velocity;
//! - **Packwiz** (`pack.toml` URL) — прямий імпорт збірки за посиланням.

use std::path::Path;

use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use launcher_core::contract::{CoreEvent, CreateInstanceRequest};
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::safe_join;
use launcher_core::instance::InstanceManager;
use launcher_core::model::{
    ArtifactMetadata, ContentPlatform, ContentQuery, ContentSearchHit, InstanceId, LoaderKind,
    TaskId, TaskOutcome, TaskStage,
};
use launcher_core::net_job::{DownloadItem, NetJob};
use launcher_core::paths::AppPaths;
use launcher_core::runtime::EventSink;

use crate::content_store::{ContentStore, write_packwiz_index};

// ───────────────────── 1. FTB Modpacks API ─────────────────────

#[derive(Debug, Deserialize)]
struct FtbSearchResp {
    #[serde(default)]
    packs: Vec<u64>,
}

#[derive(Debug, Deserialize)]
struct FtbPackDetail {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    synopsis: String,
    #[serde(default)]
    installs: u64,
    #[serde(default)]
    art: Vec<FtbArt>,
    #[serde(default)]
    versions: Vec<FtbVersionRef>,
}

#[derive(Debug, Deserialize)]
struct FtbArt {
    #[serde(default)]
    url: String,
    #[serde(default, rename = "type")]
    kind: String,
}

#[derive(Debug, Deserialize)]
struct FtbVersionRef {
    id: u64,
    #[serde(default)]
    targets: Vec<FtbTarget>,
}

#[derive(Debug, Deserialize)]
struct FtbTarget {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default, rename = "type")]
    kind: String,
}

#[derive(Debug, Deserialize)]
struct FtbVersionDetail {
    #[serde(default)]
    targets: Vec<FtbTarget>,
    #[serde(default)]
    files: Vec<FtbFile>,
}

#[derive(Debug, Deserialize)]
struct FtbFile {
    #[serde(default)]
    path: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    sha1: Option<String>,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    serveronly: bool,
}

pub async fn search_ftb(
    http: &reqwest::Client,
    query: &ContentQuery,
) -> CoreResult<(Vec<ContentSearchHit>, u32)> {
    let q = query.text.trim();
    let url = if q.is_empty() {
        "https://api.modpacks.ch/public/modpack/popular/installs/12".to_owned()
    } else {
        format!(
            "https://api.modpacks.ch/public/modpack/search/12?term={}",
            urlencoding(q)
        )
    };

    let resp: FtbSearchResp = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let total = resp.packs.len() as u32;
    let mut hits = Vec::new();
    for pack_id in resp.packs.into_iter().take(10) {
        let detail_url = format!("https://api.modpacks.ch/public/modpack/{pack_id}");
        if let Ok(r) = http.get(&detail_url).send().await
            && let Ok(detail) = r.json::<FtbPackDetail>().await
        {
            let icon_url = detail
                .art
                .iter()
                .find(|a| a.kind == "square")
                .or_else(|| detail.art.first())
                .map(|a| a.url.clone());
            let mut game_versions = Vec::new();
            let mut loaders = Vec::new();
            if let Some(latest) = detail.versions.last() {
                for t in &latest.targets {
                    if t.kind == "game" && !t.version.is_empty() {
                        game_versions.push(t.version.clone());
                    } else if t.kind == "modloader"
                        && let Some(lk) = parse_loader_name(&t.name)
                    {
                        loaders.push(lk);
                    }
                }
            }
            hits.push(ContentSearchHit {
                platform: ContentPlatform::Ftb,
                project_id: detail.id.to_string(),
                slug: detail.name.to_ascii_lowercase().replace(' ', "-"),
                title: detail.name,
                summary: detail.synopsis,
                icon_url,
                downloads: detail.installs,
                game_versions,
                loaders,
            });
        }
    }
    Ok((hits, total))
}

pub async fn install_ftb_pack(
    http: &reqwest::Client,
    paths: &AppPaths,
    pack_id: &str,
    sink: Option<&EventSink>,
) -> CoreResult<InstanceId> {
    let detail_url = format!("https://api.modpacks.ch/public/modpack/{pack_id}");
    let detail: FtbPackDetail = http
        .get(&detail_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let latest = detail
        .versions
        .last()
        .ok_or_else(|| CoreError::NotFound("у FTB-пака немає версій".into()))?;
    let ver_url = format!(
        "https://api.modpacks.ch/public/modpack/{}/{}",
        detail.id, latest.id
    );
    let ver: FtbVersionDetail = http
        .get(&ver_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let mc_ver = ver
        .targets
        .iter()
        .find(|t| t.kind == "game")
        .map(|t| t.version.clone())
        .unwrap_or_else(|| "1.21.4".into());
    let loader = ver
        .targets
        .iter()
        .find(|t| t.kind == "modloader")
        .and_then(|t| Some((parse_loader_name(&t.name)?, t.version.clone())));

    let mgr = InstanceManager::new(paths.instances_dir());
    let cfg = mgr
        .create(CreateInstanceRequest {
            name: detail.name.clone(),
            group: Some("FTB".into()),
            icon_key: None,
            minecraft_version: mc_ver,
            loader,
        })
        .await?;

    let game_dir = mgr.instance_dir(cfg.id).join(&cfg.game_dir_name);
    let mut items = Vec::new();
    for f in ver.files {
        if f.serveronly || f.url.is_empty() {
            continue;
        }
        let rel = format!(
            "{}/{}",
            f.path.trim_matches('/'),
            f.name.trim_start_matches('/')
        );
        let rel = rel.trim_start_matches('/');
        if let Ok(dest) = safe_join(&game_dir, Path::new(rel)) {
            items.push(DownloadItem {
                url: f.url,
                dest,
                sha1: f.sha1,
                sha256: None,
                size: (f.size > 0).then_some(f.size),
            });
        }
    }

    let task_id = TaskId::new();
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Встановлення FTB «{}»", detail.name),
            instance_id: Some(cfg.id),
        })
        .await;
    }
    let res = NetJob::new(items)
        .execute_with_progress(http, task_id, TaskStage::Downloading, sink, CancellationToken::new())
        .await;
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskFinished {
            task_id,
            outcome: match &res {
                Ok(_) => TaskOutcome::Succeeded,
                Err(e) => TaskOutcome::Failed {
                    message: e.to_string(),
                },
            },
        })
        .await;
    }
    res?;
    Ok(cfg.id)
}

// ───────────────────── 2. GitHub Releases ─────────────────────

#[derive(Debug, Deserialize)]
struct GhRepoSearchResp {
    #[serde(default)]
    items: Vec<GhRepo>,
    #[serde(default)]
    total_count: u32,
}

#[derive(Debug, Deserialize)]
struct GhRepo {
    full_name: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    stargazers_count: u64,
    #[serde(default)]
    owner: Option<GhOwner>,
}

#[derive(Debug, Deserialize)]
struct GhOwner {
    #[serde(default)]
    avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

pub async fn search_github(
    http: &reqwest::Client,
    query: &ContentQuery,
) -> CoreResult<(Vec<ContentSearchHit>, u32)> {
    let q = query.text.trim();
    // Прямий формат `owner/repo`
    if q.contains('/') && !q.contains(' ') {
        let url = format!("https://api.github.com/repos/{q}");
        let repo: GhRepo = http
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let hit = ContentSearchHit {
            platform: ContentPlatform::GitHub,
            project_id: repo.full_name.clone(),
            slug: repo.name.to_ascii_lowercase(),
            title: repo.full_name,
            summary: repo.description.unwrap_or_default(),
            icon_url: repo.owner.and_then(|o| o.avatar_url),
            downloads: repo.stargazers_count,
            game_versions: Vec::new(),
            loaders: Vec::new(),
        };
        return Ok((vec![hit], 1));
    }

    let search_q = if q.is_empty() {
        "minecraft mod".to_owned()
    } else {
        format!("{q} minecraft mod")
    };
    let url = format!(
        "https://api.github.com/search/repositories?q={}&sort=stars&per_page={}",
        urlencoding(&search_q),
        query.limit.clamp(1, 20)
    );
    let resp: GhRepoSearchResp = http
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let hits = resp
        .items
        .into_iter()
        .map(|r| ContentSearchHit {
            platform: ContentPlatform::GitHub,
            project_id: r.full_name.clone(),
            slug: r.name.to_ascii_lowercase(),
            title: r.full_name,
            summary: r.description.unwrap_or_default(),
            icon_url: r.owner.and_then(|o| o.avatar_url),
            downloads: r.stargazers_count,
            game_versions: Vec::new(),
            loaders: Vec::new(),
        })
        .collect();
    Ok((hits, resp.total_count))
}

pub async fn install_github_release(
    http: &reqwest::Client,
    paths: &AppPaths,
    store: &ContentStore,
    instance_id: InstanceId,
    repo_full_name: &str,
    sink: Option<&EventSink>,
) -> CoreResult<()> {
    let url = format!("https://api.github.com/repos/{repo_full_name}/releases/latest");
    let release: GhRelease = http
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let asset = release
        .assets
        .iter()
        .find(|a| {
            let low = a.name.to_ascii_lowercase();
            low.ends_with(".jar")
                && !low.contains("-sources")
                && !low.contains("-javadoc")
                && !low.contains("-dev")
        })
        .or_else(|| release.assets.iter().find(|a| a.name.ends_with(".jar")))
        .ok_or_else(|| {
            CoreError::NotFound(format!(
                "у релізі {} репозиторію {repo_full_name} немає .jar файлу",
                release.tag_name
            ))
        })?;

    let mgr = InstanceManager::new(paths.instances_dir());
    let cfg = mgr.load(instance_id).await?;
    let mods_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name).join("mods");
    let staging = safe_join(&paths.cache_dir().join("staging"), Path::new(&asset.name))?;

    let task_id = TaskId::new();
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("GitHub: {repo_full_name} ({})", release.tag_name),
            instance_id: Some(instance_id),
        })
        .await;
    }

    let dl = NetJob::new(vec![DownloadItem {
        url: asset.browser_download_url.clone(),
        dest: staging.clone(),
        sha1: None,
        sha256: None,
        size: (asset.size > 0).then_some(asset.size),
    }])
    .execute_with_progress(http, task_id, TaskStage::Downloading, sink, CancellationToken::new())
    .await;

    if let Err(err) = dl {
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

    let meta = ArtifactMetadata {
        platform: ContentPlatform::GitHub,
        title: release.name.unwrap_or_else(|| repo_full_name.to_owned()),
        slug: Some(repo_full_name.replace('/', "-").to_ascii_lowercase()),
        project_id: repo_full_name.to_owned(),
        version_id: Some(release.tag_name.clone()),
        version_name: Some(release.tag_name),
        icon_url: None,
        game_versions: Vec::new(),
        loaders: Vec::new(),
    };
    let stored = store
        .ingest_file(&staging, asset.name.clone(), Some(meta), None)
        .await?;
    store.link_to_dir(&stored.sha256, &asset.name, &mods_dir).await?;
    let _ = write_packwiz_index(
        &mods_dir,
        &repo_full_name.replace('/', "-"),
        repo_full_name,
        &asset.name,
        Some(&asset.browser_download_url),
        &stored.sha256,
        None,
    )
    .await;
    let _ = tokio::fs::remove_file(&staging).await;

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskFinished {
            task_id,
            outcome: TaskOutcome::Succeeded,
        })
        .await;
    }
    Ok(())
}

// ───────────────────── 3. Hangar (PaperMC Plugins) ─────────────────────

#[derive(Debug, Deserialize)]
struct HangarSearchResp {
    #[serde(default)]
    result: Vec<HangarProject>,
    #[serde(default)]
    pagination: HangarPagination,
}

#[derive(Debug, Default, Deserialize)]
struct HangarPagination {
    #[serde(default)]
    count: u32,
}

#[derive(Debug, Deserialize)]
struct HangarProject {
    name: String,
    namespace: HangarNamespace,
    #[serde(default)]
    description: String,
    #[serde(default, rename = "avatarUrl")]
    avatar_url: Option<String>,
    #[serde(default)]
    stats: HangarStats,
}

#[derive(Debug, Deserialize)]
struct HangarNamespace {
    owner: String,
    slug: String,
}

#[derive(Debug, Default, Deserialize)]
struct HangarStats {
    #[serde(default)]
    downloads: u64,
}

#[derive(Debug, Deserialize)]
struct HangarVersionsResp {
    #[serde(default)]
    result: Vec<HangarVersion>,
}

#[derive(Debug, Deserialize)]
struct HangarVersion {
    name: String,
    #[serde(default)]
    downloads: std::collections::HashMap<String, HangarDownload>,
}

#[derive(Debug, Deserialize)]
struct HangarDownload {
    #[serde(default, rename = "downloadUrl")]
    download_url: Option<String>,
    #[serde(default, rename = "externalUrl")]
    external_url: Option<String>,
    #[serde(default, rename = "fileInfo")]
    file_info: Option<HangarFileInfo>,
}

#[derive(Debug, Deserialize)]
struct HangarFileInfo {
    name: String,
    #[serde(default)]
    size_bytes: u64,
}

pub async fn search_hangar(
    http: &reqwest::Client,
    query: &ContentQuery,
) -> CoreResult<(Vec<ContentSearchHit>, u32)> {
    let url = format!(
        "https://hangar.papermc.io/api/v1/projects?limit={}&offset={}&query={}",
        query.limit.clamp(1, 25),
        query.offset,
        urlencoding(query.text.trim())
    );
    let resp: HangarSearchResp = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let hits = resp
        .result
        .into_iter()
        .map(|p| ContentSearchHit {
            platform: ContentPlatform::Hangar,
            project_id: format!("{}/{}", p.namespace.owner, p.namespace.slug),
            slug: p.namespace.slug,
            title: p.name,
            summary: p.description,
            icon_url: p.avatar_url,
            downloads: p.stats.downloads,
            game_versions: Vec::new(),
            loaders: Vec::new(),
        })
        .collect();
    Ok((hits, resp.pagination.count))
}

pub async fn install_hangar_plugin(
    http: &reqwest::Client,
    paths: &AppPaths,
    store: &ContentStore,
    instance_id: InstanceId,
    project_id: &str,
    sink: Option<&EventSink>,
) -> CoreResult<()> {
    let slug = project_id.split('/').next_back().unwrap_or(project_id);
    let url = format!("https://hangar.papermc.io/api/v1/projects/{slug}/versions?limit=5");
    let resp: HangarVersionsResp = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let ver = resp
        .result
        .first()
        .ok_or_else(|| CoreError::NotFound(format!("Hangar: не знайдено версій для {slug}")))?;
    let dl_info = ver
        .downloads
        .get("PAPER")
        .or_else(|| ver.downloads.values().next())
        .ok_or_else(|| CoreError::NotFound("Hangar: відсутнє посилання на завантаження".into()))?;
    let dl_url = dl_info
        .download_url
        .clone()
        .or_else(|| dl_info.external_url.clone())
        .ok_or_else(|| CoreError::NotFound("Hangar: порожній downloadUrl".into()))?;
    let file_name = dl_info
        .file_info
        .as_ref()
        .map(|f| f.name.clone())
        .unwrap_or_else(|| format!("{slug}-{}.jar", ver.name));
    let size = dl_info.file_info.as_ref().map(|f| f.size_bytes).unwrap_or(0);

    let mgr = InstanceManager::new(paths.instances_dir());
    let cfg = mgr.load(instance_id).await?;
    let plugins_dir = mgr
        .instance_dir(instance_id)
        .join(&cfg.game_dir_name)
        .join("plugins");
    let staging = safe_join(&paths.cache_dir().join("staging"), Path::new(&file_name))?;

    let task_id = TaskId::new();
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Hangar: {slug} {}", ver.name),
            instance_id: Some(instance_id),
        })
        .await;
    }
    let dl = NetJob::new(vec![DownloadItem {
        url: dl_url.clone(),
        dest: staging.clone(),
        sha1: None,
        sha256: None,
        size: (size > 0).then_some(size),
    }])
    .execute_with_progress(http, task_id, TaskStage::Downloading, sink, CancellationToken::new())
    .await;
    if let Err(err) = dl {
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

    let meta = ArtifactMetadata {
        platform: ContentPlatform::Hangar,
        title: slug.to_owned(),
        slug: Some(slug.to_owned()),
        project_id: project_id.to_owned(),
        version_id: Some(ver.name.clone()),
        version_name: Some(ver.name.clone()),
        icon_url: None,
        game_versions: Vec::new(),
        loaders: Vec::new(),
    };
    let stored = store
        .ingest_file(&staging, file_name.clone(), Some(meta), None)
        .await?;
    store.link_to_dir(&stored.sha256, &file_name, &plugins_dir).await?;
    let _ = tokio::fs::remove_file(&staging).await;
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskFinished {
            task_id,
            outcome: TaskOutcome::Succeeded,
        })
        .await;
    }
    Ok(())
}

// ───────────────────── 4. Packwiz (`pack.toml` URL) ─────────────────────

pub async fn import_packwiz_url(
    http: &reqwest::Client,
    paths: &AppPaths,
    store: &ContentStore,
    pack_url: &str,
    custom_name: Option<String>,
    sink: Option<&EventSink>,
) -> CoreResult<InstanceId> {
    let base_url = reqwest::Url::parse(pack_url.trim())
        .map_err(|e| CoreError::InvalidConfig(format!("некоректний URL pack.toml: {e}")))?;

    let raw_pack = http
        .get(base_url.clone())
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let pack_val: toml::Value = toml::from_str(&raw_pack)?;

    let name = custom_name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            pack_val
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Packwiz Modpack".into());

    let versions = pack_val.get("versions").and_then(|v| v.as_table());
    let mc_ver = versions
        .and_then(|t| t.get("minecraft"))
        .and_then(|v| v.as_str())
        .unwrap_or("1.21.4")
        .to_owned();
    let loader = versions.and_then(|t| {
        for (k, lk) in [
            ("fabric", LoaderKind::Fabric),
            ("neoforge", LoaderKind::NeoForge),
            ("forge", LoaderKind::Forge),
            ("quilt", LoaderKind::Quilt),
        ] {
            if let Some(v) = t.get(k).and_then(|v| v.as_str()) {
                return Some((lk, v.to_owned()));
            }
        }
        None
    });

    let index_rel = pack_val
        .get("index")
        .and_then(|i| i.get("file"))
        .and_then(|v| v.as_str())
        .unwrap_or("index.toml");
    let index_url = base_url
        .join(index_rel)
        .map_err(|e| CoreError::InvalidManifest(format!("index.toml URL: {e}")))?;

    let raw_index = http
        .get(index_url.clone())
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let index_val: toml::Value = toml::from_str(&raw_index)?;

    let mgr = InstanceManager::new(paths.instances_dir());
    let cfg = mgr
        .create(CreateInstanceRequest {
            name: name.clone(),
            group: Some("Packwiz".into()),
            icon_key: None,
            minecraft_version: mc_ver,
            loader,
        })
        .await?;
    let game_dir = mgr.instance_dir(cfg.id).join(&cfg.game_dir_name);
    let mods_dir = game_dir.join("mods");

    let task_id = TaskId::new();
    if let Some(s) = sink {
        s.emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Імпорт Packwiz «{name}»"),
            instance_id: Some(cfg.id),
        })
        .await;
    }

    let mut dl_items = Vec::new();
    let mut staged_mods: Vec<(String, String, std::path::PathBuf)> = Vec::new();
    let staging_dir = paths.cache_dir().join("staging");

    if let Some(files) = index_val.get("files").and_then(|f| f.as_array()) {
        for entry in files {
            let Some(file_rel) = entry.get("file").and_then(|v| v.as_str()) else {
                continue;
            };
            let is_meta = entry
                .get("metafile")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let Ok(entry_url) = index_url.join(file_rel) else {
                continue;
            };
            if is_meta {
                if let Ok(resp) = http.get(entry_url).send().await
                    && let Ok(pw_raw) = resp.text().await
                    && let Ok(pw) = toml::from_str::<toml::Value>(&pw_raw)
                {
                    let side = pw.get("side").and_then(|v| v.as_str()).unwrap_or("both");
                    if side.eq_ignore_ascii_case("server") {
                        continue;
                    }
                    if let Some(fname) = pw.get("filename").and_then(|v| v.as_str())
                        && let Some(dl_url) = pw
                            .get("download")
                            .and_then(|d| d.get("url"))
                            .and_then(|u| u.as_str())
                        && !dl_url.is_empty()
                        && let Ok(dest) = safe_join(&staging_dir, Path::new(fname))
                    {
                        let title = pw
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or(fname)
                            .to_owned();
                        dl_items.push(DownloadItem {
                            url: dl_url.to_owned(),
                            dest: dest.clone(),
                            sha1: None,
                            sha256: None,
                            size: None,
                        });
                        staged_mods.push((title, fname.to_owned(), dest));
                    }
                }
            } else if let Ok(dest) = safe_join(&game_dir, Path::new(file_rel)) {
                dl_items.push(DownloadItem {
                    url: entry_url.to_string(),
                    dest,
                    sha1: None,
                    sha256: None,
                    size: None,
                });
            }
        }
    }

    let res = NetJob::new(dl_items)
        .execute_with_progress(http, task_id, TaskStage::Downloading, sink, CancellationToken::new())
        .await;
    if let Err(err) = res {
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

    for (title, fname, staged) in staged_mods {
        if staged.is_file()
            && let Ok(stored) = store.ingest_file(&staged, fname.clone(), None, None).await
        {
            let _ = store.link_to_dir(&stored.sha256, &fname, &mods_dir).await;
            let _ = write_packwiz_index(
                &mods_dir,
                fname.trim_end_matches(".jar"),
                &title,
                &fname,
                None,
                &stored.sha256,
                None,
            )
            .await;
            let _ = tokio::fs::remove_file(&staged).await;
        }
    }

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskFinished {
            task_id,
            outcome: TaskOutcome::Succeeded,
        })
        .await;
    }
    Ok(cfg.id)
}

fn parse_loader_name(name: &str) -> Option<LoaderKind> {
    match name.trim().to_ascii_lowercase().as_str() {
        "fabric" => Some(LoaderKind::Fabric),
        "quilt" => Some(LoaderKind::Quilt),
        "neoforge" => Some(LoaderKind::NeoForge),
        "forge" => Some(LoaderKind::Forge),
        _ => None,
    }
}

fn urlencoding(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
