//! Кореневий стан і оболонка `launcher-ui` у стилі **Horizon Launcher × «Вечір»**:
//! - Повноекранне зоряне сутінкове небо (`sky_backdrop`);
//! - Вузький верхній безрамковий titlebar (34 px);
//! - Лівий док інстансів (`62 px`, плитки з градієнтами та активною міткою + `+` + швидкі іконки);
//! - Верхня навігаційна капсула (`Головна · Моди · Сервери · Друзі · Мод-база`) + Пошук + Акаунт;
//! - Повна підтримка Фаз 1–5 (інстанси, лоадери, моди, світи, ресурспаки, шейдери, скріншоти, Mod Sync, Друзі/LAN, Сервери).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures::SinkExt;
use iced::widget::{Id as WidgetId, canvas, image};
use iced::{Subscription, Task, Theme, stream, window};

use exm_core::config::GlobalConfig;
use exm_core::crash::CrashDiagnosis;
use exm_core::keybinds::KeybindReport;
use exm_core::model::{
    AccountProfile, ArtifactId, ArtifactVerificationInfo, AvailableJavaReleases, ContentPlatform,
    ContentQuery, FriendNode, InstanceId, InstanceState, InstanceSummary, JavaInstallation,
    LoaderKind, LogLevel, MemorySettings, ModUpdateInfo, OnlineSkinHit, OptProfile,
    OptimizationPlan, ServerConfig, ServerId, ServerState, ServerStats, StoredMod, VersionEntry,
    WardrobeState,
};
use exm_core::CoreCommand;
use exm_runtime::CoreHandle;

use crate::design::skin3d::LoadedTexture;
use crate::design::theme::{self, BackgroundStyle, ThemeKind, ThemePalette};
use crate::state::{
    AccountForms, ActiveTask, CatalogState, CreateInstanceForm, DuplicateModalState,
    FeedbackModalState, InstanceDetailState, InstanceTab, InterceptedModalState, LogEntry, Message,
    PassportUiState, Section, ServerUiState, SettingsDraft, SocialUiState, Toast, ToastKind,
    UiAnimState, WardrobeUiState, WorldBackupUiState,
};


mod chrome;
mod events;
mod update;

pub(super) const MAX_LOG_LINES: usize = 2000;

/// Стан живої 3D-примірки онлайн-скіна до його збереження на акаунт.
pub struct SkinPreview {
    pub hit: OnlineSkinHit,
    pub tex: LoadedTexture,
}

pub struct App {
    pub section: Section,
    pub theme_kind: ThemeKind,
    pub background_style: BackgroundStyle,
    pub animated_wallpaper: bool,
    pub last_tick: Instant,
    pub anim_time: f32,
    pub anim: UiAnimState,
    pub rail_hovered: bool,
    pub rail_pinned: bool,
    pub core: Option<CoreHandle>,
    pub core_version: String,
    pub data_dir: Option<PathBuf>,
    pub data_dir_label: String,
    pub global_config: GlobalConfig,
    pub settings_draft: SettingsDraft,
    pub global_search: String,

    // Інстанси
    pub instances: Vec<InstanceSummary>,
    pub instances_loaded: bool,
    pub selected_instance: Option<InstanceId>,
    pub opened_detail: Option<InstanceDetailState>,
    pub instance_tab: InstanceTab,

    // Версії, лоадери, Java
    pub versions: Vec<VersionEntry>,
    pub versions_loading: bool,
    pub latest_release: Option<String>,
    pub loader_versions: Vec<String>,
    pub java_installs: Vec<JavaInstallation>,
    pub java_releases: AvailableJavaReleases,
    pub java_provisioning: HashSet<u32>,
    pub system_tools: exm_core::model::SystemToolsStatus,
    pub installing_mangohud: bool,
    pub installing_gamemode: bool,
    pub installing_opt_pack: bool,
    pub window_focused: bool,
    pub available_update: Option<exm_core::model::AppUpdateInfo>,
    pub checking_app_update: bool,
    pub installing_app_update: bool,
    pub system_ram_mib: u32,
    pub curseforge_configured: bool,
    pub backdrop_cache: canvas::Cache,
    pub search_input_id: WidgetId,

