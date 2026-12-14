//! Модальні вікна (створення інстансу, перехоплення `download-interceptor`, підтвердження видалення),
//! плаваючі тости та картки наступних фаз (Друзі/LAN та Сервери).

use iced::widget::{
    button, column, container, mouse_area, opaque, row, scrollable, space, text, text_input,
};
use iced::{Alignment, Element, Length};

use launcher_core::meta::{VersionEntry, VersionKind};
use launcher_core::model::{
    ArtifactDestination, ArtifactKind, Compatibility, DetectionSignal, InstanceId, LoaderKind,
    SyncDiffEntry, SyncPlan,
};

use crate::app::App;
use crate::design::fonts;
use crate::design::theme::{self, ThemePalette};
use crate::design::widgets::status_dot;
use crate::state::{
    CreateInstanceForm, CreateModalTab, InterceptedModalState, LOADER_CHOICES, Message, Toast,
    ToastKind,
};
use crate::views::{badge, format_bytes};

/// Модалка створення інстансу (з реальним маніфестом Mojang + динамічними версіями лоадера).
pub fn view_create_modal<'a>(
    app: &'a App,
    p: ThemePalette,
    form: &'a CreateInstanceForm,
) -> Element<'a, Message> {
    let header = row![
        text("Додати збірку")
            .font(fonts::UI_SEMIBOLD)
            .size(19)
            .color(p.text_primary),
        space::horizontal(),
        button(text("✕").size(13).center())
            .width(30)
            .height(28)
            .style(theme::titlebar_button_style(p, true))
            .on_press(Message::CloseActiveModal),
    ]
    .align_y(Alignment::Center);

    // Вкладки способу додавання збірки (Ідея #16): створення з нуля або імпорт
    let mut tab_strip = row![].spacing(6).align_y(Alignment::Center);
    for (tab, label) in [
        (CreateModalTab::FromScratch, "З нуля"),
        (CreateModalTab::ImportModpack, ".mrpack / .zip"),
        (CreateModalTab::ImportPrism, "Із Prism"),
        (CreateModalTab::ImportPackwiz, "Packwiz URL"),
    ] {
        tab_strip = tab_strip.push(
            button(text(label).font(fonts::UI_SEMIBOLD).size(12))
                .padding([6, 12])
                .style(theme::pill_button_style(p, form.tab == tab))
                .on_press(Message::FormTabSelected(tab)),
        );
    }
    tab_strip = tab_strip.push(space::horizontal()).push(
        button(text("Знайти модпак ↗").font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 12])
            .style(theme::primary_button_style(p))
            .on_press(Message::OpenModpackCatalogFromCreateModal),
    );

    if form.tab != CreateModalTab::FromScratch {
        let import_body: Element<'_, Message> = match form.tab {
            CreateModalTab::ImportModpack => column![
                text("Імпорт модпаку Modrinth (.mrpack) або CurseForge (.zip)")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                text("Оберіть архів модпаку — EXMLauncher автоматично створить нову збірку, встановить потрібний лоадер і завантажить усі моди.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
                space::vertical().height(6),
                button(text("Обрати файл .mrpack / .zip…").font(fonts::UI_SEMIBOLD).size(13))
                    .padding([10, 18])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::PickModpackImportFile),
            ]
            .spacing(8)
            .into(),
            CreateModalTab::ImportPrism => column![
                text("Імпорт існуючої збірки з Prism Launcher / MultiMC")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                text("Вкажіть папку інстансу Prism (де лежать instance.cfg та mmc-pack.json) — версія, лоадер, моди й конфіги будуть перенесені автоматично.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
                space::vertical().height(6),
                button(text("Обрати папку інстансу Prism…").font(fonts::UI_SEMIBOLD).size(13))
                    .padding([10, 18])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::PickPrismImportDir),
            ]
            .spacing(8)
            .into(),
            CreateModalTab::ImportPackwiz => column![
                text("Імпорт збірки за посиланням Packwiz (pack.toml)")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                text("Вставте пряме посилання на файл pack.toml — усі клієнтські моди та конфіги завантажаться в нову збірку.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
                text_input("https://…/pack.toml", &app.catalog.packwiz_url)
                    .font(fonts::MONO)
                    .size(12.5)
                    .padding([9, 12])
                    .style(theme::input_style(p))
                    .on_input(Message::PackwizUrlChanged)
                    .on_submit(Message::SubmitImportPackwizUrl),
                row![
                    space::horizontal(),
                    button(text("Імпортувати Packwiz").font(fonts::UI_SEMIBOLD).size(13))
                        .padding([9, 18])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::SubmitImportPackwizUrl),
                ],
            ]
            .spacing(10)
            .into(),
            CreateModalTab::FromScratch => unreachable!(),
        };

        let dialog = opaque(
            container(
                column![
                    header,
                    tab_strip,
                    container(import_body)
                        .width(Length::Fill)
                        .padding(16)
                        .style(theme::subtle_row_style(p)),
                    row![
                        space::horizontal(),
                        button(text("Закрити").size(13))
                            .padding([8, 14])
                            .style(theme::secondary_button_style(p))
                            .on_press(Message::CloseActiveModal),
                    ],
                ]
                .spacing(14),
            )
            .width(540)
            .padding(20)
            .style(theme::modal_card_style(p)),
        );

        return mouse_area(
            container(dialog)
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(theme::modal_backdrop_style()),
        )
        .on_press(Message::CloseActiveModal)
        .into();
    }

    let name_field = column![
        text("Назва інстансу")
            .font(fonts::UI_REGULAR)
            .size(12)
            .color(p.text_secondary),
        text_input("Наприклад: Survival Вечір 1.21", &form.name)
            .font(fonts::UI_REGULAR)
            .size(14)
            .padding([9, 12])
            .style(theme::input_style(p))
            .on_input(Message::FormNameChanged)
            .on_submit(Message::SubmitCreateInstance),
    ]
    .spacing(5);

    let version_controls = row![
        text_input("Пошук версії (напр. 1.21)", &form.version_filter)
            .font(fonts::MONO)
            .size(12)
            .padding([7, 10])
            .style(theme::input_style(p))
            .on_input(Message::FormVersionFilterChanged),
        button(
            text(if form.show_snapshots {
                "Snapshots ✓"
            } else {
                "Snapshots"
            })
            .size(12),
        )
        .padding([6, 11])
        .style(theme::pill_button_style(p, form.show_snapshots))
        .on_press(Message::FormToggleSnapshots),
        button(text("↻").font(fonts::MONO).size(13))
            .padding([6, 10])
            .style(theme::secondary_button_style(p))
            .on_press(Message::RefreshVersions),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let filter_lc = form.version_filter.trim().to_ascii_lowercase();
    let filtered_versions: Vec<&VersionEntry> = app
        .versions
        .iter()
        .filter(|v| match v.kind {
            VersionKind::Release => true,
            VersionKind::Snapshot => form.show_snapshots,
            _ => false,
        })
        .filter(|v| filter_lc.is_empty() || v.id.to_ascii_lowercase().contains(&filter_lc))
        .take(60)
        .collect();

    let version_list_body: Element<'_, Message> =
        if app.versions_loading && app.versions.is_empty() {
            container(
                text("Завантаження маніфесту Mojang…")
                    .size(12)
                    .color(p.text_secondary),
            )
            .padding(12)
            .into()
        } else if filtered_versions.is_empty() {
            container(
                text("Версій не знайдено — введи версію вручну нижче.")
                    .size(12)
                    .color(p.text_secondary),
            )
            .padding(12)
            .into()
        } else {
            let mut rows = column![].spacing(4);
            for entry in filtered_versions {
                let selected = form.minecraft_version == entry.id;
                let badge_color = match entry.kind {
                    VersionKind::Release => p.success,
                    VersionKind::Snapshot => p.warn,
                    _ => p.text_secondary,
                };
                rows = rows.push(
                    button(
                        row![
                            text(&entry.id)
                                .font(fonts::MONO)
                                .size(13)
                                .color(p.text_primary),
                            space::horizontal(),
                            badge(entry.kind.display_name(), badge_color, true),
                        ]
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(theme::sheet_tab_style(p, selected))
                    .on_press(Message::FormMcVersionChanged(entry.id.clone())),
                );
            }
            scrollable(rows)
                .height(150)
                .style(theme::scrollable_style(p))
                .into()
        };

    let mc_field = column![
        row![
            text("Версія Minecraft").size(12).color(p.text_secondary),
            space::horizontal(),
            text(format!("Обрано: {}", form.minecraft_version))
                .font(fonts::MONO)
                .size(11)
                .color(p.accent_top),
        ],
        version_controls,
        container(version_list_body)
            .width(Length::Fill)
            .padding(6)
            .style(theme::console_box_style(p)),
        text_input("Або введи версію вручну, напр. 1.21.4", &form.minecraft_version)
            .font(fonts::MONO)
            .size(12)
            .padding([7, 10])
            .style(theme::input_style(p))
            .on_input(Message::FormMcVersionChanged),
    ]
    .spacing(6);

    let mut loader_row = row![].spacing(6);
    for &kind in LOADER_CHOICES {
        let active = form.loader == kind;
        loader_row = loader_row.push(
            button(text(kind.display_name()).size(12))
                .padding([5, 11])
                .style(theme::pill_button_style(p, active))
                .on_press(Message::FormLoaderSelected(kind)),
        );
    }

    let mut body = column![
        header,
        tab_strip,
        name_field,
        mc_field,
        column![
            text("Мод-лоадер").size(12).color(p.text_secondary),
            loader_row,
        ]
        .spacing(6),
    ]
    .spacing(11);

    if form.loader != LoaderKind::Vanilla {
        let mut lcol = column![
            text("Версія лоадера (порожнє = остання сумісна)")
                .size(12)
                .color(p.text_secondary),
            text_input("latest", &form.loader_version)
                .font(fonts::MONO)
                .size(13)
                .padding([8, 12])
                .style(theme::input_style(p))
                .on_input(Message::FormLoaderVersionChanged),
        ]
        .spacing(6);

        if !app.loader_versions.is_empty() {
            let mut chips = row![].spacing(5);
            for v in app.loader_versions.iter().take(5) {
                chips = chips.push(
                    button(text(v).font(fonts::MONO).size(10))
                        .padding([3, 8])
                        .style(theme::pill_button_style(p, form.loader_version == *v))
                        .on_press(Message::FormLoaderVersionChanged(v.clone())),
                );
            }
            lcol = lcol.push(chips);
        }
        body = body.push(lcol);
    }

    body = body.push(
        column![
            text("Група (необов'язково)").size(12).color(p.text_secondary),
            text_input("Наприклад: Збірки", &form.group)
                .size(13)
                .padding([8, 12])
                .style(theme::input_style(p))
                .on_input(Message::FormGroupChanged)
                .on_submit(Message::SubmitCreateInstance),
        ]
        .spacing(5),
    );

    if let Some(err) = &form.error {
        body = body.push(text(err).size(12).color(p.danger));
    }

    let footer = row![
        space::horizontal(),
        button(text("Скасувати").size(13))
            .padding([8, 14])
            .style(theme::secondary_button_style(p))
            .on_press(Message::CloseActiveModal),
        button(text("Створити").font(fonts::UI_SEMIBOLD).size(13))
            .padding([8, 18])
            .style(theme::primary_button_style(p))
            .on_press(Message::SubmitCreateInstance),
    ]
    .spacing(8);

    let dialog = opaque(
        container(body.push(footer))
            .width(540)
            .padding(20)
            .style(theme::modal_card_style(p)),
    );

    mouse_area(
        container(dialog)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::modal_backdrop_style()),
    )
    .on_press(Message::CloseActiveModal)
    .into()
}

