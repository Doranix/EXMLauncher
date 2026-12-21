//! Точка входу графічної оболонки EXMLauncher (`exmlauncher`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod design;
mod i18n;
mod state;
mod views;

use iced::{Size, window};

use crate::app::App;
use crate::design::fonts;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/exmlauncher.png");

fn load_window_icon() -> Option<window::Icon> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    window::icon::from_rgba(img.into_raw(), w, h).ok()
}

/// Записує непередбачені паніки у `<data_dir>/logs/launcher-crash.log` (критично на Windows без консолі, #19).
fn install_crash_log_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(paths) = exm_core::paths::AppPaths::discover() {
            let log_dir = paths.data_dir.join("logs");
            let _ = std::fs::create_dir_all(&log_dir);
            let log_path = log_dir.join("launcher-crash.log");
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_path)
            {
                use std::io::Write;
                let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
                let _ = writeln!(f, "[{ts}] PANIC: {info}");
            }
        }
        prev(info);
    }));
}

fn main() -> iced::Result {
    install_crash_log_hook();

    iced::application(App::boot, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .default_font(fonts::UI_REGULAR)
        .font(fonts::MANROPE_REGULAR_BYTES)
        .font(fonts::MANROPE_SEMIBOLD_BYTES)
        .font(fonts::FIRA_CODE_REGULAR_BYTES)
        .window(window::Settings {
            size: Size::new(1240.0, 790.0),
            min_size: Some(Size::new(920.0, 620.0)),
            decorations: false,
            resizable: true,
            icon: load_window_icon(),
            ..window::Settings::default()
        })
        .run()
}
