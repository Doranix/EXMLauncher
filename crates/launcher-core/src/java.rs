//! Пошук, перевірка, видалення та динамічне автозавантаження середовищ Java (Eclipse Adoptium API v3).
//!
//! Особливості:
//! - Динамічний список доступних версій через `/v3/info/available_releases` (включно з Java 25+ без хардкоду);
//! - Фолбек `jre` → `jdk` (GA → EA), якщо для найновішої версії Adoptium ще не опублікував окремий JRE;
//! - Канонічна дедуплікація (`canonicalize`), класифікація `Managed` / `Custom` / `System` та підрахунок розміру;
//! - Безпечне видалення лише `Managed`-рантаймів усередині каталогу лаунчера;
//! - Атомарне розпакування через тимчасову папку, щоб скасоване завантаження не лишало битих файлів.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::contract::CoreEvent;
use crate::error::{CoreError, CoreResult};
use crate::fs::safe_join;
use crate::model::{TaskId, TaskStage};
use crate::net_job::{DownloadItem, NetJob};
use crate::runtime::EventSink;

/// Походження знайденої інсталяції Java.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum JavaSource {
    /// Завантажена самим лаунчером у `java/` (можна безпечно видалити).
    Managed,
    /// Додана користувачем вручну (можна прибрати зі списку, файли не видаляються).
    Custom,
    /// Виявлена автоматично в системі (`PATH`, `/usr/lib/jvm`, SDKMAN тощо).
    #[default]
    System,
}

/// Інформація про знайдену інсталяцію Java.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JavaInstallation {
    pub path: PathBuf,
    pub major_version: u32,
    pub version: String,
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub source: JavaSource,
    /// Розмір директорії рантайму на диску (для `Managed`).
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

/// Динамічний список доступних релізів Java з Eclipse Adoptium API v3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableJavaReleases {
    /// Усі доступні feature-версії (від найновішої до найстарішої, напр. `[25, 24, ..., 8]`).
    pub available_releases: Vec<u32>,
    /// Доступні LTS-версії (від найновішої до найстарішої, напр. `[25, 21, 17, 11, 8]`).
    pub available_lts_releases: Vec<u32>,
    /// Найновіша LTS-версія.
    pub most_recent_lts: u32,
}

impl Default for AvailableJavaReleases {
    fn default() -> Self {
        Self {
            available_releases: vec![25, 21, 17, 11, 8],
            available_lts_releases: vec![25, 21, 17, 11, 8],
            most_recent_lts: 25,
        }
    }
}

#[cfg(windows)]
const JAVA_BIN: &str = "java.exe";
#[cfg(not(windows))]
const JAVA_BIN: &str = "java";

const ADOPTIUM_RELEASES_URL: &str = "https://api.adoptium.net/v3/info/available_releases";

/// Запитує актуальний список доступних версій Java у Eclipse Adoptium API v3.
pub async fn fetch_available_releases(http: &reqwest::Client) -> CoreResult<AvailableJavaReleases> {
    #[derive(Deserialize)]
    struct AdoptiumAvailableResp {
        #[serde(default)]
        available_releases: Vec<u32>,
        #[serde(default)]
        available_lts_releases: Vec<u32>,
        #[serde(default)]
        most_recent_lts: Option<u32>,
    }

    let mut resp: AdoptiumAvailableResp = http
        .get(ADOPTIUM_RELEASES_URL)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    resp.available_releases.sort_unstable_by(|a, b| b.cmp(a));
    resp.available_releases.dedup();
    resp.available_lts_releases
        .sort_unstable_by(|a, b| b.cmp(a));
    resp.available_lts_releases.dedup();

    let most_recent_lts = resp
        .most_recent_lts
        .or_else(|| resp.available_lts_releases.first().copied())
        .unwrap_or(25);

    if resp.available_releases.is_empty() {
        return Ok(AvailableJavaReleases::default());
    }

    let available_lts_releases = if resp.available_lts_releases.is_empty() {
        AvailableJavaReleases::default().available_lts_releases
    } else {
        resp.available_lts_releases
    };

    Ok(AvailableJavaReleases {
        available_releases: resp.available_releases,
        available_lts_releases,
        most_recent_lts,
    })
}

