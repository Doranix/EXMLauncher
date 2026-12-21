//! Дизайн-система EXMLauncher: синтез чистоти **Modrinth App** та легкості **Horizon**.
//!
//! Основна тема за замовчуванням — **«Graphite Aurora»** (нейтральний глибокий графіт `#111318`,
//! делікатне атмосферне сяйво зверху й бірюзово-сапфіровий градієнтний акцент).
//! Усі 6 тем — темні сюжетні пресети з власним пейзажем та фірмовою живою анімацією.

use iced::border::Radius;
use iced::gradient::Linear;
use iced::widget::{button, container, progress_bar, scrollable, slider, text_input};
use iced::{Background, Border, Color, Radians, Shadow, Theme, Vector};

pub const TITLEBAR_HEIGHT: f32 = 34.0;
pub const RAIL_WIDTH: f32 = 60.0;
pub const RADIUS_SHEET: f32 = 14.0;
pub const RADIUS_CARD: f32 = 11.0;
pub const RADIUS_CONTROL: f32 = 9.0;
pub const RADIUS_PILL: f32 = 99.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackgroundStyle {
    #[default]
    Artwork,
    Gradient,
}

impl BackgroundStyle {
    pub fn config_key(self) -> &'static str {
        match self {
            Self::Artwork => "artwork",
            Self::Gradient => "gradient",
        }
    }

    pub fn from_config_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "gradient" => Self::Gradient,
            _ => Self::Artwork,
        }
    }
}

pub use crate::design::themes::ThemeKind;

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_light: bool,
    // Атмосферний фон вікна
    pub bg_base: Color,
    pub bg_mid: Color,
    pub bg_bottom: Color,
    pub aurora_primary: Color,
    pub aurora_secondary: Color,
    // Поверхні рейки, листів, карток
    pub rail_top: Color,
    pub rail_bot: Color,
    pub sheet_top: Color,
    pub sheet_mid: Color,
    pub sheet_bot: Color,
    pub card_top: Color,
    pub card_mid: Color,
    pub card_bot: Color,
    pub card_selected_top: Color,
    pub card_selected_mid: Color,
    pub card_selected_bot: Color,
    pub input_bg: Color,
    pub row_hover: Color,
    pub hairline: Color,
    // Акценти (3-ступеневий градієнт)
    pub accent_top: Color,
    pub accent_mid: Color,
    pub accent_bot: Color,
    pub accent_solid: Color,
    // Типографіка та рамки
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_dim: Color,
    pub text_inverse: Color,
    pub border_subtle: Color,
    pub border_main: Color,
    pub bevel: Color,
    // Статуси
    pub success: Color,
    pub warn: Color,
    pub danger: Color,
    pub info: Color,
}

impl ThemePalette {
    pub fn for_kind(kind: ThemeKind) -> Self {
        kind.palette()
    }

    pub fn iced_theme(self) -> Theme {
        let name = if self.is_light {
            "EXMLauncher Light"
        } else {
            "EXMLauncher Dark"
        };
        Theme::custom(
            name.to_owned(),
            iced::theme::Palette {
                background: self.bg_base,
                text: self.text_primary,
                primary: self.accent_solid,
                success: self.success,
                warning: self.warn,
                danger: self.danger,
            },
        )
    }
}

