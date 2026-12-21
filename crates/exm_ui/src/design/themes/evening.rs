//! Тема: **Вечір (Evening)** — Зоряна долина · сузір'я та метеори.

use std::sync::OnceLock;

use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::image;
use iced::Point;

use super::{ThemeLayout, ThemeMeta, draw_twinkling_stars};
use crate::design::theme::{ThemePalette, hex, rgba, with_alpha};

pub const META: ThemeMeta = ThemeMeta {
    config_key: "evening",
    label: "Вечір",
    subtitle: "Зоряна долина · сузір'я та метеори",
};

const ARTWORK: &[u8] = include_bytes!("../../../assets/backgrounds/evening.jpg");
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

pub fn greeting(_hour: u32, player: &str) -> String {
    format!("Сузір'я над горизонтом зійшли, {player} — обирай напрямок.")
}

pub fn draw_backdrop_details(_frame: &mut canvas::Frame, _w: f32, _h: f32, _p: ThemePalette) {}

pub fn draw_live_scene(frame: &mut canvas::Frame, w: f32, h: f32, t: f32, p: ThemePalette) {
    // Фірмова анімація: сузір'я, що плавно проявляються на небі + подвійні метеори
    draw_twinkling_stars(frame, w, h * 0.56, t, 44, p.text_primary, p.accent_top);
    // Тонкі лінії сузір'їв у верхній половині неба
    const CONSTELLATIONS: &[&[(f32, f32)]] = &[
        &[(0.12, 0.14), (0.18, 0.10), (0.25, 0.13), (0.29, 0.21), (0.21, 0.24)],
        &[(0.64, 0.11), (0.71, 0.16), (0.79, 0.12), (0.85, 0.19)],
        &[(0.40, 0.09), (0.46, 0.16), (0.53, 0.14)],
    ];
    for (ci, chain) in CONSTELLATIONS.iter().enumerate() {
        let phase = 0.5 + 0.5 * (t * 0.35 + ci as f32 * 2.1).sin();
        let line_alpha = 0.05 + 0.14 * phase;
        for pair in chain.windows(2) {
            let a = Point::new(pair[0].0 * w, pair[0].1 * h);
            let b = Point::new(pair[1].0 * w, pair[1].1 * h);
            frame.stroke(
                &Path::line(a, b),
                Stroke::default()
                    .with_color(with_alpha(p.aurora_primary, line_alpha))
                    .with_width(0.9),
            );
        }
        for &(sx, sy) in *chain {
            let pt = Point::new(sx * w, sy * h);
            frame.fill(
                &Path::circle(pt, 2.0),
                with_alpha(p.accent_top, 0.25 + 0.45 * phase),
            );
        }
    }
    // Два розсинхронізованих метеори з яскравою головою та хвостом
    for m in 0..2u32 {
        let period = if m == 0 { 7.5 } else { 11.3 };
        let offset = if m == 0 { 0.0 } else { 4.2 };
        let cycle = (t + offset) % period;
        if cycle < 1.15 {
            let u = cycle / 1.15;
            let start_x = if m == 0 { 0.82 } else { 0.38 };
            let start_y = if m == 0 { 0.06 } else { 0.09 };
            let dx = if m == 0 { -0.34 } else { 0.28 };
            let dy = if m == 0 { 0.22 } else { 0.19 };
            let hx = w * (start_x + dx * u);
            let hy = h * (start_y + dy * u);
            let tx = hx - dx * w * 0.14;
            let ty = hy - dy * h * 0.14;
            let env = (1.0 - (u - 0.5).abs() * 2.0).clamp(0.0, 1.0);
            frame.stroke(
                &Path::line(Point::new(hx, hy), Point::new(tx, ty)),
                Stroke::default()
                    .with_color(with_alpha(p.accent_top, 0.72 * env))
                    .with_width(1.8),
            );
            frame.fill(
                &Path::circle(Point::new(hx, hy), 2.8),
                with_alpha(p.text_primary, 0.85 * env),
            );
        }
    }
}