    // Акаунти та Гардероб скінів
    pub accounts: Vec<AccountProfile>,
    pub account_forms: AccountForms,
    pub wardrobe: WardrobeState,
    pub wardrobe_ui: WardrobeUiState,
    pub cached_skin_tex: (Option<PathBuf>, LoadedTexture),
    pub cached_cape_tex: Option<(PathBuf, LoadedTexture)>,
    pub preview_skin: Option<SkinPreview>,
    pub cached_avatar_handles: HashMap<PathBuf, image::Handle>,

    // Каталог і локальна мод-база
    pub catalog: CatalogState,
    pub cached_catalog_icons: HashMap<String, image::Handle>,
    pub mod_library: Vec<StoredMod>,

    // Друзі, LAN-тунель, Mod Sync (Фази 3–4)
    pub friends: Vec<FriendNode>,
    pub social: SocialUiState,

    // Виділені сервери (Фаза 5)
    pub servers: Vec<ServerConfig>,
    pub server_states: HashMap<ServerId, ServerState>,
    pub server_stats: HashMap<ServerId, ServerStats>,
    pub server_logs: HashMap<ServerId, Vec<LogEntry>>,
    pub servers_ui: ServerUiState,

    // Консоль інстансів
    pub instance_logs: HashMap<InstanceId, Vec<LogEntry>>,
    pub log_filter: String,
    pub log_level_filter: Option<LogLevel>,
    pub last_mclogs_url: Option<String>,

    // Задачі, модалки, тости
    pub active_tasks: Vec<ActiveTask>,
    pub create_modal: Option<CreateInstanceForm>,
    pub intercepted_modal: Option<InterceptedModalState>,
    pub duplicate_modal: Option<DuplicateModalState>,
    pub confirm_delete: Option<(InstanceId, String)>,
    pub whats_new_modal: Option<String>,
    pub feedback_modal: Option<FeedbackModalState>,
    pub feedback_active: bool,
    pub feedback_detail: Option<String>,
    pub keybind_reports: HashMap<InstanceId, KeybindReport>,
    pub world_backups: HashMap<InstanceId, WorldBackupUiState>,
    pub artifact_verifications: HashMap<ArtifactId, ArtifactVerificationInfo>,
    pub passport_ui: PassportUiState,
    pub opt_profile: OptProfile,
    pub opt_apply_patches: bool,
    pub opt_plan_modal: Option<(InstanceId, OptimizationPlan)>,
    pub toasts: Vec<Toast>,
    next_toast_id: u64,

    // Хвиля 2: оновлення модів, відкат, Crash Analyzer, Drag-and-Drop, FS-watcher
    pub mod_updates: HashMap<InstanceId, Vec<ModUpdateInfo>>,
    pub has_mods_rollback: HashMap<InstanceId, bool>,
    pub checking_updates: bool,
    pub crash_diagnoses: HashMap<InstanceId, CrashDiagnosis>,
    pub file_drag_hovering: bool,
    watched_instance: Option<InstanceId>,
}

