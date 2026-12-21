//! Процедурний 512×512 Ultra-HD генератор фірмового скіна EXMLauncher за авторським референсом:
//! **«Кібер-розвідник: Аркан-Техно» (512×512 HD)** та окремого плаща **«Арканна мантія EXM» (256×128 HD)**.
//! Повністю попіксельна 2-шарова UV-розгортка (масштаб S = 8 від сітки 64×64):
//! Димчасто-сливовий складчастий капюшон, титанові пластини, крижано-ціановий реактор і очі,
//! тактична напівмаска-респіратор, X-упряж із пряжками й підсумками, енергетичний циліндр на спині,
//! діагональна мантія з рунами, компасний орнамент та черевики зі шнурівкою.

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};

use exm_core::error::{CoreError, CoreResult};

/// Масштаб відносно стандартної сітки Minecraft 64×64 (8× = 512×512 Ultra-HD).
const S: i32 = 8;

// ───────────────────── Точна палітра з обох референсів ─────────────────────
const CAPE_FOLD: [u8; 3] = [19, 16, 23];
const CAPE_DARK: [u8; 3] = [31, 26, 37];
const CAPE_MID: [u8; 3] = [47, 40, 54];
const CAPE_LIGHT: [u8; 3] = [68, 58, 77];

const SUIT_DARK: [u8; 3] = [21, 20, 24];
const SUIT_MID: [u8; 3] = [30, 29, 34];
const SUIT_LIGHT: [u8; 3] = [41, 40, 46];

const STEEL_DARK: [u8; 3] = [38, 42, 50];
const STEEL_MID: [u8; 3] = [66, 73, 84];
const STEEL_LIGHT: [u8; 3] = [104, 114, 128];
const STEEL_HI: [u8; 3] = [148, 160, 176];

const LEATHER_DARK: [u8; 3] = [52, 40, 33];
const LEATHER_MID: [u8; 3] = [84, 66, 53];
const LEATHER_LIGHT: [u8; 3] = [116, 93, 76];

const RUNE_OUTER: [u8; 3] = [168, 86, 18];
const RUNE_GOLD: [u8; 3] = [242, 165, 44];
const RUNE_CORE: [u8; 3] = [255, 224, 134];

const CYAN_DEEP: [u8; 3] = [18, 146, 184];
const CYAN_GLOW: [u8; 3] = [58, 224, 250];
const CYAN_CORE: [u8; 3] = [214, 252, 255];

const SKIN_LIGHT: [u8; 3] = [226, 174, 138];
const SKIN_BASE: [u8; 3] = [206, 154, 118];
const SKIN_SHADE: [u8; 3] = [156, 110, 84];
const HAIR_DARK: [u8; 3] = [44, 26, 20];
const HAIR_MID: [u8; 3] = [74, 46, 34];
const EYE_WHITE: [u8; 3] = [232, 244, 250];

