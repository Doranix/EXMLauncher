//! Друзі, Presence та відкриті світи (Фаза 4).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::component::LoaderKind;
use super::ids::{NodeId, WorldSessionId};

/// Короткий код друга (base32 від відбитка публічного ключа), напр. `EXM-7Q4K-2ZPA`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FriendCode(pub String);

/// Стан дружби з вузлом (підтверджена або очікує рішення).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FriendshipState {
    /// Взаємно підтверджений друг.
    #[default]
    Accepted,
    /// Ми надіслали запит у друзі — очікуємо підтвердження.
    OutgoingPending,
    /// Отримано вхідний запит у друзі — очікує нашого «Прийняти» / «Відхилити».
    IncomingPending,
}

/// Друг у локальному списку + його останній відомий Presence.
///
/// **Публічний контракт** (`CoreEvent::FriendsPresenceUpdated`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendNode {
    pub node_id: NodeId,
    pub display_name: String,
    pub friend_code: FriendCode,
    /// Публічний ключ Ed25519.
    pub public_key: [u8; 32],
    #[serde(default)]
    pub relation: FriendshipState,
    pub added_at: DateTime<Utc>,
    pub presence: PresenceStatus,
    pub open_world: Option<OpenWorld>,
    pub last_seen: Option<DateTime<Utc>>,
}

/// Статус присутності.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PresenceStatus {
    Offline,
    Online,
    InGame { instance_name: String },
    /// Хостить світ/сервер (деталі в `FriendNode::open_world`).
    Hosting,
}

/// Хто може приєднатися.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessMode {
    FriendsOnly,
    InviteOnly,
    ByCode,
}

/// Тип опублікованої сесії.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenWorldKind {
    /// «Відкрити для LAN» з клієнта.
    Lan,
    /// Виділений сервер, піднятий з лаунчера.
    DedicatedServer,
}

/// Відкритий світ, опублікований через Presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenWorld {
    pub session_id: WorldSessionId,
    pub kind: OpenWorldKind,
    pub world_name: String,
    pub instance_name: String,
    pub minecraft_version: String,
    pub loader: Option<LoaderKind>,
    pub access: AccessMode,
    pub players: u32,
    pub max_players: Option<u32>,
    /// SHA-256 від `sync-manifest.json` хоста — гість одразу бачить, чи треба синхронізуватися.
    pub sync_manifest_sha256: Option<String>,
}