pub const fn hex(v: u32) -> Color {
    Color {
        r: ((v >> 16) & 0xFF) as f32 / 255.0,
        g: ((v >> 8) & 0xFF) as f32 / 255.0,
        b: (v & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub fn with_alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

pub fn grad2(deg: f32, start: Color, end: Color) -> Background {
    Background::Gradient(iced::Gradient::Linear(
        Linear::new(Radians(deg.to_radians()))
            .add_stop(0.0, start)
            .add_stop(1.0, end),
    ))
}

pub fn grad3(deg: f32, c0: Color, c1: Color, c2: Color) -> Background {
    Background::Gradient(iced::Gradient::Linear(
        Linear::new(Radians(deg.to_radians()))
            .add_stop(0.0, c0)
            .add_stop(0.5, c1)
            .add_stop(1.0, c2),
    ))
}

// ───────────────────── Контейнери та скляні поверхні ─────────────────────

pub fn titlebar_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(with_alpha(p.rail_top, 0.72))),
        border: Border {
            color: p.hairline,
            width: 0.0,
            radius: Radius::default(),
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn rail_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad2(180.0, p.rail_top, p.rail_bot)),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: Radius::from(16.0),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.34),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

/// Острівковий стиль закріпленої розширеної лівої панелі (#21).
pub fn rail_island_pinned_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad2(180.0, with_alpha(p.rail_top, 0.94), with_alpha(p.rail_bot, 0.96))),
        border: Border {
            color: with_alpha(p.accent_solid, 0.28),
            width: 1.0,
            radius: Radius::from(16.0),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.42),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 22.0,
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn rail_overlay_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad2(
            180.0,
            with_alpha(p.rail_top, 0.985),
            with_alpha(p.rail_bot, 0.99),
        )),
        border: Border {
            color: p.border_main,
            width: 1.0,
            radius: Radius::default(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if p.is_light { 0.16 } else { 0.55 }),
            offset: Vector::new(10.0, 0.0),
            blur_radius: 28.0,
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn top_bar_chip_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.card_top)),
        border: Border {
            color: p.border_subtle,
            width: 1.0,
            radius: Radius::from(RADIUS_CONTROL),
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn frosted_sheet_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad3(172.0, p.sheet_top, p.sheet_mid, p.sheet_bot)),
        border: Border {
            color: p.border_subtle,
            width: 1.0,
            radius: Radius::from(RADIUS_SHEET),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if p.is_light { 0.08 } else { 0.34 }),
            offset: Vector::new(0.0, 10.0),
            blur_radius: 26.0,
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn card_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad3(155.0, p.card_top, p.card_mid, p.card_bot)),
        border: Border {
            color: p.border_subtle,
            width: 1.0,
            radius: Radius::from(RADIUS_CARD),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if p.is_light { 0.05 } else { 0.20 }),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 14.0,
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn subtle_row_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(with_alpha(
            p.card_top,
            if p.is_light { 0.72 } else { 0.45 },
        ))),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: Radius::from(RADIUS_CONTROL),
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn hairline_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.hairline)),
        ..Default::default()
    }
}

pub fn hero_preview_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad3(
            135.0,
            p.bg_base,
            with_alpha(p.aurora_secondary, if p.is_light { 0.25 } else { 0.35 }),
            with_alpha(p.aurora_primary, if p.is_light { 0.32 } else { 0.42 }),
        )),
        border: Border {
            color: p.border_main,
            width: 1.0,
            radius: Radius::from(RADIUS_CONTROL),
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn console_box_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.input_bg)),
        border: Border {
            color: p.border_subtle,
            width: 1.0,
            radius: Radius::from(RADIUS_CONTROL),
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn bevel_line_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad3(
            90.0,
            Color::TRANSPARENT,
            p.bevel,
            Color::TRANSPARENT,
        )),
        ..Default::default()
    }
}

pub fn emblem_style(c0: Color, c1: Color, border_c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad2(135.0, c0, c1)),
        border: Border {
            color: with_alpha(border_c, 0.55),
            width: 1.0,
            radius: Radius::from(11.0),
        },
        shadow: Shadow {
            color: with_alpha(c0, 0.24),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 12.0,
        },
        ..Default::default()
    }
}

pub fn modal_backdrop_style() -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.02, 0.03, 0.06, 0.72))),
        ..Default::default()
    }
}

pub fn modal_card_style(p: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad3(155.0, p.card_top, p.sheet_mid, p.sheet_bot)),
        border: Border {
            color: p.border_main,
            width: 1.0,
            radius: Radius::from(RADIUS_SHEET),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if p.is_light { 0.16 } else { 0.55 }),
            offset: Vector::new(0.0, 16.0),
            blur_radius: 36.0,
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

pub fn toast_style(p: ThemePalette, accent: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad2(135.0, p.card_top, p.card_bot)),
        border: Border {
            color: with_alpha(accent, 0.65),
            width: 1.0,
            radius: Radius::from(RADIUS_CONTROL),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if p.is_light { 0.14 } else { 0.45 }),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 20.0,
        },
        text_color: Some(p.text_primary),
        ..Default::default()
    }
}

// ───────────────────── Кнопки, рейка, вкладки, тумблери ─────────────────────

