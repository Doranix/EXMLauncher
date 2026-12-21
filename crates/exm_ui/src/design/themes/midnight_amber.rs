//! Тема: **Midnight Amber** — Нічна кузня · дихання вогнища й іскри.

use std::sync::OnceLock;

use iced::widget::canvas::{self, Path};
use iced::widget::image;
use iced::{Color, Point, Size};

use super::{ThemeLayout, ThemeMeta, hash01};
use crate::design::theme::{ThemePalette, hex, rgba, with_alpha};

pub const META: ThemeMeta = ThemeMeta {
    config_key: "midnight_amber",
    label: "Midnight Amber",
    subtitle: "Нічна кузня · дихання вогнища й іскри",
};

const ARTWORK: &[u8] = include_bytes!("../../../assets/backgrounds/midnight_amber.jpg");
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

pub fn greeting(hour: u32, player: &str) -> String {
    match hour {
        18..=23 | 0..=4 => format!("Іскри кузні вже палають, {player} — збірка готова до пригод."),
        _ => format!("Тепле світло бурштину, {player} — твої світи чекають."),
    }
}

pub fn draw_backdrop_details(_frame: &mut canvas::Frame, _w: f32, _h: f32, _p: ThemePalette) {}

pub fn draw_live_scene(frame: &mut canvas::Frame, w: f32, h: f32, t: f32, p: ThemePalette) {
    // Фірмова анімація: тепле «дихання» кузні/багаття знизу + спіральні жаринки вгору
    let hearth_pulse = 0.55 + 0.25 * (t * 1.45).sin() + 0.20 * (t * 2.7 + 0.9).sin();
    let glow_grad = canvas::gradient::Linear::new(
        Point::new(w * 0.5, h),
        Point::new(w * 0.5, h * 0.48),
    )
    .add_stop(0.0, with_alpha(p.accent_mid, 0.18 * hearth_pulse))
    .add_stop(0.45, with_alpha(p.accent_top, 0.06 * hearth_pulse))
    .add_stop(1.0, Color::TRANSPARENT);
    frame.fill_rectangle(Point::ORIGIN, Size::new(w, h), glow_grad);

    for i in 0..32u32 {
        let fi = i as f32;
        let speed = 0.032 + hash01(i, 1) * 0.042;
        let prog = (hash01(i, 2) + t * speed) % 1.0;
        // Прискорення підйому теплого повітря
        let y = h * (1.0 - prog.powf(0.88));
        let spiral =
            (t * (1.2 + hash01(i, 3) * 1.1) + fi * 1.7).sin() * (18.0 + prog * 28.0);
        let x = (hash01(i, 4) * w + spiral).rem_euclid(w);
        let flicker = 0.65 + 0.35 * (t * 6.0 + fi * 2.3).sin().abs();
        let fade = (prog * 5.0).min(1.0) * ((1.0 - prog) * 1.7).min(1.0);
        let r = (1.1 + hash01(i, 5) * 1.9) * (1.0 - prog * 0.35);
        let col = if i % 3 == 0 {
            p.accent_top
        } else {
            p.accent_mid
        };
        frame.fill(
            &Path::circle(Point::new(x, y), r * 3.0),
            with_alpha(col, 0.10 * fade * flicker),
        );
        frame.fill(
            &Path::circle(Point::new(x, y), r),
            with_alpha(col, 0.68 * fade * flicker),
        );
    }
}
