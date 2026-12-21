//! Моделі Гардероба скінів і плащів (Classic/Slim, 64×64, 64×32, HD 128×128..512×512).

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Геометрія рук скіна Minecraft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkinModel {
    /// Класичний Steve (ширина рук 4 px).
    #[default]
    Classic,
    /// Тонкий Alex (ширина рук 3 px).
    Slim,
}

impl SkinModel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic (Steve)",
            Self::Slim => "Slim (Alex)",
        }
    }

    pub fn yggdrasil_model(self) -> &'static str {
        match self {
            Self::Classic => "default",
            Self::Slim => "slim",
        }
    }
}

/// Збережений скін у локальному Гардеробі (`skins/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub model: SkinModel,
    pub file_path: PathBuf,
    /// Згенерований 64×64 PNG-аватар голови (із накладеним 2-м шаром hat) для верхньої панелі й карток.
    pub avatar_path: PathBuf,
    /// Згенерований PNG-перегляд скіна в повний зріст спереду (із 2-м шаром).
    #[serde(default)]
    pub preview_path: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub is_hd: bool,
    #[serde(default)]
    pub source_label: String,
    pub created_at: DateTime<Utc>,
}

/// Збережений плащ (Cape) у локальному Гардеробі (`capes/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapeItem {
    pub id: String,
    pub name: String,
    pub file_path: PathBuf,
    #[serde(default)]
    pub preview_path: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub created_at: DateTime<Utc>,
}

/// Результат онлайн-пошуку скінів (за ніком гравця або за ключовим словом у каталозі).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnlineSkinHit {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub model: SkinModel,
    pub texture_url: String,
    #[serde(default)]
    pub preview_url: Option<String>,
    /// Локальний кеш повнозростового прев'ю PNG для відображення в картці.
    #[serde(default)]
    pub preview_path: Option<PathBuf>,
    /// Локальний кеш аватара голови PNG.
    #[serde(default)]
    pub avatar_path: Option<PathBuf>,
    /// Локальний кеш самої PNG-текстури (для миттєвої 3D-примірки без повторного скачування).
    #[serde(default)]
    pub cached_texture_path: Option<PathBuf>,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    pub source: String,
}

/// Повний стан локального Гардероба (скіни + плащі).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WardrobeState {
    #[serde(default)]
    pub skins: Vec<SkinItem>,
    #[serde(default)]
    pub capes: Vec<CapeItem>,
    /// Застарілий прапорець v1.
    #[serde(default)]
    pub signature_seeded: bool,
    /// Версія автоматично доданого фірмового пресету EXMLauncher (щоб оновлювати нові пресети 1 раз).
    #[serde(default)]
    pub signature_version: u32,
}