impl App {
    pub fn boot() -> (Self, Task<Message>) {
        let rx_task = Task::run(
            stream::channel(
                128,
                |mut output: futures::channel::mpsc::Sender<Message>| async move {
                    match exm_runtime::start_default(None) {
                        Ok((handle, mut event_rx)) => {
                            let _ = output.send(Message::CoreStarted(handle)).await;
                            while let Some(ev) = event_rx.recv().await {
                                if output.send(Message::CoreEventReceived(ev)).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(err) => {
                            let _ = output
                                .send(Message::CoreBootFailed(format!(
                                    "Помилка запуску ядра: {err}"
                                )))
                                .await;
                        }
                    }
                },
            ),
            |msg| msg,
        );

        let default_cfg = GlobalConfig::default();
        let app = Self {
            section: Section::Home,
            theme_kind: ThemeKind::GraphiteAurora,
            background_style: BackgroundStyle::Artwork,
            animated_wallpaper: true,
            last_tick: Instant::now(),
            anim_time: 0.0,
            anim: UiAnimState::default(),
            rail_hovered: false,
            rail_pinned: false,
            core: None,
            core_version: env!("CARGO_PKG_VERSION").to_owned(),
            data_dir: None,
            data_dir_label: "…".to_owned(),
            settings_draft: SettingsDraft::from_config(&default_cfg),
            global_config: default_cfg,
            global_search: String::new(),
            instances: Vec::new(),
            instances_loaded: false,
            selected_instance: None,
            opened_detail: None,
            instance_tab: InstanceTab::Mods,
            versions: Vec::new(),
            versions_loading: false,
            latest_release: None,
            loader_versions: Vec::new(),
            java_installs: Vec::new(),
            java_releases: AvailableJavaReleases::default(),
            java_provisioning: HashSet::new(),
            system_tools: exm_core::model::SystemToolsStatus::default(),
            installing_mangohud: false,
            installing_gamemode: false,
            installing_opt_pack: false,
            window_focused: true,
            available_update: None,
            checking_app_update: false,
            installing_app_update: false,
            system_ram_mib: exm_runtime::tools::detect_system_ram_mib(),
            curseforge_configured: false,
            backdrop_cache: canvas::Cache::new(),
            search_input_id: WidgetId::unique(),
            accounts: Vec::new(),
            account_forms: AccountForms::default(),
            wardrobe: WardrobeState::default(),
            wardrobe_ui: WardrobeUiState::default(),
            cached_skin_tex: (None, LoadedTexture::default_steve()),
            cached_cape_tex: None,
            preview_skin: None,
            cached_avatar_handles: HashMap::new(),
            catalog: CatalogState::default(),
            cached_catalog_icons: HashMap::new(),
            mod_library: Vec::new(),
            friends: Vec::new(),
            social: SocialUiState::default(),
            servers: Vec::new(),
            server_states: HashMap::new(),
            server_stats: HashMap::new(),
            server_logs: HashMap::new(),
            servers_ui: ServerUiState::default(),
            instance_logs: HashMap::new(),
            log_filter: String::new(),
            log_level_filter: None,
            last_mclogs_url: None,
            active_tasks: Vec::new(),
            create_modal: None,
            intercepted_modal: None,
            duplicate_modal: None,
            confirm_delete: None,
            whats_new_modal: None,
            feedback_modal: None,
            feedback_active: false,
            feedback_detail: None,
            keybind_reports: HashMap::new(),
            world_backups: HashMap::new(),
            artifact_verifications: HashMap::new(),
            passport_ui: PassportUiState::default(),
            opt_profile: OptProfile::Balanced,
            opt_apply_patches: true,
            opt_plan_modal: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            mod_updates: HashMap::new(),
            has_mods_rollback: HashMap::new(),
            checking_updates: false,
            crash_diagnoses: HashMap::new(),
            file_drag_hovering: false,
            watched_instance: None,
        };

        (app, rx_task)
    }

    pub fn title(&self) -> String {
        "EXMLauncher".to_owned()
    }

    pub fn lang(&self) -> crate::i18n::Lang {
        crate::i18n::Lang::resolve(self.settings_draft.language.as_deref())
    }

    pub fn tr(&self) -> &'static crate::i18n::Text {
        self.lang().texts()
    }

    /// Звільняє кешовані текстури/кадри у простої під час запущеної гри (#15).
    /// Усі хендли та кеші відновлюються ліниво при поверненні в лаунчер.
    pub(super) fn trim_idle_caches(&mut self) {
        self.backdrop_cache.clear();
        self.cached_catalog_icons.clear();
        self.cached_avatar_handles.clear();
        self.cached_cape_tex = None;
        self.preview_skin = None;
    }

    pub fn theme(&self) -> Theme {
        ThemePalette::for_kind(self.theme_kind).iced_theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = Vec::new();
        let any_game_running = self
            .instances
            .iter()
            .any(|i| matches!(i.state, InstanceState::Running { .. }));
        // Автоматична економія ресурсів: зупиняємо 30 FPS перемальовку, коли запущено гру
        // або увімкнено «Режим слабкого ПК» (не залежимо від frameless focus на Windows, #29).
        let allow_anim = !self.global_config.low_spec_mode && !any_game_running;
        let has_fresh_toast = self
            .toasts
            .iter()
            .any(|t| t.created_at.elapsed() < Duration::from_millis(360));
        let has_live_motion = self.animated_wallpaper
            || self.anim.any_spring_moving()
            || self.anim.launch_ritual_active
            || !self.active_tasks.is_empty()
            || !self.catalog.installing_ids.is_empty()
            || has_fresh_toast
            || (self.section == Section::Accounts && self.wardrobe_ui.animate);
        if allow_anim && has_live_motion {
            // Синхронізація з vsync композитора замість таймера 33 ms — прибирає beat-frequency ривки (#3).
            subs.push(iced::window::frames().map(|_| Message::TickWallpaper));
        }
        if !self.toasts.is_empty() {
            subs.push(iced::time::every(Duration::from_millis(500)).map(|_| Message::TickToasts));
        }

        subs.push(iced::keyboard::listen().filter_map(|ev| match ev {
            iced::keyboard::Event::KeyPressed { key, modifiers, .. } => {
                if matches!(
                    key,
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape)
                ) {
                    return Some(Message::CloseActiveModal);
                }
                if matches!(
                    key,
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::F5)
                ) {
                    return Some(Message::RefreshInstances);
                }
                if modifiers.command()
                    && let iced::keyboard::Key::Character(ref ch) = key
                {
                    match ch.to_ascii_lowercase().as_str() {
                        "k" => return Some(Message::FocusGlobalSearch),
                        "n" => return Some(Message::OpenCreateModal),
                        _ => {}
                    }
                }
                None
            }
            _ => None,
        }));

