//! Базові структури даних ядра.
//!
//! **Публічний контракт.** Типи цього модуля серіалізуються на диск
//! (`instance.toml`, `components.json`, `accounts.json`, `sync-manifest.json`)
//! та передаються через [`CoreCommand`](crate::CoreCommand) /
//! [`CoreEvent`](crate::CoreEvent). Зміни мають бути зворотно сумісними:
//! нові поля — лише з `#[serde(default)]`, перейменування — лише з `alias`.

pub mod account;
pub mod artifact;
pub mod component;
pub mod friend;
pub mod ids;
pub mod instance;
pub mod library;
pub mod log;
pub mod runtime_dto;
pub mod server;
pub mod skin;
pub mod sync;
pub mod task;

pub use account::{AccountKind, AccountProfile};
pub use artifact::{
    ArtifactDestination, ArtifactHashes, ArtifactKind, ArtifactMetadata, ArtifactOrigin,
    Compatibility, ContentPlatform, DetectionSignal, InstanceSuggestion, InterceptedArtifact,
};
pub use component::{ComponentList, ComponentRequirement, ComponentSpec, LoaderKind};
pub use friend::{
    AccessMode, FriendCode, FriendNode, FriendshipState, OpenWorld, OpenWorldKind, PresenceStatus,
};
pub use ids::{
    AccountId, ArtifactId, InstanceId, NodeId, ServerId, SyncPlanId, TaskId, WorldSessionId,
};
pub use instance::{
    InstanceConfig, InstanceState, InstanceSummary, JavaSettings, LaunchHooks, ManagedPack,
    ManagedPackKind, MemorySettings, WindowSettings,
};
pub use library::{
    AssetFileEntry, ContentQuery, ContentSearchHit, ContentType, InstalledMod, InstanceAssets,
    ModUpdateInfo, SavedServerEntry, StoredMod, WorldEntry,
};
pub use log::{LogLevel, LogLine};
pub use runtime_dto::{
    AppUpdateInfo, ArtifactVerificationInfo, ArtifactVerificationState, AvailableJavaReleases,
    BatchConflict, BatchInstallPlan, BatchInstallRequestItem, ConfigPatch, ConfigPatchFormat,
    InstallKind, JavaInstallation, JavaSource, OptProfile, OptWarning, OptWarningSeverity,
    OptimizationPlan, PlannedInstallItem, PlannedOptSlot, SynergyKind, SynergyQuery,
    SynergySuggestion, SystemToolsStatus, UpdateApplyOutcome, VersionEntry, VersionKind,
};
pub use server::{OnlineModePolicy, ServerConfig, ServerState, ServerStats};
pub use skin::{CapeItem, OnlineSkinHit, SkinItem, SkinModel, WardrobeState};
pub use sync::{ModSide, ModSource, SyncDiffEntry, SyncManifest, SyncPlan, SyncSummary, SyncedFile, SyncedMod};
pub use task::{TaskOutcome, TaskStage};
