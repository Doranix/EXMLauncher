//! Перехоплені завантаження (`download-interceptor`, Фаза 2).

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::component::LoaderKind;
use super::ids::{ArtifactId, InstanceId};

/// Артефакт, виявлений у папці завантажень (або переданий Browser Companion).
///
/// **Публічний контракт** (`CoreEvent::ArtifactIntercepted`). Ядро вважає
/// артефакт живим, доки UI не надішле `ApplyInterceptedArtifact` або
/// `DismissInterceptedArtifact`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterceptedArtifact {
    pub id: ArtifactId,
    pub file_path: PathBuf,
    pub file_name: String,
    pub size_bytes: u64,
    pub detected_at: DateTime<Utc>,
    pub kind: ArtifactKind,
    pub origin: ArtifactOrigin,
    pub hashes: ArtifactHashes,
    /// Метадані з каталогу (Рівень 3). `None`, якщо хеш не знайдено.
    pub metadata: Option<ArtifactMetadata>,
    /// Які сигнали спрацювали під час ідентифікації (для пояснення в UI).
    pub signals: Vec<DetectionSignal>,
}

/// Що саме виявлено.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArtifactKind {
    /// Мод (за сигнатурою `fabric.mod.json`, `mods.toml`, …).
    Mod { loaders: Vec<LoaderKind> },
    ResourcePack,
    ShaderPack,
    /// `.mrpack` (`modrinth.index.json`).
    ModrinthPack,
    /// CurseForge `.zip` (`manifest.json`).
    CurseForgePack,
    /// Експорт Prism (`mmc-pack.json`).
    PrismInstance,
}

impl ArtifactKind {
    /// Чи можна імпортувати як новий інстанс.
    pub fn is_modpack(&self) -> bool {
        matches!(self, Self::ModrinthPack | Self::CurseForgePack | Self::PrismInstance)
    }
}

/// Платформа-джерело контенту.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentPlatform {
    Modrinth,
    CurseForge,
    Ftb,
    GitHub,
    Hangar,
    Unknown,
}

/// Походження файлу за метаданими ОС (Рівень 1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactOrigin {
    /// `Zone.Identifier:HostUrl` / `user.xdg.origin.url` / `kMDItemWhereFroms[0]`.
    pub host_url: Option<String>,
    pub referrer_url: Option<String>,
    pub platform: Option<ContentPlatform>,
}

/// Хеші артефакту (Рівень 3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactHashes {
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub sha512: Option<String>,
    /// CurseForge Murmur2 fingerprint.
    pub murmur2: Option<u32>,
}

/// Метадані з каталогу Modrinth/CurseForge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactMetadata {
    pub platform: ContentPlatform,
    pub title: String,
    pub slug: Option<String>,
    pub project_id: String,
    pub version_id: Option<String>,
    pub version_name: Option<String>,
    pub icon_url: Option<String>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<LoaderKind>,
}

/// Сигнал ідентифікації.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "signal", rename_all = "snake_case")]
pub enum DetectionSignal {
    /// Рівень 1 — метадані походження ОС вказують на відомий домен.
    OsOrigin { domain: String },
    /// Рівень 2 — у ZIP знайдено сигнатурний файл.
    ArchiveSignature { entry: String },
    /// Рівень 3 — хеш знайдено в каталозі.
    HashMatch { platform: ContentPlatform },
    /// Метадані передало розширення браузера (Фаза 2.5).
    BrowserCompanion { page_url: String },
}

/// Куди застосувати артефакт.
///
/// **Публічний контракт** (`CoreCommand::ApplyInterceptedArtifact`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "snake_case")]
pub enum ArtifactDestination {
    /// Перенести в `instances/<id>/minecraft/<mods|resourcepacks|shaderpacks>/`.
    Instance { instance_id: InstanceId },
    /// Лише в локальну мод-базу `store/mods/`.
    LocalLibrary,
    /// Імпортувати модпак як новий інстанс.
    NewInstance { name: Option<String> },
}

/// Рівень сумісності інстансу з артефактом.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compatibility {
    /// Збігаються і версія MC, і лоадер.
    Exact,
    /// Збігається лише лоадер або лише версія.
    Partial,
    Incompatible,
    /// Метаданих недостатньо для оцінки.
    Unknown,
}

/// Підказка UI: інстанс-кандидат для перенесення.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceSuggestion {
    pub instance_id: InstanceId,
    pub name: String,
    pub compatibility: Compatibility,
    /// Коротке пояснення («1.20.4 · Fabric»).
    pub reason: String,
}
