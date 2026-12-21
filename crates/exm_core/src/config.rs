//! Глобальна конфігурація лаунчера (`config.toml`) та build-time ключі інтеграцій.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::model::MemorySettings;

/// Повертає CurseForge API Key проєкту (з runtime env або вшитий при збірці).
pub fn builtin_curseforge_api_key() -> Option<String> {
    std::env::var("EXM_CF_API_KEY")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            option_env!("EXM_BUILD_CF_API_KEY")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
}

/// Профіль оптимізації Java (збирача сміття та пам'яті) під версію JVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JvmProfile {
    /// Автоматичний підбір під версію Java: ZGC + Compact Headers (Java 25), ZGC (Java 21–24), G1GC (Java 8–17).
    #[default]
    Auto,
    /// Мінімум фрізів: Generational ZGC + AlwaysPreTouch (Java 21+) або клієнтський G1GC.
    LowLatencyZgc,
    /// Економія пам'яті: клієнтський G1GC + Compact Object Headers на Java 25.
    BalancedG1,
    /// Без додаткових прапорців оптимізації (лише базовий обсяг пам'яті).
    Vanilla,
}

impl JvmProfile {
    pub const ALL: &'static [JvmProfile] = &[
        JvmProfile::Auto,
        JvmProfile::LowLatencyZgc,
        JvmProfile::BalancedG1,
        JvmProfile::Vanilla,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "Авто (рекомендовано)",
            Self::LowLatencyZgc => "Мінімум фрізів",
            Self::BalancedG1 => "Економія пам'яті",
            Self::Vanilla => "Стандартний",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Auto => "Автоматично підбирає найкращий режим пам'яті під версію Java (включно з економією RAM на Java 25).",
            Self::LowLatencyZgc => "Максимальна плавність кадрів без мікропауз на великих збірках (Java 21+).",
            Self::BalancedG1 => "Збалансоване споживання оперативної пам'яті з короткими паузами.",
            Self::Vanilla => "Без додаткових оптимізацій — лише стандартні параметри запуску.",
        }
    }
}

/// Глобальні налаштування застосунку.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalConfig {
    #[serde(default)]
    pub default_memory: MemorySettings,
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Стиль фону: `"artwork"` (атмосферні арт-фони тем) або `"gradient"` (безшовний градієнт).
    #[serde(default = "default_bg_style")]
    pub background_style: String,
    /// Увімкнути живі анімовані частинки поверх фону теми.
    #[serde(default = "default_true")]
    pub animated_wallpaper: bool,
    /// Закріпити ліву навігаційну панель у розширеному острівковому вигляді (#21).
    #[serde(default)]
    pub rail_pinned: bool,
    #[serde(default = "default_true")]
    pub interceptor_enabled: bool,
    #[serde(default)]
    pub watched_dirs: Vec<PathBuf>,
    /// Користувацькі шляхи до локальних виконуваних файлів `java`, додані вручну.
    #[serde(default)]
    pub custom_java_paths: Vec<PathBuf>,
    /// Застарілий опційний фолбек (не показується в UI; пріоритет у `builtin_curseforge_api_key()`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curseforge_api_key: Option<String>,
    /// Застарілий опційний фолбек (не показується в UI; пріоритет у `builtin_msa_client_id()`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msa_client_id: Option<String>,
    /// Запускати гру на дискретній GPU (Linux: `DRI_PRIME=1` / NVIDIA offload).
    #[serde(default)]
    pub prefer_discrete_gpu: bool,
    /// Згортати вікно лаунчера після старту гри.
    #[serde(default)]
    pub hide_on_launch: bool,
    /// Пасивно розблоковувати HD-скіни (до 512×512) у грі без сторонніх модів.
    #[serde(default = "default_true")]
    pub enable_hd_skins: bool,
    /// Профіль оптимізації JVM (GC / Compact Object Headers).
    #[serde(default)]
    pub jvm_profile: JvmProfile,
    /// Вимикати телеметрію та серверні обмеження Mojang при запуску.
    #[serde(default = "default_true")]
    pub disable_telemetry: bool,
    /// Нативний Wayland у Linux (якщо знайдено системний GLFW / SDL3).
    #[serde(default)]
    pub enable_wayland: bool,
    /// Запускати гру через Feral GameMode (`gamemoderun`) на Linux.
    #[serde(default)]
    pub enable_gamemode: bool,
    /// Показувати оверлей продуктивності MangoHud (системний або портативний) на Linux.
    #[serde(default)]
    pub enable_mangohud: bool,
    /// Показувати активну збірку Minecraft у статусі Discord (Rich Presence).
    #[serde(default = "default_true")]
    pub enable_discord_rpc: bool,
    /// Для нових збірок автоматично ставити українську мову (`lang:uk_ua`) в `options.txt`.
    #[serde(default = "default_true")]
    pub preset_ukrainian_lang: bool,
    /// Для нових збірок автоматично вимикати автострибок (`autoJump:false`).
    #[serde(default = "default_true")]
    pub preset_disable_auto_jump: bool,
    /// Для нових збірок автоматично вимикати фонову музику меню (`soundCategory_music:0.0`).
    #[serde(default)]
    pub preset_mute_music: bool,
    /// Автоматично розраховувати ОЗП для збірок на основі встановлених модів і RAM ПК.
    #[serde(default = "default_true")]
    pub auto_ram_enabled: bool,
    /// Режим слабкого ПК: вимикає анімації, арт-фони, обмежує потоки завантаження та згортає вікно у грі.
    #[serde(default)]
    pub low_spec_mode: bool,
    /// Автоматично перевіряти оновлення EXMLauncher на GitHub Releases при запуску.
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// Остання версія лаунчера, для якої користувач уже бачив вікно «Що нового» (#13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_version: Option<String>,
    /// Мова інтерфейсу (`"uk"`, `"en"`, …); `None` — автовизначення за системною локаллю (#14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Адреса сигнального/релей-сервера (Фаза 4).
    #[serde(default)]
    pub signaling_url: Option<String>,
    /// Максимум паралельних завантажень у `NetJob` (1..=32).
    #[serde(default = "default_max_downloads")]
    pub max_concurrent_downloads: usize,
}