/// Генерує 512×512 Ultra-HD скін за референсами (спереду й ззаду).
pub fn generate_cyber_mystic_skin_512() -> CoreResult<Vec<u8>> {
    let mut img = RgbaImage::from_pixel(512, 512, Rgba([0, 0, 0, 0]));

    // ───────────────────── 1. ГОЛОВА: БАЗА (0..32, 0..16) ─────────────────────
    for rect in [
        [8, 0, 8, 8],
        [16, 0, 8, 8],
        [0, 8, 8, 8],
        [16, 8, 8, 8],
    ] {
        fill_fabric_uv(&mut img, rect, HAIR_DARK, HAIR_MID);
    }
    // Потилиця бази під капюшоном — глибока сливово-графітова тінь тканини
    fill_fabric_uv(&mut img, [24, 8, 8, 8], CAPE_FOLD, CAPE_DARK);

    // Передня грань обличчя (u=8..16, v=8..16 -> px 64..128, py 64..128)
    let fx0 = 8 * S;
    let fy0 = 8 * S;
    for y in 0..64 {
        for x in 0..64 {
            let edge_shade = !(6..58).contains(&x) || y < 14;
            let highlight = (18..46).contains(&x) && (18..34).contains(&y);
            let c = if edge_shade {
                SKIN_SHADE
            } else if highlight {
                SKIN_LIGHT
            } else {
                SKIN_BASE
            };
            put(&mut img, fx0 + x, fy0 + y, rgba(c, 255));
        }
    }
    fill_rect(&mut img, fx0, fy0, 64, 14, rgba(HAIR_DARK, 255));
    fill_rect(&mut img, fx0 + 12, fy0 + 14, 14, 5, rgba(HAIR_MID, 255));
    fill_rect(&mut img, fx0 + 36, fy0 + 14, 18, 4, rgba(HAIR_DARK, 255));
    fill_rect(&mut img, fx0 + 24, fy0 + 14, 12, 3, rgba(HAIR_MID, 255));
    fill_rect(&mut img, fx0 + 9, fy0 + 22, 16, 4, rgba(HAIR_DARK, 255));
    fill_rect(&mut img, fx0 + 39, fy0 + 22, 16, 4, rgba(HAIR_DARK, 255));

    // Очі (білки по краях + світні ціанові зіниці до перенісся)
    fill_rect(&mut img, fx0 + 9, fy0 + 27, 7, 8, rgba(EYE_WHITE, 255));
    fill_rect(&mut img, fx0 + 15, fy0 + 27, 10, 8, rgba(CYAN_GLOW, 255));
    fill_rect(&mut img, fx0 + 17, fy0 + 29, 6, 4, rgba(CYAN_CORE, 255));
    fill_rect(&mut img, fx0 + 39, fy0 + 27, 10, 8, rgba(CYAN_GLOW, 255));
    fill_rect(&mut img, fx0 + 41, fy0 + 29, 6, 4, rgba(CYAN_CORE, 255));
    fill_rect(&mut img, fx0 + 49, fy0 + 27, 6, 8, rgba(EYE_WHITE, 255));

    // База тактичної напівмаски-респіратора
    fill_rect(&mut img, fx0, fy0 + 39, 64, 25, rgba(STEEL_DARK, 255));
    fill_rect(&mut img, fx0 + 6, fy0 + 38, 52, 3, rgba(STEEL_MID, 255));
    fill_rect(&mut img, fx0 + 25, fy0 + 35, 14, 29, rgba(STEEL_MID, 255));
    fill_rect(&mut img, fx0 + 28, fy0 + 36, 8, 26, rgba(STEEL_LIGHT, 255));
    fill_rect(&mut img, fx0 + 31, fy0 + 42, 2, 18, rgba(STEEL_DARK, 255));
    fill_rect(&mut img, fx0 + 23, fy0 + 48, 2, 9, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, fx0 + 39, fy0 + 48, 2, 9, rgba(RUNE_GOLD, 255));
    for bx in [fx0 + 7, fx0 + 44] {
        fill_rect(&mut img, bx, fy0 + 46, 13, 14, rgba(STEEL_MID, 255));
        fill_rect(&mut img, bx + 2, fy0 + 48, 9, 10, rgba(STEEL_DARK, 255));
        fill_rect(&mut img, bx + 4, fy0 + 50, 5, 6, rgba(STEEL_LIGHT, 255));
    }

    // ───────────────────── 2. КАПЮШОН (УСІ СТОРОНИ + ГОФРОВАНА ПОТИЛИЦЯ + 3D РЕСПІРАТОР) ─────────────────────
    for rect in [[40, 0, 8, 8], [32, 8, 8, 8], [48, 8, 8, 8], [56, 8, 8, 8]] {
        fill_hood_cloth_uv(&mut img, rect);
    }
    // Передня кромка верхівки й боків капюшона
    fill_rect(&mut img, 32 * S, 8 * S, 16, 64, rgba(CAPE_LIGHT, 240));
    fill_rect(&mut img, 48 * S + 48, 8 * S, 16, 64, rgba(CAPE_LIGHT, 240));
    fill_rect(&mut img, 40 * S, 0, 64, 14, rgba(CAPE_LIGHT, 240));

    // Потилиця капюшона (2-й шар u=56..64, v=8..16 -> px 448..512, py 64..128) за заднім референсом!
    let hbx = 56 * S;
    let hby = 8 * S;
    // Центральний виступаючий вузол / складка на маківці ззаду
    fill_rect(&mut img, hbx + 24, hby, 16, 18, rgba(CAPE_LIGHT, 252));
    fill_rect(&mut img, hbx + 26, hby + 16, 12, 6, rgba(CAPE_FOLD, 252));
    // Горизонтальні драпіровані складки потилиці (як на фото ззаду!)
    for (fy, fh, col) in [
        (28, 6, CAPE_LIGHT),
        (34, 6, CAPE_MID),
        (40, 5, CAPE_FOLD),
        (45, 7, CAPE_MID),
        (52, 5, CAPE_LIGHT),
        (57, 7, CAPE_FOLD),
    ] {
        fill_rect(&mut img, hbx + 3, hby + fy, 58, fh, rgba(col, 252));
    }
    // Темні вертикальні складки по краях потилиці
    fill_rect(&mut img, hbx, hby + 10, 6, 54, rgba(CAPE_FOLD, 252));
    fill_rect(&mut img, hbx + 58, hby + 10, 6, 54, rgba(CAPE_FOLD, 252));

    // Лицьова грань 2-го шару голови (px 320..384, py 64..128) — Арочний капюшон + Респіратор
    let hx0 = 40 * S;
    let hy0 = 8 * S;
    fill_rect(&mut img, hx0, hy0, 64, 11, rgba(CAPE_MID, 255));
    fill_rect(&mut img, hx0 + 12, hy0, 40, 4, rgba(CAPE_LIGHT, 255));
    fill_rect(&mut img, hx0 + 6, hy0 + 8, 52, 4, rgba(CAPE_FOLD, 255));
    fill_rect(&mut img, hx0, hy0 + 11, 13, 10, rgba(CAPE_MID, 255));
    fill_rect(&mut img, hx0 + 51, hy0 + 11, 13, 10, rgba(CAPE_MID, 255));
    fill_rect(&mut img, hx0, hy0 + 21, 8, 43, rgba(CAPE_DARK, 255));
    fill_rect(&mut img, hx0 + 56, hy0 + 21, 8, 43, rgba(CAPE_DARK, 255));
    fill_rect(&mut img, hx0 + 8, hy0 + 21, 3, 21, rgba(CAPE_LIGHT, 235));
    fill_rect(&mut img, hx0 + 53, hy0 + 21, 3, 21, rgba(CAPE_LIGHT, 235));
    // 3D-маска-респіратор знизу
    fill_rect(&mut img, hx0 + 6, hy0 + 43, 18, 17, rgba(STEEL_MID, 252));
    fill_rect(&mut img, hx0 + 8, hy0 + 45, 14, 13, rgba(STEEL_DARK, 252));
    fill_rect(&mut img, hx0 + 11, hy0 + 48, 8, 7, rgba(STEEL_LIGHT, 252));
    fill_rect(&mut img, hx0 + 40, hy0 + 43, 18, 17, rgba(STEEL_MID, 252));
    fill_rect(&mut img, hx0 + 42, hy0 + 45, 14, 13, rgba(STEEL_DARK, 252));
    fill_rect(&mut img, hx0 + 45, hy0 + 48, 8, 7, rgba(STEEL_LIGHT, 252));
    fill_rect(&mut img, hx0 + 26, hy0 + 36, 12, 4, rgba(STEEL_MID, 252));
    fill_rect(&mut img, hx0 + 24, hy0 + 40, 16, 24, rgba(STEEL_MID, 252));
    fill_rect(&mut img, hx0 + 27, hy0 + 38, 10, 26, rgba(STEEL_LIGHT, 252));
    fill_rect(&mut img, hx0 + 30, hy0 + 42, 4, 20, rgba(STEEL_DARK, 255));
    fill_rect(&mut img, hx0 + 22, hy0 + 49, 2, 10, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, hx0 + 40, hy0 + 49, 2, 10, rgba(RUNE_GOLD, 255));

    // ───────────────────── 3. ТОРС: БРОНЯ, РЕАКТОР, X-УПРЯЖ, СПИНА ЗА РЕФЕРЕНСОМ ─────────────────────
    for rect in [
        [20, 16, 8, 4],
        [28, 16, 8, 4],
        [16, 20, 4, 12],
        [20, 20, 8, 12],
        [28, 20, 4, 12],
        [32, 20, 8, 12],
    ] {
        fill_fabric_uv(&mut img, rect, SUIT_DARK, SUIT_MID);
    }

    let tx0 = 20 * S;
    let ty0 = 20 * S;
    // Передня броня грудей
    fill_rect(&mut img, tx0 + 6, ty0 + 8, 52, 56, rgba(SUIT_MID, 255));
    fill_rect(&mut img, tx0 + 10, ty0 + 12, 44, 28, rgba(STEEL_DARK, 255));
    fill_rect(&mut img, tx0 + 14, ty0 + 44, 36, 22, rgba(SUIT_LIGHT, 255));
    fill_rect(&mut img, tx0 + 31, ty0 + 44, 2, 22, rgba(SUIT_DARK, 255));

    // Помаранчево-золоті арканні канали навколо переднього реактора
    fill_rect(&mut img, tx0 + 14, ty0 + 15, 36, 2, rgba(RUNE_OUTER, 255));
    fill_rect(&mut img, tx0 + 16, ty0 + 16, 32, 1, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, tx0 + 12, ty0 + 27, 40, 2, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, tx0 + 21, ty0 + 38, 22, 2, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, tx0 + 11, ty0 + 18, 2, 18, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, tx0 + 51, ty0 + 18, 2, 18, rgba(RUNE_GOLD, 255));

    // X-подібна упряж спереду
    for i in 0..48 {
        let p1x = tx0 + 6 + i;
        let p1y = ty0 + 6 + (i * 3) / 4;
        fill_rect(&mut img, p1x, p1y, 6, 5, rgba(LEATHER_MID, 255));
        fill_rect(&mut img, p1x, p1y, 6, 1, rgba(LEATHER_LIGHT, 255));

        let p2x = tx0 + 52 - i;
        let p2y = ty0 + 6 + (i * 3) / 4;
        fill_rect(&mut img, p2x, p2y, 6, 5, rgba(LEATHER_MID, 255));
        fill_rect(&mut img, p2x, p2y, 6, 1, rgba(LEATHER_LIGHT, 255));
    }
    for (bx, by) in [(18, 17), (41, 17), (18, 35), (41, 35)] {
        fill_rect(&mut img, tx0 + bx, ty0 + by, 6, 5, rgba(STEEL_HI, 255));
        fill_rect(&mut img, tx0 + bx + 2, ty0 + by + 1, 2, 3, rgba(STEEL_DARK, 255));
    }

    draw_chest_reactor(&mut img, tx0 + 32, ty0 + 28);

    // Подвійні підсумки на лівій лямці
    for (px_off, py_off) in [(42, 36), (50, 41)] {
        fill_rect(&mut img, tx0 + px_off, ty0 + py_off, 8, 10, rgba(LEATHER_MID, 255));
        fill_rect(&mut img, tx0 + px_off, ty0 + py_off, 8, 4, rgba(LEATHER_LIGHT, 255));
        fill_rect(&mut img, tx0 + px_off + 3, ty0 + py_off + 3, 2, 2, rgba(STEEL_HI, 255));
    }

    // ── СПИНА БАЗИ ТОРСУ (`bx0 = 32*S..40*S`) точно за заднім референсом! ──
    // При погляді ззаду: `x=0` зліва (лівий бік під мантією), `x=64` справа (права сторона в броні)!
    let bx0 = 32 * S;
    // Сегментована сталева бронеплита спини
    fill_rect(&mut img, bx0 + 8, ty0 + 10, 48, 54, rgba(SUIT_MID, 255));
    fill_rect(&mut img, bx0 + 16, ty0 + 14, 34, 28, rgba(STEEL_DARK, 255));
    fill_rect(&mut img, bx0 + 22, ty0 + 44, 24, 24, rgba(SUIT_LIGHT, 255));
    // Діагональні шкіряні ремені упряжі на спині (з правого верхнього плеча до середини й вбік)
    for i in 0..42 {
        // Верхній правий ремінь (від правого плеча x=54 до центру x=24)
        let r1x = bx0 + 54 - i;
        let r1y = ty0 + 6 + (i * 5) / 6;
        fill_rect(&mut img, r1x, r1y, 6, 5, rgba(LEATHER_MID, 255));
        fill_rect(&mut img, r1x, r1y, 6, 1, rgba(LEATHER_LIGHT, 255));
        // Зустрічний ремінь до правого боку
        if i < 28 {
            let r2x = bx0 + 28 + i;
            let r2y = ty0 + 24 + (i * 4) / 5;
            fill_rect(&mut img, r2x, r2y, 6, 4, rgba(LEATHER_DARK, 255));
        }
    }
    // Срібляста діагональна металева накладка й пряжка в центрі-справа лопатки + легка ціанова щілина
    fill_rect(&mut img, bx0 + 34, ty0 + 20, 12, 18, rgba(STEEL_MID, 255));
    fill_rect(&mut img, bx0 + 36, ty0 + 22, 8, 12, rgba(STEEL_LIGHT, 255));
    fill_rect(&mut img, bx0 + 32, ty0 + 36, 10, 6, rgba(CYAN_DEEP, 255));
    fill_rect(&mut img, bx0 + 34, ty0 + 38, 6, 2, rgba(CYAN_GLOW, 255));
    // Скошена срібляста пряжка під лопаткою
    fill_rect(&mut img, bx0 + 35, ty0 + 32, 7, 5, rgba(STEEL_HI, 255));
    fill_rect(&mut img, bx0 + 37, ty0 + 33, 3, 3, rgba(STEEL_DARK, 255));

    // Широкий тактичний пояс внизу торсу (y = 73..86) по всьому колу
    fill_rect(&mut img, 16 * S, ty0 + 73, 24 * S, 13, rgba(LEATHER_DARK, 255));
    fill_rect(&mut img, 16 * S, ty0 + 75, 24 * S, 9, rgba(LEATHER_MID, 255));
    // Передня пряжка й передні підсумки
    fill_rect(&mut img, tx0 + 25, ty0 + 73, 14, 13, rgba(STEEL_MID, 255));
    fill_rect(&mut img, tx0 + 27, ty0 + 75, 10, 9, rgba(STEEL_HI, 255));
    fill_rect(&mut img, tx0 + 30, ty0 + 77, 4, 5, rgba(STEEL_DARK, 255));
    for px_off in [7, 16, 41, 50] {
        fill_rect(&mut img, tx0 + px_off, ty0 + 71, 8, 14, rgba(LEATHER_MID, 255));
        fill_rect(&mut img, tx0 + px_off, ty0 + 71, 8, 5, rgba(LEATHER_LIGHT, 255));
        fill_rect(&mut img, tx0 + px_off + 3, ty0 + 75, 2, 2, rgba(STEEL_HI, 255));
    }

    // ЗАДНЯ ПРАВА СТОРОНА ПОЯСУ (за референсом): металевий циліндр із золотими кільцями + коричневий підсумок!
    fill_rect(&mut img, bx0 + 36, ty0 + 68, 9, 19, rgba(STEEL_MID, 255));
    fill_rect(&mut img, bx0 + 38, ty0 + 68, 5, 19, rgba(STEEL_HI, 255));
    fill_rect(&mut img, bx0 + 36, ty0 + 71, 9, 2, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, bx0 + 36, ty0 + 82, 9, 2, rgba(RUNE_GOLD, 255));
    // Коричневий підсумок правіше від циліндра (ближче до зовнішнього правого боку)
    fill_rect(&mut img, bx0 + 48, ty0 + 69, 12, 16, rgba(LEATHER_MID, 255));
    fill_rect(&mut img, bx0 + 48, ty0 + 69, 12, 5, rgba(LEATHER_LIGHT, 255));
    fill_rect(&mut img, bx0 + 53, ty0 + 74, 2, 3, rgba(STEEL_HI, 255));

    // ───────────────────── 4. 2-Й ШАР ТОРСУ: ШАРФ + НАПІВМАНТІЯ ЗАДНЬОГО РАКУРСУ ─────────────────────
    fill_fabric_uv(&mut img, [20, 32, 8, 4], CAPE_DARK, CAPE_MID);
    let ox0 = 20 * S;
    let oy0 = 36 * S;
    for y in 0i32..18 {
        for x in 0i32..64 {
            let dip = (x - 32).abs();
            if y < 6 || (y < 14 && dip > 14) || (x > 26 && y < 12 + (x - 26) / 3) {
                let fold = ((x + y) / 6) % 2 == 0;
                put(
                    &mut img,
                    ox0 + x,
                    oy0 + y,
                    rgba(if fold { CAPE_MID } else { CAPE_DARK }, 248),
                );
            }
        }
    }
    fill_rect(&mut img, ox0 + 10, oy0 + 7, 9, 9, rgba(STEEL_LIGHT, 255));
    fill_rect(&mut img, ox0 + 12, oy0 + 9, 5, 5, rgba(STEEL_DARK, 255));

    // Передня рунічна стрічка накидки
    for x in 24i32..64 {
        let edge_y = 6 + ((x - 24) * 18) / 40;
        for y in 0..=edge_y {
            let d = edge_y - y;
            let col = if d == 0 || d == 7 {
                RUNE_OUTER
            } else if d == 1 {
                RUNE_GOLD
            } else if (2..=6).contains(&d) {
                CAPE_FOLD
            } else {
                CAPE_MID
            };
            put(&mut img, ox0 + x, oy0 + y, rgba(col, 252));
        }
    }
    for (idx, x) in (27i32..60).step_by(5).enumerate() {
        let edge_y = 6 + ((x - 24) * 18) / 40;
        draw_crisp_rune(&mut img, ox0 + x, oy0 + edge_y - 6, idx);
    }

    // Лівий бік 2-го шару торсу (`u=28, v=36`, повністю вкритий мантією)
    fill_hood_cloth_uv(&mut img, [28, 36, 4, 12]);

    // СПИНА 2-ГО ШАРУ (`u=32..40, v=36..48`, `sox = 32*S, soy = 36*S`):
    // 1) Зверху — складчастий V-подібний комір капюшона на спині!
    // 2) Зліва — спадаюча діагональна накидка з золотою рунічною доріжкою, що залишає праву броню й пояс ВІДКРИТИМИ!
    let sox = 32 * S;
    let soy = 36 * S;
    for y in 0i32..96 {
        for x in 0i32..64 {
            // V-комір капюшона зверху спини (до центру x=34)
            let v_collar_h = 20 - (x - 32).abs() / 3;
            let in_collar = y < v_collar_h;
            // Діагональний лівий шлейф мантії на спині (з x=0..48 зверху до x=0..26 внизу — безшовний стик із ногою!)
            let mantle_limit = 48 - (y * 22) / 96;
            let in_mantle = x <= mantle_limit;

            if in_collar {
                let fold_shadow = y >= v_collar_h - 3 || (y == 7 && (14..50).contains(&x));
                let c = if fold_shadow {
                    CAPE_FOLD
                } else if y < 6 {
                    CAPE_LIGHT
                } else {
                    CAPE_MID
                };
                put(&mut img, sox + x, soy + y, rgba(c, 252));
            } else if in_mantle {
                let d = mantle_limit - x;
                // Безшовні вертикальні фалди мантії, що плавно переходять у ліву ногу
                let fold = match x % 14 {
                    0..=3 => CAPE_FOLD,
                    8..=11 => CAPE_MID,
                    _ => CAPE_DARK,
                };
                let c = if d == 0 || d == 7 {
                    RUNE_OUTER
                } else if d == 1 {
                    RUNE_GOLD
                } else if (2..=6).contains(&d) {
                    CAPE_FOLD
                } else {
                    fold
                };
                put(&mut img, sox + x, soy + y, rgba(c, 250));
            }
        }
    }
    // Золоті руни вздовж діагональної правої кромки накидки на спині
    for (idx, y) in (18i32..92).step_by(6).enumerate() {
        let mantle_limit = 48 - (y * 22) / 96;
        draw_crisp_rune(&mut img, sox + mantle_limit - 5, soy + y, idx);
    }

    // ───────────────────── 5. РУКИ (Права 40..56, 16..32; Ліва 32..48, 48..64) ─────────────────────
    draw_ref_arm(&mut img, 40, 16, 40, 32, false);
    draw_ref_arm(&mut img, 32, 48, 48, 48, true);

    // ───────────────────── 6. НОГИ (Права 0..16, 16..32; Ліва 16..32, 48..64) ─────────────────────
    draw_ref_leg(&mut img, 0, 16, 0, 32, false);
    draw_ref_leg(&mut img, 16, 48, 0, 48, true);

    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)
        .map_err(|e| CoreError::Internal(format!("PNG encode reference skin: {e}")))?;
    Ok(buf.into_inner())
}

