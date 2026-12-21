//! Резолвінг і встановлення мод-лоадерів: Fabric, Quilt, NeoForge та Forge.
//!
//! - Fabric (`meta.fabricmc.net/v2`) і Quilt (`meta.quiltmc.org/v3`): пряме злиття JSON-профілю.
//! - NeoForge і Forge (1.13+): завантаження installer JAR, парсинг `install_profile.json` +
//!   `version.json`, завантаження бібліотек інсталятора та запуск client-side процесорів локальною Java.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use crate::meta::{
    ArgumentValue, Arguments, Library, VersionDetails, maven_coordinate_to_path,
};
use exm_core::model::{LoaderKind, TaskId, TaskStage};
use exm_net::net_job::{DownloadItem, NetJob};
use exm_core::task::EventSink;
use crate::store::{LibraryStore, is_cached_file_valid_hashes};

const FABRIC_META_BASE: &str = "https://meta.fabricmc.net/v2";
const QUILT_META_BASE: &str = "https://meta.quiltmc.org/v3";
const NEOFORGE_VERSIONS_URL: &str =
    "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge";
const NEOFORGE_MAVEN_BASE: &str = "https://maven.neoforged.net/releases";
const FORGE_PROMOTIONS_URL: &str =
    "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const FORGE_MAVEN_BASE: &str = "https://maven.minecraftforge.net";

#[derive(Debug, Deserialize)]
struct FabricLoaderEntry {
    loader: FabricLoaderMeta,
}

#[derive(Debug, Deserialize)]
struct FabricLoaderMeta {
    version: String,
    #[serde(default)]
    stable: bool,
}

#[derive(Debug, Deserialize)]
struct QuiltLoaderEntry {
    loader: QuiltLoaderMeta,
}

#[derive(Debug, Deserialize)]
struct QuiltLoaderMeta {
    version: String,
}

#[derive(Debug, Deserialize)]
struct NeoForgeVersionsResp {
    #[serde(default)]
    versions: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ForgePromotions {
    #[serde(default)]
    promos: BTreeMap<String, String>,
}

/// Профіль-оверлей лоадера (Fabric/Quilt/NeoForge/Forge `version.json`), що накладається поверх vanilla `VersionDetails`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderOverlay {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub main_class: Option<String>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub arguments: Option<Arguments>,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
}

/// Вміст `install_profile.json` всередині інсталятора Forge / NeoForge.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallProfile {
    #[serde(default)]
    data: HashMap<String, InstallDataEntry>,
    #[serde(default)]
    processors: Vec<InstallProcessor>,
    #[serde(default)]
    libraries: Vec<Library>,
}

#[derive(Debug, Clone, Deserialize)]
struct InstallDataEntry {
    #[serde(default)]
    client: String,
}

#[derive(Debug, Clone, Deserialize)]
struct InstallProcessor {
    #[serde(default)]
    sides: Vec<String>,
    jar: String,
    #[serde(default)]
    classpath: Vec<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    outputs: HashMap<String, String>,
}

