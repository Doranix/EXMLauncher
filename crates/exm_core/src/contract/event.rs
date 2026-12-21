//! Події Core → UI.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::GlobalConfig;
use crate::crash::CrashDiagnosis;
use crate::error::ErrorCode;
use crate::model::{
    AccountProfile, AppUpdateInfo, ArtifactDestination, ArtifactId, AvailableJavaReleases,
    ComponentList, ContentPlatform, ContentSearchHit, FriendCode, FriendNode, InstalledMod,
    InstanceAssets, InstanceConfig, InstanceId, InstanceState, InstanceSuggestion,
    InstanceSummary, InterceptedArtifact, JavaInstallation, LoaderKind, LogLevel, ModUpdateInfo,
    NodeId, OnlineSkinHit, OpenWorld, ServerConfig, ServerId, ServerState, ServerStats, StoredMod,
    SyncPlan, SystemToolsStatus, TaskId, TaskOutcome, TaskStage, UpdateApplyOutcome, VersionEntry,
    WardrobeState, WorldSessionId,
};

/// Подія від ядра до UI.
///
/// **ПУБЛІЧНИЙ КОНТРАКТ — не ламати без потреби** (див. правила в [`crate::contract`]).
/// UI має бути толерантним до невідомих/неочікуваних подій (ігнорувати їх).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CoreEvent {
    /// Рантайм піднявся; перша подія в потоці.
    CoreReady {
        contract_version: u32,
        core_version: String,
        data_dir: PathBuf,
    },

    // ───────────── Задачі ─────────────
    TaskStarted {
        task_id: TaskId,
        title: String,
        #[serde(default)]
        instance_id: Option<InstanceId>,
    },
    TaskProgress {
        task_id: TaskId,
        stage: TaskStage,
        bytes_done: u64,
        /// `None` — невизначений прогрес.
        bytes_total: Option<u64>,
    },
    TaskFinished { task_id: TaskId, outcome: TaskOutcome },

    // ───────────── Фаза 1 ─────────────
    VersionsListed {
        versions: Vec<VersionEntry>,
        latest_release: String,
        latest_snapshot: String,
    },
    InstancesListed { instances: Vec<InstanceSummary> },
    /// Знайдені локальні інсталяції Java (відсортовані від новішої).
    JavaListed { installations: Vec<JavaInstallation> },
    /// Доступні релізи Java з Eclipse Adoptium API v3 (динамічний список без хардкоду).
    AvailableJavaReleasesLoaded { releases: AvailableJavaReleases },
    /// Стан інтеграцій, вшитих при збірці (щоб UI знав, чи доступний CurseForge).
    IntegrationStatus {
        msa_configured: bool,
        curseforge_configured: bool,
    },
    InstanceStateChanged { instance_id: InstanceId, state: InstanceState },
    /// Рядок stdout/stderr гри.
    InstanceLogLine { instance_id: InstanceId, level: LogLevel, text: String },
    /// Автоматично виявлено реальний LAN-порт, відкритий всередині Minecraft («Open to LAN», #16).
    LanPortDetected { instance_id: InstanceId, port: u16 },
    AccountsUpdated { accounts: Vec<AccountProfile> },
    /// MSA device-code: показати користувачу код і посилання.
    MsaDeviceCode { user_code: String, verification_uri: String, expires_in_secs: u32 },

    // ───────────── Фаза 2 ─────────────
    ContentSearchResults { hits: Vec<ContentSearchHit>, total: u32 },
    /// Завершення встановлення проєкту з Каталогу (моду/ресурспаку/шейдеру/модпаку) для фідбеку на картці.
    ContentInstallFinished {
        instance_id: Option<InstanceId>,
        platform: ContentPlatform,
        project_id: String,
        success: bool,
        message: Option<String>,
    },
    /// Закешована іконка проєкту з Каталогу готова на диску (`cache/icons/<hash>.png`).
    CatalogIconReady { url: String, path: PathBuf },
    ModLibraryListed { mods: Vec<StoredMod> },
    /// `download-interceptor` знайшов мод/модпак → показати модалку.
    ArtifactIntercepted {
        artifact: Box<InterceptedArtifact>,
        suggested_instances: Vec<InstanceSuggestion>,
    },
    ArtifactApplied { artifact_id: ArtifactId, destination: ArtifactDestination },

    // ───────────── Фаза 3 ─────────────
    SyncPlanReady { plan: Box<SyncPlan> },
    SyncCompleted { instance_id: InstanceId },

    // ───────────── Фаза 4 ─────────────
    FriendsPresenceUpdated { friends: Vec<FriendNode> },
    /// Отримано новий вхідний запит у друзі через глобальну P2P-мережу.
    FriendRequestReceived { node_id: NodeId, display_name: String },
    /// Запит у друзі надіслано (або поставлено в чергу до появи друга онлайн).
    FriendRequestSent { display_name: String, delivered_online: bool },
    WorldHosted { world: Box<OpenWorld> },
    WorldHostingStopped { session_id: WorldSessionId },

    // ───────────── Фаза 5 ─────────────
    ServersListed { servers: Vec<ServerConfig> },
    ServerStateChanged { server_id: ServerId, state: ServerState },
    ServerLogLine { server_id: ServerId, level: LogLevel, text: String },
    ServerStatsUpdated { server_id: ServerId, stats: ServerStats },

    // ───────────── Конфіг, деталі інстансу, лоадери, QoL ─────────────
    GlobalConfigLoaded { config: Box<GlobalConfig> },
    InstanceDetailLoaded {
        config: Box<InstanceConfig>,
        components: ComponentList,
        mods: Vec<InstalledMod>,
        assets: InstanceAssets,
    },
    LoaderVersionsListed {
        loader: LoaderKind,
        minecraft_version: String,
        versions: Vec<String>,
    },
    LogsUploaded {
        instance_id: InstanceId,
        url: String,
    },
    LocalIdentityLoaded {
        friend_code: FriendCode,
    },
    HostInviteReady {
        session_id: WorldSessionId,
        invite_code: String,
    },
    TunnelReady {
        local_port: u16,
        host_name: String,
    },
    /// Гість стукає у світ хоста (EXMLauncher Handshake #27), але LAN ще не відкрито.
    HostWorldKnock {
        guest_name: String,
        world_name: String,
    },
    SyncManifestGenerated {
        instance_id: InstanceId,
        mod_count: usize,
        sha256: String,
    },
    /// Діагноз Crash Analyzer після аварійного завершення гри (Ідея #10).
    CrashReportDetected {
        instance_id: InstanceId,
        diagnosis: Box<CrashDiagnosis>,
    },
    /// Результат перевірки оновлень модів інстансу (Ідея #9).
    ModUpdatesChecked {
        instance_id: InstanceId,
        updates: Vec<ModUpdateInfo>,
        has_rollback_snapshot: bool,
    },
    /// Завантажений локальний Гардероб (скіни + плащі).
    WardrobeLoaded {
        wardrobe: WardrobeState,
    },
    /// Результати онлайн-пошуку скінів (Mojang / Ely.by / MineSkin).
    OnlineSkinsFound {
        hits: Vec<OnlineSkinHit>,
    },
    /// Стан системних ігрових інструментів (Wayland, GameMode, MangoHud).
    SystemToolsDetected {
        status: SystemToolsStatus,
    },
    /// Пакет оптимізації FPS встановлено в інстанс.
    OptimizationPackInstalled {
        instance_id: InstanceId,
        installed: Vec<String>,
        already_present: usize,
        unavailable: usize,
    },
    /// На GitHub Releases доступна нова версія EXMLauncher.
    UpdateAvailable {
        info: Box<AppUpdateInfo>,
    },
    /// Поточна версія EXMLauncher уже актуальна (при ручній перевірці).
    UpdateUpToDate {
        current_version: String,
    },
    /// Оновлення EXMLauncher успішно завантажено та застосовано.
    UpdateInstalled {
        outcome: UpdateApplyOutcome,
        version: String,
    },

    // ───────────── Зворотний зв'язок (#8 / #13) ─────────────
    FeedbackStatus {
        active: bool,
        #[serde(default)]
        detail: Option<String>,
    },
    FeedbackSubmitted {
        id: String,
    },
    FeedbackFailed {
        reason: String,
    },

    // ───────────── Корзина збірки (#22) ─────────────
    BatchInstallPlanReady {
        plan: Box<crate::model::BatchInstallPlan>,
    },
    BatchInstallCompleted {
        instance_id: InstanceId,
        installed_count: usize,
    },

    // ───────────── Розумний оптимізатор FPS (#1 / #17) ─────────────
    OptimizationPlanReady {
        instance_id: InstanceId,
        plan: Box<crate::model::OptimizationPlan>,
    },
    OptimizationBackupRestored {
        instance_id: InstanceId,
        restored_files: usize,
    },

    // ───────────── Радар Синергії (#21) ─────────────
    ModSynergiesFound {
        platform: ContentPlatform,
        project_id: String,
        suggestions: Vec<crate::model::SynergySuggestion>,
    },

    // ───────────── Верифікація `.jar` (#9) ─────────────
    ArtifactVerificationReady {
        info: crate::model::ArtifactVerificationInfo,
    },

    // ───────────── Радар клавіш (#24) ─────────────
    InstanceKeybindsScanned {
        instance_id: InstanceId,
        report: crate::keybinds::KeybindReport,
    },

    // ───────────── Інкрементальні бекапи світів (#10) ─────────────
    WorldSnapshotsListed {
        instance_id: InstanceId,
        snapshots: Vec<crate::backup::WorldSnapshot>,
    },
    WorldSnapshotCreated {
        instance_id: InstanceId,
        snapshot: crate::backup::WorldSnapshot,
    },
    WorldSnapshotRestored {
        instance_id: InstanceId,
        snapshot: crate::backup::WorldSnapshot,
    },

    // ───────────── Цифровий паспорт профілю `.exmpass` (#11) ─────────────
    PassportExported {
        dest: PathBuf,
        manifest: crate::passport::ExmPassManifest,
    },
    PassportInspected {
        path: PathBuf,
        manifest: crate::passport::ExmPassManifest,
    },
    PassportImported {
        report: crate::passport::PassportImportReport,
    },

    // ───────────── Помилки ─────────────
    ErrorOccurred {
        code: ErrorCode,
        message: String,
        recoverable_hint: Option<String>,
    },
}

impl CoreEvent {
    /// Зручний конструктор помилки з [`CoreError`](crate::CoreError).
    pub fn from_error(err: &crate::CoreError) -> Self {
        Self::ErrorOccurred {
            code: err.code(),
            message: err.to_string(),
            recoverable_hint: err.recoverable_hint(),
        }
    }
}
