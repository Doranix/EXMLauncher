pub mod accounts;
pub mod catalog;
pub mod home;
pub mod modals;
pub mod servers;
pub mod settings;
pub mod social;

use iced::widget::{container, text};
use iced::{Color, Element};

use launcher_core::model::LoaderKind;

use crate::design::fonts;
use crate::design::theme::{self, ThemePalette, hex};
use crate::state::Message;

pub fn badge<'a>(label: impl Into<String>, color: Color, mono: bool) -> Element<'a, Message> {
    container(
        text(label.into())
            .font(if mono { fonts::MONO } else { fonts::UI_REGULAR })
            .size(11)
            .color(color),
    )
    .padding([3, 9])
    .style(theme::pill_badge_style(color))
    .into()
}

/// Унікальна пара кольорів градієнта емблеми інстансу залежно від лоадера.
pub fn loader_emblem_colors(loader: Option<LoaderKind>, p: ThemePalette) -> (Color, Color) {
    match loader {
        Some(LoaderKind::Fabric) => (p.accent_top, p.accent_mid),
        Some(LoaderKind::NeoForge) => (hex(0xF0874B), hex(0xB83E58)),
        Some(LoaderKind::Forge) => (hex(0x5288D4), hex(0x36468C)),
        Some(LoaderKind::Quilt) => (hex(0xB26AF0), hex(0x5B41B8)),
        _ => (p.accent_mid, p.accent_bot),
    }
}

pub fn instance_monogram(name: &str) -> String {
    let chars: Vec<char> = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect();
    if chars.len() >= 2 {
        chars.into_iter().collect::<String>().to_uppercase()
    } else {
        name.chars().take(2).collect::<String>().to_uppercase()
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} МБ", b / MB)
    } else if b >= KB {
        format!("{:.0} КБ", b / KB)
    } else {
        format!("{bytes} Б")
    }
}

pub fn format_playtime(secs: u64) -> String {
    if secs < 60 {
        return "щойно створено".to_owned();
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if hours > 0 {
        format!("{hours} год {mins} хв")
    } else {
        format!("{mins} хв")
    }
}

pub fn format_downloads(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}
