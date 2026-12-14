//! Екран «Виділені сервери» (Фаза 5): створення сервера з інстансу в 1 клік
//! (фільтрація client-only модів, eula, PrivateTunnel / Online), запуск, RAM/TPS та жива консоль.

use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};

use launcher_core::model::{LogLevel, OnlineModePolicy, ServerState};

use crate::app::App;
use crate::design::fonts;
use crate::design::theme::{self, ThemePalette};
use crate::design::widgets::status_dot;
use crate::state::Message;
use crate::views::badge;

pub fn view_servers(app: &App, p: ThemePalette) -> Element<'_, Message> {
    let source_inst = app
        .servers_ui
        .source_instance
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.selected_instance.and_then(|id| app.instances.iter().find(|i| i.id == id)))
        .or_else(|| app.instances.first());

    let header = row![
        column![
            text("Виділені сервери")
                .font(fonts::UI_SEMIBOLD)
                .size(26)
                .color(p.text_primary),
            text("Підніми сервер із будь-якого інстансу в один клік: автозавантаження server.jar, фільтр client-only модів, консоль і бекапи.")
                .size(12)
                .color(p.text_secondary),
        ]
        .spacing(3),
        space::horizontal(),
        badge(format!("Серверів: {}", app.servers.len()), p.accent_top, true),
    ]
    .align_y(Alignment::Center);

    // 1. Панель створення сервера з інстансу
    let mut inst_pills = row![text("Джерело:").size(12).color(p.text_secondary)]
        .spacing(6)
        .align_y(Alignment::Center);
    for inst in app.instances.iter().take(5) {
        let active = source_inst.is_some_and(|s| s.id == inst.id);
        inst_pills = inst_pills.push(
            button(text(format!("{} ({})", inst.name, inst.minecraft_version)).size(11.5))
                .padding([4, 10])
                .style(theme::pill_button_style(p, active))
                .on_press(Message::ServerSourceInstanceSelected(inst.id)),
        );
    }

    let create_card = container(
        column![
            text("Створити виділений сервер з інстансу")
                .font(fonts::UI_SEMIBOLD)
                .size(15)
                .color(p.text_primary),
            inst_pills,
            row![
                text_input("Назва сервера (напр. Вечірній SMP)", &app.servers_ui.new_server_name)
                    .size(13)
                    .padding([8, 12])
                    .style(theme::input_style(p))
                    .on_input(Message::ServerNameChanged)
                    .on_submit(Message::CreateServerFromInstance),
                button(text("+ Створити сервер").font(fonts::UI_SEMIBOLD).size(13))
                    .padding([8, 18])
                    .style(theme::play_button_style(p))
                    .on_press(Message::CreateServerFromInstance),
            ]
            .spacing(8),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style(p));

    // 2. Список серверів + консоль обраного сервера
    let selected_id = app
        .servers_ui
        .selected_server
        .or_else(|| app.servers.first().map(|s| s.id));

    let mut srv_list = column![].spacing(8);
    if app.servers.is_empty() {
        srv_list = srv_list.push(
            container(
                text("Ще немає жодного виділеного сервера. Обери інстанс вище й натисни «+ Створити сервер».")
                    .size(13)
                    .color(p.text_secondary),
            )
            .width(Length::Fill)
            .padding(22)
            .style(theme::subtle_row_style(p)),
        );
    } else {
        for srv in &app.servers {
            let state = app
                .server_states
                .get(&srv.id)
                .cloned()
                .unwrap_or(ServerState::Stopped);
            let stats = app.server_stats.get(&srv.id).copied().unwrap_or_default();
            let selected = selected_id == Some(srv.id);

            let (st_txt, st_col) = match state {
                ServerState::Running => ("Працює", p.success),
                ServerState::Starting | ServerState::Installing => ("Запуск…", p.warn),
                ServerState::Stopping => ("Зупинка…", p.warn),
                ServerState::Crashed { .. } => ("Помилка", p.danger),
                ServerState::Stopped => ("Зупинено", p.text_dim),
            };

            let policy_lbl = match &srv.online_mode {
                OnlineModePolicy::Online => "Online (MSA)",
                OnlineModePolicy::PrivateTunnel => "Приватний тунель",
                OnlineModePolicy::AlternativeAuth { .. } => "Alt Auth",
            };

            let action_btn: Element<'_, Message> = match state {
                ServerState::Running | ServerState::Starting => {
                    button(text("■ Зупинити").font(fonts::UI_SEMIBOLD).size(12))
                        .padding([7, 14])
                        .style(theme::danger_button_style(p))
                        .on_press(Message::StopServer(srv.id))
                        .into()
                }
                _ => button(text("▷ Запустити").font(fonts::UI_SEMIBOLD).size(12))
                    .padding([7, 16])
                    .style(theme::primary_button_style(p))
                    .on_press(Message::StartServer(srv.id))
                    .into(),
            };

            let card = button(
                row![
                    status_dot(st_col, 10.0),
                    column![
                        row![
                            text(&srv.name)
                                .font(fonts::UI_SEMIBOLD)
                                .size(15)
                                .color(p.text_primary),
                            badge(format!("MC {}", srv.minecraft_version), p.accent_top, true),
                            badge(policy_lbl, p.success, false),
                            badge(st_txt, st_col, false),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        text(format!(
                            "Порт :{} · RAM {} МБ · Гравців: {} · Виключено client-only модів: {}",
                            srv.port,
                            stats.ram_used_mib,
                            stats.players_online,
                            srv.excluded_mods.len()
                        ))
                        .font(fonts::MONO)
                        .size(11)
                        .color(p.text_secondary),
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                    action_btn,
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([12, 15])
            .style(theme::instance_card_button_style(p, selected))
            .on_press(Message::SelectServer(srv.id));

            srv_list = srv_list.push(card);
        }
    }

    let mut main_col = column![header, create_card, srv_list].spacing(12);

    // 3. Жива консоль обраного сервера з полем вводу команд (stdin)
    if let Some(sid) = selected_id {
        let mut log_lines = column![].spacing(2);
        if let Some(lines) = app.server_logs.get(&sid) {
            for l in lines.iter().rev().take(200).rev() {
                let col = match l.level {
                    LogLevel::Fatal | LogLevel::Error => p.danger,
                    LogLevel::Warn => p.warn,
                    LogLevel::Info => p.text_primary,
                    _ => p.text_dim,
                };
                log_lines = log_lines.push(text(&l.text).font(fonts::MONO).size(11.5).color(col));
            }
        } else {
            log_lines = log_lines.push(
                text("Консоль сервера — натисни «▷ Запустити», щоб побачити вивід і надсилати команди (say, op, whitelist…).")
                    .font(fonts::MONO)
                    .size(11.5)
                    .color(p.text_dim),
            );
        }

        let console_panel = container(
            column![
                text("Консоль виділеного сервера")
                    .font(fonts::UI_SEMIBOLD)
                    .size(13)
                    .color(p.text_secondary),
                container(
                    scrollable(log_lines)
                        .height(190)
                        .style(theme::scrollable_style(p)),
                )
                .width(Length::Fill)
                .padding(10)
                .style(theme::console_box_style(p)),
                row![
                    text_input("Введи команду сервера (напр. say Привіт! / op Steve)", &app.servers_ui.command_input)
                        .font(fonts::MONO)
                        .size(12)
                        .padding([8, 12])
                        .style(theme::input_style(p))
                        .on_input(Message::ServerCommandInputChanged)
                        .on_submit(Message::SendServerCommand(sid)),
                    button(text("Надіслати").font(fonts::UI_SEMIBOLD).size(12))
                        .padding([8, 16])
                        .style(theme::primary_button_style(p))
                        .on_press(Message::SendServerCommand(sid)),
                ]
                .spacing(8),
            ]
            .spacing(8),
        )
        .width(Length::Fill)
        .padding(14)
        .style(theme::card_style(p));

        main_col = main_col.push(console_panel);
    }

    container(
        scrollable(main_col)
            .height(Length::Fill)
            .style(theme::scrollable_style(p)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(18)
    .style(theme::frosted_sheet_style(p))
    .into()
}
