//! Обробник асинхронних подій ядра [`CoreEvent`] (`App::handle_core_event`).

use iced::widget::image;
use iced::{Task, window};

use exm_core::model::{ContentPlatform, InstanceState, TaskOutcome};
use exm_core::{CoreCommand, CoreEvent};

use crate::design::theme::{BackgroundStyle, ThemeKind};
use crate::state::{
    ActiveTask, CharacterMood, InstanceDetailState, InstanceTab, InterceptedModalState, LogEntry,
    Message, SettingsDraft, ToastKind,
};

use super::{App, MAX_LOG_LINES};

impl App {
    pub(super) fn handle_core_event(&mut self, event: CoreEvent) -> Task<Message> {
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
                self.send_core(CoreCommand::GetFeedbackStatus);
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
                let current_version = env!("CARGO_PKG_VERSION");
                if config.last_seen_version.as_deref() != Some(current_version) {
                    self.whats_new_modal = Some(current_version.to_owned());
                }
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
                if just_running {
                    // #15 IdleMemoryPolicy: звільняємо декодовані кеші, доки гра запущена (перезавантажуються ліниво).
                    self.trim_idle_caches();
                    if self.global_config.hide_on_launch || self.global_config.low_spec_mode {
                        return window::latest().and_then(|id| window::minimize(id, true));
                    }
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
                    stage: exm_core::model::TaskStage::Queued,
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
                    exm_core::model::UpdateApplyOutcome::Restarting(exe_path) => {
                        let _ = std::process::Command::new(&exe_path).spawn();
                        self.push_toast(
                            ToastKind::Success,
                            format!("Оновлено до v{version} — перезапуск…"),
                        );
                        self.send_core(CoreCommand::Shutdown);
                        return window::latest().and_then(window::close);
                    }
                    exm_core::model::UpdateApplyOutcome::InstallerLaunched(_) => {
                        self.push_toast(
                            ToastKind::Success,
                            format!("Запущено інсталятор v{version} — закриття лаунчера…"),
                        );
                        self.send_core(CoreCommand::Shutdown);
                        return window::latest().and_then(window::close);
                    }
                    exm_core::model::UpdateApplyOutcome::DownloadedPackage(pkg_path) => {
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
                self.catalog.cart_planning = false;
                self.catalog.synergy_loading = false;
                self.installing_opt_pack = false;
                self.installing_mangohud = false;
                self.installing_gamemode = false;
                self.checking_app_update = false;
                self.installing_app_update = false;
                self.passport_ui.busy = false;
                self.anim.launch_ritual_active = false;
                self.social.pending_join_after_sync = None;
                let msg = match recoverable_hint {
                    Some(h) => format!("{message} · {h}"),
                    None => message,
                };
                if self.passport_ui.inspected.is_some() || self.passport_ui.status.is_none() {
                    // За потреби відображаємо людський текст помилки й у картці .exmpass
                    if msg.to_ascii_lowercase().contains("парол")
                        || msg.to_ascii_lowercase().contains("exmpass")
                        || msg.to_ascii_lowercase().contains("паспорт")
                    {
                        self.passport_ui.error = Some(msg.clone());
                    }
                }
                if self.account_forms.auth_submitting {
                    self.account_forms.auth_submitting = false;
                    self.account_forms.auth_error = Some(msg.clone());
                }
                self.push_toast(ToastKind::Error, msg);
            }
            CoreEvent::FeedbackStatus { active, detail } => {
                self.feedback_active = active;
                self.feedback_detail = detail;
            }
            CoreEvent::FeedbackSubmitted { id } => {
                self.feedback_modal = None;
                self.push_toast(
                    ToastKind::Success,
                    format!("Дякуємо! Відгук надіслано (#{id})."),
                );
            }
            CoreEvent::FeedbackFailed { reason } => {
                if let Some(m) = &mut self.feedback_modal {
                    m.sending = false;
                    m.error = Some(reason.clone());
                }
                self.push_toast(
                    ToastKind::Error,
                    format!("Не вдалося надіслати відгук: {reason}"),
                );
            }
            CoreEvent::BatchInstallPlanReady { plan } => {
                self.catalog.cart_planning = false;
                self.catalog.cart_plan_modal = Some(*plan);
            }
            CoreEvent::BatchInstallCompleted {
                instance_id,
                installed_count,
            } => {
                self.catalog.cart_plan_modal = None;
                self.catalog.cart.clear();
                self.send_core(CoreCommand::GetInstanceDetail { id: instance_id });
                self.push_toast(
                    ToastKind::Success,
                    format!("Збірку встановлено: {installed_count} файлів."),
                );
            }
            CoreEvent::OptimizationPlanReady { instance_id, plan } => {
                self.installing_opt_pack = false;
                self.opt_profile = plan.profile;
                self.opt_plan_modal = Some((instance_id, *plan));
            }
            CoreEvent::OptimizationBackupRestored {
                instance_id,
                restored_files,
            } => {
                self.opt_plan_modal = None;
                self.send_core(CoreCommand::GetInstanceDetail { id: instance_id });
                self.push_toast(
                    ToastKind::Success,
                    format!("Відновлено конфігів із .opt-backup/: {restored_files}"),
                );
            }
            CoreEvent::ModSynergiesFound { suggestions, .. } => {
                self.catalog.synergy_loading = false;
                if let Some((title, _)) = self.catalog.synergy_modal.take() {
                    self.catalog.synergy_modal = Some((title, suggestions));
                } else if !suggestions.is_empty() {
                    self.catalog.synergy_modal = Some(("Рекомендації".to_owned(), suggestions));
                }
            }
            CoreEvent::ArtifactVerificationReady { info } => {
                self.artifact_verifications.insert(info.artifact_id, info);
            }
            CoreEvent::InstanceKeybindsScanned {
                instance_id,
                report,
            } => {
                let msg = if report.has_conflicts() {
                    format!(
                        "Знайдено конфліктів клавіш: {} (із {} прив'язок).",
                        report.conflicts.len(),
                        report.total_bindings
                    )
                } else {
                    format!(
                        "Конфліктів клавіш не знайдено ({} прив'язок).",
                        report.total_bindings
                    )
                };
                let kind = if report.has_conflicts() {
                    ToastKind::Warn
                } else {
                    ToastKind::Success
                };
                self.keybind_reports.insert(instance_id, report);
                self.push_toast(kind, msg);
            }
            CoreEvent::WorldSnapshotsListed {
                instance_id,
                snapshots,
            } => {
                let entry = self.world_backups.entry(instance_id).or_default();
                entry.snapshots = snapshots;
            }
            CoreEvent::WorldSnapshotCreated {
                instance_id,
                snapshot,
            } => {
                let entry = self.world_backups.entry(instance_id).or_default();
                let world_name = snapshot.world_name.clone();
                let new_kb = snapshot.new_blob_bytes / 1024;
                entry.expanded_world = Some(world_name.clone());
                entry.snapshots.insert(0, snapshot);
                self.push_toast(
                    ToastKind::Success,
                    format!("Знімок «{world_name}» створено (+{new_kb} КіБ нових блобів)."),
                );
            }
            CoreEvent::WorldSnapshotRestored { snapshot, .. } => {
                self.push_toast(
                    ToastKind::Success,
                    format!("Світ «{}» відновлено зі знімка.", snapshot.world_name),
                );
            }
            CoreEvent::PassportExported { dest, manifest } => {
                self.passport_ui.busy = false;
                self.passport_ui.error = None;
                let msg = format!(
                    "Паспорт експортовано ({} файлів): {}",
                    manifest.files.len(),
                    dest.display()
                );
                self.passport_ui.status = Some(msg.clone());
                self.push_toast(ToastKind::Success, msg);
            }
            CoreEvent::PassportInspected { path, manifest } => {
                self.passport_ui.busy = false;
                self.passport_ui.error = None;
                self.passport_ui.status = None;
                self.passport_ui.overwrite_identity = false;
                self.passport_ui.import_password.clear();
                self.passport_ui.inspected = Some((path, manifest));
            }
            CoreEvent::PassportImported { report } => {
                self.passport_ui.busy = false;
                self.passport_ui.error = None;
                self.passport_ui.inspected = None;
                self.passport_ui.import_password.clear();
                let msg = format!(
                    "Імпортовано {} файлів (інстансів: {}).",
                    report.imported_files,
                    report.instance_ids.len()
                );
                self.passport_ui.status = Some(msg.clone());
                self.push_toast(ToastKind::Success, msg);
                self.send_core(CoreCommand::RefreshInstances);
                self.send_core(CoreCommand::RefreshWardrobe);
                self.send_core(CoreCommand::RefreshSocial);
            }
            _ => {}
        }
        Task::none()
    }

}