/// Пошук локальних інсталяцій Java у системі, каталозі лаунчера та серед кастомних шляхів.
pub async fn discover_installations(launcher_java_dir: &Path) -> CoreResult<Vec<JavaInstallation>> {
    discover_installations_with_custom(launcher_java_dir, &[]).await
}

/// Повний пошук Java з урахуванням користувацьких шляхів, канонічною дедуплікацією та розмірами.
pub async fn discover_installations_with_custom(
    launcher_java_dir: &Path,
    custom_paths: &[PathBuf],
) -> CoreResult<Vec<JavaInstallation>> {
    let managed_root = tokio::fs::canonicalize(launcher_java_dir)
        .await
        .unwrap_or_else(|_| launcher_java_dir.to_path_buf());

    let mut custom_canon = HashSet::new();
    for p in custom_paths {
        if let Ok(canon) = tokio::fs::canonicalize(p).await {
            custom_canon.insert(canon);
        }
    }

    let candidates = collect_candidates(launcher_java_dir, custom_paths).await;

    let probes = candidates.into_iter().map(|p| {
        let managed_root = managed_root.clone();
        let is_custom = custom_canon.contains(&p);
        async move {
            let mut info = probe_java(&p).await.ok()?;
            if p.starts_with(&managed_root) {
                info.source = JavaSource::Managed;
                if let Some(top_dir) = managed_runtime_dir(&managed_root, &p) {
                    info.size_bytes = dir_size_bytes(top_dir).await.ok();
                }
            } else if is_custom {
                info.source = JavaSource::Custom;
            } else {
                info.source = JavaSource::System;
            }
            Some(info)
        }
    });

    let mut found: Vec<JavaInstallation> = futures::future::join_all(probes)
        .await
        .into_iter()
        .flatten()
        .collect();

    found.sort_by(|a, b| {
        b.major_version
            .cmp(&a.major_version)
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.path.cmp(&b.path))
    });
    found.dedup_by(|a, b| a.path == b.path);
    Ok(found)
}

/// Знаходить директорію першого рівня всередині `managed_root` (напр. `java/temurin-25`).
fn managed_runtime_dir(managed_root: &Path, java_bin: &Path) -> Option<PathBuf> {
    let rel = java_bin.strip_prefix(managed_root).ok()?;
    let first = rel.components().next()?;
    let candidate = managed_root.join(first);
    if candidate.is_dir() && candidate != managed_root {
        Some(candidate)
    } else {
        None
    }
}

async fn dir_size_bytes(root: PathBuf) -> CoreResult<u64> {
    tokio::task::spawn_blocking(move || {
        let mut total = 0u64;
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if meta.is_dir() {
                    stack.push(entry.path());
                } else if meta.is_file() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
        Ok(total)
    })
    .await
    .map_err(|e| CoreError::Internal(format!("підрахунок розміру Java: {e}")))?
}

/// Безпечно видаляє `Managed`-інсталяцію Java з каталогу лаунчера.
/// Відхиляє будь-яку спробу видалити системну Java за межами `launcher_java_dir`.
pub async fn remove_managed_java(launcher_java_dir: &Path, java_bin: &Path) -> CoreResult<()> {
    let canon_root = tokio::fs::canonicalize(launcher_java_dir)
        .await
        .map_err(|e| CoreError::io(launcher_java_dir, e))?;
    let canon_bin = tokio::fs::canonicalize(java_bin)
        .await
        .map_err(|e| CoreError::io(java_bin, e))?;

    if !canon_bin.starts_with(&canon_root) {
        return Err(CoreError::InvalidConfig(
            "системні інсталяції Java не можна видаляти через лаунчер".into(),
        ));
    }

    let runtime_dir = managed_runtime_dir(&canon_root, &canon_bin).ok_or_else(|| {
        CoreError::InvalidConfig("не вдалося визначити каталог керованої Java".into())
    })?;

    tokio::fs::remove_dir_all(&runtime_dir)
        .await
        .map_err(|e| CoreError::io(&runtime_dir, e))?;
    Ok(())
}

