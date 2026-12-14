//! Точка входу графічної оболонки EXMLauncher (`exmlauncher`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod design;
mod state;
mod views;

use iced::{Size, window};

use crate::app::App;
use crate::design::fonts;

fn main() -> iced::Result {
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
            ..window::Settings::default()
        })
        .run()
}
