//! Тема: **Nordic Frost** — Крижана печера · морозні бліки й поземка.

use std::sync::OnceLock;

use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::image;
use iced::Point;

use super::{ThemeLayout, ThemeMeta, hash01};
use crate::design::theme::{ThemePalette, hex, rgba, with_alpha};

pub const META: ThemeMeta = ThemeMeta {
    config_key: "nordic_frost",
    label: "Nordic Frost",
    subtitle: "Крижана печера · морозні бліки й поземка",
};

const ARTWORK: &[u8] = include_bytes!("../../../assets/backgrounds/nordic_frost.jpg");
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

pub fn greeting(_hour: u32, player: &str) -> String {
    format!("Кришталева тиша півночі, {player} — усе готово до старту.")
}

pub fn draw_backdrop_details(_frame: &mut canvas::Frame, _w: f32, _h: f32, _p: ThemePalette) {}

pub fn draw_live_scene(frame: &mut canvas::Frame, w: f32, h: f32, t: f32, p: ThemePalette) {
    // Фірмова анімація: кристалічні 6-променеві бліки (diamond dust) + горизонтальна поземка
    for i in 0..26u32 {
        let fi = i as f32;
        let x = hash01(i, 11) * w;
        let y = hash01(i, 12) * h;
        let glint = ((t * (1.1 + hash01(i, 13) * 1.4) + fi * 2.1).sin()).max(0.0);
        let intensity = glint * glint * glint;
        if intensity > 0.04 {
            let size = 3.5 + hash01(i, 14) * 5.0;
            let col = if i % 3 == 0 {
                p.aurora_primary
            } else {
                p.text_primary
            };
            let stroke = Stroke::default()
                .with_color(with_alpha(col, 0.55 * intensity))
                .with_width(1.0);
            // 3 перехресні осі (6-променева крижинка)
            for k in 0..3 {
                let ang = (k as f32) * std::f32::consts::FRAC_PI_3 + t * 0.2;
                let dx = ang.cos() * size;
                let dy = ang.sin() * size;
                frame.stroke(
                    &Path::line(Point::new(x - dx, y - dy), Point::new(x + dx, y + dy)),
                    stroke,
                );
            }
            frame.fill(
                &Path::circle(Point::new(x, y), 1.4),
                with_alpha(p.text_primary, 0.8 * intensity),
            );
        }
    }
    // Горизонтальні стрічки полярної поземки
    for s in 0..7u32 {
        let sf = s as f32;
        let speed = 0.08 + hash01(s, 17) * 0.07;
        let prog = (hash01(s, 18) + t * speed) % 1.0;
        let x0 = prog * (w + 260.0) - 260.0;
        let base_y = h * (0.18 + hash01(s, 19) * 0.68);
        let len = 140.0 + hash01(s, 20) * 140.0;
        let fade = (prog * 3.5).min(1.0) * ((1.0 - prog) * 3.5).min(1.0);
        let wisp = Path::new(|b| {
            b.move_to(Point::new(x0, base_y));
            for k in 1..=8 {
                let u = k as f32 / 8.0;
                let wy = base_y + (u * 3.6 + t * 1.4 + sf).sin() * 9.0;
                b.line_to(Point::new(x0 + u * len, wy));
            }
        });
        frame.stroke(
            &wisp,
            Stroke::default()
                .with_color(with_alpha(p.aurora_secondary, 0.14 * fade))
                .with_width(1.8),
        );
    }
}
