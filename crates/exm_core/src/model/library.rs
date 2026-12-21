//! Локальна мод-база (Content Store) та пошук у каталогах.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::artifact::{ArtifactMetadata, ContentPlatform};
use super::component::LoaderKind;
use super::sync::ModSource;

/// Запис у глобальному сховищі `store/mods/<sha256>.jar`.
///
/// **Публічний контракт** (`CoreEvent::ModLibraryListed`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredMod {
    pub sha256: String,
    pub file_name: String,
    pub size: u64,
    pub added_at: DateTime<Utc>,
    pub metadata: Option<ArtifactMetadata>,
    pub source: Option<ModSource>,
    /// Скільки інстансів посилаються на файл (hardlink/копія).
    pub used_by: u32,
    /// Назви інстансів, у яких цей мод уже встановлено.
    #[serde(default)]
    pub used_by_instances: Vec<String>,
}

/// Тип контенту для пошуку.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentType {
    Mod,
    Modpack,
    ResourcePack,
    ShaderPack,
}

/// Запит пошуку в каталогах.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentQuery {
    pub text: String,
    pub platform: ContentPlatform,
    pub content_type: ContentType,
    pub game_version: Option<String>,
    pub loader: Option<LoaderKind>,
    pub offset: u32,
    pub limit: u32,
}

/// Результат пошуку.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentSearchHit {
    pub platform: ContentPlatform,
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub game_versions: Vec<String>,
    pub loaders: Vec<LoaderKind>,
}

/// Встановлений мод в конкретному інстансі (`instances/<id>/minecraft/mods/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledMod {
    /// Повне ім'я файлу на диску (напр. `sodium-0.6.jar` або `sodium-0.6.jar.disabled`).
    pub file_name: String,
    /// Відображувана назва (із `.jar` маніфесту, `.index/*.pw.toml` або імені файлу).
    pub display_name: String,
    pub enabled: bool,
    pub size: u64,
    #[serde(default)]
    pub mod_id: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon_path: Option<std::path::PathBuf>,
    #[serde(default)]
    pub platform: Option<ContentPlatform>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
}

/// Доступне оновлення для встановленого мода (Modrinth bulk update).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModUpdateInfo {
    pub file_name: String,
    pub display_name: String,
    pub project_id: String,
    #[serde(default)]
    pub current_version: Option<String>,
    pub latest_version_id: String,
    pub latest_version_number: String,
    pub download_url: String,
    pub new_file_name: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
    #[serde(default)]
    pub size: u64,
}

/// Запис про збережений світ у `saves/` (збагачений з `level.dat` та `icon.png`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldEntry {
    pub folder_name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub game_mode: Option<String>,
    #[serde(default)]
    pub version_name: Option<String>,
    #[serde(default)]
    pub icon_path: Option<std::path::PathBuf>,
    pub size_bytes: u64,
    pub last_modified: Option<DateTime<Utc>>,
}

/// Запис про збережений сервер із `servers.dat` інстансу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedServerEntry {
    pub name: String,
    pub ip: String,
}

/// Запис про файл ресурспаку, шейдеру або скріншоту.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetFileEntry {
    pub file_name: String,
    pub full_path: std::path::PathBuf,
    pub size_bytes: u64,
    pub modified: Option<DateTime<Utc>>,
    #[serde(default)]
    pub icon_path: Option<std::path::PathBuf>,
}

/// Увесь додатковий контент інстансу (для вкладок Horizon: Світи, Сервери, Ресурспаки, Шейдери, Скріншоти).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceAssets {
    pub worlds: Vec<WorldEntry>,
    #[serde(default)]
    pub saved_servers: Vec<SavedServerEntry>,
    pub resourcepacks: Vec<AssetFileEntry>,
    pub shaderpacks: Vec<AssetFileEntry>,
    pub screenshots: Vec<AssetFileEntry>,
}
