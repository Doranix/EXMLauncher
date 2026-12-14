//! Атмосферні живі шпалери, тултіпи й мікро-віджети EXMLauncher:
//! - `theme_backdrop`: кешовані через `OnceLock` арт-фони (нуль блимання!) + безшовний Canvas-фон +
//!   живий анімований шар частинок під сюжет кожної теми;
//! - `with_tooltip`: скляні підказки при наведенні на кнопки-іконки;
//! - `pill_toggle`, `hairline`, `reticle_overlay`, `status_dot`.

use std::sync::OnceLock;

use iced::mouse;
use iced::widget::canvas::{self, Cache, Canvas, Geometry, Path, Stroke};
use iced::widget::{button, container, image, row, space, stack, text, tooltip};
use iced::{Alignment, Color, ContentFit, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::design::fonts;
use crate::design::theme::{self, BackgroundStyle, ThemeKind, ThemePalette, with_alpha};

const ART_GRAPHITE_AURORA: &[u8] =
    include_bytes!("../../assets/backgrounds/graphite_aurora.jpg");
const ART_MIDNIGHT_AMBER: &[u8] = include_bytes!("../../assets/backgrounds/midnight_amber.jpg");
const ART_EVENING: &[u8] = include_bytes!("../../assets/backgrounds/evening.jpg");
const ART_NORDIC_FROST: &[u8] = include_bytes!("../../assets/backgrounds/nordic_frost.jpg");
const ART_EMERALD_DEEP: &[u8] = include_bytes!("../../assets/backgrounds/emerald_deep.jpg");
const ART_SAKURA_DUSK: &[u8] = include_bytes!("../../assets/backgrounds/sakura_dusk.jpg");

static HANDLE_GRAPHITE_AURORA: OnceLock<image::Handle> = OnceLock::new();
static HANDLE_MIDNIGHT_AMBER: OnceLock<image::Handle> = OnceLock::new();
static HANDLE_EVENING: OnceLock<image::Handle> = OnceLock::new();
static HANDLE_NORDIC_FROST: OnceLock<image::Handle> = OnceLock::new();
static HANDLE_EMERALD_DEEP: OnceLock<image::Handle> = OnceLock::new();
static HANDLE_SAKURA_DUSK: OnceLock<image::Handle> = OnceLock::new();

/// Повертає закешований `image::Handle` (стабільний ID на весь час роботи — 0 блимання GPU!).
fn cached_artwork_handle(kind: ThemeKind) -> image::Handle {
    let h = match kind {
        ThemeKind::GraphiteAurora => {
            HANDLE_GRAPHITE_AURORA.get_or_init(|| image::Handle::from_bytes(ART_GRAPHITE_AURORA))
        }
        ThemeKind::MidnightAmber => {
            HANDLE_MIDNIGHT_AMBER.get_or_init(|| image::Handle::from_bytes(ART_MIDNIGHT_AMBER))
        }
        ThemeKind::Evening => HANDLE_EVENING.get_or_init(|| image::Handle::from_bytes(ART_EVENING)),
        ThemeKind::NordicFrost => {
            HANDLE_NORDIC_FROST.get_or_init(|| image::Handle::from_bytes(ART_NORDIC_FROST))
        }
        ThemeKind::EmeraldDeep => {
            HANDLE_EMERALD_DEEP.get_or_init(|| image::Handle::from_bytes(ART_EMERALD_DEEP))
        }
        ThemeKind::SakuraDusk => {
            HANDLE_SAKURA_DUSK.get_or_init(|| image::Handle::from_bytes(ART_SAKURA_DUSK))
        }
    };
    h.clone()
}

/// Головний фон вікна:
/// - Шар 1: кешований сюжетний арт-фон (`OnceLock`, не блимає!) або безшовний Canvas-пейзаж;
/// - Шар 2 (якщо `animated == true`): унікальна фірмова анімація під сюжет кожної теми.
#[allow(clippy::too_many_arguments)]
pub fn theme_backdrop<'a, Message: 'a>(
    cache: &'a Cache,
    kind: ThemeKind,
    bg_style: BackgroundStyle,
    animated: bool,
    time_secs: f32,
    launch_boost: f32,
    p: ThemePalette,
) -> Element<'a, Message> {
    let base: Element<'a, Message> = if bg_style == BackgroundStyle::Artwork {
        let img = image(cached_artwork_handle(kind))
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Cover);

        let veil = container(space::horizontal())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_: &Theme| container::Style {
                background: Some(iced::Background::Color(with_alpha(p.bg_base, 0.26))),
                ..Default::default()
            });

        stack![img, veil].into()
    } else {
        ambient_backdrop(cache, kind, p)
    };

    if animated || launch_boost > 0.01 {
        let particles: Element<'a, Message> = Canvas::new(LiveWallpaperCanvas {
            kind,
            time: time_secs,
            launch_boost,
            show_ambient: animated,
            palette: p,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
        stack![base, particles].into()
    } else {
        base
    }
}

