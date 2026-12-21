//! Системні інтеграції Linux/OS, нативне встановлення MangoHud і GameMode
//! та авто-пресет базових налаштувань `options.txt` для нових збірок.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use futures::StreamExt;
use serde::Deserialize;
use tar::Archive;
use tokio_util::sync::CancellationToken;

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::model::{InstalledMod, LoaderKind, TaskId, TaskStage};
use exm_core::task::EventSink;

const MANGOHUD_RELEASES_API: &str =
    "https://api.github.com/repos/flightlessmango/MangoHud/releases/latest";

pub use exm_core::model::SystemToolsStatus;

/// Базові налаштування, що записуються в `options.txt` при першому запуску нової збірки.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultGameOptions {
    pub ukrainian_lang: bool,
    pub disable_auto_jump: bool,
    pub mute_music: bool,
}

/// Перевіряє наявність Wayland, системного GLFW, GameMode та системного/портативного MangoHud.
pub async fn detect_system_tools(tools_dir: &Path) -> SystemToolsStatus {
    let tools_dir = tools_dir.to_path_buf();
    tokio::task::spawn_blocking(move || detect_system_tools_sync(&tools_dir))
        .await
        .unwrap_or_default()
}

fn detect_system_tools_sync(tools_dir: &Path) -> SystemToolsStatus {
    let is_linux = cfg!(target_os = "linux");
    if !is_linux {
        return SystemToolsStatus::default();
    }

    let wayland_session = std::env::var("WAYLAND_DISPLAY")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
        || std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false);

    let wayland_glfw_path = find_system_glfw();
    let gamemode_available = which_in_path("gamemoderun").is_some();
    let gamemode_installable = !gamemode_available
        && which_in_path("pkexec").is_some()
        && detect_linux_pkg_manager().is_some();

    let mangohud_system = which_in_path("mangohud").is_some();
    let mh_root = tools_dir.join("mangohud");
    let mangohud_portable_lib = find_portable_mangohud_opengl_lib(&mh_root);
    let mangohud_version = std::fs::read_to_string(mh_root.join("version.txt"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    SystemToolsStatus {
        is_linux,
        wayland_session,
        wayland_glfw_path,
        gamemode_available,
        gamemode_installable,
        mangohud_system,
        mangohud_portable_lib,
        mangohud_version,
    }
}

pub fn which_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_system_glfw() -> Option<PathBuf> {
    const CANDIDATES: &[&str] = &[
        "/usr/lib/libglfw.so.3",
        "/usr/lib64/libglfw.so.3",
        "/usr/lib/x86_64-linux-gnu/libglfw.so.3",
        "/usr/lib/aarch64-linux-gnu/libglfw.so.3",
        "/usr/local/lib/libglfw.so.3",
    ];
    CANDIDATES.iter().map(PathBuf::from).find(|p| p.is_file())
}

fn find_portable_mangohud_opengl_lib(root: &Path) -> Option<PathBuf> {
    if !root.is_dir() {
        return None;
    }
    let mut stack = vec![root.to_path_buf()];
    let mut fallback: Option<PathBuf> = None;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
                // Пропускаємо 32-бітні бібліотеки — Minecraft працює на 64-бітній JVM.
                if lower.contains("lib32") || lower.contains("i386") || lower == "32" {
                    continue;
                }
                stack.push(path);
            } else if path.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name == "libMangoHud_opengl.so" {
                    return Some(path);
                }
                if name == "libMangoHud.so" && fallback.is_none() {
                    fallback = Some(path);
                }
            }
        }
    }
    fallback
}

