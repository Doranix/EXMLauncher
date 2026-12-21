# EXMLauncher

Сучасний нативний лаунчер Minecraft, написаний на **Rust** (Iced 0.14 + Tokio) з акцентом на швидкість, автономність, HD-скіни та зручну роботу з модами.

## Основні можливості

- **Чистий Rust + Iced UI:** 6 сюжетних тем з анімованими шпалерами, автоматичною паузою рендера під час гри/неактивності та **Режимом слабкого ПК**.
- **Вбудована підтримка HD-скінів і плащів (до 512×512):**
  - 3D-переглядач скіна і плаща, локальний Гардероб, онлайн-пошук скінів (Mojang, Ely.by, MineSkin, LittleSkin HD).
  - Локальний Yggdrasil-сервер скінів із криптографічним підписом `SHA1withRSA` і підтримкою Minecraft 26.x.
  - Вбудований zero-dependency Java-агент (`exm-hdskins-agent.jar`), який пасивно знімає ліміт `64×64` у грі без сторонніх модів.
- **Менеджер модів і локальна мод-база (`ContentStore`):**
  - Пошук та встановлення з **Modrinth** і **CurseForge** із резолвінгом залежностей та дедуплікацією файлів (hardlink).
  - Імпорт/експорт `.mrpack`, імпорт збірок Prism/MultiMC, Packwiz URL, Drag-and-Drop і Smart Download Watcher.
  - **1-клік «Оптимізувати FPS»** — безконфліктна слотова матриця оптимізаторів (*Sodium / Embeddium, Lithium / Radium, Starlight, FerriteCore, ModernFix, ImmediatelyFast, Entity/More Culling, BadOptimizations, Dynamic FPS*) під конкретну версію MC і лоадер.
- **Розумний запуск і системні інтеграції:**
  - **Авто-підбір ОЗП** під кожну збірку з урахуванням модів, лоадера й обов'язковим резервом ≥ 25% RAM для ОС.
  - **Адаптивні JVM-профілі** (Java 25 Compact Object Headers + Generational ZGC / G1GC), захист від Log4Shell та вимкнення телеметрії.
  - Динамічний **Java Manager** (Adoptium API v3, включно з Java 25+).
  - Linux-інтеграції: **нативний Wayland**, **GameMode** (встановлення в 1 клік), **MangoHud** (портативне завантаження з GitHub Releases без `sudo`).
  - Нативний **Discord Rich Presence** (IPC без зовнішніх залежностей) і стартовий пресет `options.txt` для нових збірок.
- **Автооновлення через GitHub Releases:**
  - Перевірка нових версій при запуску, перевірка `SHA-256` та атомарна заміна бінарника без жодного втручання у встановлені збірки, моди, скіни й конфіги.

## Архітектура

Проєкт побудований як Cargo Workspace із 4 крейтів:

- `crates/exm_core` — фундаментальне ядро (доменні моделі, контракт `CoreCommand`/`CoreEvent`, порти, ФС, інстанси, хешування, NBT, аналіз крашів).
- `crates/exm_net` — мережевий шар (HTTP `NetJob`, автооновлення, `mclo.gs`, Ed25519 ідентичність, глобальний `iroh` P2P/Relay, тунелі та генератор `sync-manifest.json`).
- `crates/exm_catalog` — платформи контенту (Modrinth / CurseForge / FTB / Packwiz, `ContentStore`, модпаки, перехоплювач завантажень, оптимізатор FPS та `Mod Sync`).
- `crates/exm_runtime` — виконавчий рантайм (актор `CoreBootstrap` + Composition Root, запуск Minecraft, Java Manager, лоадери, Mojang Meta, автентифікація, скіни, інструменти OS, Discord RPC, виділені сервери).
- `crates/exm_ui` — графічна оболонка на Iced 0.14 (`exmlauncher`).

## Збірка з вихідного коду

Потрібен Rust `1.88+` (edition 2024):

```bash
# Збірка оптимізованої release-версії
cargo build --release --bin exmlauncher

# Запуск тестів усього workspace
cargo test --workspace
```

*(Опційно)* Для вбудованого ключа CurseForge перед збіркою можна задати змінну `EXM_CF_API_KEY` або додати її в локальний `.env`.

### Встановлення на Linux

```bash
install -Dm755 target/release/exmlauncher ~/.local/bin/exmlauncher
install -Dm644 crates/exm_ui/assets/exmlauncher.png ~/.local/share/icons/hicolor/256x256/apps/exmlauncher.png
install -Dm644 crates/exm_ui/assets/exmlauncher.desktop ~/.local/share/applications/exmlauncher.desktop
```

## Випуск нової версії (GitHub Releases)

Пуш тегу формату `v*` (наприклад, `git tag v0.2.0 && git push origin v0.2.0`) автоматично запускає GitHub Actions workflow `.github/workflows/release.yml`, який збирає архіви для Linux та Windows, генерує `SHA256SUMS.txt` і публікує реліз — після чого встановлені клієнти EXMLauncher самі запропонують оновитися.

## Ліцензія

[MIT](LICENSE)