/// Генерує окремий **256×128 HD-плащ «Арканна мантія EXM»** у точній відповідності до заднього референсу:
/// - Багатошарова димчасто-сливова тканина зі складками та легким візерунком тканини зверху;
/// - Горизонтальна верхня рунічна смуга;
/// - Права вертикальна декоративна золота рама з рунами та напівкруглим арканним компас-орнаментом внизу;
/// - Нижня золота рунічна кайма з фігурними бойовими вирізами/зубцями знизу (без зайвого синього герба по центру).
pub fn generate_cyber_mystic_cape_256() -> CoreResult<Vec<u8>> {
    let mut img = RgbaImage::from_pixel(256, 128, Rgba([0, 0, 0, 0]));

    // Верхній край (`1..11, 0..1` × 4 -> `4..44, 0..4`), нижній край (`44..84, 0..4`) і бічні торці (`0..4` та `44..48`)
    fill_rect(&mut img, 4, 0, 40, 4, rgba(CAPE_DARK, 255));
    fill_rect(&mut img, 44, 0, 40, 4, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, 0, 4, 4, 58, rgba(CAPE_FOLD, 255));
    fill_rect(&mut img, 44, 4, 4, 58, rgba(CAPE_FOLD, 255));
    fill_rect(&mut img, 0, 11, 4, 8, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, 44, 11, 4, 8, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, 0, 54, 4, 8, rgba(RUNE_GOLD, 255));
    fill_rect(&mut img, 44, 54, 4, 8, rgba(RUNE_GOLD, 255));

    // Передня (зовнішня, `ox = 4`) і внутрішня (`ox = 48`) поверхні плаща (`40×64` px)
    for ox in [4i32, 48] {
        for y in 0i32..64 {
            for x in 0i32..40 {
                // Фігурні нижні вирізи/зубці, як розвіваючийся рваний край мантії на референсі!
                let notch_left = y >= 59 && (4..=6).contains(&x);
                let notch_mid = y >= 61 && (17..=20).contains(&x);
                let corner_cut = y >= 56 && (x < (y - 56) / 2 || x >= 40 - (y - 56) / 2);
                if notch_left || notch_mid || corner_cut {
                    continue;
                }

                // Вертикальні складки тканини (3 драпіровані фалди без різкої шахівниці)
                let fold_wave = match x {
                    7..=10 | 19..=22 => CAPE_FOLD,
                    11..=16 | 23..=27 => CAPE_LIGHT,
                    _ => CAPE_MID,
                };
                let m_hash = ((x / 3).wrapping_mul(19) ^ (y / 4).wrapping_mul(11)) & 7;
                let textured = if y < 22 && m_hash == 0 {
                    CAPE_DARK
                } else {
                    fold_wave
                };

                // Рамки й подвійні золоті канти:
                // 1) Верхня плечова рунічна смуга (`y = 7..14`)
                // 2) Нижня подвійна рунічна кайма (`y = 50..58`)
                // 3) Права вертикальна рунічна стрічка (`x = 30..37`, лицево-права сторона при погляді ззаду!)
                let is_top_gold = y == 7 || y == 14;
                let is_bot_gold = y == 50 || y == 58;
                let is_right_gold = (x == 30 || x == 37) && (14..=58).contains(&y);
                let is_outer_dark = x == 0 || x == 39 || y == 0;

                let col = if is_outer_dark {
                    CAPE_FOLD
                } else if is_top_gold || is_bot_gold || is_right_gold {
                    RUNE_GOLD
                } else if (8..=13).contains(&y)
                    || (51..=57).contains(&y)
                    || ((31..=36).contains(&x) && (14..=58).contains(&y))
                {
                    CAPE_FOLD
                } else {
                    textured
                };

                put(&mut img, ox + x, 4 + y, rgba(col, 255));
            }
        }

        // Тонкий арканний компас / напівколо з променями зліва від правої рунічної стрічки (не заходить на раму!)
        let arc_cx = ox + 21;
        let arc_cy = 4 + 50;
        for dy in -8i32..=0 {
            for dx in -8i32..=8 {
                if arc_cx + dx >= ox + 30 {
                    continue;
                }
                let d2 = dx * dx + dy * dy;
                if (54..=68).contains(&d2) {
                    put(&mut img, arc_cx + dx, arc_cy + dy, rgba(RUNE_OUTER, 240));
                } else if (22..=28).contains(&d2) {
                    put(&mut img, arc_cx + dx, arc_cy + dy, rgba(RUNE_GOLD, 240));
                }
            }
        }
        for i in 1..=7 {
            if arc_cx + i < ox + 30 {
                put(&mut img, arc_cx + i, arc_cy - i, rgba(RUNE_OUTER, 215));
            }
            put(&mut img, arc_cx - i, arc_cy - i, rgba(RUNE_OUTER, 215));
            put(&mut img, arc_cx, arc_cy - i, rgba(RUNE_OUTER, 215));
        }

        // Витончені золоті руни по верхній, правій і нижній стрічках плаща
        for (idx, rx) in (4i32..36).step_by(5).enumerate() {
            draw_crisp_rune(&mut img, ox + rx, 4 + 9, idx);
            draw_crisp_rune(&mut img, ox + rx, 4 + 52, idx + 2);
        }
        for (idx, ry) in (17i32..49).step_by(6).enumerate() {
            draw_crisp_rune(&mut img, ox + 32, 4 + ry, idx + 1);
        }
    }

    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)
        .map_err(|e| CoreError::Internal(format!("PNG encode reference cape: {e}")))?;
    Ok(buf.into_inner())
}