/// Знаходить супутню бібліотеку `libMangoHud_shim.so` поруч із `libMangoHud_opengl.so` (якщо є).
pub fn mangohud_shim_beside(opengl_lib: &Path) -> Option<PathBuf> {
    let shim = opengl_lib.parent()?.join("libMangoHud_shim.so");
    shim.is_file().then_some(shim)
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// Завантажує та розпаковує портативний MangoHud із офіційних GitHub Releases
/// прямо в `tools/mangohud/` без прав адміністратора (sudo не потрібен).
pub async fn install_mangohud_portable(
    http: &reqwest::Client,
    tools_dir: &Path,
    task_id: TaskId,
    sink: Option<&EventSink>,
    cancel: CancellationToken,
) -> CoreResult<SystemToolsStatus> {
    if !cfg!(target_os = "linux") {
        return Err(CoreError::Internal(
            "Встановлення MangoHud підтримується лише на Linux.".into(),
        ));
    }

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::ResolvingMetadata,
            bytes_done: 0,
            bytes_total: None,
        })
        .await;
    }

    let resp = http
        .get(MANGOHUD_RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?;
    let release: GithubRelease = resp
        .json()
        .await
        .map_err(|e| CoreError::InvalidManifest(format!("MangoHud release JSON: {e}")))?;

    let asset = release
        .assets
        .iter()
        .find(|a| {
            let n = a.name.to_ascii_lowercase();
            n.starts_with("mangohud-") && n.ends_with(".tar.gz")
        })
        .ok_or_else(|| {
            CoreError::InvalidManifest(
                "У релізі MangoHud не знайдено портативний архів .tar.gz".into(),
            )
        })?;

    let dl_resp = http
        .get(&asset.browser_download_url)
        .send()
        .await?
        .error_for_status()?;

    let total = if asset.size > 0 {
        Some(asset.size)
    } else {
        dl_resp.content_length()
    };
    let mut bytes = Vec::with_capacity(total.unwrap_or(4 * 1024 * 1024) as usize);
    let mut stream = dl_resp.bytes_stream();
    let mut done: u64 = 0;

    while let Some(chunk) = stream.next().await {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let chunk = chunk?;
        bytes.extend_from_slice(&chunk);
        done += chunk.len() as u64;
        if let Some(s) = sink {
            s.emit(CoreEvent::TaskProgress {
                task_id,
                stage: TaskStage::Downloading,
                bytes_done: done,
                bytes_total: total,
            })
            .await;
        }
    }

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::Extracting,
            bytes_done: done,
            bytes_total: total,
        })
        .await;
    }

    let mh_dir = tools_dir.join("mangohud");
    let tag = release.tag_name.clone();
    let mh_dir_clone = mh_dir.clone();

    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        if mh_dir_clone.exists() {
            let _ = std::fs::remove_dir_all(&mh_dir_clone);
        }
        std::fs::create_dir_all(&mh_dir_clone).map_err(|e| CoreError::io(&mh_dir_clone, e))?;

        let gz = GzDecoder::new(Cursor::new(bytes));
        let mut archive = Archive::new(gz);
        for entry in archive
            .entries()
            .map_err(|e| CoreError::InvalidManifest(format!("MangoHud tar: {e}")))?
        {
            let mut entry =
                entry.map_err(|e| CoreError::InvalidManifest(format!("MangoHud entry: {e}")))?;
            let rel = entry
                .path()
                .map_err(|e| CoreError::InvalidManifest(format!("MangoHud path: {e}")))?
                .into_owned();
            // Вкладений архів усередині офіційного релізу MangoHud (часто MangoHud/MangoHud-package.tar)
            let dest = safe_join(&mh_dir_clone, &rel)?;
            if entry.header().entry_type().is_dir() {
                std::fs::create_dir_all(&dest).map_err(|e| CoreError::io(&dest, e))?;
            } else if entry.header().entry_type().is_file() {
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
                }
                let mut out = std::fs::File::create(&dest).map_err(|e| CoreError::io(&dest, e))?;
                std::io::copy(&mut entry, &mut out).map_err(|e| CoreError::io(&dest, e))?;
            }
        }

        // Якщо реліз містить внутрішній `MangoHud-package.tar`, розпаковуємо і його.
        let nested_tar = mh_dir_clone.join("MangoHud").join("MangoHud-package.tar");
        if nested_tar.is_file() {
            let f = std::fs::File::open(&nested_tar).map_err(|e| CoreError::io(&nested_tar, e))?;
            let mut inner = Archive::new(f);
            for entry in inner
                .entries()
                .map_err(|e| CoreError::InvalidManifest(format!("MangoHud inner tar: {e}")))?
            {
                let mut entry = entry
                    .map_err(|e| CoreError::InvalidManifest(format!("MangoHud inner entry: {e}")))?;
                let rel = entry
                    .path()
                    .map_err(|e| CoreError::InvalidManifest(format!("MangoHud inner path: {e}")))?
                    .into_owned();
                let dest = safe_join(&mh_dir_clone, &rel)?;
                if entry.header().entry_type().is_dir() {
                    std::fs::create_dir_all(&dest).map_err(|e| CoreError::io(&dest, e))?;
                } else if entry.header().entry_type().is_file() {
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
                    }
                    let mut out =
                        std::fs::File::create(&dest).map_err(|e| CoreError::io(&dest, e))?;
                    std::io::copy(&mut entry, &mut out).map_err(|e| CoreError::io(&dest, e))?;
                }
            }
            let _ = std::fs::remove_file(&nested_tar);
        }

        Ok(())
    })
    .await
    .map_err(|e| CoreError::Internal(format!("Потік розпакування MangoHud: {e}")))??;

    atomic::write_bytes(&mh_dir.join("version.txt"), tag.as_bytes()).await?;
    let status = detect_system_tools(tools_dir).await;
    if !status.mangohud_available() {
        return Err(CoreError::InvalidManifest(
            "Архів MangoHud розпаковано, але бібліотеку libMangoHud_opengl.so не знайдено.".into(),
        ));
    }
    Ok(status)
}

