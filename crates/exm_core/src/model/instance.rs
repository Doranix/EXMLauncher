//! Конфігурація та стан інстансу.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::component::LoaderKind;
use super::ids::{InstanceId, TaskId};

/// Поточна версія схеми `instance.toml`.
pub const INSTANCE_SCHEMA_VERSION: u32 = 1;

/// Конфігурація інстансу — вміст `instances/<id>/instance.toml`.
///
/// **Публічний контракт.** Зберігається на диску атомарно
/// ([`crate::fs::atomic`]). Набір компонентів (версія MC, лоадер) живе окремо
/// в `components.json` ([`ComponentList`](super::ComponentList)), як у Prism.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstanceConfig {
    /// Версія схеми для міграцій.
    #[serde(default = "default_schema")]
    pub schema_version: u32,
    pub id: InstanceId,
    pub name: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub icon_key: Option<String>,
    #[serde(default)]
    pub notes: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub last_launch: Option<DateTime<Utc>>,
    #[serde(default)]
    pub total_played_secs: u64,
    /// Ім'я ігрової директорії всередині інстансу (`minecraft` або `.minecraft`).
    #[serde(default = "default_game_dir")]
    pub game_dir_name: String,
    #[serde(default)]
    pub java: JavaSettings,
    /// `None` — брати глобальні значення з `config.toml`.
    #[serde(default)]
    pub memory: Option<MemorySettings>,
    #[serde(default)]
    pub window: WindowSettings,
    #[serde(default)]
    pub hooks: LaunchHooks,
    /// Заповнено, якщо інстанс створено з модпаку (Modrinth/CF/…).
    #[serde(default)]
    pub managed_pack: Option<ManagedPack>,
    /// Перевизначення скіна з локального Гардероба лише для цього інстансу (`None` — скін акаунта).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_override_id: Option<String>,
    /// Перевизначення плаща з локального Гардероба лише для цього інстансу (`None` — плащ акаунта).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cape_override_id: Option<String>,
    /// Невідомі ключі Prism `instance.cfg` (round-trip без втрат).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

fn default_schema() -> u32 {
    INSTANCE_SCHEMA_VERSION
}

fn default_game_dir() -> String {
    "minecraft".to_owned()
}

impl InstanceConfig {
    /// Новий конфіг із дефолтами.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            schema_version: INSTANCE_SCHEMA_VERSION,
            id: InstanceId::new(),
            name: name.into(),
            group: None,
            icon_key: None,
            notes: String::new(),
            created_at: Utc::now(),
            last_launch: None,
            total_played_secs: 0,
            game_dir_name: default_game_dir(),
            java: JavaSettings::default(),
            memory: None,
            window: WindowSettings::default(),
            hooks: LaunchHooks::default(),
            managed_pack: None,
            skin_override_id: None,
            cape_override_id: None,
            extra: BTreeMap::new(),
        }
    }
}

/// Налаштування Java для інстансу.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JavaSettings {
    /// Явний шлях до `java`; `None` — автодобір за вимогою версії MC.
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// Додаткові JVM-аргументи.
    #[serde(default)]
    pub extra_jvm_args: Vec<String>,
    /// Дозволити автозавантаження відсутньої Java (Adoptium/Mojang).
    #[serde(default = "yes")]
    pub auto_provision: bool,
}

fn yes() -> bool {
    true
}

/// Межі пам'яті JVM у MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemorySettings {
    pub min_mib: u32,
    pub max_mib: u32,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            min_mib: 512,
            max_mib: 4096,
        }
    }
}

/// Параметри вікна гри.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSettings {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            width: 854,
            height: 480,
            fullscreen: false,
        }
    }
}

/// Хуки запуску (Prism: `PreLaunchCommand`, `WrapperCommand`, `PostExitCommand`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchHooks {
    #[serde(default)]
    pub pre_launch: Option<String>,
    #[serde(default)]
    pub wrapper: Option<String>,
    #[serde(default)]
    pub post_exit: Option<String>,
}

/// Тип керованого модпаку (Prism `ManagedPackType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ManagedPackKind {
    Modrinth,
    /// CurseForge (у Prism — `flame`).
    #[serde(alias = "flame")]
    CurseForge,
    AtLauncher,
    Technic,
    Ftb,
}

/// Метадані керованого модпаку.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedPack {
    pub kind: ManagedPackKind,
    pub project_id: String,
    pub name: String,
    pub version_id: String,
    pub version_name: String,
}

/// Життєвий цикл інстансу, що бачить UI.
///
/// **Публічний контракт** (передається в `CoreEvent::InstanceStateChanged`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum InstanceState {
    Idle,
    /// Йде підготовка (метадані, бібліотеки, асети, Java).
    Preparing { task_id: TaskId },
    Running { pid: u32 },
    Stopping,
    /// Процес завершився з ненульовим кодом.
    Crashed { exit_code: Option<i32> },
}

/// Легка проекція інстансу для полиці в UI.
///
/// **Публічний контракт** (передається в `CoreEvent::InstancesListed`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstanceSummary {
    pub id: InstanceId,
    pub name: String,
    pub group: Option<String>,
    pub icon_key: Option<String>,
    pub minecraft_version: String,
    pub loader: Option<(LoaderKind, String)>,
    pub mod_count: u32,
    pub last_launch: Option<DateTime<Utc>>,
    pub total_played_secs: u64,
    pub state: InstanceState,
}
