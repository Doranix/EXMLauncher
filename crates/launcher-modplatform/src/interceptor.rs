//! Модуль `download-interceptor` (Smart Download Watcher + 3-рівнева ідентифікація артефактів).
//!
//! 1. Спостереження за папкою `Downloads` (+ додаткові каталоги користувача) через `notify`.
//! 2. Стабілізація файлу (ігнорування `.crdownload`/`.part`/`.tmp`/`.opdownload`, очікування сталого розміру).
//! 3. 3-рівнева ідентифікація:
//!    - Рівень 1: метадані походження ОС (`user.xdg.origin.url` / `Zone.Identifier` / `kMDItemWhereFroms`).
//!    - Рівень 2: інспекція центрального каталогу ZIP без повного розпакування.
//!    - Рівень 3: хеш-резолвінг (SHA-1/SHA-512 через Modrinth, Murmur2 через CurseForge).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::{Mutex, RwLock};

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::instance::InstanceManager;
use launcher_core::model::{
    ArtifactHashes, ArtifactId, ArtifactKind, ArtifactOrigin, Compatibility, ContentPlatform,
    DetectionSignal, InstanceSuggestion, InterceptedArtifact, LoaderKind,
};
use launcher_core::runtime::EventSink;
use launcher_core::store::{sha1_hex_file, sha256_hex_file, sha512_hex_file};

use crate::curseforge::{CurseForgeClient, compute_cf_murmur2};
use crate::modrinth::ModrinthClient;

const TEMP_EXTENSIONS: &[&str] = &["crdownload", "part", "tmp", "opdownload", "download"];

/// 3-рівнева ідентифікація файлу `.jar` / `.mrpack` / `.zip` та підбір сумісних інстансів.
pub async fn resolve_artifact(
    path: &Path,
    instances_dir: &Path,
    http: &reqwest::Client,
    cf_api_key: Option<&str>,
) -> CoreResult<(InterceptedArtifact, Vec<InstanceSuggestion>)> {
    if !path.is_file() {
        return Err(CoreError::NotFound(path.display().to_string()));
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| CoreError::InvalidConfig("некоректне ім'я файлу".into()))?
        .to_owned();
    let size_bytes = tokio::fs::metadata(path)
        .await
        .map_err(|e| CoreError::io(path, e))?
        .len();

    let mut signals = Vec::new();

    // Рівень 1: метадані походження ОС.
    let origin = read_os_origin(path);
    if let Some(ref host) = origin.host_url
        && let Ok(parsed) = url::Url::parse(host)
        && let Some(domain) = parsed.host_str()
    {
        signals.push(DetectionSignal::OsOrigin {
            domain: domain.to_owned(),
        });
    }

    // Рівень 2: інспекція центрального каталогу ZIP.
    let path_owned = path.to_path_buf();
    let (kind_opt, archive_sigs) =
        tokio::task::spawn_blocking(move || inspect_zip_signatures(&path_owned))
            .await
            .map_err(|e| CoreError::Internal(format!("збій інспекції ZIP: {e}")))??;

    let Some(kind) = kind_opt else {
        return Err(CoreError::InvalidManifest(
            "файл не є модом, модпаком, ресурспаком або шейдерпаком Minecraft".into(),
        ));
    };
    for sig in archive_sigs {
        signals.push(DetectionSignal::ArchiveSignature { entry: sig });
    }

    // Рівень 3: обчислення хешів і резолвінг у каталогах.
    let sha1 = sha1_hex_file(path).await.ok();
    let sha256 = sha256_hex_file(path).await.ok();
    let sha512 = sha512_hex_file(path).await.ok();
    let murmur2 = {
        let p = path.to_path_buf();
        tokio::task::spawn_blocking(move || std::fs::read(&p).ok().map(|b| compute_cf_murmur2(&b)))
            .await
            .ok()
            .flatten()
    };

    let mut metadata = None;
    let mr = ModrinthClient::new(http.clone());
    if let Some(ref h512) = sha512
        && let Ok(Some(meta)) = mr.lookup_by_hash(h512, "sha512").await
    {
        signals.push(DetectionSignal::HashMatch {
            platform: ContentPlatform::Modrinth,
        });
        metadata = Some(meta);
    }
    if metadata.is_none()
        && let Some(ref h1) = sha1
        && let Ok(Some(meta)) = mr.lookup_by_hash(h1, "sha1").await
    {
        signals.push(DetectionSignal::HashMatch {
            platform: ContentPlatform::Modrinth,
        });
        metadata = Some(meta);
    }
    if metadata.is_none()
        && let Some(fp) = murmur2
    {
        let cf = CurseForgeClient::new(http.clone());
        if let Ok(Some(meta)) = cf.lookup_by_fingerprint(cf_api_key, fp).await {
            signals.push(DetectionSignal::HashMatch {
                platform: ContentPlatform::CurseForge,
            });
            metadata = Some(meta);
        }
    }

    let artifact = InterceptedArtifact {
        id: ArtifactId::new(),
        file_path: path.to_path_buf(),
        file_name,
        size_bytes,
        detected_at: Utc::now(),
        kind,
        origin,
        hashes: ArtifactHashes {
            sha1,
            sha256,
            sha512,
            murmur2,
        },
        metadata,
        signals,
    };

    let suggestions = compute_instance_suggestions(&artifact, instances_dir).await;
    Ok((artifact, suggestions))
}

