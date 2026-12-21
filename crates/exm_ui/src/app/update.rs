//! Обробник UI-повідомлень [`Message`] (`App::update`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::widget::operation;
use iced::{Task, clipboard, window};

use exm_core::contract::{CreateInstanceRequest, QuickPlay};
use exm_core::model::{
    ComponentList, ComponentSpec, ContentPlatform, LoaderKind, MemorySettings, SkinModel,
};
use exm_core::CoreCommand;

use crate::design::skin3d::LoadedTexture;
use crate::design::theme::BackgroundStyle;
use crate::state::{
    AccountLoginTab, CharacterMood, CreateInstanceForm, DuplicateModalState, InstanceTab, Message,
    Section, ToastKind,
};

use super::{App, SkinPreview, non_empty_opt};

impl App {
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
                let now = Instant::now();
                let dt = now
                    .saturating_duration_since(self.last_tick)
                    .as_secs_f32()
                    .clamp(0.0, 0.05);
                self.last_tick = now;
                self.anim_time += dt;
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
                } else if self.opt_plan_modal.is_some() {
                    self.opt_plan_modal = None;
                } else if self.catalog.cart_plan_modal.is_some() {
                    self.catalog.cart_plan_modal = None;
                } else if self.catalog.synergy_modal.is_some() {
                    self.catalog.synergy_modal = None;
                } else if self.feedback_modal.is_some() {
                    self.feedback_modal = None;
                } else if let Some(ver) = self.whats_new_modal.take() {
                    self.global_config.last_seen_version = Some(ver);
                    self.send_core(CoreCommand::UpdateGlobalConfig {
                        config: Box::new(self.global_config.clone()),
                    });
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
                    cfg.skin_override_id = d.edit_skin_override.clone();
                    cfg.cape_override_id = d.edit_cape_override.clone();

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
                    code: exm_core::model::FriendCode(code),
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
            Message::SettingsLanguageSelected(lang) => {
                self.settings_draft.language = lang;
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
                self.catalog.content_type = exm_core::model::ContentType::Modpack;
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
            Message::DetailSkinOverrideChanged(skin_id) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_skin_override = skin_id;
                }
                Task::none()
            }
            Message::DetailCapeOverrideChanged(cape_id) => {
                if let Some(d) = &mut self.opened_detail {
                    d.edit_cape_override = cape_id;
                }
                Task::none()
            }
            Message::CloseWhatsNewModal => {
                if let Some(ver) = self.whats_new_modal.take() {
                    self.global_config.last_seen_version = Some(ver);
                    self.send_core(CoreCommand::UpdateGlobalConfig {
                        config: Box::new(self.global_config.clone()),
                    });
                }
                Task::none()
            }
            Message::OpenFeedbackModal => {
                self.feedback_modal = Some(crate::state::FeedbackModalState::default());
                self.send_core(CoreCommand::GetFeedbackStatus);
                Task::none()
            }
            Message::CloseFeedbackModal => {
                self.feedback_modal = None;
                Task::none()
            }
            Message::FeedbackTopicChanged(v) => {
                if let Some(m) = &mut self.feedback_modal {
                    m.topic = v;
                    m.error = None;
                }
                Task::none()
            }
            Message::FeedbackMessageChanged(v) => {
                if let Some(m) = &mut self.feedback_modal {
                    m.message = v;
                    m.error = None;
                }
                Task::none()
            }
            Message::SubmitFeedback => {
                if !self.feedback_active {
                    return Task::none();
                }
                if let Some(m) = &mut self.feedback_modal {
                    let msg = m.message.trim().to_owned();
                    if msg.is_empty() {
                        m.error = Some("Опишіть, будь ласка, вашу ідею або проблему.".to_owned());
                        return Task::none();
                    }
                    let topic = if m.topic.trim().is_empty() {
                        "Загальний відгук".to_owned()
                    } else {
                        m.topic.trim().to_owned()
                    };
                    m.sending = true;
                    m.error = None;
                    self.send_core(CoreCommand::SubmitFeedback {
                        topic,
                        message: msg,
                    });
                }
                Task::none()
            }

            // ───────────── Радар клавіш (#24) ─────────────
            Message::ScanInstanceKeybinds(instance_id) => {
                self.send_core(CoreCommand::ScanInstanceKeybinds { instance_id });
                Task::none()
            }
            Message::DismissKeybindReport(instance_id) => {
                self.keybind_reports.remove(&instance_id);
                Task::none()
            }

            // ───────────── Знімки світів (#10) ─────────────
            Message::ToggleWorldSnapshots(instance_id, world_name) => {
                let entry = self.world_backups.entry(instance_id).or_default();
                if entry.expanded_world.as_deref() == Some(world_name.as_str()) {
                    entry.expanded_world = None;
                    return Task::none();
                }
                entry.expanded_world = Some(world_name.clone());
                entry.snapshots.clear();
                self.send_core(CoreCommand::ListWorldSnapshots {
                    instance_id,
                    world_name: Some(world_name),
                });
                Task::none()
            }
            Message::CreateWorldSnapshot(instance_id, world_name) => {
                self.send_core(CoreCommand::CreateWorldSnapshot {
                    instance_id,
                    world_name,
                    label: Some("Ручний бекап".to_owned()),
                });
                Task::none()
            }
            Message::RestoreWorldSnapshot(instance_id, world_name, snapshot_id) => {
                self.send_core(CoreCommand::RestoreWorldSnapshot {
                    instance_id,
                    world_name,
                    snapshot_id,
                });
                Task::none()
            }

            // ───────────── Цифровий паспорт `.exmpass` (#11) ─────────────
            Message::PassportToggleExportIdentity(v) => {
                self.passport_ui.export_identity = v;
                Task::none()
            }
            Message::PassportToggleExportFriends(v) => {
                self.passport_ui.export_friends = v;
                Task::none()
            }
            Message::PassportToggleExportConfig(v) => {
                self.passport_ui.export_config = v;
                Task::none()
            }
            Message::PassportToggleExportWardrobe(v) => {
                self.passport_ui.export_wardrobe = v;
                Task::none()
            }
            Message::PassportToggleExportInstances(v) => {
                self.passport_ui.export_instances = v;
                Task::none()
            }
            Message::PassportExportPasswordChanged(v) => {
                self.passport_ui.export_password = v;
                self.passport_ui.error = None;
                Task::none()
            }
            Message::PassportPickExportDest => {
                if self.passport_ui.export_identity
                    && self.passport_ui.export_password.trim().is_empty()
                {
                    self.passport_ui.error = Some(
                        "Вкажіть пароль для шифрування ключа identity.json або вимкніть його експорт."
                            .to_owned(),
                    );
                    return Task::none();
                }
                Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Зберегти цифровий паспорт (.exmpass)")
                            .set_file_name("profile.exmpass")
                            .add_filter("EXMPass", &["exmpass"])
                            .save_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    Message::PassportExportDestPicked,
                )
            }
            Message::PassportExportDestPicked(Some(dest)) => {
                let password = non_empty_opt(&self.passport_ui.export_password);
                self.passport_ui.busy = true;
                self.passport_ui.error = None;
                self.passport_ui.status = None;
                let options = exm_core::passport::PassportExportOptions {
                    include_identity: self.passport_ui.export_identity,
                    include_friends: self.passport_ui.export_friends,
                    include_config: self.passport_ui.export_config,
                    include_wardrobe: self.passport_ui.export_wardrobe,
                    include_instance_manifests: self.passport_ui.export_instances,
                    password,
                };
                self.send_core(CoreCommand::ExportPassport { dest, options });
                Task::none()
            }
            Message::PassportExportDestPicked(None) => Task::none(),
            Message::PassportPickImportFile => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Обрати цифровий паспорт (.exmpass)")
                        .add_filter("EXMPass", &["exmpass"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::PassportImportFilePicked,
            ),
            Message::PassportImportFilePicked(Some(path)) => {
                self.passport_ui.busy = true;
                self.passport_ui.error = None;
                self.send_core(CoreCommand::InspectPassport { path });
                Task::none()
            }
            Message::PassportImportFilePicked(None) => Task::none(),
            Message::PassportImportPasswordChanged(v) => {
                self.passport_ui.import_password = v;
                self.passport_ui.error = None;
                Task::none()
            }
            Message::PassportToggleOverwriteIdentity(v) => {
                self.passport_ui.overwrite_identity = v;
                Task::none()
            }
            Message::PassportToggleOverwriteConfig(v) => {
                self.passport_ui.overwrite_config = v;
                Task::none()
            }
            Message::PassportConfirmImport => {
                if let Some((path, manifest)) = &self.passport_ui.inspected {
                    if manifest.includes_identity
                        && self.passport_ui.overwrite_identity
                        && self.passport_ui.import_password.trim().is_empty()
                    {
                        self.passport_ui.error = Some(
                            "Введіть пароль, яким був зашифрований identity.json у цьому архіві."
                                .to_owned(),
                        );
                        return Task::none();
                    }
                    self.passport_ui.busy = true;
                    self.passport_ui.error = None;
                    let options = exm_core::passport::PassportImportOptions {
                        password: non_empty_opt(&self.passport_ui.import_password),
                        overwrite_identity: self.passport_ui.overwrite_identity,
                        overwrite_config: self.passport_ui.overwrite_config,
                        import_friends: manifest.includes_friends,
                        import_wardrobe: manifest.skin_count > 0 || manifest.cape_count > 0,
                        import_instance_manifests: !manifest.instance_ids.is_empty(),
                    };
                    self.send_core(CoreCommand::ImportPassport {
                        path: path.clone(),
                        options,
                    });
                }
                Task::none()
            }
            Message::PassportClearInspected => {
                self.passport_ui.inspected = None;
                self.passport_ui.import_password.clear();
                self.passport_ui.error = None;
                Task::none()
            }

            // ───────────── Корзина збірки (#22) ─────────────
            Message::CartToggleItem(platform, project_id) => {
                if let Some(pos) = self
                    .catalog
                    .cart
                    .iter()
                    .position(|x| x.platform == platform && x.project_id == project_id)
                {
                    self.catalog.cart.remove(pos);
                } else {
                    self.catalog.cart.push(exm_core::model::BatchInstallRequestItem {
                        platform,
                        project_id,
                        version_id: None,
                    });
                }
                Task::none()
            }
            Message::CartClear => {
                self.catalog.cart.clear();
                self.catalog.cart_plan_modal = None;
                Task::none()
            }
            Message::CartRequestPlan => {
                let Some(instance_id) = self
                    .catalog
                    .target_instance
                    .or(self.selected_instance)
                    .or_else(|| self.instances.first().map(|i| i.id))
                else {
                    self.push_toast(ToastKind::Warn, "Спочатку створіть або оберіть інстанс.");
                    return Task::none();
                };
                if self.catalog.cart.is_empty() {
                    self.push_toast(ToastKind::Info, "Кошик порожній — додайте моди з каталогу.");
                    return Task::none();
                }
                self.catalog.cart_planning = true;
                self.send_core(CoreCommand::PlanBatchInstall {
                    instance_id,
                    requests: self.catalog.cart.clone(),
                });
                Task::none()
            }
            Message::CartCloseModal => {
                self.catalog.cart_plan_modal = None;
                Task::none()
            }
            Message::CartExecutePlan => {
                if let Some(plan) = self.catalog.cart_plan_modal.clone() {
                    if plan.has_blocking_conflicts() {
                        self.push_toast(
                            ToastKind::Warn,
                            "Спочатку усуньте блокуючі конфлікти в плані.",
                        );
                        return Task::none();
                    }
                    self.send_core(CoreCommand::ExecuteBatchInstall {
                        plan: Box::new(plan),
                    });
                    self.catalog.cart_plan_modal = None;
                    self.push_toast(ToastKind::Info, "Запущено пакетне встановлення з кошика…");
                }
                Task::none()
            }

            // ───────────── Профілі й прев'ю FPS (#1 / #17) ─────────────
            Message::OptPreviewRequested(instance_id, profile) => {
                self.opt_profile = profile;
                self.installing_opt_pack = true;
                self.send_core(CoreCommand::PreviewOptimizationPlan {
                    instance_id,
                    profile,
                });
                Task::none()
            }
            Message::OptToggleApplyPatches(v) => {
                self.opt_apply_patches = v;
                Task::none()
            }
            Message::OptCloseModal => {
                self.opt_plan_modal = None;
                Task::none()
            }
            Message::OptApplyPlan(instance_id, plan) => {
                self.installing_opt_pack = true;
                self.opt_plan_modal = None;
                self.send_core(CoreCommand::ApplyOptimizationPlan {
                    instance_id,
                    plan,
                    apply_config_patches: self.opt_apply_patches,
                });
                self.push_toast(ToastKind::Info, "Застосовуємо план оптимізації…");
                Task::none()
            }
            Message::OptRestoreBackup(instance_id) => {
                self.send_core(CoreCommand::RestoreOptimizationBackup { instance_id });
                Task::none()
            }

            // ───────────── Радар Синергії (#21) ─────────────
            Message::SynergyRequested(platform, project_id, slug, title) => {
                let target_inst = self
                    .catalog
                    .target_instance
                    .or(self.selected_instance)
                    .and_then(|id| self.instances.iter().find(|i| i.id == id));
                self.catalog.synergy_loading = true;
                self.catalog.synergy_modal = Some((title, Vec::new()));
                self.send_core(CoreCommand::FindModSynergies {
                    query: exm_core::model::SynergyQuery {
                        platform,
                        project_id,
                        slug,
                        minecraft_version: target_inst.map(|i| i.minecraft_version.clone()),
                        loader: target_inst.and_then(|i| i.loader.as_ref().map(|(k, _)| *k)),
                        online: true,
                    },
                });
                Task::none()
            }
            Message::SynergyCloseModal => {
                self.catalog.synergy_modal = None;
                self.catalog.synergy_loading = false;
                Task::none()
            }
        }
    }

}