fn rgba(rgb: [u8; 3], a: u8) -> Rgba<u8> {
    Rgba([rgb[0], rgb[1], rgb[2], a])
}

fn put(img: &mut RgbaImage, x: i32, y: i32, c: Rgba<u8>) {
    if x >= 0 && y >= 0 && x < img.width() as i32 && y < img.height() as i32 {
        img.put_pixel(x as u32, y as u32, c);
    }
}

fn fill_rect(img: &mut RgbaImage, x0: i32, y0: i32, w: i32, h: i32, c: Rgba<u8>) {
    for y in y0.max(0)..(y0 + h).min(img.height() as i32) {
        for x in x0.max(0)..(x0 + w).min(img.width() as i32) {
            img.put_pixel(x as u32, y as u32, c);
        }
    }
}

/// Заливає UV-зону матовою тактичною тканиною з делікатним затіненням країв.
fn fill_fabric_uv(img: &mut RgbaImage, rect: [i32; 4], c_dark: [u8; 3], c_mid: [u8; 3]) {
    let x0 = rect[0] * S;
    let y0 = rect[1] * S;
    let w = rect[2] * S;
    let h = rect[3] * S;
    for y in 0..h {
        for x in 0..w {
            let edge = x < 2 || x >= w - 2;
            let micro_weave = ((x * 3 + y * 5) % 11) == 0;
            let c = if edge {
                [
                    c_dark[0].saturating_sub(4),
                    c_dark[1].saturating_sub(4),
                    c_dark[2].saturating_sub(4),
                ]
            } else if micro_weave {
                [
                    ((c_dark[0] as u16 + c_mid[0] as u16) / 2) as u8,
                    ((c_dark[1] as u16 + c_mid[1] as u16) / 2) as u8,
                    ((c_dark[2] as u16 + c_mid[2] as u16) / 2) as u8,
                ]
            } else {
                c_dark
            };
            put(img, x0 + x, y0 + y, rgba(c, 255));
        }
    }
}

