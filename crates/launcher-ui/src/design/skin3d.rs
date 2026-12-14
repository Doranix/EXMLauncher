//! Інтерактивний 3D-рендерер персонажа Minecraft на Iced Canvas:
//! - Повна підтримка Classic (Steve, 4 px) і Slim (Alex, 3 px) моделей;
//! - Повний об'ємний 2-й шар (волосся/шолом, куртка, рукави, штани — виступають над тілом);
//! - Підтримка 64×64, 64×32 (legacy) та HD-скінів (128×128, 256×256, 512×512);
//! - Анімований плащ (Cape) за спиною, легке дихання/рух та обертання мишкою на 360°.

use std::path::Path;
use std::sync::Arc;

use iced::mouse;
use iced::widget::canvas::{self, Action, Canvas, Event, Frame, Geometry, Path as CanvasPath};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};
use image::{ImageFormat, Rgba, RgbaImage};
use launcher_core::model::SkinModel;

use crate::design::theme::{ThemePalette, with_alpha};
use crate::state::CharacterMood;

/// Декодована RGBA-текстура скіна (кешується в `App`, щоб не декодувати PNG щокадру).
#[derive(Debug, Clone)]
pub struct LoadedTexture {
    pub img: Arc<RgbaImage>,
}

impl LoadedTexture {
    pub fn from_png_path(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let img = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
            .ok()?
            .to_rgba8();
        Some(Self { img: Arc::new(img) })
    }

