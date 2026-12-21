//! Тема: **Emerald Deep** — Підземні руїни · сонар-хвилі й світлячки.

use std::sync::OnceLock;

use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::image;
use iced::Point;

use super::{ThemeLayout, ThemeMeta, hash01};
use crate::design::theme::{ThemePalette, hex, rgba, with_alpha};

pub const META: ThemeMeta = ThemeMeta {
    config_key: "emerald_deep",
    label: "Emerald Deep",
    subtitle: "Підземні руїни · сонар-хвилі й світлячки",
};

const ARTWORK: &[u8] = include_bytes!("../../../assets/backgrounds/emerald_deep.jpg");
static ARTWORK_HANDLE: OnceLock<image::Handle> = OnceLock::new();

pub fn artwork_handle() -> image::Handle {
    ARTWORK_HANDLE
        .get_or_init(|| image::Handle::from_bytes(ARTWORK))
        .clone()
}

#[allow(dead_code)]
pub fn layout() -> ThemeLayout {
    ThemeLayout::default()
}

pub fn palette() -> ThemePalette {
    ThemePalette {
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

pub fn greeting(_hour: u32, player: &str) -> String {
    format!("Вогники глибинного лісу кличуть, {player} — уперед до відкриттів.")
}

pub fn draw_backdrop_details(_frame: &mut canvas::Frame, _w: f32, _h: f32, _p: ThemePalette) {}

pub fn draw_live_scene(frame: &mut canvas::Frame, w: f32, h: f32, t: f32, p: ThemePalette) {
    // Фірмова анімація: повільні біолюмінесцентні сонар-кільця + світлячки по вісімках Ліссажу
    const ORIGINS: &[(f32, f32, f32)] = &[
        (0.24, 0.68, 0.0),
        (0.76, 0.62, 2.4),
        (0.50, 0.78, 4.8),
    ];
    for &(ox, oy, offset) in ORIGINS {
        let cycle = ((t + offset) * 0.16) % 1.0;
        let radius = 14.0 + cycle * 190.0;
        let alpha = (1.0 - cycle).powf(1.6) * 0.24;
        frame.stroke(
            &Path::circle(Point::new(ox * w, oy * h), radius),
            Stroke::default()
                .with_color(with_alpha(p.aurora_primary, alpha))
                .with_width(1.6),
        );
    }
    // Світлячки з плавними траєкторіями-вісімками
    for i in 0..24u32 {
        let fi = i as f32;
        let cx = hash01(i, 21) * w;
        let cy = hash01(i, 22) * h;
        let rx = 26.0 + hash01(i, 23) * 34.0;
        let ry = 18.0 + hash01(i, 24) * 24.0;
        let w1 = 0.42 + hash01(i, 25) * 0.35;
        let x = (cx + (t * w1 + fi).sin() * rx).rem_euclid(w);
        let y = (cy + (t * w1 * 2.0 + fi * 1.3).sin() * ry).rem_euclid(h);
        let pulse = 0.35 + 0.65 * (t * (1.2 + hash01(i, 26)) + fi).sin().abs();
        let r = 1.4 + hash01(i, 27) * 1.8;
        frame.fill(
            &Path::circle(Point::new(x, y), r * 3.4),
            with_alpha(p.aurora_primary, 0.11 * pulse),
        );
        frame.fill(
            &Path::circle(Point::new(x, y), r),
            with_alpha(p.accent_top, 0.72 * pulse),
        );
    }
}
