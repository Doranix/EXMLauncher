# STYLE_GUIDE — візуальна мова референсів для `launcher-ui` (Iced)

Джерела: `~/RustroverProjects/Journal-master` (`DESIGN_SPEC.md`, Iced 0.14), `~/RustroverProjects/filip_it_pc` (Dioxus, `assets/styling/*.css`), `~/.gemini/antigravity/scratch/project-manager` (`crates/pm_ui/src/design/{theme,ui_kit,fonts}.rs`, `view/modals.rs`, Iced).
Журнал і PM — одна дизайн-родина (Iced, градієнти, Reticle, безрамкове вікно); FilipIt-PC — веб-сайт, дає лише палітру/радіуси/шрифти.

## 1. Спільні принципи
- Безрамкове вікно + власна titlebar (40 px; кнопки 32×28; close-hover = error-колір). Мін. вікно 900×600, старт 1180×760.
- «Floating islands»: незалежні панелі з відступом 10 px від країв і 10 px між собою, крізь проміжки видно атмосферний фон.
- Поверхні не пласкі: діагональні градієнти 135°–165° + світлий верхній «bevel»-контур.
- Hover = `Reticle`: 4 кутові дужки 9×1.5 px кольором акценту (без зсуву макету).
- Без чистого `#FFFFFF` у темах Journal (теплі/туманні відтінки).
- Модалки/меню — через `iced::widget::stack` на корені; клік по backdrop або Esc закриває; скролбар `width(6).scroller_width(5)`, `spacing(6)`.
- Toast: правий нижній кут, авто-зникнення 4 с, pill/radius 10, padding [9,14].

## 2. Шрифти
| Проєкт | Шрифти |
| --- | --- |
| Journal | `Lora` (Regular/SemiBold/Bold/Italic) — єдиний, вшитий, кирилиця OK |
| PM | `Manrope` (UI), `Fira Code` (mono); вибір шрифту в налаштуваннях |
| FilipIt | display `Chakra Petch`, UI `Plus Jakarta Sans`, mono `JetBrains Mono`, brand `Caveat`, slogan `Architects Daughter` |

Рекомендація для лаунчера: UI = Manrope (або Plus Jakarta Sans), логи/консоль = Fira Code / JetBrains Mono; Lora лише для акцентних заголовків.
Шкала (Journal): заголовок екрана 28, модалки 18–19, основний 13–14 (UI) / 17 (читання, lh 1.65), мітки/бейджі 11–12.

## 3. Палітри (HEX)
### 3.1 Journal — 4 теми (`ThemePalette`)
| Токен | Ніч (dark, default) | Вечір (dark) | День (light, фрагмент) |
| --- | --- | --- | --- |
| canvas | `#040912`→`#081526`→`#0E233A` | `#091326`→`#131E3E`→`#241333` | `#E9EEF2`→`#DDE4EA`→`#E8E5DC` (острівці) |
| island | `#102134`→`#091524` | `#132242`→`#171633` | `#EEF2F5`→`#E3E8ED` |
| card / selected | `#12263D`→`#0D1C2E` / `#1E3E61`→`#152E4A`→`#1C3754` | `#182E57`→`#1B2447`→`#241B40` / `#27487D`→`#243366`→`#3B2559` | `#EFF2F5`→`#E4E9EE` / `#EFE9D7`→`#CFDCE6` |
| input | `#0A1726` | `#0F1C37` | `#EEF2F5` |
| accent | `#9AD4E6`→`#4E93B5`→`#2D6B8E`; solid `#7DC0DB` | `#F4BE64`→`#DB7A3E`→`#428BB8`; solid `#F0B65B` | `#5F8AA8`→`#446D8A`→`#B58F4B`; solid `#4A7491` |
| text 1 / 2 / inverse | `#EDF4FA` / `#94AFC7` / `#06121F` | `#F3F6FB` / `#A1B2CC` / `#0C1324` | `#1E2934` / `#526271` / `#F6F9FB` |
| border | `#94BDDB` α .16/.28; bevel `#DAECF8` α .42 | `#82A8DC` α .18/.32; bevel `#BAD6F5` | `#4A6075` α .18/.32 |
| success / warn / error | `#4DAEA0` / `#D6A654` / `#D45A68` | `#4CAEC9` / `#EDBA52` / `#C95274` | `#488C6F` / `#BA8733` / `#B34651` |

Ще дві теми (Ранок, День) — сині/кремові світлі; акцент `#5F8AA8`/`#4A7491`.

### 3.2 Project-Manager (`CodexPalette`, темна «золото на графіті»)
- Фон: surface `#13161E`→`#0E1016`; modal `#181B25`→`#10121A`; card `#171A24`→`#12151D`; input `#0B0D13`; option `#131620`; canvas `#262118`→`#1B1A1C`→`#181C26`.
- Кнопки: base `#1E222E`→`#151822`; hover `#2E2A20`→`#1E2330`; active `#0E1016`→`#181C26`.
- Primary (золото): `#F2CA6B`→`#D9A243`→`#B87E2A`; gold `#E6B655`, gold_soft `#E6B655` α .14.
- Success-градієнт: `#52DDA0`→`#2FB57D`→`#208C62`; emerald `#3CD191`, amber `#E09B4B`, crimson `#DE5B66`.
- Текст: `#F0EEE9` / secondary `#9CA3B4` / dim `#636A7B` / inverse `#0D0E12`.
- Рамки: subtle `#9BA6BE` α .14; main α .25; gold `#E6B655` α .58; bevel `#F2D492` α .45. Тінь `#020306` α .55.
- Scrollbar: hover `#D8B168` α .72, idle `#9A9EB5` α .24.