/// Модалка перехоплення зовнішнього завантаження (`download-interceptor`).
pub fn view_interceptor_modal<'a>(
    p: ThemePalette,
    modal: &'a InterceptedModalState,
) -> Element<'a, Message> {
    let art = &modal.artifact;
    let title = art
        .metadata
        .as_ref()
        .map(|m| m.title.as_str())
        .unwrap_or(&art.file_name);

    let kind_label = match &art.kind {
        ArtifactKind::Mod { loaders } => {
            if loaders.is_empty() {
                "Мод".to_owned()
            } else {
                let ls: Vec<&str> = loaders.iter().map(|l| l.display_name()).collect();
                format!("Мод ({})", ls.join(" / "))
            }
        }
        ArtifactKind::ResourcePack => "Ресурспак".to_owned(),
        ArtifactKind::ShaderPack => "Шейдерпак".to_owned(),
        ArtifactKind::ModrinthPack => "Модпак Modrinth (.mrpack)".to_owned(),
        ArtifactKind::CurseForgePack => "Модпак CurseForge (.zip)".to_owned(),
        ArtifactKind::PrismInstance => "Експорт Prism Launcher".to_owned(),
    };

    let mut signals_row = row![
        badge(kind_label, p.accent_top, true),
        badge(format_bytes(art.size_bytes), p.text_secondary, true),
    ]
    .spacing(6);

    for sig in art.signals.iter().take(3) {
        match sig {
            DetectionSignal::OsOrigin { domain } => {
                signals_row = signals_row.push(badge(format!("Джерело: {domain}"), p.success, true));
            }
            DetectionSignal::HashMatch { platform } => {
                signals_row =
                    signals_row.push(badge(format!("Хеш: {platform:?}"), p.accent_solid, true));
            }
            DetectionSignal::ArchiveSignature { entry } => {
                signals_row = signals_row.push(badge(entry.as_str(), p.text_secondary, true));
            }
            DetectionSignal::BrowserCompanion { .. } => {
                signals_row = signals_row.push(badge("Browser Companion", p.success, true));
            }
        }
    }

    let mut sug_col = column![].spacing(6);
    if modal.suggestions.is_empty() {
        sug_col = sug_col.push(
            text("Немає створених інстансів — можеш зберегти в локальну мод-базу або імпортувати як новий інстанс.")
                .size(12)
                .color(p.text_secondary),
        );
    } else {
        for s in &modal.suggestions {
            let selected = modal.selected_instance == Some(s.instance_id);
            let (compat_lbl, compat_color) = match s.compatibility {
                Compatibility::Exact => ("Сумісний ✓", p.success),
                Compatibility::Partial => ("Частково", p.warn),
                Compatibility::Incompatible => ("Несумісний", p.danger),
                Compatibility::Unknown => ("Невідомо", p.text_secondary),
            };
            sug_col = sug_col.push(
                button(
                    row![
                        column![
                            text(&s.name)
                                .font(fonts::UI_SEMIBOLD)
                                .size(13)
                                .color(p.text_primary),
                            text(&s.reason)
                                .font(fonts::MONO)
                                .size(11)
                                .color(p.text_secondary),
                        ]
                        .spacing(2),
                        space::horizontal(),
                        badge(compat_lbl, compat_color, false),
                    ]
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::sheet_tab_style(p, selected))
                .on_press(Message::InterceptorSelectInstance(s.instance_id)),
            );
        }
    }

    let options_row = row![
        button(
            text(if modal.delete_source {
                "☑ Видалити оригінал із Завантажень"
            } else {
                "☐ Видалити оригінал із Завантажень"
            })
            .size(11),
        )
        .padding([5, 10])
        .style(theme::pill_button_style(p, modal.delete_source))
        .on_press(Message::InterceptorToggleDeleteSource),
        button(
            text(if modal.remember_dismiss {
                "☑ Не питати знову при ігноруванні"
            } else {
                "☐ Не питати знову при ігноруванні"
            })
            .size(11),
        )
        .padding([5, 10])
        .style(theme::pill_button_style(p, modal.remember_dismiss))
        .on_press(Message::InterceptorToggleRememberDismiss),
    ]
    .spacing(8);

    let mut actions = row![
        button(text("Проігнорувати").size(12))
            .padding([8, 13])
            .style(theme::ghost_button_style(p))
            .on_press(Message::InterceptorDismiss(art.id)),
        space::horizontal(),
        button(text("У мод-базу").size(12))
            .padding([8, 13])
            .style(theme::secondary_button_style(p))
            .on_press(Message::InterceptorApply(
                art.id,
                ArtifactDestination::LocalLibrary,
            )),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if art.kind.is_modpack() {
        actions = actions.push(
            button(text("Імпортувати як інстанс").font(fonts::UI_SEMIBOLD).size(12))
                .padding([8, 15])
                .style(theme::primary_button_style(p))
                .on_press(Message::InterceptorApply(
                    art.id,
                    ArtifactDestination::NewInstance { name: None },
                )),
        );
    }

    if let Some(inst_id) = modal.selected_instance
        && !art.kind.is_modpack()
    {
        actions = actions.push(
            button(text("Перенести в інстанс").font(fonts::UI_SEMIBOLD).size(13))
                .padding([8, 16])
                .style(theme::play_button_style(p))
                .on_press(Message::InterceptorApply(
                    art.id,
                    ArtifactDestination::Instance {
                        instance_id: inst_id,
                    },
                )),
        );
    }

    let dialog = opaque(
        container(
            column![
                row![
                    text("Перехоплено завантаження")
                        .font(fonts::UI_SEMIBOLD)
                        .size(18)
                        .color(p.accent_top),
                    space::horizontal(),
                    button(text("✕").size(13).center())
                        .width(30)
                        .height(28)
                        .style(theme::titlebar_button_style(p, true))
                        .on_press(Message::InterceptorDismiss(art.id)),
                ]
                .align_y(Alignment::Center),
                text(title)
                    .font(fonts::UI_SEMIBOLD)
                    .size(16)
                    .color(p.text_primary),
                text(&art.file_name)
                    .font(fonts::MONO)
                    .size(11)
                    .color(p.text_dim),
                signals_row,
                text("Обери цільовий інстанс:")
                    .size(12)
                    .color(p.text_secondary),
                container(
                    scrollable(sug_col)
                        .height(165)
                        .style(theme::scrollable_style(p)),
                )
                .width(Length::Fill)
                .padding(6)
                .style(theme::console_box_style(p)),
                options_row,
                actions,
            ]
            .spacing(10),
        )
        .width(580)
        .padding(20)
        .style(theme::modal_card_style(p)),
    );

    mouse_area(
        container(dialog)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::modal_backdrop_style()),
    )
    .on_press(Message::InterceptorDismiss(art.id))
    .into()
}

