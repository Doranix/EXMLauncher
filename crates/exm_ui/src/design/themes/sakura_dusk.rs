//! Тема: **Sakura Dusk** — Храм сакури · ліхтарики й пелюстки.

use std::sync::OnceLock;

use iced::widget::canvas::{self, Path};
use iced::widget::image;
use iced::{Color, Point, Size};

use super::{ThemeLayout, ThemeMeta, hash01};
use crate::design::theme::{ThemePalette, hex, rgba, with_alpha};

pub const META: ThemeMeta = ThemeMeta {
    config_key: "sakura_dusk",
    label: "Sakura Dusk",
    subtitle: "Храм сакури · ліхтарики й пелюстки",
};

const ARTWORK: &[u8] = include_bytes!("../../../assets/backgrounds/sakura_dusk.jpg");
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

pub fn greeting(_hour: u32, player: &str) -> String {
    format!("Вітер кружляє пелюстки сакури, {player} — спокійного занурення.")
}

pub fn draw_backdrop_details(_frame: &mut canvas::Frame, _w: f32, _h: f32, _p: ThemePalette) {}

pub fn draw_live_scene(frame: &mut canvas::Frame, w: f32, h: f32, t: f32, p: ThemePalette) {
    // Фірмова анімація: далекі теплі небесні ліхтарики вгору + поворотні пелюстки сакури
    for l in 0..9u32 {
        let lf = l as f32;
        let speed = 0.011 + hash01(l, 41) * 0.010;
        let prog = (hash01(l, 42) + t * speed) % 1.0;
        let y = h * (0.95 - prog * 0.85);
        let sway = (t * 0.45 + lf * 1.9).sin() * 18.0;
        let x = (hash01(l, 43) * w + sway).rem_euclid(w);
        let fade = (prog * 4.0).min(1.0) * ((1.0 - prog) * 2.5).min(1.0);
        let glow = 0.8 + 0.2 * (t * 2.1 + lf).sin();
        let lw = 5.0 + hash01(l, 44) * 3.5;
        let lh = lw * 1.35;
        let lantern_col = Color::from_rgb(1.0, 0.78, 0.46);
        frame.fill(
            &Path::circle(Point::new(x, y), lh * 2.1),
            with_alpha(lantern_col, 0.11 * fade * glow),
        );
        frame.fill_rectangle(
            Point::new(x - lw * 0.5, y - lh * 0.5),
            Size::new(lw, lh),
            with_alpha(lantern_col, 0.62 * fade * glow),
        );
    }
    // Обертові видовжені пелюстки сакури (справжня форма пелюстки, не кружечки)
    for i in 0..24u32 {
        let fi = i as f32;
        let speed = 0.022 + hash01(i, 31) * 0.022;
        let prog = (hash01(i, 32) + t * speed) % 1.0;
        let y = prog * h;
        let x =
            (hash01(i, 33) * w + t * 24.0 + (t * 1.2 + fi).sin() * 28.0).rem_euclid(w);
        let angle = t * (1.1 + hash01(i, 34) * 1.3) + fi * 1.7;
        let len = 4.2 + hash01(i, 35) * 3.4;
        let wid = len * (0.42 + 0.22 * (t * 2.0 + fi).sin().abs());
        let ca = angle.cos();
        let sa = angle.sin();
        let tip_x = ca * len;
        let tip_y = sa * len;
        let side_x = -sa * wid;
        let side_y = ca * wid;
        let petal = Path::new(|b| {
            b.move_to(Point::new(x + tip_x, y + tip_y));
            b.line_to(Point::new(x + side_x, y + side_y));
            b.line_to(Point::new(x - tip_x, y - tip_y));
            b.line_to(Point::new(x - side_x, y - side_y));
            b.close();
        });
        let col = if i % 2 == 0 {
            p.accent_top
        } else {
            p.aurora_primary
        };
        frame.fill(&petal, with_alpha(col, 0.46));
    }
}