/// Перевіряє базову сумісність мод-лоадера з версією Minecraft, щоб завчасно відсікати
/// явно несумісні комбінації (наприклад, `1.12.2` + `Fabric`/`Quilt`/`NeoForge`) із людським повідомленням (#5, ex-#33).
pub fn validate_loader_compatibility(loader: LoaderKind, mc_version: &str) -> CoreResult<()> {
    let mc = mc_version.trim();
    if let Some(rest) = mc.strip_prefix("1.") {
        let mut parts = rest.split('.');
        if let Some(minor) = parts.next().and_then(|p| p.parse::<u32>().ok()) {
            let patch = parts
                .next()
                .and_then(|p| p.parse::<u32>().ok())
                .unwrap_or(0);
            match loader {
                LoaderKind::Fabric | LoaderKind::Quilt if minor < 14 => {
                    return Err(CoreError::InvalidManifest(format!(
                        "{} не підтримує Minecraft {mc} (потрібна версія 1.14 або новіша). Для {mc} оберіть Forge або Vanilla.",
                        loader.display_name()
                    )));
                }
                LoaderKind::NeoForge if (minor, patch) < (20, 2) => {
                    return Err(CoreError::InvalidManifest(format!(
                        "NeoForge не підтримує Minecraft {mc} (потрібна версія 1.20.2 або новіша). Для {mc} оберіть Forge або Fabric."
                    )));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Повертає список доступних версій лоадера для вказаної версії Minecraft (новіші спершу).
pub async fn list_loader_versions(
    http: &reqwest::Client,
    loader: LoaderKind,
    mc_version: &str,
) -> CoreResult<Vec<String>> {
    let mc = mc_version.trim();
    if validate_loader_compatibility(loader, mc).is_err() {
        return Ok(Vec::new());
    }
    match loader {
        LoaderKind::Vanilla | LoaderKind::LiteLoader => Ok(Vec::new()),
        LoaderKind::Fabric => {
            let url = format!("{FABRIC_META_BASE}/versions/loader/{mc}");
            let resp = http.get(&url).send().await?;
            if resp.status() == reqwest::StatusCode::BAD_REQUEST
                || resp.status() == reqwest::StatusCode::NOT_FOUND
            {
                return Ok(Vec::new());
            }
            let entries: Vec<FabricLoaderEntry> = resp.error_for_status()?.json().await?;
            let mut stable: Vec<String> = entries
                .iter()
                .filter(|e| e.loader.stable)
                .map(|e| e.loader.version.clone())
                .collect();
            let unstable: Vec<String> = entries
                .iter()
                .filter(|e| !e.loader.stable)
                .map(|e| e.loader.version.clone())
                .collect();
            stable.extend(unstable);
            Ok(stable)
        }
        LoaderKind::Quilt => {
            let url = format!("{QUILT_META_BASE}/versions/loader/{mc}");
            let resp = http.get(&url).send().await?;
            if resp.status() == reqwest::StatusCode::BAD_REQUEST
                || resp.status() == reqwest::StatusCode::NOT_FOUND
            {
                return Ok(Vec::new());
            }
            let entries: Vec<QuiltLoaderEntry> = resp.error_for_status()?.json().await?;
            Ok(entries.into_iter().map(|e| e.loader.version).collect())
        }
        LoaderKind::NeoForge => {
            let resp: NeoForgeVersionsResp = http
                .get(NEOFORGE_VERSIONS_URL)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let prefix = neoforge_version_prefix(mc);
            let mut matched: Vec<String> = resp
                .versions
                .into_iter()
                .filter(|v| {
                    prefix
                        .as_deref()
                        .is_some_and(|p| v.starts_with(p))
                })
                .collect();
            matched.reverse();
            Ok(matched)
        }
        LoaderKind::Forge => {
            let promos: ForgePromotions = http
                .get(FORGE_PROMOTIONS_URL)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let mut versions = Vec::new();
            for suffix in ["recommended", "latest"] {
                let key = format!("{mc}-{suffix}");
                if let Some(ver) = promos.promos.get(&key)
                    && !versions.contains(ver)
                {
                    versions.push(ver.clone());
                }
            }
            Ok(versions)
        }
    }
}

/// Обчислює префікс версії NeoForge для версії Minecraft (`1.21.4` → `"21.4."`, `1.21` → `"21.0."`).
pub fn neoforge_version_prefix(mc_version: &str) -> Option<String> {
    let rest = mc_version.strip_prefix("1.")?;
    let mut parts = rest.split('.');
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    Some(format!("{minor}.{patch}."))
}

/// Розв'язує версію лоадера, завантажує профіль/інсталятор, виконує процесори (для Forge/NeoForge)
/// і накладає оверлей поверх `base_details`.
#[allow(clippy::too_many_arguments)]
pub async fn resolve_and_install_loader(
    http: &reqwest::Client,
    meta_dir: &Path,
    libraries: &LibraryStore,
    java_path: Option<&Path>,
    base_details: VersionDetails,
    loader: LoaderKind,
    requested_version: &str,
    task_id: TaskId,
    sink: Option<&EventSink>,
    cancel: CancellationToken,
) -> CoreResult<VersionDetails> {
    if loader == LoaderKind::Vanilla {
        return Ok(base_details);
    }

    let mc_ver = base_details.id.clone();
    validate_loader_compatibility(loader, &mc_ver)?;
    let resolved_ver = if requested_version.trim().is_empty()
        || requested_version.eq_ignore_ascii_case("latest")
    {
        let versions = list_loader_versions(http, loader, &mc_ver).await?;
        versions.into_iter().next().ok_or_else(|| {
            CoreError::InvalidManifest(format!(
                "не знайдено сумісну версію {} для Minecraft {mc_ver}",
                loader.display_name()
            ))
        })?
    } else {
        requested_version.trim().to_owned()
    };

    match loader {
        LoaderKind::Fabric | LoaderKind::Quilt => {
            let overlay = fetch_fabric_or_quilt_overlay(
                http,
                meta_dir,
                loader,
                &mc_ver,
                &resolved_ver,
            )
            .await?;
            Ok(merge_overlay(base_details, overlay))
        }
        LoaderKind::NeoForge | LoaderKind::Forge => {
            let java = java_path.ok_or_else(|| {
                CoreError::JavaNotFound(format!(
                    "потрібна Java для запуску інсталятора {} {resolved_ver}",
                    loader.display_name()
                ))
            })?;
            let overlay = install_forge_family(
                http,
                meta_dir,
                libraries,
                java,
                &base_details,
                loader,
                &resolved_ver,
                task_id,
                sink,
                cancel,
            )
            .await?;
            Ok(merge_overlay(base_details, overlay))
        }
        LoaderKind::Vanilla => Ok(base_details),
        LoaderKind::LiteLoader => Err(CoreError::NotImplemented("LiteLoader")),
    }
}

async fn fetch_fabric_or_quilt_overlay(
    http: &reqwest::Client,
    meta_dir: &Path,
    loader: LoaderKind,
    mc_ver: &str,
    loader_ver: &str,
) -> CoreResult<LoaderOverlay> {
    let prefix = match loader {
        LoaderKind::Fabric => "fabric",
        LoaderKind::Quilt => "quilt",
        _ => unreachable!(),
    };
    let cache_path = meta_dir
        .join("loaders")
        .join(format!("{prefix}-{mc_ver}-{loader_ver}.json"));

    if let Ok(raw) = tokio::fs::read_to_string(&cache_path).await
        && let Ok(parsed) = serde_json::from_str::<LoaderOverlay>(&raw)
    {
        return Ok(parsed);
    }

    let url = match loader {
        LoaderKind::Fabric => {
            format!("{FABRIC_META_BASE}/versions/loader/{mc_ver}/{loader_ver}/profile/json")
        }
        LoaderKind::Quilt => {
            format!("{QUILT_META_BASE}/versions/loader/{mc_ver}/{loader_ver}/profile/json")
        }
        _ => unreachable!(),
    };

    let resp = http.get(&url).send().await?;
    if resp.status() == reqwest::StatusCode::BAD_REQUEST
        || resp.status() == reqwest::StatusCode::NOT_FOUND
    {
        return Err(CoreError::InvalidManifest(format!(
            "Лоадер {} {loader_ver} несумісний або відсутній для Minecraft {mc_ver}.",
            loader.display_name()
        )));
    }
    let bytes = resp.error_for_status()?.bytes().await?;
    let overlay: LoaderOverlay = serde_json::from_slice(&bytes)?;
    let _ = atomic::write_bytes(&cache_path, &bytes).await;
    Ok(overlay)
}

#[allow(clippy::too_many_arguments)]
async fn install_forge_family(
    http: &reqwest::Client,
    meta_dir: &Path,
    libraries: &LibraryStore,
    java_path: &Path,
    base_details: &VersionDetails,
    loader: LoaderKind,
    loader_ver: &str,
    task_id: TaskId,
    sink: Option<&EventSink>,
    cancel: CancellationToken,
) -> CoreResult<LoaderOverlay> {
    let mc_ver = &base_details.id;
    let slug = match loader {
        LoaderKind::NeoForge => format!("neoforge-{loader_ver}"),
        LoaderKind::Forge => format!("forge-{mc_ver}-{loader_ver}"),
        _ => unreachable!(),
    };

    let installer_url = match loader {
        LoaderKind::NeoForge => format!(
            "{NEOFORGE_MAVEN_BASE}/net/neoforged/neoforge/{loader_ver}/neoforge-{loader_ver}-installer.jar"
        ),
        LoaderKind::Forge => format!(
            "{FORGE_MAVEN_BASE}/net/minecraftforge/forge/{mc_ver}-{loader_ver}/forge-{mc_ver}-{loader_ver}-installer.jar"
        ),
        _ => unreachable!(),
    };

    let loaders_dir = meta_dir.join("loaders");
    let installer_path = loaders_dir.join(format!("{slug}-installer.jar"));
    let version_cache = loaders_dir.join(format!("{slug}-version.json"));
    let installed_marker = loaders_dir.join(format!("{slug}.installed"));

    // Якщо інсталятор уже відпрацював раніше — повертаємо закешований version.json.
    if installed_marker.is_file()
        && let Ok(raw) = tokio::fs::read_to_string(&version_cache).await
        && let Ok(overlay) = serde_json::from_str::<LoaderOverlay>(&raw)
    {
        return Ok(overlay);
    }

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::Installing,
            bytes_done: 0,
            bytes_total: None,
        })
        .await;
    }

    // 1. Завантажуємо installer JAR.
    if !installer_path.is_file() {
        NetJob::new(vec![DownloadItem {
            url: installer_url,
            dest: installer_path.clone(),
            sha1: None,
            sha256: None,
            size: None,
        }])
        .execute_with_progress(http, task_id, TaskStage::Downloading, sink, cancel.clone())
        .await?;
    }

    // 2. Витягуємо `version.json` та `install_profile.json` з архіву інсталятора.
    let extract_dir = loaders_dir.join(format!("{slug}-extract"));
    let installer_clone = installer_path.clone();
    let extract_clone = extract_dir.clone();

    let (overlay, profile) = tokio::task::spawn_blocking(
        move || -> CoreResult<(LoaderOverlay, Option<InstallProfile>)> {
            let file =
                std::fs::File::open(&installer_clone).map_err(|e| CoreError::io(&installer_clone, e))?;
            let mut archive = zip::ZipArchive::new(file).map_err(|e| {
                CoreError::InvalidManifest(format!("пошкоджений installer JAR: {e}"))
            })?;

            let mut version_json_raw = String::new();
            let mut profile_json_raw = Option::<String>::None;

            if let Ok(mut f) = archive.by_name("version.json") {
                f.read_to_string(&mut version_json_raw)
                    .map_err(|e| CoreError::io(&installer_clone, e))?;
            }
            if let Ok(mut f) = archive.by_name("install_profile.json") {
                let mut s = String::new();
                f.read_to_string(&mut s)
                    .map_err(|e| CoreError::io(&installer_clone, e))?;
                profile_json_raw = Some(s);
            }

            // Розпаковуємо `data/` та `maven/` всередину extract_dir для процесорів.
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index(i)
                    .map_err(|e| CoreError::InvalidManifest(format!("ZIP entry: {e}")))?;
                let name = entry.name().to_owned();
                if entry.is_dir() || (!name.starts_with("data/") && !name.starts_with("maven/")) {
                    continue;
                }
                let dest = safe_join(&extract_clone, Path::new(&name))?;
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
                }
                let mut out =
                    std::fs::File::create(&dest).map_err(|e| CoreError::io(&dest, e))?;
                std::io::copy(&mut entry, &mut out).map_err(|e| CoreError::io(&dest, e))?;
            }

            let overlay: LoaderOverlay = if !version_json_raw.is_empty() {
                serde_json::from_str(&version_json_raw)?
            } else {
                return Err(CoreError::InvalidManifest(
                    "інсталятор не містить version.json (старий формат Forge < 1.13)".into(),
                ));
            };

            let profile = match profile_json_raw {
                Some(raw) => Some(serde_json::from_str::<InstallProfile>(&raw)?),
                None => None,
            };

            Ok((overlay, profile))
        },
    )
    .await
    .map_err(|e| CoreError::Internal(format!("збій розбору інсталятора: {e}")))??;

    // Копіюємо вкладені файли з `maven/` в глобальний `libraries/` (деякі білди пакують їх локально).
    let bundled_maven = extract_dir.join("maven");
    if bundled_maven.is_dir() {
        copy_dir_recursive(&bundled_maven, &libraries.root).await?;
    }

    // 3. Завантажуємо бібліотеки інсталятора + профільні бібліотеки.
    if let Some(profile) = profile {
        let mut dl_items = Vec::new();
        let mut seen = HashSet::new();
        let default_maven = match loader {
            LoaderKind::NeoForge => NEOFORGE_MAVEN_BASE,
            _ => FORGE_MAVEN_BASE,
        };

        for lib in profile.libraries.iter().chain(overlay.libraries.iter()) {
            if let Some((rel, mut art)) = lib.primary_artifact()? {
                let dest = libraries.library_path(&rel)?;
                if art.url.is_empty() {
                    art.url = format!("{}/{rel}", default_maven.trim_end_matches('/'));
                }
                if seen.insert(dest.clone())
                    && !is_cached_file_valid_hashes(&dest, art.sha1.as_deref(), None, art.size)
                        .await?
                {
                    // Якщо файл не в локальному кеші, додаємо до завантаження.
                    if !dest.is_file() {
                        dl_items.push(DownloadItem {
                            url: art.url,
                            dest,
                            sha1: art.sha1,
                            sha256: None,
                            size: art.size,
                        });
                    }
                }
            }
        }

        if !dl_items.is_empty() {
            NetJob::new(dl_items)
                .execute_with_progress(http, task_id, TaskStage::Downloading, sink, cancel.clone())
                .await?;
        }

        // 4. Запускаємо client-side процесори інсталятора.
        if let Some(s) = sink {
            s.emit(CoreEvent::TaskProgress {
                task_id,
                stage: TaskStage::Installing,
                bytes_done: 0,
                bytes_total: Some(profile.processors.len() as u64),
            })
            .await;
        }

        let client_jar = libraries.client_jar_path(mc_ver)?;
        let mut data_map: HashMap<String, String> = HashMap::new();
        data_map.insert("SIDE".into(), "client".into());
        data_map.insert("MINECRAFT_JAR".into(), client_jar.display().to_string());
        data_map.insert("ROOT".into(), libraries.root.display().to_string());
        data_map.insert("INSTALLER".into(), installer_path.display().to_string());

        for (key, entry) in &profile.data {
            let val = resolve_installer_value(&entry.client, libraries, &extract_dir)?;
            data_map.insert(key.clone(), val);
        }

        for (idx, proc_def) in profile.processors.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if !proc_def.sides.is_empty()
                && !proc_def
                    .sides
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case("client"))
            {
                continue;
            }

            // Перевіряємо, чи всі очікувані `outputs` уже згенеровані й мають правильний SHA-1.
            if !proc_def.outputs.is_empty() {
                let mut all_valid = true;
                for (out_key, sha_key) in &proc_def.outputs {
                    let out_path_str =
                        expand_processor_arg(out_key, &data_map, libraries, &extract_dir)?;
                    let expected_sha =
                        expand_processor_arg(sha_key, &data_map, libraries, &extract_dir)?;
                    let clean_sha = expected_sha.trim_matches('\'');
                    if !crate::store::verify_sha1_file(Path::new(&out_path_str), clean_sha).await? {
                        all_valid = false;
                        break;
                    }
                }
                if all_valid {
                    continue;
                }
            }

            run_installer_processor(
                java_path,
                proc_def,
                &data_map,
                libraries,
                &extract_dir,
            )
            .await?;

            if let Some(s) = sink {
                s.emit(CoreEvent::TaskProgress {
                    task_id,
                    stage: TaskStage::Installing,
                    bytes_done: (idx + 1) as u64,
                    bytes_total: Some(profile.processors.len() as u64),
                })
                .await;
            }
        }
    }

    atomic::write_json(&version_cache, &overlay).await?;
    atomic::write_bytes(&installed_marker, b"ok").await?;
    let _ = tokio::fs::remove_dir_all(&extract_dir).await;

    Ok(overlay)
}