/// Безшовний кешований Canvas-фон на весь екран (нуль різких прямокутних швів!).
pub fn ambient_backdrop<'a, Message: 'a>(
    cache: &'a Cache,
    kind: ThemeKind,
    p: ThemePalette,
) -> Element<'a, Message> {
    Canvas::new(AmbientBackdrop {
        cache,
        kind,
        palette: p,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

struct AmbientBackdrop<'a> {
    cache: &'a Cache,
    kind: ThemeKind,
    palette: ThemePalette,
}

impl<Message> canvas::Program<Message> for AmbientBackdrop<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let geom = self.cache.draw(renderer, bounds.size(), |frame| {
            let w = bounds.width;
            let h = bounds.height;
            let p = self.palette;

            // 1. Цілісний базовий фон на все вікно.
            let base_grad =
                canvas::gradient::Linear::new(Point::new(0.0, 0.0), Point::new(w * 0.15, h))
                    .add_stop(0.0, p.bg_base)
                    .add_stop(0.55, p.bg_mid)
                    .add_stop(1.0, p.bg_bottom);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), base_grad);

            // 2. Безшовне верхнє сяйво аврори на повний кадр.
            let top_aurora = canvas::gradient::Linear::new(
                Point::new(0.0, 0.0),
                Point::new(w * 0.35, h * 0.85),
            )
            .add_stop(
                0.0,
                with_alpha(p.aurora_primary, if p.is_light { 0.08 } else { 0.12 }),
            )
            .add_stop(
                0.42,
                with_alpha(p.aurora_secondary, if p.is_light { 0.04 } else { 0.06 }),
            )
            .add_stop(0.84, Color::TRANSPARENT)
            .add_stop(1.0, Color::TRANSPARENT);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), top_aurora);

            // 3. М'який правий відблиск на повний кадр.
            let right_mist = canvas::gradient::Linear::new(
                Point::new(w, 0.0),
                Point::new(w * 0.25, h * 0.78),
            )
            .add_stop(
                0.0,
                with_alpha(p.aurora_secondary, if p.is_light { 0.05 } else { 0.08 }),
            )
            .add_stop(0.70, Color::TRANSPARENT)
            .add_stop(1.0, Color::TRANSPARENT);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), right_mist);

            // 4. Сюжетні силуети далеких гір для Graphite Aurora (м'яка глибина без ліній).
            if self.kind == ThemeKind::GraphiteAurora {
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
        });

        vec![geom]
    }
}

/// Живі анімовані шпалери — кожна тема має свій унікальний сюжетний рух частинок + «Ритуал запуску» (#4, #9).
struct LiveWallpaperCanvas {
    kind: ThemeKind,
    time: f32,
    launch_boost: f32,
    show_ambient: bool,
    palette: ThemePalette,
}