    /// Вбудований деталізований скін у стилі Steve (64×64 з піксель-арт тінями й об'ємним 2-м шаром).
    pub fn default_steve() -> Self {
        let mut img = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        let skin = Rgba([204, 156, 122, 255]);
        let skin_hi = Rgba([218, 170, 136, 255]);
        let skin_sh = Rgba([180, 132, 100, 255]);
        let skin_dk = Rgba([154, 108, 80, 255]);

        let hair = Rgba([58, 38, 24, 255]);
        let hair_hi = Rgba([78, 52, 34, 255]);
        let hair_dk = Rgba([42, 27, 17, 255]);

        let eye_w = Rgba([244, 246, 252, 255]);
        let eye_p = Rgba([68, 92, 186, 255]);
        let beard = Rgba([124, 78, 56, 255]);

        let shirt = Rgba([28, 158, 172, 255]);
        let shirt_hi = Rgba([46, 180, 194, 255]);
        let shirt_sh = Rgba([20, 130, 144, 255]);
        let shirt_dk = Rgba([14, 104, 118, 255]);

        let pants = Rgba([54, 64, 138, 255]);
        let pants_hi = Rgba([68, 80, 160, 255]);
        let pants_sh = Rgba([42, 50, 112, 255]);
        let belt = Rgba([44, 38, 46, 255]);

        let shoe = Rgba([72, 74, 84, 255]);
        let shoe_dk = Rgba([48, 50, 58, 255]);

        // ── Голова (база 0..32, 0..16) ──
        fill_rect(&mut img, 0, 0, 32, 16, skin);
        // Легке світлотіньове моделювання обличчя
        fill_rect(&mut img, 9, 10, 6, 4, skin_hi);
        fill_rect(&mut img, 8, 14, 8, 2, skin_sh);
        fill_rect(&mut img, 8, 10, 1, 6, skin_sh);
        fill_rect(&mut img, 15, 10, 1, 6, skin_sh);
        // Волосся (верх, чубчик, боки, потилиця)
        fill_rect(&mut img, 8, 0, 8, 8, hair);
        fill_rect(&mut img, 9, 1, 6, 3, hair_hi);
        fill_rect(&mut img, 8, 8, 8, 2, hair);
        img.put_pixel(8, 10, hair_dk);
        img.put_pixel(15, 10, hair_dk);
        img.put_pixel(10, 8, hair_hi);
        img.put_pixel(11, 8, hair_hi);
        img.put_pixel(13, 9, hair_dk);
        fill_rect(&mut img, 0, 8, 8, 3, hair);
        fill_rect(&mut img, 0, 11, 5, 2, hair_dk);
        fill_rect(&mut img, 16, 8, 8, 3, hair);
        fill_rect(&mut img, 19, 11, 5, 2, hair_dk);
        fill_rect(&mut img, 24, 8, 8, 6, hair);
        fill_rect(&mut img, 25, 9, 6, 2, hair_hi);
        fill_rect(&mut img, 24, 13, 8, 2, hair_dk);
        // Очі
        img.put_pixel(9, 11, eye_w);
        img.put_pixel(10, 11, eye_p);
        img.put_pixel(13, 11, eye_p);
        img.put_pixel(14, 11, eye_w);
        // Ніс і легка борода / посмішка
        fill_rect(&mut img, 11, 12, 2, 1, skin_dk);
        fill_rect(&mut img, 10, 13, 4, 1, beard);
        img.put_pixel(10, 14, beard);
        img.put_pixel(13, 14, beard);
        fill_rect(&mut img, 11, 14, 2, 1, Rgba([164, 108, 86, 255]));
        fill_rect(&mut img, 10, 15, 4, 1, beard);

        // Об'ємний 2-й шар голови (текстурований чубчик зверху, 32..64, 0..16)
        fill_rect(&mut img, 40, 0, 8, 8, Rgba([66, 44, 28, 220]));
        fill_rect(&mut img, 40, 8, 8, 1, hair_hi);
        img.put_pixel(40, 9, hair);
        img.put_pixel(41, 9, hair_dk);
        img.put_pixel(46, 9, hair);
        img.put_pixel(47, 9, hair_dk);

        // ── Торс (16..40, 16..32) ──
        fill_rect(&mut img, 16, 16, 24, 16, shirt);
        // Виріз комірця спереду (u=20..28, v=20..32)
        fill_rect(&mut img, 22, 20, 4, 1, skin);
        fill_rect(&mut img, 23, 21, 2, 1, skin_sh);
        // Складки й світлотінь сорочки
        fill_rect(&mut img, 21, 22, 6, 2, shirt_hi);
        fill_rect(&mut img, 20, 20, 1, 12, shirt_sh);
        fill_rect(&mut img, 27, 20, 1, 12, shirt_sh);
        fill_rect(&mut img, 20, 29, 8, 2, shirt_sh);
        fill_rect(&mut img, 20, 31, 8, 1, belt);
        fill_rect(&mut img, 32, 20, 8, 12, shirt_sh);
        fill_rect(&mut img, 33, 21, 6, 8, shirt);
        fill_rect(&mut img, 32, 31, 8, 1, belt);
        // Об'ємний 2-й шар куртки — акуратний комір і нижній кант (16..40, 32..48)
        fill_rect(&mut img, 20, 36, 2, 2, shirt_dk);
        fill_rect(&mut img, 26, 36, 2, 2, shirt_dk);
        fill_rect(&mut img, 20, 46, 8, 1, shirt_hi);

        // ── Руки: Права (40..56, 16..32) та Ліва (32..48, 48..64) ──
        for (ax, ay) in [(40u32, 16u32), (32u32, 48u32)] {
            fill_rect(&mut img, ax, ay, 16, 16, skin);
            fill_rect(&mut img, ax, ay + 12, 16, 4, skin_sh);
            fill_rect(&mut img, ax, ay, 16, 8, shirt);
            fill_rect(&mut img, ax, ay + 4, 16, 2, shirt_hi);
            fill_rect(&mut img, ax, ay + 7, 16, 1, shirt_dk);
        }

        // ── Ноги: Права (0..16, 16..32) та Ліва (16..32, 48..64) ──
        for (lx, ly) in [(0u32, 16u32), (16u32, 48u32)] {
            fill_rect(&mut img, lx, ly, 16, 16, pants);
            fill_rect(&mut img, lx, ly + 4, 16, 2, pants_hi);
            fill_rect(&mut img, lx, ly + 10, 16, 3, pants_sh);
            fill_rect(&mut img, lx, ly + 13, 16, 2, shoe);
            fill_rect(&mut img, lx, ly + 15, 16, 1, shoe_dk);
        }

        Self { img: Arc::new(img) }
    }
}

fn fill_rect(img: &mut RgbaImage, x0: u32, y0: u32, w: u32, h: u32, c: Rgba<u8>) {
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            if x < img.width() && y < img.height() {
                img.put_pixel(x, y, c);
            }
        }
    }
}