/// Обирає Java під потрібну мажорну версію: спершу точний збіг (пріоритет Managed/Custom),
/// інакше найменша сумісна версія в безпечному діапазоні (для Java 8 — суворо Java 8, щоб автозавантаження не пропускалось #33).
pub fn select_for_major(installs: &[JavaInstallation], required: u32) -> Option<&JavaInstallation> {
    installs
        .iter()
        .filter(|j| j.major_version == required)
        .min_by_key(|j| j.source)
        .or_else(|| {
            if required <= 8 {
                return None;
            }
            let max_compat = match required {
                9..=16 => 17,
                17..=20 => 21,
                _ => u32::MAX,
            };
            installs
                .iter()
                .filter(|j| j.major_version > required && j.major_version <= max_compat)
                .min_by_key(|j| (j.major_version, j.source))
        })
}

#[derive(Debug, Deserialize)]
struct AdoptiumRelease {
    #[serde(default)]
    binaries: Vec<AdoptiumBinary>,
}

#[derive(Debug, Deserialize)]
struct AdoptiumBinary {
    package: AdoptiumPackage,
}

#[derive(Debug, Deserialize)]
struct AdoptiumPackage {
    name: String,
    link: String,
    #[serde(default)]
    checksum: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

/// Автоматичне завантаження потрібної мажорної версії Java (Eclipse Adoptium Temurin API v3)
/// із перевіркою SHA-256, ідемпотентністю (не перекачує вже встановлену версію)
/// та атомарним розпакуванням у `dest_dir/temurin-{major}/`.
pub async fn provision_java(
    http: &reqwest::Client,
    major_version: u32,
    dest_dir: &Path,
    task_id: TaskId,
    sink: Option<&EventSink>,
    cancel: CancellationToken,
) -> CoreResult<JavaInstallation> {
    let target_major = major_version.max(8);

    // Ідемпотентність: якщо керована Java цієї мажорної версії вже встановлена і жива — повертаємо її.
    let existing = discover_installations(dest_dir).await.unwrap_or_default();
    if let Some(already) = existing
        .into_iter()
        .find(|j| j.source == JavaSource::Managed && j.major_version == target_major)
    {
        return Ok(already);
    }

    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };

