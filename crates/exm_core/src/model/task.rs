//! Стадії та результати фонових задач.

use serde::{Deserialize, Serialize};

/// Стадія задачі для прогрес-бару.
///
/// **Публічний контракт** (`CoreEvent::TaskProgress`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStage {
    Queued,
    ResolvingMetadata,
    Downloading,
    Verifying,
    Extracting,
    Installing,
    ProvisioningJava,
    Launching,
    Syncing,
    Finalizing,
}

/// Чим завершилась задача.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TaskOutcome {
    Succeeded,
    Cancelled,
    Failed { message: String },
}
