//! Головний екран «Horizon Instance Hub × Вечір»:
//! - Верхній відкритий Hero поверх зоряного сутінкового неба (емблема, назва, статистика, велика кнопка «▶ Грати»,
//!   4 скляні іконки-дії + справа поле «Вставте код запрошення друга | Приєднатися»);
//! - Нижче — напівпрозора скляна панель (`frosted_sheet_style`) з 8 вкладками:
//!   Installed mods · Світи · Пакети ресурсів · Shaders · Знімки екрана · Версія · Налаштування · Log.

use iced::widget::{
    button, column, container, image, progress_bar, row, scrollable, space, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Length};

use exm_core::model::{
    AssetFileEntry, ContentPlatform, InstanceId, InstanceState, InstanceSummary, LoaderKind,
    LogLevel, TaskStage,
};

use crate::app::App;
use crate::design::fonts;
use crate::design::icons::{Icon, icon};
use crate::design::theme::{self, ThemePalette};
use crate::design::widgets::{hairline, pill_toggle, status_dot, top_bevel, with_tooltip};
use crate::state::{ActiveTask, InstanceDetailState, InstanceTab, LOADER_CHOICES, Message};
use crate::views::{
    badge, format_bytes, format_playtime, instance_monogram, loader_emblem_colors,
};

pub fn view_home(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let active_inst = app
        .selected_instance
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.instances.first());

    let Some(inst) = active_inst else {
        return view_empty_welcome(app, p);
    };

    let mut page = column![].spacing(18).height(Length::Fill);

    // 1. ВІДКРИТИЙ HERO ПОВЕРХ ФОНУ — збалансоване «повітря» зверху, щоб нижня панель не затискала екран (#2)
    page = page.push(
        container(view_open_hero(app, inst, p))
            .width(Length::Fill)
            .height(Length::FillPortion(4))
            .align_y(iced::alignment::Vertical::Bottom),
    );

    // 1.5. Банер Crash Analyzer (якщо гра щойно вилетіла з ненульовим кодом, Ідея #10)
    if let Some(diag) = app.crash_diagnoses.get(&inst.id) {
        let mut crash_col = column![
            row![
                icon(Icon::Alert, 16.0, p.danger),
                text(&diag.title)
                    .font(fonts::UI_SEMIBOLD)
                    .size(13.5)
                    .color(p.danger),
                space::horizontal(),
                button(text("↑ mclo.gs").font(fonts::UI_SEMIBOLD).size(11.5))
                    .padding([4, 10])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::UploadLogsToMclogs(inst.id)),
                button(icon(Icon::Close, 13.0, p.text_secondary))
                    .padding([4, 7])
                    .style(theme::ghost_button_style(p))
                    .on_press(Message::DismissCrashDiagnosis(inst.id)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(&diag.explanation)
                .font(fonts::UI_REGULAR)
                .size(12)
                .color(p.text_primary),
            text(format!("Порада: {}", diag.suggestion))
                .font(fonts::UI_REGULAR)
                .size(11.5)
                .color(p.text_secondary),
        ]
        .spacing(4);
        if let Some(ref cf) = diag.crash_file {
            crash_col = crash_col.push(
                button(text("Відкрити crash-report.txt").size(11))
                    .padding([4, 9])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::OpenPath(cf.clone())),
            );
        }
        page = page.push(
            container(crash_col)
                .width(Length::Fill)
                .padding([10, 14])
                .style(theme::toast_style(p, p.danger)),
        );
    }

    // 2. Смуга активних задач завантаження/підготовки — ізольована по інстансу (#11)
    for task in app
        .active_tasks
        .iter()
        .filter(|t| t.instance_id.is_none() || t.instance_id == Some(inst.id))
    {
        page = page.push(view_active_task_bar(p, task));
    }

    // 3. НАПІВПРОЗОРА СКЛЯНА ПАНЕЛЬ ВКЛАДОК — культурні ~55–60% висоти вікна
    page = page.push(
        container(view_frosted_sheet(app, inst, p))
            .width(Length::Fill)
            .height(Length::FillPortion(6)),
    );

    page.into()
}

