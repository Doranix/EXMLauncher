//! Спільні DTO-структури рантайму й мережі, що передаються в публічному контракті [`CoreEvent`].

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::component::LoaderKind;
use super::artifact::ContentPlatform;
use super::ids::InstanceId;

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

/// Тип версії Minecraft у маніфесті Mojang.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    Release,
    Snapshot,
    OldBeta,
    OldAlpha,
    #[serde(other)]
    Other,
}

impl VersionKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Snapshot => "Snapshot",
            Self::OldBeta => "Old Beta",
            Self::OldAlpha => "Old Alpha",
            Self::Other => "Other",
        }
    }
}

/// Запис про одну версію у `version_manifest_v2.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: VersionKind,
    pub url: String,
    #[serde(default)]
    pub time: String,
    #[serde(rename = "releaseTime", default)]
    pub release_time: String,
    #[serde(default)]
    pub sha1: String,
}

/// Стан системних ігрових інструментів на комп'ютері користувача.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SystemToolsStatus {
    pub is_linux: bool,
    pub wayland_session: bool,
    pub wayland_glfw_path: Option<PathBuf>,
    pub gamemode_available: bool,
    pub gamemode_installable: bool,
    pub mangohud_system: bool,
    pub mangohud_portable_lib: Option<PathBuf>,
    pub mangohud_version: Option<String>,
}

impl SystemToolsStatus {
    pub fn mangohud_available(&self) -> bool {
        self.mangohud_system || self.mangohud_portable_lib.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallKind {
    SelfReplaceBinary(PathBuf),
    SelfReplaceAppImage(PathBuf),
    RunInstaller,
    DownloadPackage,
}

/// Інформація про доступне оновлення EXMLauncher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub release_notes: String,
    pub html_url: String,
    pub download_url: String,
    pub asset_name: String,
    pub asset_size: u64,
    pub sha256: Option<String>,
    pub install_kind: InstallKind,
}

/// Результат застосування оновлення.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateApplyOutcome {
    /// Бінарник/AppImage атомарно замінено — можна перезапускати `exe_path`.
    Restarting(PathBuf),
    /// Запущено Windows-інсталятор (NSIS/MSI) — можна закрити лаунчер.
    InstallerLaunched(PathBuf),
    /// Системний пакет (`.deb`/`.rpm`/Arch) завантажено та перевірено за SHA-256.
    DownloadedPackage(PathBuf),
}

// ───────────── Корзина збірки (#22) ─────────────

/// Запит на додавання проєкту до «Корзини збірки» (#22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchInstallRequestItem {
    pub platform: ContentPlatform,
    pub project_id: String,
    #[serde(default)]
    pub version_id: Option<String>,
}

/// Один елемент у побудованому плані встановлення (кореневий мод або залежність).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedInstallItem {
    pub platform: ContentPlatform,
    pub project_id: String,
    pub version_id: String,
    pub title: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub target_subdir: String,
    pub is_dependency: bool,
    pub already_cached: bool,
    #[serde(default)]
    pub required_by: Vec<String>,
    #[serde(default)]
    pub download_url: Option<String>,
}

/// Попередження або конфлікт, виявлений до початку завантаження.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BatchConflict {
    DuplicateProject {
        platform: ContentPlatform,
        project_id: String,
        title: String,
    },
    VersionConflict {
        platform: ContentPlatform,
        project_id: String,
        title: String,
        requested_versions: Vec<String>,
    },
    IncompatibleMod {
        platform: ContentPlatform,
        project_id: String,
        title: String,
        reason: String,
    },
    DownloadBlocked {
        platform: ContentPlatform,
        project_id: String,
        title: String,
        reason: String,
    },
}

/// Зведений план пакетного встановлення («Корзина збірки», #22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchInstallPlan {
    pub instance_id: InstanceId,
    pub items: Vec<PlannedInstallItem>,
    pub total_size_bytes: u64,
    pub download_size_bytes: u64,
    pub estimated_ram_mb: u64,
    pub conflicts: Vec<BatchConflict>,
}

impl BatchInstallPlan {
    pub fn has_blocking_conflicts(&self) -> bool {
        self.conflicts.iter().any(|c| {
            matches!(
                c,
                BatchConflict::VersionConflict { .. }
                    | BatchConflict::IncompatibleMod { .. }
                    | BatchConflict::DownloadBlocked { .. }
            )
        })
    }
}

// ───────────── Профілі й прев'ю «Оптимізувати FPS» (#1, #17) ─────────────

/// Профіль оптимізації FPS (#1, #17).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptProfile {
    Minimal,
    #[default]
    Balanced,
    MaxIgpu,
    ShadersReady,
}

impl OptProfile {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Minimal => "Мінімальний",
            Self::Balanced => "Збалансований",
            Self::MaxIgpu => "Максимум на iGPU",
            Self::ShadersReady => "Під шейдери",
        }
    }
}

/// Рівень важливості попередження про сумісність оптимізатора.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptWarningSeverity {
    Info,
    Warning,
}

/// Попередження про сумісність встановленого моду з обраним профілем оптимізації.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptWarning {
    pub severity: OptWarningSeverity,
    pub mod_name: String,
    pub message: String,
    pub recommendation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigPatchFormat {
    KeyValueTxt,
    JsonMerge,
}

/// Один запланований патч файлу конфігурації (прев'ю до застосування).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigPatch {
    pub relative_path: String,
    pub summary: String,
    pub format: ConfigPatchFormat,
    pub entries: BTreeMap<String, String>,
}

/// Опис одного оптимізаційного слота у плані.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedOptSlot {
    pub primary_slug: String,
    pub display_name: String,
    pub skipped_reason: Option<String>,
}

/// Повний план розумної оптимізації інстансу для прев'ю в UI (#17).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptimizationPlan {
    pub profile: OptProfile,
    pub slots_to_install: Vec<PlannedOptSlot>,
    pub skipped_slots: Vec<PlannedOptSlot>,
    pub warnings: Vec<OptWarning>,
    pub config_patches: Vec<ConfigPatch>,
}

// ───────────── Радар Синергії (#21) ─────────────

/// Категорія зв'язку у блоці «Добре поєднується з…».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SynergyKind {
    Addon,
    CompatibilityFix,
    RecommendedPair,
    Dependency,
}

impl SynergyKind {
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Addon => "Аддон",
            Self::CompatibilityFix => "Фікс сумісності",
            Self::RecommendedPair => "Гарна пара",
            Self::Dependency => "Залежність",
        }
    }
}

/// Одна рекомендація у Радарі Синергії.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynergySuggestion {
    pub slug: String,
    pub title: String,
    pub reason: String,
    pub kind: SynergyKind,
    pub platform: ContentPlatform,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
}

/// Запит до Радара Синергії.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynergyQuery {
    pub platform: ContentPlatform,
    pub project_id: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub minecraft_version: Option<String>,
    #[serde(default)]
    pub loader: Option<LoaderKind>,
    /// `false` — лише миттєвий офлайн-індекс; `true` — кураторський індекс + онлайн-пошук.
    #[serde(default)]
    pub online: bool,
}

// ───────────── Верифікація `.jar` (#9) ─────────────

/// Статус криптографічної перевірки перехопленого або зовнішнього `.jar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactVerificationState {
    Verified,
    Unknown,
    Mismatch,
}

/// Інформація про перевірку `.jar` для відображення бейджа в UI (#9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactVerificationInfo {
    pub artifact_id: super::ids::ArtifactId,
    pub status: ArtifactVerificationState,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub algorithm: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}
