//! Ізольовані простори 6 сюжетних тем EXMLauncher.
//!
//! Кожна тема живе у власному модулі (`graphite_aurora.rs`, `midnight_amber.rs`, …)
//! і сама визначає:
//! - метадані (`ThemeMeta`: ключ, назва, підпис);
//! - палітру (`ThemePalette`);
//! - компоновку (`ThemeLayout`: позиція рейки, радіуси, розміри, варіант головного екрану);
//! - вбудований арт-фон (`artwork_handle`);
//! - сюжетне привітання (`greeting`);
//! - статичні деталі Canvas-фону (`draw_backdrop_details`) та живу анімацію (`draw_live_scene`).

use iced::widget::canvas::{self, Path};
use iced::widget::image;
use iced::{Color, Point};

use crate::design::theme::{
    RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL, RADIUS_SHEET, RAIL_WIDTH, TITLEBAR_HEIGHT,
    ThemePalette, with_alpha,
};

pub mod emerald_deep;
pub mod evening;
pub mod graphite_aurora;
pub mod midnight_amber;
pub mod nordic_frost;
pub mod sakura_dusk;

/// Розташування головної навігаційної рейки в компоновці теми.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RailPosition {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

/// Варіант компоновки головного екрану (`views/home.rs`).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeLayoutVariant {
    #[default]
    Classic,
}

/// Декларативні параметри геометрії та компоновки конкретної теми.
///
/// За замовчуванням збігаються з поточними глобальними константами,
/// тож рознесення тем не змінює вигляд — але дозволяє кожній темі
/// вільно перевизначити будь-який параметр у своєму модулі.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeLayout {
    pub rail_position: RailPosition,
    pub rail_width: f32,
    pub rail_pinned_width: f32,
    pub titlebar_height: f32,
    pub radius_sheet: f32,
    pub radius_card: f32,
    pub radius_control: f32,
    pub radius_pill: f32,
    pub home_variant: HomeLayoutVariant,
}

impl Default for ThemeLayout {
    fn default() -> Self {
        Self {
            rail_position: RailPosition::Left,
            rail_width: RAIL_WIDTH,
            rail_pinned_width: 216.0,
            titlebar_height: TITLEBAR_HEIGHT,
            radius_sheet: RADIUS_SHEET,
            radius_card: RADIUS_CARD,
            radius_control: RADIUS_CONTROL,
            radius_pill: RADIUS_PILL,
            home_variant: HomeLayoutVariant::Classic,
        }
    }
}

/// Текстові метадані сюжетної теми.
#[derive(Debug, Clone, Copy)]
pub struct ThemeMeta {
    pub config_key: &'static str,
    pub label: &'static str,
    pub subtitle: &'static str,
}

/// Живий контекст сцени для реактивної поведінки фону в усіх 6 темах (#12).
#[derive(Debug, Clone, Copy, Default)]
pub struct SceneMood {
    /// Пізня ніч (00:00–05:00): м'якший, спокійніший контраст фону.
    pub late_night: bool,
    /// Активний P2P-тунель для спільної гри з друзями.
    pub p2p_active: bool,
    /// Триває або підготовлено синхронізацію модів (`Mod Sync`).
    pub syncing_mods: bool,
}