fn view_empty_welcome(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let mut col = column![
        container(icon(Icon::Puzzle, 28.0, p.text_inverse))
            .width(56)
            .height(56)
            .center_x(56)
            .center_y(56)
            .style(theme::emblem_style(p.accent_top, p.accent_bot, p.accent_top)),
        text("EXMLauncher")
            .font(fonts::UI_SEMIBOLD)
            .size(34)
            .color(p.text_primary),
        text("Твій світ. Твої збірки. Без зайвого.")
            .font(fonts::UI_REGULAR)
            .size(13.5)
            .color(p.text_secondary),
        space::vertical().height(8),
        row![
            button(text("Імпорт із Prism").font(fonts::UI_REGULAR).size(13))
                .padding([10, 16])
                .style(theme::secondary_button_style(p))
                .on_press(Message::PickPrismImportDir),
            button(
                row![
                    icon(Icon::Plus, 16.0, p.text_inverse),
                    text("Створити перший інстанс")
                        .font(fonts::UI_SEMIBOLD)
                        .size(14.5),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([11, 24])
            .style(theme::play_button_style(p))
            .on_press(Message::OpenCreateModal),
            button(text("Імпорт .mrpack / .zip").font(fonts::UI_REGULAR).size(13))
                .padding([10, 16])
                .style(theme::secondary_button_style(p))
                .on_press(Message::PickModpackImportFile),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(10)
    .align_x(Alignment::Center);

    if !app.instances_loaded {
        col = col.push(
            text("Сканування локальних інстансів…")
                .size(12)
                .color(p.text_dim),
        );
    }

    container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
}

/// Симетричний «Командний центр» поверх сюжетних живих шпалер:
/// зверху по центру — емблема, назва та бейджі інстансу;
/// під ними — виразна кнопка «▶ Грати» по центру та по 3 скляні кнопки дій симетрично по боках;
/// нижче — компактна капсула приєднання до друга / імпорту.
fn view_open_hero<'a>(
    app: &'a App,
    inst: &'a InstanceSummary,
    p: ThemePalette,
) -> Element<'a, Message> {
    let loader_kind = inst.loader.as_ref().map(|(k, _)| *k);
    let loader_label = match &inst.loader {
        Some((kind, ver)) if !ver.is_empty() => format!("{} {ver}", kind.display_name()),
        Some((kind, _)) => kind.display_name().to_owned(),
        None => "Vanilla".to_owned(),
    };
    let (c0, c1) = loader_emblem_colors(loader_kind, p);

    let emblem = container(
        text(instance_monogram(&inst.name))
            .font(fonts::UI_SEMIBOLD)
            .size(17)
            .color(p.text_inverse),
    )
    .width(44)
    .height(44)
    .center_x(44)
    .center_y(44)
    .style(theme::emblem_style(c0, c1, p.accent_top));

    let title_row = row![
        emblem,
        text(&inst.name)
            .font(fonts::UI_SEMIBOLD)
            .size(30)
            .color(p.text_primary),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let state_label = match &inst.state {
        InstanceState::Idle => "Готовий до запуску",
        InstanceState::Preparing { .. } => "Підготовка файлів…",
        InstanceState::Running { .. } => "Гра запущена",
        InstanceState::Stopping => "Зупинка…",
        InstanceState::Crashed { .. } => "Аварійне завершення — відкрий Лог",
    };

    let meta_row = row![
        badge(format!("MC {}", inst.minecraft_version), p.accent_solid, true),
        badge(loader_label, p.success, true),
        text(format!(
            "·  Зіграно {}  ·  {} модів  ·  {state_label}",
            format_playtime(inst.total_played_secs),
            inst.mod_count
        ))
        .font(fonts::UI_REGULAR)
        .size(12)
        .color(p.text_secondary),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // Головна кнопка «Грати» по центру командного центру
    let play_cta: Element<'_, Message> = match &inst.state {
        InstanceState::Running { .. } => button(
            row![
                icon(Icon::Stop, 15.0, p.danger),
                text("Зупинити").font(fonts::UI_SEMIBOLD).size(15),
            ]
            .spacing(9)
            .align_y(Alignment::Center),
        )
        .height(46)
        .padding([10, 32])
        .style(theme::danger_button_style(p))
        .on_press(Message::KillInstance(inst.id))
        .into(),
        InstanceState::Preparing { .. } | InstanceState::Stopping => {
            let ritual_stage = app
                .active_tasks
                .iter()
                .find(|t| t.instance_id == Some(inst.id))
                .map(|t| match t.stage {
                    TaskStage::ProvisioningJava => "Перевірка Java…",
                    TaskStage::Downloading => "Завантаження світу…",
                    TaskStage::Verifying => "Перевірка цілісності…",
                    TaskStage::Extracting => "Розпакування ресурсів…",
                    TaskStage::Installing => "Налаштування лоадера…",
                    TaskStage::Launching | TaskStage::Finalizing => "Портал у світ…",
                    _ => "Відкриття порталу…",
                })
                .unwrap_or(if matches!(inst.state, InstanceState::Stopping) {
                    "Закриття світу…"
                } else {
                    "Портал у світ…"
                });
            button(
                row![
                    icon(Icon::Sparkles, 15.0, p.accent_solid),
                    text(ritual_stage)
                        .font(fonts::UI_SEMIBOLD)
                        .size(14.5)
                        .color(p.text_primary),
                ]
                .spacing(9)
                .align_y(Alignment::Center),
            )
            .height(46)
            .padding([10, 28])
            .style(theme::secondary_button_style(p))
            .into()
        }
        _ => button(
            row![
                icon(Icon::Play, 15.0, p.text_inverse),
                text("Грати").font(fonts::UI_SEMIBOLD).size(16),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .height(46)
        .padding([10, 38])
        .style(theme::play_button_style(p))
        .on_press(Message::LaunchInstance(inst.id))
        .into(),
    };

    // Симетричний ряд керування: [Моди] [Папка] [config/] [Параметри]  ( ▶ ГРАТИ )  [Оновити] [Дублювати] [Експорт] [Видалити]
    let command_deck = row![
        with_tooltip(
            button(container(icon(Icon::Puzzle, 17.0, p.text_primary)).center_x(Length::Fill).center_y(Length::Fill))
                .width(42)
                .height(42)
                .style(theme::glass_icon_button_style(p))
                .on_press(Message::BrowseModsForInstance(inst.id)),
            "Каталог модів",
            iced::widget::tooltip::Position::Bottom,
            p,
        ),
        with_tooltip(
            button(container(icon(Icon::Folder, 17.0, p.text_primary)).center_x(Length::Fill).center_y(Length::Fill))
                .width(42)
                .height(42)
                .style(theme::glass_icon_button_style(p))
                .on_press(Message::OpenInstanceFolder(inst.id)),
            "Відкрити папку інстансу",
            iced::widget::tooltip::Position::Bottom,
            p,
        ),
        with_tooltip(
            button(container(icon(Icon::Sliders, 16.0, p.accent_solid)).center_x(Length::Fill).center_y(Length::Fill))
                .width(42)
                .height(42)
                .style(theme::glass_icon_button_style(p))
                .on_press(Message::OpenInstanceConfigDir(inst.id)),
            "Відкрити папку config/",
            iced::widget::tooltip::Position::Bottom,
            p,
        ),
        space::horizontal().width(6),
        play_cta,
        space::horizontal().width(6),
        with_tooltip(
            button(container(icon(Icon::Refresh, 16.0, p.text_primary)).center_x(Length::Fill).center_y(Length::Fill))
                .width(42)
                .height(42)
                .style(theme::glass_icon_button_style(p))
                .on_press(Message::PrepareInstance(inst.id)),
            "Перевірити та докачати файли",
            iced::widget::tooltip::Position::Bottom,
            p,
        ),
        with_tooltip(
            button(container(icon(Icon::Copy, 16.0, p.text_primary)).center_x(Length::Fill).center_y(Length::Fill))
                .width(42)
                .height(42)
                .style(theme::glass_icon_button_style(p))
                .on_press(Message::OpenDuplicateModal(inst.id)),
            "Дублювати інстанс",
            iced::widget::tooltip::Position::Bottom,
            p,
        ),
        with_tooltip(
            button(container(icon(Icon::Upload, 16.0, p.text_primary)).center_x(Length::Fill).center_y(Length::Fill))
                .width(42)
                .height(42)
                .style(theme::glass_icon_button_style(p))
                .on_press(Message::PickExportModpackDest(inst.id)),
            "Експортувати як .mrpack / .zip",
            iced::widget::tooltip::Position::Bottom,
            p,
        ),
        with_tooltip(
            button(container(icon(Icon::Trash, 16.0, p.danger)).center_x(Length::Fill).center_y(Length::Fill))
                .width(42)
                .height(42)
                .style(theme::danger_button_style(p))
                .on_press(Message::RequestDeleteInstance(inst.id)),
            "Видалити інстанс",
            iced::widget::tooltip::Position::Bottom,
            p,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let (greeting_badge, greeting_line) = app.story_greeting();
    let story_strip = row![
        badge(greeting_badge, p.aurora_primary, true),
        text(greeting_line)
            .font(fonts::UI_REGULAR)
            .size(12)
            .color(p.text_secondary),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // Чистий Hero з сюжетним вітанням (Ідея #9 + #16)
    container(
        column![
            story_strip,
            title_row,
            meta_row,
            space::vertical().height(10),
            command_deck,
        ]
        .spacing(7)
        .align_x(Alignment::Center),
    )
    .padding([12, 4])
    .width(Length::Fill)
    .center_x(Length::Fill)
    .into()
}

fn view_frosted_sheet<'a>(
    app: &'a App,
    inst: &'a InstanceSummary,
    p: ThemePalette,
) -> Element<'a, Message> {
    let detail = app
        .opened_detail
        .as_ref()
        .filter(|d| d.config.id == inst.id);

    // Горизонтальна смуга вкладок зверху скляної панелі (точно як у Horizon!)
    let mut tab_bar = row![].spacing(4).align_y(Alignment::Center);
    for tab in InstanceTab::ALL {
        let active = app.instance_tab == tab;
        let count_suffix = match (tab, detail) {
            (InstanceTab::Mods, Some(d)) => format!("  {}", d.mods.len()),
            (InstanceTab::Mods, None) => format!("  {}", inst.mod_count),
            (InstanceTab::Worlds, Some(d)) if !d.assets.worlds.is_empty() => {
                format!("  {}", d.assets.worlds.len())
            }
            (InstanceTab::ResourcePacks, Some(d)) if !d.assets.resourcepacks.is_empty() => {
                format!("  {}", d.assets.resourcepacks.len())
            }
            (InstanceTab::Shaders, Some(d)) if !d.assets.shaderpacks.is_empty() => {
                format!("  {}", d.assets.shaderpacks.len())
            }
            (InstanceTab::Screenshots, Some(d)) if !d.assets.screenshots.is_empty() => {
                format!("  {}", d.assets.screenshots.len())
            }
            _ => String::new(),
        };

        let tab_label = format!("{}{count_suffix}", tab.label());
        let icon_color = if active { p.accent_solid } else { p.text_secondary };
        tab_bar = tab_bar.push(
            button(
                row![
                    icon(tab.icon(), 14.5, icon_color),
                    text(tab_label)
                        .font(if active {
                            fonts::UI_SEMIBOLD
                        } else {
                            fonts::UI_REGULAR
                        })
                        .size(12.5),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .style(theme::sheet_tab_style(p, active))
            .on_press(Message::SelectInstanceTab(tab)),
        );
    }

    let body: Element<'_, Message> = match (app.instance_tab, detail) {
        (InstanceTab::Console, _) => view_console_tab(app, inst.id, p),
        (_, None) => container(
            text("Завантаження даних інстансу…")
                .size(13)
                .color(p.text_secondary),
        )
        .padding(20)
        .into(),
        (InstanceTab::Mods, Some(d)) => view_mods_tab(app, d, p),
        (InstanceTab::Worlds, Some(d)) => view_worlds_tab(app, d, p),
        (InstanceTab::ResourcePacks, Some(d)) => view_asset_list_tab(
            app,
            "Пакети ресурсів",
            Icon::Layers,
            &d.assets.resourcepacks,
            inst.id,
            p,
        ),
        (InstanceTab::Shaders, Some(d)) => view_asset_list_tab(
            app,
            "Шейдерпаки (Shaders)",
            Icon::Sparkles,
            &d.assets.shaderpacks,
            inst.id,
            p,
        ),
        (InstanceTab::Screenshots, Some(d)) => view_asset_list_tab(
            app,
            "Знімки екрана",
            Icon::Image,
            &d.assets.screenshots,
            inst.id,
            p,
        ),
        (InstanceTab::VersionLoader, Some(d)) => view_version_tab(app, d, p),
        (InstanceTab::Settings, Some(d)) => view_settings_tab(app, d, p),
    };

    container(
        column![
            top_bevel(p),
            column![
                scrollable(tab_bar)
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(0).scroller_width(0),
                    )),
                container(space::horizontal())
                    .width(Length::Fill)
                    .height(1)
                    .style(theme::bevel_line_style(p)),
                body,
            ]
            .spacing(12)
            .padding([12, 16])
            .height(Length::Fill),
        ]
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(theme::frosted_sheet_style(p))
    .into()
}

fn view_mods_tab<'a>(
    app: &'a App,
    detail: &'a InstanceDetailState,
    p: ThemePalette,
) -> Element<'a, Message> {
    let inst_id = detail.config.id;
    let updates = app
        .mod_updates
        .get(&inst_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has_rollback = app.has_mods_rollback.get(&inst_id).copied().unwrap_or(false);

    let mut toolbar = row![
        text(format!("Модів у {}: {}", detail.config.name, detail.mods.len()))
            .font(fonts::UI_REGULAR)
            .size(12.5)
            .color(p.text_secondary),
        space::horizontal(),
        text_input("Фільтр встановлених…", &detail.mod_filter)
            .font(fonts::UI_REGULAR)
            .size(12)
            .padding([7, 11])
            .width(190)
            .style(theme::input_style(p))
            .on_input(Message::DetailModFilterChanged),
        button(
            text(if app.checking_updates {
                "Перевірка…"
            } else {
                "Перевірити оновлення"
            })
            .font(fonts::UI_REGULAR)
            .size(12),
        )
        .padding([7, 11])
        .style(theme::secondary_button_style(p))
        .on_press(Message::CheckModUpdates(inst_id)),
    ]
    .spacing(7)
    .align_y(Alignment::Center);

    if !updates.is_empty() {
        toolbar = toolbar.push(
            button(
                text(format!("Оновити все ({})", updates.len()))
                    .font(fonts::UI_SEMIBOLD)
                    .size(12),
            )
            .padding([7, 12])
            .style(theme::play_button_style(p))
            .on_press(Message::UpdateAllMods(inst_id)),
        );
    }
    if has_rollback {
        toolbar = toolbar.push(
            button(text("↶ Відкотити").font(fonts::UI_REGULAR).size(12))
                .padding([7, 11])
                .style(theme::danger_button_style(p))
                .on_press(Message::RollbackModsSnapshot(inst_id)),
        );
    }

    if detail.components.loader().is_some() {
        let opt_btn = button(
            row![
                icon(Icon::Sparkles, 12.0, p.accent_solid),
                text(if app.installing_opt_pack {
                    "Оптимізація…"
                } else {
                    "Оптимізувати FPS"
                })
                .font(fonts::UI_SEMIBOLD)
                .size(12),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([7, 11])
        .style(theme::secondary_button_style(p));
        let opt_btn = if !app.installing_opt_pack {
            opt_btn.on_press(Message::OptPreviewRequested(inst_id, app.opt_profile))
        } else {
            opt_btn
        };
        toolbar = toolbar.push(with_tooltip(
            opt_btn,
            "Відкриває розумний підбір FPS-модів із вибором профілю, попередженнями сумісності та прев'ю патчів конфігів (#1 / #17)",
            iced::widget::tooltip::Position::Top,
            p,
        ));
    }

    toolbar = toolbar.push(with_tooltip(
        button(text("Клавіші").font(fonts::UI_REGULAR).size(12))
            .padding([7, 11])
            .style(theme::secondary_button_style(p))
            .on_press(Message::ScanInstanceKeybinds(inst_id)),
        "Перевірити options.txt на конфлікти клавіш перед запуском (#24)",
        iced::widget::tooltip::Position::Top,
        p,
    ));

    toolbar = toolbar
        .push(
            button(text("Sync").font(fonts::UI_REGULAR).size(12))
                .padding([7, 10])
                .style(theme::secondary_button_style(p))
                .on_press(Message::GenerateSyncManifest(inst_id)),
        )
        .push(
            button(text("+ З файлу").font(fonts::UI_REGULAR).size(12))
                .padding([7, 11])
                .style(theme::secondary_button_style(p))
                .on_press(Message::PickArtifactFile),
        )
        .push(
            button(text("+ Знайти моди").font(fonts::UI_SEMIBOLD).size(12))
                .padding([7, 13])
                .style(theme::primary_button_style(p))
                .on_press(Message::BrowseModsForInstance(inst_id)),
        );

    let filter_lc = detail.mod_filter.trim().to_ascii_lowercase();
    let filtered: Vec<_> = detail
        .mods
        .iter()
        .filter(|m| {
            filter_lc.is_empty()
                || m.display_name.to_ascii_lowercase().contains(&filter_lc)
                || m.file_name.to_ascii_lowercase().contains(&filter_lc)
                || m.mod_id
                    .as_deref()
                    .is_some_and(|id| id.to_ascii_lowercase().contains(&filter_lc))
        })
        .collect();

    let list_el: Element<'_, Message> = if detail.mods.is_empty() {
        container(
            column![
                text("У цьому інстансі ще немає встановлених модів")
                    .font(fonts::UI_SEMIBOLD)
                    .size(15)
                    .color(p.text_primary),
                text("Натисни «+ Знайти моди» або перетягни .jar прямо у вікно EXMLauncher.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(24)
        .style(theme::subtle_row_style(p))
        .into()
    } else {
        let mut rows = column![].spacing(0);
        for (idx, m) in filtered.into_iter().enumerate() {
            if idx > 0 {
                rows = rows.push(hairline(p));
            }

            let icon_tile: Element<'_, Message> = if let Some(ref ic_path) = m.icon_path {
                container(
                    image(image::Handle::from_path(ic_path))
                        .width(34)
                        .height(34)
                        .content_fit(ContentFit::Cover),
                )
                .width(36)
                .height(36)
                .center_x(36)
                .center_y(36)
                .style(theme::console_box_style(p))
                .into()
            } else {
                container(
                    text(instance_monogram(&m.display_name))
                        .font(fonts::MONO)
                        .size(11)
                        .color(if m.enabled { p.accent_solid } else { p.text_dim }),
                )
                .width(36)
                .height(36)
                .center_x(36)
                .center_y(36)
                .style(theme::console_box_style(p))
                .into()
            };

            let plat_txt = match m.platform {
                Some(ContentPlatform::Modrinth) => " · Modrinth",
                Some(ContentPlatform::CurseForge) => " · CurseForge",
                Some(ContentPlatform::GitHub) => " · GitHub",
                Some(ContentPlatform::Hangar) => " · Hangar",
                _ => "",
            };

            let mut title_line = row![
                text(&m.display_name)
                    .font(fonts::UI_SEMIBOLD)
                    .size(13.5)
                    .color(if m.enabled {
                        p.text_primary
                    } else {
                        p.text_secondary
                    }),
            ]
            .spacing(7)
            .align_y(Alignment::Center);
            if let Some(ref ver) = m.version {
                title_line = title_line.push(badge(ver.clone(), p.text_secondary, false));
            }

            let mut info_col = column![title_line].spacing(2).width(Length::Fill);
            if let Some(ref desc) = m.description {
                let short = if desc.chars().count() > 110 {
                    format!("{}…", desc.chars().take(110).collect::<String>())
                } else {
                    desc.clone()
                };
                info_col = info_col.push(
                    text(short)
                        .font(fonts::UI_REGULAR)
                        .size(11.5)
                        .color(p.text_secondary),
                );
            }
            info_col = info_col.push(
                text(format!("{} · {}{plat_txt}", m.file_name, format_bytes(m.size)))
                    .font(fonts::MONO)
                    .size(10.5)
                    .color(p.text_dim),
            );

            let status_txt = if m.enabled { "Увімк." } else { "Вимк." };
            let status_col = if m.enabled { p.success } else { p.text_dim };

            let mut right_row = row![].spacing(10).align_y(Alignment::Center);
            if let Some(upd) = updates.iter().find(|u| u.file_name == m.file_name) {
                right_row = right_row.push(
                    button(
                        text(format!("↑ {}", upd.latest_version_number))
                            .font(fonts::UI_SEMIBOLD)
                            .size(11.5),
                    )
                    .padding([5, 10])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::UpdateSingleMod(inst_id, upd.clone())),
                );
            }
            right_row = right_row
                .push(
                    row![
                        status_dot(status_col, 7.0),
                        text(status_txt)
                            .font(fonts::UI_REGULAR)
                            .size(11.5)
                            .color(status_col),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .push(pill_toggle(
                    m.enabled,
                    p,
                    Message::ToggleMod(inst_id, m.file_name.clone(), !m.enabled),
                ))
                .push(
                    button(icon(Icon::Trash, 14.0, p.text_secondary))
                        .padding([6, 8])
                        .style(theme::ghost_button_style(p))
                        .on_press(Message::RemoveMod(inst_id, m.file_name.clone())),
                );

            let row_item = container(
                row![icon_tile, info_col, right_row]
                    .spacing(12)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([10, 6]);

            rows = rows.push(row_item);
        }

        scrollable(rows)
            .height(Length::Fill)
            .style(theme::scrollable_style(p))
            .into()
    };

    let mut mods_col = column![toolbar].spacing(10).height(Length::Fill);
    if let Some(report) = app.keybind_reports.get(&inst_id) {
        let mut kb_col = column![
            row![
                icon(
                    if report.has_conflicts() {
                        Icon::Alert
                    } else {
                        Icon::Check
                    },
                    14.0,
                    if report.has_conflicts() {
                        p.warn
                    } else {
                        p.success
                    }
                ),
                text(if report.has_conflicts() {
                    format!(
                        "Конфлікти клавіш: {} (із {} прив'язок)",
                        report.conflicts.len(),
                        report.total_bindings
                    )
                } else {
                    format!(
                        "Конфліктів клавіш не знайдено ({} прив'язок)",
                        report.total_bindings
                    )
                })
                .font(fonts::UI_SEMIBOLD)
                .size(12.5)
                .color(if report.has_conflicts() {
                    p.warn
                } else {
                    p.success
                }),
                space::horizontal(),
                button(icon(Icon::Close, 12.0, p.text_secondary))
                    .padding([2, 6])
                    .style(theme::ghost_button_style(p))
                    .on_press(Message::DismissKeybindReport(inst_id)),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        ]
        .spacing(4);
        for conflict in report.conflicts.iter().take(5) {
            let labels: Vec<&str> = conflict.entries.iter().map(|e| e.label.as_str()).collect();
            kb_col = kb_col.push(
                text(format!(
                    "{} ({} дії): {}",
                    conflict.display_key,
                    conflict.entries.len(),
                    labels.join(", ")
                ))
                .font(fonts::MONO)
                .size(11)
                .color(p.text_secondary),
            );
        }
        mods_col = mods_col.push(
            container(kb_col)
                .width(Length::Fill)
                .padding([9, 12])
                .style(theme::subtle_row_style(p)),
        );
    }
    mods_col.push(list_el).into()
}

fn view_worlds_tab<'a>(
    app: &'a App,
    detail: &'a InstanceDetailState,
    p: ThemePalette,
) -> Element<'a, Message> {
    let inst_id = detail.config.id;
    let header = row![
        text(format!(
            "Локальні світи: {} · Збережені сервери: {}",
            detail.assets.worlds.len(),
            detail.assets.saved_servers.len()
        ))
        .size(12.5)
        .color(p.text_secondary),
        space::horizontal(),
        button(text("Відкрити папку").size(12))
            .padding([6, 12])
            .style(theme::secondary_button_style(p))
            .on_press(Message::OpenInstanceFolder(inst_id)),
    ]
    .align_y(Alignment::Center);

    let mut list = column![].spacing(8);

    if detail.assets.worlds.is_empty() {
        list = list.push(
            container(
                text("У saves/ ще немає збережених світів. Створи світ у грі — і він з'явиться тут із назвою, режимом та іконкою.")
                    .size(12.5)
                    .color(p.text_secondary),
            )
            .width(Length::Fill)
            .padding(18)
            .style(theme::subtle_row_style(p)),
        );
    } else {
        for w in &detail.assets.worlds {
            let modified = w
                .last_modified
                .map(|dt| dt.format("%d.%m.%Y %H:%M").to_string())
                .unwrap_or_else(|| "—".into());
            let title = w.display_name.as_deref().unwrap_or(&w.folder_name);
            let world_icon: Element<'_, Message> = if let Some(ref ic) = w.icon_path {
                container(
                    image(image::Handle::from_path(ic))
                        .width(40)
                        .height(40)
                        .content_fit(ContentFit::Cover),
                )
                .width(42)
                .height(42)
                .center_x(42)
                .center_y(42)
                .style(theme::console_box_style(p))
                .into()
            } else {
                container(status_dot(p.accent_top, 12.0))
                    .width(42)
                    .height(42)
                    .center_x(42)
                    .center_y(42)
                    .style(theme::console_box_style(p))
                    .into()
            };

            let mut title_row = row![
                text(title)
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
            ]
            .spacing(7)
            .align_y(Alignment::Center);
            if let Some(ref gm) = w.game_mode {
                title_row = title_row.push(badge(gm.clone(), p.accent_solid, false));
            }
            if let Some(ref ver) = w.version_name {
                title_row = title_row.push(badge(ver.clone(), p.text_secondary, false));
            }

            let backup_ui = app.world_backups.get(&inst_id);
            let is_expanded = backup_ui
                .and_then(|b| b.expanded_world.as_deref())
                == Some(w.folder_name.as_str());

            let mut world_col = column![
                row![
                    world_icon,
                    column![
                        title_row,
                        text(format!(
                            "{} · Останній вхід: {modified} · {}",
                            w.folder_name,
                            format_bytes(w.size_bytes)
                        ))
                        .font(fonts::MONO)
                        .size(11)
                        .color(p.text_dim),
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                    button(text("Знімок").font(fonts::UI_REGULAR).size(11.5))
                        .padding([6, 10])
                        .style(theme::secondary_button_style(p))
                        .on_press(Message::CreateWorldSnapshot(
                            inst_id,
                            w.folder_name.clone(),
                        )),
                    button(
                        text(if is_expanded { "Сховати" } else { "Бекапи" })
                            .font(fonts::UI_REGULAR)
                            .size(11.5),
                    )
                    .padding([6, 10])
                    .style(theme::pill_button_style(p, is_expanded))
                    .on_press(Message::ToggleWorldSnapshots(
                        inst_id,
                        w.folder_name.clone(),
                    )),
                    button(text("▷ Грати у світ").font(fonts::UI_SEMIBOLD).size(12))
                        .padding([7, 14])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::LaunchSingleplayerWorld(
                            inst_id,
                            w.folder_name.clone(),
                        )),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8);

            if is_expanded {
                let mut snaps_col = column![].spacing(5);
                let snaps = backup_ui.map(|b| b.snapshots.as_slice()).unwrap_or(&[]);
                if snaps.is_empty() {
                    snaps_col = snaps_col.push(
                        text("Знімків для цього світу ще немає. Натисніть «Знімок», щоб зберегти стан.")
                            .size(11.5)
                            .color(p.text_dim),
                    );
                } else {
                    for s in snaps.iter().take(10) {
                        let ts = s.created_at.format("%d.%m.%Y %H:%M").to_string();
                        let lbl = s.label.as_deref().unwrap_or("Автобекап");
                        snaps_col = snaps_col.push(
                            row![
                                text(format!(
                                    "{ts} · {lbl} · {} (нових блобів: {})",
                                    format_bytes(s.total_bytes),
                                    format_bytes(s.new_blob_bytes)
                                ))
                                .font(fonts::MONO)
                                .size(10.5)
                                .color(p.text_secondary)
                                .width(Length::Fill),
                                button(text("Відновити").size(11))
                                    .padding([4, 10])
                                    .style(theme::secondary_button_style(p))
                                    .on_press(Message::RestoreWorldSnapshot(
                                        inst_id,
                                        w.folder_name.clone(),
                                        s.id.clone(),
                                    )),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        );
                    }
                }
                world_col = world_col.push(hairline(p)).push(snaps_col);
            }

            list = list.push(
                container(world_col)
                    .width(Length::Fill)
                    .padding([10, 14])
                    .style(theme::subtle_row_style(p)),
            );
        }
    }

    if !detail.assets.saved_servers.is_empty() {
        list = list.push(
            text("Збережені сервери (servers.dat)")
                .font(fonts::UI_SEMIBOLD)
                .size(13)
                .color(p.text_secondary),
        );
        for srv in &detail.assets.saved_servers {
            list = list.push(
                container(
                    row![
                        icon(Icon::Server, 16.0, p.accent_solid),
                        column![
                            text(&srv.name)
                                .font(fonts::UI_SEMIBOLD)
                                .size(13.5)
                                .color(p.text_primary),
                            text(&srv.ip)
                                .font(fonts::MONO)
                                .size(11)
                                .color(p.text_dim),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        button(text("▷ Приєднатися").font(fonts::UI_SEMIBOLD).size(12))
                            .padding([7, 14])
                            .style(theme::secondary_button_style(p))
                            .on_press(Message::LaunchQuickPlayServer(inst_id, srv.ip.clone())),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([10, 14])
                .style(theme::subtle_row_style(p)),
            );
        }
    }

    column![
        header,
        scrollable(list)
            .height(Length::Fill)
            .style(theme::scrollable_style(p))
    ]
    .spacing(10)
    .height(Length::Fill)
    .into()
}

fn view_asset_list_tab<'a>(
    app: &'a App,
    title: &'static str,
    fallback_icon: Icon,
    files: &'a [AssetFileEntry],
    inst_id: InstanceId,
    p: ThemePalette,
) -> Element<'a, Message> {
    let header = row![
        text(format!("{title}: {}", files.len()))
            .size(12.5)
            .color(p.text_secondary),
        space::horizontal(),
        button(text("+ Додати з файлу").size(12))
            .padding([6, 12])
            .style(theme::secondary_button_style(p))
            .on_press(Message::PickArtifactFile),
        button(text("Відкрити папку").size(12))
            .padding([6, 12])
            .style(theme::secondary_button_style(p))
            .on_press(Message::OpenInstanceFolder(inst_id)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if files.is_empty() {
        return column![
            header,
            container(
                text("Поки що порожньо.")
                    .size(12.5)
                    .color(p.text_secondary),
            )
            .width(Length::Fill)
            .padding(22)
            .style(theme::subtle_row_style(p)),
        ]
        .spacing(10)
        .into();
    }

    let mut list = column![].spacing(6);
    for f in files {
        let thumb: Element<'_, Message> = if let Some(ref ic_path) = f.icon_path {
            let handle = app
                .cached_avatar(ic_path)
                .unwrap_or_else(|| image::Handle::from_path(ic_path));
            container(
                image(handle)
                    .width(36)
                    .height(36)
                    .content_fit(ContentFit::Cover),
            )
            .width(38)
            .height(38)
            .center_x(38)
            .center_y(38)
            .style(theme::console_box_style(p))
            .into()
        } else {
            container(icon(fallback_icon, 17.0, p.accent_solid))
                .width(38)
                .height(38)
                .center_x(38)
                .center_y(38)
                .style(theme::console_box_style(p))
                .into()
        };

        list = list.push(
            container(
                row![
                    thumb,
                    column![
                        text(&f.file_name)
                            .font(fonts::UI_SEMIBOLD)
                            .size(13.5)
                            .color(p.text_primary),
                        text(format_bytes(f.size_bytes))
                            .font(fonts::MONO)
                            .size(11)
                            .color(p.text_dim),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text("Відкрити ↗").size(12))
                        .padding([6, 12])
                        .style(theme::secondary_button_style(p))
                        .on_press(Message::OpenPath(f.full_path.clone())),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([9, 14])
            .style(theme::subtle_row_style(p)),
        );
    }

    column![
        header,
        scrollable(list)
            .height(Length::Fill)
            .style(theme::scrollable_style(p))
    ]
    .spacing(10)
    .height(Length::Fill)
    .into()
}

fn view_version_tab<'a>(
    app: &'a App,
    detail: &'a InstanceDetailState,
    p: ThemePalette,
) -> Element<'a, Message> {
    let inst_id = detail.config.id;

    let mut loader_pills = row![].spacing(6);
    for &lk in LOADER_CHOICES {
        let active = detail.edit_loader == lk;
        loader_pills = loader_pills.push(
            button(text(lk.display_name()).size(12))
                .padding([6, 13])
                .style(theme::pill_button_style(p, active))
                .on_press(Message::DetailLoaderSelected(lk)),
        );
    }

    let mut loader_sec = column![
        text("Мод-лоадер").font(fonts::UI_SEMIBOLD).size(13).color(p.text_primary),
        loader_pills,
    ]
    .spacing(8);

    if detail.edit_loader != LoaderKind::Vanilla {
        let mut chips = row![].spacing(6);
        for v in app.loader_versions.iter().take(6) {
            chips = chips.push(
                button(text(v).font(fonts::MONO).size(11))
                    .padding([4, 9])
                    .style(theme::pill_button_style(p, detail.edit_loader_version == *v))
                    .on_press(Message::DetailLoaderVersionChanged(v.clone())),
            );
        }
        loader_sec = loader_sec
            .push(
                text_input("latest", &detail.edit_loader_version)
                    .font(fonts::MONO)
                    .size(13)
                    .padding([8, 12])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailLoaderVersionChanged),
            )
            .push(chips);
    }

    let card = container(
        column![
            text("Версія Minecraft")
                .font(fonts::UI_SEMIBOLD)
                .size(13)
                .color(p.text_primary),
            text_input("1.21.4", &detail.edit_mc_version)
                .font(fonts::MONO)
                .size(13)
                .padding([8, 12])
                .style(theme::input_style(p))
                .on_input(Message::DetailMcVersionChanged),
            loader_sec,
            row![
                button(text("Зберегти компоненти").font(fonts::UI_SEMIBOLD).size(13))
                    .padding([8, 18])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::SaveInstanceComponents),
                button(text("Перевірити / скачати файли").size(12.5))
                    .padding([8, 15])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::PrepareInstance(inst_id)),
            ]
            .spacing(10),
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::subtle_row_style(p));

    let mut comp_rows = column![
        text("Склад збірки (гра, лоадер та бібліотеки)")
            .font(fonts::UI_SEMIBOLD)
            .size(12.5)
            .color(p.text_secondary),
    ]
    .spacing(6);

    for comp in &detail.components.components {
        comp_rows = comp_rows.push(
            container(
                row![
                    text(comp.cached_name.as_deref().unwrap_or(&comp.uid))
                        .font(fonts::UI_SEMIBOLD)
                        .size(13)
                        .color(p.text_primary),
                    badge(&comp.uid, p.text_secondary, true),
                    space::horizontal(),
                    badge(comp.version.as_deref().unwrap_or("latest"), p.accent_top, true),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(theme::subtle_row_style(p)),
        );
    }

    scrollable(column![card, comp_rows].spacing(12))
        .height(Length::Fill)
        .style(theme::scrollable_style(p))
        .into()
}

fn view_settings_tab<'a>(
    app: &'a App,
    detail: &'a InstanceDetailState,
    p: ThemePalette,
) -> Element<'a, Message> {
    let general = container(
        column![
            row![
                column![
                    text("Назва інстансу").size(11).color(p.text_secondary),
                    text_input("Назва", &detail.edit_name)
                        .padding([8, 10])
                        .style(theme::input_style(p))
                        .on_input(Message::DetailNameChanged),
                ]
                .spacing(4)
                .width(Length::FillPortion(2)),
                column![
                    text("Група").size(11).color(p.text_secondary),
                    text_input("Survival", &detail.edit_group)
                        .padding([8, 10])
                        .style(theme::input_style(p))
                        .on_input(Message::DetailGroupChanged),
                ]
                .spacing(4)
                .width(Length::FillPortion(1)),
            ]
            .spacing(10),
            text_input("Нотатки…", &detail.edit_notes)
                .padding([8, 10])
                .style(theme::input_style(p))
                .on_input(Message::DetailNotesChanged),
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .padding(14)
    .style(theme::subtle_row_style(p));

    let mut found_java = row![text("Знайдені Java:").size(11).color(p.text_secondary)]
        .spacing(6)
        .align_y(Alignment::Center);
    for j in app.java_installs.iter().take(4) {
        found_java = found_java.push(
            button(text(format!("Java {} ({})", j.major_version, j.version)).font(fonts::MONO).size(10))
                .padding([3, 8])
                .style(theme::pill_button_style(
                    p,
                    detail.edit_java_path == j.path.display().to_string(),
                ))
                .on_press(Message::DetailJavaPathChanged(j.path.display().to_string())),
        );
    }

    let auto_ram_banner: Element<'_, Message> =
        if !detail.edit_use_custom_mem && app.global_config.auto_ram_enabled {
            let rec = exm_runtime::tools::recommend_ram_for_instance(
                app.system_ram_mib,
                detail.components.minecraft_version(),
                detail.components.loader().map(|(k, _)| k),
                &detail.mods,
            );
            container(
                row![
                    icon(Icon::Sparkles, 13.0, p.success),
                    text(rec.summary)
                        .font(fonts::UI_REGULAR)
                        .size(11.5)
                        .color(p.text_primary),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(theme::subtle_row_style(p))
            .into()
        } else {
            space::vertical().height(0).into()
        };

    let java_mem = container(
        column![
            row![
                text("Пам'ять JVM та Java")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                space::horizontal(),
                button(
                    text(if detail.edit_use_custom_mem {
                        "Власні ліміти ОЗП ✓"
                    } else if app.global_config.auto_ram_enabled {
                        "Авто-підбір ОЗП ✓"
                    } else {
                        "Глобальні ліміти ОЗП"
                    })
                    .size(11),
                )
                .padding([4, 10])
                .style(theme::pill_button_style(p, detail.edit_use_custom_mem))
                .on_press(Message::DetailToggleCustomMem(!detail.edit_use_custom_mem)),
            ]
            .align_y(Alignment::Center),
            auto_ram_banner,
            row![
                text_input("Min MiB", &detail.edit_min_mem)
                    .font(fonts::MONO)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailMinMemChanged),
                text_input("Max MiB", &detail.edit_max_mem)
                    .font(fonts::MONO)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailMaxMemChanged),
                button(text("4 ГБ").font(fonts::MONO).size(11))
                    .padding([6, 10])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::DetailMemPreset(1024, 4096)),
                button(text("6 ГБ").font(fonts::MONO).size(11))
                    .padding([6, 10])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::DetailMemPreset(1024, 6144)),
                button(text("8 ГБ").font(fonts::MONO).size(11))
                    .padding([6, 10])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::DetailMemPreset(2048, 8192)),
            ]
            .spacing(6),
            row![
                text_input("Автодобір Java або шлях до java", &detail.edit_java_path)
                    .font(fonts::MONO)
                    .size(12)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailJavaPathChanged),
                button(text("Обрати…").size(12))
                    .padding([7, 12])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::DetailPickJavaBinary),
                button(
                    text(if detail.edit_auto_java {
                        "Авто-Java ✓"
                    } else {
                        "Авто-Java"
                    })
                    .size(11),
                )
                .padding([6, 10])
                .style(theme::pill_button_style(p, detail.edit_auto_java))
                .on_press(Message::DetailToggleAutoJava(!detail.edit_auto_java)),
            ]
            .spacing(6),
            found_java,
            text_input("Додаткові JVM-аргументи (напр. -XX:+UseG1GC)", &detail.edit_jvm_args)
                .font(fonts::MONO)
                .size(12)
                .padding([7, 10])
                .style(theme::input_style(p))
                .on_input(Message::DetailJvmArgsChanged),
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .padding(14)
    .style(theme::subtle_row_style(p));

    let hooks = container(
        column![
            row![
                text_input("Ширина", &detail.edit_width)
                    .font(fonts::MONO)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailWidthChanged),
                text("×").color(p.text_secondary),
                text_input("Висота", &detail.edit_height)
                    .font(fonts::MONO)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailHeightChanged),
                button(
                    text(if detail.edit_fullscreen {
                        "Повний екран ✓"
                    } else {
                        "Віконний режим"
                    })
                    .size(12),
                )
                .padding([7, 12])
                .style(theme::pill_button_style(p, detail.edit_fullscreen))
                .on_press(Message::DetailToggleFullscreen(!detail.edit_fullscreen)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text_input("Wrapper (gamemoderun / prime-run)", &detail.edit_wrapper)
                .font(fonts::MONO)
                .size(12)
                .padding([7, 10])
                .style(theme::input_style(p))
                .on_input(Message::DetailWrapperChanged),
            row![
                text_input("Pre-launch команда", &detail.edit_pre_launch)
                    .font(fonts::MONO)
                    .size(12)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailPreLaunchChanged),
                text_input("Post-exit команда", &detail.edit_post_exit)
                    .font(fonts::MONO)
                    .size(12)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::DetailPostExitChanged),
            ]
            .spacing(8),
            row![
                space::horizontal(),
                button(text("Зберегти налаштування").font(fonts::UI_SEMIBOLD).size(13))
                    .padding([8, 20])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::SaveInstanceConfig),
            ],
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .padding(14)
    .style(theme::subtle_row_style(p));

    let mut skin_pills = row![
        button(text("Як в акаунті").size(11))
            .padding([5, 10])
            .style(theme::pill_button_style(p, detail.edit_skin_override.is_none()))
            .on_press(Message::DetailSkinOverrideChanged(None)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    for skin in &app.wardrobe.skins {
        let selected = detail.edit_skin_override.as_deref() == Some(skin.id.as_str());
        skin_pills = skin_pills.push(
            button(text(&skin.name).size(11))
                .padding([5, 10])
                .style(theme::pill_button_style(p, selected))
                .on_press(Message::DetailSkinOverrideChanged(Some(skin.id.clone()))),
        );
    }

    let mut cape_pills = row![
        button(text("Як в акаунті").size(11))
            .padding([5, 10])
            .style(theme::pill_button_style(p, detail.edit_cape_override.is_none()))
            .on_press(Message::DetailCapeOverrideChanged(None)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    for cape in &app.wardrobe.capes {
        let selected = detail.edit_cape_override.as_deref() == Some(cape.id.as_str());
        cape_pills = cape_pills.push(
            button(text(&cape.name).size(11))
                .padding([5, 10])
                .style(theme::pill_button_style(p, selected))
                .on_press(Message::DetailCapeOverrideChanged(Some(cape.id.clone()))),
        );
    }

    let cosmetics = container(
        column![
            row![
                text("Вигляд персонажа для збірки")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                space::horizontal(),
                text("Опційно перевизначає скін/плащ акаунта")
                    .size(11)
                    .color(p.text_dim),
            ]
            .align_y(Alignment::Center),
            column![
                text("Скін").size(11).color(p.text_secondary),
                skin_pills.wrap(),
            ]
            .spacing(5),
            column![
                text("Плащ").size(11).color(p.text_secondary),
                cape_pills.wrap(),
            ]
            .spacing(5),
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .padding(14)
    .style(theme::subtle_row_style(p));

    scrollable(column![general, cosmetics, java_mem, hooks].spacing(10))
        .height(Length::Fill)
        .style(theme::scrollable_style(p))
        .into()
}

fn view_console_tab<'a>(
    app: &'a App,
    inst_id: InstanceId,
    p: ThemePalette,
) -> Element<'a, Message> {
    let logs = app.instance_logs.get(&inst_id);
    let filter_lc = app.log_filter.trim().to_ascii_lowercase();

    let mut controls = row![
        text_input("Пошук у логах…", &app.log_filter)
            .font(fonts::MONO)
            .size(12)
            .padding([7, 10])
            .style(theme::input_style(p))
            .on_input(Message::LogFilterChanged),
        button(text("Усі").size(11))
            .padding([5, 10])
            .style(theme::pill_button_style(p, app.log_level_filter.is_none()))
            .on_press(Message::LogLevelFilter(None)),
        button(text("WARN+").size(11))
            .padding([5, 10])
            .style(theme::pill_button_style(
                p,
                app.log_level_filter == Some(LogLevel::Warn),
            ))
            .on_press(Message::LogLevelFilter(Some(LogLevel::Warn))),
        button(text("ERROR").size(11))
            .padding([5, 10])
            .style(theme::pill_button_style(
                p,
                app.log_level_filter == Some(LogLevel::Error),
            ))
            .on_press(Message::LogLevelFilter(Some(LogLevel::Error))),
        button(text("Очистити").size(12))
            .padding([6, 11])
            .style(theme::secondary_button_style(p))
            .on_press(Message::ClearLogs(inst_id)),
        button(text("↑ mclo.gs").font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 13])
            .style(theme::primary_button_style(p))
            .on_press(Message::UploadLogsToMclogs(inst_id)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if let Some(url) = &app.last_mclogs_url {
        controls = controls.push(
            button(text("Відкрити ↗").font(fonts::MONO).size(11))
                .padding([5, 10])
                .style(theme::success_button_style(p))
                .on_press(Message::OpenExternalUrl(url.clone())),
        );
    }

    let mut log_col = column![].spacing(2);
    if let Some(entries) = logs {
        for entry in entries.iter().rev().take(400).rev() {
            if let Some(min_lvl) = app.log_level_filter
                && entry.level < min_lvl
            {
                continue;
            }
            if !filter_lc.is_empty() && !entry.text.to_ascii_lowercase().contains(&filter_lc) {
                continue;
            }
            let color = match entry.level {
                LogLevel::Fatal | LogLevel::Error => p.danger,
                LogLevel::Warn => p.warn,
                LogLevel::Info => p.text_primary,
                LogLevel::Debug | LogLevel::Trace => p.text_dim,
            };
            log_col = log_col.push(text(&entry.text).font(fonts::MONO).size(11.5).color(color));
        }
    } else {
        log_col = log_col.push(
            text("Консоль порожня — натисни «▷ Грати», щоб бачити живий вивід гри.")
                .font(fonts::MONO)
                .size(12)
                .color(p.text_dim),
        );
    }

    let console_box = container(
        scrollable(log_col)
            .height(Length::Fill)
            .style(theme::scrollable_style(p)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(12)
    .style(theme::console_box_style(p));

    column![controls, console_box]
        .spacing(10)
        .height(Length::Fill)
        .into()
}

fn view_active_task_bar<'a>(p: ThemePalette, task: &'a ActiveTask) -> Element<'a, Message> {
    let stage_label = match task.stage {
        TaskStage::Queued => "У черзі",
        TaskStage::ResolvingMetadata => "Отримання метаданих",
        TaskStage::Downloading => "Завантаження файлів",
        TaskStage::Verifying => "Перевірка хешів кешу",
        TaskStage::Extracting => "Розпакування",
        TaskStage::Installing => "Встановлення лоадера",
        TaskStage::ProvisioningJava => "Встановлення Java",
        TaskStage::Launching => "Запуск",
        TaskStage::Syncing => "Синхронізація модів",
        TaskStage::Finalizing => "Завершення",
    };

    let (target_pct, bytes_label) = match task.bytes_total {
        Some(total) if total > 0 => {
            let ratio = (task.bytes_done as f32 / total as f32).clamp(0.0, 1.0);
            (
                ratio * 100.0,
                format!(
                    "{} / {} ({:.0}%)",
                    format_bytes(task.bytes_done),
                    format_bytes(total),
                    ratio * 100.0
                ),
            )
        }
        _ => (18.0, stage_label.to_owned()),
    };
    let pct = if task.display_progress > 0.1 {
        task.display_progress.clamp(0.0, 100.0)
    } else {
        target_pct
    };

    container(
        column![
            row![
                column![
                    text(&task.title)
                        .font(fonts::UI_SEMIBOLD)
                        .size(12.5)
                        .color(p.text_primary),
                    text(format!("{stage_label} · {bytes_label}"))
                        .font(fonts::MONO)
                        .size(11)
                        .color(p.text_secondary),
                ]
                .spacing(2),
                space::horizontal(),
                button(text("Скасувати").font(fonts::UI_SEMIBOLD).size(11))
                    .padding([5, 11])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::CancelTask(task.task_id)),
            ]
            .align_y(Alignment::Center),
            progress_bar(0.0..=100.0, pct)
                .girth(6)
                .style(theme::progress_bar_style(p)),
        ]
        .spacing(7),
    )
    .width(Length::Fill)
    .padding([10, 14])
    .style(theme::card_style(p))
    .into()
}
