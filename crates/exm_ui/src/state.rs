//! Типи стану, розділів Гібридного Rail, вкладок інстансу, форм, тостів та повідомлень `launcher-ui`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use exm_core::backup::WorldSnapshot;
use exm_core::config::{GlobalConfig, JvmProfile};
use exm_core::model::{
    AccessMode, AccountId, ArtifactDestination, ArtifactId, BatchInstallPlan,
    BatchInstallRequestItem, ComponentList, ContentPlatform, ContentSearchHit, ContentType,
    FriendCode, InstalledMod, InstanceAssets, InstanceConfig, InstanceId, InstanceSuggestion,
    InterceptedArtifact, LoaderKind, LogLevel, ModUpdateInfo, NodeId, OnlineSkinHit, OptProfile,
    OptimizationPlan, ServerId, SkinModel, SyncPlan, SyncPlanId, SynergySuggestion, TaskId,
    TaskStage, WorldSessionId,
};
use exm_core::passport::ExmPassManifest;
use exm_runtime::{CoreEvent, CoreHandle};

use crate::design::icons::Icon;
use crate::design::motion::SpringValue;
use crate::design::theme::{BackgroundStyle, ThemeKind};

pub const LOADER_CHOICES: &[LoaderKind] = &[
    LoaderKind::Vanilla,
    LoaderKind::Fabric,
    LoaderKind::NeoForge,
    LoaderKind::Forge,
    LoaderKind::Quilt,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Home,
    Catalog,
    Servers,
    Friends,
    ModLibrary,
    Accounts,
    Settings,
}

impl Section {
    /// Головні іконки навігації зверху лівого Гібридного Rail.
    pub const RAIL_NAV: [Self; 5] = [
        Self::Home,
        Self::Catalog,
        Self::Servers,
        Self::Friends,
        Self::ModLibrary,
    ];

    pub fn label_for(self, t: &'static crate::i18n::Text) -> &'static str {
        match self {
            Self::Home => t.nav_home,
            Self::Catalog => t.nav_catalog,
            Self::Servers => t.nav_servers,
            Self::Friends => t.nav_friends,
            Self::ModLibrary => t.nav_mod_library,
            Self::Accounts => t.nav_accounts,
            Self::Settings => t.nav_settings,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Home => Icon::Home,
            Self::Catalog => Icon::Compass,
            Self::Servers => Icon::Server,
            Self::Friends => Icon::Users,
            Self::ModLibrary => Icon::Archive,
            Self::Accounts => Icon::User,
            Self::Settings => Icon::Settings,
        }
    }
}

/// Вкладки всередині напівпрозорої панелі інстансу.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstanceTab {
    #[default]
    Mods,
    Worlds,
    ResourcePacks,
    Shaders,
    Screenshots,
    VersionLoader,
    Settings,
    Console,
}

impl InstanceTab {
    pub const ALL: [Self; 8] = [
        Self::Mods,
        Self::Worlds,
        Self::ResourcePacks,
        Self::Shaders,
        Self::Screenshots,
        Self::VersionLoader,
        Self::Settings,
        Self::Console,
    ];