impl<Message> canvas::Program<Message> for LiveWallpaperCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        if !w.is_finite() || !h.is_finite() || w < 2.0 || h < 2.0 {
            return vec![frame.into_geometry()];
        }
        let boost = self.launch_boost.clamp(0.0, 1.0);
        let t = self.time * (1.0 + boost * 0.55);
        let p = self.palette;

        if self.show_ambient {
            match self.kind {
            ThemeKind::GraphiteAurora => {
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
                    let x = ((hash01(i, 71) + (t * 0.012 + fi * 0.3).sin() * 0.04).rem_euclid(1.0))
                        * w;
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
                draw_twinkling_stars(
                    &mut frame,
                    w,
                    h * 0.44,
                    t,
                    24,
                    p.text_primary,
                    p.aurora_primary,
                );
            }
            ThemeKind::MidnightAmber => {
                // Фірмова анімація: тепле «дихання» кузні/багаття знизу + спіральні жаринки вгору
                let hearth_pulse =
                    0.55 + 0.25 * (t * 1.45).sin() + 0.20 * (t * 2.7 + 0.9).sin();
                let glow_grad = canvas::gradient::Linear::new(
                    Point::new(w * 0.5, h),
                    Point::new(w * 0.5, h * 0.48),
                )
                .add_stop(0.0, with_alpha(p.accent_mid, 0.18 * hearth_pulse))
                .add_stop(0.45, with_alpha(p.accent_top, 0.06 * hearth_pulse))
                .add_stop(1.0, Color::TRANSPARENT);
                frame.fill_rectangle(Point::ORIGIN, bounds.size(), glow_grad);

                for i in 0..32u32 {
                    let fi = i as f32;
                    let speed = 0.032 + hash01(i, 1) * 0.042;
                    let prog = (hash01(i, 2) + t * speed) % 1.0;
                    // Прискорення підйому теплого повітря
                    let y = h * (1.0 - prog.powf(0.88));
                    let spiral = (t * (1.2 + hash01(i, 3) * 1.1) + fi * 1.7).sin()
                        * (18.0 + prog * 28.0);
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
            ThemeKind::Evening => {
                // Фірмова анімація: сузір'я, що плавно проявляються на небі + подвійні метеори
                draw_twinkling_stars(
                    &mut frame,
                    w,
                    h * 0.56,
                    t,
                    44,
                    p.text_primary,
                    p.accent_top,
                );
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
            ThemeKind::NordicFrost => {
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
            ThemeKind::EmeraldDeep => {
                // Фірмова анімація: повільні біолюмінесцентні сонар-кільця + світлячки по вісімках Ліссажу
                const ORIGINS: &[(f32, f32, f32)] = &[
                    (0.24, 0.68, 0.0),
                    (0.76, 0.62, 2.4),
                    (0.50, 0.78, 4.8),
                ];
                for &(ox, oy, offset) in ORIGINS {
                    let cycle = ((t + offset) * 0.16) % 1.0;
                    let radius = 14.0 + cycle * 190.0;
                    let alpha = (1.0 - cycle).powf(1.6) * 0.24;
                    frame.stroke(
                        &Path::circle(Point::new(ox * w, oy * h), radius),
                        Stroke::default()
                            .with_color(with_alpha(p.aurora_primary, alpha))
                            .with_width(1.6),
                    );
                }
                // Світлячки з плавними траєкторіями-вісімками
                for i in 0..24u32 {
                    let fi = i as f32;
                    let cx = hash01(i, 21) * w;
                    let cy = hash01(i, 22) * h;
                    let rx = 26.0 + hash01(i, 23) * 34.0;
                    let ry = 18.0 + hash01(i, 24) * 24.0;
                    let w1 = 0.42 + hash01(i, 25) * 0.35;
                    let x = (cx + (t * w1 + fi).sin() * rx).rem_euclid(w);
                    let y = (cy + (t * w1 * 2.0 + fi * 1.3).sin() * ry).rem_euclid(h);
                    let pulse = 0.35 + 0.65 * (t * (1.2 + hash01(i, 26)) + fi).sin().abs();
                    let r = 1.4 + hash01(i, 27) * 1.8;
                    frame.fill(
                        &Path::circle(Point::new(x, y), r * 3.4),
                        with_alpha(p.aurora_primary, 0.11 * pulse),
                    );
                    frame.fill(
                        &Path::circle(Point::new(x, y), r),
                        with_alpha(p.accent_top, 0.72 * pulse),
                    );
                }
            }
            ThemeKind::SakuraDusk => {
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
                    let x = (hash01(i, 33) * w + t * 24.0 + (t * 1.2 + fi).sin() * 28.0)
                        .rem_euclid(w);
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
        }
        }

        // «Ритуал запуску» (Launch Choreography, #9): м'які портальні кільця та висхідні світлові іскри
        if boost > 0.01 {
            let cx = w * 0.52;
            let cy = h * 0.28;
            for ring_i in 0..3u32 {
                let phase = (self.time * 0.65 + ring_i as f32 * 0.333) % 1.0;
                let radius = 42.0 + phase * 220.0;
                let alpha = (1.0 - phase).powf(1.5) * 0.24 * boost;
                let col = if ring_i % 2 == 0 {
                    p.accent_top
                } else {
                    p.aurora_primary
                };
                frame.stroke(
                    &Path::circle(Point::new(cx, cy), radius),
                    Stroke::default()
                        .with_color(with_alpha(col, alpha))
                        .with_width(2.2 * (1.0 - phase * 0.5)),
                );
            }
            for i in 0..16u32 {
                let fi = i as f32;
                let prog = (hash01(i, 901) + self.time * (0.45 + hash01(i, 902) * 0.35)) % 1.0;
                let angle = hash01(i, 903) * std::f32::consts::TAU + self.time * 0.4;
                let dist = (1.0 - prog) * 180.0 + 18.0;
                let px = cx + angle.cos() * dist;
                let py = cy + angle.sin() * dist * 0.55 - prog * 36.0;
                let fade = (prog * 4.0).min(1.0) * (1.0 - prog).min(1.0) * boost;
                let col = if i % 2 == 0 {
                    p.accent_solid
                } else {
                    p.aurora_secondary
                };
                frame.fill(
                    &Path::circle(Point::new(px, py), 2.4 + (fi % 3.0) * 0.6),
                    with_alpha(col, 0.65 * fade),
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

fn hash01(idx: u32, salt: u32) -> f32 {
    let mut x = idx.wrapping_mul(0x9E37_79B9).wrapping_add(salt.wrapping_mul(0x85EB_CA6B));
    x ^= x >> 13;
    x = x.wrapping_mul(0xC2B2_AE35);
    x ^= x >> 16;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn draw_twinkling_stars(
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

/// Скляна підказка (`tooltip`) при наведенні на іконкову кнопку.
pub fn with_tooltip<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    label: &'a str,
    position: tooltip::Position,
    p: ThemePalette,
) -> Element<'a, Message> {
    tooltip(
        content,
        container(
            text(label)
                .font(fonts::UI_REGULAR)
                .size(11.5)
                .color(p.text_primary),
        )
        .padding([5, 9])
        .style(theme::toast_style(p, p.border_main)),
        position,
    )
    .gap(6)
    .into()
}

/// Тонкий `1 px` горизонтальний роздільник рядків списку.
pub fn hairline<'a, Message: 'a>(p: ThemePalette) -> Element<'a, Message> {
    container(space::horizontal())
        .width(Length::Fill)
        .height(1)
        .style(theme::hairline_style(p))
        .into()
}

/// Чистий pill-тумблер (`38×20 px`) без текстового шуму `ON/OFF`.
pub fn pill_toggle<'a, Message: Clone + 'a>(
    enabled: bool,
    p: ThemePalette,
    on_toggle: Message,
) -> Element<'a, Message> {
    let knob = container(space::horizontal())
        .width(14)
        .height(14)
        .style(theme::pill_toggle_knob_style(p, enabled));

    let inner = if enabled {
        row![space::horizontal(), knob]
            .width(Length::Fill)
            .align_y(Alignment::Center)
    } else {
        row![knob, space::horizontal()]
            .width(Length::Fill)
            .align_y(Alignment::Center)
    };

    button(inner)
        .width(38)
        .height(20)
        .padding([2, 3])
        .style(theme::pill_toggle_track_style(p, enabled))
        .on_press(on_toggle)
        .into()
}

/// 4 кутові дужки `Reticle` + верхній bevel-блік (без зсуву макету).
pub fn reticle_overlay<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    p: ThemePalette,
    active: bool,
) -> Element<'a, Message> {
    let overlay: Element<'a, Message> = Canvas::new(ReticleCanvas {
        accent: p.accent_solid,
        bevel: p.bevel,
        active,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into();

    stack![content.into(), overlay].into()
}

struct ReticleCanvas {
    accent: Color,
    bevel: Color,
    active: bool,
}

impl<Message> canvas::Program<Message> for ReticleCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let hovered = cursor.is_over(bounds);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;

        let bevel_line = Path::line(
            Point::new(12.0, 1.0),
            Point::new((w - 12.0).max(12.0), 1.0),
        );
        frame.stroke(
            &bevel_line,
            Stroke::default()
                .with_color(with_alpha(
                    self.bevel,
                    if self.active || hovered { 0.45 } else { 0.16 },
                ))
                .with_width(1.0),
        );

        if !hovered && !self.active {
            return vec![frame.into_geometry()];
        }

        let color = if self.active {
            self.accent
        } else {
            with_alpha(self.accent, 0.80)
        };
        let stroke = Stroke::default().with_color(color).with_width(1.5);
        let len = 8.0_f32;
        let pad = 4.0_f32;

        let corners = [
            Path::new(|b| {
                b.move_to(Point::new(pad, pad + len));
                b.line_to(Point::new(pad, pad));
                b.line_to(Point::new(pad + len, pad));
            }),
            Path::new(|b| {
                b.move_to(Point::new(w - pad - len, pad));
                b.line_to(Point::new(w - pad, pad));
                b.line_to(Point::new(w - pad, pad + len));
            }),
            Path::new(|b| {
                b.move_to(Point::new(pad, h - pad - len));
                b.line_to(Point::new(pad, h - pad));
                b.line_to(Point::new(pad + len, h - pad));
            }),
            Path::new(|b| {
                b.move_to(Point::new(w - pad - len, h - pad));
                b.line_to(Point::new(w - pad, h - pad));
                b.line_to(Point::new(w - pad, h - pad - len));
            }),
        ];

        for c in corners {
            frame.stroke(&c, stroke);
        }

        vec![frame.into_geometry()]
    }
}

pub fn top_bevel<'a, Message: 'a>(p: ThemePalette) -> Element<'a, Message> {
    container(space::horizontal())
        .width(Length::Fill)
        .height(1)
        .style(theme::bevel_line_style(p))
        .into()
}

pub fn status_dot<'a, Message: 'a>(color: Color, size: f32) -> Element<'a, Message> {
    Canvas::new(DotCanvas { color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

struct DotCanvas {
    color: Color,
}

impl<Message> canvas::Program<Message> for DotCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let Size { width, height } = bounds.size();
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let center = Point::new(width * 0.5, height * 0.5);
        let r = width.min(height) * 0.5;
        frame.fill(&Path::circle(center, r), with_alpha(self.color, 0.25));
        frame.fill(&Path::circle(center, r * 0.56), self.color);
        vec![frame.into_geometry()]
    }
}