### 3.3 FilipIt-PC (темно-синя, веб)
- Основа: `#0E1726`, `#1A2F55`/`#1A2F50`, `#12233D`, `#0B1322`, `#1E3554`, `#2D4E7D`.
- Кнопка primary: `#3E6496`→`#2E4E78`, hover `#4B79B5`/`#4471AE`; outline `#6C8FB8`.
- Акцент: `#72A4E8`, світліший `#8CC0FF`, `#93C5FD`, `#60A5FA`; золотий `#EAD9AA` (hl), крем `#FBF8F1`/`#EFE9DC`.
- Текст: `#E2ECF8`, `#C2D4EC`, `#B4CBE5`, `#8FAECF`.
- Статуси: ok `#38E57C`/`#22C55E`, warn `#FBBF24`/`#F59E0B`, error `#F87171`/`#EF4444`, info `#3B82F6`.

## 4. Радіуси
| Елемент | Journal | PM | FilipIt |
| --- | --- | --- | --- |
| Острівець / панель | 14 | 12 | 0.9–1 rem (≈14–16) |
| Модалка | 14 (island_alt) | 12 | 0.9–1 rem |
| Картка | 10 | 9–12 | 0.75–0.85 rem (12–14) |
| Кнопка / інпут | 8–10 | 8 | 0.55 rem (≈9) |
| Редактор | 11 | — | — |
| Pill/бейдж | 99 | 99 | 999px |
| Toast | — | 10 | 0.7 rem |
| Scrollbar | 3 | 5 | — |

**Для лаунчера:** острівець/модалка 14, картка 10–12, кнопка/інпут 8–9, pill 99.

## 5. Відступи та геометрія
- Shell padding 10; spacing між острівцями 10; titlebar 40; sidebar **304**; ширина колонки контенту 640–680 (Journal), контейнер 1120 (FilipIt).
- Внутрішні: картка padding 12–20 (PM `card(pad)`), модалка padding 20 + spacing 12, секції spacing 8, рядки 6, toast [9,14].
- Ширини PM: меню 255, мала модалка ~400–560, списки scroll 160–175 висоти.
- Сітка FilipIt: gap 0.75 / 1 / 1.25 / 1.5 rem; padding кнопки 0.65×1.35 rem; картки 1.15–1.75 rem.
- Тіні: острівець offset (0,5) blur 16; модалка/popup (0,10) blur 26–28; Filip: `0 10px 26px rgba(0,0,0,.28)`; кнопка hover-glow `0 6px 18px rgba(114,164,232,.35)`; focus ring `0 0 0 3px rgba(114,164,232,.2)`.

## 6. Компоненти
- **Кнопки (PM `ui_kit`):** `primary_btn` (золотий градієнт, txt_inverse), `secondary_btn` (btn_base, border_main), `ghost_btn` (прозора, hover — btn_hover), `danger_btn` (crimson), `pill_btn` (радіус 99, фільтри/теги). Стани: base → hover (світліший градієнт + Reticle/glow) → active (темніший, інвертований градієнт). Радіус 8, padding ~[8,16].
- **Картки:** градієнт `bg_card` 145°, рамка `border_subtle`, bevel зверху; вибрана — яскравіший градієнт + `border_gold`/accent-рамка. Hover — Reticle. Картка інстансу лаунчера → за зразком Journal «card/selected».
- **Інпути:** фон `bg_input` (найтемніший), радіус 8–9, рамка border_main, на фокусі — акцентна рамка/ring.
- **Бейджі/чіпи статусу:** pill, 11–12 px, фон = колір статусу α .14, текст = колір статусу.
- **Модалки (PM `modal_overlay`):** backdrop α ≈ .45 (`#0B0D13`), центрована картка `bg_modal`, padding 20, заголовок (`modal_header`: назва + Space(Fill) + кнопка закриття ✕), тіло spacing 12, футер — кнопки праворуч (Скасувати ghost/secondary, Підтвердити primary). Тінь (0,10) blur 28. Esc/клік поза — закрити.
- **Меню/дропдауни:** оверлей-стек, ширина ~255, padding 6, spacing 2, пункти radius 8.
- **Прогрес/задачі:** тонкий бар pill-радіусу, акцентний градієнт; статуси success/warn/error.

## 7. Компоновка екранів
- **Journal:** titlebar-island зверху → ліворуч sidebar 304 (список записів/пошук, картки) → праворуч головна робоча область (читання/редагування, центрована колонка). Налаштування/імпорт — модалки.
- **PM:** titlebar з меню застосунку → основне полотно (простір/дерево/«бульбашки») + бічні панелі; усе керування через модалки (`profiles`, `settings`, `rename`…); toast знизу справа.
- **FilipIt-PC:** верхня sticky-шапка (бренд Caveat, навігація `Chakra Petch`, перемикач мови/логін), контент max-width 1120 з секціями-картками (home/electronics/gallery/sales/software), темний синій фон.

### Мапінг на лаунчер
| Екран | Патерн |
| --- | --- |
| Shell | titlebar-island 40 + sidebar 304 (інстанси/мод-база/друзі/налаштування) + main island |
| Полиця інстансів | сітка карток (selected-градієнт, Reticle hover, pill-бейджі лоадера/версії) |
| Консоль логів | mono (Fira Code), `bg_input`, рівні кольорами success/warn/error |
| Модалка перехоплення | `modal_overlay` + список сумісних інстансів + primary/secondary/ghost дії |
| Тема за замовчуванням | «Ніч» (Journal) як основа; золотий PM-акцент `#E6B655` — опційна друга тема |

> Примітка: значення радіусів/відступів PM взяті з `theme.rs`/`modals.rs` (grep), не з рендера; перевіряти за вихідниками при реалізації.
