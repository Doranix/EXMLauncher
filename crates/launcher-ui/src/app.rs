//! Кореневий стан і оболонка `launcher-ui` у стилі **Horizon Launcher × «Вечір»**:
//! - Повноекранне зоряне сутінкове небо (`sky_backdrop`);
//! - Вузький верхній безрамковий titlebar (34 px);
//! - Лівий док інстансів (`62 px`, плитки з градієнтами та активною міткою + `+` + швидкі іконки);
//! - Верхня навігаційна капсула (`Головна · Моди · Сервери · Друзі · Мод-база`) + Пошук + Акаунт;
//! - Повна підтримка Фаз 1–5 (інстанси, лоадери, моди, світи, ресурспаки, шейдери, скріншоти, Mod Sync, Друзі/LAN, Сервери).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::SinkExt;
use iced::widget::{
    Id as WidgetId, button, canvas, column, container, image, mouse_area, operation, row,
    scrollable, space, stack, text, text_input,
};
use iced::{
    Alignment, ContentFit, Element, Length, Padding, Subscription, Task, Theme, clipboard, stream,
    window,
};

use launcher_core::config::GlobalConfig;
use launcher_core::contract::{CreateInstanceRequest, QuickPlay};
use launcher_core::crash::CrashDiagnosis;
use launcher_core::java::{AvailableJavaReleases, JavaInstallation};
use launcher_core::meta::VersionEntry;
use launcher_core::model::{
    AccountKind, AccountProfile, ComponentList, ComponentSpec, ContentPlatform, ContentQuery,
    FriendNode, InstanceId, InstanceState, InstanceSummary, LoaderKind, LogLevel, MemorySettings,
    ModUpdateInfo, OnlineSkinHit, ServerConfig, ServerId, ServerState, ServerStats, SkinModel,
    StoredMod, TaskOutcome, WardrobeState,
};
use launcher_core::paths::AppPaths;
use launcher_core::{CoreBootstrap, CoreCommand, CoreEvent, CoreHandle, CoreServices};
use launcher_modplatform::ModPlatformService;
use launcher_net::{ModSyncService, NetHub, ServerManagerService, SocialNetService};

use crate::design::fonts;
use crate::design::icons::{Icon, icon};
use crate::design::skin3d::LoadedTexture;
use crate::design::theme::{
    self, BackgroundStyle, RAIL_WIDTH, TITLEBAR_HEIGHT, ThemeKind, ThemePalette,
};
use crate::design::widgets::{hairline, status_dot, theme_backdrop, with_tooltip};
use crate::state::{
    AccountForms, AccountLoginTab, ActiveTask, CatalogState, CharacterMood, CreateInstanceForm,
    DuplicateModalState, InstanceDetailState, InstanceTab, InterceptedModalState, LogEntry,
    Message, Section, ServerUiState, SettingsDraft, SocialUiState, Toast, ToastKind, UiAnimState,
    WardrobeUiState,
};
use crate::views::{self, instance_monogram, loader_emblem_colors};