/// Модалка підтвердження видалення інстансу.
pub fn view_confirm_delete_modal<'a>(
    p: ThemePalette,
    id: InstanceId,
    name: &'a str,
) -> Element<'a, Message> {
    let dialog = opaque(
        container(
            column![
                text("Видалити інстанс?")
                    .font(fonts::UI_SEMIBOLD)
                    .size(18)
                    .color(p.danger),
                text(format!(
                    "Інстанс «{name}» разом із його світами, конфігами та локальними файлами буде остаточно видалено. Ваша спільна бібліотека модів залишиться недоторканою."
                ))
                .font(fonts::UI_REGULAR)
                .size(13)
                .color(p.text_secondary),
                row![
                    space::horizontal(),
                    button(text("Скасувати").size(13))
                        .padding([8, 15])
                        .style(theme::secondary_button_style(p))
                        .on_press(Message::CancelDeleteInstance),
                    button(text("Видалити остаточно").font(fonts::UI_SEMIBOLD).size(13))
                        .padding([8, 16])
                        .style(theme::danger_button_style(p))
                        .on_press(Message::ConfirmDeleteInstance(id)),
                ]
                .spacing(8),
            ]
            .spacing(14),
        )
        .width(440)
        .padding(20)
        .style(theme::modal_card_style(p)),
    );

    mouse_area(
        container(dialog)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::modal_backdrop_style()),
    )
    .on_press(Message::CancelDeleteInstance)
    .into()
}