/// Інспектує центральний каталог ZIP-файлу на сигнатури Minecraft-артефактів без розпакування.
pub fn inspect_zip_signatures(path: &Path) -> CoreResult<(Option<ArtifactKind>, Vec<String>)> {
    let file = std::fs::File::open(path).map_err(|e| CoreError::io(path, e))?;
    let Ok(archive) = zip::ZipArchive::new(file) else {
        return Ok((None, Vec::new()));
    };

    let mut loaders = Vec::new();
    let mut sigs = Vec::new();
    let mut has_mrpack = false;
    let mut has_cf = false;
    let mut has_prism = false;
    let mut has_pack_mcmeta = false;
    let mut has_shaders = false;

    for name in archive.file_names() {
        match name {
            "fabric.mod.json" => {
                if !loaders.contains(&LoaderKind::Fabric) {
                    loaders.push(LoaderKind::Fabric);
                }
                sigs.push(name.to_owned());
            }
            "quilt.mod.json" => {
                if !loaders.contains(&LoaderKind::Quilt) {
                    loaders.push(LoaderKind::Quilt);
                }
                sigs.push(name.to_owned());
            }
            "META-INF/neoforge.mods.toml" => {
                if !loaders.contains(&LoaderKind::NeoForge) {
                    loaders.push(LoaderKind::NeoForge);
                }
                sigs.push(name.to_owned());
            }
            "META-INF/mods.toml" | "mcmod.info" => {
                if !loaders.contains(&LoaderKind::Forge) {
                    loaders.push(LoaderKind::Forge);
                }
                sigs.push(name.to_owned());
            }
            "modrinth.index.json" => {
                has_mrpack = true;
                sigs.push(name.to_owned());
            }
            "manifest.json" => {
                has_cf = true;
                sigs.push(name.to_owned());
            }
            "mmc-pack.json" => {
                has_prism = true;
                sigs.push(name.to_owned());
            }
            "pack.mcmeta" => {
                has_pack_mcmeta = true;
                sigs.push(name.to_owned());
            }
            _ => {
                if name.starts_with("shaders/") && name.ends_with(".fsh") {
                    has_shaders = true;
                }
            }
        }
    }

    let kind = if has_mrpack {
        Some(ArtifactKind::ModrinthPack)
    } else if has_prism {
        Some(ArtifactKind::PrismInstance)
    } else if has_cf && loaders.is_empty() {
        Some(ArtifactKind::CurseForgePack)
    } else if !loaders.is_empty() {
        Some(ArtifactKind::Mod { loaders })
    } else if has_shaders {
        sigs.push("shaders/*.fsh".into());
        Some(ArtifactKind::ShaderPack)
    } else if has_pack_mcmeta {
        Some(ArtifactKind::ResourcePack)
    } else {
        None
    };

    Ok((kind, sigs))
}

