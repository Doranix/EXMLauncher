//! Команди UI → Core.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::GlobalConfig;
use crate::model::{
    AccessMode, AccountId, ArtifactDestination, ArtifactId, ComponentList, ContentPlatform,
    ContentQuery, FriendCode, InstanceConfig, InstanceId, LoaderKind, ModUpdateInfo, NodeId,
    OnlineSkinHit, ServerId, SkinModel, SyncManifest, SyncPlanId, TaskId, WorldSessionId,
};

/// Параметри створення інстансу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateInstanceRequest {
    pub name: String,
    pub group: Option<String>,
    pub icon_key: Option<String>,
    pub minecraft_version: String,
    /// `None` — Vanilla.
    pub loader: Option<(LoaderKind, String)>,
}

/// Режим Quick Play при запуску (`--quickPlay*` для 1.20+, фолбеки для старіших).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum QuickPlay {
    /// `--quickPlayMultiplayer host:port` (або `--server/--port` / `servers.dat`).
    Multiplayer { host: String, port: u16 },
    /// `--quickPlaySingleplayer <world>`.
    Singleplayer { world: String },
}

/// Команда від UI до ядра.
///
/// **ПУБЛІЧНИЙ КОНТРАКТ — не ламати без потреби** (див. правила в [`crate::contract`]).
/// Кожна команда обробляється у власній tokio-задачі; результат повертається
/// подіями [`CoreEvent`](super::CoreEvent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CoreCommand {
    // ───────────── Фаза 1: інстанси, акаунти, запуск ─────────────
    /// Завантажити список версій Minecraft (Mojang Piston Meta) → `CoreEvent::VersionsListed`.
    FetchVersions { force_refresh: bool },
    /// Перечитати `instances/` → `CoreEvent::InstancesListed`.
    RefreshInstances,
    /// Створити інстанс → `TaskStarted`… → `InstancesListed`.
    CreateInstance { request: CreateInstanceRequest },
    /// Підготувати файли клієнта (метадані, бібліотеки, асети) для існуючого інстансу.
    PrepareInstance { id: InstanceId },
    /// Знайти локальні інсталяції Java → `CoreEvent::JavaListed`.
    DetectJava,
    /// Зберегти змінений конфіг інстансу (атомарно).
    UpdateInstanceConfig { config: Box<InstanceConfig> },
    DeleteInstance { id: InstanceId },
    /// Імпорт каталогу інстансу Prism (`instance.cfg` + `mmc-pack.json`).
    ImportPrismInstance { source_dir: PathBuf },
    /// Підготувати (meta, libraries, assets, Java) і запустити гру.
    LaunchInstance {
        id: InstanceId,
        /// `None` — акаунт за замовчуванням.
        account_id: Option<AccountId>,
        quick_play: Option<QuickPlay>,
    },
    KillInstance { id: InstanceId },
    /// Перечитати акаунти → `CoreEvent::AccountsUpdated`.
    RefreshAccounts,
    AddOfflineAccount { username: String },
    /// Почати MSA device-code потік → `CoreEvent::MsaDeviceCode`.
    BeginMicrosoftLogin,
    AddAuthlibAccount { server_url: String, username: String, password: String },
    RemoveAccount { id: AccountId },
    SetDefaultAccount { id: AccountId },
    CancelTask { task_id: TaskId },

    // ───────────── Фаза 2: контент, мод-база, interceptor ─────────────
    SearchContent { query: ContentQuery },
    InstallContent {
        instance_id: InstanceId,
        platform: ContentPlatform,
        project_id: String,
        version_id: Option<String>,
    },
    /// Увімкнути/вимкнути мод інстансу (`.disabled`).
    ToggleInstanceMod { instance_id: InstanceId, file_name: String, enabled: bool },
    RefreshModLibrary,
    /// Імпорт `.mrpack` / CurseForge `.zip` як нового інстансу.
    ImportModpack { path: PathBuf },
    ExportModpack { instance_id: InstanceId, dest: PathBuf, platform: ContentPlatform },
    /// Вручну ідентифікувати файл (drag&drop) → `ArtifactIntercepted`.
    ResolveDownloadArtifact { path: PathBuf },
    ApplyInterceptedArtifact {
        artifact_id: ArtifactId,
        destination: ArtifactDestination,
        delete_source: bool,
    },
    /// «Проігнорувати»; `remember` — не спрацьовувати повторно на той самий хеш.
    DismissInterceptedArtifact { artifact_id: ArtifactId, remember: bool },
    SetInterceptorEnabled { enabled: bool },

    // ───────────── Фаза 3: Mod Sync ─────────────
    /// Порівняти локальний інстанс із маніфестом хоста → `SyncPlanReady`.
    /// `manifest = None` — завантажити маніфест із вузла `host`.
    ComputeModSyncDiff {
        instance_id: InstanceId,
        host: NodeId,
        manifest: Option<Box<SyncManifest>>,
    },
    ExecuteModSync { plan_id: SyncPlanId },
    RollbackModSync { instance_id: InstanceId },

    // ───────────── Фаза 4: друзі та мережа ─────────────
    AddFriend { code: FriendCode },
    AcceptFriendRequest { node_id: NodeId },
    RejectFriendRequest { node_id: NodeId },
    RemoveFriend { node_id: NodeId },
    /// Опублікувати відкритий LAN-світ інстансу друзям.
    HostWorld { instance_id: InstanceId, lan_port: u16, access: AccessMode },
    StopHosting { session_id: WorldSessionId },
    /// Синхронізувати (за потреби) і приєднатися до світу друга.
    JoinFriendWorld {
        friend: NodeId,
        session_id: WorldSessionId,
        /// `None` — створити/знайти прив'язаний інстанс під світ друга.
        instance_id: Option<InstanceId>,
    },

    // ───────────── Фаза 5: сервери ─────────────
    CreateServerFromInstance { instance_id: InstanceId, name: String },
    StartServer { server_id: ServerId },
    StopServer { server_id: ServerId },
    SendServerCommand { server_id: ServerId, line: String },

    /// Завантажити глобальний `config.toml` → `CoreEvent::GlobalConfigLoaded`.
    GetGlobalConfig,
    /// Атомарно зберегти глобальний `config.toml` і застосувати налаштування (API-ключ, watcher).
    UpdateGlobalConfig { config: Box<GlobalConfig> },
    /// Завантажити деталі інстансу (конфіг, компоненти, моди) → `CoreEvent::InstanceDetailLoaded`.
    GetInstanceDetail { id: InstanceId },
    /// Оновити компоненти інстансу (версія MC / лоадер) і зберегти `components.json`.
    UpdateInstanceComponents { id: InstanceId, components: ComponentList },
    /// Завантажити доступні версії лоадера для версії MC → `CoreEvent::LoaderVersionsListed`.
    FetchLoaderVersions { loader: LoaderKind, minecraft_version: String },
    /// Автоматично завантажити JRE (Eclipse Adoptium) → `CoreEvent::JavaListed`.
    ProvisionJava { major_version: u32 },
    /// Запитати актуальний список доступних версій Java в Adoptium → `CoreEvent::AvailableJavaReleasesLoaded`.
    FetchAvailableJavaReleases,
    /// Видалити керовану (`Managed`) Java з каталогу лаунчера або прибрати `Custom`-шлях → `CoreEvent::JavaListed`.
    RemoveJava { path: PathBuf },
    /// Додати власний шлях до `java` (перевіряється через `probe_java`) → `CoreEvent::JavaListed`.
    AddCustomJava { path: PathBuf },
    /// Завантажити логи на `mclo.gs` з автоцензурою → `CoreEvent::LogsUploaded`.
    UploadLogs { instance_id: InstanceId, content: String },
    /// Видалити мод з інстансу (та його `.index/*.pw.toml`).
    RemoveInstanceMod { instance_id: InstanceId, file_name: String },
    /// Прокинути мод із локальної мод-бази (`store/mods/<sha256>.jar`) в інстанс через hardlink/копію.
    InstallStoredModToInstance { sha256: String, instance_id: InstanceId },
    /// Завантажити власний Friend Code та список друзів.
    RefreshSocial,
    /// Приєднатися до світу друга за кодом запрошення (`EXM-JOIN-...`) і (опційно) одразу запустити гру.
    JoinByInviteCode {
        invite_code: String,
        instance_id: Option<InstanceId>,
    },
    /// Згенерувати `sync-manifest.json` для інстансу (Фаза 3).
    GenerateSyncManifest { instance_id: InstanceId },
    /// Перечитати список виділених серверів (Фаза 5).
    RefreshServers,
    /// Перевірити оновлення модів інстансу через Modrinth bulk update API (Ідея #9).
    CheckModUpdates { instance_id: InstanceId },
    /// Оновити обрані моди інстансу зі збереженням snapshot для відкоту (Ідеї #9–#10).
    UpdateInstanceMods {
        instance_id: InstanceId,
        updates: Vec<ModUpdateInfo>,
    },
    /// Відкотити моди інстансу до попереднього snapshot перед масовим оновленням (Ідея #10).
    RollbackModsSnapshot { instance_id: InstanceId },
    /// Клонувати (дублювати) інстанс із hardlink модів (Ідея #11).
    DuplicateInstance {
        id: InstanceId,
        new_name: String,
        copy_saves: bool,
    },
    /// Імпортувати модпак за URL на `pack.toml` (Packwiz, Ідея #5).
    ImportPackwizUrl {
        url: String,
        name: Option<String>,
    },
    /// Перемкнути живий FS-watcher (`notify`) на активний інстанс (Ідея #13).
    WatchActiveInstance { instance_id: Option<InstanceId> },
    /// Видалити конкретний мод із локальної мод-бази (`store/mods/`, Ідея #17).
    RemoveStoredMod { sha256: String },
    /// Очистити всі невикористовувані (`used_by == 0`) моди з локальної мод-бази (Ідеї #14, #17).
    PruneUnusedStoredMods,

    // ───────────── Гардероб скінів і плащів ─────────────
    RefreshWardrobe,
    ImportSkinFile {
        path: PathBuf,
        model: Option<SkinModel>,
    },
    ImportCapeFile {
        path: PathBuf,
    },
    ApplyAccountSkin {
        account_id: AccountId,
        skin_id: Option<String>,
        model: Option<SkinModel>,
    },
    ApplyAccountCape {
        account_id: AccountId,
        cape_id: Option<String>,
    },
    RemoveSkin {
        skin_id: String,
    },
    RemoveCape {
        cape_id: String,
    },
    SearchOnlineSkins {
        query: String,
        hd_only: bool,
    },
    DownloadAndApplyOnlineSkin {
        hit: OnlineSkinHit,
        account_id: Option<AccountId>,
    },

    // ───────────── Системні інструменти (Wayland / GameMode / MangoHud) ─────────────
    DetectSystemTools,
    InstallMangoHud,
    InstallGameMode,
    /// Встановити 1-клік пакет оптимізації FPS для інстансу (Sodium/Embeddium, Lithium, FerriteCore, ImmediatelyFast).
    InstallOptimizationPack { instance_id: InstanceId },
    /// Перевірити наявність нової версії EXMLauncher на GitHub Releases.
    CheckForUpdates { manual: bool },
    /// Завантажити та атомарно встановити оновлення EXMLauncher (не чіпаючи файли даних).
    InstallAppUpdate { info: Box<crate::model::AppUpdateInfo> },

    /// Встановити онлайн-модпак із Каталогу (Modrinth / CurseForge / FTB) — автоматично створює новий інстанс.
    InstallOnlineModpack {
        platform: ContentPlatform,
        project_id: String,
        version_id: Option<String>,
        title: Option<String>,
    },
    /// Фоново завантажити та закешувати іконки контенту з Каталогу (`cache/icons/`).
    FetchCatalogIcons { urls: Vec<String> },

    // ───────────── Зворотний зв'язок (#8 / #13) ─────────────
    /// Перевірити, чи активний сервіс фідбеку (`feedback-hub`).
    GetFeedbackStatus,
    /// Надіслати повідомлення зворотного зв'язку.
    SubmitFeedback { topic: String, message: String },

    // ───────────── Корзина збірки (#22) ─────────────
    /// Побудувати попередній план пакетного встановлення з деревом залежностей і конфліктами.
    PlanBatchInstall {
        instance_id: InstanceId,
        requests: Vec<crate::model::BatchInstallRequestItem>,
    },
    /// Підтверджено запустити пакетне встановлення за готовим планом.
    ExecuteBatchInstall {
        plan: Box<crate::model::BatchInstallPlan>,
    },

    // ───────────── Розумний оптимізатор FPS (#1 / #17) ─────────────
    /// Побудувати план оптимізації для прев'ю (слоти, попередження сумісності, патчі конфігів).
    PreviewOptimizationPlan {
        instance_id: InstanceId,
        profile: crate::model::OptProfile,
    },
    /// Застосувати обраний план оптимізації (та опційно патчі конфігів із бекапом `.opt-backup/`).
    ApplyOptimizationPlan {
        instance_id: InstanceId,
        plan: Box<crate::model::OptimizationPlan>,
        apply_config_patches: bool,
    },
    /// Відкотити патчі конфігів оптимізатора з `.opt-backup/`.
    RestoreOptimizationBackup { instance_id: InstanceId },

    // ───────────── Радар Синергії (#21) ─────────────
    /// Знайти сумісні аддони, фікси та пари для обраного мода.
    FindModSynergies {
        query: crate::model::SynergyQuery,
    },

    // ───────────── Радар клавіш (#24) ─────────────
    /// Просканувати `options.txt` інстансу на конфлікти клавіш.
    ScanInstanceKeybinds { instance_id: InstanceId },

    // ───────────── Інкрементальні бекапи світів (#10) ─────────────
    /// Отримати список збережених знімків світів інстансу.
    ListWorldSnapshots {
        instance_id: InstanceId,
        world_name: Option<String>,
    },
    /// Створити ручний інкрементальний знімок світу.
    CreateWorldSnapshot {
        instance_id: InstanceId,
        world_name: String,
        label: Option<String>,
    },
    /// Відновити світ із вибраного знімка.
    RestoreWorldSnapshot {
        instance_id: InstanceId,
        world_name: String,
        snapshot_id: String,
    },

    // ───────────── Цифровий паспорт профілю `.exmpass` (#11) ─────────────
    /// Експортувати компактний архів профілю `.exmpass`.
    ExportPassport {
        dest: PathBuf,
        options: crate::passport::PassportExportOptions,
    },
    /// Переглянути маніфест `.exmpass` без розпакування.
    InspectPassport { path: PathBuf },
    /// Перевірити й імпортувати `.exmpass`.
    ImportPassport {
        path: PathBuf,
        options: crate::passport::PassportImportOptions,
    },

    /// Коректно зупинити рантайм ядра.
    Shutdown,
}