pub fn rail_nav_button_style(
    p: ThemePalette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            Some(grad2(
                135.0,
                with_alpha(p.accent_top, if p.is_light { 0.18 } else { 0.24 }),
                with_alpha(p.accent_bot, if p.is_light { 0.14 } else { 0.20 }),
            ))
        } else if hovered {
            Some(Background::Color(p.row_hover))
        } else {
            None
        };
        button::Style {
            background: bg,
            text_color: if active {
                p.accent_solid
            } else if hovered {
                p.text_primary
            } else {
                p.text_secondary
            },
            border: Border {
                color: if active {
                    with_alpha(p.accent_solid, 0.45)
                } else {
                    Color::TRANSPARENT
                },
                width: 1.0,
                radius: Radius::from(11.0),
            },
            ..Default::default()
        }
    }
}

pub fn dock_tile_style(
    p: ThemePalette,
    c0: Color,
    c1: Color,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active || hovered {
            grad2(135.0, c0, c1)
        } else {
            grad2(135.0, with_alpha(c0, 0.80), with_alpha(c1, 0.80))
        };
        button::Style {
            background: Some(bg),
            text_color: hex(0xFFFFFF),
            border: Border {
                color: if active {
                    p.accent_solid
                } else if hovered {
                    p.border_main
                } else {
                    with_alpha(c0, 0.35)
                },
                width: if active { 2.0 } else { 1.0 },
                radius: Radius::from(if active { 12.0 } else { 10.0 }),
            },
            shadow: if active {
                Shadow {
                    color: with_alpha(p.accent_solid, 0.34),
                    offset: Vector::new(0.0, 3.0),
                    blur_radius: 12.0,
                }
            } else {
                Shadow::default()
            },
            ..Default::default()
        }
    }
}

pub fn sheet_tab_style(
    p: ThemePalette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            Some(grad2(
                135.0,
                with_alpha(p.accent_top, if p.is_light { 0.16 } else { 0.22 }),
                with_alpha(p.accent_bot, if p.is_light { 0.10 } else { 0.14 }),
            ))
        } else if hovered {
            Some(Background::Color(p.row_hover))
        } else {
            None
        };
        button::Style {
            background: bg,
            text_color: if active || hovered {
                p.text_primary
            } else {
                p.text_secondary
            },
            border: Border {
                color: if active {
                    with_alpha(p.accent_solid, 0.42)
                } else {
                    Color::TRANSPARENT
                },
                width: 1.0,
                radius: Radius::from(RADIUS_CONTROL),
            },
            ..Default::default()
        }
    }
}

/// Головна кнопка запуску «Грати» (виразний градієнт + м'яке світіння).
pub fn play_button_style(p: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if hovered {
            grad3(110.0, p.accent_top, p.accent_top, p.accent_mid)
        } else {
            grad3(110.0, p.accent_top, p.accent_mid, p.accent_bot)
        };
        button::Style {
            background: Some(bg),
            text_color: p.text_inverse,
            border: Border {
                color: with_alpha(p.bevel, 0.35),
                width: 1.0,
                radius: Radius::from(11.0),
            },
            shadow: Shadow {
                color: with_alpha(p.accent_mid, if hovered { 0.48 } else { 0.32 }),
                offset: Vector::new(0.0, 5.0),
                blur_radius: if hovered { 20.0 } else { 14.0 },
            },
            ..Default::default()
        }
    }
}

pub fn primary_button_style(p: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);
        let bg = if disabled {
            Background::Color(with_alpha(p.accent_mid, 0.25))
        } else if hovered {
            grad2(115.0, p.accent_top, p.accent_mid)
        } else {
            grad3(115.0, p.accent_top, p.accent_mid, p.accent_bot)
        };
        button::Style {
            background: Some(bg),
            text_color: if disabled {
                p.text_dim
            } else {
                p.text_inverse
            },
            border: Border {
                color: with_alpha(p.accent_top, 0.30),
                width: 1.0,
                radius: Radius::from(RADIUS_CONTROL),
            },
            shadow: if disabled {
                Shadow::default()
            } else {
                Shadow {
                    color: with_alpha(p.accent_mid, 0.24),
                    offset: Vector::new(0.0, 3.0),
                    blur_radius: 10.0,
                }
            },
            ..Default::default()
        }
    }
}