#[derive(Debug, Clone, Copy)]
enum LinuxPkgManager {
    Pacman,
    Apt,
    Dnf,
    Zypper,
}

fn detect_linux_pkg_manager() -> Option<LinuxPkgManager> {
    if which_in_path("pacman").is_some() {
        Some(LinuxPkgManager::Pacman)
    } else if which_in_path("apt-get").is_some() {
        Some(LinuxPkgManager::Apt)
    } else if which_in_path("dnf").is_some() {
        Some(LinuxPkgManager::Dnf)
    } else if which_in_path("zypper").is_some() {
        Some(LinuxPkgManager::Zypper)
    } else {
        None
    }
}

/// Встановлює системний Feral GameMode (`gamemoded` + `gamemoderun`) через нативний
/// системний менеджер пакетів із графічним запитом прав `pkexec`.
pub async fn install_gamemode_native(
    tools_dir: &Path,
    task_id: TaskId,
    sink: Option<&EventSink>,
) -> CoreResult<SystemToolsStatus> {
    if !cfg!(target_os = "linux") {
        return Err(CoreError::Internal(
            "GameMode доступний лише на Linux.".into(),
        ));
    }
    if which_in_path("gamemoderun").is_some() {
        return Ok(detect_system_tools(tools_dir).await);
    }
    if which_in_path("pkexec").is_none() {
        return Err(CoreError::Internal(
            "Не знайдено pkexec для встановлення системного пакета gamemode.".into(),
        ));
    }
    let pm = detect_linux_pkg_manager().ok_or_else(|| {
        CoreError::Internal(
            "Не вдалося визначити менеджер пакетів (підтримуються pacman, apt, dnf, zypper).".into(),
        )
    })?;

    if let Some(s) = sink {
        s.emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::Downloading,
            bytes_done: 0,
            bytes_total: None,
        })
        .await;
    }

    let args: Vec<&str> = match pm {
        LinuxPkgManager::Pacman => vec!["pacman", "-S", "--noconfirm", "--needed", "gamemode"],
        LinuxPkgManager::Apt => vec!["apt-get", "install", "-y", "gamemode"],
        LinuxPkgManager::Dnf => vec!["dnf", "install", "-y", "gamemode"],
        LinuxPkgManager::Zypper => vec!["zypper", "--non-interactive", "install", "gamemode"],
    };

    let output = tokio::process::Command::new("pkexec")
        .args(&args)
        .output()
        .await
        .map_err(|e| CoreError::Internal(format!("Не вдалося запустити pkexec: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = if output.status.code() == Some(126) || output.status.code() == Some(127) {
            "Встановлення GameMode скасовано користувачем.".to_owned()
        } else {
            format!(
                "Помилка встановлення GameMode: {}",
                stderr.trim().lines().last().unwrap_or("невідома помилка")
            )
        };
        return Err(CoreError::Internal(msg));
    }

    Ok(detect_system_tools(tools_dir).await)
}

