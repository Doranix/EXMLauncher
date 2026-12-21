//! Тема: **Graphite Aurora** — Полярні гори · живі хвилі аврори.

use std::sync::OnceLock;

use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::image;
use iced::Point;

use super::{ThemeLayout, ThemeMeta, draw_twinkling_stars, hash01};
use crate::design::theme::{ThemePalette, hex, rgba, with_alpha};

pub const META: ThemeMeta = ThemeMeta {
    config_key: "graphite_aurora",
    label: "Graphite Aurora",
    subtitle: "Полярні гори · живі хвилі аврори",
};

const ARTWORK: &[u8] = include_bytes!("../../../assets/backgrounds/graphite_aurora.jpg");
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

pub fn greeting(hour: u32, player: &str) -> String {
    match hour {
        0..=4 | 21..=23 => format!("Північне сяйво осяює шлях, {player} — портал відкрито."),
        _ => format!("Чистий горизонт аврори, {player} — час у новий світ."),
    }
}

pub fn draw_backdrop_details(frame: &mut canvas::Frame, w: f32, h: f32, p: ThemePalette) {
    // Сюжетні силуети далеких гір для Graphite Aurora (м'яка глибина без ліній).
    let far_peaks = Path::new(|b| {
        b.move_to(Point::new(0.0, h));
        b.line_to(Point::new(0.0, h * 0.78));
        b.line_to(Point::new(w * 0.14, h * 0.66));
        b.line_to(Point::new(w * 0.28, h * 0.74));
        b.line_to(Point::new(w * 0.48, h * 0.58));
        b.line_to(Point::new(w * 0.67, h * 0.71));
        b.line_to(Point::new(w * 0.84, h * 0.61));
        b.line_to(Point::new(w, h * 0.72));
        b.line_to(Point::new(w, h));
        b.close();
    });
    frame.fill(&far_peaks, with_alpha(p.bg_base, 0.36));

    let near_peaks = Path::new(|b| {
        b.move_to(Point::new(0.0, h));
        b.line_to(Point::new(0.0, h * 0.86));
        b.line_to(Point::new(w * 0.20, h * 0.77));
        b.line_to(Point::new(w * 0.42, h * 0.84));
        b.line_to(Point::new(w * 0.65, h * 0.74));
        b.line_to(Point::new(w * 0.88, h * 0.82));
        b.line_to(Point::new(w, h * 0.79));
        b.line_to(Point::new(w, h));
        b.close();
    });
    frame.fill(&near_peaks, with_alpha(p.bg_base, 0.55));
}

pub fn draw_live_scene(frame: &mut canvas::Frame, w: f32, h: f32, t: f32, p: ThemePalette) {
    // Фірмова анімація: живі багатошарові стрічки північного сяйва + вертикальні штори світла
    for ribbon in 0..3 {
        let rf = ribbon as f32;
        let breath = 0.65 + 0.35 * (t * (0.35 + rf * 0.11) + rf * 1.9).sin();
        let path = Path::new(|b| {
            let base_y = h * (0.12 + rf * 0.075);
            b.move_to(Point::new(0.0, base_y));
            let steps = 20;
            for s in 1..=steps {
                let u = s as f32 / steps as f32;
                let wave = (u * 5.2 + t * (0.32 + rf * 0.08) + rf * 1.7).sin() * 26.0
                    + (u * 2.4 - t * 0.21 + rf).cos() * 14.0;
                b.line_to(Point::new(u * w, base_y + wave));
            }
        });
        let col = if ribbon % 2 == 0 {
            p.aurora_primary
        } else {
            p.aurora_secondary
        };
        // Широкий м'який ореол + чіткіше ядро стрічки
        frame.stroke(
            &path,
            Stroke::default()
                .with_color(with_alpha(col, 0.045 * breath))
                .with_width(48.0 + rf * 14.0),
        );
        frame.stroke(
            &path,
            Stroke::default()
                .with_color(with_alpha(col, 0.095 * breath))
                .with_width(14.0 + rf * 4.0),
        );
    }
    // Вертикальні переливи аврори
    for i in 0..14u32 {
        let fi = i as f32;
        let x = ((hash01(i, 71) + (t * 0.012 + fi * 0.3).sin() * 0.04).rem_euclid(1.0)) * w;
        let top_y = h * (0.04 + hash01(i, 72) * 0.10);
        let len = h * (0.14 + hash01(i, 73) * 0.14);
        let shimmer = (t * (0.6 + hash01(i, 74)) + fi * 1.4).sin().max(0.0);
        let col = if i % 2 == 0 {
            p.aurora_primary
        } else {
            p.aurora_secondary
        };
        frame.stroke(
            &Path::line(Point::new(x, top_y), Point::new(x, top_y + len)),
            Stroke::default()
                .with_color(with_alpha(col, 0.055 * shimmer))
                .with_width(18.0),
        );
    }
    draw_twinkling_stars(frame, w, h * 0.44, t, 24, p.text_primary, p.aurora_primary);
}
