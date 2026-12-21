//! Протокол синхронізації мод-бази (`Mod Sync`, Фаза 3).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::component::LoaderKind;
use super::ids::{InstanceId, NodeId, SyncPlanId};

/// Поточна версія формату `sync-manifest.json`.
pub const SYNC_MANIFEST_FORMAT: u32 = 1;

/// Вміст `instances/<id>/sync-manifest.json`, який хост роздає гостям.
///
/// **Публічний контракт і мережевий формат.** Змінюється лише з підняттям
/// `format_version`; гості мусять відхиляти невідомі мажорні версії.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncManifest {
    pub format_version: u32,
    pub instance_name: String,
    pub generated_at: DateTime<Utc>,
    pub minecraft_version: String,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    pub mods: Vec<SyncedMod>,
    /// Синхронізовані конфіги (`config/`, `kubejs/`, `defaultconfigs/`).
    pub configs: Vec<SyncedFile>,
    /// Glob-шаблони виключень (`options.txt`, шейдери, …).
    #[serde(default)]
    pub excluded_patterns: Vec<String>,
}

/// Мод у маніфесті.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedMod {
    pub file_name: String,
    pub sha256: String,
    pub size: u64,
    /// `false` — опційний мод (гість може відмовитись).
    pub required: bool,
    pub source: ModSource,
    #[serde(default)]
    pub side: ModSide,
}

/// Звідки гість має взяти мод.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "platform", rename_all = "snake_case")]
pub enum ModSource {
    Modrinth { project_id: String, version_id: String },
    CurseForge { project_id: u64, file_id: u64 },
    /// Кастомний / заблокований на CDN — лише з вузла хоста або релея.
    CustomHostOnly,
}

/// Сторона, на якій мод потрібен.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModSide {
    #[default]
    Both,
    ClientOnly,
    ServerOnly,
}

/// Файл конфігу в маніфесті.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedFile {
    /// Шлях відносно ігрової директорії, лише `/`-роздільники, без `..`.
    pub relative_path: String,
    pub sha256: String,
    pub size: u64,
}

/// Один пункт diff між маніфестом хоста та локальним інстансом.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SyncDiffEntry {
    Missing { remote: SyncedMod },
    Outdated { local_file: String, remote: SyncedMod },
    /// Локальний мод, якого немає в хоста — тимчасово вимикається (`.disabled`).
    ExtraToDisable { local_file: String },
    ConfigChanged { remote: SyncedFile },
}

/// Агреговані лічильники для звіту «Буде додано X, оновлено Y, вимкнено Z».
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSummary {
    pub to_add: u32,
    pub to_update: u32,
    pub to_disable: u32,
    pub configs_changed: u32,
    pub download_bytes: u64,
}

/// План синхронізації.
///
/// **Публічний контракт** (`CoreEvent::SyncPlanReady` → `CoreCommand::ExecuteModSync`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    pub id: SyncPlanId,
    pub instance_id: InstanceId,
    pub host: NodeId,
    pub entries: Vec<SyncDiffEntry>,
    pub summary: SyncSummary,
}

/// Каталоги, з яких дозволено синхронізувати «спільні правила світу» (#25).
pub const SHARED_CONFIG_ALLOWLIST_PREFIXES: &[&str] = &["defaultconfigs/", "config/shared/"];

/// Особисті клієнтські файли, які ніколи не повинні перезаписуватися через ModSync (#25).
pub const SHARED_CONFIG_DENYLIST: &[&str] = &[
    "options.txt",
    "optionsof.txt",
    "optionsshaders.txt",
    "servers.dat",
    "usercache.json",
    "config/sodium-options.json",
    "config/embeddium-options.json",
    "config/iris.properties",
    "config/oculus.properties",
    "config/entityculling.json",
    "config/immediatelyfast.json",
];

/// Перевіряє, чи безпечно включати відносний шлях `relative_path` у «спільні правила світу» (#25).
///
/// Відхиляє абсолютні шляхи, `..`, файли з [`SHARED_CONFIG_DENYLIST`] та шляхи поза
/// [`SHARED_CONFIG_ALLOWLIST_PREFIXES`].
pub fn is_allowed_shared_config_path(relative_path: &str) -> bool {
    let normalized = relative_path.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') || normalized.ends_with('/') {
        return false;
    }
    if normalized
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return false;
    }

    let lower = normalized.to_ascii_lowercase();
    if SHARED_CONFIG_DENYLIST
        .iter()
        .any(|denied| lower == *denied || lower.ends_with(&format!("/{denied}")))
    {
        return false;
    }

    SHARED_CONFIG_ALLOWLIST_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_config_filter_allows_rules_and_blocks_personal_or_traversal() {
        assert!(is_allowed_shared_config_path("defaultconfigs/create-server.toml"));
        assert!(is_allowed_shared_config_path("config/shared/difficulty.json"));
        assert!(is_allowed_shared_config_path("config\\shared\\loot.toml"));

        assert!(!is_allowed_shared_config_path("options.txt"));
        assert!(!is_allowed_shared_config_path("optionsshaders.txt"));
        assert!(!is_allowed_shared_config_path("config/sodium-options.json"));
        assert!(!is_allowed_shared_config_path("config/shared/../options.txt"));
        assert!(!is_allowed_shared_config_path("/etc/passwd"));
        assert!(!is_allowed_shared_config_path("config/other/personal.toml"));
    }
}
