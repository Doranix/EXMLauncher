//! Компоненти інстансу (Minecraft, LWJGL, лоадери) у форматі, сумісному з Prism `mmc-pack.json`.
//!
//! **Публічний контракт.** Поля названі в `camelCase`, щоб `components.json`
//! байт-у-байт відповідав схемі компонентів Prism (див. `PRISM_NOTES.md` §5).

use serde::{Deserialize, Serialize};

/// Добре відомі `uid` компонентів (Prism Meta v1).
pub mod uids {
    pub const MINECRAFT: &str = "net.minecraft";
    pub const LWJGL2: &str = "org.lwjgl";
    pub const LWJGL3: &str = "org.lwjgl3";
    pub const FORGE: &str = "net.minecraftforge";
    pub const NEOFORGE: &str = "net.neoforged";
    pub const FABRIC_LOADER: &str = "net.fabricmc.fabric-loader";
    pub const FABRIC_INTERMEDIARY: &str = "net.fabricmc.intermediary";
    pub const QUILT_LOADER: &str = "org.quiltmc.quilt-loader";
    pub const LITELOADER: &str = "com.mumfrey.liteloader";
}

/// Тип мод-лоадера.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoaderKind {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
    LiteLoader,
}

impl LoaderKind {
    /// `uid` компонента Prism, що відповідає лоадеру (`None` для Vanilla).
    pub fn component_uid(self) -> Option<&'static str> {
        match self {
            Self::Vanilla => None,
            Self::Fabric => Some(uids::FABRIC_LOADER),
            Self::Quilt => Some(uids::QUILT_LOADER),
            Self::Forge => Some(uids::FORGE),
            Self::NeoForge => Some(uids::NEOFORGE),
            Self::LiteLoader => Some(uids::LITELOADER),
        }
    }

    /// Зворотне відображення `uid → LoaderKind`.
    pub fn from_component_uid(uid: &str) -> Option<Self> {
        match uid {
            uids::FABRIC_LOADER => Some(Self::Fabric),
            uids::QUILT_LOADER => Some(Self::Quilt),
            uids::FORGE => Some(Self::Forge),
            uids::NEOFORGE => Some(Self::NeoForge),
            uids::LITELOADER => Some(Self::LiteLoader),
            _ => None,
        }
    }

    /// Людська назва для UI.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
            Self::LiteLoader => "LiteLoader",
        }
    }
}

/// Вимога/конфлікт компонента (`cachedRequires` / `cachedConflicts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentRequirement {
    pub uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggests: Option<String>,
}

/// Один компонент інстансу (Minecraft, LWJGL, лоадер, intermediary, кастомний патч).
///
/// **Публічний контракт.** Порядок компонентів у [`ComponentList`] значущий
/// (резолв патчів зверху вниз).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentSpec {
    /// Обов'язковий ідентифікатор (`net.minecraft`, `net.fabricmc.fabric-loader`…).
    pub uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cached_requires: Vec<ComponentRequirement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cached_conflicts: Vec<ComponentRequirement>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cached_volatile: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dependency_only: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub important: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

impl ComponentSpec {
    /// Мінімальний компонент за `uid` і версією.
    pub fn new(uid: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            uid: uid.into(),
            version: Some(version.into()),
            cached_name: None,
            cached_version: None,
            cached_requires: Vec::new(),
            cached_conflicts: Vec::new(),
            cached_volatile: false,
            dependency_only: false,
            important: false,
            disabled: false,
        }
    }

    /// Компонент `net.minecraft` (позначається `important`).
    pub fn minecraft(version: impl Into<String>) -> Self {
        Self {
            important: true,
            ..Self::new(uids::MINECRAFT, version)
        }
    }

    /// Лоадер, якщо цей компонент ним є.
    pub fn loader_kind(&self) -> Option<LoaderKind> {
        LoaderKind::from_component_uid(&self.uid)
    }
}

/// Вміст `components.json` / Prism `mmc-pack.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentList {
    pub format_version: u32,
    pub components: Vec<ComponentSpec>,
}

impl Default for ComponentList {
    fn default() -> Self {
        Self {
            format_version: 1,
            components: Vec::new(),
        }
    }
}

impl ComponentList {
    /// Версія Minecraft (компонент `net.minecraft`).
    pub fn minecraft_version(&self) -> Option<&str> {
        self.components
            .iter()
            .find(|c| c.uid == uids::MINECRAFT)
            .and_then(|c| c.version.as_deref())
    }

    /// Перший увімкнений лоадер і його версія.
    pub fn loader(&self) -> Option<(LoaderKind, &str)> {
        self.components.iter().filter(|c| !c.disabled).find_map(|c| {
            c.loader_kind()
                .map(|k| (k, c.version.as_deref().unwrap_or_default()))
        })
    }

    /// Резолв залежностей компонентів (LWJGL, intermediary) за метаданими.
    pub async fn resolve_dependencies(&mut self) -> crate::CoreResult<()> {
        todo!("Фаза 1.4: доповнити dependencyOnly-компоненти за cachedRequires із meta/")
    }
}