    pub fn icon(self) -> Icon {
        match self {
            Self::Mods => Icon::Puzzle,
            Self::Worlds => Icon::Globe,
            Self::ResourcePacks => Icon::Layers,
            Self::Shaders => Icon::Sparkles,
            Self::Screenshots => Icon::Image,
            Self::VersionLoader => Icon::Cpu,
            Self::Settings => Icon::Sliders,
            Self::Console => Icon::Terminal,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mods => "Встановлені моди",
            Self::Worlds => "Світи",
            Self::ResourcePacks => "Ресурспаки",
            Self::Shaders => "Шейдери",
            Self::Screenshots => "Скріншоти",
            Self::VersionLoader => "Версія",
            Self::Settings => "Параметри",
            Self::Console => "Лог",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ActiveTask {
    pub task_id: TaskId,
    pub title: String,
    pub instance_id: Option<InstanceId>,
    pub stage: TaskStage,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    /// Плавно інтерпольований відсоток прогресу (0.0..=100.0) для м'якої анімації смужки (#4).
    pub display_progress: f32,
}

/// Настрій / поза 3D-персонажа у студії скінів (#9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CharacterMood {
    #[default]
    Greeting,
    Idle,
    LaunchReady,
    Celebration,
}

/// Стан плавних фізичних UI-анімацій, переходів та «Ритуалу запуску» (#4, #9, #15).
#[derive(Debug, Clone)]
pub struct UiAnimState {
    pub section_spring: SpringValue,
    pub modal_spring: SpringValue,
    pub launch_ritual_spring: SpringValue,
    pub launch_ritual_active: bool,
    pub mood: CharacterMood,
    pub mood_timer: f32,
}

impl Default for UiAnimState {
    fn default() -> Self {
        Self {
            section_spring: SpringValue::snappy(1.0),
            modal_spring: SpringValue::snappy(1.0),
            launch_ritual_spring: SpringValue::gentle(0.0),
            launch_ritual_active: false,
            mood: CharacterMood::Greeting,
            mood_timer: 3.4,
        }
    }
}

impl UiAnimState {
    pub fn any_spring_moving(&self) -> bool {
        self.section_spring.is_moving()
            || self.modal_spring.is_moving()
            || self.launch_ritual_spring.is_moving()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
    pub created_at: Instant,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub level: LogLevel,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CreateModalTab {
    #[default]
    FromScratch,
    ImportModpack,
    ImportPrism,
    ImportPackwiz,
}

#[derive(Debug, Clone)]
pub struct CreateInstanceForm {
    pub tab: CreateModalTab,
    pub name: String,
    pub minecraft_version: String,
    pub version_filter: String,
    pub show_snapshots: bool,
    pub loader: LoaderKind,
    pub loader_version: String,
    pub group: String,
    pub error: Option<String>,
}

impl CreateInstanceForm {
    pub fn new(default_mc: Option<&str>) -> Self {
        Self {
            tab: CreateModalTab::FromScratch,
            name: String::new(),
            minecraft_version: default_mc.unwrap_or("1.21.4").to_owned(),
            version_filter: String::new(),
            show_snapshots: false,
            loader: LoaderKind::Fabric,
            loader_version: String::new(),
            group: String::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct InstanceDetailState {
    pub config: InstanceConfig,
    pub components: ComponentList,
    pub mods: Vec<InstalledMod>,
    pub assets: InstanceAssets,
    pub mod_filter: String,
    pub edit_name: String,
    pub edit_group: String,
    pub edit_notes: String,
    pub edit_min_mem: String,
    pub edit_max_mem: String,
    pub edit_use_custom_mem: bool,
    pub edit_java_path: String,
    pub edit_auto_java: bool,
    pub edit_jvm_args: String,
    pub edit_width: String,
    pub edit_height: String,
    pub edit_fullscreen: bool,
    pub edit_pre_launch: String,
    pub edit_wrapper: String,
    pub edit_post_exit: String,
    pub edit_skin_override: Option<String>,
    pub edit_cape_override: Option<String>,
    pub edit_mc_version: String,
    pub edit_loader: LoaderKind,
    pub edit_loader_version: String,
}

impl InstanceDetailState {
    pub fn from_loaded(
        config: InstanceConfig,
        components: ComponentList,
        mods: Vec<InstalledMod>,
        assets: InstanceAssets,
    ) -> Self {
        let mc_ver = components
            .minecraft_version()
            .unwrap_or("1.21.4")
            .to_owned();
        let (loader, loader_ver) = components
            .loader()
            .map(|(k, v)| (k, v.to_owned()))
            .unwrap_or((LoaderKind::Vanilla, String::new()));

        let (use_mem, min_m, max_m) = match config.memory {
            Some(m) => (true, m.min_mib.to_string(), m.max_mib.to_string()),
            None => (false, "512".into(), "4096".into()),
        };

        Self {
            edit_name: config.name.clone(),
            edit_group: config.group.clone().unwrap_or_default(),
            edit_notes: config.notes.clone(),
            edit_min_mem: min_m,
            edit_max_mem: max_m,
            edit_use_custom_mem: use_mem,
            edit_java_path: config
                .java
                .path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            edit_auto_java: config.java.auto_provision,
            edit_jvm_args: config.java.extra_jvm_args.join(" "),
            edit_width: config.window.width.to_string(),
            edit_height: config.window.height.to_string(),
            edit_fullscreen: config.window.fullscreen,
            edit_pre_launch: config.hooks.pre_launch.clone().unwrap_or_default(),
            edit_wrapper: config.hooks.wrapper.clone().unwrap_or_default(),
            edit_post_exit: config.hooks.post_exit.clone().unwrap_or_default(),
            edit_skin_override: config.skin_override_id.clone(),
            edit_cape_override: config.cape_override_id.clone(),
            edit_mc_version: mc_ver,
            edit_loader: loader,
            edit_loader_version: loader_ver,
            config,
            components,
            mods,
            assets,
            mod_filter: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CatalogState {
    pub query: String,
    pub packwiz_url: String,
    pub platform: ContentPlatform,
    pub content_type: ContentType,
    pub target_instance: Option<InstanceId>,
    pub hits: Vec<ContentSearchHit>,
    pub total: u32,
    pub loading: bool,
    /// Проєкти, що прямо зараз завантажуються для конкретного інстансу (`None` = модпак, #13, #23).
    pub installing_ids: HashSet<(Option<InstanceId>, String)>,
    /// Проєкти, успішно встановлені у цій сесії для конкретного інстансу (#13, #23).
    pub installed_session_ids: HashSet<(Option<InstanceId>, String)>,
    /// Помилка встановлення по `(Option<InstanceId>, project_id)` для показу прямо на картці (#13, #23).
    pub failed_ids: HashMap<(Option<InstanceId>, String), String>,
    /// «Корзина збірки» (#22): елементи, підготовлений план і індикатор побудови.
    pub cart: Vec<BatchInstallRequestItem>,
    pub cart_plan_modal: Option<BatchInstallPlan>,
    pub cart_planning: bool,
    /// «Радар Синергії» (#21): відкритий список рекомендацій `(title, suggestions)`.
    pub synergy_modal: Option<(String, Vec<SynergySuggestion>)>,
    pub synergy_loading: bool,
}

impl Default for CatalogState {
    fn default() -> Self {
        Self {
            query: String::new(),
            packwiz_url: String::new(),
            platform: ContentPlatform::Modrinth,
            content_type: ContentType::Mod,
            target_instance: None,
            hits: Vec::new(),
            total: 0,
            loading: false,
            installing_ids: HashSet::new(),
            installed_session_ids: HashSet::new(),
            failed_ids: HashMap::new(),
            cart: Vec::new(),
            cart_plan_modal: None,
            cart_planning: false,
            synergy_modal: None,
            synergy_loading: false,
        }
    }
}

/// Стан експорту / імпорту «Цифрового паспорта» `.exmpass` у Налаштуваннях (#11).
#[derive(Debug, Clone)]
pub struct PassportUiState {
    pub export_identity: bool,
    pub export_friends: bool,
    pub export_config: bool,
    pub export_wardrobe: bool,
    pub export_instances: bool,
    pub export_password: String,
    pub inspected: Option<(PathBuf, ExmPassManifest)>,
    pub import_password: String,
    pub overwrite_identity: bool,
    pub overwrite_config: bool,
    pub busy: bool,
    pub status: Option<String>,
    pub error: Option<String>,
}

impl Default for PassportUiState {
    fn default() -> Self {
        Self {
            export_identity: true,
            export_friends: true,
            export_config: true,
            export_wardrobe: true,
            export_instances: true,
            export_password: String::new(),
            inspected: None,
            import_password: String::new(),
            overwrite_identity: false,
            overwrite_config: true,
            busy: false,
            status: None,
            error: None,
        }
    }
}

/// Кешований стан знімків світу для конкретної папки світу (#10).
#[derive(Debug, Clone, Default)]
pub struct WorldBackupUiState {
    pub expanded_world: Option<String>,
    pub snapshots: Vec<WorldSnapshot>,
}

/// Стан модального вікна швидкого зворотного зв'язку (#8 / #13).
#[derive(Debug, Clone, Default)]
pub struct FeedbackModalState {
    pub topic: String,
    pub message: String,
    pub sending: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DuplicateModalState {
    pub source_id: InstanceId,
    pub source_name: String,
    pub new_name: String,
    pub copy_saves: bool,
}

#[derive(Debug, Clone)]
pub struct InterceptedModalState {
    pub artifact: InterceptedArtifact,
    pub suggestions: Vec<InstanceSuggestion>,
    pub selected_instance: Option<InstanceId>,
    pub delete_source: bool,
    pub remember_dismiss: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccountLoginTab {
    #[default]
    ElyBy,
    Offline,
    CustomAuthlib,
}

#[derive(Debug, Clone, Default)]
pub struct AccountForms {
    pub login_tab: AccountLoginTab,
    pub offline_username: String,
    pub authlib_url: String,
    pub authlib_username: String,
    pub authlib_password: String,
    pub auth_submitting: bool,
    pub auth_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WardrobeTab {
    #[default]
    MySkins,
    OnlineSearch,
    Capes,
}

#[derive(Debug, Clone)]
pub struct WardrobeUiState {
    pub tab: WardrobeTab,
    pub search_query: String,
    pub hd_only: bool,
    pub searching: bool,
    pub online_hits: Vec<OnlineSkinHit>,
    pub show_overlay: bool,
    pub show_cape: bool,
    pub animate: bool,
}

impl Default for WardrobeUiState {
    fn default() -> Self {
        Self {
            tab: WardrobeTab::MySkins,
            search_query: String::new(),
            hd_only: false,
            searching: false,
            online_hits: Vec::new(),
            show_overlay: true,
            show_cape: true,
            animate: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SocialUiState {
    pub my_friend_code: Option<FriendCode>,
    pub add_friend_input: String,
    pub join_invite_input: String,
    pub host_lan_port: String,
    pub detected_lan_port: Option<u16>,
    pub host_access: AccessMode,
    pub active_session_id: Option<WorldSessionId>,
    pub active_invite_code: Option<String>,
    pub sync_plan_modal: Option<SyncPlan>,
    /// Якщо Pre-Join Sync Gate зупинив вхід заради синхронізації модів — після `SyncCompleted` автоматично заходимо у світ (#17).
    pub pending_join_after_sync: Option<(NodeId, WorldSessionId, InstanceId)>,
}

impl Default for SocialUiState {
    fn default() -> Self {
        Self {
            my_friend_code: None,
            add_friend_input: String::new(),
            join_invite_input: String::new(),
            host_lan_port: "25565".into(),
            detected_lan_port: None,
            host_access: AccessMode::FriendsOnly,
            active_session_id: None,
            active_invite_code: None,
            sync_plan_modal: None,
            pending_join_after_sync: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ServerUiState {
    pub new_server_name: String,
    pub source_instance: Option<InstanceId>,
    pub selected_server: Option<ServerId>,
    pub command_input: String,
}

#[derive(Debug, Clone)]
pub struct SettingsDraft {
    pub min_mem_mib: u32,
    pub max_mem_mib: u32,
    pub interceptor_enabled: bool,
    pub prefer_discrete_gpu: bool,
    pub hide_on_launch: bool,
    pub enable_hd_skins: bool,
    pub jvm_profile: JvmProfile,
    pub disable_telemetry: bool,
    pub enable_wayland: bool,
    pub enable_gamemode: bool,
    pub enable_mangohud: bool,
    pub enable_discord_rpc: bool,
    pub preset_ukrainian_lang: bool,
    pub preset_disable_auto_jump: bool,
    pub preset_mute_music: bool,
    pub auto_ram_enabled: bool,
    pub low_spec_mode: bool,
    pub auto_check_updates: bool,
    pub max_downloads: String,
    pub watched_dirs: Vec<PathBuf>,
    pub show_all_java_releases: bool,
    pub animated_wallpaper: bool,
    pub language: Option<String>,
}

impl SettingsDraft {
    pub fn from_config(cfg: &GlobalConfig) -> Self {
        Self {
            min_mem_mib: cfg.default_memory.min_mib.clamp(256, 16_384),
            max_mem_mib: cfg.default_memory.max_mib.clamp(512, 65_536),
            interceptor_enabled: cfg.interceptor_enabled,
            prefer_discrete_gpu: cfg.prefer_discrete_gpu,
            hide_on_launch: cfg.hide_on_launch,
            enable_hd_skins: cfg.enable_hd_skins,
            jvm_profile: cfg.jvm_profile,
            disable_telemetry: cfg.disable_telemetry,
            enable_wayland: cfg.enable_wayland,
            enable_gamemode: cfg.enable_gamemode,
            enable_mangohud: cfg.enable_mangohud,
            enable_discord_rpc: cfg.enable_discord_rpc,
            preset_ukrainian_lang: cfg.preset_ukrainian_lang,
            preset_disable_auto_jump: cfg.preset_disable_auto_jump,
            preset_mute_music: cfg.preset_mute_music,
            auto_ram_enabled: cfg.auto_ram_enabled,
            low_spec_mode: cfg.low_spec_mode,
            auto_check_updates: cfg.auto_check_updates,
            max_downloads: cfg.max_concurrent_downloads.to_string(),
            watched_dirs: cfg.watched_dirs.clone(),
            show_all_java_releases: false,
            animated_wallpaper: cfg.animated_wallpaper,
            language: cfg.language.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    // Навігація, тема, шорткати, буфер обміну
    SelectSection(Section),
    SetTheme(ThemeKind),
    SetBackgroundStyle(BackgroundStyle),
    CycleTheme,
    RailHovered(bool),
    ToggleRailPinned,
    GlobalSearchChanged(String),
    GlobalSearchSubmit,
    FocusGlobalSearch,
    CopyToClipboard(String, &'static str),
    TickWallpaper,
    TickToasts,
    DismissToast(u64),

    // Події ядра
    CoreStarted(CoreHandle),
    CoreBootFailed(String),
    CoreEventReceived(CoreEvent),

    // Інстанси
    RefreshInstances,
    RefreshVersions,
    SelectInstance(InstanceId),
    SelectInstanceTab(InstanceTab),
    LaunchInstance(InstanceId),
    LaunchSingleplayerWorld(InstanceId, String),
    KillInstance(InstanceId),
    PrepareInstance(InstanceId),
    OpenInstanceFolder(InstanceId),
    OpenPath(PathBuf),
    RequestDeleteInstance(InstanceId),
    CancelDeleteInstance,
    ConfirmDeleteInstance(InstanceId),
    CancelTask(TaskId),

    // Імпорт / експорт
    PickPrismImportDir,
    PrismImportDirPicked(Option<PathBuf>),
    PickModpackImportFile,
    ModpackImportFilePicked(Option<PathBuf>),
    PickArtifactFile,
    ArtifactFilePicked(Option<PathBuf>),
    PickExportModpackDest(InstanceId),
    ExportModpackDestPicked(InstanceId, Option<PathBuf>),

    // Модалка створення інстансу
    OpenCreateModal,
    CloseActiveModal,
    FormNameChanged(String),
    FormMcVersionChanged(String),
    FormVersionFilterChanged(String),
    FormToggleSnapshots,
    FormLoaderSelected(LoaderKind),
    FormLoaderVersionChanged(String),
    FormGroupChanged(String),
    SubmitCreateInstance,

    // Вкладки інстансу: Моди, Версія, Налаштування
    DetailModFilterChanged(String),
    ToggleMod(InstanceId, String, bool),
    RemoveMod(InstanceId, String),
    BrowseModsForInstance(InstanceId),
    GenerateSyncManifest(InstanceId),

    DetailMcVersionChanged(String),
    DetailLoaderSelected(LoaderKind),
    DetailLoaderVersionChanged(String),
    SaveInstanceComponents,

    DetailNameChanged(String),
    DetailGroupChanged(String),
    DetailNotesChanged(String),
    DetailToggleCustomMem(bool),
    DetailMinMemChanged(String),
    DetailMaxMemChanged(String),
    DetailMemPreset(u32, u32),
    DetailJavaPathChanged(String),
    DetailPickJavaBinary,
    DetailJavaBinaryPicked(Option<PathBuf>),
    DetailToggleAutoJava(bool),
    DetailJvmArgsChanged(String),
    DetailWidthChanged(String),
    DetailHeightChanged(String),
    DetailToggleFullscreen(bool),
    DetailPreLaunchChanged(String),
    DetailWrapperChanged(String),
    DetailPostExitChanged(String),
    SaveInstanceConfig,

    // Консоль + mclo.gs
    LogFilterChanged(String),
    LogLevelFilter(Option<LogLevel>),
    ClearLogs(InstanceId),
    UploadLogsToMclogs(InstanceId),
    OpenExternalUrl(String),

    // Каталог модів та Мод-база
    CatalogQueryChanged(String),
    CatalogPlatformSelected(ContentPlatform),
    CatalogTypeSelected(ContentType),
    CatalogTargetInstanceSelected(InstanceId),
    SubmitCatalogSearch,
    InstallCatalogHit(ContentPlatform, String),
    RefreshModLibrary,
    InstallStoredMod(String, InstanceId),

    // Download Interceptor
    InterceptorSelectInstance(InstanceId),
    InterceptorToggleDeleteSource,
    InterceptorToggleRememberDismiss,
    InterceptorApply(ArtifactId, ArtifactDestination),
    InterceptorDismiss(ArtifactId),

    // Друзі, LAN-тунель, Mod Sync (Фази 3–4)
    JoinInviteInputChanged(String),
    SubmitJoinByInvite,
    AddFriendInputChanged(String),
    SubmitAddFriend,
    AcceptFriendRequest(NodeId),
    RejectFriendRequest(NodeId),
    RemoveFriend(NodeId),
    HostLanPortChanged(String),
    HostAccessSelected(AccessMode),
    StartHostWorld(InstanceId),
    StopHostWorld(WorldSessionId),
    SyncWithFriend(NodeId),
    JoinFriendWorld(NodeId, WorldSessionId),
    ExecuteModSync(SyncPlanId),
    RollbackModSync(InstanceId),
    CloseSyncModal,

    // Виділені сервери (Фаза 5)
    ServerNameChanged(String),
    ServerSourceInstanceSelected(InstanceId),
    CreateServerFromInstance,
    SelectServer(ServerId),
    StartServer(ServerId),
    StopServer(ServerId),
    ServerCommandInputChanged(String),
    SendServerCommand(ServerId),

    // Акаунти
    OfflineUsernameChanged(String),
    SubmitAddOfflineAccount,
    AuthlibUrlChanged(String),
    AuthlibUsernameChanged(String),
    AuthlibPasswordChanged(String),
    SubmitAddAuthlibAccount,
    SetDefaultAccount(AccountId),
    RemoveAccount(AccountId),

    // Налаштування та Динамічний Java Manager
    DetectJava,
    ProvisionJava(u32),
    RemoveJava(PathBuf),
    PickCustomJava,
    CustomJavaPicked(Option<PathBuf>),
    ToggleShowAllJavaReleases,
    SettingsMinMemSlider(u32),
    SettingsMaxMemSlider(u32),
    SettingsToggleInterceptor(bool),
    SettingsToggleDiscreteGpu(bool),
    SettingsToggleHideOnLaunch(bool),
    SettingsToggleHdSkins(bool),
    SettingsJvmProfileSelected(JvmProfile),
    SettingsToggleDisableTelemetry(bool),
    SettingsToggleWayland(bool),
    SettingsToggleGameMode(bool),
    SettingsToggleMangoHud(bool),
    SettingsToggleDiscordRpc(bool),
    SettingsTogglePresetUkLang(bool),
    SettingsTogglePresetNoAutoJump(bool),
    SettingsTogglePresetMuteMusic(bool),
    SettingsToggleAutoRam(bool),
    SettingsToggleLowSpecMode(bool),
    SettingsToggleAutoCheckUpdates(bool),
    CheckForUpdates,
    InstallAppUpdate,
    InstallMangoHud,
    InstallGameMode,
    WindowFocused(bool),
    SettingsToggleAnimatedWallpaper(bool),
    SettingsLanguageSelected(Option<String>),
    SettingsMaxDownloadsChanged(String),
    SettingsPickWatchedDir,
    SettingsWatchedDirPicked(Option<PathBuf>),
    SettingsRemoveWatchedDir(usize),

    // Вікно та Drag-and-Drop
    DragWindow,
    MinimizeWindow,
    ToggleMaximizeWindow,
    CloseWindow,
    WindowFileHovered,
    WindowFilesHoveredLeft,
    WindowFileDropped(PathBuf),

    // Хвиля 2: оновлення модів, відкат, Crash Analyzer, клонування, config/, Packwiz, QuickPlay
    CheckModUpdates(InstanceId),
    UpdateSingleMod(InstanceId, ModUpdateInfo),
    UpdateAllMods(InstanceId),
    RollbackModsSnapshot(InstanceId),
    DismissCrashDiagnosis(InstanceId),
    OpenInstanceConfigDir(InstanceId),
    OpenDuplicateModal(InstanceId),
    DupNameChanged(String),
    DupCopySavesToggled(bool),
    SubmitDuplicateInstance,
    CloseDuplicateModal,
    PackwizUrlChanged(String),
    SubmitImportPackwizUrl,
    LaunchQuickPlayServer(InstanceId, String),

    // Хвиля 3 (#14–#17): вкладки імпорту у створенні, видалення з мод-бази, перехід до лоадера
    FormTabSelected(CreateModalTab),
    RemoveStoredMod(String),
    PruneUnusedStoredMods,
    OpenInstanceVersionTab(InstanceId),

    // Гардероб скінів і плащів (усередині «Акаунти»)
    WardrobeTabSelected(WardrobeTab),
    WardrobeToggleOverlay,
    WardrobeToggleCape,
    WardrobeToggleAnimate,
    PickSkinFile,
    SkinFilePicked(Option<PathBuf>),
    PickCapeFile,
    CapeFilePicked(Option<PathBuf>),
    ApplySkinToActiveAccount(Option<String>, Option<SkinModel>),
    ToggleActiveSkinModel,
    ApplyCapeToActiveAccount(Option<String>),
    RemoveSkin(String),
    RemoveCape(String),
    SkinSearchQueryChanged(String),
    SkinSearchToggleHdOnly,
    SubmitSkinSearch,
    PreviewOnlineSkin(OnlineSkinHit),
    ClearOnlineSkinPreview,
    DownloadAndApplyOnlineSkin(OnlineSkinHit),

    // Клієнтський UX-реліз (#3, #4, #6, #9, #13)
    OpenModpackCatalogFromCreateModal,
    InstallOnlineModpack(ContentPlatform, String, String),
    AccountLoginTabSelected(AccountLoginTab),
    TriggerCharacterMood(CharacterMood),

    // Контракти #20, #13, #8/#13
    DetailSkinOverrideChanged(Option<String>),
    DetailCapeOverrideChanged(Option<String>),
    CloseWhatsNewModal,
    OpenFeedbackModal,
    CloseFeedbackModal,
    FeedbackTopicChanged(String),
    FeedbackMessageChanged(String),
    SubmitFeedback,

    // Контракти #24 (клавіші), #10 (бекапи світів), #11 (.exmpass)
    ScanInstanceKeybinds(InstanceId),
    DismissKeybindReport(InstanceId),
    ToggleWorldSnapshots(InstanceId, String),
    CreateWorldSnapshot(InstanceId, String),
    RestoreWorldSnapshot(InstanceId, String, String),
    PassportToggleExportIdentity(bool),
    PassportToggleExportFriends(bool),
    PassportToggleExportConfig(bool),
    PassportToggleExportWardrobe(bool),
    PassportToggleExportInstances(bool),
    PassportExportPasswordChanged(String),
    PassportPickExportDest,
    PassportExportDestPicked(Option<PathBuf>),
    PassportPickImportFile,
    PassportImportFilePicked(Option<PathBuf>),
    PassportImportPasswordChanged(String),
    PassportToggleOverwriteIdentity(bool),
    PassportToggleOverwriteConfig(bool),
    PassportConfirmImport,
    PassportClearInspected,

    // Контракти #22 (кошик), #1/#17 (профілі FPS), #21 (синергія)
    CartToggleItem(ContentPlatform, String),
    CartClear,
    CartRequestPlan,
    CartCloseModal,
    CartExecutePlan,
    OptPreviewRequested(InstanceId, OptProfile),
    OptToggleApplyPatches(bool),
    OptCloseModal,
    OptApplyPlan(InstanceId, Box<OptimizationPlan>),
    OptRestoreBackup(InstanceId),
    SynergyRequested(ContentPlatform, String, Option<String>, String),
    SynergyCloseModal,
}