/// Тканина капюшона та мантії з органічними мозаїчними півтонами, як на задньому референсі.
fn fill_hood_cloth_uv(img: &mut RgbaImage, rect: [i32; 4]) {
    let x0 = rect[0] * S;
    let y0 = rect[1] * S;
    let w = rect[2] * S;
    let h = rect[3] * S;
    for y in 0..h {
        for x in 0..w {
            let bx = x / 6;
            let by = y / 6;
            let hval = (bx.wrapping_mul(37) ^ by.wrapping_mul(17) ^ (bx + by)) & 7;
            let c = if x < 2 || x >= w - 2 || y >= h - 2 {
                CAPE_FOLD
            } else if hval == 0 || hval == 5 {
                CAPE_LIGHT
            } else if hval == 2 || hval == 6 {
                CAPE_DARK
            } else {
                CAPE_MID
            };
            put(img, x0 + x, y0 + y, rgba(c, 255));
        }
    }
}

/// Тонка 3×4 скандинавсько-кібер руна.
fn draw_crisp_rune(img: &mut RgbaImage, x: i32, y: i32, idx: usize) {
    let g = rgba(RUNE_CORE, 255);
    let a = rgba(RUNE_GOLD, 255);
    match idx % 5 {
        0 => {
            put(img, x + 1, y + 2, g);
            put(img, x + 1, y + 3, a);
            put(img, x, y, a);
            put(img, x + 2, y, a);
            put(img, x, y + 1, g);
            put(img, x + 2, y + 1, g);
        }
        1 => {
            for dy in 0..4 {
                put(img, x, y + dy, g);
            }
            put(img, x + 1, y, a);
            put(img, x + 2, y + 1, a);
            put(img, x + 1, y + 2, g);
            put(img, x + 2, y + 3, a);
        }
        2 => {
            for dx in 0..3 {
                put(img, x + dx, y + 1, a);
            }
            for dy in 0..4 {
                put(img, x + 1, y + dy, g);
            }
        }
        3 => {
            for dy in 0..4 {
                put(img, x, y + dy, a);
                put(img, x + 2, y + dy, a);
            }
            put(img, x + 1, y + 1, g);
            put(img, x + 1, y + 2, a);
        }
        _ => {
            put(img, x + 1, y, g);
            put(img, x, y + 1, a);
            put(img, x + 2, y + 1, a);
            put(img, x + 1, y + 2, g);
            put(img, x, y + 3, a);
            put(img, x + 2, y + 3, a);
        }
    }
}