/// Читання метаданих походження файлу від ОС (Рівень 1).
fn read_os_origin(path: &Path) -> ArtifactOrigin {
    let mut origin = ArtifactOrigin::default();

    #[cfg(unix)]
    {
        if let Ok(Some(bytes)) = xattr::get(path, "user.xdg.origin.url") {
            let s = String::from_utf8_lossy(&bytes).trim().to_owned();
            if !s.is_empty() {
                origin.host_url = Some(s);
            }
        }
        if let Ok(Some(bytes)) = xattr::get(path, "user.xdg.referrer.url") {
            let s = String::from_utf8_lossy(&bytes).trim().to_owned();
            if !s.is_empty() {
                origin.referrer_url = Some(s);
            }
        }
    }

    #[cfg(windows)]
    {
        let ads = format!("{}:Zone.Identifier", path.display());
        if let Ok(raw) = std::fs::read_to_string(ads) {
            for line in raw.lines() {
                if let Some(v) = line.strip_prefix("HostUrl=") {
                    origin.host_url = Some(v.trim().to_owned());
                } else if let Some(v) = line.strip_prefix("ReferrerUrl=") {
                    origin.referrer_url = Some(v.trim().to_owned());
                }
            }
        }
    }

    let check = |u: &str| -> Option<ContentPlatform> {
        let lc = u.to_ascii_lowercase();
        if lc.contains("modrinth.com") {
            Some(ContentPlatform::Modrinth)
        } else if lc.contains("curseforge.com") || lc.contains("forgecdn.net") {
            Some(ContentPlatform::CurseForge)
        } else {
            None
        }
    };

    origin.platform = origin
        .host_url
        .as_deref()
        .and_then(check)
        .or_else(|| origin.referrer_url.as_deref().and_then(check));

    origin
}

/// Ранжує локальні інстанси за сумісністю з перехопленим артефактом (`Exact` → `Partial` → `Unknown` → `Incompatible`).
pub async fn compute_instance_suggestions(
    artifact: &InterceptedArtifact,
    instances_dir: &Path,
) -> Vec<InstanceSuggestion> {
    let mgr = InstanceManager::new(instances_dir.to_path_buf());
    let Ok(instances) = mgr.list().await else {
        return Vec::new();
    };

    let art_loaders: Vec<LoaderKind> = artifact
        .metadata
        .as_ref()
        .filter(|m| !m.loaders.is_empty())
        .map(|m| m.loaders.clone())
        .unwrap_or_else(|| match &artifact.kind {
            ArtifactKind::Mod { loaders } => loaders.clone(),
            _ => Vec::new(),
        });

    let art_versions: &[String] = artifact
        .metadata
        .as_ref()
        .map(|m| m.game_versions.as_slice())
        .unwrap_or(&[]);

    let mut out: Vec<InstanceSuggestion> = instances
        .into_iter()
        .map(|inst| {
            let inst_loader = inst.loader.as_ref().map(|(k, _)| *k);
            let loader_name = inst_loader
                .map(LoaderKind::display_name)
                .unwrap_or("Vanilla");
            let reason = format!("{} · {loader_name}", inst.minecraft_version);

            let compat = if matches!(
                artifact.kind,
                ArtifactKind::ResourcePack | ArtifactKind::ShaderPack
            ) {
                if art_versions.is_empty()
                    || art_versions.iter().any(|v| v == &inst.minecraft_version)
                {
                    Compatibility::Exact
                } else {
                    Compatibility::Partial
                }
            } else if art_loaders.is_empty() && art_versions.is_empty() {
                Compatibility::Unknown
            } else {
                let loader_ok = art_loaders.is_empty()
                    || inst_loader.is_some_and(|il| {
                        art_loaders.contains(&il)
                            || (il == LoaderKind::Quilt && art_loaders.contains(&LoaderKind::Fabric))
                    });
                let version_ok = art_versions.is_empty()
                    || art_versions.iter().any(|v| v == &inst.minecraft_version);

                match (loader_ok, version_ok) {
                    (true, true) => Compatibility::Exact,
                    (true, false) | (false, true) => Compatibility::Partial,
                    (false, false) => Compatibility::Incompatible,
                }
            };

            InstanceSuggestion {
                instance_id: inst.id,
                name: inst.name,
                compatibility: compat,
                reason,
            }
        })
        .collect();

    out.sort_by(|a, b| {
        a.compatibility
            .cmp(&b.compatibility)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Фільтрує файли-кандидати для Smart Download Watcher.
pub fn is_candidate_download(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lc = ext.to_ascii_lowercase();
    if TEMP_EXTENSIONS.contains(&lc.as_str()) {
        return false;
    }
    matches!(lc.as_str(), "jar" | "mrpack" | "zip")
}

/// Керування фоновим Smart Download Watcher.
pub struct DownloadWatcherHandle {
    _watcher: RecommendedWatcher,
}

/// Запускає фоновий `notify`-watcher для папки `Downloads` + додаткових каталогів користувача.
#[allow(clippy::too_many_arguments)]
pub fn start_download_watcher(
    extra_dirs: Vec<PathBuf>,
    instances_dir: PathBuf,
    http: reqwest::Client,
    cf_api_key: Arc<RwLock<Option<String>>>,
    enabled: Arc<std::sync::atomic::AtomicBool>,
    dismissed_hashes: Arc<RwLock<HashSet<String>>>,
    pending: Arc<RwLock<std::collections::HashMap<ArtifactId, InterceptedArtifact>>>,
    sink: EventSink,
) -> CoreResult<DownloadWatcherHandle> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();

    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else {
            return;
        };
        if !matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Modify(_)
        ) {
            return;
        }
        for path in event.paths {
            if is_candidate_download(&path) {
                let _ = tx.send(path);
            }
        }
    })
    .map_err(|e| CoreError::Internal(format!("notify watcher: {e}")))?;

    let mut watch_dirs = Vec::new();
    if let Some(user_dirs) = directories::UserDirs::new()
        && let Some(dl) = user_dirs.download_dir()
    {
        watch_dirs.push(dl.to_path_buf());
    }
    for d in extra_dirs {
        if !watch_dirs.contains(&d) {
            watch_dirs.push(d);
        }
    }

    for dir in &watch_dirs {
        if dir.is_dir() {
            let _ = watcher.watch(dir, RecursiveMode::NonRecursive);
        }
    }

    let in_flight: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));

    tokio::spawn(async move {
        while let Some(path) = rx.recv().await {
            if !enabled.load(std::sync::atomic::Ordering::Relaxed) {
                continue;
            }
            {
                let mut guard = in_flight.lock().await;
                if !guard.insert(path.clone()) {
                    continue;
                }
            }

            let instances_dir = instances_dir.clone();
            let http = http.clone();
            let cf_api_key = Arc::clone(&cf_api_key);
            let dismissed_hashes = Arc::clone(&dismissed_hashes);
            let pending = Arc::clone(&pending);
            let sink = sink.clone();
            let in_flight = Arc::clone(&in_flight);

            tokio::spawn(async move {
                // Стабілізація файлу (~700 мс, доки розмір перестане рости).
                if wait_for_stable_file(&path).await {
                    let api_key = cf_api_key.read().await.clone();
                    if let Ok((artifact, suggestions)) =
                        resolve_artifact(&path, &instances_dir, &http, api_key.as_deref()).await
                    {
                        let sha_opt = artifact.hashes.sha256.clone();
                        let already_dismissed = match &sha_opt {
                            Some(h) => dismissed_hashes.read().await.contains(h),
                            None => false,
                        };
                        let already_pending = pending.read().await.values().any(|a| {
                            a.file_path == artifact.file_path
                                || (sha_opt.is_some() && a.hashes.sha256 == sha_opt)
                        });

                        if !already_dismissed && !already_pending {
                            pending
                                .write()
                                .await
                                .insert(artifact.id, artifact.clone());
                            sink.emit(CoreEvent::ArtifactIntercepted {
                                artifact: Box::new(artifact),
                                suggested_instances: suggestions,
                            })
                            .await;
                        }
                    }
                }
                in_flight.lock().await.remove(&path);
            });
        }
    });

    Ok(DownloadWatcherHandle { _watcher: watcher })
}

