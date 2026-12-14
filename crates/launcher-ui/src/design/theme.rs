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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeKind {
    /// Основна флагманська тема: глибокий нейтральний графіт + бірюзово-сапфірова аврора.
    #[default]
    GraphiteAurora,
    /// Темний сланець + теплий бурштиново-кораловий градієнт.
    MidnightAmber,
    /// Класичний «Вечір» — сутінкове індиго + західний бурштин.
    Evening,
    /// Північний лід — глибокий темно-синій + крижаний ціан.
    NordicFrost,
    /// Смарагдова глибина — темно-хвойний обсидіан + біолюмінесцентний смарагд.
    EmeraldDeep,
    /// Сутінкова сакура — темно-сливовий графіт + м'який трояндово-лавандовий.
    SakuraDusk,
}

impl ThemeKind {
    pub const ALL: [Self; 6] = [
        Self::GraphiteAurora,
        Self::MidnightAmber,
        Self::Evening,
        Self::NordicFrost,
        Self::EmeraldDeep,
        Self::SakuraDusk,
    ];

    pub fn config_key(self) -> &'static str {
        match self {
            Self::GraphiteAurora => "graphite_aurora",
            Self::MidnightAmber => "midnight_amber",
            Self::Evening => "evening",
            Self::NordicFrost => "nordic_frost",
            Self::EmeraldDeep => "emerald_deep",
            Self::SakuraDusk => "sakura_dusk",
        }
    }

    pub fn from_config_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "midnight_amber" | "codex" => Self::MidnightAmber,
            "evening" => Self::Evening,
            "nordic_frost" | "night" => Self::NordicFrost,
            "emerald_deep" => Self::EmeraldDeep,
            "sakura_dusk" => Self::SakuraDusk,
            _ => Self::GraphiteAurora,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GraphiteAurora => "Graphite Aurora",
            Self::MidnightAmber => "Midnight Amber",
            Self::Evening => "Вечір",
            Self::NordicFrost => "Nordic Frost",
            Self::EmeraldDeep => "Emerald Deep",
            Self::SakuraDusk => "Sakura Dusk",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::GraphiteAurora => "Полярні гори · живі хвилі аврори",
            Self::MidnightAmber => "Нічна кузня · дихання вогнища й іскри",
            Self::Evening => "Зоряна долина · сузір'я та метеори",
            Self::NordicFrost => "Крижана печера · морозні бліки й поземка",
            Self::EmeraldDeep => "Підземні руїни · сонар-хвилі й світлячки",
            Self::SakuraDusk => "Храм сакури · ліхтарики й пелюстки",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::GraphiteAurora => Self::MidnightAmber,
            Self::MidnightAmber => Self::Evening,
            Self::Evening => Self::NordicFrost,
            Self::NordicFrost => Self::EmeraldDeep,
            Self::EmeraldDeep => Self::SakuraDusk,
            Self::SakuraDusk => Self::GraphiteAurora,
        }
    }
}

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
        match kind {
            ThemeKind::GraphiteAurora => Self::graphite_aurora(),
            ThemeKind::MidnightAmber => Self::midnight_amber(),
            ThemeKind::Evening => Self::evening(),
            ThemeKind::NordicFrost => Self::nordic_frost(),
            ThemeKind::EmeraldDeep => Self::emerald_deep(),
            ThemeKind::SakuraDusk => Self::sakura_dusk(),
        }
    }

    pub fn graphite_aurora() -> Self {
        Self {
            is_light: false,
            bg_base: hex(0x111318),
            bg_mid: hex(0x131720),
            bg_bottom: hex(0x161B24),
            aurora_primary: hex(0x2AD1C9),
            aurora_secondary: hex(0x3B82F6),
            rail_top: rgba(0x14, 0x17, 0x1F, 0.94),
            rail_bot: rgba(0x10, 0x13, 0x1A, 0.96),
            sheet_top: rgba(0x17, 0x1B, 0x24, 0.88),
            sheet_mid: rgba(0x15, 0x19, 0x21, 0.92),
            sheet_bot: rgba(0x13, 0x16, 0x1E, 0.96),
            card_top: rgba(0x1C, 0x21, 0x2C, 0.92),
            card_mid: rgba(0x18, 0x1D, 0x27, 0.94),
            card_bot: rgba(0x15, 0x19, 0x22, 0.96),
            card_selected_top: rgba(0x1D, 0x33, 0x3C, 0.92),
            card_selected_mid: rgba(0x1A, 0x27, 0x38, 0.94),
            card_selected_bot: rgba(0x16, 0x20, 0x2E, 0.96),
            input_bg: rgba(0x0D, 0x10, 0x16, 0.86),
            row_hover: rgba(0xFF, 0xFF, 0xFF, 0.045),
            hairline: rgba(0xFF, 0xFF, 0xFF, 0.065),
            accent_top: hex(0x38E2CF),
            accent_mid: hex(0x22B8CF),
            accent_bot: hex(0x3B82F6),
            accent_solid: hex(0x2DD4BF),
            text_primary: hex(0xEEF2F8),
            text_secondary: hex(0x9BA7BC),
            text_dim: hex(0x64728A),
            text_inverse: hex(0x091318),
            border_subtle: rgba(0x7C, 0x91, 0xB8, 0.14),
            border_main: rgba(0x88, 0xA2, 0xCE, 0.24),
            bevel: rgba(0xFF, 0xFF, 0xFF, 0.14),
            success: hex(0x34D399),
            warn: hex(0xFBBF24),
            danger: hex(0xF87171),
            info: hex(0x60A5FA),
        }
    }

    pub fn midnight_amber() -> Self {
        Self {
            is_light: false,
            bg_base: hex(0x10131A),
            bg_mid: hex(0x151924),
            bg_bottom: hex(0x1B1D26),
            aurora_primary: hex(0xF59E0B),
            aurora_secondary: hex(0x6366F1),
            rail_top: rgba(0x14, 0x17, 0x20, 0.94),
            rail_bot: rgba(0x10, 0x12, 0x1A, 0.96),
            sheet_top: rgba(0x18, 0x1C, 0x26, 0.88),
            sheet_mid: rgba(0x16, 0x19, 0x22, 0.92),
            sheet_bot: rgba(0x13, 0x16, 0x1E, 0.96),
            card_top: rgba(0x1E, 0x22, 0x2E, 0.92),
            card_mid: rgba(0x19, 0x1D, 0x28, 0.94),
            card_bot: rgba(0x16, 0x19, 0x22, 0.96),
            card_selected_top: rgba(0x33, 0x26, 0x1E, 0.92),
            card_selected_mid: rgba(0x28, 0x20, 0x24, 0.94),
            card_selected_bot: rgba(0x1E, 0x1B, 0x24, 0.96),
            input_bg: rgba(0x0D, 0x10, 0x17, 0.86),
            row_hover: rgba(0xFF, 0xFF, 0xFF, 0.045),
            hairline: rgba(0xFF, 0xFF, 0xFF, 0.065),
            accent_top: hex(0xFFB454),
            accent_mid: hex(0xF47C48),
            accent_bot: hex(0xE05646),
            accent_solid: hex(0xF59E0B),
            text_primary: hex(0xF2EFEA),
            text_secondary: hex(0xA6A0B0),
            text_dim: hex(0x6F6B7E),
            text_inverse: hex(0x140E08),
            border_subtle: rgba(0xB8, 0xA8, 0x96, 0.14),
            border_main: rgba(0xD8, 0xB8, 0x98, 0.24),
            bevel: rgba(0xFF, 0xE5, 0xC8, 0.16),
            success: hex(0x34D399),
            warn: hex(0xFBBF24),
            danger: hex(0xF87171),
            info: hex(0x60A5FA),
        }
    }

    pub fn evening() -> Self {
        Self {
            is_light: false,
            bg_base: hex(0x0F1124),
            bg_mid: hex(0x171A38),
            bg_bottom: hex(0x2A2346),
            aurora_primary: hex(0x7C5CFF),
            aurora_secondary: hex(0xF49A52),
            rail_top: rgba(0x14, 0x16, 0x30, 0.92),
            rail_bot: rgba(0x1B, 0x18, 0x38, 0.95),
            sheet_top: rgba(0x19, 0x1C, 0x3A, 0.84),
            sheet_mid: rgba(0x17, 0x19, 0x34, 0.90),
            sheet_bot: rgba(0x14, 0x15, 0x2C, 0.94),
            card_top: rgba(0x21, 0x25, 0x4C, 0.88),
            card_mid: rgba(0x1B, 0x1E, 0x3E, 0.92),
            card_bot: rgba(0x16, 0x18, 0x32, 0.95),
            card_selected_top: rgba(0x38, 0x2D, 0x62, 0.92),
            card_selected_mid: rgba(0x2B, 0x24, 0x52, 0.94),
            card_selected_bot: rgba(0x21, 0x1D, 0x42, 0.96),
            input_bg: rgba(0x0D, 0x0F, 0x22, 0.82),
            row_hover: rgba(0xFF, 0xFF, 0xFF, 0.055),
            hairline: rgba(0xC8, 0xBE, 0xFF, 0.09),
            accent_top: hex(0xF7B06B),
            accent_mid: hex(0xEE8455),
            accent_bot: hex(0x9E67E8),
            accent_solid: hex(0xF49A52),
            text_primary: hex(0xF2EFFB),
            text_secondary: hex(0xB3AED0),
            text_dim: hex(0x78739B),
            text_inverse: hex(0x120F20),
            border_subtle: rgba(0xA4, 0x9C, 0xE8, 0.16),
            border_main: rgba(0xC0, 0xB4, 0xF8, 0.28),
            bevel: rgba(0xE8, 0xDE, 0xFF, 0.18),
            success: hex(0x52D69A),
            warn: hex(0xF4A261),
            danger: hex(0xF06A78),
            info: hex(0x7CB8FA),
        }
    }

    pub fn nordic_frost() -> Self {
        Self {
            is_light: false,
            bg_base: hex(0x0D131F),
            bg_mid: hex(0x101929),
            bg_bottom: hex(0x131F32),
            aurora_primary: hex(0x38BDF8),
            aurora_secondary: hex(0x22D3EE),
            rail_top: rgba(0x0E, 0x15, 0x24, 0.92),
            rail_bot: rgba(0x0B, 0x11, 0x1D, 0.95),
            sheet_top: rgba(0x12, 0x1C, 0x2E, 0.84),
            sheet_mid: rgba(0x10, 0x18, 0x28, 0.90),
            sheet_bot: rgba(0x0D, 0x14, 0x22, 0.94),
            card_top: rgba(0x16, 0x22, 0x36, 0.88),
            card_mid: rgba(0x13, 0x1E, 0x30, 0.92),
            card_bot: rgba(0x10, 0x19, 0x28, 0.95),
            card_selected_top: rgba(0x19, 0x32, 0x4C, 0.92),
            card_selected_mid: rgba(0x16, 0x29, 0x40, 0.94),
            card_selected_bot: rgba(0x13, 0x22, 0x36, 0.96),
            input_bg: rgba(0x09, 0x0E, 0x18, 0.84),
            row_hover: rgba(0xE0, 0xF2, 0xFE, 0.055),
            hairline: rgba(0xBA, 0xE6, 0xFD, 0.08),
            accent_top: hex(0x67E8F9),
            accent_mid: hex(0x38BDF8),
            accent_bot: hex(0x3B82F6),
            accent_solid: hex(0x38BDF8),
            text_primary: hex(0xECF6FF),
            text_secondary: hex(0x9BB5D0),
            text_dim: hex(0x627D9A),
            text_inverse: hex(0x081320),
            border_subtle: rgba(0x7D, 0xD3, 0xFC, 0.14),
            border_main: rgba(0x7D, 0xD3, 0xFC, 0.28),
            bevel: rgba(0xE0, 0xF2, 0xFE, 0.16),
            success: hex(0x34D399),
            warn: hex(0xFBBF24),
            danger: hex(0xF87171),
            info: hex(0x38BDF8),
        }
    }

    pub fn emerald_deep() -> Self {
        Self {
            is_light: false,
            bg_base: hex(0x0C1311),
            bg_mid: hex(0x0F1916),
            bg_bottom: hex(0x12201B),
            aurora_primary: hex(0x10B981),
            aurora_secondary: hex(0x14B8A6),
            rail_top: rgba(0x0E, 0x17, 0x14, 0.92),
            rail_bot: rgba(0x0A, 0x12, 0x0F, 0.95),
            sheet_top: rgba(0x12, 0x1E, 0x1A, 0.84),
            sheet_mid: rgba(0x10, 0x1A, 0x16, 0.90),
            sheet_bot: rgba(0x0D, 0x15, 0x12, 0.94),
            card_top: rgba(0x16, 0x24, 0x1F, 0.88),
            card_mid: rgba(0x13, 0x20, 0x1B, 0.92),
            card_bot: rgba(0x10, 0x1B, 0x17, 0.95),
            card_selected_top: rgba(0x16, 0x35, 0x2B, 0.92),
            card_selected_mid: rgba(0x14, 0x2C, 0x24, 0.94),
            card_selected_bot: rgba(0x11, 0x24, 0x1D, 0.96),
            input_bg: rgba(0x09, 0x0F, 0x0D, 0.84),
            row_hover: rgba(0xD1, 0xFA, 0xE5, 0.05),
            hairline: rgba(0xA7, 0xF3, 0xD0, 0.08),
            accent_top: hex(0x34D399),
            accent_mid: hex(0x10B981),
            accent_bot: hex(0x0D9488),
            accent_solid: hex(0x10B981),
            text_primary: hex(0xECFDF5),
            text_secondary: hex(0x98B8AC),
            text_dim: hex(0x5E7E73),
            text_inverse: hex(0x051A13),
            border_subtle: rgba(0x6E, 0xE7, 0xB7, 0.14),
            border_main: rgba(0x6E, 0xE7, 0xB7, 0.28),
            bevel: rgba(0xD1, 0xFA, 0xE5, 0.16),
            success: hex(0x34D399),
            warn: hex(0xFBBF24),
            danger: hex(0xF87171),
            info: hex(0x38BDF8),
        }
    }

    pub fn sakura_dusk() -> Self {
        Self {
            is_light: false,
            bg_base: hex(0x15101A),
            bg_mid: hex(0x1B1422),
            bg_bottom: hex(0x22182B),
            aurora_primary: hex(0xF472B6),
            aurora_secondary: hex(0xA855F7),
            rail_top: rgba(0x17, 0x12, 0x1E, 0.92),
            rail_bot: rgba(0x12, 0x0E, 0x18, 0.95),
            sheet_top: rgba(0x1E, 0x16, 0x26, 0.84),
            sheet_mid: rgba(0x1A, 0x13, 0x21, 0.90),
            sheet_bot: rgba(0x15, 0x10, 0x1C, 0.94),
            card_top: rgba(0x25, 0x1B, 0x2F, 0.88),
            card_mid: rgba(0x20, 0x17, 0x29, 0.92),
            card_bot: rgba(0x1B, 0x13, 0x23, 0.95),
            card_selected_top: rgba(0x3B, 0x22, 0x3E, 0.92),
            card_selected_mid: rgba(0x31, 0x1D, 0x36, 0.94),
            card_selected_bot: rgba(0x27, 0x17, 0x2D, 0.96),
            input_bg: rgba(0x0F, 0x0B, 0x14, 0.84),
            row_hover: rgba(0xFC, 0xE7, 0xF3, 0.05),
            hairline: rgba(0xF9, 0xA8, 0xD4, 0.08),
            accent_top: hex(0xF9A8D4),
            accent_mid: hex(0xEC4899),
            accent_bot: hex(0xA855F7),
            accent_solid: hex(0xF472B6),
            text_primary: hex(0xFDF2F8),
            text_secondary: hex(0xC1A8BA),
            text_dim: hex(0x836B7E),
            text_inverse: hex(0x1D0B16),
            border_subtle: rgba(0xF4, 0x72, 0xB6, 0.16),
            border_main: rgba(0xF4, 0x72, 0xB6, 0.30),
            bevel: rgba(0xFC, 0xE7, 0xF3, 0.16),
            success: hex(0x34D399),
            warn: hex(0xFBBF24),
            danger: hex(0xFB7185),
            info: hex(0xC084FC),
        }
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
