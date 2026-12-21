//! Атмосферні живі шпалери, тултіпи й мікро-віджети EXMLauncher:
//! - `theme_backdrop`: кешовані через `OnceLock` арт-фони (нуль блимання!) + безшовний Canvas-фон +
//!   живий анімований шар частинок під сюжет кожної теми;
//! - `with_tooltip`: скляні підказки при наведенні на кнопки-іконки;
//! - `pill_toggle`, `hairline`, `reticle_overlay`, `status_dot`.

use iced::mouse;
use iced::widget::canvas::{self, Cache, Canvas, Geometry, Path, Stroke};
use iced::widget::{button, container, image, row, space, stack, text, tooltip};
use iced::{Alignment, Color, ContentFit, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::design::fonts;
use crate::design::theme::{self, BackgroundStyle, ThemeKind, ThemePalette, with_alpha};
use crate::design::themes::{SceneMood, draw_scene_mood_overlay};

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
    mood: SceneMood,
    p: ThemePalette,
) -> Element<'a, Message> {
    let base: Element<'a, Message> = if bg_style == BackgroundStyle::Artwork {
        let img = image(kind.artwork_handle())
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

    if animated || launch_boost > 0.01 || mood.late_night || mood.p2p_active || mood.syncing_mods {
        let particles: Element<'a, Message> = Canvas::new(LiveWallpaperCanvas {
            kind,
            time: time_secs,
            launch_boost,
            show_ambient: animated,
            mood,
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

            // 4. Сюжетні деталі фону, визначені в модулі кожної теми.
            self.kind.draw_backdrop_details(frame, w, h, p);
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
    mood: SceneMood,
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
            self.kind.draw_live_scene(&mut frame, w, h, t, p);
        }
        draw_scene_mood_overlay(&mut frame, w, h, t, p, self.mood);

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