    let arch = if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "x86") {
        "x32"
    } else {
        "x64"
    };

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::ProvisioningJava,
            bytes_done: 0,
            bytes_total: None,
        })
        .await;
    }

    // Пробуємо точну версію (jre/ga → jdk/ga → jre/ea → jdk/ea), а для старих не-LTS (напр. 16) — найближчу сумісну.
    let mut candidate_versions = vec![target_major];
    if let Ok(avail) = fetch_available_releases(http).await
        && let Some(&next_higher) = avail
            .available_releases
            .iter()
            .filter(|&&v| v > target_major)
            .min()
    {
        candidate_versions.push(next_higher);
    }

    let mut resolved: Option<(u32, AdoptiumPackage)> = None;
    'outer: for ver in candidate_versions {
        for (image_type, release_type) in [
            ("jre", "ga"),
            ("jdk", "ga"),
            ("jre", "ea"),
            ("jdk", "ea"),
        ] {
            let url = format!(
                "https://api.adoptium.net/v3/assets/feature_releases/{ver}/{release_type}?architecture={arch}&heap_size=normal&image_type={image_type}&jvm_impl=hotspot&os={os}&page_size=1&vendor=eclipse"
            );
            let Ok(resp) = http.get(&url).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(releases) = resp.json::<Vec<AdoptiumRelease>>().await else {
                continue;
            };
            if let Some(pkg) = releases
                .into_iter()
                .flat_map(|r| r.binaries)
                .map(|b| b.package)
                .next()
            {
                resolved = Some((ver, pkg));
                break 'outer;
            }
        }
    }

    let (feature_ver, pkg) = resolved.ok_or_else(|| {
        CoreError::JavaNotFound(format!(
            "Adoptium не має сумісної Java {target_major} для {os}/{arch}"
        ))
    })?;

    // Перевіряємо ще раз на випадок, якщо підтягнулася інша сумісна версія, яка вже встановлена.
    let existing = discover_installations(dest_dir).await.unwrap_or_default();
    if let Some(already) = existing
        .into_iter()
        .find(|j| j.source == JavaSource::Managed && j.major_version == feature_ver)
    {
        return Ok(already);
    }

    let archive_path = dest_dir.join(".downloads").join(&pkg.name);
    NetJob::new(vec![DownloadItem {
        url: pkg.link,
        dest: archive_path.clone(),
        sha1: None,
        sha256: pkg.checksum,
        size: pkg.size,
    }])
    .execute_with_progress(http, task_id, TaskStage::ProvisioningJava, sink, cancel)
    .await?;

    let target_dir = dest_dir.join(format!("temurin-{feature_ver}"));
    let staging_dir = dest_dir.join(format!(".staging-temurin-{feature_ver}-{}", task_id));
    if staging_dir.exists() {
        let _ = tokio::fs::remove_dir_all(&staging_dir).await;
    }

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::Extracting,
            bytes_done: 0,
            bytes_total: None,
        })
        .await;
    }

    let archive_clone = archive_path.clone();
    let staging_clone = staging_dir.clone();
    let extract_res = tokio::task::spawn_blocking(move || -> CoreResult<()> {
        std::fs::create_dir_all(&staging_clone).map_err(|e| CoreError::io(&staging_clone, e))?;
        let name_lc = archive_clone
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        if name_lc.ends_with(".tar.gz") || name_lc.ends_with(".tgz") {
            let file = std::fs::File::open(&archive_clone)
                .map_err(|e| CoreError::io(&archive_clone, e))?;
            let gz = flate2::read::GzDecoder::new(file);
            let mut tar = tar::Archive::new(gz);
            for entry in tar
                .entries()
                .map_err(|e| CoreError::io(&archive_clone, e))?
            {
                let mut entry = entry.map_err(|e| CoreError::io(&archive_clone, e))?;
                let rel = entry
                    .path()
                    .map_err(|e| CoreError::io(&archive_clone, e))?
                    .into_owned();
                let dest = safe_join(&staging_clone, &rel)?;
                if entry.header().entry_type().is_dir() {
                    std::fs::create_dir_all(&dest).map_err(|e| CoreError::io(&dest, e))?;
                } else if entry.header().entry_type().is_file() {
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
                    }
                    let mut out =
                        std::fs::File::create(&dest).map_err(|e| CoreError::io(&dest, e))?;
                    std::io::copy(&mut entry, &mut out).map_err(|e| CoreError::io(&dest, e))?;
                    #[cfg(unix)]
                    if let Ok(mode) = entry.header().mode() {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(
                            &dest,
                            std::fs::Permissions::from_mode(mode),
                        );
                    }
                }
            }
        } else if name_lc.ends_with(".zip") {
            let file = std::fs::File::open(&archive_clone)
                .map_err(|e| CoreError::io(&archive_clone, e))?;
            let mut archive = zip::ZipArchive::new(file)
                .map_err(|e| CoreError::InvalidManifest(format!("ZIP Java: {e}")))?;
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index(i)
                    .map_err(|e| CoreError::InvalidManifest(format!("ZIP entry: {e}")))?;
                let rel = PathBuf::from(entry.name());
                let dest = safe_join(&staging_clone, &rel)?;
                if entry.is_dir() {
                    std::fs::create_dir_all(&dest).map_err(|e| CoreError::io(&dest, e))?;
                } else {
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
                    }
                    let mut out =
                        std::fs::File::create(&dest).map_err(|e| CoreError::io(&dest, e))?;
                    std::io::copy(&mut entry, &mut out).map_err(|e| CoreError::io(&dest, e))?;
                }
            }
        } else {
            return Err(CoreError::InvalidManifest(format!(
                "непідтримуваний архів Java: {}",
                archive_clone.display()
            )));
        }
        Ok(())
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій розпакування Java: {e}")))?;

    let _ = tokio::fs::remove_file(&archive_path).await;

    if let Err(err) = extract_res {
        let _ = tokio::fs::remove_dir_all(&staging_dir).await;
        return Err(err);
    }

    if target_dir.exists() {
        let _ = tokio::fs::remove_dir_all(&target_dir).await;
    }
    tokio::fs::rename(&staging_dir, &target_dir)
        .await
        .map_err(|e| CoreError::io(&target_dir, e))?;

    let canon_target = tokio::fs::canonicalize(&target_dir)
        .await
        .unwrap_or(target_dir);
    let found = discover_installations(dest_dir).await?;
    found
        .into_iter()
        .find(|j| j.path.starts_with(&canon_target) || (j.source == JavaSource::Managed && j.major_version == feature_ver))
        .ok_or_else(|| {
            CoreError::JavaNotFound(format!(
                "розпакована Java {feature_ver} не пройшла перевірку"
            ))
        })
}

