//! Типізована система локалізації (`i18n`) для EXMLauncher (Ідея `#14`).
//!
//! Нуль runtime-падінь і нуль зайвих алокацій: усі рядки зберігаються в `&'static str`.
//! Режим мови береться з `GlobalConfig::language` (`None` — автовизначення за системною локаллю,
//! `Some("uk")` або `Some("en")` — явний вибір користувача).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Uk,
    En,
}

impl Lang {
    pub fn resolve(configured: Option<&str>) -> Self {
        match configured.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("uk") => Self::Uk,
            Some("en") => Self::En,
            _ => Self::detect_system(),
        }
    }

    pub fn detect_system() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var) {
                let low = val.trim().to_ascii_lowercase();
                if low.starts_with("en") {
                    return Self::En;
                }
                if low.starts_with("uk") {
                    return Self::Uk;
                }
            }
        }
        Self::Uk
    }

    pub fn texts(self) -> &'static Text {
        match self {
            Self::Uk => &TEXT_UK,
            Self::En => &TEXT_EN,
        }
    }
}

pub struct Text {
    // Навігація
    pub nav_home: &'static str,
    pub nav_catalog: &'static str,
    pub nav_servers: &'static str,
    pub nav_friends: &'static str,
    pub nav_mod_library: &'static str,
    pub nav_accounts: &'static str,
    pub nav_settings: &'static str,
    pub new_instance: &'static str,
    pub theme_prefix: &'static str,
    pub feedback_tooltip: &'static str,

    // Налаштування
    pub settings_title: &'static str,
    pub settings_data_dir: &'static str,
    pub settings_autosave: &'static str,
    pub appearance_title: &'static str,
    pub bg_style_label: &'static str,
    pub bg_artwork: &'static str,
    pub bg_gradient: &'static str,
    pub live_wallpaper_label: &'static str,
    pub lang_label: &'static str,
    pub lang_auto: &'static str,
    pub lang_uk: &'static str,
    pub lang_en: &'static str,
}

const TEXT_UK: Text = Text {
    nav_home: "Головна",
    nav_catalog: "Каталог модів",
    nav_servers: "Сервери",
    nav_friends: "Друзі та мережа",
    nav_mod_library: "Мод-база",
    nav_accounts: "Акаунти",
    nav_settings: "Налаштування",
    new_instance: "Новий інстанс",
    theme_prefix: "Тема",
    feedback_tooltip: "Зворотний зв'язок",

    settings_title: "Налаштування",
    settings_data_dir: "Каталог даних",
    settings_autosave: "Зберігається автоматично",
    appearance_title: "Оформлення та сюжетні теми (6 пресетів)",
    bg_style_label: "Стиль фону:",
    bg_artwork: "Арт-фон теми",
    bg_gradient: "Безшовний градієнт",
    live_wallpaper_label: "Живі шпалери:",
    lang_label: "Мова інтерфейсу:",
    lang_auto: "Авто",
    lang_uk: "Українська",
    lang_en: "English",
};

const TEXT_EN: Text = Text {
    nav_home: "Home",
    nav_catalog: "Mod Catalog",
    nav_servers: "Servers",
    nav_friends: "Friends & Network",
    nav_mod_library: "Mod Library",
    nav_accounts: "Accounts",
    nav_settings: "Settings",
    new_instance: "New Instance",
    theme_prefix: "Theme",
    feedback_tooltip: "Feedback",

    settings_title: "Settings",
    settings_data_dir: "Data directory",
    settings_autosave: "Saved automatically",
    appearance_title: "Appearance & Story Themes (6 presets)",
    bg_style_label: "Background:",
    bg_artwork: "Theme Artwork",
    bg_gradient: "Seamless Gradient",
    live_wallpaper_label: "Live Wallpaper:",
    lang_label: "Language:",
    lang_auto: "Auto",
    lang_uk: "Українська",
    lang_en: "English",
};