pub fn glass_icon_button_style(p: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                p.card_selected_top
            } else {
                p.card_top
            })),
            text_color: if hovered {
                p.text_primary
            } else {
                p.text_secondary
            },
            border: Border {
                color: if hovered {
                    p.border_main
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: Radius::from(10.0),
            },
            ..Default::default()
        }
    }
}

pub fn secondary_button_style(p: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);
        button::Style {
            background: Some(if hovered {
                grad2(135.0, p.card_selected_top, p.card_selected_bot)
            } else {
                grad2(135.0, p.card_top, p.card_bot)
            }),
            text_color: if disabled {
                p.text_dim
            } else {
                p.text_primary
            },
            border: Border {
                color: if hovered {
                    p.border_main
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: Radius::from(RADIUS_CONTROL),
            },
            ..Default::default()
        }
    }
}

pub fn ghost_button_style(p: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if hovered {
                Some(Background::Color(p.row_hover))
            } else {
                None
            },
            text_color: if hovered {
                p.text_primary
            } else {
                p.text_secondary
            },
            border: Border {
                color: if hovered {
                    p.border_subtle
                } else {
                    Color::TRANSPARENT
                },
                width: 1.0,
                radius: Radius::from(RADIUS_CONTROL),
            },
            ..Default::default()
        }
    }
}

pub fn instance_card_button_style(
    p: ThemePalette,
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected {
            grad3(
                145.0,
                p.card_selected_top,
                p.card_selected_mid,
                p.card_selected_bot,
            )
        } else if hovered {
            grad3(
                145.0,
                with_alpha(p.card_selected_top, 0.72),
                p.card_mid,
                p.card_bot,
            )
        } else {
            grad3(145.0, p.card_top, p.card_mid, p.card_bot)
        };
        button::Style {
            background: Some(bg),
            text_color: p.text_primary,
            border: Border {
                color: if selected {
                    with_alpha(p.accent_solid, 0.65)
                } else if hovered {
                    p.border_main
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: Radius::from(RADIUS_CARD),
            },
            ..Default::default()
        }
    }
}

pub fn pill_button_style(
    p: ThemePalette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            grad2(
                125.0,
                with_alpha(p.accent_top, if p.is_light { 0.16 } else { 0.24 }),
                with_alpha(p.accent_bot, if p.is_light { 0.12 } else { 0.20 }),
            )
        } else if hovered {
            Background::Color(p.row_hover)
        } else {
            Background::Color(with_alpha(p.card_top, 0.55))
        };
        button::Style {
            background: Some(bg),
            text_color: if active {
                p.accent_solid
            } else if hovered {
                p.text_primary
            } else {
                p.text_secondary
            },
            border: Border {
                color: if active {
                    with_alpha(p.accent_solid, 0.52)
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: Radius::from(RADIUS_PILL),
            },
            ..Default::default()
        }
    }
}

/// Прямокутна рамка прев'ю скіна в картці Гардероба (без овального pill-радіуса).
pub fn skin_preview_button_style(
    p: ThemePalette,
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected {
            grad2(
                145.0,
                with_alpha(p.accent_top, 0.16),
                with_alpha(p.accent_bot, 0.10),
            )
        } else if hovered {
            Background::Color(with_alpha(p.card_selected_top, 0.85))
        } else {
            Background::Color(p.input_bg)
        };
        button::Style {
            background: Some(bg),
            text_color: p.text_primary,
            border: Border {
                color: if selected {
                    with_alpha(p.accent_solid, 0.65)
                } else if hovered {
                    p.border_main
                } else {
                    p.border_subtle
                },
                width: if selected { 1.5 } else { 1.0 },
                radius: Radius::from(10.0),
            },
            ..Default::default()
        }
    }
}

/// Трек pill-тумблера (38×20 px) — сама кнопка без тексту `ON/OFF`.
pub fn pill_toggle_track_style(
    p: ThemePalette,
    enabled: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if enabled {
            grad2(115.0, p.accent_top, p.accent_mid)
        } else {
            Background::Color(if hovered {
                with_alpha(p.text_dim, 0.45)
            } else {
                with_alpha(p.text_dim, 0.30)
            })
        };
        button::Style {
            background: Some(bg),
            text_color: p.text_inverse,
            border: Border {
                color: if enabled {
                    with_alpha(p.accent_top, 0.45)
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: Radius::from(RADIUS_PILL),
            },
            ..Default::default()
        }
    }
}