async fn collect_candidates(launcher_java_dir: &Path, custom_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();

    for p in custom_paths {
        out.push(p.clone());
    }

    if let Some(home) = std::env::var_os("JAVA_HOME") {
        out.push(PathBuf::from(home).join("bin").join(JAVA_BIN));
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            out.push(dir.join(JAVA_BIN));
        }
    }

    let mut roots: Vec<PathBuf> = vec![launcher_java_dir.to_path_buf()];
    if cfg!(target_os = "linux") {
        roots.extend(
            [
                "/usr/lib/jvm",
                "/usr/lib64/jvm",
                "/usr/java",
                "/opt",
                "/opt/java",
                "/opt/jdk",
            ]
            .into_iter()
            .map(PathBuf::from),
        );
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        roots.push(home.join(".sdkman/candidates/java"));
        roots.push(home.join(".jdks"));
    }

    for root in roots {
        let Ok(mut rd) = tokio::fs::read_dir(&root).await else {
            continue;
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let p = entry.path();
            out.push(p.join("bin").join(JAVA_BIN));
            if let Ok(mut sub) = tokio::fs::read_dir(&p).await {
                while let Ok(Some(e2)) = sub.next_entry().await {
                    let p2 = e2.path();
                    out.push(p2.join("bin").join(JAVA_BIN));
                    out.push(p2.join("Contents/Home/bin").join(JAVA_BIN));
                }
            }
        }
    }

    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for c in out {
        if let Ok(canon) = tokio::fs::canonicalize(&c).await
            && canon.is_file()
            && seen.insert(canon.clone())
        {
            unique.push(canon);
        }
    }
    unique
}

/// Запускає `java -XshowSettings:properties -version` і читає властивості з stderr.
pub async fn probe_java(java: &Path) -> CoreResult<JavaInstallation> {
    let mut cmd = tokio::process::Command::new(java);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd.arg("-XshowSettings:properties")
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_secs(6), cmd.output())
        .await
        .map_err(|_| CoreError::Timeout(format!("перевірка {}", java.display())))?
        .map_err(|e| CoreError::io(java, e))?;

    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    parse_java_properties(java, &text).ok_or_else(|| {
        CoreError::JavaNotFound(format!("не вдалося розпізнати {}", java.display()))
    })
}

fn parse_java_properties(java: &Path, text: &str) -> Option<JavaInstallation> {
    let prop = |key: &str| -> Option<String> {
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().to_owned())
        })
    };

    let version = prop("java.version").or_else(|| {
        text.lines().find_map(|l| {
            let start = l.find('"')?;
            let rest = &l[start + 1..];
            let end = rest.find('"')?;
            l.contains("version").then(|| rest[..end].to_owned())
        })
    })?;

    Some(JavaInstallation {
        path: java.to_path_buf(),
        major_version: parse_major(&version)?,
        version,
        vendor: prop("java.vendor"),
        arch: prop("os.arch"),
        source: JavaSource::System,
        size_bytes: None,
    })
}

