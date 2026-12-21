//! Екрани каталогу модів (Modrinth API v2 + CurseForge API v1) та локальної мод-бази (`store/mods/`).

use iced::widget::{button, column, container, image, row, scrollable, space, text, text_input};
use iced::{Alignment, ContentFit, Element, Length};

use exm_core::model::{ContentPlatform, ContentType};

use crate::app::App;
use crate::design::fonts;
use crate::design::icons::{Icon, icon};
use crate::design::theme::{self, ThemePalette};
use crate::design::widgets::reticle_overlay;
use crate::state::Message;
use crate::views::{badge, format_bytes, format_downloads};

fn norm_mod_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn view_catalog(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let cat = &app.catalog;

    let target_inst = cat
        .target_instance
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.selected_instance.and_then(|id| app.instances.iter().find(|i| i.id == id)))
        .or_else(|| app.instances.first());

    let mut header = row![
        text("Каталог контенту")
            .font(fonts::UI_SEMIBOLD)
            .size(24)
            .color(p.text_primary),
        space::horizontal(),
        button(text("Modrinth").font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 14])
            .style(theme::pill_button_style(
                p,
                cat.platform == ContentPlatform::Modrinth,
            ))
            .on_press(Message::CatalogPlatformSelected(ContentPlatform::Modrinth)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if app.curseforge_configured {
        header = header.push(
            button(text("CurseForge").font(fonts::UI_SEMIBOLD).size(12))
                .padding([6, 13])
                .style(theme::pill_button_style(
                    p,
                    cat.platform == ContentPlatform::CurseForge,
                ))
                .on_press(Message::CatalogPlatformSelected(ContentPlatform::CurseForge)),
        );
    }
    for (plat, label) in [
        (ContentPlatform::Ftb, "FTB"),
        (ContentPlatform::GitHub, "GitHub"),
        (ContentPlatform::Hangar, "Hangar"),
    ] {
        header = header.push(
            button(text(label).font(fonts::UI_SEMIBOLD).size(12))
                .padding([6, 12])
                .style(theme::pill_button_style(p, cat.platform == plat))
                .on_press(Message::CatalogPlatformSelected(plat)),
        );
    }

    let search_placeholder = match cat.platform {
        ContentPlatform::GitHub => "Введіть owner/repo або ключові слова (напр. CaffeineMC/sodium)…",
        ContentPlatform::Ftb => "Пошук модпаків Feed The Beast…",
        ContentPlatform::Hangar => "Пошук плагінів Paper / Purpur / Velocity на Hangar…",
        _ => "Пошук модів (напр. Sodium, Iris, JEI, Create)…",
    };

    let search_bar = row![
        text_input(search_placeholder, &cat.query)
            .font(fonts::UI_REGULAR)
            .size(14)
            .padding([9, 14])
            .style(theme::input_style(p))
            .on_input(Message::CatalogQueryChanged)
            .on_submit(Message::SubmitCatalogSearch),
        button(
            text(if cat.loading {
                "Пошук…"
            } else {
                "Шукати"
            })
            .font(fonts::UI_SEMIBOLD)
            .size(13),
        )
        .padding([9, 20])
        .style(theme::primary_button_style(p))
        .on_press(Message::SubmitCatalogSearch),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let packwiz_bar = row![
        text("Packwiz URL:")
            .font(fonts::UI_REGULAR)
            .size(11.5)
            .color(p.text_secondary),
        text_input("https://…/pack.toml", &cat.packwiz_url)
            .font(fonts::MONO)
            .size(11.5)
            .padding([5, 10])
            .width(300)
            .style(theme::input_style(p))
            .on_input(Message::PackwizUrlChanged)
            .on_submit(Message::SubmitImportPackwizUrl),
        button(text("Імпорт Packwiz").font(fonts::UI_SEMIBOLD).size(11.5))
            .padding([5, 12])
            .style(theme::secondary_button_style(p))
            .on_press(Message::SubmitImportPackwizUrl),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut type_row = row![
        type_pill(p, cat.content_type, ContentType::Mod, "Моди"),
        type_pill(p, cat.content_type, ContentType::Modpack, "Модпаки"),
        type_pill(p, cat.content_type, ContentType::ResourcePack, "Ресурспаки"),
        type_pill(p, cat.content_type, ContentType::ShaderPack, "Шейдери"),
        space::horizontal(),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if !cat.cart.is_empty() {
        type_row = type_row
            .push(
                button(
                    text(if cat.cart_planning {
                        "Планування…"
                    } else {
                        "План кошика"
                    })
                    .font(fonts::UI_SEMIBOLD)
                    .size(11.5),
                )
                .padding([5, 11])
                .style(theme::primary_button_style(p))
                .on_press(Message::CartRequestPlan),
            )
            .push(
                button(
                    text(format!("Очистити ({})", cat.cart.len()))
                        .font(fonts::UI_REGULAR)
                        .size(11),
                )
                .padding([5, 9])
                .style(theme::ghost_button_style(p))
                .on_press(Message::CartClear),
            );
    }

    let type_row = type_row.push(
        text(format!("Знайдено: {}", cat.total))
            .font(fonts::MONO)
            .size(11)
            .color(p.text_secondary),
    );

    let is_modpack_mode =
        cat.content_type == ContentType::Modpack || cat.platform == ContentPlatform::Ftb;

    // Вибір цільового інстансу + індикатор сумісності (для модпаків — автоматичне створення збірки, #3)
    let mut target_row = row![].spacing(6).align_y(Alignment::Center);

    if is_modpack_mode {
        target_row = target_row.push(badge(
            "Модпак автоматично створить нову збірку з потрібним лоадером",
            p.accent_solid,
            true,
        ));
    } else {
        target_row = target_row.push(
            text("Для збірки:")
                .font(fonts::UI_REGULAR)
                .size(12)
                .color(p.text_secondary),
        );
        if app.instances.is_empty() {
            target_row = target_row.push(
                text("Створи збірку, щоб встановлювати моди, ресурспаки та шейдери в один клік.")
                    .size(12)
                    .color(p.warn),
            );
        } else {
            for inst in app.instances.iter().take(6) {
                let active = target_inst.is_some_and(|t| t.id == inst.id);
                let lbl = format!("{} ({})", inst.name, inst.minecraft_version);
                target_row = target_row.push(
                    button(text(lbl).font(fonts::UI_REGULAR).size(11))
                        .padding([4, 10])
                        .style(theme::pill_button_style(p, active))
                        .on_press(Message::CatalogTargetInstanceSelected(inst.id)),
                );
            }
            if let Some(inst) = target_inst {
                let loader_name = inst
                    .loader
                    .as_ref()
                    .map(|(k, _)| k.display_name())
                    .unwrap_or("Vanilla");
                let compat_text = match cat.content_type {
                    ContentType::Mod => {
                        format!("Лише сумісні: MC {} · {loader_name}", inst.minecraft_version)
                    }
                    ContentType::ResourcePack => {
                        format!("Ресурспаки для MC {}", inst.minecraft_version)
                    }
                    ContentType::ShaderPack => {
                        format!("Шейдери для MC {}", inst.minecraft_version)
                    }
                    ContentType::Modpack => String::new(),
                };
                target_row = target_row.push(space::horizontal()).push(badge(
                    compat_text,
                    if inst.loader.is_some() || cat.content_type != ContentType::Mod {
                        p.success
                    } else {
                        p.warn
                    },
                    true,
                ));
            }
        }
    }

    let target_is_vanilla = target_inst.is_some_and(|i| i.loader.is_none());
    let results_el: Element<'_, Message> = if target_is_vanilla
        && cat.content_type == ContentType::Mod
        && matches!(cat.platform, ContentPlatform::Modrinth | ContentPlatform::CurseForge)
    {
        let inst = target_inst.unwrap();
        container(
            column![
                text(format!(
                    "Збірка «{}» налаштована як Vanilla (без мод-лоадера)",
                    inst.name
                ))
                .font(fonts::UI_SEMIBOLD)
                .size(16)
                .color(p.warn),
                text("Для Vanilla моди не працюють — тому список приховано, щоб уникнути несумісних файлів. Обери Fabric, NeoForge або Forge для цієї збірки, або перемкнися на «Ресурспаки» / «Шейдери».")
                    .font(fonts::UI_REGULAR)
                    .size(12.5)
                    .color(p.text_secondary),
                space::vertical().height(4),
                button(text("Обрати лоадер (Fabric / NeoForge)…").font(fonts::UI_SEMIBOLD).size(12.5))
                    .padding([8, 16])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::OpenInstanceVersionTab(inst.id)),
            ]
            .spacing(8),
        )
        .width(Length::Fill)
        .padding(24)
        .style(theme::card_style(p))
        .into()
    } else if cat.loading && cat.hits.is_empty() {
        container(
            text("Запит до каталогу…")
                .font(fonts::UI_REGULAR)
                .size(14)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .padding(24)
        .style(theme::card_style(p))
        .into()
    } else if cat.hits.is_empty() {
        container(
            column![
                text("Пошук модів із Modrinth та CurseForge")
                    .font(fonts::UI_SEMIBOLD)
                    .size(16)
                    .color(p.text_primary),
                text("Введи запит і натисни Enter — EXMLauncher автоматично відфільтрує результати під версію Minecraft і лоадер обраного інстансу та підтягне обов'язкові залежності.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(24)
        .style(theme::card_style(p))
        .into()
    } else {
        let mut list = column![].spacing(8);
        for hit in &cat.hits {
            let plat_color = match hit.platform {
                ContentPlatform::Modrinth => p.success,
                ContentPlatform::CurseForge => p.warn,
                ContentPlatform::Ftb => p.info,
                ContentPlatform::GitHub => p.accent_top,
                ContentPlatform::Hangar => p.accent_solid,
                ContentPlatform::Unknown => p.text_secondary,
            };
            let plat_name = match hit.platform {
                ContentPlatform::Modrinth => "Modrinth",
                ContentPlatform::CurseForge => "CurseForge",
                ContentPlatform::Ftb => "FTB",
                ContentPlatform::GitHub => "GitHub",
                ContentPlatform::Hangar => "Hangar",
                ContentPlatform::Unknown => "Каталог",
            };

            let mut loader_badges = row![
                badge(plat_name, plat_color, true),
                badge(
                    format!("↓ {}", format_downloads(hit.downloads)),
                    p.accent_solid,
                    true,
                ),
            ]
            .spacing(5);
            for l in hit.loaders.iter().take(3) {
                loader_badges = loader_badges.push(badge(l.display_name(), p.text_secondary, true));
            }

            let active_detail = target_inst
                .and_then(|ti| app.opened_detail.as_ref().filter(|d| d.config.id == ti.id));

            let hit_slug_norm = norm_mod_key(&hit.slug);
            let hit_title_norm = norm_mod_key(&hit.title);

            // 1. Чи встановлено вже у цільовому інстансі (моди, ресурспаки, шейдери або в цій сесії)?
            let installed_match = if is_modpack_mode {
                None
            } else {
                active_detail.and_then(|d| {
                    d.mods.iter().find(|m| {
                        m.project_id.as_deref() == Some(hit.project_id.as_str())
                            || (!hit_slug_norm.is_empty() && norm_mod_key(&m.display_name) == hit_slug_norm)
                            || (!hit_title_norm.is_empty() && norm_mod_key(&m.display_name) == hit_title_norm)
                            || (!hit_slug_norm.is_empty() && norm_mod_key(&m.file_name).starts_with(&hit_slug_norm))
                    })
                })
            };

            let asset_installed = !is_modpack_mode
                && active_detail.is_some_and(|d| {
                    let check_list = match cat.content_type {
                        ContentType::ResourcePack => &d.assets.resourcepacks,
                        ContentType::ShaderPack => &d.assets.shaderpacks,
                        _ => return false,
                    };
                    check_list.iter().any(|f| {
                        let fn_norm = norm_mod_key(&f.file_name);
                        (!hit_slug_norm.is_empty() && fn_norm.contains(&hit_slug_norm))
                            || (!hit_title_norm.is_empty() && fn_norm.contains(&hit_title_norm))
                    })
                });

            let cat_key = (
                if is_modpack_mode { None } else { cat.target_instance },
                hit.project_id.clone(),
            );
            let is_installing = cat.installing_ids.contains(&cat_key);
            let is_session_installed = cat.installed_session_ids.contains(&cat_key);
            let failed_msg = cat.failed_ids.get(&cat_key);

            // 2. Якщо в інстансі немає — чи є вже в локальній мод-базі store/mods/?
            let stored_match = if !is_modpack_mode
                && cat.content_type == ContentType::Mod
                && installed_match.is_none()
            {
                app.mod_library.iter().find(|sm| {
                    sm.metadata.as_ref().is_some_and(|meta| {
                        meta.project_id == hit.project_id
                            || (!hit_slug_norm.is_empty()
                                && meta.slug.as_deref().map(norm_mod_key).as_deref() == Some(hit_slug_norm.as_str()))
                            || (!hit_title_norm.is_empty() && norm_mod_key(&meta.title) == hit_title_norm)
                    })
                })
            } else {
                None
            };

            let anim_dots = match ((app.anim_time * 3.0) as usize) % 3 {
                0 => ".",
                1 => "..",
                _ => "...",
            };

            let install_btn: Element<'_, Message> = if is_installing {
                button(
                    row![
                        icon(Icon::Refresh, 13.0, p.accent_solid),
                        text(format!("Встановлення{anim_dots}"))
                            .font(fonts::UI_SEMIBOLD)
                            .size(12),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .style(theme::secondary_button_style(p))
                .into()
            } else if is_modpack_mode {
                if is_session_installed {
                    container(
                        row![
                            icon(Icon::Check, 13.5, p.success),
                            text("Встановлено")
                                .font(fonts::UI_SEMIBOLD)
                                .size(12)
                                .color(p.success),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([7, 13])
                    .style(theme::pill_badge_style(p.success))
                    .into()
                } else if failed_msg.is_some() {
                    button(
                        row![
                            icon(Icon::Refresh, 13.0, p.danger),
                            text("Повторити").font(fonts::UI_SEMIBOLD).size(12),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([8, 14])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::InstallOnlineModpack(
                        hit.platform,
                        hit.project_id.clone(),
                        hit.title.clone(),
                    ))
                    .into()
                } else {
                    button(text("+ Встановити модпак").font(fonts::UI_SEMIBOLD).size(12))
                        .padding([8, 15])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::InstallOnlineModpack(
                            hit.platform,
                            hit.project_id.clone(),
                            hit.title.clone(),
                        ))
                        .into()
                }
            } else if let Some(inst) = target_inst {
                if let Some(m) = installed_match {
                    let same_platform = m.platform == Some(hit.platform);
                    let lbl = if !m.enabled {
                        "Вимкнено в інстансі"
                    } else if same_platform {
                        "Встановлено"
                    } else {
                        "Є (інше джерело)"
                    };
                    container(
                        row![
                            icon(Icon::Check, 13.5, p.success),
                            text(lbl).font(fonts::UI_SEMIBOLD).size(12).color(p.success),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([7, 13])
                    .style(theme::pill_badge_style(p.success))
                    .into()
                } else if asset_installed || is_session_installed {
                    container(
                        row![
                            icon(Icon::Check, 13.5, p.success),
                            text("Встановлено")
                                .font(fonts::UI_SEMIBOLD)
                                .size(12)
                                .color(p.success),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([7, 13])
                    .style(theme::pill_badge_style(p.success))
                    .into()
                } else if failed_msg.is_some() {
                    button(
                        row![
                            icon(Icon::Refresh, 13.0, p.danger),
                            text("Повторити").font(fonts::UI_SEMIBOLD).size(12),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([8, 14])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::InstallCatalogHit(
                        hit.platform,
                        hit.project_id.clone(),
                    ))
                    .into()
                } else if let Some(stored) = stored_match {
                    button(
                        row![
                            icon(Icon::Archive, 13.5, p.accent_solid),
                            text("З мод-бази (0 МБ)").font(fonts::UI_SEMIBOLD).size(12),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([8, 13])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::InstallStoredMod(stored.sha256.clone(), inst.id))
                    .into()
                } else {
                    button(text("+ Встановити").font(fonts::UI_SEMIBOLD).size(12))
                        .padding([8, 15])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::InstallCatalogHit(
                            hit.platform,
                            hit.project_id.clone(),
                        ))
                        .into()
                }
            } else {
                button(text("Немає інстансу").size(12))
                    .padding([8, 12])
                    .style(theme::secondary_button_style(p))
                    .into()
            };

            // Іконка проєкту з кешу (#8) або охайний тематичний placeholder
            let placeholder_icon = match cat.content_type {
                ContentType::ShaderPack => Icon::Sparkles,
                ContentType::ResourcePack => Icon::Layers,
                ContentType::Modpack => Icon::Archive,
                ContentType::Mod => Icon::Puzzle,
            };
            let thumb: Element<'_, Message> = if let Some(handle) = hit
                .icon_url
                .as_deref()
                .and_then(|u| app.cached_catalog_icons.get(u))
            {
                container(
                    image(handle.clone())
                        .width(46)
                        .height(46)
                        .content_fit(ContentFit::Cover),
                )
                .width(48)
                .height(48)
                .center_x(48)
                .center_y(48)
                .style(theme::console_box_style(p))
                .into()
            } else {
                container(icon(placeholder_icon, 20.0, plat_color))
                    .width(48)
                    .height(48)
                    .center_x(48)
                    .center_y(48)
                    .style(theme::console_box_style(p))
                    .into()
            };

            let mut info_col = column![
                text(&hit.title)
                    .font(fonts::UI_SEMIBOLD)
                    .size(15)
                    .color(p.text_primary),
                text(&hit.summary)
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
                loader_badges,
            ]
            .spacing(5)
            .width(Length::Fill);

            if let Some(err_text) = failed_msg {
                info_col = info_col.push(
                    text(err_text)
                        .font(fonts::UI_REGULAR)
                        .size(11.5)
                        .wrapping(text::Wrapping::WordOrGlyph)
                        .color(p.danger),
                );
            }

            let actions_col: Element<'_, Message> = if is_modpack_mode {
                install_btn
            } else {
                let in_cart = cat
                    .cart
                    .iter()
                    .any(|x| x.platform == hit.platform && x.project_id == hit.project_id);
                let mut sub_row = row![
                    button(
                        text(if in_cart { "✓ У кошику" } else { "+ Кошик" })
                            .font(fonts::UI_REGULAR)
                            .size(11),
                    )
                    .padding([5, 9])
                    .style(theme::pill_button_style(p, in_cart))
                    .on_press(Message::CartToggleItem(
                        hit.platform,
                        hit.project_id.clone(),
                    )),
                ]
                .spacing(5)
                .align_y(Alignment::Center);
                if cat.content_type == ContentType::Mod {
                    sub_row = sub_row.push(
                        button(text("Синергії").font(fonts::UI_REGULAR).size(11))
                            .padding([5, 9])
                            .style(theme::secondary_button_style(p))
                            .on_press(Message::SynergyRequested(
                                hit.platform,
                                hit.project_id.clone(),
                                Some(hit.slug.clone()),
                                hit.title.clone(),
                            )),
                    );
                }
                column![install_btn, sub_row]
                    .spacing(6)
                    .align_x(Alignment::End)
                    .into()
            };

            let card = container(
                row![thumb, info_col, actions_col]
                    .spacing(14)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([12, 16])
            .style(theme::card_style(p));

            list = list.push(reticle_overlay(card, p, false));
        }
        scrollable(list)
            .height(Length::Fill)
            .style(theme::scrollable_style(p))
            .into()
    };

    container(
        column![header, search_bar, type_row, target_row, packwiz_bar, results_el]
            .spacing(10)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(18)
    .style(theme::frosted_sheet_style(p))
    .into()
}

fn type_pill<'a>(
    p: ThemePalette,
    current: ContentType,
    target: ContentType,
    label: &'static str,
) -> Element<'a, Message> {
    button(text(label).font(fonts::UI_REGULAR).size(12))
        .padding([5, 12])
        .style(theme::pill_button_style(p, current == target))
        .on_press(Message::CatalogTypeSelected(target))
        .into()
}

/// Екран спільної локальної бібліотеки завантажених модів (Ідея #17).
pub fn view_mod_library(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let target_inst = app
        .selected_instance
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.instances.first());

    let unused_count = app.mod_library.iter().filter(|m| m.used_by == 0).count();
    let total_bytes: u64 = app.mod_library.iter().map(|m| m.size).sum();

    let mut header = row![
        column![
            text("Локальна мод-база")
                .font(fonts::UI_SEMIBOLD)
                .size(26)
                .color(p.text_primary),
            text(format!(
                "Спільна бібліотека скачаних модів ({} файлів · {}). Один і той самий мод підключається до різних збірок без повторного скачування та дублювання місця на диску.",
                app.mod_library.len(),
                format_bytes(total_bytes)
            ))
            .font(fonts::UI_REGULAR)
            .size(12)
            .color(p.text_secondary),
        ]
        .spacing(3)
        .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if unused_count > 0 {
        header = header.push(
            button(
                text(format!("Очистити невикористовувані ({unused_count})"))
                    .font(fonts::UI_SEMIBOLD)
                    .size(12),
            )
            .padding([8, 13])
            .style(theme::danger_button_style(p))
            .on_press(Message::PruneUnusedStoredMods),
        );
    }

    header = header
        .push(
            button(text("+ Додати з файлу").font(fonts::UI_REGULAR).size(12))
                .padding([8, 13])
                .style(theme::secondary_button_style(p))
                .on_press(Message::PickArtifactFile),
        )
        .push(
            button(text("↻ Оновити").font(fonts::UI_REGULAR).size(12))
                .padding([8, 13])
                .style(theme::secondary_button_style(p))
                .on_press(Message::RefreshModLibrary),
        );

    let body: Element<'_, Message> = if app.mod_library.is_empty() {
        container(
            column![
                text("Локальна мод-база поки порожня")
                    .font(fonts::UI_SEMIBOLD)
                    .size(16)
                    .color(p.text_primary),
                text("Кожен мод, який ти встановлюєш із каталогу або перетягуєш у вікно, автоматично зберігається тут — щоб інші збірки могли підключати його миттєво.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(24)
        .style(theme::card_style(p))
        .into()
    } else {
        let mut list = column![].spacing(8);
        for m in &app.mod_library {
            let title = m
                .metadata
                .as_ref()
                .map(|meta| meta.title.as_str())
                .unwrap_or(&m.file_name);

            let (usage_badge_txt, usage_col) = if !m.used_by_instances.is_empty() {
                (
                    format!("Використовується у: {}", m.used_by_instances.join(", ")),
                    p.accent_solid,
                )
            } else if m.used_by > 0 {
                (format!("У збірках: {}", m.used_by), p.accent_solid)
            } else {
                ("Не використовується — можна видалити".into(), p.text_dim)
            };

            let mut row_el = row![
                column![
                    text(title)
                        .font(fonts::UI_SEMIBOLD)
                        .size(14)
                        .color(p.text_primary),
                    text(format!("{} · {}", m.file_name, format_bytes(m.size)))
                        .font(fonts::MONO)
                        .size(11)
                        .color(p.text_dim),
                ]
                .spacing(3)
                .width(Length::Fill),
                badge(usage_badge_txt, usage_col, true),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            if let Some(inst) = target_inst {
                let already_in_target = m
                    .used_by_instances
                    .iter()
                    .any(|n| n == &inst.name)
                    || app
                        .opened_detail
                        .as_ref()
                        .filter(|d| d.config.id == inst.id)
                        .is_some_and(|d| {
                            d.mods.iter().any(|im| {
                                let base = im.file_name.strip_suffix(".disabled").unwrap_or(&im.file_name);
                                base == m.file_name
                            })
                        });

                if already_in_target {
                    row_el = row_el.push(
                        container(
                            row![
                                icon(Icon::Check, 13.0, p.success),
                                text(format!("Вже у «{}»", inst.name))
                                    .font(fonts::UI_SEMIBOLD)
                                    .size(12)
                                    .color(p.success),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                        )
                        .padding([6, 12])
                        .style(theme::pill_badge_style(p.success)),
                    );
                } else {
                    row_el = row_el.push(
                        button(
                            text(format!("→ У «{}»", inst.name))
                                .font(fonts::UI_SEMIBOLD)
                                .size(12),
                        )
                        .padding([7, 13])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::InstallStoredMod(m.sha256.clone(), inst.id)),
                    );
                }
            }

            let del_tip = if m.used_by > 0 {
                "Видалити зі спільної бази (активні збірки продовжать працювати)"
            } else {
                "Видалити файл з диска назавжди"
            };
            row_el = row_el.push(crate::design::widgets::with_tooltip(
                button(icon(Icon::Trash, 14.0, p.danger))
                    .padding([7, 9])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::RemoveStoredMod(m.sha256.clone())),
                del_tip,
                iced::widget::tooltip::Position::Left,
                p,
            ));

            list = list.push(
                container(row_el)
                    .width(Length::Fill)
                    .padding([11, 15])
                    .style(theme::card_style(p)),
            );
        }
        scrollable(list)
            .height(Length::Fill)
            .style(theme::scrollable_style(p))
            .into()
    };

    container(
        column![header, body]
            .spacing(14)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(18)
    .style(theme::frosted_sheet_style(p))
    .into()
}