const MAX_LOG_LINES: usize = 2000;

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
    pub anim_start: Instant,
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
    pub system_tools: launcher_core::tools::SystemToolsStatus,
    pub installing_mangohud: bool,
    pub installing_gamemode: bool,
    pub installing_opt_pack: bool,
    pub window_focused: bool,
    pub available_update: Option<launcher_core::updater::AppUpdateInfo>,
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
                    let paths = AppPaths::discover()
                        .unwrap_or_else(|_| AppPaths::from_root(PathBuf::from(".")));
                    let net_hub = NetHub::new(paths.clone());

                    let services = CoreServices {
                        mod_platform: Some(Arc::new(ModPlatformService::with_paths(paths.clone()))),
                        mod_sync: Some(Arc::new(ModSyncService::with_hub(net_hub.clone()))),
                        social_net: Some(Arc::new(SocialNetService::with_hub(net_hub))),
                        servers: Some(Arc::new(ServerManagerService::with_paths(paths))),
                    };

                    match CoreBootstrap::start(None, services) {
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
            anim_start: Instant::now(),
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
            system_tools: launcher_core::tools::SystemToolsStatus::default(),
            installing_mangohud: false,
            installing_gamemode: false,
            installing_opt_pack: false,
            window_focused: true,
            available_update: None,
            checking_app_update: false,
            installing_app_update: false,
            system_ram_mib: launcher_core::tools::detect_system_ram_mib(),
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
            subs.push(iced::time::every(Duration::from_millis(33)).map(|_| Message::TickWallpaper));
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
        let line = match (self.theme_kind, hour) {
            (ThemeKind::GraphiteAurora, 0..=4 | 21..=23) => {
                format!("Північне сяйво осяює шлях, {player} — портал відкрито.")
            }
            (ThemeKind::GraphiteAurora, _) => {
                format!("Чистий горизонт аврори, {player} — час у новий світ.")
            }
            (ThemeKind::MidnightAmber, 18..=23 | 0..=4) => {
                format!("Іскри кузні вже палають, {player} — збірка готова до пригод.")
            }
            (ThemeKind::MidnightAmber, _) => {
                format!("Тепле світло бурштину, {player} — твої світи чекають.")
            }
            (ThemeKind::Evening, _) => {
                format!("Сузір'я над горизонтом зійшли, {player} — обирай напрямок.")
            }
            (ThemeKind::NordicFrost, _) => {
                format!("Кришталева тиша півночі, {player} — усе готово до старту.")
            }
            (ThemeKind::EmeraldDeep, _) => {
                format!("Вогники глибинного лісу кличуть, {player} — уперед до відкриттів.")
            }
            (ThemeKind::SakuraDusk, _) => {
                format!("Вітер кружляє пелюстки сакури, {player} — спокійного занурення.")
            }
        };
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
            && self.catalog.content_type == launcher_core::model::ContentType::Mod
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

        let is_modpack_mode = self.catalog.content_type == launcher_core::model::ContentType::Modpack
            || self.catalog.platform == ContentPlatform::Ftb;
        let is_mod_mode = self.catalog.content_type == launcher_core::model::ContentType::Mod;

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

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            // ───────────── Навігація і тема ─────────────
            Message::SelectSection(sec) => {
                if self.section != sec {
                    self.anim
                        .section_spring
                        .kick(0.0, 1.0, self.global_config.low_spec_mode);
                }
                self.section = sec;
                match sec {
                    Section::ModLibrary => self.send_core(CoreCommand::RefreshModLibrary),
                    Section::Accounts => {
                        self.anim.mood = CharacterMood::Greeting;
                        self.anim.mood_timer = 3.2;
                        self.send_core(CoreCommand::RefreshAccounts);
                    }
                    Section::Settings => {
                        self.send_core(CoreCommand::DetectJava);
                        self.send_core(CoreCommand::FetchAvailableJavaReleases);
                        self.send_core(CoreCommand::DetectSystemTools);
                    }
                    Section::Friends => self.send_core(CoreCommand::RefreshSocial),
                    Section::Servers => self.send_core(CoreCommand::RefreshServers),
                    Section::Catalog => {
                        let target_valid = self
                            .catalog
                            .target_instance
                            .is_some_and(|tid| self.instances.iter().any(|i| i.id == tid));
                        if !target_valid {
                            self.catalog.target_instance = self
                                .selected_instance
                                .or_else(|| self.instances.first().map(|i| i.id));
                        }
                    }
                    _ => {}
                }
                Task::none()
            }
            Message::SetTheme(kind) => {
                self.persist_theme(kind);
                self.push_toast(ToastKind::Info, format!("Тема: {}", kind.label()));
                Task::none()
            }
            Message::SetBackgroundStyle(style) => {
                self.background_style = style;
                self.backdrop_cache.clear();
                self.global_config.background_style = style.config_key().to_owned();
                self.send_core(CoreCommand::UpdateGlobalConfig {
                    config: Box::new(self.global_config.clone()),
                });
                Task::none()
            }
            Message::CycleTheme => {
                let next = self.theme_kind.next();
                self.persist_theme(next);
                self.push_toast(ToastKind::Info, format!("Тема: {}", next.label()));
                Task::none()
            }
            Message::RailHovered(hovered) => {
                if !self.rail_pinned {
                    self.rail_hovered = hovered;
                }
                Task::none()
            }
            Message::ToggleRailPinned => {
                self.rail_pinned = !self.rail_pinned;
                self.rail_hovered = false;
                self.global_config.rail_pinned = self.rail_pinned;
                self.send_core(CoreCommand::UpdateGlobalConfig {
                    config: Box::new(self.global_config.clone()),
                });
                Task::none()
            }
            Message::GlobalSearchChanged(q) => {
                self.global_search = q;
                Task::none()
            }
            Message::GlobalSearchSubmit => {
                let q = self.global_search.trim().to_owned();
                if !q.is_empty() {
                    self.catalog.query = q;
                    self.section = Section::Catalog;
                    return self.update(Message::SubmitCatalogSearch);
                }
                Task::none()
            }
            Message::FocusGlobalSearch => operation::focus(self.search_input_id.clone()),
            Message::CopyToClipboard(val, label) => {
                self.push_toast(ToastKind::Success, format!("{label} скопійовано!"));
                clipboard::write(val)
            }
            Message::TickWallpaper => {
                let prev = self.anim_time;
                self.anim_time = self.anim_start.elapsed().as_secs_f32();
                let dt = (self.anim_time - prev).clamp(0.001, 0.05);
                let instant = self.global_config.low_spec_mode;

                // Фізичні пружини переходів розділів, модалок та «Ритуалу запуску» (#15)
                self.anim.section_spring.step(dt);
                self.anim.modal_spring.step(dt);
                let ritual_target = if self.anim.launch_ritual_active { 1.0 } else { 0.0 };
                self.anim.launch_ritual_spring.set_target(ritual_target, instant);
                self.anim.launch_ritual_spring.step(dt);

                // Плавне згладжування прогрес-барів активних задач (#4)
                for task in &mut self.active_tasks {
                    let target = match task.bytes_total {
                        Some(total) if total > 0 => {
                            (task.bytes_done as f32 / total as f32).clamp(0.0, 1.0) * 100.0
                        }
                        _ => 22.0 + 14.0 * (self.anim_time * 2.4).sin().abs(),
                    };
                    task.display_progress += (target - task.display_progress) * (dt * 7.5).min(1.0);
                }

                // Автоматичне повернення 3D-персонажа з привітання/святкування у спокійний стан
                if self.anim.mood_timer > 0.0 {
                    self.anim.mood_timer -= dt;
                    if self.anim.mood_timer <= 0.0
                        && matches!(
                            self.anim.mood,
                            CharacterMood::Greeting | CharacterMood::Celebration
                        )
                    {
                        self.anim.mood = CharacterMood::Idle;
                    }
                }
                Task::none()
            }
            Message::TickToasts => {
                let now = Instant::now();
                self.toasts.retain(|t| {
                    let ttl = match t.kind {
                        ToastKind::Error => Duration::from_secs(8),
                        ToastKind::Warn => Duration::from_secs(5),
                        ToastKind::Info | ToastKind::Success => Duration::from_millis(3500),
                    };
                    now.duration_since(t.created_at) < ttl
                });
                Task::none()
            }
            Message::DismissToast(id) => {
                self.toasts.retain(|t| t.id != id);
                Task::none()
            }

            // ───────────── Події ядра ─────────────
            Message::CoreStarted(handle) => {
                self.core = Some(handle);
                Task::none()
            }
            Message::CoreBootFailed(err) => {
                self.push_toast(ToastKind::Error, err);
                Task::none()
            }
            Message::CoreEventReceived(event) => self.handle_core_event(event),

            // ───────────── Інстанси ─────────────
            Message::RefreshInstances => {
                self.send_core(CoreCommand::RefreshInstances);
                Task::none()
            }
            Message::RefreshVersions => {
                self.versions_loading = true;
                self.send_core(CoreCommand::FetchVersions {
                    force_refresh: true,
                });
                Task::none()
            }
            Message::SelectInstance(id) => {
                self.section = Section::Home;
                self.selected_instance = Some(id);
                self.catalog.target_instance = Some(id);
                self.send_core(CoreCommand::GetInstanceDetail { id });
                Task::none()
            }
            Message::SelectInstanceTab(tab) => {
                self.instance_tab = tab;
                if tab == InstanceTab::VersionLoader
                    && let Some(d) = &self.opened_detail
                {
                    let (l, mc) = (d.edit_loader, d.edit_mc_version.clone());
                    self.request_loader_versions(l, &mc);
                }
                Task::none()
            }
            Message::LaunchInstance(id) => {
                if self.accounts.is_empty() {
                    self.section = Section::Accounts;
                    self.push_toast(
                        ToastKind::Warn,
                        "Спочатку додай офлайн-профіль або увійди через Ely.by.",
                    );
                    return Task::none();
                }
                self.anim.launch_ritual_active = true;
                self.anim.mood = CharacterMood::LaunchReady;
                self.anim.mood_timer = 0.0;
                self.send_core(CoreCommand::LaunchInstance {
                    id,
                    account_id: None,
                    quick_play: None,
                });
                self.push_toast(ToastKind::Info, "Відкриття порталу у Minecraft…");
                Task::none()
            }
            Message::LaunchSingleplayerWorld(id, world) => {
                if self.accounts.is_empty() {
                    self.section = Section::Accounts;
                    self.push_toast(ToastKind::Warn, "Спочатку додай акаунт гравця.");
                    return Task::none();
                }
                self.anim.launch_ritual_active = true;
                self.anim.mood = CharacterMood::LaunchReady;
                self.anim.mood_timer = 0.0;
                self.send_core(CoreCommand::LaunchInstance {
                    id,
                    account_id: None,
                    quick_play: Some(QuickPlay::Singleplayer {
                        world: world.clone(),
                    }),
                });
                self.push_toast(ToastKind::Info, format!("Запуск у світ «{world}»…"));
                Task::none()
            }
            Message::KillInstance(id) => {
                self.send_core(CoreCommand::KillInstance { id });
                Task::none()
            }
            Message::PrepareInstance(id) => {
                self.send_core(CoreCommand::PrepareInstance { id });
                Task::none()
            }
            Message::OpenInstanceFolder(id) => {
                if let Some(root) = &self.data_dir {
                    let path = root.join("instances").join(id.to_string());
                    if let Err(e) = open::that(&path) {
                        self.push_toast(ToastKind::Error, format!("Не вдалося відкрити папку: {e}"));
                    }
                }
                Task::none()
            }
            Message::OpenPath(path) => {
                if let Err(e) = open::that(&path) {
                    self.push_toast(ToastKind::Error, format!("Не вдалося відкрити файл: {e}"));
                }
                Task::none()
            }
            Message::RequestDeleteInstance(id) => {
                let name = self
                    .instances
                    .iter()
                    .find(|i| i.id == id)
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| "Інстанс".into());
                self.anim
                    .modal_spring
                    .kick(0.0, 1.0, self.global_config.low_spec_mode);
                self.confirm_delete = Some((id, name));
                Task::none()
            }
            Message::CancelDeleteInstance => {
                self.confirm_delete = None;
                Task::none()
            }
            Message::ConfirmDeleteInstance(id) => {
                self.confirm_delete = None;
                self.active_tasks.retain(|t| t.instance_id != Some(id));
                self.catalog.installing_ids.retain(|(inst, _)| *inst != Some(id));
                self.catalog.installed_session_ids.retain(|(inst, _)| *inst != Some(id));
                self.catalog.failed_ids.retain(|(inst, _), _| *inst != Some(id));
                if self.catalog.target_instance == Some(id) {
                    self.catalog.target_instance = self
                        .instances
                        .iter()
                        .find(|i| i.id != id)
                        .map(|i| i.id);
                }
                if self
                    .opened_detail
                    .as_ref()
                    .is_some_and(|d| d.config.id == id)
                {
                    self.opened_detail = None;
                }
                self.send_core(CoreCommand::DeleteInstance { id });
                self.push_toast(ToastKind::Info, "Інстанс видалено.");
                Task::none()
            }
            Message::CancelTask(task_id) => {
                self.active_tasks.retain(|t| t.task_id != task_id);
                self.send_core(CoreCommand::CancelTask { task_id });
                Task::none()
            }

            // ───────────── Нативні діалоги rfd ─────────────
            Message::PickPrismImportDir => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть папку інстансу Prism Launcher")
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::PrismImportDirPicked,
            ),
            Message::PrismImportDirPicked(opt) => {
                if let Some(dir) = opt {
                    self.send_core(CoreCommand::ImportPrismInstance { source_dir: dir });
                    self.push_toast(ToastKind::Info, "Імпорт інстансу Prism…");
                }
                Task::none()
            }
            Message::PickModpackImportFile => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть модпак (.mrpack / .zip)")
                        .add_filter("Модпаки Minecraft", &["mrpack", "zip"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::ModpackImportFilePicked,
            ),
            Message::ModpackImportFilePicked(opt) => {
                if let Some(path) = opt {
                    self.send_core(CoreCommand::ImportModpack { path });
                    self.push_toast(ToastKind::Info, "Імпорт модпаку…");
                }
                Task::none()
            }
            Message::PickArtifactFile => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть мод або пак (.jar / .mrpack / .zip)")
                        .add_filter("Артефакти Minecraft", &["jar", "mrpack", "zip"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::ArtifactFilePicked,
            ),
            Message::ArtifactFilePicked(opt) => {
                if let Some(path) = opt {
                    self.send_core(CoreCommand::ResolveDownloadArtifact { path });
                }
                Task::none()
            }
            Message::PickExportModpackDest(inst_id) => Task::perform(
                async move {
                    let picked = rfd::AsyncFileDialog::new()
                        .set_title("Експортувати інстанс у .mrpack")
                        .set_file_name("exm-modpack.mrpack")
                        .add_filter("Modrinth Pack", &["mrpack"])
                        .save_file()
                        .await
                        .map(|h| h.path().to_path_buf());
                    (inst_id, picked)
                },
                |(id, path)| Message::ExportModpackDestPicked(id, path),
            ),
            Message::ExportModpackDestPicked(id, opt) => {
                if let Some(dest) = opt {
                    self.send_core(CoreCommand::ExportModpack {
                        instance_id: id,
                        dest,
                        platform: ContentPlatform::Modrinth,
                    });
                    self.push_toast(ToastKind::Success, "Експорт .mrpack запущено.");
                }
                Task::none()
            }

            // ───────────── Модалка створення інстансу ─────────────
            Message::OpenCreateModal => {
                if self.versions.is_empty() && !self.versions_loading {
                    self.versions_loading = true;
                    self.send_core(CoreCommand::FetchVersions {
                        force_refresh: false,
                    });
                }
                let form = CreateInstanceForm::new(self.latest_release.as_deref());
                let (l, mc) = (form.loader, form.minecraft_version.clone());
                self.anim
                    .modal_spring
                    .kick(0.0, 1.0, self.global_config.low_spec_mode);
                self.create_modal = Some(form);
                self.request_loader_versions(l, &mc);
                Task::none()
            }
            Message::CloseActiveModal => {
                if self.confirm_delete.is_some() {
                    self.confirm_delete = None;
                } else if self.social.sync_plan_modal.is_some() {
                    self.social.sync_plan_modal = None;
                    self.social.pending_join_after_sync = None;
                } else if self.create_modal.is_some() {
                    self.create_modal = None;
                } else if let Some(m) = self.intercepted_modal.take() {
                    self.send_core(CoreCommand::DismissInterceptedArtifact {
                        artifact_id: m.artifact.id,
                        remember: false,
                    });
                }
                Task::none()
            }
            Message::FormNameChanged(v) => {
                if let Some(f) = &mut self.create_modal {
                    f.name = v;
                    f.error = None;
                }
                Task::none()
            }
            Message::FormMcVersionChanged(v) => {
                let loader = self.create_modal.as_ref().map(|f| f.loader);
                if let Some(f) = &mut self.create_modal {
                    f.minecraft_version = v.clone();
                    f.error = None;
                }
                if let Some(l) = loader {
                    self.request_loader_versions(l, &v);
                }
                Task::none()
            }
            Message::FormVersionFilterChanged(v) => {
                if let Some(f) = &mut self.create_modal {
                    f.version_filter = v;
                }
                Task::none()
            }
            Message::FormToggleSnapshots => {
                if let Some(f) = &mut self.create_modal {
                    f.show_snapshots = !f.show_snapshots;
                }
                Task::none()
            }
            Message::FormLoaderSelected(loader) => {
                let mc = self
                    .create_modal
                    .as_ref()
                    .map(|f| f.minecraft_version.clone());
                if let Some(f) = &mut self.create_modal {
                    f.loader = loader;
                    f.loader_version.clear();
                }
                if let Some(mc) = mc {
                    self.request_loader_versions(loader, &mc);
                }
                Task::none()
            }
            Message::FormLoaderVersionChanged(v) => {
                if let Some(f) = &mut self.create_modal {
                    f.loader_version = v;
                }
                Task::none()
            }
            Message::FormGroupChanged(v) => {
                if let Some(f) = &mut self.create_modal {
                    f.group = v;
                }
                Task::none()
            }
            Message::SubmitCreateInstance => {
                let Some(form) = &mut self.create_modal else {
                    return Task::none();
                };
                let name = form.name.trim().to_owned();
                let mc_version = form.minecraft_version.trim().to_owned();
                if name.is_empty() {
                    form.error = Some("Вкажіть назву інстансу.".to_owned());
                    return Task::none();
                }
                if mc_version.is_empty() {
                    form.error = Some("Вкажіть версію Minecraft.".to_owned());
                    return Task::none();
                }
                let loader = if form.loader == LoaderKind::Vanilla {
                    None
                } else {
                    let ver = form.loader_version.trim();
                    Some((
                        form.loader,
                        if ver.is_empty() {
                            "latest".to_owned()
                        } else {
                            ver.to_owned()
                        },
                    ))
                };
                let group = non_empty_opt(&form.group);
                self.create_modal = None;
                self.send_core(CoreCommand::CreateInstance {
                    request: CreateInstanceRequest {
                        name: name.clone(),
                        group,
                        icon_key: None,
                        minecraft_version: mc_version,
                        loader,
                    },
                });
                self.push_toast(ToastKind::Success, format!("Інстанс «{name}» створюється…"));
                Task::none()
            }

            // ───────────── Вкладки інстансу ─────────────
            Message::DetailModFilterChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.mod_filter = v;
                }
                Task::none()
            }
            Message::ToggleMod(inst_id, file_name, enabled) => {
                self.send_core(CoreCommand::ToggleInstanceMod {
                    instance_id: inst_id,
                    file_name,
                    enabled,
                });
                Task::none()
            }
            Message::RemoveMod(inst_id, file_name) => {
                self.send_core(CoreCommand::RemoveInstanceMod {
                    instance_id: inst_id,
                    file_name,
                });
                Task::none()
            }
            Message::BrowseModsForInstance(inst_id) => {
                self.catalog.target_instance = Some(inst_id);
                self.section = Section::Catalog;
                Task::none()
            }
            Message::GenerateSyncManifest(inst_id) => {
                self.send_core(CoreCommand::GenerateSyncManifest {
                    instance_id: inst_id,
                });
                Task::none()
            }
            Message::DetailMcVersionChanged(v) => {
                let loader = self.opened_detail.as_ref().map(|d| d.edit_loader);
                if let Some(d) = &mut self.opened_detail {
                    d.edit_mc_version = v.clone();
                }
                if let Some(l) = loader {
                    self.request_loader_versions(l, &v);
                }
                Task::none()
            }
            Message::DetailLoaderSelected(loader) => {
                let mc = self
                    .opened_detail
                    .as_ref()
                    .map(|d| d.edit_mc_version.clone());
                if let Some(d) = &mut self.opened_detail {
                    d.edit_loader = loader;
                    d.edit_loader_version.clear();
                }
                if let Some(mc) = mc {
                    self.request_loader_versions(loader, &mc);
                }
                Task::none()
            }
            Message::DetailLoaderVersionChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_loader_version = v;
                }
                Task::none()
            }
            Message::SaveInstanceComponents => {
                if let Some(d) = &self.opened_detail {
                    let mut list = ComponentList::default();
                    list.components
                        .push(ComponentSpec::minecraft(d.edit_mc_version.trim()));
                    if d.edit_loader != LoaderKind::Vanilla
                        && let Some(uid) = d.edit_loader.component_uid()
                    {
                        let ver = d.edit_loader_version.trim();
                        let mut spec =
                            ComponentSpec::new(uid, if ver.is_empty() { "latest" } else { ver });
                        spec.cached_name = Some(d.edit_loader.display_name().to_owned());
                        list.components.push(spec);
                    }
                    self.send_core(CoreCommand::UpdateInstanceComponents {
                        id: d.config.id,
                        components: list,
                    });
                    self.push_toast(ToastKind::Success, "Компоненти збережено.");
                }
                Task::none()
            }

            Message::DetailNameChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_name = v;
                }
                Task::none()
            }
            Message::DetailGroupChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_group = v;
                }
                Task::none()
            }
            Message::DetailNotesChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_notes = v;
                }
                Task::none()
            }
            Message::DetailToggleCustomMem(b) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_use_custom_mem = b;
                }
                Task::none()
            }
            Message::DetailMinMemChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_min_mem = v;
                }
                Task::none()
            }
            Message::DetailMaxMemChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_max_mem = v;
                }
                Task::none()
            }
            Message::DetailMemPreset(min_m, max_m) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_use_custom_mem = true;
                    d.edit_min_mem = min_m.to_string();
                    d.edit_max_mem = max_m.to_string();
                }
                Task::none()
            }
            Message::DetailJavaPathChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_java_path = v;
                }
                Task::none()
            }
            Message::DetailPickJavaBinary => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть виконуваний файл java")
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::DetailJavaBinaryPicked,
            ),
            Message::DetailJavaBinaryPicked(opt) => {
                if let (Some(path), Some(d)) = (opt, &mut self.opened_detail) {
                    d.edit_java_path = path.display().to_string();
                }
                Task::none()
            }
            Message::DetailToggleAutoJava(b) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_auto_java = b;
                }
                Task::none()
            }
            Message::DetailJvmArgsChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_jvm_args = v;
                }
                Task::none()
            }
            Message::DetailWidthChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_width = v;
                }
                Task::none()
            }
            Message::DetailHeightChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_height = v;
                }
                Task::none()
            }
            Message::DetailToggleFullscreen(b) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_fullscreen = b;
                }
                Task::none()
            }
            Message::DetailPreLaunchChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_pre_launch = v;
                }
                Task::none()
            }
            Message::DetailWrapperChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_wrapper = v;
                }
                Task::none()
            }
            Message::DetailPostExitChanged(v) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_post_exit = v;
                }
                Task::none()
            }
            Message::SaveInstanceConfig => {
                if let Some(d) = &self.opened_detail {
                    let mut cfg = d.config.clone();
                    if !d.edit_name.trim().is_empty() {
                        cfg.name = d.edit_name.trim().to_owned();
                    }
                    cfg.group = non_empty_opt(&d.edit_group);
                    cfg.notes = d.edit_notes.clone();
                    cfg.memory = if d.edit_use_custom_mem {
                        Some(MemorySettings {
                            min_mib: d.edit_min_mem.trim().parse().unwrap_or(512),
                            max_mib: d.edit_max_mem.trim().parse().unwrap_or(4096),
                        })
                    } else {
                        None
                    };
                    cfg.java.path = non_empty_opt(&d.edit_java_path).map(PathBuf::from);
                    cfg.java.auto_provision = d.edit_auto_java;
                    cfg.java.extra_jvm_args = d
                        .edit_jvm_args
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect();
                    cfg.window.width = d.edit_width.trim().parse().unwrap_or(854);
                    cfg.window.height = d.edit_height.trim().parse().unwrap_or(480);
                    cfg.window.fullscreen = d.edit_fullscreen;
                    cfg.hooks.pre_launch = non_empty_opt(&d.edit_pre_launch);
                    cfg.hooks.wrapper = non_empty_opt(&d.edit_wrapper);
                    cfg.hooks.post_exit = non_empty_opt(&d.edit_post_exit);

                    self.send_core(CoreCommand::UpdateInstanceConfig {
                        config: Box::new(cfg),
                    });
                    self.push_toast(ToastKind::Success, "Налаштування інстансу збережено.");
                }
                Task::none()
            }

            // ───────────── Консоль + mclo.gs ─────────────
            Message::LogFilterChanged(v) => {
                self.log_filter = v;
                Task::none()
            }
            Message::LogLevelFilter(lvl) => {
                self.log_level_filter = lvl;
                Task::none()
            }
            Message::ClearLogs(id) => {
                self.instance_logs.remove(&id);
                self.last_mclogs_url = None;
                Task::none()
            }
            Message::UploadLogsToMclogs(id) => {
                let text = self
                    .instance_logs
                    .get(&id)
                    .map(|v| v.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default();
                if text.trim().is_empty() {
                    self.push_toast(ToastKind::Warn, "Консоль порожня.");
                } else {
                    self.send_core(CoreCommand::UploadLogs {
                        instance_id: id,
                        content: text,
                    });
                    self.push_toast(ToastKind::Info, "Завантаження на mclo.gs…");
                }
                Task::none()
            }
            Message::OpenExternalUrl(url) => {
                if let Err(e) = open::that(&url) {
                    self.push_toast(ToastKind::Error, format!("Не вдалося відкрити URL: {e}"));
                }
                Task::none()
            }

            // ───────────── Каталог та Мод-база ─────────────
            Message::CatalogQueryChanged(v) => {
                self.catalog.query = v;
                Task::none()
            }
            Message::CatalogPlatformSelected(pl) => {
                self.catalog.platform = pl;
                self.trigger_catalog_search();
                Task::none()
            }
            Message::CatalogTypeSelected(ct) => {
                self.catalog.content_type = ct;
                self.trigger_catalog_search();
                Task::none()
            }
            Message::CatalogTargetInstanceSelected(id) => {
                self.catalog.target_instance = Some(id);
                self.trigger_catalog_search();
                Task::none()
            }
            Message::SubmitCatalogSearch => {
                self.trigger_catalog_search();
                Task::none()
            }
            Message::InstallCatalogHit(platform, project_id) => {
                let Some(target_id) = self
                    .catalog
                    .target_instance
                    .or(self.selected_instance)
                    .or_else(|| self.instances.first().map(|i| i.id))
                else {
                    self.push_toast(ToastKind::Warn, "Спочатку створіть інстанс.");
                    return Task::none();
                };
                let cat_key = (Some(target_id), project_id.clone());
                if !self.catalog.installing_ids.insert(cat_key.clone()) {
                    return Task::none();
                }
                self.catalog.failed_ids.remove(&cat_key);
                let title_hint = self
                    .catalog
                    .hits
                    .iter()
                    .find(|h| h.project_id == project_id)
                    .map(|h| format!("Встановлення «{}»…", h.title))
                    .unwrap_or_else(|| "Встановлення контенту…".to_owned());
                self.send_core(CoreCommand::InstallContent {
                    instance_id: target_id,
                    platform,
                    project_id,
                    version_id: None,
                });
                self.push_toast(ToastKind::Info, title_hint);
                Task::none()
            }
            Message::RefreshModLibrary => {
                self.send_core(CoreCommand::RefreshModLibrary);
                Task::none()
            }
            Message::InstallStoredMod(sha256, inst_id) => {
                self.send_core(CoreCommand::InstallStoredModToInstance {
                    sha256,
                    instance_id: inst_id,
                });
                self.push_toast(
                    ToastKind::Success,
                    "Мод додано у збірку (без повторного скачування).",
                );
                Task::none()
            }
            Message::RemoveStoredMod(sha256) => {
                self.send_core(CoreCommand::RemoveStoredMod { sha256 });
                self.push_toast(ToastKind::Info, "Мод видалено з локальної мод-бази.");
                Task::none()
            }
            Message::PruneUnusedStoredMods => {
                self.send_core(CoreCommand::PruneUnusedStoredMods);
                self.push_toast(ToastKind::Success, "Невикористовувані моди очищено.");
                Task::none()
            }
            Message::FormTabSelected(tab) => {
                if let Some(form) = &mut self.create_modal {
                    form.tab = tab;
                }
                Task::none()
            }
            Message::OpenInstanceVersionTab(id) => {
                self.selected_instance = Some(id);
                self.section = Section::Home;
                self.instance_tab = InstanceTab::VersionLoader;
                self.send_core(CoreCommand::GetInstanceDetail { id });
                Task::none()
            }

            // ───────────── Download Interceptor ─────────────
            Message::InterceptorSelectInstance(id) => {
                if let Some(m) = &mut self.intercepted_modal {
                    m.selected_instance = Some(id);
                }
                Task::none()
            }
            Message::InterceptorToggleDeleteSource => {
                if let Some(m) = &mut self.intercepted_modal {
                    m.delete_source = !m.delete_source;
                }
                Task::none()
            }
            Message::InterceptorToggleRememberDismiss => {
                if let Some(m) = &mut self.intercepted_modal {
                    m.remember_dismiss = !m.remember_dismiss;
                }
                Task::none()
            }
            Message::InterceptorApply(artifact_id, destination) => {
                let delete_source = self
                    .intercepted_modal
                    .as_ref()
                    .is_some_and(|m| m.delete_source);
                self.intercepted_modal = None;
                self.send_core(CoreCommand::ApplyInterceptedArtifact {
                    artifact_id,
                    destination,
                    delete_source,
                });
                Task::none()
            }
            Message::InterceptorDismiss(artifact_id) => {
                let remember = self
                    .intercepted_modal
                    .as_ref()
                    .is_some_and(|m| m.remember_dismiss);
                self.intercepted_modal = None;
                self.send_core(CoreCommand::DismissInterceptedArtifact {
                    artifact_id,
                    remember,
                });
                Task::none()
            }

            // ───────────── Друзі, LAN-тунель, Mod Sync (Фази 3–4) ─────────────
            Message::JoinInviteInputChanged(v) => {
                self.social.join_invite_input = v;
                Task::none()
            }
            Message::SubmitJoinByInvite => {
                let code = self.social.join_invite_input.trim().to_owned();
                if code.is_empty() {
                    self.push_toast(ToastKind::Warn, "Вставте код запрошення EXM-JOIN-…");
                    return Task::none();
                }
                self.social.join_invite_input.clear();
                self.send_core(CoreCommand::JoinByInviteCode {
                    invite_code: code,
                    instance_id: self.selected_instance,
                });
                self.push_toast(ToastKind::Info, "Підключення до тунелю друга…");
                Task::none()
            }
            Message::AddFriendInputChanged(v) => {
                self.social.add_friend_input = v;
                Task::none()
            }
            Message::SubmitAddFriend => {
                let code = self.social.add_friend_input.trim().to_owned();
                if code.is_empty() {
                    return Task::none();
                }
                self.social.add_friend_input.clear();
                self.send_core(CoreCommand::AddFriend {
                    code: launcher_core::model::FriendCode(code),
                });
                self.push_toast(ToastKind::Info, "Надсилання запиту у друзі…");
                Task::none()
            }
            Message::AcceptFriendRequest(node_id) => {
                self.send_core(CoreCommand::AcceptFriendRequest { node_id });
                self.push_toast(ToastKind::Success, "Запит у друзі прийнято!");
                Task::none()
            }
            Message::RejectFriendRequest(node_id) => {
                self.send_core(CoreCommand::RejectFriendRequest { node_id });
                self.push_toast(ToastKind::Info, "Запит у друзі відхилено.");
                Task::none()
            }
            Message::RemoveFriend(node_id) => {
                self.send_core(CoreCommand::RemoveFriend { node_id });
                Task::none()
            }
            Message::HostLanPortChanged(v) => {
                self.social.host_lan_port = v;
                Task::none()
            }
            Message::HostAccessSelected(a) => {
                self.social.host_access = a;
                Task::none()
            }
            Message::StartHostWorld(instance_id) => {
                let port: u16 = self.social.host_lan_port.trim().parse().unwrap_or(25565);
                self.send_core(CoreCommand::HostWorld {
                    instance_id,
                    lan_port: port,
                    access: self.social.host_access,
                });
                self.push_toast(ToastKind::Info, "Запуск хост-тунелю та Mod Sync…");
                Task::none()
            }
            Message::StopHostWorld(session_id) => {
                self.send_core(CoreCommand::StopHosting { session_id });
                Task::none()
            }
            Message::SyncWithFriend(host) => {
                if let Some(inst_id) = self.selected_instance.or_else(|| self.instances.first().map(|i| i.id)) {
                    self.send_core(CoreCommand::ComputeModSyncDiff {
                        instance_id: inst_id,
                        host,
                        manifest: None,
                    });
                    self.push_toast(ToastKind::Info, "Запит sync-manifest.json від хоста…");
                }
                Task::none()
            }
            Message::JoinFriendWorld(friend, session_id) => {
                let target_inst = self
                    .selected_instance
                    .or_else(|| self.instances.first().map(|i| i.id));
                let Some(inst_id) = target_inst else {
                    self.push_toast(
                        ToastKind::Warn,
                        "Спочатку створіть або оберіть збірку, щоб увійти у світ друга.",
                    );
                    return Task::none();
                };
                self.social.pending_join_after_sync = Some((friend.clone(), session_id, inst_id));
                self.send_core(CoreCommand::JoinFriendWorld {
                    friend,
                    session_id,
                    instance_id: Some(inst_id),
                });
                self.push_toast(
                    ToastKind::Info,
                    "Перевірка модів та підключення через глобальний P2P…",
                );
                Task::none()
            }
            Message::ExecuteModSync(plan_id) => {
                self.social.sync_plan_modal = None;
                self.send_core(CoreCommand::ExecuteModSync { plan_id });
                self.push_toast(ToastKind::Info, "Синхронізація модів…");
                Task::none()
            }
            Message::RollbackModSync(instance_id) => {
                self.send_core(CoreCommand::RollbackModSync { instance_id });
                self.push_toast(ToastKind::Info, "Відкат синхронізації…");
                Task::none()
            }
            Message::CloseSyncModal => {
                self.social.sync_plan_modal = None;
                self.social.pending_join_after_sync = None;
                Task::none()
            }

            // ───────────── Виділені сервери (Фаза 5) ─────────────
            Message::ServerNameChanged(v) => {
                self.servers_ui.new_server_name = v;
                Task::none()
            }
            Message::ServerSourceInstanceSelected(id) => {
                self.servers_ui.source_instance = Some(id);
                Task::none()
            }
            Message::CreateServerFromInstance => {
                let Some(inst_id) = self
                    .servers_ui
                    .source_instance
                    .or(self.selected_instance)
                    .or_else(|| self.instances.first().map(|i| i.id))
                else {
                    self.push_toast(ToastKind::Warn, "Спочатку створіть інстанс.");
                    return Task::none();
                };
                let name = self.servers_ui.new_server_name.trim().to_owned();
                self.servers_ui.new_server_name.clear();
                self.send_core(CoreCommand::CreateServerFromInstance {
                    instance_id: inst_id,
                    name,
                });
                self.push_toast(
                    ToastKind::Info,
                    "Створення сервера (завантаження server.jar + фільтр client-only модів)…",
                );
                Task::none()
            }
            Message::SelectServer(id) => {
                self.servers_ui.selected_server = Some(id);
                Task::none()
            }
            Message::StartServer(server_id) => {
                self.servers_ui.selected_server = Some(server_id);
                self.send_core(CoreCommand::StartServer { server_id });
                Task::none()
            }
            Message::StopServer(server_id) => {
                self.send_core(CoreCommand::StopServer { server_id });
                Task::none()
            }
            Message::ServerCommandInputChanged(v) => {
                self.servers_ui.command_input = v;
                Task::none()
            }
            Message::SendServerCommand(server_id) => {
                let line = self.servers_ui.command_input.trim().to_owned();
                if !line.is_empty() {
                    self.servers_ui.command_input.clear();
                    self.send_core(CoreCommand::SendServerCommand { server_id, line });
                }
                Task::none()
            }

            // ───────────── Акаунти ─────────────
            Message::OfflineUsernameChanged(v) => {
                self.account_forms.offline_username = v;
                Task::none()
            }
            Message::SubmitAddOfflineAccount => {
                let name = self.account_forms.offline_username.trim().to_owned();
                if name.is_empty() {
                    self.push_toast(ToastKind::Warn, "Введіть нік (3–16 символів).");
                    return Task::none();
                }
                self.account_forms.offline_username.clear();
                self.send_core(CoreCommand::AddOfflineAccount { username: name });
                Task::none()
            }
            Message::AuthlibUrlChanged(v) => {
                self.account_forms.authlib_url = v;
                self.account_forms.auth_error = None;
                Task::none()
            }
            Message::AuthlibUsernameChanged(v) => {
                self.account_forms.authlib_username = v;
                self.account_forms.auth_error = None;
                Task::none()
            }
            Message::AuthlibPasswordChanged(v) => {
                self.account_forms.authlib_password = v;
                self.account_forms.auth_error = None;
                Task::none()
            }
            Message::SubmitAddAuthlibAccount => {
                let url = if self.account_forms.login_tab == AccountLoginTab::ElyBy {
                    "ely.by".to_owned()
                } else {
                    self.account_forms.authlib_url.trim().to_owned()
                };
                let user = self.account_forms.authlib_username.trim().to_owned();
                let pass = self.account_forms.authlib_password.clone();
                if url.is_empty() || user.is_empty() || pass.is_empty() {
                    let msg = if self.account_forms.login_tab == AccountLoginTab::ElyBy {
                        "Введіть Email (або нікнейм) і пароль від вашого акаунта Ely.by."
                    } else {
                        "Заповніть адресу сервера (URL), логін та пароль."
                    };
                    self.account_forms.auth_error = Some(msg.to_owned());
                    self.push_toast(ToastKind::Warn, msg);
                    return Task::none();
                }
                self.account_forms.auth_error = None;
                self.account_forms.auth_submitting = true;
                self.send_core(CoreCommand::AddAuthlibAccount {
                    server_url: url,
                    username: user,
                    password: pass,
                });
                Task::none()
            }
            Message::SetDefaultAccount(id) => {
                self.preview_skin = None;
                self.send_core(CoreCommand::SetDefaultAccount { id });
                Task::none()
            }
            Message::RemoveAccount(id) => {
                self.send_core(CoreCommand::RemoveAccount { id });
                Task::none()
            }

            // ───────────── Налаштування та Динамічний Java Manager ─────────────
            Message::DetectJava => {
                self.send_core(CoreCommand::DetectJava);
                self.send_core(CoreCommand::FetchAvailableJavaReleases);
                self.send_core(CoreCommand::DetectSystemTools);
                if self.global_config.auto_check_updates {
                    self.send_core(CoreCommand::CheckForUpdates { manual: false });
                }
                Task::none()
            }
            Message::ProvisionJava(major) => {
                if self.java_provisioning.contains(&major) {
                    return Task::none();
                }
                self.java_provisioning.insert(major);
                self.send_core(CoreCommand::ProvisionJava {
                    major_version: major,
                });
                self.push_toast(ToastKind::Info, format!("Завантаження Temurin Java {major}…"));
                Task::none()
            }
            Message::RemoveJava(path) => {
                self.send_core(CoreCommand::RemoveJava { path });
                self.push_toast(ToastKind::Info, "Видалення інсталяції Java…");
                Task::none()
            }
            Message::PickCustomJava => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть виконуваний файл java (bin/java)")
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::CustomJavaPicked,
            ),
            Message::CustomJavaPicked(opt) => {
                if let Some(path) = opt {
                    self.send_core(CoreCommand::AddCustomJava { path });
                    self.push_toast(ToastKind::Info, "Перевірка обраної Java…");
                }
                Task::none()
            }
            Message::ToggleShowAllJavaReleases => {
                self.settings_draft.show_all_java_releases =
                    !self.settings_draft.show_all_java_releases;
                Task::none()
            }
            Message::SettingsMinMemSlider(v) => {
                self.settings_draft.min_mem_mib = v.min(self.settings_draft.max_mem_mib);
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsMaxMemSlider(v) => {
                self.settings_draft.max_mem_mib = v;
                if self.settings_draft.min_mem_mib > v {
                    self.settings_draft.min_mem_mib = v;
                }
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleInterceptor(b) => {
                self.settings_draft.interceptor_enabled = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleDiscreteGpu(b) => {
                self.settings_draft.prefer_discrete_gpu = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleHideOnLaunch(b) => {
                self.settings_draft.hide_on_launch = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleHdSkins(b) => {
                self.settings_draft.enable_hd_skins = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsJvmProfileSelected(prof) => {
                self.settings_draft.jvm_profile = prof;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleDisableTelemetry(b) => {
                self.settings_draft.disable_telemetry = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleWayland(b) => {
                self.settings_draft.enable_wayland = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleGameMode(b) => {
                self.settings_draft.enable_gamemode = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleMangoHud(b) => {
                self.settings_draft.enable_mangohud = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleDiscordRpc(b) => {
                self.settings_draft.enable_discord_rpc = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsTogglePresetUkLang(b) => {
                self.settings_draft.preset_ukrainian_lang = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsTogglePresetNoAutoJump(b) => {
                self.settings_draft.preset_disable_auto_jump = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsTogglePresetMuteMusic(b) => {
                self.settings_draft.preset_mute_music = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleAutoRam(b) => {
                self.settings_draft.auto_ram_enabled = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleLowSpecMode(b) => {
                self.settings_draft.low_spec_mode = b;
                if b {
                    self.animated_wallpaper = false;
                    self.settings_draft.animated_wallpaper = false;
                    self.background_style = BackgroundStyle::Gradient;
                    self.backdrop_cache.clear();
                }
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsToggleAutoCheckUpdates(b) => {
                self.settings_draft.auto_check_updates = b;
                self.persist_settings_draft();
                Task::none()
            }
            Message::CheckForUpdates => {
                if !self.checking_app_update {
                    self.checking_app_update = true;
                    self.send_core(CoreCommand::CheckForUpdates { manual: true });
                }
                Task::none()
            }
            Message::InstallAppUpdate => {
                if !self.installing_app_update
                    && let Some(info) = self.available_update.clone()
                {
                    self.installing_app_update = true;
                    self.push_toast(
                        ToastKind::Info,
                        format!("Завантаження оновлення v{}…", info.latest_version),
                    );
                    self.send_core(CoreCommand::InstallAppUpdate {
                        info: Box::new(info),
                    });
                }
                Task::none()
            }
            Message::InstallOptimizationPack(instance_id) => {
                if !self.installing_opt_pack {
                    self.installing_opt_pack = true;
                    self.send_core(CoreCommand::InstallOptimizationPack { instance_id });
                    self.push_toast(
                        ToastKind::Info,
                        "Підбір і встановлення безконфліктного пакета оптимізації FPS…",
                    );
                }
                Task::none()
            }
            Message::WindowFocused(focused) => {
                self.window_focused = focused;
                Task::none()
            }
            Message::InstallMangoHud => {
                if !self.installing_mangohud {
                    self.installing_mangohud = true;
                    self.send_core(CoreCommand::InstallMangoHud);
                    self.push_toast(ToastKind::Info, "Завантаження MangoHud…");
                }
                Task::none()
            }
            Message::InstallGameMode => {
                if !self.installing_gamemode {
                    self.installing_gamemode = true;
                    self.send_core(CoreCommand::InstallGameMode);
                    self.push_toast(ToastKind::Info, "Встановлення GameMode (підтвердіть запит системи)…");
                }
                Task::none()
            }
            Message::SettingsToggleAnimatedWallpaper(b) => {
                self.settings_draft.animated_wallpaper = b;
                self.animated_wallpaper = b;
                self.backdrop_cache.clear();
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsMaxDownloadsChanged(v) => {
                self.settings_draft.max_downloads = v;
                self.persist_settings_draft();
                Task::none()
            }
            Message::SettingsPickWatchedDir => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть папку для Smart Download Watcher")
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::SettingsWatchedDirPicked,
            ),
            Message::SettingsWatchedDirPicked(opt) => {
                if let Some(dir) = opt
                    && !self.settings_draft.watched_dirs.contains(&dir)
                {
                    self.settings_draft.watched_dirs.push(dir);
                    self.persist_settings_draft();
                }
                Task::none()
            }
            Message::SettingsRemoveWatchedDir(idx) => {
                if idx < self.settings_draft.watched_dirs.len() {
                    self.settings_draft.watched_dirs.remove(idx);
                    self.persist_settings_draft();
                }
                Task::none()
            }
            Message::SaveGlobalSettings => {
                self.persist_settings_draft();
                self.push_toast(ToastKind::Success, "Налаштування збережено.");
                Task::none()
            }

            // ───────────── Вікно та Drag-and-Drop ─────────────
            Message::DragWindow => window::latest().and_then(window::drag),
            Message::MinimizeWindow => window::latest().and_then(|id| window::minimize(id, true)),
            Message::ToggleMaximizeWindow => window::latest().and_then(window::toggle_maximize),
            Message::CloseWindow => {
                self.send_core(CoreCommand::Shutdown);
                window::latest().and_then(window::close)
            }
            Message::WindowFileHovered => {
                self.file_drag_hovering = true;
                Task::none()
            }
            Message::WindowFilesHoveredLeft => {
                self.file_drag_hovering = false;
                Task::none()
            }
            Message::WindowFileDropped(path) => {
                self.file_drag_hovering = false;
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if ext == "png" && self.section == Section::Accounts {
                    self.send_core(CoreCommand::ImportSkinFile { path, model: None });
                    self.push_toast(ToastKind::Info, "Додавання скіна до Гардероба…");
                } else if ext == "mrpack" {
                    self.send_core(CoreCommand::ImportModpack { path });
                    self.push_toast(ToastKind::Info, "Імпорт модпаку .mrpack…");
                } else {
                    self.send_core(CoreCommand::ResolveDownloadArtifact { path });
                    self.push_toast(ToastKind::Info, "Аналіз перетягнутого файлу…");
                }
                Task::none()
            }

            // ───────────── Хвиля 2: оновлення, відкат, Crash Analyzer, клонування, Packwiz ─────────────
            Message::CheckModUpdates(instance_id) => {
                self.checking_updates = true;
                self.send_core(CoreCommand::CheckModUpdates { instance_id });
                self.push_toast(ToastKind::Info, "Перевірка оновлень модів у Modrinth…");
                Task::none()
            }
            Message::UpdateSingleMod(instance_id, upd) => {
                self.push_toast(
                    ToastKind::Info,
                    format!("Оновлення «{}» до {}…", upd.display_name, upd.latest_version_number),
                );
                self.send_core(CoreCommand::UpdateInstanceMods {
                    instance_id,
                    updates: vec![upd],
                });
                Task::none()
            }
            Message::UpdateAllMods(instance_id) => {
                if let Some(list) = self.mod_updates.get(&instance_id).cloned()
                    && !list.is_empty()
                {
                    self.push_toast(
                        ToastKind::Info,
                        format!("Оновлення {} модів (зі збереженням точки відкоту)…", list.len()),
                    );
                    self.send_core(CoreCommand::UpdateInstanceMods {
                        instance_id,
                        updates: list,
                    });
                }
                Task::none()
            }
            Message::RollbackModsSnapshot(instance_id) => {
                self.send_core(CoreCommand::RollbackModsSnapshot { instance_id });
                self.push_toast(ToastKind::Info, "Відкат модів до попереднього стану…");
                Task::none()
            }
            Message::DismissCrashDiagnosis(instance_id) => {
                self.crash_diagnoses.remove(&instance_id);
                Task::none()
            }
            Message::OpenInstanceConfigDir(id) => {
                if let Some(root) = &self.data_dir {
                    let game_dir_name = self
                        .opened_detail
                        .as_ref()
                        .filter(|d| d.config.id == id)
                        .map(|d| d.config.game_dir_name.as_str())
                        .unwrap_or("minecraft");
                    let path = root
                        .join("instances")
                        .join(id.to_string())
                        .join(game_dir_name)
                        .join("config");
                    let _ = std::fs::create_dir_all(&path);
                    if let Err(e) = open::that(&path) {
                        self.push_toast(ToastKind::Error, format!("Не вдалося відкрити config/: {e}"));
                    }
                }
                Task::none()
            }
            Message::OpenDuplicateModal(id) => {
                let name = self
                    .instances
                    .iter()
                    .find(|i| i.id == id)
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| "Інстанс".into());
                self.anim
                    .modal_spring
                    .kick(0.0, 1.0, self.global_config.low_spec_mode);
                self.duplicate_modal = Some(DuplicateModalState {
                    source_id: id,
                    new_name: format!("{name} (копія)"),
                    source_name: name,
                    copy_saves: false,
                });
                Task::none()
            }
            Message::DupNameChanged(s) => {
                if let Some(m) = &mut self.duplicate_modal {
                    m.new_name = s;
                }
                Task::none()
            }
            Message::DupCopySavesToggled(b) => {
                if let Some(m) = &mut self.duplicate_modal {
                    m.copy_saves = b;
                }
                Task::none()
            }
            Message::SubmitDuplicateInstance => {
                if let Some(m) = self.duplicate_modal.take() {
                    let trimmed = m.new_name.trim().to_owned();
                    if !trimmed.is_empty() {
                        self.send_core(CoreCommand::DuplicateInstance {
                            id: m.source_id,
                            new_name: trimmed.clone(),
                            copy_saves: m.copy_saves,
                        });
                        self.push_toast(ToastKind::Info, format!("Клонування в «{trimmed}»…"));
                    }
                }
                Task::none()
            }
            Message::CloseDuplicateModal => {
                self.duplicate_modal = None;
                Task::none()
            }
            Message::PackwizUrlChanged(s) => {
                self.catalog.packwiz_url = s;
                Task::none()
            }
            Message::SubmitImportPackwizUrl => {
                let url = self.catalog.packwiz_url.trim().to_owned();
                if !url.is_empty() {
                    self.send_core(CoreCommand::ImportPackwizUrl { url, name: None });
                    self.catalog.packwiz_url.clear();
                    self.push_toast(ToastKind::Info, "Імпорт збірки Packwiz…");
                }
                Task::none()
            }
            Message::LaunchQuickPlayServer(id, ip) => {
                if self.accounts.is_empty() {
                    self.section = Section::Accounts;
                    self.push_toast(ToastKind::Warn, "Спочатку додай акаунт гравця.");
                    return Task::none();
                }
                let (host, port) = match ip.rsplit_once(':') {
                    Some((h, p)) => (h.to_owned(), p.parse::<u16>().unwrap_or(25565)),
                    None => (ip.clone(), 25565),
                };
                self.send_core(CoreCommand::LaunchInstance {
                    id,
                    account_id: None,
                    quick_play: Some(QuickPlay::Multiplayer { host, port }),
                });
                self.push_toast(ToastKind::Info, format!("Підключення до {ip}…"));
                Task::none()
            }

            // ───────────── Гардероб скінів і плащів ─────────────
            Message::WardrobeTabSelected(tab) => {
                self.wardrobe_ui.tab = tab;
                if tab == crate::state::WardrobeTab::OnlineSearch
                    && self.wardrobe_ui.online_hits.is_empty()
                    && !self.wardrobe_ui.searching
                {
                    self.wardrobe_ui.searching = true;
                    self.send_core(CoreCommand::SearchOnlineSkins {
                        query: self.wardrobe_ui.search_query.clone(),
                        hd_only: self.wardrobe_ui.hd_only,
                    });
                }
                Task::none()
            }
            Message::WardrobeToggleOverlay => {
                self.wardrobe_ui.show_overlay = !self.wardrobe_ui.show_overlay;
                Task::none()
            }
            Message::WardrobeToggleCape => {
                self.wardrobe_ui.show_cape = !self.wardrobe_ui.show_cape;
                Task::none()
            }
            Message::WardrobeToggleAnimate => {
                self.wardrobe_ui.animate = !self.wardrobe_ui.animate;
                Task::none()
            }
            Message::PickSkinFile => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть PNG-файл скіна (64×64 або HD)")
                        .add_filter("PNG Skin", &["png"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::SkinFilePicked,
            ),
            Message::SkinFilePicked(opt) => {
                if let Some(path) = opt {
                    self.send_core(CoreCommand::ImportSkinFile { path, model: None });
                    self.push_toast(ToastKind::Info, "Імпорт скіна до Гардероба…");
                }
                Task::none()
            }
            Message::PickCapeFile => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Оберіть PNG-файл плаща (64×32 або HD)")
                        .add_filter("PNG Cape", &["png"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::CapeFilePicked,
            ),
            Message::CapeFilePicked(opt) => {
                if let Some(path) = opt {
                    self.send_core(CoreCommand::ImportCapeFile { path });
                    self.push_toast(ToastKind::Info, "Імпорт плаща до Гардероба…");
                }
                Task::none()
            }
            Message::ApplySkinToActiveAccount(skin_id, model) => {
                self.preview_skin = None;
                if let Some(acc) = self.active_account() {
                    let acc_id = acc.id;
                    self.send_core(CoreCommand::ApplyAccountSkin {
                        account_id: acc_id,
                        skin_id,
                        model,
                    });
                    self.push_toast(ToastKind::Success, "Скін оновлено для активного профілю.");
                } else {
                    self.push_toast(ToastKind::Warn, "Спочатку додайте акаунт гравця.");
                }
                Task::none()
            }
            Message::ToggleActiveSkinModel => {
                if let Some(acc) = self.active_account() {
                    let acc_id = acc.id;
                    let skin_id = acc.skin_id.clone();
                    let next = match acc.skin_model {
                        SkinModel::Classic => SkinModel::Slim,
                        SkinModel::Slim => SkinModel::Classic,
                    };
                    self.send_core(CoreCommand::ApplyAccountSkin {
                        account_id: acc_id,
                        skin_id,
                        model: Some(next),
                    });
                }
                Task::none()
            }
            Message::ApplyCapeToActiveAccount(cape_id) => {
                if let Some(acc) = self.active_account() {
                    let acc_id = acc.id;
                    self.send_core(CoreCommand::ApplyAccountCape {
                        account_id: acc_id,
                        cape_id,
                    });
                    self.push_toast(ToastKind::Success, "Плащ оновлено.");
                } else {
                    self.push_toast(ToastKind::Warn, "Спочатку додайте акаунт гравця.");
                }
                Task::none()
            }
            Message::RemoveSkin(skin_id) => {
                self.send_core(CoreCommand::RemoveSkin { skin_id });
                self.push_toast(ToastKind::Info, "Скін видалено з Гардероба.");
                Task::none()
            }
            Message::RemoveCape(cape_id) => {
                self.send_core(CoreCommand::RemoveCape { cape_id });
                self.push_toast(ToastKind::Info, "Плащ видалено з Гардероба.");
                Task::none()
            }
            Message::SkinSearchQueryChanged(q) => {
                self.wardrobe_ui.search_query = q;
                Task::none()
            }
            Message::SkinSearchToggleHdOnly => {
                self.wardrobe_ui.hd_only = !self.wardrobe_ui.hd_only;
                self.wardrobe_ui.searching = true;
                self.send_core(CoreCommand::SearchOnlineSkins {
                    query: self.wardrobe_ui.search_query.clone(),
                    hd_only: self.wardrobe_ui.hd_only,
                });
                Task::none()
            }
            Message::SubmitSkinSearch => {
                self.wardrobe_ui.searching = true;
                self.send_core(CoreCommand::SearchOnlineSkins {
                    query: self.wardrobe_ui.search_query.clone(),
                    hd_only: self.wardrobe_ui.hd_only,
                });
                Task::none()
            }
            Message::PreviewOnlineSkin(hit) => {
                if let Some(ref tex_path) = hit.cached_texture_path
                    && let Some(tex) = LoadedTexture::from_png_path(tex_path)
                {
                    self.preview_skin = Some(SkinPreview { hit, tex });
                } else {
                    self.push_toast(
                        ToastKind::Warn,
                        "Текстура цього скіна ще не кешована — натисни «Одягнути».",
                    );
                }
                Task::none()
            }
            Message::ClearOnlineSkinPreview => {
                self.preview_skin = None;
                Task::none()
            }
            Message::DownloadAndApplyOnlineSkin(hit) => {
                self.preview_skin = None;
                let acc_id = self.active_account().map(|a| a.id);
                self.push_toast(
                    ToastKind::Info,
                    format!("Встановлення скіна «{}» ({})…", hit.name, hit.source),
                );
                self.send_core(CoreCommand::DownloadAndApplyOnlineSkin {
                    hit,
                    account_id: acc_id,
                });
                Task::none()
            }
            Message::OpenModpackCatalogFromCreateModal => {
                self.create_modal = None;
                self.catalog.content_type = launcher_core::model::ContentType::Modpack;
                if !matches!(
                    self.catalog.platform,
                    ContentPlatform::Modrinth | ContentPlatform::CurseForge | ContentPlatform::Ftb
                ) {
                    self.catalog.platform = ContentPlatform::Modrinth;
                }
                self.section = Section::Catalog;
                self.trigger_catalog_search();
                Task::none()
            }
            Message::InstallOnlineModpack(platform, project_id, title) => {
                let cat_key = (None, project_id.clone());
                if !self.catalog.installing_ids.insert(cat_key.clone()) {
                    return Task::none();
                }
                self.catalog.failed_ids.remove(&cat_key);
                self.send_core(CoreCommand::InstallOnlineModpack {
                    platform,
                    project_id,
                    version_id: None,
                    title: Some(title.clone()),
                });
                self.push_toast(ToastKind::Info, format!("Встановлення модпаку «{title}»…"));
                Task::none()
            }
            Message::AccountLoginTabSelected(tab) => {
                self.account_forms.login_tab = tab;
                self.account_forms.auth_error = None;
                Task::none()
            }
            Message::TriggerCharacterMood(mood) => {
                self.anim.mood = mood;
                self.anim.mood_timer = match mood {
                    CharacterMood::Greeting => 3.5,
                    CharacterMood::Celebration => 3.0,
                    _ => 0.0,
                };
                self.wardrobe_ui.animate = true;
                Task::none()
            }
        }
    }

    fn handle_core_event(&mut self, event: CoreEvent) -> Task<Message> {
        match event {
            CoreEvent::CoreReady {
                core_version,
                data_dir,
                ..
            } => {
                self.core_version = core_version;
                self.data_dir_label = data_dir.display().to_string();
                self.data_dir = Some(data_dir);
                self.send_core(CoreCommand::RefreshInstances);
                self.send_core(CoreCommand::RefreshAccounts);
                self.send_core(CoreCommand::RefreshWardrobe);
                self.send_core(CoreCommand::RefreshSocial);
                self.send_core(CoreCommand::RefreshServers);
                self.send_core(CoreCommand::DetectJava);
                self.send_core(CoreCommand::FetchAvailableJavaReleases);
                self.send_core(CoreCommand::DetectSystemTools);
                if self.global_config.auto_check_updates {
                    self.send_core(CoreCommand::CheckForUpdates { manual: false });
                }
                self.versions_loading = true;
                self.send_core(CoreCommand::FetchVersions {
                    force_refresh: false,
                });
            }
            CoreEvent::IntegrationStatus {
                curseforge_configured,
                ..
            } => {
                self.curseforge_configured = curseforge_configured;
                if !curseforge_configured && self.catalog.platform == ContentPlatform::CurseForge {
                    self.catalog.platform = ContentPlatform::Modrinth;
                }
            }
            CoreEvent::GlobalConfigLoaded { config } => {
                let next_theme = ThemeKind::from_config_key(&config.theme);
                let next_bg = BackgroundStyle::from_config_key(&config.background_style);
                if next_theme != self.theme_kind || next_bg != self.background_style {
                    self.theme_kind = next_theme;
                    self.background_style = next_bg;
                    self.backdrop_cache.clear();
                }
                let prev_show_all = self.settings_draft.show_all_java_releases;
                self.animated_wallpaper = config.animated_wallpaper;
                self.rail_pinned = config.rail_pinned;
                self.settings_draft = SettingsDraft::from_config(&config);
                self.settings_draft.show_all_java_releases = prev_show_all;
                self.global_config = *config;
            }
            CoreEvent::VersionsListed {
                versions,
                latest_release,
                ..
            } => {
                self.versions_loading = false;
                self.versions = versions;
                if !latest_release.is_empty() {
                    self.latest_release = Some(latest_release.clone());
                    if let Some(form) = &mut self.create_modal
                        && form.minecraft_version.trim().is_empty()
                    {
                        form.minecraft_version = latest_release;
                    }
                }
            }
            CoreEvent::LoaderVersionsListed { versions, .. } => {
                self.loader_versions = versions;
            }
            CoreEvent::InstancesListed { instances } => {
                self.instances_loaded = true;
                if let Some(sel) = self.selected_instance
                    && !instances.iter().any(|i| i.id == sel)
                {
                    self.selected_instance = None;
                    self.opened_detail = None;
                }
                if self.selected_instance.is_none()
                    && let Some(first) = instances.first()
                {
                    self.selected_instance = Some(first.id);
                    self.send_core(CoreCommand::GetInstanceDetail { id: first.id });
                } else if let Some(sel) = self.selected_instance
                    && self
                        .opened_detail
                        .as_ref()
                        .is_none_or(|d| d.config.id != sel)
                {
                    self.send_core(CoreCommand::GetInstanceDetail { id: sel });
                }
                self.instances = instances;
            }
            CoreEvent::InstanceDetailLoaded {
                config,
                components,
                mods,
                assets,
            } => {
                // Попередньо кешуємо локальні іконки модів, ресурспаків, шейдерів і світів (#8)
                for m in &mods {
                    if let Some(ref ic) = m.icon_path {
                        self.cache_image_path(ic);
                    }
                }
                for a in assets
                    .resourcepacks
                    .iter()
                    .chain(assets.shaderpacks.iter())
                {
                    if let Some(ref ic) = a.icon_path {
                        self.cache_image_path(ic);
                    }
                }
                for w in &assets.worlds {
                    if let Some(ref ic) = w.icon_path {
                        self.cache_image_path(ic);
                    }
                }

                let loaded_id = config.id;
                let preserve_filter = self
                    .opened_detail
                    .as_ref()
                    .filter(|d| d.config.id == loaded_id)
                    .map(|d| d.mod_filter.clone())
                    .unwrap_or_default();
                let mut st = InstanceDetailState::from_loaded(*config, components, mods, assets);
                st.mod_filter = preserve_filter;
                self.opened_detail = Some(st);
                if self.watched_instance != Some(loaded_id) {
                    self.watched_instance = Some(loaded_id);
                    self.send_core(CoreCommand::WatchActiveInstance {
                        instance_id: Some(loaded_id),
                    });
                }
            }
            CoreEvent::JavaListed { installations } => {
                self.java_installs = installations;
                self.java_provisioning.clear();
            }
            CoreEvent::AvailableJavaReleasesLoaded { releases } => {
                self.java_releases = releases;
            }
            CoreEvent::InstanceStateChanged { instance_id, state } => {
                let just_running = matches!(state, InstanceState::Running { .. });
                let is_preparing = matches!(state, InstanceState::Preparing { .. });
                if let Some(inst) = self.instances.iter_mut().find(|i| i.id == instance_id) {
                    inst.state = state;
                }
                if is_preparing {
                    self.anim.launch_ritual_active = true;
                    self.anim.mood = CharacterMood::LaunchReady;
                } else {
                    let any_preparing = self
                        .instances
                        .iter()
                        .any(|i| matches!(i.state, InstanceState::Preparing { .. }));
                    self.anim.launch_ritual_active = any_preparing;
                    if !any_preparing && self.anim.mood == CharacterMood::LaunchReady {
                        self.anim.mood = CharacterMood::Idle;
                    }
                }
                if just_running
                    && (self.global_config.hide_on_launch || self.global_config.low_spec_mode)
                {
                    return window::latest().and_then(|id| window::minimize(id, true));
                }
            }
            CoreEvent::InstanceLogLine {
                instance_id,
                level,
                text,
            } => {
                let buf = self.instance_logs.entry(instance_id).or_default();
                buf.push(LogEntry { level, text });
                if buf.len() > MAX_LOG_LINES {
                    let drop_n = buf.len() - MAX_LOG_LINES;
                    buf.drain(0..drop_n);
                }
            }
            CoreEvent::LanPortDetected { port, .. } => {
                self.social.detected_lan_port = Some(port);
                self.social.host_lan_port = port.to_string();
                let msg = if self.social.active_session_id.is_some() {
                    format!("Виявлено порт гри ({port}) — глобальний P2P-тунель автоматично оновлено!")
                } else {
                    format!("Виявлено порт відкритого світу Minecraft: {port} — можна відкривати друзям у вкладці «Друзі».")
                };
                self.push_toast(ToastKind::Success, msg);
            }
            CoreEvent::LogsUploaded { url, .. } => {
                self.last_mclogs_url = Some(url.clone());
                self.push_toast(ToastKind::Success, format!("Логи на mclo.gs: {url}"));
            }
            CoreEvent::AccountsUpdated { accounts } => {
                let was_submitting = self.account_forms.auth_submitting;
                self.account_forms.auth_submitting = false;
                self.account_forms.auth_error = None;
                if was_submitting {
                    self.account_forms.authlib_password.clear();
                    self.anim.mood = CharacterMood::Celebration;
                    self.anim.mood_timer = 3.2;
                    self.push_toast(ToastKind::Success, "Акаунт успішно додано!");
                }
                self.accounts = accounts;
                self.sync_active_cosmetic_textures();
            }
            CoreEvent::WardrobeLoaded { wardrobe } => {
                self.wardrobe = wardrobe;
                self.sync_active_cosmetic_textures();
            }
            CoreEvent::OnlineSkinsFound { hits } => {
                self.wardrobe_ui.searching = false;
                for h in &hits {
                    if let Some(ref pp) = h.preview_path {
                        self.cache_image_path(pp);
                    }
                    if let Some(ref ap) = h.avatar_path {
                        self.cache_image_path(ap);
                    }
                }
                self.wardrobe_ui.online_hits = hits;
            }
            CoreEvent::ContentSearchResults { hits, total } => {
                self.catalog.loading = false;
                let urls: Vec<String> = hits
                    .iter()
                    .filter_map(|h| h.icon_url.clone())
                    .filter(|u| !self.cached_catalog_icons.contains_key(u))
                    .collect();
                if !urls.is_empty() {
                    self.send_core(CoreCommand::FetchCatalogIcons { urls });
                }
                self.catalog.hits = hits;
                self.catalog.total = total;
            }
            CoreEvent::ContentInstallFinished {
                instance_id,
                project_id,
                success,
                message,
                ..
            } => {
                let cat_key = (instance_id, project_id);
                self.catalog.installing_ids.remove(&cat_key);
                if success {
                    self.catalog.failed_ids.remove(&cat_key);
                    self.catalog.installed_session_ids.insert(cat_key);
                    self.anim.mood = CharacterMood::Celebration;
                    self.anim.mood_timer = 2.8;
                    if let Some(m) = message {
                        self.push_toast(ToastKind::Success, m);
                    }
                } else if let Some(err) = message {
                    self.catalog.failed_ids.insert(cat_key, err);
                }
            }
            CoreEvent::CatalogIconReady { url, path } => {
                if !self.cached_catalog_icons.contains_key(&url)
                    && let Ok(bytes) = std::fs::read(&path)
                {
                    self.cached_catalog_icons
                        .insert(url, image::Handle::from_bytes(bytes));
                }
            }
            CoreEvent::ModLibraryListed { mods } => {
                self.mod_library = mods;
            }
            CoreEvent::ArtifactIntercepted {
                artifact,
                suggested_instances,
            } => {
                self.anim
                    .modal_spring
                    .kick(0.0, 1.0, self.global_config.low_spec_mode);
                let first_inst = suggested_instances.first().map(|s| s.instance_id);
                self.intercepted_modal = Some(InterceptedModalState {
                    artifact: *artifact,
                    suggestions: suggested_instances,
                    selected_instance: first_inst,
                    delete_source: false,
                    remember_dismiss: false,
                });
            }
            CoreEvent::ArtifactApplied { .. } => {
                self.push_toast(ToastKind::Success, "Артефакт застосовано!");
            }
            CoreEvent::LocalIdentityLoaded { friend_code } => {
                self.social.my_friend_code = Some(friend_code);
            }
            CoreEvent::FriendsPresenceUpdated { friends } => {
                self.friends = friends;
            }
            CoreEvent::FriendRequestReceived { display_name, .. } => {
                self.push_toast(
                    ToastKind::Info,
                    format!("Новий запит у друзі від {display_name}! Відкрий вкладку «Друзі», щоб прийняти."),
                );
            }
            CoreEvent::FriendRequestSent {
                display_name,
                delivered_online,
            } => {
                if delivered_online {
                    self.push_toast(
                        ToastKind::Success,
                        format!("Запит у друзі доставлено гравцю {display_name}!"),
                    );
                } else {
                    self.push_toast(
                        ToastKind::Info,
                        format!("Запит для {display_name} збережено — буде доставлено автоматично, щойно друг зайде онлайн."),
                    );
                }
            }
            CoreEvent::WorldHosted { world } => {
                self.social.active_session_id = Some(world.session_id);
                self.push_toast(ToastKind::Success, format!("Світ «{}» відкрито друзям!", world.world_name));
            }
            CoreEvent::HostInviteReady { invite_code, .. } => {
                self.social.active_invite_code = Some(invite_code);
            }
            CoreEvent::WorldHostingStopped { .. } => {
                self.social.active_session_id = None;
                self.social.active_invite_code = None;
                self.push_toast(ToastKind::Info, "Хостинг світу зупинено.");
            }
            CoreEvent::TunnelReady {
                local_port,
                host_name,
            } => {
                self.push_toast(
                    ToastKind::Success,
                    format!("Тунель до «{host_name}» готовий: 127.0.0.1:{local_port}"),
                );
            }
            CoreEvent::HostWorldKnock {
                guest_name,
                world_name,
            } => {
                self.push_toast(
                    ToastKind::Warn,
                    format!(
                        "{guest_name} стукає у світ «{world_name}»! Натисніть Esc → «Відкрити для мережі» (Open to LAN) у Minecraft."
                    ),
                );
            }
            CoreEvent::SyncManifestGenerated { mod_count, .. } => {
                self.push_toast(
                    ToastKind::Success,
                    format!("sync-manifest.json згенеровано ({mod_count} модів)."),
                );
            }
            CoreEvent::CrashReportDetected {
                instance_id,
                diagnosis,
            } => {
                self.push_toast(ToastKind::Error, diagnosis.title.clone());
                self.crash_diagnoses.insert(instance_id, *diagnosis);
                if self.selected_instance == Some(instance_id) {
                    self.instance_tab = InstanceTab::Console;
                }
            }
            CoreEvent::ModUpdatesChecked {
                instance_id,
                updates,
                has_rollback_snapshot,
            } => {
                self.checking_updates = false;
                let count = updates.len();
                self.mod_updates.insert(instance_id, updates);
                self.has_mods_rollback
                    .insert(instance_id, has_rollback_snapshot);
                if count > 0 {
                    self.push_toast(
                        ToastKind::Info,
                        format!("Знайдено оновлень модів: {count}."),
                    );
                } else {
                    self.push_toast(ToastKind::Success, "Усі моди актуальні!");
                }
            }
            CoreEvent::SyncPlanReady { plan } => {
                self.anim
                    .modal_spring
                    .kick(0.0, 1.0, self.global_config.low_spec_mode);
                if self.social.pending_join_after_sync.is_some() {
                    self.push_toast(
                        ToastKind::Warn,
                        "Моди відрізняються від світу друга — підтвердіть синхронізацію перед входом!",
                    );
                }
                self.social.sync_plan_modal = Some(*plan);
            }
            CoreEvent::SyncCompleted { instance_id } => {
                self.push_toast(ToastKind::Success, "Моди синхронізовано!");
                self.send_core(CoreCommand::GetInstanceDetail { id: instance_id });
                if let Some((friend, session_id, inst_id)) =
                    self.social.pending_join_after_sync.take()
                {
                    self.send_core(CoreCommand::JoinFriendWorld {
                        friend,
                        session_id,
                        instance_id: Some(inst_id),
                    });
                    self.push_toast(
                        ToastKind::Info,
                        "Моди готові — підключення до світу друга…",
                    );
                }
            }
            CoreEvent::ServersListed { servers } => {
                if self.servers_ui.selected_server.is_none() {
                    self.servers_ui.selected_server = servers.first().map(|s| s.id);
                }
                self.servers = servers;
            }
            CoreEvent::ServerStateChanged { server_id, state } => {
                self.server_states.insert(server_id, state);
            }
            CoreEvent::ServerStatsUpdated { server_id, stats } => {
                self.server_stats.insert(server_id, stats);
            }
            CoreEvent::ServerLogLine {
                server_id,
                level,
                text,
            } => {
                let buf = self.server_logs.entry(server_id).or_default();
                buf.push(LogEntry { level, text });
                if buf.len() > MAX_LOG_LINES {
                    let drop_n = buf.len() - MAX_LOG_LINES;
                    buf.drain(0..drop_n);
                }
            }
            CoreEvent::TaskStarted {
                task_id,
                title,
                instance_id,
            } => {
                self.active_tasks.push(ActiveTask {
                    task_id,
                    title,
                    instance_id,
                    stage: launcher_core::model::TaskStage::Queued,
                    bytes_done: 0,
                    bytes_total: None,
                    display_progress: 0.0,
                });
            }
            CoreEvent::TaskProgress {
                task_id,
                stage,
                bytes_done,
                bytes_total,
            } => {
                if let Some(t) = self.active_tasks.iter_mut().find(|t| t.task_id == task_id) {
                    t.stage = stage;
                    t.bytes_done = bytes_done;
                    t.bytes_total = bytes_total;
                }
            }
            CoreEvent::TaskFinished { task_id, outcome } => {
                let was_java = self
                    .active_tasks
                    .iter()
                    .find(|t| t.task_id == task_id)
                    .is_some_and(|t| t.title.contains("Java"));
                let was_mh = self
                    .active_tasks
                    .iter()
                    .find(|t| t.task_id == task_id)
                    .is_some_and(|t| t.title.contains("MangoHud"));
                let was_gm = self
                    .active_tasks
                    .iter()
                    .find(|t| t.task_id == task_id)
                    .is_some_and(|t| t.title.contains("GameMode"));
                self.active_tasks.retain(|t| t.task_id != task_id);
                if was_java {
                    self.java_provisioning.clear();
                }
                if was_mh {
                    self.installing_mangohud = false;
                }
                if was_gm {
                    self.installing_gamemode = false;
                }
                match outcome {
                    TaskOutcome::Succeeded => {
                        self.push_toast(ToastKind::Success, "Готово.");
                    }
                    TaskOutcome::Cancelled => {
                        self.push_toast(ToastKind::Warn, "Скасовано.");
                    }
                    TaskOutcome::Failed { message } => {
                        self.push_toast(ToastKind::Error, message);
                    }
                }
            }
            CoreEvent::SystemToolsDetected { status } => {
                self.system_tools = status;
                self.installing_mangohud = false;
                self.installing_gamemode = false;
            }
            CoreEvent::OptimizationPackInstalled {
                installed,
                already_present,
                unavailable,
                ..
            } => {
                self.installing_opt_pack = false;
                let (toast_kind, msg) = if !installed.is_empty() {
                    (
                        ToastKind::Success,
                        format!(
                            "Оптимізація FPS готова: встановлено {} ({})",
                            installed.len(),
                            installed.join(", ")
                        ),
                    )
                } else if already_present > 0 {
                    (
                        ToastKind::Success,
                        "Усі доступні оптимізаційні моди вже встановлені в цій збірці.".to_owned(),
                    )
                } else if unavailable > 0 {
                    (
                        ToastKind::Warn,
                        "Для цієї версії Minecraft і лоадера оптимізаційні моди на Modrinth ще недоступні.".to_owned(),
                    )
                } else {
                    (ToastKind::Info, "Пакет оптимізації оброблено.".to_owned())
                };
                self.push_toast(toast_kind, msg);
            }
            CoreEvent::UpdateAvailable { info } => {
                self.checking_app_update = false;
                let ver = info.latest_version.clone();
                self.available_update = Some(*info);
                self.push_toast(
                    ToastKind::Info,
                    format!("Доступне оновлення EXMLauncher v{ver}! Натисни «Оновити» у верхній панелі."),
                );
            }
            CoreEvent::UpdateUpToDate { current_version } => {
                self.checking_app_update = false;
                self.push_toast(
                    ToastKind::Success,
                    format!("У вас найновіша версія EXMLauncher (v{current_version})."),
                );
            }
            CoreEvent::UpdateInstalled { outcome, version } => {
                self.installing_app_update = false;
                self.available_update = None;
                match outcome {
                    launcher_core::updater::UpdateApplyOutcome::Restarting(exe_path) => {
                        let _ = std::process::Command::new(&exe_path).spawn();
                        self.push_toast(
                            ToastKind::Success,
                            format!("Оновлено до v{version} — перезапуск…"),
                        );
                        self.send_core(CoreCommand::Shutdown);
                        return window::latest().and_then(window::close);
                    }
                    launcher_core::updater::UpdateApplyOutcome::InstallerLaunched(_) => {
                        self.push_toast(
                            ToastKind::Success,
                            format!("Запущено інсталятор v{version} — закриття лаунчера…"),
                        );
                        self.send_core(CoreCommand::Shutdown);
                        return window::latest().and_then(window::close);
                    }
                    launcher_core::updater::UpdateApplyOutcome::DownloadedPackage(pkg_path) => {
                        let _ = open::that(&pkg_path);
                        self.push_toast(
                            ToastKind::Success,
                            format!("Пакет v{version} завантажено й перевірено: {}", pkg_path.display()),
                        );
                    }
                }
            }
            CoreEvent::ErrorOccurred {
                message,
                recoverable_hint,
                ..
            } => {
                self.versions_loading = false;
                self.catalog.loading = false;
                self.installing_opt_pack = false;
                self.installing_mangohud = false;
                self.installing_gamemode = false;
                self.checking_app_update = false;
                self.installing_app_update = false;
                self.anim.launch_ritual_active = false;
                self.social.pending_join_after_sync = None;
                let msg = match recoverable_hint {
                    Some(h) => format!("{message} · {h}"),
                    None => message,
                };
                if self.account_forms.auth_submitting {
                    self.account_forms.auth_submitting = false;
                    self.account_forms.auth_error = Some(msg.clone());
                }
                self.push_toast(ToastKind::Error, msg);
            }
            _ => {}
        }
        Task::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let p = ThemePalette::for_kind(self.theme_kind);

        let titlebar = self.view_titlebar(p);
        let rail_island_pad = Padding {
            top: 8.0,
            right: 0.0,
            bottom: 12.0,
            left: 10.0,
        };
        let rail_slot: Element<'_, Message> = if self.rail_pinned {
            container(self.view_hybrid_rail(p, true))
                .padding(rail_island_pad)
                .height(Length::Fill)
                .into()
        } else if self.rail_hovered {
            container(space::horizontal())
                .width(RAIL_WIDTH + 10.0)
                .height(Length::Fill)
                .into()
        } else {
            container(
                mouse_area(self.view_hybrid_rail(p, false))
                    .on_enter(Message::RailHovered(true)),
            )
            .padding(rail_island_pad)
            .height(Length::Fill)
            .into()
        };
        let top_bar = self.view_clean_topbar(p);
        let main_content = self.view_active_section(p);
        let enter_offset = if self.global_config.low_spec_mode {
            0.0
        } else {
            ((1.0 - self.anim.section_spring.value).max(0.0) * 16.0).min(24.0)
        };
        let animated_section = container(main_content)
            .padding(Padding {
                top: enter_offset,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            })
            .width(Length::Fill)
            .height(Length::Fill);

        let workspace_col = column![top_bar, animated_section]
            .spacing(12)
            .padding(Padding {
                top: 10.0,
                right: 20.0,
                bottom: 16.0,
                left: 18.0,
            })
            .width(Length::Fill)
            .height(Length::Fill);

        let body = row![rail_slot, workspace_col]
            .width(Length::Fill)
            .height(Length::Fill);

        let shell = column![titlebar, body]
            .width(Length::Fill)
            .height(Length::Fill);

        let launch_boost = if self.global_config.low_spec_mode {
            0.0
        } else {
            self.anim.launch_ritual_spring.value.clamp(0.0, 1.0)
        };

        // Цілісний фон (кешований арт-фон теми або безшовний градієнт + живі частинки + ритуал запуску)
        let mut layers = stack![
            theme_backdrop(
                &self.backdrop_cache,
                self.theme_kind,
                self.background_style,
                self.animated_wallpaper && !self.global_config.low_spec_mode,
                self.anim_time,
                launch_boost,
                p,
            ),
            shell
        ];

        // Оверлейне розширення лівої панелі при наведенні (коли не закріплена)
        if !self.rail_pinned && self.rail_hovered {
            let expanded = mouse_area(self.view_hybrid_rail(p, true))
                .on_exit(Message::RailHovered(false));
            layers = layers.push(
                container(expanded)
                    .padding(Padding {
                        top: TITLEBAR_HEIGHT + 8.0,
                        right: 0.0,
                        bottom: 12.0,
                        left: 10.0,
                    })
                    .width(Length::Fill)
                    .height(Length::Fill),
            );
        }

        if !self.toasts.is_empty() {
            layers = layers.push(views::modals::view_toasts(
                p,
                &self.toasts,
                !self.global_config.low_spec_mode,
            ));
        }

        if self.file_drag_hovering {
            layers = layers.push(
                container(
                    container(
                        column![
                            icon(Icon::Upload, 32.0, p.accent_solid),
                            text("Відпустіть файл для встановлення або імпорту")
                                .font(fonts::UI_SEMIBOLD)
                                .size(17)
                                .color(p.text_primary),
                            text("Підтримуються .jar моди, .mrpack, CurseForge .zip, ресурспаки та шейдери")
                                .font(fonts::UI_REGULAR)
                                .size(12.5)
                                .color(p.text_secondary),
                        ]
                        .spacing(8)
                        .align_x(Alignment::Center),
                    )
                    .padding([28, 42])
                    .style(theme::modal_card_style(p)),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(theme::modal_backdrop_style()),
            );
        }

        let active_modal: Option<Element<'_, Message>> = if let Some(form) = &self.create_modal {
            Some(views::modals::view_create_modal(self, p, form))
        } else if let Some(modal) = &self.intercepted_modal {
            Some(views::modals::view_interceptor_modal(p, modal))
        } else if let Some(dup) = &self.duplicate_modal {
            Some(views::modals::view_duplicate_modal(p, dup))
        } else if let Some(plan) = &self.social.sync_plan_modal {
            Some(views::modals::view_mod_sync_modal(p, plan))
        } else if let Some((id, name)) = &self.confirm_delete {
            Some(views::modals::view_confirm_delete_modal(p, *id, name))
        } else {
            None
        };
        if let Some(modal_el) = active_modal {
            let modal_rise = if self.global_config.low_spec_mode {
                0.0
            } else {
                ((1.0 - self.anim.modal_spring.value).max(0.0) * 24.0).min(32.0)
            };
            layers = layers.push(
                container(modal_el)
                    .padding(Padding {
                        top: modal_rise,
                        right: 0.0,
                        bottom: 0.0,
                        left: 0.0,
                    })
                    .width(Length::Fill)
                    .height(Length::Fill),
            );
        }

        layers.into()
    }

    fn view_titlebar(&self, p: ThemePalette) -> Element<'_, Message> {
        let drag_region = mouse_area(
            row![
                container(icon(Icon::Puzzle, 13.0, p.text_inverse))
                    .width(20)
                    .height(20)
                    .center_x(20)
                    .center_y(20)
                    .style(theme::emblem_style(p.accent_top, p.accent_bot, p.accent_top)),
                text("EXMLauncher")
                    .font(fonts::UI_SEMIBOLD)
                    .size(12.5)
                    .color(p.text_primary),
                with_tooltip(
                    status_dot(
                        if self.global_config.interceptor_enabled {
                            p.success
                        } else {
                            p.text_dim
                        },
                        6.5
                    ),
                    if self.global_config.interceptor_enabled {
                        "Smart Download Watcher активний"
                    } else {
                        "Smart Download Watcher вимкнений"
                    },
                    iced::widget::tooltip::Position::Bottom,
                    p,
                ),
                space::horizontal(),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .on_press(Message::DragWindow);

        let win_controls = row![
            with_tooltip(
                button(
                    container(icon(Icon::Minimize, 13.0, p.text_secondary))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(32)
                .height(24)
                .style(theme::titlebar_button_style(p, false))
                .on_press(Message::MinimizeWindow),
                "Згорнути",
                iced::widget::tooltip::Position::Bottom,
                p,
            ),
            with_tooltip(
                button(
                    container(icon(Icon::Maximize, 12.0, p.text_secondary))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(32)
                .height(24)
                .style(theme::titlebar_button_style(p, false))
                .on_press(Message::ToggleMaximizeWindow),
                "На весь екран",
                iced::widget::tooltip::Position::Bottom,
                p,
            ),
            with_tooltip(
                button(
                    container(icon(Icon::Close, 13.0, p.text_secondary))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(32)
                .height(24)
                .style(theme::titlebar_button_style(p, true))
                .on_press(Message::CloseWindow),
                "Закрити",
                iced::widget::tooltip::Position::Bottom,
                p,
            ),
        ]
        .spacing(2)
        .align_y(Alignment::Center);

        container(
            row![drag_region, win_controls]
                .spacing(6)
                .align_y(Alignment::Center)
                .padding(Padding::from([0, 10]))
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(TITLEBAR_HEIGHT)
        .style(theme::titlebar_style(p))
        .into()
    }

    /// Гібридний лівий Rail (`60 px` згорнутий / `216 px` оверлей при наведенні).
    fn view_hybrid_rail(&self, p: ThemePalette, expanded: bool) -> Element<'_, Message> {
        let mut nav_col = column![].spacing(5).align_x(if expanded {
            Alignment::Start
        } else {
            Alignment::Center
        });
        for sec in Section::RAIL_NAV {
            let active = self.section == sec;
            let ic_col = if active {
                p.accent_solid
            } else {
                p.text_secondary
            };
            let btn: Element<'_, Message> = if expanded {
                button(
                    container(
                        row![
                            container(icon(sec.icon(), 18.0, ic_col))
                                .width(24)
                                .height(24)
                                .center_x(24)
                                .center_y(24),
                            text(sec.label())
                                .font(if active {
                                    fonts::UI_SEMIBOLD
                                } else {
                                    fonts::UI_REGULAR
                                })
                                .size(13)
                                .wrapping(text::Wrapping::None)
                                .color(if active { p.text_primary } else { p.text_secondary }),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_y(iced::alignment::Vertical::Center),
                )
                .width(Length::Fill)
                .height(38)
                .padding([0, 10])
                .style(theme::rail_nav_button_style(p, active))
                .on_press(Message::SelectSection(sec))
                .into()
            } else {
                button(
                    container(icon(sec.icon(), 18.0, ic_col))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(40)
                .height(40)
                .style(theme::rail_nav_button_style(p, active))
                .on_press(Message::SelectSection(sec))
                .into()
            };
            nav_col = nav_col.push(btn);
        }

        let mut inst_col = column![].spacing(7).align_x(if expanded {
            Alignment::Start
        } else {
            Alignment::Center
        });
        for inst in &self.instances {
            let selected = self.section == Section::Home && self.selected_instance == Some(inst.id);
            let (c0, c1) = loader_emblem_colors(inst.loader.as_ref().map(|(k, _)| *k), p);
            let tile_badge = container(
                text(instance_monogram(&inst.name))
                    .font(fonts::UI_SEMIBOLD)
                    .size(12.5)
                    .color(hex_white()),
            )
            .width(34)
            .height(34)
            .center_x(34)
            .center_y(34)
            .style(theme::emblem_style(c0, c1, if selected { p.accent_solid } else { c0 }));

            let item: Element<'_, Message> = if expanded {
                button(
                    container(
                        row![
                            tile_badge,
                            column![
                                text(&inst.name)
                                    .font(if selected {
                                        fonts::UI_SEMIBOLD
                                    } else {
                                        fonts::UI_REGULAR
                                    })
                                    .size(12.5)
                                    .wrapping(text::Wrapping::None)
                                    .color(p.text_primary),
                                text(format!("MC {}", inst.minecraft_version))
                                    .font(fonts::MONO)
                                    .size(10)
                                    .wrapping(text::Wrapping::None)
                                    .color(p.text_dim),
                            ]
                            .spacing(1),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .align_y(iced::alignment::Vertical::Center),
                )
                .width(Length::Fill)
                .padding([5, 6])
                .style(theme::rail_nav_button_style(p, selected))
                .on_press(Message::SelectInstance(inst.id))
                .into()
            } else {
                button(
                    text(instance_monogram(&inst.name))
                        .font(fonts::UI_SEMIBOLD)
                        .size(13.5)
                        .center(),
                )
                .width(40)
                .height(40)
                .style(theme::dock_tile_style(p, c0, c1, selected))
                .on_press(Message::SelectInstance(inst.id))
                .into()
            };
            inst_col = inst_col.push(item);
        }

        let add_btn: Element<'_, Message> = if expanded {
            button(
                row![
                    container(icon(Icon::Plus, 17.0, p.text_secondary))
                        .width(34)
                        .height(34)
                        .center_x(34)
                        .center_y(34),
                    text("Новий інстанс")
                        .font(fonts::UI_REGULAR)
                        .size(12.5)
                        .color(p.text_secondary),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([4, 6])
            .style(theme::ghost_button_style(p))
            .on_press(Message::OpenCreateModal)
            .into()
        } else {
            button(
                container(icon(Icon::Plus, 18.0, p.text_secondary))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(40)
            .height(40)
            .style(theme::glass_icon_button_style(p))
            .on_press(Message::OpenCreateModal)
            .into()
        };
        inst_col = inst_col.push(add_btn);

        let settings_active = self.section == Section::Settings;
        let theme_btn: Element<'_, Message> = if expanded {
            button(
                container(
                    row![
                        container(icon(Icon::Palette, 16.5, p.text_secondary))
                            .width(24)
                            .height(24)
                            .center_x(24)
                            .center_y(24),
                        text(format!("Тема: {}", self.theme_kind.label()))
                            .font(fonts::UI_REGULAR)
                            .size(12.5)
                            .wrapping(text::Wrapping::None)
                            .color(p.text_secondary),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(iced::alignment::Vertical::Center),
            )
            .width(Length::Fill)
            .height(34)
            .padding([0, 10])
            .style(theme::ghost_button_style(p))
            .on_press(Message::CycleTheme)
            .into()
        } else {
            button(
                container(icon(Icon::Palette, 16.5, p.text_secondary))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(38)
            .height(34)
            .style(theme::ghost_button_style(p))
            .on_press(Message::CycleTheme)
            .into()
        };

        let settings_btn: Element<'_, Message> = if expanded {
            button(
                container(
                    row![
                        container(icon(
                            Icon::Settings,
                            17.5,
                            if settings_active {
                                p.accent_solid
                            } else {
                                p.text_secondary
                            },
                        ))
                        .width(24)
                        .height(24)
                        .center_x(24)
                        .center_y(24),
                        text("Налаштування")
                            .font(if settings_active {
                                fonts::UI_SEMIBOLD
                            } else {
                                fonts::UI_REGULAR
                            })
                            .size(12.5)
                            .wrapping(text::Wrapping::None)
                            .color(if settings_active {
                                p.text_primary
                            } else {
                                p.text_secondary
                            }),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(iced::alignment::Vertical::Center),
            )
            .width(Length::Fill)
            .height(38)
            .padding([0, 10])
            .style(theme::rail_nav_button_style(p, settings_active))
            .on_press(Message::SelectSection(Section::Settings))
            .into()
        } else {
            button(
                container(icon(
                    Icon::Settings,
                    17.5,
                    if settings_active {
                        p.accent_solid
                    } else {
                        p.text_secondary
                    },
                ))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
            )
            .width(40)
            .height(38)
            .style(theme::rail_nav_button_style(p, settings_active))
            .on_press(Message::SelectSection(Section::Settings))
            .into()
        };

        let pin_btn: Element<'_, Message> = if expanded {
            button(
                container(
                    row![
                        container(icon(
                            Icon::Layers,
                            15.5,
                            if self.rail_pinned {
                                p.accent_solid
                            } else {
                                p.text_secondary
                            },
                        ))
                        .width(24)
                        .height(24)
                        .center_x(24)
                        .center_y(24),
                        text(if self.rail_pinned {
                            "Відкріпити панель"
                        } else {
                            "Закріпити панель"
                        })
                        .font(if self.rail_pinned {
                            fonts::UI_SEMIBOLD
                        } else {
                            fonts::UI_REGULAR
                        })
                        .size(12.0)
                        .wrapping(text::Wrapping::None)
                        .color(if self.rail_pinned {
                            p.accent_solid
                        } else {
                            p.text_secondary
                        }),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(iced::alignment::Vertical::Center),
            )
            .width(Length::Fill)
            .height(34)
            .padding([0, 10])
            .style(theme::rail_nav_button_style(p, self.rail_pinned))
            .on_press(Message::ToggleRailPinned)
            .into()
        } else {
            button(
                container(icon(
                    Icon::Layers,
                    15.5,
                    if self.rail_pinned {
                        p.accent_solid
                    } else {
                        p.text_secondary
                    },
                ))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
            )
            .width(38)
            .height(34)
            .style(theme::ghost_button_style(p))
            .on_press(Message::ToggleRailPinned)
            .into()
        };

        let bottom_tools = column![
            hairline(p),
            pin_btn,
            theme_btn,
            settings_btn,
            text(if expanded {
                format!("EXMLauncher v{}", self.core_version)
            } else {
                format!("v{}", self.core_version)
            })
            .font(fonts::MONO)
            .size(9.5)
            .color(p.text_dim),
        ]
        .spacing(6)
        .align_x(if expanded {
            Alignment::Start
        } else {
            Alignment::Center
        });

        let rail_content = column![
            nav_col,
            container(hairline(p)).padding([2, 4]),
            scrollable(inst_col)
                .height(Length::Fill)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(0).scroller_width(0),
                )),
            bottom_tools,
        ]
        .spacing(10)
        .padding([12, 8])
        .align_x(if expanded {
            Alignment::Start
        } else {
            Alignment::Center
        })
        .height(Length::Fill);

        if expanded {
            let style = if self.rail_pinned {
                container(rail_content)
                    .width(216.0)
                    .height(Length::Fill)
                    .clip(true)
                    .style(theme::rail_island_pinned_style(p))
            } else {
                container(rail_content)
                    .width(220.0)
                    .height(Length::Fill)
                    .clip(true)
                    .style(theme::rail_overlay_style(p))
            };
            style.into()
        } else {
            container(rail_content)
                .width(RAIL_WIDTH)
                .height(Length::Fill)
                .style(theme::rail_style(p))
                .into()
        }
    }

    /// Чистий верхній бар без дублювання навігації:
    /// ліворуч — контекстний заголовок поточного розділу, праворуч — пошук `Ctrl+K` та картка акаунта.
    fn view_clean_topbar(&self, p: ThemePalette) -> Element<'_, Message> {
        let context_crumb = row![
            icon(self.section.icon(), 15.0, p.accent_solid),
            text(self.section.label())
                .font(fonts::UI_SEMIBOLD)
                .size(13.5)
                .color(p.text_primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let search_box = container(
            row![
                icon(Icon::Search, 14.0, p.text_dim),
                text_input("Пошук модів…", &self.global_search)
                    .id(self.search_input_id.clone())
                    .font(fonts::UI_REGULAR)
                    .size(12.5)
                    .padding([6, 4])
                    .width(185)
                    .style(theme::input_style(p))
                    .on_input(Message::GlobalSearchChanged)
                    .on_submit(Message::GlobalSearchSubmit),
                container(
                    text("Ctrl+K")
                        .font(fonts::MONO)
                        .size(10)
                        .color(p.text_dim),
                )
                .padding([2, 6])
                .style(theme::subtle_row_style(p)),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        )
        .padding([3, 8])
        .style(theme::top_bar_chip_style(p));

        let account_pill: Element<'_, Message> = match self.active_account() {
            Some(acc) => {
                let kind_sub = match &acc.kind {
                    AccountKind::AuthlibInjector { server_name, .. } => server_name.as_str(),
                    AccountKind::Offline => "Офлайн",
                    AccountKind::Microsoft { .. } => "Застарілий",
                };
                let avatar_el: Element<'_, Message> = if let Some(ref ap) = acc.avatar_path
                    && let Some(handle) = self.cached_avatar(ap)
                {
                    container(
                        image(handle)
                            .width(28)
                            .height(28)
                            .content_fit(ContentFit::Cover),
                    )
                    .width(28)
                    .height(28)
                    .clip(true)
                    .style(theme::console_box_style(p))
                    .into()
                } else {
                    container(
                        text(instance_monogram(&acc.username))
                            .font(fonts::MONO)
                            .size(11)
                            .color(p.text_inverse),
                    )
                    .width(28)
                    .height(28)
                    .center_x(28)
                    .center_y(28)
                    .style(theme::emblem_style(p.accent_top, p.accent_bot, p.accent_top))
                    .into()
                };

                button(
                    row![
                        avatar_el,
                        column![
                            text(&acc.username)
                                .font(fonts::UI_SEMIBOLD)
                                .size(12.5)
                                .color(p.text_primary),
                            text(kind_sub)
                                .font(fonts::UI_REGULAR)
                                .size(10)
                                .color(p.text_secondary),
                        ]
                        .spacing(1),
                    ]
                    .spacing(9)
                    .align_y(Alignment::Center),
                )
                .padding([5, 11])
                .style(theme::secondary_button_style(p))
                .on_press(Message::SelectSection(Section::Accounts))
                .into()
            }
            None => button(
                row![
                    icon(Icon::User, 14.0, p.warn),
                    text("Увійти")
                        .font(fonts::UI_SEMIBOLD)
                        .size(12.5)
                        .color(p.warn),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([8, 14])
            .style(theme::secondary_button_style(p))
            .on_press(Message::SelectSection(Section::Accounts))
            .into(),
        };

        let mut top_row = row![context_crumb, space::horizontal()]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        if let Some(ref upd) = self.available_update {
            let upd_btn = button(
                row![
                    icon(Icon::Download, 13.0, p.text_inverse),
                    text(if self.installing_app_update {
                        "Оновлення…".to_owned()
                    } else {
                        format!("Оновити до v{}", upd.latest_version)
                    })
                    .font(fonts::UI_SEMIBOLD)
                    .size(12)
                    .color(p.text_inverse),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .style(theme::play_button_style(p));
            let upd_btn = if !self.installing_app_update {
                upd_btn.on_press(Message::InstallAppUpdate)
            } else {
                upd_btn
            };
            top_row = top_row.push(upd_btn);
        }

        top_row.push(search_box).push(account_pill).into()
    }

    fn view_active_section(&self, p: ThemePalette) -> Element<'_, Message> {
        match self.section {
            Section::Home => views::home::view_home(self, p),
            Section::Catalog => views::catalog::view_catalog(self, p),
            Section::ModLibrary => views::catalog::view_mod_library(self, p),
            Section::Friends => views::social::view_friends(self, p),
            Section::Servers => views::servers::view_servers(self, p),
            Section::Accounts => views::accounts::view_accounts(self, p),
            Section::Settings => views::settings::view_settings(self, p),
        }
    }
}

fn hex_white() -> iced::Color {
    theme::hex(0xFFFFFF)
}

fn non_empty_opt(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_owned())
    }
}