/// `1.8.0_392` → 8, `17.0.9` → 17, `21` → 21, `25.0.1` → 25, `26-ea` → 26.
pub fn parse_major(version: &str) -> Option<u32> {
    let mut parts = version.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

/// Визначає загальний обсяг фізичної ОЗП системи у MiB (для повзунка ОЗП у UI).
pub fn detect_system_memory_mib() -> u32 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(raw) = std::fs::read_to_string("/proc/meminfo") {
            for line in raw.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:")
                    && let Some(kb_str) = rest.split_whitespace().next()
                    && let Ok(kb) = kb_str.parse::<u64>()
                {
                    let mib = (kb / 1024).clamp(2048, 262_144) as u32;
                    return mib;
                }
            }
        }
    }
    16_384
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_major_versions() {
        assert_eq!(parse_major("1.8.0_392"), Some(8));
        assert_eq!(parse_major("17.0.9"), Some(17));
        assert_eq!(parse_major("21"), Some(21));
        assert_eq!(parse_major("25.0.1"), Some(25));
        assert_eq!(parse_major("26-ea"), Some(26));
        assert_eq!(parse_major("abc"), None);
    }

    #[test]
    fn parses_xshowsettings_output_and_selects() {
        let out = "Property settings:\n    java.vendor = Eclipse Adoptium\n    java.version = 25.0.1\n    os.arch = amd64\nopenjdk version \"25.0.1\"";
        let j = parse_java_properties(Path::new("/x/bin/java"), out).unwrap();
        assert_eq!(j.major_version, 25);
        assert_eq!(j.vendor.as_deref(), Some("Eclipse Adoptium"));

        let mk = |m, source| JavaInstallation {
            path: PathBuf::from(format!("/j{m}-{source:?}")),
            major_version: m,
            version: m.to_string(),
            vendor: None,
            arch: None,
            source,
            size_bytes: None,
        };
        let list = vec![
            mk(8, JavaSource::System),
            mk(17, JavaSource::System),
            mk(21, JavaSource::Managed),
            mk(21, JavaSource::System),
            mk(25, JavaSource::Managed),
        ];
        assert_eq!(select_for_major(&list, 17).unwrap().major_version, 17);
        assert_eq!(select_for_major(&list, 16).unwrap().major_version, 17);
        assert_eq!(select_for_major(&list, 21).unwrap().source, JavaSource::Managed);
        assert_eq!(select_for_major(&list, 25).unwrap().major_version, 25);
        assert!(select_for_major(&list, 26).is_none());
        // Якщо є лише Java 21+, запит Java 8 має повернути None (щоб запустилось автозавантаження Java 8).
        let modern_only = vec![mk(21, JavaSource::Managed), mk(25, JavaSource::Managed)];
        assert!(select_for_major(&modern_only, 8).is_none());
    }

    #[tokio::test]
    async fn refuses_to_delete_system_java_outside_root() {
        let tmp = std::env::temp_dir().join(format!("exm-java-del-{}", uuid::Uuid::new_v4()));
        let managed = tmp.join("managed");
        let outside = tmp.join("system/bin");
        tokio::fs::create_dir_all(&managed).await.unwrap();
        tokio::fs::create_dir_all(&outside).await.unwrap();
        let fake_sys = outside.join("java");
        tokio::fs::write(&fake_sys, b"stub").await.unwrap();

        let err = remove_managed_java(&managed, &fake_sys).await.unwrap_err();
        assert!(matches!(err, CoreError::InvalidConfig(_)));
        assert!(fake_sys.exists());

        let managed_bin = managed.join("temurin-25/bin/java");
        tokio::fs::create_dir_all(managed_bin.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&managed_bin, b"stub").await.unwrap();
        remove_managed_java(&managed, &managed_bin).await.unwrap();
        assert!(!managed.join("temurin-25").exists());

        let _ = tokio::fs::remove_dir_all(&tmp).await;
    }
}
