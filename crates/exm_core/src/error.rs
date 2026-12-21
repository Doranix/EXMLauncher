//! Єдиний тип помилок ядра та стабільні коди помилок для UI.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Результат будь-якої операції ядра.
pub type CoreResult<T> = Result<T, CoreError>;

/// Стабільний машинозчитуваний код помилки.
///
/// **Публічний контракт:** передається в UI через
/// [`CoreEvent::ErrorOccurred`](crate::CoreEvent::ErrorOccurred). Нові варіанти
/// додавати можна (enum `#[non_exhaustive]`), перейменовувати/видаляти — ні.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorCode {
    /// Гілка ще не реалізована (заглушка `todo!()` у каркасі).
    NotImplemented,
    /// Потрібна підсистема (порт) не підключена до рантайму.
    ServiceUnavailable,
    Io,
    Network,
    /// HTTP 404 — не ретраїмо (див. NetJob, Фаза 1).
    NotFound,
    Timeout,
    HashMismatch,
    PathTraversal,
    InvalidConfig,
    InvalidManifest,
    InstanceNotFound,
    AccountNotFound,
    AuthFailed,
    /// Microsoft/Mojang відхилили Client ID (HTTP 403 на `login_with_xbox`).
    AuthClientNotApproved,
    JavaNotFound,
    LaunchFailed,
    /// CurseForge вимагає API-ключ (з 16.07.2026 навіть для CDN).
    MissingApiKey,
    SyncConflict,
    TunnelFailed,
    ServerFailed,
    Cancelled,
    Internal,
}

/// Помилка ядра. Внутрішній тип; у UI потрапляє лише `code + message + hint`.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("не реалізовано: {0}")]
    NotImplemented(&'static str),

    #[error("підсистема `{0}` не підключена")]
    ServiceUnavailable(&'static str),

    #[error("помилка вводу-виводу ({path:?}): {source}")]
    Io {
        path: Option<PathBuf>,
        #[source]
        source: std::io::Error,
    },

    #[error("мережева помилка: {0}")]
    Network(#[from] reqwest::Error),

    #[error("ресурс не знайдено: {0}")]
    NotFound(String),

    #[error("перевищено таймаут: {0}")]
    Timeout(String),

    #[error("невідповідність хешу для {path:?}: очікувано {expected}, отримано {actual}")]
    HashMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("спроба виходу за межі каталогу: {0:?}")]
    PathTraversal(PathBuf),

    #[error("некоректний конфіг: {0}")]
    InvalidConfig(String),

    #[error("некоректний маніфест: {0}")]
    InvalidManifest(String),

    #[error("інстанс не знайдено: {0}")]
    InstanceNotFound(String),

    #[error("акаунт не знайдено: {0}")]
    AccountNotFound(String),

    #[error("помилка автентифікації: {0}")]
    AuthFailed(String),

    #[error("Client ID не схвалено Mojang (HTTP 403)")]
    AuthClientNotApproved,

    #[error("не знайдено Java {0}")]
    JavaNotFound(String),

    #[error("не вдалося запустити гру: {0}")]
    LaunchFailed(String),

    #[error("відсутній API-ключ: {0}")]
    MissingApiKey(&'static str),

    #[error("конфлікт синхронізації: {0}")]
    SyncConflict(String),

    #[error("помилка тунелю: {0}")]
    TunnelFailed(String),

    #[error("помилка сервера: {0}")]
    ServerFailed(String),

    #[error("скасовано")]
    Cancelled,

    #[error("серіалізація JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("десеріалізація TOML: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("серіалізація TOML: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("внутрішня помилка: {0}")]
    Internal(String),
}

impl CoreError {
    /// Обгортка для `std::io::Error` із прив'язкою до шляху.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: Some(path.into()),
            source,
        }
    }

    /// Стабільний код для UI.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::NotImplemented(_) => ErrorCode::NotImplemented,
            Self::ServiceUnavailable(_) => ErrorCode::ServiceUnavailable,
            Self::Io { .. } => ErrorCode::Io,
            Self::Network(_) => ErrorCode::Network,
            Self::NotFound(_) => ErrorCode::NotFound,
            Self::Timeout(_) => ErrorCode::Timeout,
            Self::HashMismatch { .. } => ErrorCode::HashMismatch,
            Self::PathTraversal(_) => ErrorCode::PathTraversal,
            Self::InvalidConfig(_) | Self::TomlDe(_) | Self::TomlSer(_) => ErrorCode::InvalidConfig,
            Self::InvalidManifest(_) | Self::Json(_) => ErrorCode::InvalidManifest,
            Self::InstanceNotFound(_) => ErrorCode::InstanceNotFound,
            Self::AccountNotFound(_) => ErrorCode::AccountNotFound,
            Self::AuthFailed(_) => ErrorCode::AuthFailed,
            Self::AuthClientNotApproved => ErrorCode::AuthClientNotApproved,
            Self::JavaNotFound(_) => ErrorCode::JavaNotFound,
            Self::LaunchFailed(_) => ErrorCode::LaunchFailed,
            Self::MissingApiKey(_) => ErrorCode::MissingApiKey,
            Self::SyncConflict(_) => ErrorCode::SyncConflict,
            Self::TunnelFailed(_) => ErrorCode::TunnelFailed,
            Self::ServerFailed(_) => ErrorCode::ServerFailed,
            Self::Cancelled => ErrorCode::Cancelled,
            Self::Internal(_) => ErrorCode::Internal,
        }
    }

    /// Людська підказка, як виправити (показується в UI під повідомленням).
    pub fn recoverable_hint(&self) -> Option<String> {
        match self {
            Self::MissingApiKey(_) => Some(
                "У цій dev-збірці не вшито EXM_CF_API_KEY — використовуйте Modrinth або додайте ключ у .env (див. docs/CREDENTIALS_SETUP.md)".into(),
            ),
            Self::AuthClientNotApproved => Some(
                "Використайте офлайн-профіль або Ely.by, доки Client ID проєкту не схвалено Mojang"
                    .into(),
            ),
            Self::JavaNotFound(_) => {
                Some("Встановіть потрібну Java в один клік у Налаштуваннях → Середовища Java".into())
            }
            Self::Network(_) | Self::Timeout(_) => Some("Перевірте з'єднання та повторіть".into()),
            _ => None,
        }
    }
}
