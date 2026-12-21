//! Кореневий каркас UI: `view()`, titlebar, острівкова ліва панель і верхня панель навігації.

use iced::widget::{
    button, column, container, image, mouse_area, row, scrollable, space, stack, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Length, Padding};

use exm_core::model::AccountKind;

use crate::design::fonts;
use crate::design::icons::{Icon, icon};
use crate::design::theme::{self, RAIL_WIDTH, TITLEBAR_HEIGHT, ThemePalette};
use crate::design::themes::SceneMood;
use crate::design::widgets::{hairline, status_dot, theme_backdrop, with_tooltip};
use crate::state::{Message, Section};
use crate::views::{self, instance_monogram, loader_emblem_colors};

use super::{App, hex_white};

impl App {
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

        let hour = chrono::Timelike::hour(&chrono::Local::now());
        let scene_mood = SceneMood {
            late_night: hour < 5,
            p2p_active: self.social.active_session_id.is_some(),
            syncing_mods: self.social.sync_plan_modal.is_some()
                || self.social.pending_join_after_sync.is_some(),
        };

        // Цілісний фон (кешований арт-фон теми або безшовний градієнт + живі частинки + SceneMood + ритуал запуску)
        let mut layers = stack![
            theme_backdrop(
                &self.backdrop_cache,
                self.theme_kind,
                self.background_style,
                self.animated_wallpaper && !self.global_config.low_spec_mode,
                self.anim_time,
                launch_boost,
                scene_mood,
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
            let ver = self.artifact_verifications.get(&modal.artifact.id);
            Some(views::modals::view_interceptor_modal(p, modal, ver))
        } else if let Some(plan) = &self.catalog.cart_plan_modal {
            Some(views::modals::view_batch_install_modal(p, plan))
        } else if let Some((inst_id, plan)) = &self.opt_plan_modal {
            Some(views::modals::view_optimization_modal(
                p,
                *inst_id,
                plan,
                self.opt_apply_patches,
            ))
        } else if let Some((title, sugs)) = &self.catalog.synergy_modal {
            Some(views::modals::view_synergy_modal(
                p,
                title,
                sugs,
                self.catalog.synergy_loading,
            ))
        } else if let Some(dup) = &self.duplicate_modal {
            Some(views::modals::view_duplicate_modal(p, dup))
        } else if let Some(plan) = &self.social.sync_plan_modal {
            Some(views::modals::view_mod_sync_modal(p, plan))
        } else if let Some((id, name)) = &self.confirm_delete {
            Some(views::modals::view_confirm_delete_modal(p, *id, name))
        } else if let Some(fb) = &self.feedback_modal {
            Some(views::modals::view_feedback_modal(
                p,
                fb,
                self.feedback_active,
                self.feedback_detail.as_deref(),
            ))
        } else if let Some(ver) = &self.whats_new_modal {
            let notes = self
                .available_update
                .as_ref()
                .filter(|u| u.latest_version == *ver)
                .map(|u| u.release_notes.as_str());
            Some(views::modals::view_whats_new_modal(p, ver, notes))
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

        let feedback_btn = with_tooltip(
            button(
                container(icon(Icon::Sparkles, 13.0, if self.feedback_active { p.accent_solid } else { p.text_secondary }))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(30)
            .height(24)
            .style(theme::titlebar_button_style(p, false))
            .on_press(Message::OpenFeedbackModal),
            self.tr().feedback_tooltip,
            iced::widget::tooltip::Position::Bottom,
            p,
        );

        let win_controls = row![
            feedback_btn,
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
                            text(sec.label_for(self.tr()))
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
                    text(self.tr().new_instance)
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
                        text(format!("{}: {}", self.tr().theme_prefix, self.theme_kind.label()))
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
                        text(self.tr().nav_settings)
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
            text(self.section.label_for(self.tr()))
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