fn draw_chest_reactor(img: &mut RgbaImage, cx: i32, cy: i32) {
    for dy in -14i32..=14 {
        for dx in -14i32..=14 {
            let d2 = dx * dx + dy * dy;
            if d2 <= 196 {
                let c = if d2 <= 22 {
                    CYAN_CORE
                } else if d2 <= 58 {
                    CYAN_GLOW
                } else if d2 <= 82 {
                    CYAN_DEEP
                } else if d2 <= 125 {
                    STEEL_DARK
                } else if d2 <= 170 {
                    if (dx.abs() <= 2) || (dy.abs() <= 2) {
                        CYAN_GLOW
                    } else {
                        STEEL_LIGHT
                    }
                } else {
                    STEEL_MID
                };
                put(img, cx + dx, cy + dy, rgba(c, 255));
            }
        }
    }
}

/// Рука (`32×96` у `512×512`): броньовані наплічник і передпліччя спереду Й ззаду, ламана золота лінія та безпальчикові рукавиці.
fn draw_ref_arm(img: &mut RgbaImage, bu: i32, bv: i32, ou: i32, ov: i32, is_left: bool) {
    for [du, dv, w, h] in [
        [4, 0, 4, 4],
        [8, 0, 4, 4],
        [0, 4, 4, 12],
        [4, 4, 4, 12],
        [8, 4, 4, 12],
        [12, 4, 4, 12],
    ] {
        fill_fabric_uv(img, [bu + du, bv + dv, w, h], SUIT_DARK, SUIT_MID);
    }

    fill_rect(img, (bu + 8) * S, bv * S, 32, 32, rgba(SKIN_BASE, 255));

    for fx in [0, 4, 8, 12] {
        let bx = (bu + fx) * S;
        let by = (bv + 4) * S;
        fill_rect(img, bx + 4, by + 23, 24, 10, rgba(STEEL_DARK, 255));
        fill_rect(img, bx + 6, by + 23, 20, 2, rgba(STEEL_MID, 255));
        // Ламана золота доріжка (видно і на зовнішньому/задньому боці правої руки!)
        fill_rect(img, bx + 15, by + 18, 2, 10, rgba(RUNE_GOLD, 255));
        fill_rect(img, bx + 15, by + 28, 5, 2, rgba(RUNE_CORE, 255));
        fill_rect(img, bx + 18, by + 28, 2, 14, rgba(RUNE_GOLD, 255));
        // Безпальчикова рукавиця з відкритою шкірою по центру
        fill_rect(img, bx, by + 72, 32, 13, rgba(SUIT_DARK, 255));
        fill_rect(img, bx, by + 84, 32, 12, rgba(SUIT_DARK, 255));
        fill_rect(img, bx + 6, by + 85, 20, 11, rgba(SKIN_BASE, 255));
        fill_rect(img, bx + 6, by + 85, 20, 2, rgba(SKIN_SHADE, 255));
        for seam in [bx + 11, bx + 16, bx + 21] {
            fill_rect(img, seam, by + 88, 1, 8, rgba(SKIN_SHADE, 255));
        }
    }

    for fx in [0, 4, 8, 12] {
        let ox = (ou + fx) * S;
        let oy = (ov + 4) * S;
        if is_left {
            fill_rect(img, ox, oy, 32, 23, rgba(CAPE_MID, 252));
            fill_rect(img, ox, oy + 21, 32, 1, rgba(RUNE_GOLD, 255));
            fill_rect(img, ox, oy + 14, 32, 7, rgba(CAPE_FOLD, 252));
            for (idx, rx) in (2i32..29).step_by(5).enumerate() {
                draw_crisp_rune(img, ox + rx, oy + 16, idx + 1);
            }
        } else {
            // Права рука: трирівневий сталевий наплічник (чудово читається і спереду, і ззаду!)
            fill_rect(img, ox + 2, oy + 2, 28, 22, rgba(STEEL_MID, 255));
            fill_rect(img, ox + 4, oy + 4, 24, 15, rgba(STEEL_LIGHT, 255));
            fill_rect(img, ox + 6, oy + 11, 20, 7, rgba(STEEL_DARK, 255));
            fill_rect(img, ox + 12, oy + 20, 8, 2, rgba(RUNE_GOLD, 255));
        }

        // Об'ємний тактичний наруч на передпліччі + шкіряні ремінці
        fill_rect(img, ox + 3, oy + 43, 26, 29, rgba(STEEL_MID, 250));
        fill_rect(img, ox + 5, oy + 45, 22, 25, rgba(STEEL_DARK, 250));
        fill_rect(img, ox + 3, oy + 43, 26, 2, rgba(STEEL_HI, 255));
        fill_rect(img, ox, oy + 47, 32, 4, rgba(LEATHER_MID, 255));
        fill_rect(img, ox, oy + 63, 32, 4, rgba(LEATHER_MID, 255));
        fill_rect(img, ox + 15, oy + 49, 2, 14, rgba(RUNE_OUTER, 255));
        fill_rect(img, ox + 15, oy + 51, 2, 10, rgba(RUNE_CORE, 255));
    }
    let top_col = if is_left { CAPE_MID } else { STEEL_MID };
    fill_fabric_uv(img, [ou + 4, ov, 4, 4], top_col, STEEL_DARK);
}

