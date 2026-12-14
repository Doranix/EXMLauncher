//! Екран «Акаунти та Гардероб скінів»:
//! - Керування профілями гравця (Офлайн та Ely.by / зовнішній сервер);
//! - Інтерактивний 3D-перегляд персонажа (обертання мишкою 360°, об'ємний 2-й шар, HD-скіни, плащ);
//! - Гардероб: локальна бібліотека скінів і плащів + онлайн-пошук за ніком або ключовим словом.

use iced::widget::{
    button, column, container, image, row, scrollable, space, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Length};

use launcher_core::model::{AccountKind, SkinModel};

use crate::app::App;
use crate::design::fonts;
use crate::design::icons::{Icon, icon};
use crate::design::skin3d::skin_3d_viewer;
use crate::design::theme::{self, ThemePalette};
use crate::design::widgets::{hairline, status_dot, with_tooltip};
use crate::state::{AccountLoginTab, CharacterMood, Message, WardrobeTab};
use crate::views::{badge, instance_monogram};

pub fn view_accounts(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let active_acc = app.active_account();

    let header = row![
        column![
            text("Акаунти та скіни")
                .font(fonts::UI_SEMIBOLD)
                .size(24)
                .color(p.text_primary),
            text("Офлайн-гра або вхід через Ely.by, власні HD-скіни з 3D-шаром, плащі та автоматичний показ скінів інших гравців.")
                .font(fonts::UI_REGULAR)
                .size(12)
                .color(p.text_secondary),
        ]
        .spacing(3)
        .width(Length::Fill),
        badge(format!("Профілів: {}", app.accounts.len()), p.accent_solid, true),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    // ───────────────────── Ліва колонка: Профілі + Додавання ─────────────────────
    let accounts_box = if app.accounts.is_empty() {
        container(
            text("Поки що немає жодного акаунта — додай офлайн-профіль або увійди через Ely.by нижче.")
                .font(fonts::UI_REGULAR)
                .size(13)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style(p))
    } else {
        let mut list_col = column![].spacing(0);
        for (idx, acc) in app.accounts.iter().enumerate() {
            if idx > 0 {
                list_col = list_col.push(hairline(p));
            }
            let (kind_label, kind_color) = match &acc.kind {
                AccountKind::AuthlibInjector { server_name, .. } => {
                    (server_name.as_str(), p.accent_solid)
                }
                AccountKind::Offline => ("Офлайн", p.warn),
                AccountKind::Microsoft { .. } => ("Застарілий", p.text_dim),
            };

            let avatar: Element<'_, Message> = if let Some(ref ap) = acc.avatar_path
                && let Some(handle) = app.cached_avatar(ap)
            {
                container(
                    image(handle)
                        .width(36)
                        .height(36)
                        .content_fit(ContentFit::Cover),
                )
                .width(36)
                .height(36)
                .clip(true)
                .style(theme::console_box_style(p))
                .into()
            } else {
                container(
                    text(instance_monogram(&acc.username))
                        .font(fonts::MONO)
                        .size(12)
                        .color(p.text_inverse),
                )
                .width(36)
                .height(36)
                .center_x(36)
                .center_y(36)
                .style(theme::emblem_style(p.accent_top, p.accent_bot, p.accent_top))
                .into()
            };

            let mut row_el = row![
                avatar,
                column![
                    row![
                        text(&acc.username)
                            .font(fonts::UI_SEMIBOLD)
                            .size(14.5)
                            .color(p.text_primary),
                        badge(kind_label, kind_color, true),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(if acc.skin_id.is_some() {
                        format!("Скін: {} · UUID: {}", acc.skin_model.label(), &acc.player_uuid.simple().to_string()[..8])
                    } else {
                        format!("Стандартний скін · UUID: {}", &acc.player_uuid.simple().to_string()[..8])
                    })
                    .font(fonts::MONO)
                    .size(10.5)
                    .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(11)
            .align_y(Alignment::Center);

            if acc.is_default {
                row_el = row_el.push(
                    row![
                        status_dot(p.success, 8.0),
                        text("Активний")
                            .font(fonts::UI_SEMIBOLD)
                            .size(12)
                            .color(p.success),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
            } else {
                row_el = row_el.push(
                    button(text("Обрати").font(fonts::UI_SEMIBOLD).size(12))
                        .padding([6, 11])
                        .style(theme::secondary_button_style(p))
                        .on_press(Message::SetDefaultAccount(acc.id)),
                );
            }

            row_el = row_el.push(
                button(icon(Icon::Trash, 14.0, p.danger))
                    .padding([6, 8])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::RemoveAccount(acc.id)),
            );

            list_col = list_col.push(container(row_el).width(Length::Fill).padding([10, 4]));
        }
        container(list_col)
            .width(Length::Fill)
            .padding([4, 14])
            .style(theme::card_style(p))
    };

    // ── Оновлена картка додавання акаунта з чіткими вкладками Ely.by | Офлайн | Свій сервер (#6) ──
    let tab = app.account_forms.login_tab;
    let login_tabs = row![
        button(text("Ely.by").font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 14])
            .style(theme::pill_button_style(p, tab == AccountLoginTab::ElyBy))
            .on_press(Message::AccountLoginTabSelected(AccountLoginTab::ElyBy)),
        button(text("Офлайн").font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 14])
            .style(theme::pill_button_style(p, tab == AccountLoginTab::Offline))
            .on_press(Message::AccountLoginTabSelected(AccountLoginTab::Offline)),
        button(text("Свій сервер (Authlib)").font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 14])
            .style(theme::pill_button_style(
                p,
                tab == AccountLoginTab::CustomAuthlib,
            ))
            .on_press(Message::AccountLoginTabSelected(
                AccountLoginTab::CustomAuthlib,
            )),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let submit_label = if app.account_forms.auth_submitting {
        "Вхід…"
    } else if tab == AccountLoginTab::ElyBy {
        "Увійти через Ely.by"
    } else {
        "Увійти"
    };

    let mut form_body = column![].spacing(9);

    match tab {
        AccountLoginTab::ElyBy => {
            form_body = form_body
                .push(
                    text("Вхід у ваш акаунт Ely.by — скіни, плащі та перевірка ніку підтягнуться автоматично.")
                        .font(fonts::UI_REGULAR)
                        .size(12)
                        .color(p.text_secondary),
                )
                .push(
                    column![
                        text("Email або нікнейм від Ely.by")
                            .font(fonts::UI_SEMIBOLD)
                            .size(11.5)
                            .color(p.text_secondary),
                        text_input(
                            "наприклад: player@gmail.com або Steve_UA",
                            &app.account_forms.authlib_username,
                        )
                        .size(13)
                        .padding([8, 12])
                        .style(theme::input_style(p))
                        .on_input(Message::AuthlibUsernameChanged),
                    ]
                    .spacing(4),
                )
                .push(
                    column![
                        text("Пароль від акаунта Ely.by")
                            .font(fonts::UI_SEMIBOLD)
                            .size(11.5)
                            .color(p.text_secondary),
                        text_input("••••••••", &app.account_forms.authlib_password)
                            .secure(true)
                            .size(13)
                            .padding([8, 12])
                            .style(theme::input_style(p))
                            .on_input(Message::AuthlibPasswordChanged)
                            .on_submit(Message::SubmitAddAuthlibAccount),
                    ]
                    .spacing(4),
                )
                .push(
                    text("Підказка: якщо у вас на Ely.by увімкнено двофакторний захист (2FA), додайте 6-значний код в кінці пароля через двокрапку (пароль:123456).")
                        .font(fonts::UI_REGULAR)
                        .size(11)
                        .wrapping(text::Wrapping::WordOrGlyph)
                        .color(p.text_dim),
                );

            if let Some(ref err) = app.account_forms.auth_error {
                form_body = form_body.push(
                    container(
                        row![
                            icon(Icon::Alert, 14.0, p.danger),
                            text(err)
                                .font(fonts::UI_REGULAR)
                                .size(11.5)
                                .wrapping(text::Wrapping::WordOrGlyph)
                                .color(p.danger),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([8, 10])
                    .style(theme::toast_style(p, p.danger)),
                );
            }

            let mut enter_btn = button(text(submit_label).font(fonts::UI_SEMIBOLD).size(13))
                .padding([8, 18])
                .style(theme::primary_button_style(p));
            if !app.account_forms.auth_submitting {
                enter_btn = enter_btn.on_press(Message::SubmitAddAuthlibAccount);
            }

            form_body = form_body.push(
                row![
                    button(text("Немає акаунта? Реєстрація ↗").size(11.5))
                        .padding([7, 11])
                        .style(theme::ghost_button_style(p))
                        .on_press(Message::OpenExternalUrl(
                            "https://account.ely.by/register".to_owned(),
                        )),
                    space::horizontal(),
                    enter_btn,
                ]
                .align_y(Alignment::Center),
            );
        }
        AccountLoginTab::Offline => {
            form_body = form_body
                .push(
                    text("Швидка офлайн-гра без пароля: нік від 3 до 16 символів (латинські літери, цифри або «_»).")
                        .font(fonts::UI_REGULAR)
                        .size(12)
                        .color(p.text_secondary),
                )
                .push(
                    row![
                        text_input("Steve_UA", &app.account_forms.offline_username)
                            .font(fonts::MONO)
                            .size(13)
                            .padding([8, 12])
                            .style(theme::input_style(p))
                            .on_input(Message::OfflineUsernameChanged)
                            .on_submit(Message::SubmitAddOfflineAccount),
                        button(text("Додати профіль").font(fonts::UI_SEMIBOLD).size(13))
                            .padding([8, 18])
                            .style(theme::primary_button_style(p))
                            .on_press(Message::SubmitAddOfflineAccount),
                    ]
                    .spacing(8),
                );
        }
        AccountLoginTab::CustomAuthlib => {
            form_body = form_body
                .push(
                    text("Вхід через довільний Yggdrasil / authlib-injector сервер (LittleSkin, власний проєкт тощо).")
                        .font(fonts::UI_REGULAR)
                        .size(12)
                        .color(p.text_secondary),
                )
                .push(
                    column![
                        text("Адреса сервера (URL)")
                            .font(fonts::UI_SEMIBOLD)
                            .size(11.5)
                            .color(p.text_secondary),
                        text_input("https://littleskin.cn/api/yggdrasil", &app.account_forms.authlib_url)
                            .font(fonts::MONO)
                            .size(12.5)
                            .padding([8, 12])
                            .style(theme::input_style(p))
                            .on_input(Message::AuthlibUrlChanged),
                    ]
                    .spacing(4),
                )
                .push(
                    row![
                        text_input("Логін або Email", &app.account_forms.authlib_username)
                            .size(12.5)
                            .padding([8, 12])
                            .style(theme::input_style(p))
                            .on_input(Message::AuthlibUsernameChanged),
                        text_input("Пароль", &app.account_forms.authlib_password)
                            .secure(true)
                            .size(12.5)
                            .padding([8, 12])
                            .style(theme::input_style(p))
                            .on_input(Message::AuthlibPasswordChanged)
                            .on_submit(Message::SubmitAddAuthlibAccount),
                    ]
                    .spacing(8),
                );

            if let Some(ref err) = app.account_forms.auth_error {
                form_body = form_body.push(
                    container(
                        row![
                            icon(Icon::Alert, 14.0, p.danger),
                            text(err)
                                .font(fonts::UI_REGULAR)
                                .size(11.5)
                                .wrapping(text::Wrapping::WordOrGlyph)
                                .color(p.danger),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([8, 10])
                    .style(theme::toast_style(p, p.danger)),
                );
            }

            let mut enter_btn = button(text(submit_label).font(fonts::UI_SEMIBOLD).size(13))
                .padding([8, 18])
                .style(theme::primary_button_style(p));
            if !app.account_forms.auth_submitting {
                enter_btn = enter_btn.on_press(Message::SubmitAddAuthlibAccount);
            }

            form_body = form_body.push(
                row![space::horizontal(), enter_btn].align_y(Alignment::Center),
            );
        }
    }

    let add_account_box = container(
        column![
            row![
                icon(Icon::Sparkles, 15.0, p.accent_solid),
                text("Додати акаунт")
                    .font(fonts::UI_SEMIBOLD)
                    .size(15)
                    .color(p.text_primary),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            login_tabs,
            hairline(p),
            form_body,
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style(p));

    let left_col = column![accounts_box, add_account_box]
        .spacing(12)
        .width(Length::FillPortion(6));

    // ───────────────────── Права колонка: Інтерактивна 3D-студія скіна ─────────────────────
    let active_model = active_acc.map(|a| a.skin_model).unwrap_or(SkinModel::Classic);
    let active_skin_item = active_acc.and_then(|a| {
        a.skin_id
            .as_deref()
            .and_then(|sid| app.wardrobe.skins.iter().find(|s| s.id == sid))
    });

    let (studio_title, studio_sub, res_badge, viewer_tex, viewer_model) =
        if let Some(pv) = &app.preview_skin {
            let is_hd = pv.hit.width >= 128 || pv.hit.height >= 128;
            let rb = if is_hd {
                format!("HD {}×{}", pv.hit.width, pv.hit.height)
            } else {
                format!("{}×{}", pv.hit.width, pv.hit.height)
            };
            (
                format!("Примірка: {}", pv.hit.name),
                format!("Джерело: {} · потягніть мишкою для обертання 360°", pv.hit.source),
                rb,
                pv.tex.clone(),
                pv.hit.model,
            )
        } else {
            let rb = if let Some(s) = active_skin_item {
                if s.is_hd {
                    format!("HD {}×{}", s.width, s.height)
                } else {
                    format!("{}×{}", s.width, s.height)
                }
            } else {
                "64×64".into()
            };
            (
                active_acc
                    .map(|a| a.username.clone())
                    .unwrap_or_else(|| "Попередній перегляд".to_owned()),
                "Потягніть мишкою для обертання 360°".to_owned(),
                rb,
                app.cached_skin_tex.1.clone(),
                active_model,
            )
        };

    let viewer = skin_3d_viewer(
        viewer_tex,
        app.cached_cape_tex.as_ref().map(|(_, t)| t.clone()),
        viewer_model,
        app.wardrobe_ui.show_overlay,
        app.wardrobe_ui.show_cape,
        app.wardrobe_ui.animate,
        app.anim.mood,
        app.anim_time,
        p,
    );

    let studio_actions: Element<'_, Message> = if let Some(pv) = &app.preview_skin {
        row![
            button(
                row![
                    icon(Icon::Check, 13.0, p.text_inverse),
                    text("Одягнути цей скін").font(fonts::UI_SEMIBOLD).size(11.5),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .style(theme::primary_button_style(p))
            .on_press(Message::DownloadAndApplyOnlineSkin(pv.hit.clone())),
            space::horizontal(),
            button(text("Скасувати").size(11.5))
                .padding([6, 10])
                .style(theme::secondary_button_style(p))
                .on_press(Message::ClearOnlineSkinPreview),
        ]
        .align_y(Alignment::Center)
        .into()
    } else {
        row![
            button(
                row![
                    icon(Icon::Upload, 13.0, p.text_inverse),
                    text("Свій .png").font(fonts::UI_SEMIBOLD).size(11.5),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .style(theme::primary_button_style(p))
            .on_press(Message::PickSkinFile),
            space::horizontal(),
            button(text("Скинути скін").size(11.5))
                .padding([6, 10])
                .style(theme::secondary_button_style(p))
                .on_press(Message::ApplySkinToActiveAccount(None, None)),
        ]
        .align_y(Alignment::Center)
        .into()
    };

    let studio_card = container(
        column![
            row![
                column![
                    text(studio_title)
                        .font(fonts::UI_SEMIBOLD)
                        .size(15)
                        .color(if app.preview_skin.is_some() {
                            p.accent_solid
                        } else {
                            p.text_primary
                        }),
                    text(studio_sub)
                        .font(fonts::UI_REGULAR)
                        .size(11)
                        .color(p.text_dim),
                ]
                .spacing(2)
                .width(Length::Fill),
                badge(res_badge, p.accent_solid, true),
            ]
            .align_y(Alignment::Center),
            container(viewer)
                .width(Length::Fill)
                .height(310)
                .style(theme::console_box_style(p)),
            row![
                button(text(viewer_model.label()).font(fonts::UI_SEMIBOLD).size(11))
                    .padding([5, 10])
                    .style(theme::pill_button_style(p, viewer_model == SkinModel::Slim))
                    .on_press(Message::ToggleActiveSkinModel),
                button(text("3D шар").size(11))
                    .padding([5, 10])
                    .style(theme::pill_button_style(p, app.wardrobe_ui.show_overlay))
                    .on_press(Message::WardrobeToggleOverlay),
                button(text("Плащ").size(11))
                    .padding([5, 10])
                    .style(theme::pill_button_style(p, app.wardrobe_ui.show_cape))
                    .on_press(Message::WardrobeToggleCape),
                button(text("Привіт").size(11))
                    .padding([5, 9])
                    .style(theme::pill_button_style(
                        p,
                        app.anim.mood == CharacterMood::Greeting,
                    ))
                    .on_press(Message::TriggerCharacterMood(CharacterMood::Greeting)),
                button(text("У бій").size(11))
                    .padding([5, 9])
                    .style(theme::pill_button_style(
                        p,
                        app.anim.mood == CharacterMood::LaunchReady,
                    ))
                    .on_press(Message::TriggerCharacterMood(CharacterMood::LaunchReady)),
                button(text("Рух").size(11))
                    .padding([5, 10])
                    .style(theme::pill_button_style(p, app.wardrobe_ui.animate))
                    .on_press(Message::WardrobeToggleAnimate),
            ]
            .spacing(6),
            studio_actions,
        ]
        .spacing(10),
    )
    .width(Length::FillPortion(4))
    .padding(14)
    .style(theme::card_style(p));

    let top_split = row![left_col, studio_card]
        .spacing(14)
        .align_y(Alignment::Start);

    // ───────────────────── Нижній блок: Гардероб (Мої скіни | Пошук | Плащі) ─────────────────────
    let wui = &app.wardrobe_ui;
    let mut tab_bar = row![
        text("Гардероб")
            .font(fonts::UI_SEMIBOLD)
            .size(16)
            .color(p.text_primary),
        space::horizontal().width(8),
        button(
            text(format!("Мої скіни ({})", app.wardrobe.skins.len()))
                .font(fonts::UI_SEMIBOLD)
                .size(12),
        )
        .padding([6, 12])
        .style(theme::pill_button_style(p, wui.tab == WardrobeTab::MySkins))
        .on_press(Message::WardrobeTabSelected(WardrobeTab::MySkins)),
        button(text("Пошук в інтернеті").font(fonts::UI_SEMIBOLD).size(12))
            .padding([6, 12])
            .style(theme::pill_button_style(
                p,
                wui.tab == WardrobeTab::OnlineSearch,
            ))
            .on_press(Message::WardrobeTabSelected(WardrobeTab::OnlineSearch)),
        button(
            text(format!("Плащі ({})", app.wardrobe.capes.len()))
                .font(fonts::UI_SEMIBOLD)
                .size(12),
        )
        .padding([6, 12])
        .style(theme::pill_button_style(p, wui.tab == WardrobeTab::Capes))
        .on_press(Message::WardrobeTabSelected(WardrobeTab::Capes)),
        space::horizontal(),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if wui.tab == WardrobeTab::Capes {
        tab_bar = tab_bar.push(
            button(text("+ Додати плащ (.png)").font(fonts::UI_SEMIBOLD).size(12))
                .padding([6, 13])
                .style(theme::primary_button_style(p))
                .on_press(Message::PickCapeFile),
        );
    } else {
        tab_bar = tab_bar.push(
            button(text("+ Завантажити скін (.png)").font(fonts::UI_SEMIBOLD).size(12))
                .padding([6, 13])
                .style(theme::secondary_button_style(p))
                .on_press(Message::PickSkinFile),
        );
    }

    let wardrobe_body: Element<'_, Message> = match wui.tab {
        WardrobeTab::MySkins => view_my_skins(app, p),
        WardrobeTab::OnlineSearch => view_online_skin_search(app, p),
        WardrobeTab::Capes => view_my_capes(app, p),
    };

    let wardrobe_card = container(
        column![tab_bar, hairline(p), wardrobe_body].spacing(12),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style(p));

    container(
        scrollable(
            column![header, top_split, wardrobe_card].spacing(14),
        )
        .height(Length::Fill)
        .style(theme::scrollable_style(p)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(18)
    .style(theme::frosted_sheet_style(p))
    .into()
}

fn view_my_skins(app: &App, p: ThemePalette) -> Element<'_, Message> {
    if app.wardrobe.skins.is_empty() {
        return container(
            column![
                text("У твоєму Гардеробі поки немає збережених скінів")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                text("Завантаж свій .png (64×64 або HD 128×128 / 256×256 / 512×512), перетягни картинку прямо у вікно або знайди готовий скін у вкладці «Пошук в інтернеті».")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
            ]
            .spacing(5),
        )
        .width(Length::Fill)
        .padding(18)
        .style(theme::subtle_row_style(p))
        .into();
    }

    let active_skin_id = app.active_account().and_then(|a| a.skin_id.as_deref());
    let mut grid = column![].spacing(10);

    for chunk in app.wardrobe.skins.chunks(4) {
        let mut grid_row = row![].spacing(10).width(Length::Fill);
        for s in chunk {
            let is_active = active_skin_id == Some(s.id.as_str());
            let preview_handle = s
                .preview_path
                .as_ref()
                .and_then(|pp| app.cached_avatar(pp))
                .or_else(|| app.cached_avatar(&s.avatar_path));

            let preview_el: Element<'_, Message> = if let Some(handle) = preview_handle {
                container(
                    image(handle)
                        .width(74)
                        .height(148)
                        .content_fit(ContentFit::Contain),
                )
                .width(Length::Fill)
                .height(162)
                .center_x(Length::Fill)
                .center_y(162)
                .style(theme::console_box_style(p))
                .into()
            } else {
                container(text(instance_monogram(&s.name)).font(fonts::MONO).size(18))
                    .width(Length::Fill)
                    .height(162)
                    .center_x(Length::Fill)
                    .center_y(162)
                    .style(theme::console_box_style(p))
                    .into()
            };

            let res_text = if s.is_hd {
                format!("HD {}×{}", s.width, s.height)
            } else {
                format!("{}×{}", s.width, s.height)
            };

            let action_btn: Element<'_, Message> = if is_active {
                container(
                    row![
                        icon(Icon::Check, 12.0, p.success),
                        text("Одягнений")
                            .font(fonts::UI_SEMIBOLD)
                            .size(11.5)
                            .color(p.success),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .center_x(Length::Fill)
                .padding([6, 8])
                .style(theme::pill_badge_style(p.success))
                .into()
            } else {
                button(
                    text("Одягнути")
                        .font(fonts::UI_SEMIBOLD)
                        .size(11.5)
                        .width(Length::Fill)
                        .align_x(iced::alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([6, 8])
                .style(theme::primary_button_style(p))
                .on_press(Message::ApplySkinToActiveAccount(
                    Some(s.id.clone()),
                    Some(s.model),
                ))
                .into()
            };

            let card = container(
                column![
                    preview_el,
                    text(&s.name)
                        .font(fonts::UI_SEMIBOLD)
                        .size(13)
                        .color(p.text_primary),
                    row![
                        badge(
                            res_text,
                            if s.is_hd { p.success } else { p.text_secondary },
                            s.is_hd,
                        ),
                        badge(
                            if s.model == SkinModel::Slim {
                                "Slim"
                            } else {
                                "Classic"
                            },
                            p.accent_solid,
                            false,
                        ),
                    ]
                    .spacing(5),
                    row![
                        action_btn,
                        with_tooltip(
                            button(icon(Icon::Trash, 13.0, p.danger))
                                .padding([6, 8])
                                .style(theme::danger_button_style(p))
                                .on_press(Message::RemoveSkin(s.id.clone())),
                            "Видалити скін із Гардероба",
                            iced::widget::tooltip::Position::Top,
                            p,
                        ),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(10)
            .style(theme::subtle_row_style(p));

            grid_row = grid_row.push(card);
        }
        for _ in chunk.len()..4 {
            grid_row = grid_row.push(space::horizontal().width(Length::Fill));
        }
        grid = grid.push(grid_row);
    }

    grid.into()
}

fn view_online_skin_search(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let wui = &app.wardrobe_ui;
    let search_row = row![
        text_input(
            "Введи нік гравця або тему (напр. cyberpunk, knight, anime, gojo)…",
            &wui.search_query,
        )
        .font(fonts::UI_REGULAR)
        .size(13)
        .padding([8, 12])
        .style(theme::input_style(p))
        .on_input(Message::SkinSearchQueryChanged)
        .on_submit(Message::SubmitSkinSearch),
        with_tooltip(
            button(
                row![
                    icon(
                        Icon::Sparkles,
                        13.0,
                        if wui.hd_only {
                            p.accent_solid
                        } else {
                            p.text_secondary
                        },
                    ),
                    text("Тільки HD").font(fonts::UI_SEMIBOLD).size(12),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([8, 13])
            .style(theme::pill_button_style(p, wui.hd_only))
            .on_press(Message::SkinSearchToggleHdOnly),
            "Показувати лише HD-скіни високої роздільності (128×128, 256×256, 512×512)",
            iced::widget::tooltip::Position::Top,
            p,
        ),
        button(
            text(if wui.searching { "Пошук…" } else { "Знайти" })
                .font(fonts::UI_SEMIBOLD)
                .size(13),
        )
        .padding([8, 18])
        .style(theme::primary_button_style(p))
        .on_press(Message::SubmitSkinSearch),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let results: Element<'_, Message> = if wui.searching && wui.online_hits.is_empty() {
        container(
            text("Пошук та підготовка HD-прев'ю у LittleSkin, Mojang, Ely.by та MineSkin…")
                .size(12.5)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .padding(18)
        .style(theme::subtle_row_style(p))
        .into()
    } else if wui.online_hits.is_empty() {
        container(
            text(if wui.hd_only {
                "За цим запитом HD-скінів (128×128+) не знайдено. Спробуй інше слово (напр. anime, knight, girl) або вимкни фільтр «Тільки HD»."
            } else {
                "Нічого не знайдено. Спробуй ввести інший нік або англійське слово (напр. knight, warrior, fox)."
            })
            .size(12.5)
            .color(p.text_secondary),
        )
        .width(Length::Fill)
        .padding(18)
        .style(theme::subtle_row_style(p))
        .into()
    } else {
        let previewing_id = app.preview_skin.as_ref().map(|pv| pv.hit.id.as_str());
        let mut grid = column![].spacing(10);

        for chunk in wui.online_hits.chunks(4) {
            let mut grid_row = row![].spacing(10).width(Length::Fill);
            for hit in chunk {
                let src_col = match hit.source.as_str() {
                    "LittleSkin HD" => p.success,
                    "LittleSkin" => p.accent_solid,
                    "Mojang" => p.success,
                    "Ely.by" => p.info,
                    _ => p.accent_solid,
                };
                let is_hd = hit.width >= 128 || hit.height >= 128;
                let is_previewed = previewing_id == Some(hit.id.as_str());

                let preview_handle = hit
                    .preview_path
                    .as_ref()
                    .and_then(|pp| app.cached_avatar(pp))
                    .or_else(|| hit.avatar_path.as_ref().and_then(|ap| app.cached_avatar(ap)));

                let preview_content: Element<'_, Message> = if let Some(handle) = preview_handle {
                    image(handle)
                        .width(80)
                        .height(160)
                        .content_fit(ContentFit::Contain)
                        .into()
                } else {
                    icon(Icon::User, 26.0, src_col).into()
                };

                let preview_box = with_tooltip(
                    button(
                        container(preview_content)
                            .width(Length::Fill)
                            .height(168)
                            .center_x(Length::Fill)
                            .center_y(168),
                    )
                    .width(Length::Fill)
                    .padding(4)
                    .style(theme::skin_preview_button_style(p, is_previewed))
                    .on_press(Message::PreviewOnlineSkin(hit.clone())),
                    "Натисни, щоб приміряти скін у 3D-студії",
                    iced::widget::tooltip::Position::Top,
                    p,
                );

                let res_label = if is_hd {
                    format!("HD {}×{}", hit.width, hit.height)
                } else {
                    format!("{}×{}", hit.width, hit.height)
                };

                let card = container(
                    column![
                        preview_box,
                        text(&hit.name)
                            .font(fonts::UI_SEMIBOLD)
                            .size(13)
                            .color(p.text_primary),
                        row![
                            badge(&hit.source, src_col, true),
                            badge(res_label, if is_hd { p.success } else { p.text_dim }, is_hd),
                            badge(
                                if hit.model == SkinModel::Slim {
                                    "Slim"
                                } else {
                                    "Classic"
                                },
                                p.text_secondary,
                                false,
                            ),
                        ]
                        .spacing(4),
                        row![
                            with_tooltip(
                                button(text("3D").font(fonts::UI_SEMIBOLD).size(11.5))
                                    .padding([6, 10])
                                    .style(theme::pill_button_style(p, is_previewed))
                                    .on_press(Message::PreviewOnlineSkin(hit.clone())),
                                "Приміряти в 3D-студії зверху",
                                iced::widget::tooltip::Position::Top,
                                p,
                            ),
                            button(
                                row![
                                    icon(Icon::Download, 12.0, p.text_inverse),
                                    text("Одягнути").font(fonts::UI_SEMIBOLD).size(11.5),
                                ]
                                .spacing(5)
                                .align_y(Alignment::Center),
                            )
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(theme::primary_button_style(p))
                            .on_press(Message::DownloadAndApplyOnlineSkin(hit.clone())),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(8),
                )
                .width(Length::Fill)
                .padding(10)
                .style(theme::subtle_row_style(p));

                grid_row = grid_row.push(card);
            }
            for _ in chunk.len()..4 {
                grid_row = grid_row.push(space::horizontal().width(Length::Fill));
            }
            grid = grid.push(grid_row);
        }

        grid.into()
    };

    column![search_row, results].spacing(10).into()
}

fn view_my_capes(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let active_cape_id = app.active_account().and_then(|a| a.cape_id.as_deref());

    if app.wardrobe.capes.is_empty() {
        return container(
            column![
                text("У Гардеробі ще немає плащів")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                text("Додай будь-який PNG-плащ (64×32 або HD 128×64 / 256×128) кнопкою зверху — він одразу з'явиться на спині 3D-персонажа та в грі.")
                    .font(fonts::UI_REGULAR)
                    .size(12)
                    .color(p.text_secondary),
            ]
            .spacing(5),
        )
        .width(Length::Fill)
        .padding(18)
        .style(theme::subtle_row_style(p))
        .into();
    }

    let mut grid = column![].spacing(10);
    for chunk in app.wardrobe.capes.chunks(4) {
        let mut grid_row = row![].spacing(10).width(Length::Fill);
        for c in chunk {
            let is_active = active_cape_id == Some(c.id.as_str());
            let preview_el: Element<'_, Message> = if let Some(ref pp) = c.preview_path
                && let Some(handle) = app.cached_avatar(pp)
            {
                container(
                    image(handle)
                        .width(86)
                        .height(138)
                        .content_fit(ContentFit::Contain),
                )
                .width(Length::Fill)
                .height(152)
                .center_x(Length::Fill)
                .center_y(152)
                .style(theme::console_box_style(p))
                .into()
            } else {
                container(icon(Icon::Sparkles, 24.0, p.accent_solid))
                    .width(Length::Fill)
                    .height(152)
                    .center_x(Length::Fill)
                    .center_y(152)
                    .style(theme::console_box_style(p))
                    .into()
            };

            let action_btn: Element<'_, Message> = if is_active {
                button(
                    text("Зняти плащ")
                        .font(fonts::UI_SEMIBOLD)
                        .size(11.5)
                        .width(Length::Fill)
                        .align_x(iced::alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([6, 8])
                .style(theme::secondary_button_style(p))
                .on_press(Message::ApplyCapeToActiveAccount(None))
                .into()
            } else {
                button(
                    text("Одягнути")
                        .font(fonts::UI_SEMIBOLD)
                        .size(11.5)
                        .width(Length::Fill)
                        .align_x(iced::alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([6, 8])
                .style(theme::primary_button_style(p))
                .on_press(Message::ApplyCapeToActiveAccount(Some(c.id.clone())))
                .into()
            };

            let res_label = if c.width >= 128 {
                format!("HD {}×{}", c.width, c.height)
            } else {
                format!("{}×{}", c.width, c.height)
            };

            let card = container(
                column![
                    preview_el,
                    text(&c.name)
                        .font(fonts::UI_SEMIBOLD)
                        .size(13)
                        .color(p.text_primary),
                    badge(res_label, if c.width >= 128 { p.success } else { p.text_secondary }, c.width >= 128),
                    row![
                        action_btn,
                        button(icon(Icon::Trash, 13.0, p.danger))
                            .padding([6, 8])
                            .style(theme::danger_button_style(p))
                            .on_press(Message::RemoveCape(c.id.clone())),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(10)
            .style(theme::subtle_row_style(p));

            grid_row = grid_row.push(card);
        }
        for _ in chunk.len()..4 {
            grid_row = grid_row.push(space::horizontal().width(Length::Fill));
        }
        grid = grid.push(grid_row);
    }

    grid.into()
}