/// Спільний реактивний шар поверх сюжетної анімації кожної теми (#12).
pub fn draw_scene_mood_overlay(
    frame: &mut canvas::Frame,
    w: f32,
    h: f32,
    t: f32,
    p: ThemePalette,
    mood: SceneMood,
) {
    if mood.late_night {
        frame.fill_rectangle(
            Point::ORIGIN,
            iced::Size::new(w, h),
            with_alpha(p.bg_base, 0.22),
        );
    }

    if mood.p2p_active {
        let cx = w * 0.88;
        let cy = h * 0.16;
        for ring in 0..2u32 {
            let phase = (t * 0.32 + ring as f32 * 0.5) % 1.0;
            let radius = 16.0 + phase * 110.0;
            let alpha = (1.0 - phase).powf(1.5) * 0.16;
            frame.stroke(
                &Path::circle(Point::new(cx, cy), radius),
                canvas::Stroke::default()
                    .with_color(with_alpha(p.aurora_secondary, alpha))
                    .with_width(1.4),
            );
        }
    }

    if mood.syncing_mods {
        let pulse = 0.5 + 0.5 * (t * 2.2).sin();
        let sweep = ((t * 0.28) % 1.0) * (w + 220.0) - 220.0;
        let grad = canvas::gradient::Linear::new(
            Point::new(sweep, h - 3.0),
            Point::new(sweep + 220.0, h - 3.0),
        )
        .add_stop(0.0, Color::TRANSPARENT)
        .add_stop(0.5, with_alpha(p.accent_top, 0.28 + 0.22 * pulse))
        .add_stop(1.0, Color::TRANSPARENT);
        frame.fill_rectangle(Point::new(sweep, h - 3.0), iced::Size::new(220.0, 3.0), grad);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeKind {
    /// Основна флагманська тема: глибокий нейтральний графіт + бірюзово-сапфірова аврора.
    #[default]
    GraphiteAurora,
    /// Темний сланець + теплий бурштиново-кораловий градієнт.
    MidnightAmber,
    /// Класичний «Вечір» — сутінкове індиго + західний бурштин.
    Evening,
    /// Північний лід — глибокий темно-синій + крижаний ціан.
    NordicFrost,
    /// Смарагдова глибина — темно-хвойний обсидіан + біолюмінесцентний смарагд.
    EmeraldDeep,
    /// Сутінкова сакура — темно-сливовий графіт + м'який трояндово-лавандовий.
    SakuraDusk,
}

impl ThemeKind {
    pub const ALL: [Self; 6] = [
        Self::GraphiteAurora,
        Self::MidnightAmber,
        Self::Evening,
        Self::NordicFrost,
        Self::EmeraldDeep,
        Self::SakuraDusk,
    ];

    pub fn meta(self) -> ThemeMeta {
        match self {
            Self::GraphiteAurora => graphite_aurora::META,
            Self::MidnightAmber => midnight_amber::META,
            Self::Evening => evening::META,
            Self::NordicFrost => nordic_frost::META,
            Self::EmeraldDeep => emerald_deep::META,
            Self::SakuraDusk => sakura_dusk::META,
        }
    }

    pub fn config_key(self) -> &'static str {
        self.meta().config_key
    }

    pub fn from_config_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "midnight_amber" | "codex" => Self::MidnightAmber,
            "evening" => Self::Evening,
            "nordic_frost" | "night" => Self::NordicFrost,
            "emerald_deep" => Self::EmeraldDeep,
            "sakura_dusk" => Self::SakuraDusk,
            _ => Self::GraphiteAurora,
        }
    }

    pub fn label(self) -> &'static str {
        self.meta().label
    }

    pub fn subtitle(self) -> &'static str {
        self.meta().subtitle
    }

    pub fn next(self) -> Self {
        match self {
            Self::GraphiteAurora => Self::MidnightAmber,
            Self::MidnightAmber => Self::Evening,
            Self::Evening => Self::NordicFrost,
            Self::NordicFrost => Self::EmeraldDeep,
            Self::EmeraldDeep => Self::SakuraDusk,
            Self::SakuraDusk => Self::GraphiteAurora,
        }
    }

    pub fn palette(self) -> ThemePalette {
        match self {
            Self::GraphiteAurora => graphite_aurora::palette(),
            Self::MidnightAmber => midnight_amber::palette(),
            Self::Evening => evening::palette(),
            Self::NordicFrost => nordic_frost::palette(),
            Self::EmeraldDeep => emerald_deep::palette(),
            Self::SakuraDusk => sakura_dusk::palette(),
        }
    }

    #[allow(dead_code)]
    pub fn layout(self) -> ThemeLayout {
        match self {
            Self::GraphiteAurora => graphite_aurora::layout(),
            Self::MidnightAmber => midnight_amber::layout(),
            Self::Evening => evening::layout(),
            Self::NordicFrost => nordic_frost::layout(),
            Self::EmeraldDeep => emerald_deep::layout(),
            Self::SakuraDusk => sakura_dusk::layout(),
        }
    }

    /// Повертає закешований `image::Handle` (стабільний ID на весь час роботи — 0 блимання GPU!).
    pub fn artwork_handle(self) -> image::Handle {
        match self {
            Self::GraphiteAurora => graphite_aurora::artwork_handle(),
            Self::MidnightAmber => midnight_amber::artwork_handle(),
            Self::Evening => evening::artwork_handle(),
            Self::NordicFrost => nordic_frost::artwork_handle(),
            Self::EmeraldDeep => emerald_deep::artwork_handle(),
            Self::SakuraDusk => sakura_dusk::artwork_handle(),
        }
    }

    pub fn greeting(self, hour: u32, player: &str) -> String {
        match self {
            Self::GraphiteAurora => graphite_aurora::greeting(hour, player),
            Self::MidnightAmber => midnight_amber::greeting(hour, player),
            Self::Evening => evening::greeting(hour, player),
            Self::NordicFrost => nordic_frost::greeting(hour, player),
            Self::EmeraldDeep => emerald_deep::greeting(hour, player),
            Self::SakuraDusk => sakura_dusk::greeting(hour, player),
        }
    }

    pub fn draw_backdrop_details(
        self,
        frame: &mut canvas::Frame,
        w: f32,
        h: f32,
        p: ThemePalette,
    ) {
        match self {
            Self::GraphiteAurora => graphite_aurora::draw_backdrop_details(frame, w, h, p),
            Self::MidnightAmber => midnight_amber::draw_backdrop_details(frame, w, h, p),
            Self::Evening => evening::draw_backdrop_details(frame, w, h, p),
            Self::NordicFrost => nordic_frost::draw_backdrop_details(frame, w, h, p),
            Self::EmeraldDeep => emerald_deep::draw_backdrop_details(frame, w, h, p),
            Self::SakuraDusk => sakura_dusk::draw_backdrop_details(frame, w, h, p),
        }
    }

    pub fn draw_live_scene(
        self,
        frame: &mut canvas::Frame,
        w: f32,
        h: f32,
        t: f32,
        p: ThemePalette,
    ) {
        match self {
            Self::GraphiteAurora => graphite_aurora::draw_live_scene(frame, w, h, t, p),
            Self::MidnightAmber => midnight_amber::draw_live_scene(frame, w, h, t, p),
            Self::Evening => evening::draw_live_scene(frame, w, h, t, p),
            Self::NordicFrost => nordic_frost::draw_live_scene(frame, w, h, t, p),
            Self::EmeraldDeep => emerald_deep::draw_live_scene(frame, w, h, t, p),
            Self::SakuraDusk => sakura_dusk::draw_live_scene(frame, w, h, t, p),
        }
    }
}

pub(super) fn hash01(idx: u32, salt: u32) -> f32 {
    let mut x = idx
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(salt.wrapping_mul(0x85EB_CA6B));
    x ^= x >> 13;
    x = x.wrapping_mul(0xC2B2_AE35);
    x ^= x >> 16;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
}

pub(super) fn draw_twinkling_stars(
    frame: &mut canvas::Frame,
    w: f32,
    max_y: f32,
    t: f32,
    count: u32,
    base_col: Color,
    accent_col: Color,
) {
    for i in 0..count {
        let x = hash01(i, 101) * w;
        let ry = hash01(i, 102);
        let y = (ry * ry) * max_y;
        let twinkle = 0.45 + 0.55 * (t * (0.8 + hash01(i, 103) * 1.4) + i as f32).sin().abs();
        let fade = (1.0 - y / (max_y + 1.0)).clamp(0.0, 1.0);
        let r = if i % 9 == 0 { 1.45 } else { 0.9 };
        let col = if i % 6 == 0 { accent_col } else { base_col };
        frame.fill(
            &Path::circle(Point::new(x, y), r),
            with_alpha(col, 0.42 * twinkle * fade),
        );
    }
}