/// Якщо в новій збірці ще немає `options.txt`, записує туди обрані користувачем
/// базові налаштування (українська мова, вимкнений автострибок, музика тощо).
/// Ніколи не перезаписує існуючий `options.txt`!
pub async fn apply_default_game_options(
    game_dir: &Path,
    opts: DefaultGameOptions,
) -> CoreResult<bool> {
    let options_path = game_dir.join("options.txt");
    if options_path.exists() {
        return Ok(false);
    }

    let mut lines: Vec<&'static str> = Vec::new();
    if opts.ukrainian_lang {
        lines.push("lang:uk_ua");
    }
    if opts.disable_auto_jump {
        lines.push("autoJump:false");
    }
    if opts.mute_music {
        lines.push("soundCategory_music:0.0");
    }
    if lines.is_empty() {
        return Ok(false);
    }
    // Вимикаємо нав'язливе спливаюче вікно озвучення при першому запуску
    lines.push("onboardAccessibility:false");

    tokio::fs::create_dir_all(game_dir)
        .await
        .map_err(|e| CoreError::io(game_dir, e))?;
    let content = format!("{}\n", lines.join("\n"));
    atomic::write_bytes(&options_path, content.as_bytes()).await?;
    Ok(true)
}

/// Визначає загальний обсяг оперативної пам'яті комп'ютера в MiB.
pub fn detect_system_ram_mib() -> u32 {
    #[cfg(target_os = "linux")]
    if let Ok(raw) = std::fs::read_to_string("/proc/meminfo") {
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:")
                && let Some(kb_str) = rest.split_whitespace().next()
                && let Ok(kb) = kb_str.parse::<u64>()
            {
                return (kb / 1024).clamp(1024, 262_144) as u32;
            }
        }
    }
    8192
}

/// Парсить `MemAvailable:` із вмісту `/proc/meminfo` у MiB.
pub fn parse_meminfo_available_mib(raw: &str) -> Option<u32> {
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:")
            && let Some(kb_str) = rest.split_whitespace().next()
            && let Ok(kb) = kb_str.parse::<u64>()
        {
            return Some((kb / 1024).min(u32::MAX as u64) as u32);
        }
    }
    None
}

/// Повертає обсяг вільної/доступної ОЗП системи у MiB (на Linux — з `/proc/meminfo`).
pub fn detect_available_ram_mib() -> Option<u32> {
    #[cfg(target_os = "linux")]
    if let Ok(raw) = std::fs::read_to_string("/proc/meminfo") {
        return parse_meminfo_available_mib(&raw);
    }
    None
}

/// Передпольотний контроль вільної ОЗП (#23):
/// якщо система зараз зайнята (напр. браузер з'їв половину пам'яті), м'яко зменшує `-Xmx`
/// із резервом `1024 MiB` для ОС, щоб уникнути системного OOM-кілера під час завантаження світу.
pub fn clamp_memory_to_available(
    requested: exm_core::model::MemorySettings,
    available_mib: u32,
) -> (exm_core::model::MemorySettings, Option<String>) {
    const OS_SAFETY_MARGIN_MIB: u32 = 1024;
    const MIN_PLAYABLE_MIB: u32 = 512;

    let safe_max = available_mib.saturating_sub(OS_SAFETY_MARGIN_MIB);
    if available_mib >= requested.max_mib.saturating_add(OS_SAFETY_MARGIN_MIB) {
        return (requested, None);
    }
    if safe_max < MIN_PLAYABLE_MIB {
        let avail_gb = available_mib as f32 / 1024.0;
        let req_gb = requested.max_mib as f32 / 1024.0;
        return (
            requested,
            Some(format!(
                "Увага: вільної ОЗП критично мало ({avail_gb:.1} ГБ при запиті {req_gb:.1} ГБ). Закрийте зайві програми перед входом у світ."
            )),
        );
    }

    let aligned_safe = (safe_max / 128) * 128;
    let new_max = aligned_safe.max(MIN_PLAYABLE_MIB).min(requested.max_mib);
    if new_max >= requested.max_mib {
        return (requested, None);
    }
    let new_min = requested.min_mib.min(new_max);
    let avail_gb = available_mib as f32 / 1024.0;
    let req_gb = requested.max_mib as f32 / 1024.0;
    let new_gb = new_max as f32 / 1024.0;
    (
        exm_core::model::MemorySettings {
            min_mib: new_min,
            max_mib: new_max,
        },
        Some(format!(
            "Вільної ОЗП лише {avail_gb:.1} ГБ (резерв ОС 1.0 ГБ) — ліміт -Xmx зменшено з {req_gb:.1} ГБ до {new_gb:.1} ГБ для захисту від OOM."
        )),
    )
}