fn default_theme() -> String {
    "graphite_aurora".to_owned()
}

fn default_bg_style() -> String {
    "artwork".to_owned()
}

fn default_true() -> bool {
    true
}

fn default_max_downloads() -> usize {
    24
}

impl GlobalConfig {
    /// Ефективний CurseForge API Key: спершу вшитий build-time / env, далі legacy-фолбек із `config.toml`.
    pub fn effective_curseforge_api_key(&self) -> Option<String> {
        builtin_curseforge_api_key().or_else(|| {
            self.curseforge_api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
    }
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            default_memory: MemorySettings::default(),
            theme: default_theme(),
            background_style: default_bg_style(),
            animated_wallpaper: true,
            rail_pinned: false,
            interceptor_enabled: true,
            watched_dirs: Vec::new(),
            custom_java_paths: Vec::new(),
            curseforge_api_key: None,
            msa_client_id: None,
            prefer_discrete_gpu: false,
            hide_on_launch: false,
            enable_hd_skins: true,
            jvm_profile: JvmProfile::Auto,
            disable_telemetry: true,
            enable_wayland: false,
            enable_gamemode: false,
            enable_mangohud: false,
            enable_discord_rpc: true,
            preset_ukrainian_lang: true,
            preset_disable_auto_jump: true,
            preset_mute_music: false,
            auto_ram_enabled: true,
            low_spec_mode: false,
            auto_check_updates: true,
            last_seen_version: None,
            language: None,
            signaling_url: None,
            max_concurrent_downloads: default_max_downloads(),
        }
    }
}

/// Завантажує `config.toml`; якщо файлу ще немає, повертає конфіг за замовчуванням.
pub async fn load_global_config(path: &Path) -> CoreResult<GlobalConfig> {
    match tokio::fs::read_to_string(path).await {
        Ok(raw) => Ok(toml::from_str(&raw)?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(GlobalConfig::default()),
        Err(err) => Err(CoreError::io(path, err)),
    }
}

/// Атомарно зберігає `config.toml`.
pub async fn save_global_config(path: &Path, config: &GlobalConfig) -> CoreResult<()> {
    crate::fs::atomic::write_toml(path, config).await
}