/// Інтерактивний 3D-віджет скіна персонажа Minecraft.
#[allow(clippy::too_many_arguments)]
pub fn skin_3d_viewer<'a, Message: 'a>(
    skin: LoadedTexture,
    cape: Option<LoadedTexture>,
    model: SkinModel,
    show_overlay: bool,
    show_cape: bool,
    animate: bool,
    mood: CharacterMood,
    anim_time: f32,
    p: ThemePalette,
) -> Element<'a, Message> {
    Canvas::new(Skin3dProgram {
        skin,
        cape,
        model,
        show_overlay,
        show_cape,
        animate,
        mood,
        anim_time,
        palette: p,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

struct Skin3dProgram {
    skin: LoadedTexture,
    cape: Option<LoadedTexture>,
    model: SkinModel,
    show_overlay: bool,
    show_cape: bool,
    animate: bool,
    mood: CharacterMood,
    anim_time: f32,
    palette: ThemePalette,
}

#[derive(Debug, Clone)]
struct ViewerState {
    yaw: f32,
    pitch: f32,
    dragging: bool,
    last_cursor: Option<Point>,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self {
            yaw: -0.45,
            pitch: 0.16,
            dragging: false,
            last_cursor: None,
        }
    }
}

impl<Message> canvas::Program<Message> for Skin3dProgram {
    type State = ViewerState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_in(bounds) {
                    state.dragging = true;
                    state.last_cursor = Some(pos);
                    return Some(Action::request_redraw().and_capture());
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.dragging {
                    state.dragging = false;
                    state.last_cursor = None;
                    return Some(Action::request_redraw());
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.dragging
                    && let Some(pos) = cursor.position()
                {
                    let local = Point::new(pos.x - bounds.x, pos.y - bounds.y);
                    if let Some(prev) = state.last_cursor {
                        let dx = local.x - prev.x;
                        let dy = local.y - prev.y;
                        state.yaw += dx * 0.012;
                        state.pitch = (state.pitch + dy * 0.008).clamp(-0.65, 0.75);
                    }
                    state.last_cursor = Some(local);
                    return Some(Action::request_redraw().and_capture());
                }
            }
            _ => {}
        }
        None
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let Size { width, height } = bounds.size();
        if width < 20.0 || height < 20.0 {
            return vec![frame.into_geometry()];
        }

        let cx = width * 0.5;
        let cy = height * 0.525;
        let scale = (height / 37.5).min(width / 25.0);

        // М'яка студійна підсвітка та тінь під ногами персонажа
        let glow_r = scale * 10.5;
        let shadow_y = cy + scale * 15.6;
        let glow = CanvasPath::new(|b| {
            let steps = 32;
            for i in 0..=steps {
                let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                let pt = Point::new(cx + a.cos() * glow_r, shadow_y + a.sin() * glow_r * 0.26);
                if i == 0 {
                    b.move_to(pt);
                } else {
                    b.line_to(pt);
                }
            }
            b.close();
        });
        frame.fill(&glow, with_alpha(self.palette.accent_solid, 0.10));

        let shadow_r = scale * 7.6;
        let shadow = CanvasPath::new(|b| {
            let steps = 28;
            for i in 0..=steps {
                let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                let pt = Point::new(cx + a.cos() * shadow_r, shadow_y + a.sin() * shadow_r * 0.26);
                if i == 0 {
                    b.move_to(pt);
                } else {
                    b.line_to(pt);
                }
            }
            b.close();
        });
        frame.fill(&shadow, Color::from_rgba(0.0, 0.0, 0.0, 0.42));

        // Плавне авто-обертання та кінематика настрою 3D-персонажа (#9)
        let t = self.anim_time;
        let yaw = if self.animate && !state.dragging {
            let sway = match self.mood {
                CharacterMood::Greeting => (t * 0.65).sin() * 0.16,
                CharacterMood::LaunchReady => -0.22 + (t * 1.1).sin() * 0.14,
                CharacterMood::Celebration => (t * 1.6).sin() * 0.30,
                CharacterMood::Idle => (t * 0.45).sin() * 0.25,
            };
            state.yaw + sway
        } else {
            state.yaw
        };
        let pitch = state.pitch;
        let (
            head_bob,
            head_yaw,
            right_arm_x,
            right_arm_y,
            left_arm_x,
            left_arm_y,
            right_leg_x,
            left_leg_x,
            body_lift,
        ) = if !self.animate {
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        } else {
            match self.mood {
                CharacterMood::Greeting => (
                    -0.08 + (t * 2.4).sin() * 0.05,
                    (t * 1.6).sin() * 0.18,
                    -2.35 + (t * 6.8).sin() * 0.36,
                    -0.28,
                    0.12 + (t * 1.8).sin() * 0.06,
                    0.0,
                    (t * 1.2).sin() * 0.05,
                    -(t * 1.2).sin() * 0.05,
                    -(t * 2.2).sin().abs() * 0.25,
                ),
                CharacterMood::LaunchReady => (
                    -0.06 + (t * 3.4).sin() * 0.04,
                    0.12 + (t * 1.2).sin() * 0.08,
                    -1.22 + (t * 3.8).sin() * 0.12,
                    -0.15,
                    0.58 + (t * 3.8).cos() * 0.10,
                    0.12,
                    -0.36 + (t * 3.8).sin() * 0.08,
                    0.34 - (t * 3.8).sin() * 0.08,
                    -(t * 3.8).sin().abs() * 0.65,
                ),
                CharacterMood::Celebration => (
                    -0.12 + (t * 4.2).sin() * 0.07,
                    (t * 2.2).sin() * 0.22,
                    -2.45 + (t * 7.2).sin() * 0.28,
                    -0.22,
                    -2.45 - (t * 7.2).sin() * 0.28,
                    0.22,
                    (t * 5.2).sin() * 0.24,
                    -(t * 5.2).sin() * 0.24,
                    -(t * 5.2).sin().abs() * 1.75,
                ),
                CharacterMood::Idle => {
                    let s = (t * 2.1).sin() * 0.22;
                    (
                        (t * 1.4).sin() * 0.06,
                        (t * 0.9).sin() * 0.14,
                        s,
                        0.0,
                        -s,
                        0.0,
                        -s * 0.85,
                        s * 0.85,
                        0.0,
                    )
                }
            }
        };

        // Посилена аура під ногами в бойовій або святковій позі
        if matches!(
            self.mood,
            CharacterMood::LaunchReady | CharacterMood::Celebration
        ) && self.animate
        {
            let ring_pulse = 0.55 + 0.45 * (t * 4.5).sin();
            let aura_r = glow_r * (1.08 + 0.10 * ring_pulse);
            let aura_ring = CanvasPath::new(|b| {
                let steps = 36;
                for i in 0..=steps {
                    let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                    let pt = Point::new(cx + a.cos() * aura_r, shadow_y + a.sin() * aura_r * 0.26);
                    if i == 0 {
                        b.move_to(pt);
                    } else {
                        b.line_to(pt);
                    }
                }
                b.close();
            });
            frame.stroke(
                &aura_ring,
                canvas::Stroke::default()
                    .with_color(with_alpha(self.palette.aurora_primary, 0.32 * ring_pulse))
                    .with_width(2.0),
            );
        }

        let tex = &self.skin.img;
        let is_legacy = tex.height() * 2 == tex.width();
        let hd_sub = if tex.width() >= 256 {
            4u32
        } else if tex.width() >= 128 {
            2u32
        } else {
            1u32
        };
        let arm_w: f32 = if self.model == SkinModel::Slim { 3.0 } else { 4.0 };
        let arm_x: f32 = 4.0 + arm_w * 0.5;

        let mut quads: Vec<Quad3d> = Vec::with_capacity(if hd_sub >= 4 { 18_000 } else { 5_200 });

        // 1. Голова (база 8×8×8, центр y = -12)
        emit_box(
            &mut quads,
            tex,
            BoxSpec {
                size: [8.0, 8.0, 8.0],
                pivot: [0.0, -8.0 + body_lift, 0.0],
                offset: [0.0, -4.0, 0.0],
                rot_x: head_bob,
                rot_y: head_yaw,
                uv: BoxUv::standard(0, 0, 8, 8, 8),
                is_overlay: false,
                hd_sub,
            },
            yaw,
            pitch,
        );
        // Об'ємний 2-й шар голови (Hat: 8.9×8.9×8.9)
        if self.show_overlay {
            emit_box(
                &mut quads,
                tex,
                BoxSpec {
                    size: [8.9, 8.9, 8.9],
                    pivot: [0.0, -8.0 + body_lift, 0.0],
                    offset: [0.0, -4.0, 0.0],
                    rot_x: head_bob,
                    rot_y: head_yaw,
                    uv: BoxUv::standard(32, 0, 8, 8, 8),
                    is_overlay: true,
                    hd_sub,
                },
                yaw,
                pitch,
            );
        }

        // 2. Торс (8×12×4, центр y = -2)
        emit_box(
            &mut quads,
            tex,
            BoxSpec {
                size: [8.0, 12.0, 4.0],
                pivot: [0.0, -2.0 + body_lift, 0.0],
                offset: [0.0, 0.0, 0.0],
                rot_x: 0.0,
                rot_y: 0.0,
                uv: BoxUv::standard(16, 16, 8, 12, 4),
                is_overlay: false,
                hd_sub,
            },
            yaw,
            pitch,
        );
        if self.show_overlay && !is_legacy {
            emit_box(
                &mut quads,
                tex,
                BoxSpec {
                    size: [8.6, 12.6, 4.6],
                    pivot: [0.0, -2.0 + body_lift, 0.0],
                    offset: [0.0, 0.0, 0.0],
                    rot_x: 0.0,
                    rot_y: 0.0,
                    uv: BoxUv::standard(16, 32, 8, 12, 4),
                    is_overlay: true,
                    hd_sub,
                },
                yaw,
                pitch,
            );
        }

        // 3. Права рука (x = -arm_x)
        let arm_uv_w = arm_w as u32;
        emit_box(
            &mut quads,
            tex,
            BoxSpec {
                size: [arm_w, 12.0, 4.0],
                pivot: [-arm_x, -7.0 + body_lift, 0.0],
                offset: [0.0, 5.0, 0.0],
                rot_x: right_arm_x,
                rot_y: right_arm_y,
                uv: BoxUv::standard(40, 16, arm_uv_w, 12, 4),
                is_overlay: false,
                hd_sub,
            },
            yaw,
            pitch,
        );
        if self.show_overlay && !is_legacy {
            emit_box(
                &mut quads,
                tex,
                BoxSpec {
                    size: [arm_w + 0.55, 12.55, 4.55],
                    pivot: [-arm_x, -7.0 + body_lift, 0.0],
                    offset: [0.0, 5.0, 0.0],
                    rot_x: right_arm_x,
                    rot_y: right_arm_y,
                    uv: BoxUv::standard(40, 32, arm_uv_w, 12, 4),
                    is_overlay: true,
                    hd_sub,
                },
                yaw,
                pitch,
            );
        }

        // 4. Ліва рука (x = +arm_x)
        let left_arm_uv = if is_legacy {
            BoxUv::standard(40, 16, arm_uv_w, 12, 4)
        } else {
            BoxUv::standard(32, 48, arm_uv_w, 12, 4)
        };
        emit_box(
            &mut quads,
            tex,
            BoxSpec {
                size: [arm_w, 12.0, 4.0],
                pivot: [arm_x, -7.0 + body_lift, 0.0],
                offset: [0.0, 5.0, 0.0],
                rot_x: left_arm_x,
                rot_y: left_arm_y,
                uv: left_arm_uv,
                is_overlay: false,
                hd_sub,
            },
            yaw,
            pitch,
        );
        if self.show_overlay && !is_legacy {
            emit_box(
                &mut quads,
                tex,
                BoxSpec {
                    size: [arm_w + 0.55, 12.55, 4.55],
                    pivot: [arm_x, -7.0 + body_lift, 0.0],
                    offset: [0.0, 5.0, 0.0],
                    rot_x: left_arm_x,
                    rot_y: left_arm_y,
                    uv: BoxUv::standard(48, 48, arm_uv_w, 12, 4),
                    is_overlay: true,
                    hd_sub,
                },
                yaw,
                pitch,
            );
        }

        // 5. Права нога (x = -2.0)
        emit_box(
            &mut quads,
            tex,
            BoxSpec {
                size: [4.0, 12.0, 4.0],
                pivot: [-2.0, 4.0 + body_lift, 0.0],
                offset: [0.0, 6.0, 0.0],
                rot_x: right_leg_x,
                rot_y: 0.0,
                uv: BoxUv::standard(0, 16, 4, 12, 4),
                is_overlay: false,
                hd_sub,
            },
            yaw,
            pitch,
        );
        if self.show_overlay && !is_legacy {
            emit_box(
                &mut quads,
                tex,
                BoxSpec {
                    size: [4.55, 12.55, 4.55],
                    pivot: [-2.0, 4.0 + body_lift, 0.0],
                    offset: [0.0, 6.0, 0.0],
                    rot_x: right_leg_x,
                    rot_y: 0.0,
                    uv: BoxUv::standard(0, 32, 4, 12, 4),
                    is_overlay: true,
                    hd_sub,
                },
                yaw,
                pitch,
            );
        }

        // 6. Ліва нога (x = +2.0)
        let left_leg_uv = if is_legacy {
            BoxUv::standard(0, 16, 4, 12, 4)
        } else {
            BoxUv::standard(16, 48, 4, 12, 4)
        };
        emit_box(
            &mut quads,
            tex,
            BoxSpec {
                size: [4.0, 12.0, 4.0],
                pivot: [2.0, 4.0 + body_lift, 0.0],
                offset: [0.0, 6.0, 0.0],
                rot_x: left_leg_x,
                rot_y: 0.0,
                uv: left_leg_uv,
                is_overlay: false,
                hd_sub,
            },
            yaw,
            pitch,
        );
        if self.show_overlay && !is_legacy {
            emit_box(
                &mut quads,
                tex,
                BoxSpec {
                    size: [4.55, 12.55, 4.55],
                    pivot: [2.0, 4.0 + body_lift, 0.0],
                    offset: [0.0, 6.0, 0.0],
                    rot_x: left_leg_x,
                    rot_y: 0.0,
                    uv: BoxUv::standard(0, 48, 4, 12, 4),
                    is_overlay: true,
                    hd_sub,
                },
                yaw,
                pitch,
            );
        }

        // 7. Плащ (офіційна 3D-геометрія Minecraft CapeLayer: 10×16×1 за спиною, нахил НАЗАД у -Z!)
        if self.show_cape
            && let Some(ref cape) = self.cape
        {
            // Від'ємний rot_x нахиляє нижній край плаща у -Z (назад від спини), без перетину з тілом!
            let cape_angle = if self.animate {
                -(0.16 + ((t * 2.1).sin() * 0.5 + 0.5) * 0.14)
            } else {
                -0.18
            };
            let cape_sub = if cape.img.width() >= 256 {
                4u32
            } else if cape.img.width() >= 128 {
                2u32
            } else {
                1u32
            };
            emit_box(
                &mut quads,
                &cape.img,
                BoxSpec {
                    size: [10.0, 16.0, 1.0],
                    pivot: [0.0, -7.9, -2.38],
                    offset: [0.0, 8.0, -0.5],
                    rot_x: cape_angle,
                    rot_y: 0.0,
                    uv: BoxUv::cape(),
                    is_overlay: false,
                    hd_sub: cape_sub,
                },
                yaw,
                pitch,
            );
        }

        // Painter's algorithm: дальші піксельні квади малюємо першими.
        quads.sort_by(|a, b| a.depth.total_cmp(&b.depth));

        let cam_dist = 78.0;
        for q in &quads {
            let p0 = project(q.pts[0], cx, cy, scale, cam_dist);
            let p1 = project(q.pts[1], cx, cy, scale, cam_dist);
            let p2 = project(q.pts[2], cx, cy, scale, cam_dist);
            let p3 = project(q.pts[3], cx, cy, scale, cam_dist);
            let poly = CanvasPath::new(|b| {
                b.move_to(p0);
                b.line_to(p1);
                b.line_to(p2);
                b.line_to(p3);
                b.close();
            });
            frame.fill(&poly, q.color);
        }

        // Делікатна підказка в нижньому куті
        let hint_ring = CanvasPath::line(
            Point::new(cx - 24.0, height - 10.0),
            Point::new(cx + 24.0, height - 10.0),
        );
        frame.stroke(
            &hint_ring,
            canvas::Stroke::default()
                .with_color(with_alpha(self.palette.accent_solid, 0.25))
                .with_width(1.5),
        );

        vec![frame.into_geometry()]
    }
}

