//! Виділені сервери (Фаза 5).

use serde::{Deserialize, Serialize};

use super::component::LoaderKind;
use super::ids::{InstanceId, ServerId};
use super::instance::MemorySettings;

/// Політика автентифікації гравців на сервері.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum OnlineModePolicy {
    /// `online-mode=true` — лише ліцензійні акаунти.
    Online,
    /// `online-mode=false`, bind лише на `127.0.0.1`, доступ тільки через тунель друзів.
    PrivateTunnel,
    /// Змішаний режим через серверний мод альтернативної автентифікації (Ely.by тощо).
    AlternativeAuth { auth_server_url: String },
}

/// Політика автобекапів світу.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupPolicy {
    pub interval_minutes: u32,
    pub keep_last: u32,
}

/// Конфіг виділеного сервера — `servers/<id>/server.toml`.
///
/// **Публічний контракт.**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub id: ServerId,
    pub name: String,
    /// Інстанс-джерело (моди/конфіги), якщо сервер створено з нього.
    pub source_instance: Option<InstanceId>,
    pub minecraft_version: String,
    pub loader: Option<(LoaderKind, String)>,
    pub memory: MemorySettings,
    pub port: u16,
    pub online_mode: OnlineModePolicy,
    pub eula_accepted: bool,
    pub backup: Option<BackupPolicy>,
    /// Ручний список модів-винятків (client-only, яких немає в метаданих).
    #[serde(default)]
    pub excluded_mods: Vec<String>,
}

/// Стан процесу сервера.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ServerState {
    Stopped,
    Installing,
    Starting,
    Running,
    Stopping,
    Crashed { exit_code: Option<i32> },
}

/// Метрики сервера для моніторингу.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerStats {
    pub ram_used_mib: u32,
    pub tps: Option<f32>,
    pub players_online: u32,
}