pub fn pill_toggle_knob_style(p: ThemePalette, enabled: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(if enabled || p.is_light {
            hex(0xFFFFFF)
        } else {
            hex(0xCFD7E6)
        })),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: Radius::from(RADIUS_PILL),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.25),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 3.0,
        },
        ..Default::default()
    }
}

pub fn titlebar_button_style(
    p: ThemePalette,
    is_close: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if hovered {
                Some(Background::Color(if is_close {
                    with_alpha(p.danger, 0.28)
                } else {
                    p.row_hover
                }))
            } else {
                None
            },
            text_color: if hovered && is_close {
                p.danger
            } else if hovered {
                p.text_primary
            } else {
                p.text_secondary
            },
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: Radius::from(6.0),
            },
            ..Default::default()
        }
    }
}

pub fn pill_badge_style(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(grad2(
            120.0,
            with_alpha(color, 0.19),
            with_alpha(color, 0.11),
        )),
        border: Border {
            color: with_alpha(color, 0.34),
            width: 1.0,
            radius: Radius::from(RADIUS_PILL),
        },
        text_color: Some(color),
        ..Default::default()
    }
}

pub fn input_style(p: ThemePalette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        let hovered = matches!(status, text_input::Status::Hovered);
        text_input::Style {
            background: Background::Color(p.input_bg),
            border: Border {
                color: if focused {
                    p.accent_solid
                } else if hovered {
                    p.border_main
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: Radius::from(RADIUS_CONTROL),
            },
            icon: p.text_secondary,
            placeholder: p.text_dim,
            value: p.text_primary,
            selection: with_alpha(p.accent_solid, 0.30),
        }
    }
}

pub fn slider_style(p: ThemePalette) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_, status| {
        let active = matches!(status, slider::Status::Hovered | slider::Status::Dragged);
        slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    grad2(90.0, p.accent_top, p.accent_bot),
                    Background::Color(with_alpha(p.text_dim, 0.28)),
                ),
                width: 5.0,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: Radius::from(RADIUS_PILL),
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle {
                    radius: if active { 8.5 } else { 7.5 },
                },
                background: Background::Color(hex(0xFFFFFF)),
                border_width: 2.0,
                border_color: p.accent_solid,
            },
        }
    }
}

pub fn danger_button_style(p: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                with_alpha(p.danger, 0.24)
            } else {
                with_alpha(p.danger, 0.13)
            })),
            text_color: p.danger,
            border: Border {
                color: with_alpha(p.danger, if hovered { 0.65 } else { 0.36 }),
                width: 1.0,
                radius: Radius::from(RADIUS_CONTROL),
            },
            ..Default::default()
        }
    }
}

pub fn success_button_style(p: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                with_alpha(p.success, 0.24)
            } else {
                with_alpha(p.success, 0.13)
            })),
            text_color: p.success,
            border: Border {
                color: with_alpha(p.success, if hovered { 0.65 } else { 0.36 }),
                width: 1.0,
                radius: Radius::from(RADIUS_CONTROL),
            },
            ..Default::default()
        }
    }
}

pub fn progress_bar_style(p: ThemePalette) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_| progress_bar::Style {
        background: Background::Color(p.input_bg),
        bar: grad2(90.0, p.accent_top, p.accent_bot),
        border: Border {
            color: p.border_subtle,
            width: 1.0,
            radius: Radius::from(RADIUS_PILL),
        },
    }
}

pub fn scrollable_style(
    p: ThemePalette,
) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_, status| {
        let hovered = matches!(
            status,
            scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. }
        );
        let rail = scrollable::Rail {
            background: Some(Background::Color(Color::TRANSPARENT)),
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: Background::Color(if hovered {
                    with_alpha(p.accent_solid, 0.55)
                } else {
                    with_alpha(p.text_dim, 0.34)
                }),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: Radius::from(RADIUS_PILL),
                },
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
            auto_scroll: scrollable::AutoScroll {
                background: Background::Color(p.card_top),
                border: Border::default(),
                shadow: Shadow::default(),
                icon: p.text_secondary,
            },
        }
    }
}