#[derive(Clone, Copy)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

struct Quad3d {
    pts: [Vec3; 4],
    depth: f32,
    color: Color,
}

#[derive(Clone, Copy)]
struct FaceUv {
    u: u32,
    v: u32,
    w: u32,
    h: u32,
}

struct BoxUv {
    front: FaceUv,
    back: FaceUv,
    right: FaceUv,
    left: FaceUv,
    top: FaceUv,
    bottom: FaceUv,
}

impl BoxUv {
    /// Стандартна розгортка кубоїда Minecraft (`u, v` + `w, h, d` у 64×64 координатах).
    fn standard(u: u32, v: u32, w: u32, h: u32, d: u32) -> Self {
        Self {
            top: FaceUv { u: u + d, v, w, h: d },
            bottom: FaceUv { u: u + d + w, v, w, h: d },
            right: FaceUv { u, v: v + d, w: d, h },
            front: FaceUv { u: u + d, v: v + d, w, h },
            left: FaceUv { u: u + d + w, v: v + d, w: d, h },
            back: FaceUv { u: u + d + w + d, v: v + d, w, h },
        }
    }

    /// Еталонна розгортка плаща Minecraft (`64×32`, `CapeLayer` 10×16×1):
    /// - зовнішня грань (`-Z`, видно зі спини): `(1, 1, 10, 16)`
    /// - внутрішня підкладка (`+Z`, до спини гравця): `(12, 1, 10, 16)`
    /// - боки (`1×16`) та верх/низ (`10×1`).
    fn cape() -> Self {
        Self {
            top: FaceUv { u: 1, v: 0, w: 10, h: 1 },
            bottom: FaceUv { u: 11, v: 0, w: 10, h: 1 },
            left: FaceUv { u: 0, v: 1, w: 1, h: 16 },
            back: FaceUv { u: 1, v: 1, w: 10, h: 16 },
            right: FaceUv { u: 11, v: 1, w: 1, h: 16 },
            front: FaceUv { u: 12, v: 1, w: 10, h: 16 },
        }
    }
}