fn resolve_installer_value(
    raw: &str,
    libraries: &LibraryStore,
    extract_dir: &Path,
) -> CoreResult<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        let coord = &trimmed[1..trimmed.len() - 1];
        let rel = maven_coordinate_to_path(coord)?;
        let p = libraries.library_path(&rel)?;
        return Ok(p.display().to_string());
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return Ok(trimmed[1..trimmed.len() - 1].to_owned());
    }
    if let Some(rel) = trimmed.strip_prefix('/') {
        let p = safe_join(extract_dir, Path::new(rel))?;
        return Ok(p.display().to_string());
    }
    Ok(trimmed.to_owned())
}

fn expand_processor_arg(
    arg: &str,
    data: &HashMap<String, String>,
    libraries: &LibraryStore,
    extract_dir: &Path,
) -> CoreResult<String> {
    if arg.starts_with('[') && arg.ends_with(']') {
        return resolve_installer_value(arg, libraries, extract_dir);
    }
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('}') {
            let key = &after[..end];
            if let Some(val) = data.get(key) {
                out.push_str(val);
            } else {
                out.push('{');
                out.push_str(key);
                out.push('}');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    Ok(out)
}

async fn run_installer_processor(
    java_path: &Path,
    proc_def: &InstallProcessor,
    data: &HashMap<String, String>,
    libraries: &LibraryStore,
    extract_dir: &Path,
) -> CoreResult<()> {
    let main_jar_rel = maven_coordinate_to_path(&proc_def.jar)?;
    let main_jar_path = libraries.library_path(&main_jar_rel)?;

    let main_class = read_jar_main_class(&main_jar_path).await?;

    #[cfg(windows)]
    const SEP: &str = ";";
    #[cfg(not(windows))]
    const SEP: &str = ":";

    let mut cp_entries = vec![main_jar_path.display().to_string()];
    for coord in &proc_def.classpath {
        let rel = maven_coordinate_to_path(coord)?;
        let p = libraries.library_path(&rel)?;
        cp_entries.push(p.display().to_string());
    }
    let cp = cp_entries.join(SEP);

    let mut resolved_args = Vec::with_capacity(proc_def.args.len());
    for arg in &proc_def.args {
        resolved_args.push(expand_processor_arg(arg, data, libraries, extract_dir)?);
    }

    let mut cmd = tokio::process::Command::new(java_path);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let output = cmd
        .arg("-cp")
        .arg(&cp)
        .arg(&main_class)
        .args(&resolved_args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| CoreError::LaunchFailed(format!("процесор {main_class}: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(CoreError::LaunchFailed(format!(
            "процесор інсталятора `{main_class}` завершився з помилкою ({:?}): {} {}",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        )));
    }

    Ok(())
}

async fn read_jar_main_class(jar_path: &Path) -> CoreResult<String> {
    let path = jar_path.to_path_buf();
    tokio::task::spawn_blocking(move || -> CoreResult<String> {
        let file = std::fs::File::open(&path).map_err(|e| CoreError::io(&path, e))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CoreError::InvalidManifest(format!("JAR {}: {e}", path.display())))?;
        let mut manifest = archive
            .by_name("META-INF/MANIFEST.MF")
            .map_err(|_| CoreError::InvalidManifest(format!("немає MANIFEST.MF у {}", path.display())))?;
        let mut raw = String::new();
        manifest
            .read_to_string(&mut raw)
            .map_err(|e| CoreError::io(&path, e))?;

        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("Main-Class:") {
                let cls = rest.trim();
                if !cls.is_empty() {
                    return Ok(cls.to_owned());
                }
            }
        }
        Err(CoreError::InvalidManifest(format!(
            "у MANIFEST.MF {} відсутній Main-Class",
            path.display()
        )))
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій читання MANIFEST.MF: {e}")))?
}

/// Накладає профіль лоадера поверх базового `VersionDetails` Minecraft.
///
/// Бібліотеки лоадера мають пріоритет над ванільними (дедуплікація за `group:artifact[:classifier]`),
/// `mainClass` замінюється, а `arguments.game`/`arguments.jvm` об'єднуються.
pub fn merge_overlay(mut base: VersionDetails, overlay: LoaderOverlay) -> VersionDetails {
    if let Some(mc) = overlay.main_class
        && !mc.trim().is_empty()
    {
        base.main_class = mc;
    }

    // Ключ бібліотеки без версії (`group:artifact[:classifier]`), щоб лоадер перекривав старіші версії (напр. ASM).
    let mut seen_keys = HashSet::new();
    let mut merged_libs = Vec::with_capacity(overlay.libraries.len() + base.libraries.len());

    for lib in overlay.libraries {
        seen_keys.insert(library_dedup_key(&lib.name));
        merged_libs.push(lib);
    }
    for lib in base.libraries {
        if !seen_keys.contains(&library_dedup_key(&lib.name)) {
            merged_libs.push(lib);
        }
    }
    base.libraries = merged_libs;

    if let Some(ov_args) = overlay.arguments {
        let mut base_args = base.arguments.take().unwrap_or_else(|| {
            let mut a = Arguments::default();
            if let Some(legacy) = base.minecraft_arguments.take() {
                a.game = legacy
                    .split_whitespace()
                    .map(|s| ArgumentValue::Simple(s.to_owned()))
                    .collect();
            }
            a.jvm = vec![
                ArgumentValue::Simple("-Djava.library.path=${natives_directory}".into()),
                ArgumentValue::Simple("-cp".into()),
                ArgumentValue::Simple("${classpath}".into()),
            ];
            a
        });
        base_args.jvm.extend(ov_args.jvm);
        base_args.game.extend(ov_args.game);
        base.arguments = Some(base_args);
    } else if let Some(ov_legacy) = overlay.minecraft_arguments
        && !ov_legacy.trim().is_empty()
    {
        base.minecraft_arguments = Some(ov_legacy);
    }

    base
}

fn library_dedup_key(coord: &str) -> String {
    let main_part = coord.split_once('@').map_or(coord, |(l, _)| l);
    let parts: Vec<&str> = main_part.split(':').collect();
    match parts.as_slice() {
        [group, artifact, _ver] => format!("{group}:{artifact}"),
        [group, artifact, _ver, classifier] => format!("{group}:{artifact}:{classifier}"),
        _ => coord.to_owned(),
    }
}

async fn copy_dir_recursive(src: &Path, dst: &Path) -> CoreResult<()> {
    let src = src.to_path_buf();
    let dst = dst.to_path_buf();
    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        copy_dir_sync(&src, &dst)
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій копіювання директорії: {e}")))?
}

fn copy_dir_sync(src: &Path, dst: &Path) -> CoreResult<()> {
    std::fs::create_dir_all(dst).map_err(|e| CoreError::io(dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| CoreError::io(src, e))? {
        let entry = entry.map_err(|e| CoreError::io(src, e))?;
        let ty = entry.file_type().map_err(|e| CoreError::io(entry.path(), e))?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_sync(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), &target).map_err(|e| CoreError::io(&target, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::{AssetIndexRef, VersionDownloads};

    #[test]
    fn computes_neoforge_prefix_correctly() {
        assert_eq!(neoforge_version_prefix("1.21.4").as_deref(), Some("21.4."));
        assert_eq!(neoforge_version_prefix("1.21").as_deref(), Some("21.0."));
        assert_eq!(neoforge_version_prefix("1.20.4").as_deref(), Some("20.4."));
        assert_eq!(neoforge_version_prefix("24w14a"), None);
    }

    #[test]
    fn merges_fabric_overlay_and_dedups_libraries() {
        let base = VersionDetails {
            id: "1.21.4".into(),
            main_class: "net.minecraft.client.main.Main".into(),
            asset_index: AssetIndexRef {
                id: "19".into(),
                sha1: "00".into(),
                size: 1,
                total_size: 1,
                url: "u".into(),
            },
            assets: Some("19".into()),
            downloads: VersionDownloads::default(),
            libraries: vec![
                Library {
                    name: "org.ow2.asm:asm:9.3".into(),
                    downloads: None,
                    natives: BTreeMap::new(),
                    rules: vec![],
                    url: None,
                    extract: None,
                },
                Library {
                    name: "com.google.guava:guava:32.1.2-jre".into(),
                    downloads: None,
                    natives: BTreeMap::new(),
                    rules: vec![],
                    url: None,
                    extract: None,
                },
            ],
            arguments: Some(Arguments {
                game: vec![ArgumentValue::Simple("--version".into())],
                jvm: vec![ArgumentValue::Simple("-cp".into())],
            }),
            minecraft_arguments: None,
            java_version: None,
        };

        let overlay = LoaderOverlay {
            id: "fabric-loader-0.16.10-1.21.4".into(),
            main_class: Some("net.fabricmc.loader.impl.launch.knot.KnotClient".into()),
            libraries: vec![
                Library {
                    name: "org.ow2.asm:asm:9.7.1".into(),
                    downloads: None,
                    natives: BTreeMap::new(),
                    rules: vec![],
                    url: Some("https://maven.fabricmc.net/".into()),
                    extract: None,
                },
                Library {
                    name: "net.fabricmc:fabric-loader:0.16.10".into(),
                    downloads: None,
                    natives: BTreeMap::new(),
                    rules: vec![],
                    url: Some("https://maven.fabricmc.net/".into()),
                    extract: None,
                },
            ],
            arguments: Some(Arguments {
                game: vec![],
                jvm: vec![ArgumentValue::Simple("-DFabricMcEmu=net.minecraft.client.main.Main".into())],
            }),
            minecraft_arguments: None,
        };

        let merged = merge_overlay(base, overlay);
        assert_eq!(merged.main_class, "net.fabricmc.loader.impl.launch.knot.KnotClient");
        assert_eq!(merged.libraries.len(), 3);
        assert!(merged.libraries.iter().any(|l| l.name == "org.ow2.asm:asm:9.7.1"));
        assert!(!merged.libraries.iter().any(|l| l.name == "org.ow2.asm:asm:9.3"));
        assert_eq!(merged.arguments.as_ref().unwrap().jvm.len(), 2);
    }

    #[test]
    fn validates_loader_compatibility_with_mc_version() {
        assert!(validate_loader_compatibility(LoaderKind::Fabric, "1.12.2").is_err());
        assert!(validate_loader_compatibility(LoaderKind::Quilt, "1.12.2").is_err());
        assert!(validate_loader_compatibility(LoaderKind::NeoForge, "1.12.2").is_err());
        assert!(validate_loader_compatibility(LoaderKind::NeoForge, "1.20.1").is_err());
        assert!(validate_loader_compatibility(LoaderKind::Forge, "1.12.2").is_ok());
        assert!(validate_loader_compatibility(LoaderKind::Vanilla, "1.12.2").is_ok());
        assert!(validate_loader_compatibility(LoaderKind::Fabric, "1.14").is_ok());
        assert!(validate_loader_compatibility(LoaderKind::Fabric, "1.21.4").is_ok());
        assert!(validate_loader_compatibility(LoaderKind::NeoForge, "1.20.2").is_ok());
        assert!(validate_loader_compatibility(LoaderKind::Fabric, "26.1").is_ok());

        let msg = validate_loader_compatibility(LoaderKind::Fabric, "1.12.2")
            .unwrap_err()
            .to_string();
        assert!(msg.contains("1.12.2"));
        assert!(msg.contains("Forge"));
    }
}