/// Результат автоматичного розрахунку ОЗП для конкретної збірки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoRamRecommendation {
    pub min_mib: u32,
    pub max_mib: u32,
    pub system_ram_mib: u32,
    pub reserved_os_mib: u32,
    pub summary: String,
}

/// Розумно розраховує оптимальний обсяг ОЗП (`min_mib` / `max_mib`) на основі:
/// - загальної ОЗП системи (із жорстким резервом для ОС, щоб не було свопу/OOM);
/// - версії Minecraft та мод-лоадера;
/// - кількості активних модів, «важких» контент-модів та оптимізаторів пам'яті (FerriteCore/ModernFix).
pub fn recommend_ram_for_instance(
    system_ram_mib: u32,
    mc_version: Option<&str>,
    loader: Option<LoaderKind>,
    mods: &[InstalledMod],
) -> AutoRamRecommendation {
    let sys_ram = system_ram_mib.max(2048);

    // 1. База під версію MC (сучасні 1.17+ та 26.x потребують трохи більше ніж 1.7–1.16)
    let is_legacy_mc = mc_version.is_some_and(|v| {
        let mut parts = v.split('.');
        let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
        let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(21);
        major == 1 && minor <= 16
    });
    let mut target: i32 = if is_legacy_mc { 1536 } else { 2048 };

    // 2. Накладні витрати лоадера
    let loader_label = match loader {
        None | Some(LoaderKind::Vanilla) => "Vanilla",
        Some(LoaderKind::Fabric) => {
            target += 256;
            "Fabric"
        }
        Some(LoaderKind::Quilt) => {
            target += 256;
            "Quilt"
        }
        Some(LoaderKind::Forge) => {
            target += 512;
            "Forge"
        }
        Some(LoaderKind::NeoForge) => {
            target += 512;
            "NeoForge"
        }
        Some(LoaderKind::LiteLoader) => {
            target += 192;
            "LiteLoader"
        }
    };

    // 3. Аналіз активних модів
    const HEAVY_KEYWORDS: &[&str] = &[
        "create",
        "distant",
        "iris",
        "oculus",
        "alex",
        "terralith",
        "tectonic",
        "biomesoplenty",
        "iceandfire",
        "mekanism",
        "appliedenergistics",
        "ae2",
        "betterend",
        "betternether",
        "twilightforest",
        "cobblemon",
        "thaumcraft",
    ];
    const OPT_KEYWORDS: &[&str] = &[
        "ferritecore",
        "modernfix",
        "lithium",
        "memoryleakfix",
        "immediatelyfast",
    ];

    let mut active_mods = 0u32;
    let mut heavy_hits = 0i32;
    let mut opt_hits = 0i32;

    for m in mods.iter().filter(|m| m.enabled) {
        active_mods += 1;
        let hay = format!(
            "{} {} {}",
            m.file_name.to_ascii_lowercase(),
            m.display_name.to_ascii_lowercase(),
            m.mod_id.as_deref().unwrap_or("").to_ascii_lowercase()
        );
        if HEAVY_KEYWORDS.iter().any(|k| hay.contains(k)) {
            heavy_hits += 1;
        }
        if OPT_KEYWORDS.iter().any(|k| hay.contains(k)) {
            opt_hits += 1;
        }
    }

    target += (active_mods as i32) * 26;
    target += (heavy_hits.min(8)) * 384;
    target -= (opt_hits.min(3)) * 192;

    // 4. Запобіжник для ОС: залишаємо щонайменше 25% ОЗП або 1536 MiB
    let reserved_os_mib = (sys_ram / 4).max(1536).min(sys_ram.saturating_sub(1024));
    let safe_max = sys_ram.saturating_sub(reserved_os_mib).clamp(1024, 16_384);

    // Округлення до кроку 256 MiB
    let clamped = (target.max(1024) as u32).min(safe_max);
    let max_mib = ((clamped + 128) / 256 * 256).clamp(1024, safe_max);
    let min_mib = ((max_mib / 3) / 256 * 256).clamp(512, 2048).min(max_mib);
    let left_for_os_gb = sys_ram.saturating_sub(max_mib) as f32 / 1024.0;

    let summary = format!(
        "Авто-ОЗП: {:.1} ГБ ({}, {} модів · системі залишено {:.1} ГБ)",
        max_mib as f32 / 1024.0,
        loader_label,
        active_mods,
        left_for_os_gb
    );

    AutoRamRecommendation {
        min_mib,
        max_mib,
        system_ram_mib: sys_ram,
        reserved_os_mib,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn default_options_txt_written_once_and_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("exm_opts_{}", Uuid::new_v4()));
        let opts = DefaultGameOptions {
            ukrainian_lang: true,
            disable_auto_jump: true,
            mute_music: true,
        };
        let created = apply_default_game_options(&dir, opts).await.unwrap();
        assert!(created);
        let text = tokio::fs::read_to_string(dir.join("options.txt"))
            .await
            .unwrap();
        assert!(text.contains("lang:uk_ua"));
        assert!(text.contains("autoJump:false"));
        assert!(text.contains("soundCategory_music:0.0"));

        // Повторний виклик не повинен перезаписувати існуючі налаштування гравця
        tokio::fs::write(dir.join("options.txt"), "lang:en_us\n")
            .await
            .unwrap();
        let created_again = apply_default_game_options(&dir, opts).await.unwrap();
        assert!(!created_again);
        let kept = tokio::fs::read_to_string(dir.join("options.txt"))
            .await
            .unwrap();
        assert_eq!(kept, "lang:en_us\n");

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[test]
    fn auto_ram_scales_with_mods_and_respects_os_safety_reserve() {
        let mk_mod = |name: &str| InstalledMod {
            file_name: format!("{name}.jar"),
            display_name: name.into(),
            enabled: true,
            size: 1024,
            mod_id: Some(name.into()),
            version: None,
            description: None,
            icon_path: None,
            platform: None,
            project_id: None,
            version_id: None,
            sha256: None,
            sha512: None,
        };

        // Vanilla на 8 ГБ ПК: ~2 ГБ
        let vanilla = recommend_ram_for_instance(8192, Some("26.4"), None, &[]);
        assert_eq!(vanilla.max_mib, 2048);

        // Важка збірка на 16 ГБ: отримує більше ОЗП
        let heavy_mods: Vec<InstalledMod> = vec![
            mk_mod("create"),
            mk_mod("distant-horizons"),
            mk_mod("iris"),
            mk_mod("terralith"),
        ];
        let heavy = recommend_ram_for_instance(16_384, Some("1.21.4"), Some(LoaderKind::Fabric), &heavy_mods);
        assert!(heavy.max_mib > vanilla.max_mib);

        // На слабкому ПК (4 ГБ) жорстко береже резерв ОС (≤ 2560 MiB)
        let low_ram = recommend_ram_for_instance(4096, Some("1.21.4"), Some(LoaderKind::NeoForge), &heavy_mods);
        assert!(low_ram.max_mib <= 2560);
        assert!(low_ram.min_mib <= low_ram.max_mib);
    }

    #[test]
    fn available_ram_parser_and_oom_clamp_work() {
        let sample = "MemTotal:       16384000 kB\nMemFree:         2000000 kB\nMemAvailable:    4608000 kB\n";
        assert_eq!(parse_meminfo_available_mib(sample), Some(4500));
        assert_eq!(parse_meminfo_available_mib("NoMatch: 123 kB\n"), None);

        let req = exm_core::model::MemorySettings {
            min_mib: 2048,
            max_mib: 6144,
        };
        // Достатньо пам'яті — без змін.
        let (ok_mem, ok_warn) = clamp_memory_to_available(req, 10_240);
        assert_eq!(ok_mem, req);
        assert!(ok_warn.is_none());

        // Замало пам'яті — м'яко зменшує -Xmx із резервом 1024 MiB.
        let (clamped, warn) = clamp_memory_to_available(req, 4500);
        assert!(clamped.max_mib <= 3476);
        assert_eq!(clamped.max_mib % 128, 0);
        assert!(clamped.min_mib <= clamped.max_mib);
        assert!(warn.unwrap().contains("OOM"));

        // Критично мало — попередження без обвалу нижче 512 MiB.
        let (crit, crit_warn) = clamp_memory_to_available(req, 800);
        assert_eq!(crit, req);
        assert!(crit_warn.is_some());
    }
}
