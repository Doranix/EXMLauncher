//! Екран «Друзі, LAN-тунель та Mod Sync» (Фази 3–4).

use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};

use launcher_core::model::{AccessMode, PresenceStatus};

use crate::app::App;
use crate::design::fonts;
use crate::design::icons::{Icon, icon};
use crate::design::theme::{self, ThemePalette};
use crate::design::widgets::status_dot;
use crate::state::Message;
use crate::views::badge;

pub fn view_friends(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let my_code = app
        .social
        .my_friend_code
        .as_ref()
        .map(|c| c.0.as_str())
        .unwrap_or("Генерація Ed25519…");

    let active_inst = app
        .selected_instance
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.instances.first());

    let header = row![
        column![
            text("Друзі, LAN-світи та Mod Sync")
                .font(fonts::UI_SEMIBOLD)
                .size(26)
                .color(p.text_primary),
            text("Крипто-ідентичність Ed25519 · Автовиявлення LAN · Прямий тунель і синхронізація модів без сирих IP.")
                .size(12)
                .color(p.text_secondary),
        ]
        .spacing(3),
        space::horizontal(),
        button(
            row![
                text("Friend Code:").size(11).color(p.text_secondary),
                text(my_code)
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(p.accent_solid),
                icon(Icon::Copy, 13.5, p.text_secondary),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([7, 13])
        .style(theme::secondary_button_style(p))
        .on_press(Message::CopyToClipboard(
            my_code.to_owned(),
            "Friend Code",
        )),
    ]
    .align_y(Alignment::Center);

    // 1. Панель хостингу поточного інстансу (відкрити LAN-світ друзям)
    let host_card: Element<'_, Message> = if let Some(session_id) = app.social.active_session_id {
        let invite = app
            .social
            .active_invite_code
            .as_deref()
            .unwrap_or("…");
        container(
            column![
                row![
                    status_dot(p.success, 10.0),
                    text("Тунель хоста активний — друзі можуть приєднуватись і синхронізувати моди!")
                        .font(fonts::UI_SEMIBOLD)
                        .size(14)
                        .color(p.success),
                    space::horizontal(),
                    button(text("■ Зупинити хостинг").font(fonts::UI_SEMIBOLD).size(12))
                        .padding([7, 14])
                        .style(theme::danger_button_style(p))
                        .on_press(Message::StopHostWorld(session_id)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text("Код запрошення (передай другу для вставки у верхнє поле на Головній):")
                    .size(11.5)
                    .color(p.text_secondary),
                row![
                    container(
                        text(invite)
                            .font(fonts::MONO)
                            .size(11.5)
                            .color(p.accent_solid),
                    )
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(theme::console_box_style(p)),
                    button(
                        row![
                            icon(Icon::Copy, 14.0, p.text_primary),
                            text("Копіювати").size(12),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([8, 14])
                    .style(theme::secondary_button_style(p))
                    .on_press(Message::CopyToClipboard(
                        invite.to_owned(),
                        "Код запрошення",
                    )),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style(p))
        .into()
    } else {
        let host_btn: Element<'_, Message> = if let Some(inst) = active_inst {
            button(
                text(format!("Відкрити «{}» друзям", inst.name))
                    .font(fonts::UI_SEMIBOLD)
                    .size(13),
            )
            .padding([8, 18])
            .style(theme::play_button_style(p))
            .on_press(Message::StartHostWorld(inst.id))
            .into()
        } else {
            button(text("Спочатку створи інстанс").size(12))
                .padding([8, 14])
                .style(theme::secondary_button_style(p))
                .into()
        };

        container(
            column![
                text("Опублікувати відкритий LAN-світ (Хостинг + Mod Sync)")
                    .font(fonts::UI_SEMIBOLD)
                    .size(15)
                    .color(p.text_primary),
                text("Відкрий світ для локальної мережі в Minecraft, вкажи LAN-порт нижче — лаунчер автоматично згенерує sync-manifest.json і підніме тунель.")
                    .size(12)
                    .color(p.text_secondary),
                row![
                    text_input("LAN-порт (напр. 25565)", &app.social.host_lan_port)
                        .font(fonts::MONO)
                        .size(12.5)
                        .padding([8, 11])
                        .width(170)
                        .style(theme::input_style(p))
                        .on_input(Message::HostLanPortChanged),
                    access_pill(p, app.social.host_access, AccessMode::FriendsOnly, "Тільки друзі"),
                    access_pill(p, app.social.host_access, AccessMode::ByCode, "За кодом"),
                    access_pill(p, app.social.host_access, AccessMode::InviteOnly, "За запрошенням"),
                    space::horizontal(),
                    host_btn,
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style(p))
        .into()
    };

    // 2. Додати друга / приєднатися за кодом
    let add_join_row = row![
        container(
            column![
                text("Додати друга за Friend Code")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                row![
                    text_input("EXM-7Q4K-2ZPA@Ім'я", &app.social.add_friend_input)
                        .font(fonts::MONO)
                        .size(12.5)
                        .padding([8, 11])
                        .style(theme::input_style(p))
                        .on_input(Message::AddFriendInputChanged)
                        .on_submit(Message::SubmitAddFriend),
                    button(text("+ Додати").font(fonts::UI_SEMIBOLD).size(12.5))
                        .padding([8, 15])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::SubmitAddFriend),
                ]
                .spacing(8),
            ]
            .spacing(8),
        )
        .width(Length::FillPortion(1))
        .padding(14)
        .style(theme::card_style(p)),
        container(
            column![
                text("Приєднатися за кодом запрошення")
                    .font(fonts::UI_SEMIBOLD)
                    .size(14)
                    .color(p.text_primary),
                row![
                    text_input("EXM-JOIN-…", &app.social.join_invite_input)
                        .font(fonts::MONO)
                        .size(12.5)
                        .padding([8, 11])
                        .style(theme::input_style(p))
                        .on_input(Message::JoinInviteInputChanged)
                        .on_submit(Message::SubmitJoinByInvite),
                    button(text("▷ Приєднатися").font(fonts::UI_SEMIBOLD).size(12.5))
                        .padding([8, 15])
                        .style(theme::success_button_style(p))
                        .on_press(Message::SubmitJoinByInvite),
                ]
                .spacing(8),
            ]
            .spacing(8),
        )
        .width(Length::FillPortion(1))
        .padding(14)
        .style(theme::card_style(p)),
    ]
    .spacing(12);

    // 3. Список друзів та виявлених LAN-світів
    let mut friends_list = column![
        row![
            text(format!("Друзі та LAN-світи ({})", app.friends.len()))
                .font(fonts::UI_SEMIBOLD)
                .size(14)
                .color(p.text_secondary),
            space::horizontal(),
            if let Some(inst) = active_inst {
                button(text("Відкотити Mod Sync").size(11.5))
                    .padding([5, 11])
                    .style(theme::ghost_button_style(p))
                    .on_press(Message::RollbackModSync(inst.id))
            } else {
                button(text("")).padding(0).style(theme::ghost_button_style(p))
            }
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    if app.friends.is_empty() {
        friends_list = friends_list.push(
            container(
                text("Список друзів порожній. Додай Friend Code друга або запусти другий EXMLauncher у тій самій мережі — LAN-світи з'являться автоматично.")
                    .size(12.5)
                    .color(p.text_secondary),
            )
            .width(Length::Fill)
            .padding(20)
            .style(theme::subtle_row_style(p)),
        );
    } else {
        for f in &app.friends {
            let (st_lbl, st_col) = match &f.presence {
                PresenceStatus::Hosting => ("Хостить світ", p.accent_top),
                PresenceStatus::Online => ("Онлайн", p.success),
                PresenceStatus::InGame { .. } => ("У грі", p.success),
                PresenceStatus::Offline => ("Офлайн", p.text_dim),
            };

            let mut r = row![
                status_dot(st_col, 10.0),
                column![
                    row![
                        text(&f.display_name)
                            .font(fonts::UI_SEMIBOLD)
                            .size(14)
                            .color(p.text_primary),
                        badge(&f.friend_code.0, p.text_secondary, true),
                        badge(st_lbl, st_col, false),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                    text(
                        f.open_world
                            .as_ref()
                            .map(|w| format!("Світ «{}» · MC {}", w.world_name, w.minecraft_version))
                            .unwrap_or_else(|| "Немає відкритого світу".into())
                    )
                    .size(11.5)
                    .color(p.text_secondary),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            if let Some(w) = &f.open_world {
                r = r
                    .push(
                        button(text("Синхронізувати моди").size(12))
                            .padding([6, 12])
                            .style(theme::secondary_button_style(p))
                            .on_press(Message::SyncWithFriend(f.node_id.clone())),
                    )
                    .push(
                        button(text("▷ Увійти").font(fonts::UI_SEMIBOLD).size(12))
                            .padding([6, 14])
                            .style(theme::primary_button_style(p))
                            .on_press(Message::JoinFriendWorld(f.node_id.clone(), w.session_id)),
                    );
            }

            r = r.push(
                button(text("✕").size(11))
                    .padding([5, 9])
                    .style(theme::danger_button_style(p))
                    .on_press(Message::RemoveFriend(f.node_id.clone())),
            );

            friends_list = friends_list.push(
                container(r)
                    .width(Length::Fill)
                    .padding([11, 14])
                    .style(theme::subtle_row_style(p)),
            );
        }
    }

    container(
        scrollable(column![header, host_card, add_join_row, friends_list].spacing(14))
            .height(Length::Fill)
            .style(theme::scrollable_style(p)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(18)
    .style(theme::frosted_sheet_style(p))
    .into()
}

fn access_pill<'a>(
    p: ThemePalette,
    current: AccessMode,
    target: AccessMode,
    label: &'static str,
) -> Element<'a, Message> {
    button(text(label).size(11.5))
        .padding([6, 11])
        .style(theme::pill_button_style(p, current == target))
        .on_press(Message::HostAccessSelected(target))
        .into()
}