/// Нога (`32×96` у `512×512`): перероблена задня деталізація (ремені з пряжками, п'яти чобіт, лівий шлейф з компасним півколом!).
fn draw_ref_leg(img: &mut RgbaImage, bu: i32, bv: i32, ou: i32, ov: i32, is_left: bool) {
    for [du, dv, w, h] in [
        [4, 0, 4, 4],
        [8, 0, 4, 4],
        [0, 4, 4, 12],
        [4, 4, 4, 12],
        [8, 4, 4, 12],
        [12, 4, 4, 12],
    ] {
        fill_fabric_uv(img, [bu + du, bv + dv, w, h], SUIT_DARK, SUIT_MID);
    }

    for fx in [0, 4, 8, 12] {
        let bx = (bu + fx) * S;
        let by = (bv + 4) * S;
        let is_front = fx == 4;
        let is_back = fx == 12;

        // Черевики (нижні 34 px: y = 62..96)
        fill_rect(img, bx, by + 62, 32, 34, rgba(LEATHER_DARK, 255));
        fill_rect(img, bx + 2, by + 62, 28, 6, rgba(LEATHER_MID, 255));
        fill_rect(img, bx + 2, by + 68, 28, 18, rgba(SUIT_MID, 255));
        fill_rect(img, bx, by + 87, 32, 9, rgba(SUIT_DARK, 255));
        fill_rect(img, bx, by + 87, 32, 2, rgba(STEEL_MID, 255));

        if is_front {
            for row in 0..3 {
                let ly = by + 70 + row * 5;
                for i in 0..8 {
                    put(img, bx + 12 + i, ly + i / 2, rgba(LEATHER_LIGHT, 255));
                    put(img, bx + 20 - i, ly + i / 2, rgba(LEATHER_LIGHT, 255));
                }
            }
        } else if is_back {
            // Задня частина чобота: посилена шкіряна п'ята й вертикальний шов
            fill_rect(img, bx + 6, by + 76, 20, 11, rgba(LEATHER_DARK, 255));
            fill_rect(img, bx + 14, by + 68, 4, 18, rgba(LEATHER_MID, 255));
        }
    }

    // 2-й шар ноги (`ou, ov`): наколінники, стегнова кобура + пряжки ззаду, шлейф мантії зліва!
    for fx in [0, 4, 8, 12] {
        let ox = (ou + fx) * S;
        let oy = (ov + 4) * S;
        let is_front = fx == 4;
        let is_back = fx == 12;

        if !is_left {
            // Права нога: стегнова кобура збоку + два ремінці з пряжками (видно і спереду, і ззаду!)
            fill_rect(img, ox, oy + 8, 32, 5, rgba(LEATHER_MID, 255));
            fill_rect(img, ox, oy + 23, 32, 4, rgba(LEATHER_MID, 255));
            fill_rect(img, ox, oy + 32, 32, 4, rgba(LEATHER_MID, 255));
            fill_rect(img, ox + 13, oy + 23, 6, 4, rgba(STEEL_HI, 255));
            fill_rect(img, ox + 13, oy + 32, 6, 4, rgba(STEEL_HI, 255));
            if fx == 0 || is_front {
                let hx = if is_front { ox + 1 } else { ox + 10 };
                fill_rect(img, hx, oy + 14, 10, 22, rgba(LEATHER_MID, 255));
                fill_rect(img, hx + 2, oy + 16, 6, 6, rgba(LEATHER_LIGHT, 255));
            } else if is_back {
                // Повноцінний косий 4px ремінь зверху до бічної кобури правої ноги
                for i in 0..24 {
                    fill_rect(img, ox + i, oy + 4 + i / 3, 2, 4, rgba(LEATHER_MID, 255));
                    put(img, ox + i, oy + 4 + i / 3, rgba(LEATHER_LIGHT, 255));
                }
                fill_rect(img, ox + 24, oy + 12, 8, 22, rgba(LEATHER_MID, 255));
            }
        } else {
            // Ліва нога: рунічний шлейф мантії збоку і ззаду (складки узгоджені зі спиною торсу!)
            fill_rect(img, ox, oy + 16, 24, 4, rgba(LEATHER_MID, 255));
            for y in 0i32..74 {
                for x in 0i32..32 {
                    let show = match fx {
                        4 => x >= 21 + y / 7 && y < 66,
                        8 => y < 72,
                        12 => x <= 26 - (y * 10) / 72 && y < 72,
                        _ => false,
                    };
                    if show {
                        let edge_front = fx == 4 && (x - (21 + y / 7)) <= 1;
                        let edge_side = fx == 8 && (y >= 69 || x <= 1 || x == 7);
                        let edge_back = fx == 12
                            && (((26 - (y * 10) / 72) - x) <= 1 || (68..=70).contains(&y) || x == 0);
                        let fold = match x % 14 {
                            0..=3 => CAPE_FOLD,
                            8..=11 => CAPE_MID,
                            _ => CAPE_DARK,
                        };
                        let c = if edge_front || edge_side || edge_back {
                            RUNE_GOLD
                        } else {
                            fold
                        };
                        put(img, ox + x, oy + y, rgba(c, 250));
                    }
                }
            }
            if fx == 8 {
                for (idx, ry) in (8i32..64).step_by(6).enumerate() {
                    draw_crisp_rune(img, ox + 3, oy + ry, idx);
                }
            }
            if is_back {
                for (idx, rx) in (2i32..16).step_by(5).enumerate() {
                    draw_crisp_rune(img, ox + rx, oy + 63, idx);
                }
            }
        }

        // Сталеві наколінники (лише спереду й на зовнішніх боках, ззаду залишаємо чисті згини колін)
        if is_front || fx == 0 || fx == 8 {
            fill_rect(img, ox + 6, oy + 42, 18, 16, rgba(STEEL_MID, 255));
            fill_rect(img, ox + 8, oy + 42, 14, 4, rgba(STEEL_HI, 255));
            fill_rect(img, ox + 8, oy + 46, 14, 10, rgba(STEEL_LIGHT, 255));
            fill_rect(img, ox + 10, oy + 48, 10, 6, rgba(STEEL_MID, 255));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_512x512_skin_and_256x128_cape() {
        let skin_png = generate_cyber_mystic_skin_512().expect("skin png");
        let skin_img = image::load_from_memory(&skin_png).expect("decode skin");
        assert_eq!(skin_img.width(), 512);
        assert_eq!(skin_img.height(), 512);

        let cape_png = generate_cyber_mystic_cape_256().expect("cape png");
        let cape_img = image::load_from_memory(&cape_png).expect("decode cape");
        assert_eq!(cape_img.width(), 256);
        assert_eq!(cape_img.height(), 128);

        let preview = crate::skins::render_body_preview_png(
            &skin_img.to_rgba8(),
            exm_core::model::SkinModel::Classic,
        )
        .expect("preview png");
        let prev_img = image::load_from_memory(&preview).expect("decode preview");
        assert_eq!(prev_img.width(), 128);
        assert_eq!(prev_img.height(), 256);

        let cape_prev = crate::skins::render_cape_preview_png(&cape_img.to_rgba8()).expect("cape preview");
        let cape_prev_img = image::load_from_memory(&cape_prev).expect("decode cape prev");
        assert_eq!(cape_prev_img.width(), 120);
        assert_eq!(cape_prev_img.height(), 192);
    }
}