/// Плаваючі тост-сповіщення у правому нижньому куті з адаптивним часом показу, плавним виїздом та перенесенням рядків (#13, #14, #15).
pub fn view_toasts<'a>(
    p: ThemePalette,
    toasts: &'a [Toast],
    animate_motion: bool,
) -> Element<'a, Message> {
    let mut col = column![].spacing(8).align_x(Alignment::End);
    for t in toasts {
        let accent = match t.kind {
            ToastKind::Info => p.accent_solid,
            ToastKind::Success => p.success,
            ToastKind::Warn => p.warn,
            ToastKind::Error => p.danger,
        };
        let slide_y = if animate_motion {
            let age = (t.created_at.elapsed().as_secs_f32() / 0.28).clamp(0.0, 1.0);
            (1.0 - crate::design::motion::ease_out_expo(age)) * 14.0
        } else {
            0.0
        };
        let pill = container(
            row![
                status_dot(accent, 9.0),
                text(&t.message)
                    .font(fonts::UI_REGULAR)
                    .size(12.5)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .width(Length::Fill)
                    .color(p.text_primary),
                button(text("✕").size(11))
                    .padding([2, 6])
                    .style(theme::ghost_button_style(p))
                    .on_press(Message::DismissToast(t.id)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(390.0))
        .max_width(420)
        .padding([10, 14])
        .style(theme::toast_style(p, accent));

        col = col.push(
            container(pill).padding(iced::Padding {
                top: slide_y,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            }),
        );
    }

    container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding([20, 22])
        .into()
}

/// Модалка підтвердження синхронізації мод-бази (Фаза 3: `SyncPlanReady`).
pub fn view_mod_sync_modal<'a>(p: ThemePalette, plan: &'a SyncPlan) -> Element<'a, Message> {
    let s = plan.summary;
    let summary_text = format!(
        "Буде додано {} модів · оновлено {} · тимчасово вимкнено {} · змінено {} конфігів ({})",
        s.to_add,
        s.to_update,
        s.to_disable,
        s.configs_changed,
        format_bytes(s.download_bytes)
    );

    let mut diff_list = column![].spacing(5);
    for entry in &plan.entries {
        let (tag, col, name) = match entry {
            SyncDiffEntry::Missing { remote } => ("+ Додати", p.success, remote.file_name.as_str()),
            SyncDiffEntry::Outdated { remote, .. } => {
                ("↻ Оновити", p.accent_top, remote.file_name.as_str())
            }
            SyncDiffEntry::ExtraToDisable { local_file } => {
                ("⏸ Вимкнути", p.warn, local_file.as_str())
            }
            SyncDiffEntry::ConfigChanged { remote } => {
                ("⚙ Конфіг", p.accent_solid, remote.relative_path.as_str())
            }
        };
        diff_list = diff_list.push(
            row![
                badge(tag, col, true),
                text(name)
                    .font(fonts::MONO)
                    .size(11.5)
                    .color(p.text_primary),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    let dialog = opaque(
        container(
            column![
                row![
                    text("План синхронізації мод-бази")
                        .font(fonts::UI_SEMIBOLD)
                        .size(18)
                        .color(p.accent_top),
                    space::horizontal(),
                    button(text("✕").size(13).center())
                        .width(30)
                        .height(28)
                        .style(theme::titlebar_button_style(p, true))
                        .on_press(Message::CloseSyncModal),
                ]
                .align_y(Alignment::Center),
                text(summary_text)
                    .font(fonts::UI_REGULAR)
                    .size(12.5)
                    .color(p.text_secondary),
                container(
                    scrollable(diff_list)
                        .height(200)
                        .style(theme::scrollable_style(p)),
                )
                .width(Length::Fill)
                .padding(10)
                .style(theme::console_box_style(p)),
                row![
                    space::horizontal(),
                    button(text("Скасувати").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button_style(p))
                        .on_press(Message::CloseSyncModal),
                    button(text("Синхронізувати").font(fonts::UI_SEMIBOLD).size(13))
                        .padding([8, 18])
                        .style(theme::play_button_style(p))
                        .on_press(Message::ExecuteModSync(plan.id)),
                ]
                .spacing(8),
            ]
            .spacing(12),
        )
        .width(560)
        .padding(20)
        .style(theme::modal_card_style(p)),
    );

    mouse_area(
        container(dialog)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::modal_backdrop_style()),
    )
    .on_press(Message::CloseSyncModal)
    .into()
}

/// Модалка клонування (дублювання) інстансу (Ідея #11).
pub fn view_duplicate_modal<'a>(
    p: ThemePalette,
    dup: &'a crate::state::DuplicateModalState,
) -> Element<'a, Message> {
    let dialog = opaque(
        container(
            column![
                row![
                    text(format!("Дублювати «{}»", dup.source_name))
                        .font(fonts::UI_SEMIBOLD)
                        .size(18)
                        .color(p.text_primary),
                    space::horizontal(),
                    button(text("✕").size(13).center())
                        .width(30)
                        .height(28)
                        .style(theme::titlebar_button_style(p, true))
                        .on_press(Message::CloseDuplicateModal),
                ]
                .align_y(Alignment::Center),
                text("Спільні моди підключаться без дублювання місця на диску, а налаштування й конфіги скопіюються окремо.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
                text_input("Назва нової копії…", &dup.new_name)
                    .font(fonts::UI_REGULAR)
                    .size(13)
                    .padding([8, 12])
                    .style(theme::input_style(p))
                    .on_input(Message::DupNameChanged)
                    .on_submit(Message::SubmitDuplicateInstance),
                row![
                    text("Копіювати також збережені світи (saves/)")
                        .font(fonts::UI_REGULAR)
                        .size(12.5)
                        .color(p.text_primary),
                    space::horizontal(),
                    crate::design::widgets::pill_toggle(
                        dup.copy_saves,
                        p,
                        Message::DupCopySavesToggled(!dup.copy_saves),
                    ),
                ]
                .align_y(Alignment::Center),
                row![
                    space::horizontal(),
                    button(text("Скасувати").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button_style(p))
                        .on_press(Message::CloseDuplicateModal),
                    button(text("Клонувати").font(fonts::UI_SEMIBOLD).size(13))
                        .padding([8, 18])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::SubmitDuplicateInstance),
                ]
                .spacing(8),
            ]
            .spacing(12),
        )
        .width(460)
        .padding(20)
        .style(theme::modal_card_style(p)),
    );

    mouse_area(
        container(dialog)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::modal_backdrop_style()),
    )
    .on_press(Message::CloseDuplicateModal)
    .into()
}