        // Глобальний Drag-and-Drop файлів (`.jar` / `.mrpack` / `.zip`) прямо у вікно (Ідея #12)
        subs.push(iced::event::listen_with(|ev, _status, _id| match ev {
            iced::Event::Window(window::Event::FileHovered(_)) => Some(Message::WindowFileHovered),
            iced::Event::Window(window::Event::FilesHoveredLeft) => {
                Some(Message::WindowFilesHoveredLeft)
            }
            iced::Event::Window(window::Event::FileDropped(path)) => {
                Some(Message::WindowFileDropped(path))
            }
            iced::Event::Window(window::Event::Focused) => Some(Message::WindowFocused(true)),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::WindowFocused(false)),
            _ => None,
        }));

        Subscription::batch(subs)
    }

    pub fn active_account(&self) -> Option<&AccountProfile> {
        self.accounts
            .iter()
            .find(|a| a.is_default)
            .or_else(|| self.accounts.first())
    }

    /// Контекстна сюжетна репліка залежно від часу доби, обраної теми та активного гравця (#9).
    pub fn story_greeting(&self) -> (&'static str, String) {
        use chrono::Timelike;
        let hour = chrono::Local::now().hour();
        let time_badge = match hour {
            5..=11 => "Ранок",
            12..=17 => "День",
            18..=22 => "Вечір",
            _ => "Ніч",
        };
        let player = self
            .active_account()
            .map(|a| a.username.as_str())
            .unwrap_or("мандрівнику");
        let line = self.theme_kind.greeting(hour, player);
        (time_badge, line)
    }

    pub fn cached_avatar(&self, path: &PathBuf) -> Option<image::Handle> {
        self.cached_avatar_handles.get(path).cloned()
    }

    fn cache_image_path(&mut self, path: &std::path::Path) {
        if !self.cached_avatar_handles.contains_key(path)
            && let Ok(bytes) = std::fs::read(path)
        {
            self.cached_avatar_handles
                .insert(path.to_path_buf(), image::Handle::from_bytes(bytes));
        }
    }

    fn sync_active_cosmetic_textures(&mut self) {
        // 1. Кешуємо PNG-аватари й повнозростові прев'ю всіх скінів та акаунтів (нуль блимання GPU!)
        let skin_paths: Vec<(PathBuf, Option<PathBuf>)> = self
            .wardrobe
            .skins
            .iter()
            .map(|s| (s.avatar_path.clone(), s.preview_path.clone()))
            .collect();
        for (ap, pp) in skin_paths {
            self.cache_image_path(&ap);
            if let Some(p) = pp {
                self.cache_image_path(&p);
            }
        }
        let cape_previews: Vec<PathBuf> = self
            .wardrobe
            .capes
            .iter()
            .filter_map(|c| c.preview_path.clone())
            .collect();
        for cp in cape_previews {
            self.cache_image_path(&cp);
        }
        let acc_avatars: Vec<PathBuf> = self
            .accounts
            .iter()
            .filter_map(|a| a.avatar_path.clone())
            .collect();
        for ap in acc_avatars {
            self.cache_image_path(&ap);
        }

        // 2. Оновлюємо 3D-текстуру активного скіна та плаща
        let active_skin_path = self.active_account().and_then(|acc| {
            acc.skin_id.as_deref().and_then(|sid| {
                self.wardrobe
                    .skins
                    .iter()
                    .find(|s| s.id == sid)
                    .map(|s| s.file_path.clone())
            })
        });
        if self.cached_skin_tex.0 != active_skin_path {
            let tex = active_skin_path
                .as_deref()
                .and_then(LoadedTexture::from_png_path)
                .unwrap_or_else(LoadedTexture::default_steve);
            self.cached_skin_tex = (active_skin_path, tex);
        }

        let active_cape_path = self.active_account().and_then(|acc| {
            acc.cape_id.as_deref().and_then(|cid| {
                self.wardrobe
                    .capes
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.file_path.clone())
            })
        });
        let curr_cape = self.cached_cape_tex.as_ref().map(|(p, _)| p.clone());
        if curr_cape != active_cape_path {
            self.cached_cape_tex = active_cape_path.and_then(|p| {
                let tex = LoadedTexture::from_png_path(&p)?;
                Some((p, tex))
            });
        }
    }

    fn push_toast(&mut self, kind: ToastKind, message: impl Into<String>) {
        let msg = message.into();
        if let Some(existing) = self
            .toasts
            .iter_mut()
            .find(|t| t.kind == kind && t.message == msg)
        {
            existing.created_at = Instant::now();
            return;
        }
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);
        self.toasts.push(Toast {
            id,
            kind,
            message: msg,
            created_at: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn send_core(&self, cmd: CoreCommand) {
        if let Some(core) = &self.core {
            let _ = core.send(cmd);
        }
    }

    fn request_loader_versions(&mut self, loader: LoaderKind, mc_version: &str) {
        self.loader_versions.clear();
        if loader != LoaderKind::Vanilla && !mc_version.trim().is_empty() {
            self.send_core(CoreCommand::FetchLoaderVersions {
                loader,
                minecraft_version: mc_version.trim().to_owned(),
            });
        }
    }

    /// Жорстко фільтрує пошук у каталозі під версію MC та лоадер цільової збірки (Ідея #15).
    fn trigger_catalog_search(&mut self) {
        let target = self
            .catalog
            .target_instance
            .and_then(|id| self.instances.iter().find(|i| i.id == id))
            .or_else(|| {
                self.selected_instance
                    .and_then(|id| self.instances.iter().find(|i| i.id == id))
            })
            .or_else(|| self.instances.first());

        let is_vanilla = target.is_some_and(|t| t.loader.is_none());
        if is_vanilla
            && self.catalog.content_type == exm_core::model::ContentType::Mod
            && matches!(
                self.catalog.platform,
                ContentPlatform::Modrinth | ContentPlatform::CurseForge
            )
        {
            self.catalog.hits.clear();
            self.catalog.total = 0;
            self.catalog.loading = false;
            return;
        }

        let is_modpack_mode = self.catalog.content_type == exm_core::model::ContentType::Modpack
            || self.catalog.platform == ContentPlatform::Ftb;
        let is_mod_mode = self.catalog.content_type == exm_core::model::ContentType::Mod;

        let query = ContentQuery {
            text: self.catalog.query.clone(),
            platform: self.catalog.platform,
            content_type: self.catalog.content_type,
            game_version: if is_modpack_mode {
                None
            } else {
                target.map(|t| t.minecraft_version.clone())
            },
            loader: if is_mod_mode {
                target.and_then(|t| t.loader.as_ref().map(|(k, _)| *k))
            } else {
                None
            },
            offset: 0,
            limit: 25,
        };
        self.catalog.loading = true;
        self.catalog.failed_ids.clear();
        self.send_core(CoreCommand::SearchContent { query });
    }

    fn persist_theme(&mut self, kind: ThemeKind) {
        self.theme_kind = kind;
        self.backdrop_cache.clear();
        self.global_config.theme = kind.config_key().to_owned();
        self.send_core(CoreCommand::UpdateGlobalConfig {
            config: Box::new(self.global_config.clone()),
        });
    }

    /// Автоматично переносить поточний `settings_draft` у `global_config` і зберігає в `config.toml` (#32).
    fn persist_settings_draft(&mut self) {
        let mut cfg = self.global_config.clone();
        cfg.theme = self.theme_kind.config_key().to_owned();
        cfg.background_style = self.background_style.config_key().to_owned();
        cfg.rail_pinned = self.rail_pinned;
        cfg.default_memory = MemorySettings {
            min_mib: self.settings_draft.min_mem_mib,
            max_mib: self.settings_draft.max_mem_mib,
        };
        cfg.interceptor_enabled = self.settings_draft.interceptor_enabled;
        cfg.prefer_discrete_gpu = self.settings_draft.prefer_discrete_gpu;
        cfg.hide_on_launch = self.settings_draft.hide_on_launch;
        cfg.enable_hd_skins = self.settings_draft.enable_hd_skins;
        cfg.jvm_profile = self.settings_draft.jvm_profile;
        cfg.disable_telemetry = self.settings_draft.disable_telemetry;
        cfg.enable_wayland = self.settings_draft.enable_wayland;
        cfg.enable_gamemode = self.settings_draft.enable_gamemode;
        cfg.enable_mangohud = self.settings_draft.enable_mangohud;
        cfg.enable_discord_rpc = self.settings_draft.enable_discord_rpc;
        cfg.preset_ukrainian_lang = self.settings_draft.preset_ukrainian_lang;
        cfg.preset_disable_auto_jump = self.settings_draft.preset_disable_auto_jump;
        cfg.preset_mute_music = self.settings_draft.preset_mute_music;
        cfg.auto_ram_enabled = self.settings_draft.auto_ram_enabled;
        cfg.low_spec_mode = self.settings_draft.low_spec_mode;
        cfg.auto_check_updates = self.settings_draft.auto_check_updates;
        cfg.animated_wallpaper = self.settings_draft.animated_wallpaper;
        cfg.language = self.settings_draft.language.clone();
        cfg.max_concurrent_downloads = self
            .settings_draft
            .max_downloads
            .trim()
            .parse::<usize>()
            .unwrap_or(24)
            .clamp(1, 32);
        cfg.watched_dirs = self.settings_draft.watched_dirs.clone();
        self.global_config = cfg.clone();
        self.send_core(CoreCommand::UpdateGlobalConfig {
            config: Box::new(cfg),
        });
    }

}

pub(super) fn hex_white() -> iced::Color {
    theme::hex(0xFFFFFF)
}

pub(super) fn non_empty_opt(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_owned())
    }
}