impl CoreCommand {
    /// Коротка назва команди для логів/помилок.
    pub fn name(&self) -> &'static str {
        match self {
            Self::FetchVersions { .. } => "FetchVersions",
            Self::RefreshInstances => "RefreshInstances",
            Self::CreateInstance { .. } => "CreateInstance",
            Self::PrepareInstance { .. } => "PrepareInstance",
            Self::DetectJava => "DetectJava",
            Self::UpdateInstanceConfig { .. } => "UpdateInstanceConfig",
            Self::DeleteInstance { .. } => "DeleteInstance",
            Self::ImportPrismInstance { .. } => "ImportPrismInstance",
            Self::LaunchInstance { .. } => "LaunchInstance",
            Self::KillInstance { .. } => "KillInstance",
            Self::RefreshAccounts => "RefreshAccounts",
            Self::AddOfflineAccount { .. } => "AddOfflineAccount",
            Self::BeginMicrosoftLogin => "BeginMicrosoftLogin",
            Self::AddAuthlibAccount { .. } => "AddAuthlibAccount",
            Self::RemoveAccount { .. } => "RemoveAccount",
            Self::SetDefaultAccount { .. } => "SetDefaultAccount",
            Self::CancelTask { .. } => "CancelTask",
            Self::SearchContent { .. } => "SearchContent",
            Self::InstallContent { .. } => "InstallContent",
            Self::ToggleInstanceMod { .. } => "ToggleInstanceMod",
            Self::RefreshModLibrary => "RefreshModLibrary",
            Self::ImportModpack { .. } => "ImportModpack",
            Self::ExportModpack { .. } => "ExportModpack",
            Self::ResolveDownloadArtifact { .. } => "ResolveDownloadArtifact",
            Self::ApplyInterceptedArtifact { .. } => "ApplyInterceptedArtifact",
            Self::DismissInterceptedArtifact { .. } => "DismissInterceptedArtifact",
            Self::SetInterceptorEnabled { .. } => "SetInterceptorEnabled",
            Self::ComputeModSyncDiff { .. } => "ComputeModSyncDiff",
            Self::ExecuteModSync { .. } => "ExecuteModSync",
            Self::RollbackModSync { .. } => "RollbackModSync",
            Self::AddFriend { .. } => "AddFriend",
            Self::AcceptFriendRequest { .. } => "AcceptFriendRequest",
            Self::RejectFriendRequest { .. } => "RejectFriendRequest",
            Self::RemoveFriend { .. } => "RemoveFriend",
            Self::HostWorld { .. } => "HostWorld",
            Self::StopHosting { .. } => "StopHosting",
            Self::JoinFriendWorld { .. } => "JoinFriendWorld",
            Self::CreateServerFromInstance { .. } => "CreateServerFromInstance",
            Self::StartServer { .. } => "StartServer",
            Self::StopServer { .. } => "StopServer",
            Self::SendServerCommand { .. } => "SendServerCommand",
            Self::GetGlobalConfig => "GetGlobalConfig",
            Self::UpdateGlobalConfig { .. } => "UpdateGlobalConfig",
            Self::GetInstanceDetail { .. } => "GetInstanceDetail",
            Self::UpdateInstanceComponents { .. } => "UpdateInstanceComponents",
            Self::FetchLoaderVersions { .. } => "FetchLoaderVersions",
            Self::ProvisionJava { .. } => "ProvisionJava",
            Self::FetchAvailableJavaReleases => "FetchAvailableJavaReleases",
            Self::RemoveJava { .. } => "RemoveJava",
            Self::AddCustomJava { .. } => "AddCustomJava",
            Self::UploadLogs { .. } => "UploadLogs",
            Self::RemoveInstanceMod { .. } => "RemoveInstanceMod",
            Self::InstallStoredModToInstance { .. } => "InstallStoredModToInstance",
            Self::RefreshSocial => "RefreshSocial",
            Self::JoinByInviteCode { .. } => "JoinByInviteCode",
            Self::GenerateSyncManifest { .. } => "GenerateSyncManifest",
            Self::RefreshServers => "RefreshServers",
            Self::CheckModUpdates { .. } => "CheckModUpdates",
            Self::UpdateInstanceMods { .. } => "UpdateInstanceMods",
            Self::RollbackModsSnapshot { .. } => "RollbackModsSnapshot",
            Self::DuplicateInstance { .. } => "DuplicateInstance",
            Self::ImportPackwizUrl { .. } => "ImportPackwizUrl",
            Self::WatchActiveInstance { .. } => "WatchActiveInstance",
            Self::RemoveStoredMod { .. } => "RemoveStoredMod",
            Self::PruneUnusedStoredMods => "PruneUnusedStoredMods",
            Self::RefreshWardrobe => "RefreshWardrobe",
            Self::ImportSkinFile { .. } => "ImportSkinFile",
            Self::ImportCapeFile { .. } => "ImportCapeFile",
            Self::ApplyAccountSkin { .. } => "ApplyAccountSkin",
            Self::ApplyAccountCape { .. } => "ApplyAccountCape",
            Self::RemoveSkin { .. } => "RemoveSkin",
            Self::RemoveCape { .. } => "RemoveCape",
            Self::SearchOnlineSkins { .. } => "SearchOnlineSkins",
            Self::DownloadAndApplyOnlineSkin { .. } => "DownloadAndApplyOnlineSkin",
            Self::DetectSystemTools => "DetectSystemTools",
            Self::InstallMangoHud => "InstallMangoHud",
            Self::InstallGameMode => "InstallGameMode",
            Self::InstallOptimizationPack { .. } => "InstallOptimizationPack",
            Self::CheckForUpdates { .. } => "CheckForUpdates",
            Self::InstallAppUpdate { .. } => "InstallAppUpdate",
            Self::InstallOnlineModpack { .. } => "InstallOnlineModpack",
            Self::FetchCatalogIcons { .. } => "FetchCatalogIcons",
            Self::GetFeedbackStatus => "GetFeedbackStatus",
            Self::SubmitFeedback { .. } => "SubmitFeedback",
            Self::PlanBatchInstall { .. } => "PlanBatchInstall",
            Self::ExecuteBatchInstall { .. } => "ExecuteBatchInstall",
            Self::PreviewOptimizationPlan { .. } => "PreviewOptimizationPlan",
            Self::ApplyOptimizationPlan { .. } => "ApplyOptimizationPlan",
            Self::RestoreOptimizationBackup { .. } => "RestoreOptimizationBackup",
            Self::FindModSynergies { .. } => "FindModSynergies",
            Self::ScanInstanceKeybinds { .. } => "ScanInstanceKeybinds",
            Self::ListWorldSnapshots { .. } => "ListWorldSnapshots",
            Self::CreateWorldSnapshot { .. } => "CreateWorldSnapshot",
            Self::RestoreWorldSnapshot { .. } => "RestoreWorldSnapshot",
            Self::ExportPassport { .. } => "ExportPassport",
            Self::InspectPassport { .. } => "InspectPassport",
            Self::ImportPassport { .. } => "ImportPassport",
            Self::Shutdown => "Shutdown",
        }
    }
}