async fn wait_for_stable_file(path: &Path) -> bool {
    let mut prev_size = None;
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(450)).await;
        let Ok(meta) = tokio::fs::metadata(path).await else {
            return false;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        if prev_size == Some(meta.len()) {
            return true;
        }
        prev_size = Some(meta.len());
    }
    prev_size.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use uuid::Uuid;

    #[test]
    fn identifies_fabric_mod_jar_and_ignores_plain_zip() {
        let dir = std::env::temp_dir().join(format!("exm_int_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Fabric mod JAR
        let mod_jar = dir.join("sodium.jar");
        {
            let f = std::fs::File::create(&mod_jar).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("fabric.mod.json", opts).unwrap();
            zw.write_all(br#"{"schemaVersion":1,"id":"sodium"}"#).unwrap();
            zw.finish().unwrap();
        }
        let (kind, sigs) = inspect_zip_signatures(&mod_jar).unwrap();
        assert_eq!(
            kind,
            Some(ArtifactKind::Mod {
                loaders: vec![LoaderKind::Fabric]
            })
        );
        assert!(sigs.contains(&"fabric.mod.json".to_owned()));

        // Random non-MC zip
        let random_zip = dir.join("photos.zip");
        {
            let f = std::fs::File::create(&random_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("vacation.jpg", opts).unwrap();
            zw.write_all(b"jpegdata").unwrap();
            zw.finish().unwrap();
        }
        let (kind2, _) = inspect_zip_signatures(&random_zip).unwrap();
        assert!(kind2.is_none());

        assert!(is_candidate_download(Path::new("/tmp/foo.jar")));
        assert!(!is_candidate_download(Path::new("/tmp/foo.jar.crdownload")));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
