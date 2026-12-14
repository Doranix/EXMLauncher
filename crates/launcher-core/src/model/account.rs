//! Профілі акаунтів (MSA, офлайн, authlib-injector / Ely.by).

use std::fmt;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::ids::AccountId;
use super::skin::SkinModel;

/// Збережений акаунт — запис у `accounts.json`.
///
/// **Публічний контракт.** Секрети (токени MSA / authlib) сюди **не** потрапляють:
/// вони живуть у системному сховищі ключів (див. [`crate::auth::store`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub id: AccountId,
    pub kind: AccountKind,
    /// Ігровий нік.
    pub username: String,
    /// UUID гравця (для офлайну — `UUID v3("OfflinePlayer:" + name)`).
    pub player_uuid: Uuid,
    #[serde(default)]
    pub skin_url: Option<String>,
    /// ID обраного скіна з локального Гардероба (`skins/`).
    #[serde(default)]
    pub skin_id: Option<String>,
    /// Модель рук обраного скіна (Classic / Slim).
    #[serde(default)]
    pub skin_model: SkinModel,
    /// ID обраного плаща з локального Гардероба (`capes/`).
    #[serde(default)]
    pub cape_id: Option<String>,
    /// Локальний шлях до PNG-аватара голови (для верхньої панелі).
    #[serde(default)]
    pub avatar_path: Option<PathBuf>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub last_used: Option<DateTime<Utc>>,
}

/// Тип акаунта.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AccountKind {
    /// Офлайн-профіль — доступний без ліцензії, дефолт для MVP.
    Offline,
    /// Microsoft (MSA → XBL → XSTS → Minecraft Services).
    Microsoft {
        #[serde(default)]
        xuid: Option<String>,
        #[serde(default)]
        token_expires_at: Option<DateTime<Utc>>,
    },
    /// Кастомний Yggdrasil-сервер через `authlib-injector` (напр. Ely.by).
    AuthlibInjector {
        server_url: String,
        server_name: String,
    },
}

/// Секретний рядок, що не друкується в логах.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    /// Явний доступ до секрету (лише в місцях, де він справді потрібен).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(***)")
    }
}

/// Готова до запуску сесія (живе лише в пам'яті, не серіалізується).
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub account_id: AccountId,
    pub username: String,
    pub player_uuid: Uuid,
    pub access_token: SecretString,
    /// `msa` / `legacy` / `mojang` — значення `--userType`.
    pub user_type: &'static str,
    pub xuid: Option<String>,
    /// Додаткові JVM-аргументи (напр. `-javaagent:authlib-injector.jar=<url>`).
    pub extra_jvm_args: Vec<String>,
}