struct BoxSpec {
    size: [f32; 3],
    pivot: [f32; 3],
    offset: [f32; 3],
    rot_x: f32,
    rot_y: f32,
    uv: BoxUv,
    is_overlay: bool,
    hd_sub: u32,
}

fn emit_box(
    out: &mut Vec<Quad3d>,
    tex: &RgbaImage,
    spec: BoxSpec,
    yaw: f32,
    pitch: f32,
) {
    let hw = spec.size[0] * 0.5;
    let hh = spec.size[1] * 0.5;
    let hd = spec.size[2] * 0.5;

    // 6 граней: (origin_corner, u_axis, v_axis, normal, uv, shade)
    let faces = [
        // Front (+Z)
        (
            Vec3 { x: -hw, y: -hh, z: hd },
            Vec3 { x: spec.size[0], y: 0.0, z: 0.0 },
            Vec3 { x: 0.0, y: spec.size[1], z: 0.0 },
            Vec3 { x: 0.0, y: 0.0, z: 1.0 },
            spec.uv.front,
            1.00f32,
        ),
        // Back (-Z)
        (
            Vec3 { x: hw, y: -hh, z: -hd },
            Vec3 { x: -spec.size[0], y: 0.0, z: 0.0 },
            Vec3 { x: 0.0, y: spec.size[1], z: 0.0 },
            Vec3 { x: 0.0, y: 0.0, z: -1.0 },
            spec.uv.back,
            0.84,
        ),
        // Right (-X)
        (
            Vec3 { x: -hw, y: -hh, z: -hd },
            Vec3 { x: 0.0, y: 0.0, z: spec.size[2] },
            Vec3 { x: 0.0, y: spec.size[1], z: 0.0 },
            Vec3 { x: -1.0, y: 0.0, z: 0.0 },
            spec.uv.right,
            0.88,
        ),
        // Left (+X)
        (
            Vec3 { x: hw, y: -hh, z: hd },
            Vec3 { x: 0.0, y: 0.0, z: -spec.size[2] },
            Vec3 { x: 0.0, y: spec.size[1], z: 0.0 },
            Vec3 { x: 1.0, y: 0.0, z: 0.0 },
            spec.uv.left,
            0.90,
        ),
        // Top (-Y)
        (
            Vec3 { x: -hw, y: -hh, z: -hd },
            Vec3 { x: spec.size[0], y: 0.0, z: 0.0 },
            Vec3 { x: 0.0, y: 0.0, z: spec.size[2] },
            Vec3 { x: 0.0, y: -1.0, z: 0.0 },
            spec.uv.top,
            1.05,
        ),
        // Bottom (+Y)
        (
            Vec3 { x: -hw, y: hh, z: hd },
            Vec3 { x: spec.size[0], y: 0.0, z: 0.0 },
            Vec3 { x: 0.0, y: 0.0, z: -spec.size[2] },
            Vec3 { x: 0.0, y: 1.0, z: 0.0 },
            spec.uv.bottom,
            0.74,
        ),
    ];

    let tex_scale_x = tex.width() as f32 / 64.0;
    let tex_scale_y = if tex.height() * 2 == tex.width() {
        tex.height() as f32 / 32.0
    } else {
        tex.height() as f32 / 64.0
    };

    for (orig, u_ax, v_ax, norm, uv, _static_shade) in faces {
        // Backface culling (для 2-го шару пропускаємо тільки якщо зовсім відвернуто, щоб видно об'єм зсередини!)
        let rn = transform_dir(norm, spec.rot_x, spec.rot_y, yaw, pitch);
        if !spec.is_overlay && rn.z < -0.05 {
            continue;
        }
        // Динамічне студійне 3-точкове освітлення (як у skinview3d / Minecraft):
        // грані живо переливаються світлом і тінню при обертанні на 360°!
        let key_dot = (rn.x * 0.34 - rn.y * 0.52 + rn.z * 0.78).max(0.0);
        let fill_dot = (-rn.x * 0.45 - rn.y * 0.25 + rn.z * 0.35).max(0.0);
        let shade = (0.70 + key_dot * 0.34 + fill_dot * 0.12).min(1.08);
        let depth_bias = if spec.is_overlay { 0.08 } else { 0.0 };

        let cols = uv.w * spec.hd_sub;
        let rows = uv.h * spec.hd_sub;
        let du = 1.0 / cols as f32;
        let dv = 1.0 / rows as f32;
        // Делікатне перекриття (4% від кроку пікселя) прибирає мікрощілини без розмиття HD-деталей.
        let eps_u = du * 0.04;
        let eps_v = dv * 0.04;

        for r in 0..rows {
            for c in 0..cols {
                let tx = (((uv.u as f32 + (c as f32 + 0.5) / spec.hd_sub as f32) * tex_scale_x)
                    as u32)
                    .min(tex.width() - 1);
                let ty = (((uv.v as f32 + (r as f32 + 0.5) / spec.hd_sub as f32) * tex_scale_y)
                    as u32)
                    .min(tex.height() - 1);
                let px = tex.get_pixel(tx, ty);
                if px[3] < 24 {
                    continue;
                }

                let u0 = (c as f32 * du - eps_u).max(0.0);
                let u1 = ((c + 1) as f32 * du + eps_u).min(1.0);
                let v0 = (r as f32 * dv - eps_v).max(0.0);
                let v1 = ((r + 1) as f32 * dv + eps_v).min(1.0);

                let corners = [
                    face_point(orig, u_ax, v_ax, u0, v0),
                    face_point(orig, u_ax, v_ax, u1, v0),
                    face_point(orig, u_ax, v_ax, u1, v1),
                    face_point(orig, u_ax, v_ax, u0, v1),
                ];

                let mut pts = [Vec3 { x: 0.0, y: 0.0, z: 0.0 }; 4];
                let mut z_sum = 0.0;
                for (i, pt) in corners.into_iter().enumerate() {
                    let wp = transform_point(pt, spec.offset, spec.pivot, spec.rot_x, spec.rot_y, yaw, pitch);
                    z_sum += wp.z;
                    pts[i] = wp;
                }

                let col = Color::from_rgba(
                    ((px[0] as f32 / 255.0) * shade).min(1.0),
                    ((px[1] as f32 / 255.0) * shade).min(1.0),
                    ((px[2] as f32 / 255.0) * shade).min(1.0),
                    px[3] as f32 / 255.0,
                );
                out.push(Quad3d {
                    pts,
                    depth: z_sum * 0.25 + depth_bias,
                    color: col,
                });
            }
        }
    }
}

