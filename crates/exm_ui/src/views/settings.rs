//! Екран глобальних налаштувань (`config.toml`):
//! - 4 теми з живим прев'ю («Graphite Aurora» за замовчуванням, «Midnight Amber», «Вечір», «Світла»);
//! - Повзунок ОЗП з автоматичним визначенням RAM ПК + pill-тумблери GPU/згортання;
//! - Динамічний Java Manager (Adoptium `/v3/info/available_releases` включно з Java 25+, без дублів, із видаленням і додаванням власної Java);
//! - Smart Download Watcher (без жодних полів API-ключів чи Azure Client ID!).

use iced::widget::{button, column, container, row, scrollable, slider, space, text, text_input};
use iced::{Alignment, Element, Length};

use exm_core::config::JvmProfile;
use exm_core::model::JavaSource;

use crate::app::App;
use crate::design::fonts;
use crate::design::icons::{Icon, icon};
use crate::design::theme::{self, BackgroundStyle, ThemeKind, ThemePalette};
use crate::design::widgets::{hairline, pill_toggle, reticle_overlay, with_tooltip};
use crate::state::Message;
use crate::views::{badge, format_bytes};

pub fn view_settings(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let draft = &app.settings_draft;
    let t = app.tr();

    let header = row![
        column![
            text(t.settings_title)
                .font(fonts::UI_SEMIBOLD)
                .size(24)
                .color(p.text_primary),
            text(format!("{}: {}", t.settings_data_dir, app.data_dir_label))
                .font(fonts::MONO)
                .size(11)
                .color(p.text_dim),
        ]
        .spacing(3),
        space::horizontal(),
        container(
            row![
                icon(Icon::Check, 13.0, p.success),
                text(t.settings_autosave)
                    .font(fonts::UI_SEMIBOLD)
                    .size(12)
                    .color(p.success),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([7, 13])
        .style(theme::pill_badge_style(p.success)),
    ]
    .align_y(Alignment::Center);

    // 1. Картки вибору теми (7 пресетів у 2 охайних ряди) + стиль фону (Арт-фон / Градієнт)
    let build_theme_card = |tk: ThemeKind| -> Element<'_, Message> {
        let preview_p = ThemePalette::for_kind(tk);
        let active = app.theme_kind == tk;

        let swatch = container(
            row![
                text(tk.label())
                    .font(fonts::UI_SEMIBOLD)
                    .size(13.5)
                    .color(preview_p.text_primary),
                space::horizontal(),
                badge(
                    if active { "Активна" } else { "Обрати" },
                    preview_p.accent_solid,
                    false,
                ),
            ]
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([10, 12])
        .style(theme::hero_preview_style(preview_p));

        let card_btn = button(
            column![
                swatch,
                text(tk.subtitle())
                    .font(fonts::UI_REGULAR)
                    .size(11)
                    .color(p.text_secondary),
            ]
            .spacing(7),
        )
        .width(Length::Fill)
        .padding(9)
        .style(theme::instance_card_button_style(p, active))
        .on_press(Message::SetTheme(tk));

        container(reticle_overlay(card_btn, p, active))
            .width(Length::FillPortion(1))
            .into()
    };

    let mut theme_grid = column![].spacing(10).width(Length::Fill);
    for chunk in ThemeKind::ALL.chunks(3) {
        let mut r = row![].spacing(10).width(Length::Fill);
        for &tk in chunk {
            r = r.push(build_theme_card(tk));
        }
        theme_grid = theme_grid.push(r);
    }

    let bg_mode_row = row![
        text(t.bg_style_label)
            .font(fonts::UI_REGULAR)
            .size(12.5)
            .color(p.text_secondary),
        button(text(t.bg_artwork).font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 13])
            .style(theme::pill_button_style(
                p,
                app.background_style == BackgroundStyle::Artwork,
            ))
            .on_press(Message::SetBackgroundStyle(BackgroundStyle::Artwork)),
        button(text(t.bg_gradient).font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 13])
            .style(theme::pill_button_style(
                p,
                app.background_style == BackgroundStyle::Gradient,
            ))
            .on_press(Message::SetBackgroundStyle(BackgroundStyle::Gradient)),
        space::horizontal(),
        text(t.live_wallpaper_label)
            .font(fonts::UI_REGULAR)
            .size(12.5)
            .color(p.text_secondary),
        pill_toggle(
            draft.animated_wallpaper,
            p,
            Message::SettingsToggleAnimatedWallpaper(!draft.animated_wallpaper),
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let lang_row = row![
        text(t.lang_label)
            .font(fonts::UI_REGULAR)
            .size(12.5)
            .color(p.text_secondary),
        button(text(t.lang_auto).font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 13])
            .style(theme::pill_button_style(p, draft.language.is_none()))
            .on_press(Message::SettingsLanguageSelected(None)),
        button(text(t.lang_uk).font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 13])
            .style(theme::pill_button_style(
                p,
                draft.language.as_deref() == Some("uk"),
            ))
            .on_press(Message::SettingsLanguageSelected(Some("uk".to_owned()))),
        button(text(t.lang_en).font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 13])
            .style(theme::pill_button_style(
                p,
                draft.language.as_deref() == Some("en"),
            ))
            .on_press(Message::SettingsLanguageSelected(Some("en".to_owned()))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let appearance_card = container(
        column![
            row![
                icon(Icon::Palette, 16.0, p.accent_solid),
                text(t.appearance_title)
                    .font(fonts::UI_SEMIBOLD)
                    .size(15)
                    .color(p.text_primary),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            theme_grid,
            hairline(p),
            bg_mode_row,
            lang_row,
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style(p));

    // 2. Пам'ять (повзунки з урахуванням реальної ОЗП ПК), потоки, GPU, згортання
    let total_ram = app.system_ram_mib.max(4096);
    let safe_max_ram = ((total_ram as f32) * 0.75) as u32;
    let slider_ceil = total_ram.saturating_sub(1024).clamp(2048, 32_768);
    let max_val = draft.max_mem_mib.clamp(512, slider_ceil);
    let min_val = draft.min_mem_mib.clamp(256, max_val);
    let ram_safe = max_val <= safe_max_ram;

    let gameplay_card = container(
        column![
            row![
                icon(Icon::Sliders, 16.0, p.accent_solid),
                text("Пам'ять і продуктивність")
                    .font(fonts::UI_SEMIBOLD)
                    .size(15)
                    .color(p.text_primary),
                space::horizontal(),
                badge(
                    format!("Система: {:.1} ГБ ОЗП", total_ram as f32 / 1024.0),
                    p.info,
                    true,
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                column![
                    text("Автоматичний підбір ОЗП під кожну збірку")
                        .font(fonts::UI_REGULAR)
                        .size(13)
                        .color(p.text_primary),
                    text("Сам розраховує пам'ять на основі встановлених модів і лоадера, гарантовано залишаючи щонайменше 25% ОЗП системі.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.auto_ram_enabled,
                    p,
                    Message::SettingsToggleAutoRam(!draft.auto_ram_enabled),
                ),
            ]
            .align_y(Alignment::Center),
            hairline(p),
            row![
                column![
                    text("Режим слабкого ПК (економія ресурсів)")
                        .font(fonts::UI_REGULAR)
                        .size(13)
                        .color(p.text_primary),
                    text("Вимикає анімації й важкі фони, обмежує потоки завантаження до 6 та згортає лаунчер під час гри. Анімації також автоматично стають на паузу, коли вікно неактивне.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.low_spec_mode,
                    p,
                    Message::SettingsToggleLowSpecMode(!draft.low_spec_mode),
                ),
            ]
            .align_y(Alignment::Center),
            hairline(p),
            column![
                row![
                    text(if draft.auto_ram_enabled {
                        "Запасний ліміт пам'яті (якщо авто-підбір вимкнено)"
                    } else {
                        "Максимум пам'яті для гри"
                    })
                        .font(fonts::UI_REGULAR)
                        .size(12.5)
                        .color(p.text_secondary),
                    space::horizontal(),
                    text(format!(
                        "{} MiB ({:.1} ГБ)",
                        max_val,
                        max_val as f32 / 1024.0
                    ))
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(if ram_safe { p.accent_solid } else { p.warn }),
                    badge(
                        if ram_safe {
                            "Оптимально"
                        } else {
                            "Вище 75% ОЗП"
                        },
                        if ram_safe { p.success } else { p.warn },
                        false,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                slider(512..=slider_ceil, max_val, Message::SettingsMaxMemSlider)
                    .step(256u32)
                    .style(theme::slider_style(p)),
            ]
            .spacing(6),
            column![
                row![
                    text("Стартова пам'ять при запуску")
                        .font(fonts::UI_REGULAR)
                        .size(12)
                        .color(p.text_secondary),
                    space::horizontal(),
                    text(format!("{} MiB", min_val))
                        .font(fonts::MONO)
                        .size(12)
                        .color(p.text_secondary),
                ]
                .align_y(Alignment::Center),
                slider(256..=max_val.max(512), min_val, Message::SettingsMinMemSlider)
                    .step(256u32)
                    .style(theme::slider_style(p)),
            ]
            .spacing(5),
            hairline(p),
            with_tooltip(
                row![
                    column![
                        text("Дискретна відеокарта")
                            .font(fonts::UI_REGULAR)
                            .size(13)
                            .color(p.text_primary),
                        text("Задіює вашу основну відеокарту для кращої швидкодії в грі.")
                            .size(11.5)
                            .color(p.text_dim),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    pill_toggle(
                        draft.prefer_discrete_gpu,
                        p,
                        Message::SettingsToggleDiscreteGpu(!draft.prefer_discrete_gpu),
                    ),
                ]
                .align_y(Alignment::Center),
                "Для Linux: автоматично передає DRI_PRIME=1 та __NV_PRIME_RENDER_OFFLOAD=1",
                iced::widget::tooltip::Position::Top,
                p,
            ),
            hairline(p),
            row![
                column![
                    text("Згортати лаунчер під час гри")
                        .font(fonts::UI_REGULAR)
                        .size(13)
                        .color(p.text_primary),
                    text("Ховає вікно лаунчера, щойно запускається Minecraft.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.hide_on_launch,
                    p,
                    Message::SettingsToggleHideOnLaunch(!draft.hide_on_launch),
                ),
            ]
            .align_y(Alignment::Center),
            hairline(p),
            row![
                column![
                    text("Підтримка HD-скінів у грі")
                        .font(fonts::UI_REGULAR)
                        .size(13)
                        .color(p.text_primary),
                    text("Дозволяє бачити скіни високої чіткості (до 512×512) та HD-плащі без додаткових модів.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.enable_hd_skins,
                    p,
                    Message::SettingsToggleHdSkins(!draft.enable_hd_skins),
                ),
            ]
            .align_y(Alignment::Center),
            hairline(p),
            column![
                text("Оптимізація пам'яті та плавності гри")
                    .font(fonts::UI_REGULAR)
                    .size(13)
                    .color(p.text_primary),
                text(draft.jvm_profile.description())
                    .size(11.5)
                    .color(p.text_dim),
                {
                    let mut prof_row = row![].spacing(6).align_y(Alignment::Center);
                    for &prof in JvmProfile::ALL {
                        let active = draft.jvm_profile == prof;
                        prof_row = prof_row.push(
                            button(text(prof.display_name()).size(11.5))
                                .padding([5, 11])
                                .style(theme::pill_button_style(p, active))
                                .on_press(Message::SettingsJvmProfileSelected(prof)),
                        );
                    }
                    prof_row
                },
            ]
            .spacing(6),
            hairline(p),
            row![
                column![
                    text("Вимкнути телеметрію гри")
                        .font(fonts::UI_REGULAR)
                        .size(13)
                        .color(p.text_primary),
                    text("Блокує відправлення діагностичних даних і знімає зайві обмеження серверів.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.disable_telemetry,
                    p,
                    Message::SettingsToggleDisableTelemetry(!draft.disable_telemetry),
                ),
            ]
            .align_y(Alignment::Center),
            hairline(p),
            row![
                column![
                    text("Статус у Discord")
                        .font(fonts::UI_REGULAR)
                        .size(13)
                        .color(p.text_primary),
                    text("Показує у профілі Discord активну збірку, версію Minecraft та час у грі.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.enable_discord_rpc,
                    p,
                    Message::SettingsToggleDiscordRpc(!draft.enable_discord_rpc),
                ),
            ]
            .align_y(Alignment::Center),
            hairline(p),
            row![
                column![
                    text("Швидкість завантаження (потоків: 1–32)")
                        .font(fonts::UI_REGULAR)
                        .size(13)
                        .color(p.text_primary),
                    text("Скільки файлів гри качати одночасно — більше значення прискорює завантаження.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                text_input("24", &draft.max_downloads)
                    .font(fonts::MONO)
                    .size(12.5)
                    .width(74)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::SettingsMaxDownloadsChanged),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style(p));

    // 3. Динамічний Java Manager (Adoptium API v3 — без хардкоду, без дублів, із видаленням!)
    let release_list: &[u32] = if draft.show_all_java_releases {
        &app.java_releases.available_releases
    } else {
        &app.java_releases.available_lts_releases
    };

    let mut adoptium_row = row![].spacing(7).align_y(Alignment::Center);
    for &ver in release_list {
        let is_managed = app
            .java_installs
            .iter()
            .any(|j| j.source == JavaSource::Managed && j.major_version == ver);
        let is_downloading = app.java_provisioning.contains(&ver);
        let is_lts = app.java_releases.available_lts_releases.contains(&ver);

        let chip: Element<'_, Message> = if is_downloading {
            button(
                row![
                    icon(Icon::Download, 13.0, p.accent_solid),
                    text(format!("Java {ver}…")).font(fonts::MONO).size(11.5),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([6, 11])
            .style(theme::secondary_button_style(p))
            .into()
        } else if is_managed {
            container(
                row![
                    icon(Icon::Check, 13.0, p.success),
                    text(format!("Java {ver}")).font(fonts::MONO).size(11.5).color(p.success),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([6, 11])
            .style(theme::pill_badge_style(p.success))
            .into()
        } else {
            let lbl = if is_lts {
                format!("Java {ver} LTS")
            } else {
                format!("Java {ver}")
            };
            let is_primary = ver == app.java_releases.most_recent_lts;
            let content = row![
                icon(
                    Icon::Download,
                    13.0,
                    if is_primary {
                        p.text_inverse
                    } else {
                        p.text_primary
                    },
                ),
                text(lbl).font(fonts::MONO).size(11.5),
            ]
            .spacing(5)
            .align_y(Alignment::Center);

            if is_primary {
                button(content)
                    .padding([6, 12])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::ProvisionJava(ver))
                    .into()
            } else {
                button(content)
                    .padding([6, 12])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::ProvisionJava(ver))
                    .into()
            }
        };
        adoptium_row = adoptium_row.push(chip);
    }

    let mut java_list = column![].spacing(0);
    if app.java_installs.is_empty() {
        java_list = java_list.push(
            container(
                text("На комп'ютері ще не знайдено Java — натисніть «Сканувати» або завантажте потрібну версію вище.")
                    .size(12.5)
                    .color(p.warn),
            )
            .padding([10, 4]),
        );
    } else {
        for (idx, j) in app.java_installs.iter().enumerate() {
            if idx > 0 {
                java_list = java_list.push(hairline(p));
            }
            let (src_label, src_color) = match j.source {
                JavaSource::Managed => (
                    match j.size_bytes {
                        Some(sz) => format!("Керована · {}", format_bytes(sz)),
                        None => "Керована".to_owned(),
                    },
                    p.accent_solid,
                ),
                JavaSource::Custom => ("Власна".to_owned(), p.info),
                JavaSource::System => ("Системна".to_owned(), p.text_dim),
            };

            let mut row_el = row![
                badge(format!("Java {}", j.major_version), p.accent_solid, true),
                column![
                    row![
                        text(&j.version)
                            .font(fonts::MONO)
                            .size(12.5)
                            .color(p.text_primary),
                        text(j.vendor.as_deref().unwrap_or(""))
                            .size(11.5)
                            .color(p.text_secondary),
                        badge(src_label, src_color, false),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                    text(j.path.display().to_string())
                        .font(fonts::MONO)
                        .size(10.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            if j.source != JavaSource::System {
                let btn_label = if j.source == JavaSource::Managed {
                    "Видалити"
                } else {
                    "Прибрати"
                };
                row_el = row_el.push(
                    button(
                        row![
                            icon(Icon::Trash, 13.0, p.danger),
                            text(btn_label).size(11.5),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([5, 10])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::RemoveJava(j.path.clone())),
                );
            }

            java_list = java_list.push(
                container(row_el)
                    .width(Length::Fill)
                    .padding([9, 4]),
            );
        }
    }

    let java_card = container(
        column![
            row![
                icon(Icon::Java, 16.0, p.accent_solid),
                column![
                    text("Версії Java")
                        .font(fonts::UI_SEMIBOLD)
                        .size(15)
                        .color(p.text_primary),
                    text("Потрібна версія Java підтягується автоматично перед запуском гри, або ви можете встановити її тут заздалегідь.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                button(
                    row![
                        icon(Icon::Plus, 13.0, p.text_primary),
                        text("Власна Java…").size(12),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([6, 11])
                .style(theme::secondary_button_style(p))
                .on_press(Message::PickCustomJava),
                button(
                    row![
                        icon(Icon::Refresh, 13.0, p.text_primary),
                        text("Сканувати").size(12),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([6, 11])
                .style(theme::secondary_button_style(p))
                .on_press(Message::DetectJava),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            column![
                row![
                    text("Завантажити версію:")
                        .size(12)
                        .color(p.text_secondary),
                    space::horizontal(),
                    button(
                        text(if draft.show_all_java_releases {
                            "Показати лише LTS"
                        } else {
                            "Усі версії"
                        })
                        .size(11.5),
                    )
                    .padding([5, 10])
                    .style(theme::pill_button_style(p, draft.show_all_java_releases))
                    .on_press(Message::ToggleShowAllJavaReleases),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                adoptium_row.wrap(),
            ]
            .spacing(8),
            hairline(p),
            java_list,
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style(p));

    // 4. Smart Download Watcher (без жодних полів API-ключів!)
    let mut watched_list = column![].spacing(4);
    for (idx, dir) in draft.watched_dirs.iter().enumerate() {
        watched_list = watched_list.push(
            row![
                icon(Icon::Folder, 14.0, p.text_secondary),
                text(dir.display().to_string())
                    .font(fonts::MONO)
                    .size(11.5)
                    .color(p.text_secondary),
                space::horizontal(),
                button(icon(Icon::Close, 12.0, p.danger))
                    .padding([4, 7])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::SettingsRemoveWatchedDir(idx)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    let watcher_card = container(
        column![
            row![
                icon(Icon::Download, 16.0, p.accent_solid),
                column![
                    text("Розумне перехоплення файлів")
                        .font(fonts::UI_SEMIBOLD)
                        .size(15)
                        .color(p.text_primary),
                    text("Стежить за папкою «Завантаження» і пропонує одразу встановити скачані з браузера моди або збірки.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.interceptor_enabled,
                    p,
                    Message::SettingsToggleInterceptor(!draft.interceptor_enabled),
                ),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                button(
                    row![
                        icon(Icon::Plus, 13.0, p.text_primary),
                        text("Додати папку спостереження").size(12),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([6, 12])
                .style(theme::secondary_button_style(p))
                .on_press(Message::SettingsPickWatchedDir),
            ],
            watched_list,
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style(p));

    // 2.5. Системні ігрові інструменти (Linux: Wayland, GameMode, MangoHud) + базовий пресет для нових збірок
    let tools = &app.system_tools;
    let mut integrations_col = column![
        row![
            icon(Icon::Sparkles, 16.0, p.accent_solid),
            text("Ігрові інструменти та базові налаштування")
                .font(fonts::UI_SEMIBOLD)
                .size(15)
                .color(p.text_primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    if tools.is_linux {
        // Нативний Wayland
        let wayland_badge = if tools.wayland_session && tools.wayland_glfw_path.is_some() {
            badge("Wayland готовий", p.success, false)
        } else if tools.wayland_session {
            badge("Системний GLFW не знайдено", p.warn, false)
        } else {
            badge("Сесія X11", p.text_dim, false)
        };
        integrations_col = integrations_col.push(
            row![
                column![
                    row![
                        text("Нативний режим Wayland")
                            .font(fonts::UI_REGULAR)
                            .size(13)
                            .color(p.text_primary),
                        wayland_badge,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text("Запускає Minecraft напряму у Wayland для чіткішого масштабування та меншої затримки вводу.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill_toggle(
                    draft.enable_wayland,
                    p,
                    Message::SettingsToggleWayland(!draft.enable_wayland),
                ),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
        integrations_col = integrations_col.push(hairline(p));

        // GameMode + нативне встановлення
        let gm_status = if tools.gamemode_available {
            badge("Встановлено", p.success, false)
        } else {
            badge("Не встановлено", p.warn, false)
        };
        let mut gm_actions = row![].spacing(8).align_y(Alignment::Center);
        if !tools.gamemode_available {
            let gm_btn = button(
                row![
                    icon(Icon::Download, 12.0, p.accent_solid),
                    text(if app.installing_gamemode {
                        "Встановлюється…"
                    } else {
                        "Встановити GameMode"
                    })
                    .size(11.5),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 11])
            .style(theme::secondary_button_style(p));
            let gm_btn = if !app.installing_gamemode && tools.gamemode_installable {
                gm_btn.on_press(Message::InstallGameMode)
            } else {
                gm_btn
            };
            gm_actions = gm_actions.push(gm_btn);
        }
        gm_actions = gm_actions.push(pill_toggle(
            draft.enable_gamemode,
            p,
            Message::SettingsToggleGameMode(!draft.enable_gamemode),
        ));

        integrations_col = integrations_col.push(
            row![
                column![
                    row![
                        text("Ігровий режим CPU (GameMode)")
                            .font(fonts::UI_REGULAR)
                            .size(13)
                            .color(p.text_primary),
                        gm_status,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text("Автоматично перемикає процесор у високопродуктивний режим під час гри.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                gm_actions,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
        integrations_col = integrations_col.push(hairline(p));

        // MangoHud + нативне портативне завантаження з GitHub Releases
        let mh_status = if tools.mangohud_system {
            badge("Встановлено в системі", p.success, false)
        } else if let Some(ref ver) = tools.mangohud_version {
            badge(format!("Завантажено ({ver})"), p.success, false)
        } else if tools.mangohud_portable_lib.is_some() {
            badge("Портативний готовий", p.success, false)
        } else {
            badge("Не встановлено", p.warn, false)
        };
        let mut mh_actions = row![].spacing(8).align_y(Alignment::Center);
        if !tools.mangohud_system {
            let dl_label = if app.installing_mangohud {
                "Завантаження…"
            } else if tools.mangohud_portable_lib.is_some() {
                "Оновити MangoHud"
            } else {
                "Завантажити MangoHud"
            };
            let mh_btn = button(
                row![
                    icon(Icon::Download, 12.0, p.accent_solid),
                    text(dl_label).size(11.5),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 11])
            .style(theme::secondary_button_style(p));
            let mh_btn = if !app.installing_mangohud {
                mh_btn.on_press(Message::InstallMangoHud)
            } else {
                mh_btn
            };
            mh_actions = mh_actions.push(mh_btn);
        }
        mh_actions = mh_actions.push(pill_toggle(
            draft.enable_mangohud,
            p,
            Message::SettingsToggleMangoHud(!draft.enable_mangohud),
        ));

        integrations_col = integrations_col.push(
            row![
                column![
                    row![
                        text("Оверлей FPS та температур (MangoHud)")
                            .font(fonts::UI_REGULAR)
                            .size(13)
                            .color(p.text_primary),
                        mh_status,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text("Показує FPS, час кадру та навантаження ПК поверх гри. Можна завантажити прямо тут без прав адміністратора.")
                        .size(11.5)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                mh_actions,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
        integrations_col = integrations_col.push(hairline(p));
    }

    // Базові налаштування для нових збірок (options.txt)
    integrations_col = integrations_col.push(
        column![
            text("Стартові налаштування для нових збірок")
                .font(fonts::UI_SEMIBOLD)
                .size(13)
                .color(p.text_primary),
            text("Застосовуються автоматично при першому запуску нової збірки і ніколи не перезаписують уже змінені параметри.")
                .size(11.5)
                .color(p.text_dim),
            row![
                text("Українська мова інтерфейсу")
                    .font(fonts::UI_REGULAR)
                    .size(12.5)
                    .color(p.text_primary)
                    .width(Length::Fill),
                pill_toggle(
                    draft.preset_ukrainian_lang,
                    p,
                    Message::SettingsTogglePresetUkLang(!draft.preset_ukrainian_lang),
                ),
            ]
            .align_y(Alignment::Center),
            row![
                text("Вимкнути автострибок")
                    .font(fonts::UI_REGULAR)
                    .size(12.5)
                    .color(p.text_primary)
                    .width(Length::Fill),
                pill_toggle(
                    draft.preset_disable_auto_jump,
                    p,
                    Message::SettingsTogglePresetNoAutoJump(!draft.preset_disable_auto_jump),
                ),
            ]
            .align_y(Alignment::Center),
            row![
                text("Вимкнути фонову музику меню")
                    .font(fonts::UI_REGULAR)
                    .size(12.5)
                    .color(p.text_primary)
                    .width(Length::Fill),
                pill_toggle(
                    draft.preset_mute_music,
                    p,
                    Message::SettingsTogglePresetMuteMusic(!draft.preset_mute_music),
                ),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(8),
    );

    let integrations_card = container(integrations_col)
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style(p));

    // 5. Оновлення EXMLauncher (GitHub Releases)
    let mut updates_col = column![
        row![
            icon(Icon::Refresh, 16.0, p.accent_solid),
            column![
                text("Оновлення EXMLauncher")
                    .font(fonts::UI_SEMIBOLD)
                    .size(15)
                    .color(p.text_primary),
                text(format!(
                    "Поточна версія: v{} · оновлюється лише сам застосунок, усі збірки, моди й скіни залишаються недоторканими.",
                    app.core_version
                ))
                .size(11.5)
                .color(p.text_dim),
            ]
            .spacing(2)
            .width(Length::Fill),
            button(
                text(if app.checking_app_update {
                    "Перевірка…"
                } else {
                    "Перевірити оновлення"
                })
                .size(12),
            )
            .padding([6, 12])
            .style(theme::secondary_button_style(p))
            .on_press(Message::CheckForUpdates),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        hairline(p),
        row![
            column![
                text("Автоматично перевіряти оновлення при запуску")
                    .font(fonts::UI_REGULAR)
                    .size(13)
                    .color(p.text_primary),
                text("Повідомляє, щойно на GitHub Releases з'явиться нова версія лаунчера.")
                    .size(11.5)
                    .color(p.text_dim),
            ]
            .spacing(2)
            .width(Length::Fill),
            pill_toggle(
                draft.auto_check_updates,
                p,
                Message::SettingsToggleAutoCheckUpdates(!draft.auto_check_updates),
            ),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    if let Some(ref upd) = app.available_update {
        let notes_preview: String = upd
            .release_notes
            .lines()
            .take(5)
            .collect::<Vec<_>>()
            .join("\n");
        let install_btn = button(
            row![
                icon(Icon::Download, 13.0, p.text_inverse),
                text(if app.installing_app_update {
                    "Завантаження та оновлення…"
                } else {
                    "Оновити зараз"
                })
                .font(fonts::UI_SEMIBOLD)
                .size(12)
                .color(p.text_inverse),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([7, 14])
        .style(theme::play_button_style(p));
        let install_btn = if !app.installing_app_update {
            install_btn.on_press(Message::InstallAppUpdate)
        } else {
            install_btn
        };
        updates_col = updates_col.push(hairline(p)).push(
            container(
                column![
                    row![
                        badge(format!("Доступна v{}", upd.latest_version), p.success, true),
                        text(format!("Файл: {}", upd.asset_name))
                            .font(fonts::MONO)
                            .size(11)
                            .color(p.text_dim),
                        space::horizontal(),
                        install_btn,
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    if !notes_preview.is_empty() {
                        text(notes_preview)
                            .size(11.5)
                            .color(p.text_secondary)
                    } else {
                        text("Готово до встановлення без втрати встановлених збірок і налаштувань.")
                            .size(11.5)
                            .color(p.text_secondary)
                    },
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(12)
            .style(theme::subtle_row_style(p)),
        );
    }

    let updates_card = container(updates_col)
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style(p));

    // Цифровий паспорт профілю `.exmpass` (#11)
    let pp = &app.passport_ui;
    let mut passport_col = column![
        row![
            icon(Icon::Archive, 16.0, p.accent_solid),
            text("Цифровий паспорт профілю (.exmpass)")
                .font(fonts::UI_SEMIBOLD)
                .size(15)
                .color(p.text_primary),
            space::horizontal(),
            badge("PBKDF2 + AES-256-GCM", p.info, true),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        text("Переносьте ключі Iroh, друзів, налаштування, скіни й маніфести інстансів без важких .jar.")
            .size(11.5)
            .color(p.text_secondary),
        row![
            button(text("identity.json").size(11))
                .padding([4, 9])
                .style(theme::pill_button_style(p, pp.export_identity))
                .on_press(Message::PassportToggleExportIdentity(!pp.export_identity)),
            button(text("Друзі").size(11))
                .padding([4, 9])
                .style(theme::pill_button_style(p, pp.export_friends))
                .on_press(Message::PassportToggleExportFriends(!pp.export_friends)),
            button(text("config.toml").size(11))
                .padding([4, 9])
                .style(theme::pill_button_style(p, pp.export_config))
                .on_press(Message::PassportToggleExportConfig(!pp.export_config)),
            button(text("Гардероб").size(11))
                .padding([4, 9])
                .style(theme::pill_button_style(p, pp.export_wardrobe))
                .on_press(Message::PassportToggleExportWardrobe(!pp.export_wardrobe)),
            button(text("Маніфести").size(11))
                .padding([4, 9])
                .style(theme::pill_button_style(p, pp.export_instances))
                .on_press(Message::PassportToggleExportInstances(!pp.export_instances)),
        ]
        .spacing(6)
        .wrap(),
        row![
            text_input(
                "Пароль для шифрування identity.json",
                &pp.export_password,
            )
            .secure(true)
            .padding([7, 10])
            .style(theme::input_style(p))
            .on_input(Message::PassportExportPasswordChanged),
            button(
                text(if pp.busy {
                    "Обробка…"
                } else {
                    "Експортувати .exmpass"
                })
                .font(fonts::UI_SEMIBOLD)
                .size(12),
            )
            .padding([7, 14])
            .style(theme::primary_button_style(p))
            .on_press(Message::PassportPickExportDest),
            button(text("Імпортувати .exmpass").font(fonts::UI_SEMIBOLD).size(12))
                .padding([7, 14])
                .style(theme::secondary_button_style(p))
                .on_press(Message::PassportPickImportFile),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    if let Some((_, manifest)) = &pp.inspected {
        let mut preview_col = column![
            row![
                badge(
                    format!("Формат v{} · v{}", manifest.format_version, manifest.app_version),
                    p.accent_solid,
                    true
                ),
                text(format!(
                    "{} · файлів: {} · інстансів: {} · скінів: {} · плащів: {}",
                    manifest.exported_at.format("%d.%m.%Y %H:%M"),
                    manifest.files.len(),
                    manifest.instance_ids.len(),
                    manifest.skin_count,
                    manifest.cape_count
                ))
                .font(fonts::MONO)
                .size(10.5)
                .color(p.text_secondary),
                space::horizontal(),
                button(text("✕").size(11))
                    .padding([2, 6])
                    .style(theme::ghost_button_style(p))
                    .on_press(Message::PassportClearInspected),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                button(
                    text(if pp.overwrite_config {
                        "Перезаписати config.toml ✓"
                    } else {
                        "Не чіпати config.toml"
                    })
                    .size(11),
                )
                .padding([4, 9])
                .style(theme::pill_button_style(p, pp.overwrite_config))
                .on_press(Message::PassportToggleOverwriteConfig(!pp.overwrite_config)),
                button(
                    text(if pp.overwrite_identity {
                        "Перезаписати identity.json ✓"
                    } else {
                        "Зберегти наявний identity.json"
                    })
                    .size(11),
                )
                .padding([4, 9])
                .style(theme::pill_button_style(p, pp.overwrite_identity))
                .on_press(Message::PassportToggleOverwriteIdentity(!pp.overwrite_identity)),
            ]
            .spacing(6),
        ]
        .spacing(8);

        if manifest.includes_identity && pp.overwrite_identity {
            preview_col = preview_col.push(
                text_input("Пароль від архіву для identity.json", &pp.import_password)
                    .secure(true)
                    .padding([7, 10])
                    .style(theme::input_style(p))
                    .on_input(Message::PassportImportPasswordChanged),
            );
        }

        preview_col = preview_col.push(
            row![
                space::horizontal(),
                button(text("Підтвердити імпорт").font(fonts::UI_SEMIBOLD).size(12))
                    .padding([7, 16])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::PassportConfirmImport),
            ],
        );

        passport_col = passport_col.push(hairline(p)).push(
            container(preview_col)
                .width(Length::Fill)
                .padding(12)
                .style(theme::subtle_row_style(p)),
        );
    }

    if let Some(err) = &pp.error {
        passport_col = passport_col.push(text(err).size(11.5).color(p.danger));
    } else if let Some(ok) = &pp.status {
        passport_col = passport_col.push(text(ok).size(11.5).color(p.success));
    }

    let passport_card = container(passport_col)
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style(p));

    container(
        scrollable(
            column![
                header,
                appearance_card,
                gameplay_card,
                integrations_card,
                java_card,
                watcher_card,
                passport_card,
                updates_card
            ]
            .spacing(14),
        )
        .height(Length::Fill)
        .style(theme::scrollable_style(p)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(20)
    .style(theme::frosted_sheet_style(p))
    .into()
}
