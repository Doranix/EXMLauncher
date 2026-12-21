//! Вбудовані шрифти UI (`Manrope`) та консолі (`Fira Code`).

use iced::font::{Family, Weight};
use iced::Font;

pub const MANROPE_REGULAR_BYTES: &[u8] =
    include_bytes!("../../assets/fonts/Manrope-Regular.ttf");
pub const MANROPE_SEMIBOLD_BYTES: &[u8] =
    include_bytes!("../../assets/fonts/Manrope-SemiBold.ttf");
pub const FIRA_CODE_REGULAR_BYTES: &[u8] =
    include_bytes!("../../assets/fonts/FiraCode-Regular.ttf");

pub const UI_REGULAR: Font = Font::with_name("Manrope");

pub const UI_SEMIBOLD: Font = Font {
    family: Family::Name("Manrope"),
    weight: Weight::Semibold,
    ..Font::DEFAULT
};

pub const MONO: Font = Font::with_name("Fira Code");