fn face_point(o: Vec3, u: Vec3, v: Vec3, su: f32, sv: f32) -> Vec3 {
    Vec3 {
        x: o.x + u.x * su + v.x * sv,
        y: o.y + u.y * su + v.y * sv,
        z: o.z + u.z * su + v.z * sv,
    }
}

fn rot_x(v: Vec3, a: f32) -> Vec3 {
    let (s, c) = a.sin_cos();
    Vec3 {
        x: v.x,
        y: v.y * c - v.z * s,
        z: v.y * s + v.z * c,
    }
}

fn rot_y(v: Vec3, a: f32) -> Vec3 {
    let (s, c) = a.sin_cos();
    Vec3 {
        x: v.x * c + v.z * s,
        y: v.y,
        z: -v.x * s + v.z * c,
    }
}

fn transform_point(
    pt: Vec3,
    offset: [f32; 3],
    pivot: [f32; 3],
    local_rx: f32,
    local_ry: f32,
    yaw: f32,
    pitch: f32,
) -> Vec3 {
    let p = Vec3 {
        x: pt.x + offset[0],
        y: pt.y + offset[1],
        z: pt.z + offset[2],
    };
    let p = rot_y(rot_x(p, local_rx), local_ry);
    let p = Vec3 {
        x: p.x + pivot[0],
        y: p.y + pivot[1],
        z: p.z + pivot[2],
    };
    rot_x(rot_y(p, yaw), pitch)
}

fn transform_dir(n: Vec3, local_rx: f32, local_ry: f32, yaw: f32, pitch: f32) -> Vec3 {
    let n = rot_y(rot_x(n, local_rx), local_ry);
    rot_x(rot_y(n, yaw), pitch)
}

fn project(v: Vec3, cx: f32, cy: f32, scale: f32, cam_dist: f32) -> Point {
    let persp = cam_dist / (cam_dist - v.z).max(12.0);
    Point::new(cx + v.x * scale * persp, cy + v.y * scale * persp)
}
