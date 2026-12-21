//! Клієнт відправки фідбеку на універсальний Rust-сервер `feedback-hub` (#8).
//!
//! Особливості протоколу (v1):
//! - Повторно використовує [`redact_sensitive_log`] із `logs_upload` для цензури токенів, IP та шляхів.
//! - Повторно використовує Ed25519 [`LocalIdentity`] (`iroh::SecretKey`) із `identity` для
//!   справжнього криптографічного підпису кожної інсталяції (`X-Instance-Sig`).
//! - Опційно додає HMAC-SHA256 підпис продукту (`X-Product-Sig`) через `EXM_FEEDBACK_PRODUCT_KEY`
//!   (build-time у GitHub Actions або runtime) для відсіювання звичайних веб-ботів.
//! - Підтримує попередню реєстрацію інсталяції через `POST <base>/register`.
//! - Не хардкодить домен: адреса задається через `EXM_FEEDBACK_URL`.

use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use ring::hmac;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use exm_core::error::{CoreError, CoreResult};

use crate::identity::LocalIdentity;
use crate::logs_upload::redact_sensitive_log;

/// Змінна оточення з адресою ендпоінту прийому фідбеку (напр. `https://example.com/api/feedback`).
pub const FEEDBACK_URL_ENV: &str = "EXM_FEEDBACK_URL";

/// Опційний HMAC-SHA256 секрет продукту для заголовка `X-Product-Sig`.
pub const FEEDBACK_PRODUCT_KEY_ENV: &str = "EXM_FEEDBACK_PRODUCT_KEY";

/// Ідентифікатор застосунку в універсальному фідбек-сервері.
pub const FEEDBACK_APP_ID: &str = "exmlauncher";

/// Максимальна довжина теми (у символах).
pub const MAX_FEEDBACK_TOPIC_LEN: usize = 80;

/// Максимальна довжина тексту фідбеку (у символах).
pub const MAX_FEEDBACK_MESSAGE_LEN: usize = 4_000;

/// Мінімальна пауза між двома відправками фідбеку від одного клієнта.
pub const MIN_FEEDBACK_INTERVAL: Duration = Duration::from_secs(30);

/// Назви заголовків протоколу `feedback-hub` v1.
pub const HDR_APP: &str = "X-Feedback-App";
pub const HDR_INSTANCE: &str = "X-Feedback-Instance";
pub const HDR_TIMESTAMP: &str = "X-Feedback-Timestamp";
pub const HDR_NONCE: &str = "X-Feedback-Nonce";
pub const HDR_INSTANCE_SIG: &str = "X-Instance-Sig";
pub const HDR_PRODUCT_SIG: &str = "X-Product-Sig";

/// JSON-пейлоад реєстрації інсталяції клієнта (`POST <base>/register`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterInstancePayload {
    pub app: String,
    pub instance_id: String,
    /// 32-байтний Ed25519 публічний ключ у lowercase hex (64 символи).
    pub public_key: String,
    pub app_version: String,
    pub os: String,
    pub arch: String,
}

/// Відповідь сервера після реєстрації інсталяції.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterInstanceReceipt {
    pub instance_id: String,
    #[serde(default = "default_register_status")]
    pub status: String,
}

fn default_register_status() -> String {
    "registered".to_owned()
}

/// JSON-пейлоад, який надсилається через `POST <base>` у чергу `feedback-hub`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackPayload {
    #[serde(default = "default_app_id")]
    pub app: String,
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub topic: String,
    pub message: String,
}

fn default_app_id() -> String {
    FEEDBACK_APP_ID.to_owned()
}

/// Відповідь сервера після прийняття фідбеку.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackReceipt {
    pub id: String,
    #[serde(default = "default_receipt_status")]
    pub status: String,
}

fn default_receipt_status() -> String {
    "accepted".to_owned()
}

/// Підписані заголовки для запиту на `feedback-hub`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedFeedbackHeaders {
    pub app: String,
    pub instance_id: String,
    pub timestamp: i64,
    pub nonce: String,
    /// Hex-кодований 64-байтний Ed25519 підпис інсталяції (`X-Instance-Sig`).
    pub instance_sig_hex: String,
    /// Опційний hex-кодований 32-байтний HMAC-SHA256 підпис продукту (`X-Product-Sig`).
    pub product_sig_hex: Option<String>,
}

/// Простий локальний обмежувач частоти відправки фідбеку.
#[derive(Debug, Default)]
pub struct FeedbackRateLimiter {
    last_sent: Option<Instant>,
    min_interval: Duration,
}

impl FeedbackRateLimiter {
    pub fn new(min_interval: Duration) -> Self {
        Self {
            last_sent: None,
            min_interval,
        }
    }

    /// Повертає скільки секунд ще треба зачекати, або `None`, якщо відправка дозволена.
    pub fn retry_after(&self, now: Instant) -> Option<Duration> {
        let last = self.last_sent?;
        let elapsed = now.saturating_duration_since(last);
        if elapsed < self.min_interval {
            Some(self.min_interval - elapsed)
        } else {
            None
        }
    }

    /// Перевіряє ліміт і при успіху фіксує момент відправки.
    pub fn try_acquire(&mut self, now: Instant) -> CoreResult<()> {
        if let Some(wait) = self.retry_after(now) {
            let secs = wait.as_secs().max(1);
            return Err(CoreError::InvalidConfig(format!(
                "Зачекайте {secs} с перед повторною відправкою фідбеку."
            )));
        }
        self.last_sent = Some(now);
        Ok(())
    }
}

/// Стан сервісу фідбеку для UI та рантайму.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeedbackServiceStatus {
    /// `EXM_FEEDBACK_URL` не задано — сервіс поки не активний (UI показує неактивну позначку).
    Inactive,
    /// Ендпоінт налаштовано (готово до реєстрації інсталяції та відправки фідбеку).
    Configured { endpoint_url: String },
}

/// Повертає поточний стан сервісу фідбеку з урахуванням `EXM_FEEDBACK_URL`.
pub fn service_status() -> FeedbackServiceStatus {
    match resolve_feedback_url() {
        Some(url) if validate_feedback_url(&url).is_ok() => {
            FeedbackServiceStatus::Configured { endpoint_url: url }
        }
        _ => FeedbackServiceStatus::Inactive,
    }
}

/// Високорівнева клієнтська обгортка для `exm_runtime`:
/// тримає URL, опційний `product_key`, локальний rate-limiter і прапорець реєстрації інсталяції.
#[derive(Debug)]
pub struct FeedbackClient {
    endpoint_url: Option<String>,
    product_key: Option<String>,
    rate_limiter: FeedbackRateLimiter,
    registered: bool,
}

impl FeedbackClient {
    /// Створює клієнт із змінних оточення (`EXM_FEEDBACK_URL`, `EXM_FEEDBACK_PRODUCT_KEY`).
    pub fn from_env() -> Self {
        Self::new(resolve_feedback_url(), resolve_product_key())
    }

    pub fn new(endpoint_url: Option<String>, product_key: Option<String>) -> Self {
        let valid_url = endpoint_url.and_then(|u| validate_feedback_url(&u).ok());
        Self {
            endpoint_url: valid_url,
            product_key: product_key
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            rate_limiter: FeedbackRateLimiter::new(MIN_FEEDBACK_INTERVAL),
            registered: false,
        }
    }

    /// Поточний стан сервісу (`Inactive` або `Configured`).
    pub fn status(&self) -> FeedbackServiceStatus {
        match &self.endpoint_url {
            Some(url) => FeedbackServiceStatus::Configured {
                endpoint_url: url.clone(),
            },
            None => FeedbackServiceStatus::Inactive,
        }
    }

    /// Чи активний сервіс фідбеку.
    pub fn is_active(&self) -> bool {
        self.endpoint_url.is_some()
    }

    /// Автоматично реєструє інсталяцію (один раз за сесію) та надсилає очищений,
    /// підписаний фідбек на `feedback-hub`.
    pub async fn send(
        &mut self,
        client: &reqwest::Client,
        identity: &LocalIdentity,
        app_version: &str,
        topic: &str,
        message: &str,
    ) -> CoreResult<FeedbackReceipt> {
        let Some(ref url) = self.endpoint_url else {
            return Err(CoreError::InvalidConfig(
                "Сервіс фідбеку поки не активний.".into(),
            ));
        };

        let payload = build_feedback_payload(app_version, topic, message)?;
        let now = Instant::now();
        if let Some(wait) = self.rate_limiter.retry_after(now) {
            let secs = wait.as_secs().max(1);
            return Err(CoreError::InvalidConfig(format!(
                "Зачекайте {secs} с перед повторною відправкою фідбеку."
            )));
        }

        if !self.registered {
            register_feedback_instance(
                client,
                url,
                identity,
                self.product_key.as_deref(),
                app_version,
            )
            .await?;
            self.registered = true;
        }

        let receipt = submit_feedback(
            client,
            url,
            identity,
            self.product_key.as_deref(),
            &payload,
        )
        .await?;
        let _ = self.rate_limiter.try_acquire(Instant::now());
        Ok(receipt)
    }
}

/// Повертає URL ендпоінту фідбеку з runtime env або build-time `EXM_FEEDBACK_URL`.
pub fn resolve_feedback_url() -> Option<String> {
    std::env::var(FEEDBACK_URL_ENV)
        .ok()
        .or_else(|| option_env!("EXM_FEEDBACK_URL").map(str::to_owned))
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
}

/// Повертає опційний HMAC-секрет продукту з runtime env або build-time `EXM_FEEDBACK_PRODUCT_KEY`.
pub fn resolve_product_key() -> Option<String> {
    std::env::var(FEEDBACK_PRODUCT_KEY_ENV)
        .ok()
        .or_else(|| option_env!("EXM_FEEDBACK_PRODUCT_KEY").map(str::to_owned))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Перевіряє, чи безпечно надсилати фідбек на вказаний URL:
/// дозволено `https://` або локальний loopback (`http://127.0.0.1` / `http://localhost`).
pub fn validate_feedback_url(raw_url: &str) -> CoreResult<String> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(CoreError::InvalidConfig(
            "URL сервера фідбеку не налаштовано (EXM_FEEDBACK_URL).".into(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_https = lower.starts_with("https://");
    let is_loopback_http = lower.starts_with("http://127.0.0.1")
        || lower.starts_with("http://localhost")
        || lower.starts_with("http://[::1]");
    if !is_https && !is_loopback_http {
        return Err(CoreError::InvalidConfig(
            "Для відправки фідбеку потрібен HTTPS (або локальний localhost для тестування).".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Будує канонічний рядок для підпису (UTF-8):
/// `{app_id}\n{instance_id}\n{timestamp_unix_secs}\n{nonce}\n{body_sha256_hex}`
pub fn canonical_signing_message(
    app_id: &str,
    instance_id: &str,
    timestamp_unix_secs: i64,
    nonce: &str,
    body_bytes: &[u8],
) -> String {
    let body_hash = hex::encode(Sha256::digest(body_bytes));
    format!("{app_id}\n{instance_id}\n{timestamp_unix_secs}\n{nonce}\n{body_hash}")
}

/// Підписує точні байти HTTP-тіла ключем Ed25519 (`LocalIdentity`) і, за наявності,
/// обчислює HMAC-SHA256 продукту.
pub fn sign_feedback_request(
    identity: &LocalIdentity,
    product_key: Option<&str>,
    app_id: &str,
    timestamp_unix_secs: i64,
    nonce: &str,
    body_bytes: &[u8],
) -> CoreResult<SignedFeedbackHeaders> {
    let instance_id = identity.node_id.0.clone();
    let canonical = canonical_signing_message(
        app_id,
        &instance_id,
        timestamp_unix_secs,
        nonce,
        body_bytes,
    );

    let sk = identity.iroh_secret_key()?;
    let ed_sig = sk.sign(canonical.as_bytes());
    let instance_sig_hex = hex::encode(ed_sig.to_bytes());

    let product_sig_hex = product_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|secret| {
            let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
            let tag = hmac::sign(&key, canonical.as_bytes());
            hex::encode(tag.as_ref())
        });

    Ok(SignedFeedbackHeaders {
        app: app_id.to_owned(),
        instance_id,
        timestamp: timestamp_unix_secs,
        nonce: nonce.to_owned(),
        instance_sig_hex,
        product_sig_hex,
    })
}

fn apply_signed_headers(
    mut req: reqwest::RequestBuilder,
    headers: &SignedFeedbackHeaders,
) -> reqwest::RequestBuilder {
    req = req
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(HDR_APP, &headers.app)
        .header(HDR_INSTANCE, &headers.instance_id)
        .header(HDR_TIMESTAMP, headers.timestamp.to_string())
        .header(HDR_NONCE, &headers.nonce)
        .header(HDR_INSTANCE_SIG, &headers.instance_sig_hex);
    if let Some(ref prod_sig) = headers.product_sig_hex {
        req = req.header(HDR_PRODUCT_SIG, prod_sig);
    }
    req
}

/// Формує, валідує та очищає [`FeedbackPayload`] від чутливих даних.
pub fn build_feedback_payload(
    app_version: &str,
    topic: &str,
    message: &str,
) -> CoreResult<FeedbackPayload> {
    let clean_msg = redact_sensitive_log(message.trim());
    if clean_msg.trim().is_empty() {
        return Err(CoreError::InvalidConfig(
            "Повідомлення фідбеку не може бути порожнім.".into(),
        ));
    }
    if clean_msg.chars().count() > MAX_FEEDBACK_MESSAGE_LEN {
        return Err(CoreError::InvalidConfig(format!(
            "Повідомлення занадто довге (макс. {MAX_FEEDBACK_MESSAGE_LEN} символів)."
        )));
    }

    let raw_topic = redact_sensitive_log(topic.trim());
    let clean_topic = if raw_topic.trim().is_empty() {
        "general".to_owned()
    } else {
        raw_topic.chars().take(MAX_FEEDBACK_TOPIC_LEN).collect()
    };

    Ok(FeedbackPayload {
        app: FEEDBACK_APP_ID.to_owned(),
        id: Uuid::new_v4().to_string(),
        created_at: Utc::now(),
        app_version: app_version.trim().to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        topic: clean_topic,
        message: clean_msg,
    })
}

/// Реєструє поточну інсталяцію (`instance_id` + Ed25519 `public_key`) на `POST <base>/register`.
pub async fn register_feedback_instance(
    client: &reqwest::Client,
    endpoint_url: &str,
    identity: &LocalIdentity,
    product_key: Option<&str>,
    app_version: &str,
) -> CoreResult<RegisterInstanceReceipt> {
    let base = validate_feedback_url(endpoint_url)?;
    let url = format!("{base}/register");

    let payload = RegisterInstancePayload {
        app: FEEDBACK_APP_ID.to_owned(),
        instance_id: identity.node_id.0.clone(),
        public_key: hex::encode(identity.public_key),
        app_version: app_version.trim().to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
    };
    let body = serde_json::to_vec(&payload)?;
    let ts = Utc::now().timestamp();
    let nonce = Uuid::new_v4().to_string();
    let headers = sign_feedback_request(identity, product_key, FEEDBACK_APP_ID, ts, &nonce, &body)?;

    let resp = apply_signed_headers(client.post(&url), &headers)
        .body(body)
        .send()
        .await?;
    let status = resp.status();

    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(CoreError::Internal(
            "Цю інсталяцію заблоковано на сервері фідбеку.".into(),
        ));
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(CoreError::Internal(
            "Забагато запитів реєстрації — спробуйте трохи пізніше.".into(),
        ));
    }
    if !status.is_success() {
        return Err(CoreError::Internal(format!(
            "Сервер фідбеку повернув HTTP {status} під час реєстрації"
        )));
    }

    let parsed = resp.json::<RegisterInstanceReceipt>().await.ok();
    Ok(parsed.unwrap_or_else(|| RegisterInstanceReceipt {
        instance_id: payload.instance_id,
        status: default_register_status(),
    }))
}

/// Надсилає підписаний фідбек на сервер (`POST <base>` у форматі JSON).
pub async fn submit_feedback(
    client: &reqwest::Client,
    endpoint_url: &str,
    identity: &LocalIdentity,
    product_key: Option<&str>,
    payload: &FeedbackPayload,
) -> CoreResult<FeedbackReceipt> {
    let url = validate_feedback_url(endpoint_url)?;
    let body = serde_json::to_vec(payload)?;
    let ts = Utc::now().timestamp();
    let nonce = Uuid::new_v4().to_string();
    let headers = sign_feedback_request(identity, product_key, &payload.app, ts, &nonce, &body)?;

    let resp = apply_signed_headers(client.post(&url), &headers)
        .body(body)
        .send()
        .await?;
    let status = resp.status();

    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(CoreError::Internal(
            "Цю інсталяцію заблоковано на сервері фідбеку.".into(),
        ));
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(CoreError::Internal(
            "Забагато запитів на сервер фідбеку — спробуйте трохи пізніше.".into(),
        ));
    }
    if !status.is_success() {
        return Err(CoreError::Internal(format!(
            "Сервер фідбеку повернув HTTP {status}"
        )));
    }

    let parsed = resp.json::<FeedbackReceipt>().await.ok();
    Ok(parsed.unwrap_or_else(|| FeedbackReceipt {
        id: payload.id.clone(),
        status: default_receipt_status(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::load_or_create_identity;

    #[test]
    fn build_feedback_payload_redacts_secrets_and_defaults_topic() {
        let payload = build_feedback_payload(
            "0.2.2",
            "   ",
            "Crash with Bearer secret_tok_999 from 192.168.0.42",
        )
        .expect("payload should build");

        assert_eq!(payload.app, "exmlauncher");
        assert_eq!(payload.topic, "general");
        assert_eq!(payload.app_version, "0.2.2");
        assert!(!payload.id.is_empty());
        assert!(!payload.message.contains("secret_tok_999"));
        assert!(!payload.message.contains("192.168.0.42"));
        assert!(payload.message.contains("[REDACTED_IP]"));
    }

    #[test]
    fn build_feedback_payload_rejects_empty_and_too_long() {
        assert!(build_feedback_payload("0.2.2", "bug", "   \n  ").is_err());
        let huge = "a".repeat(MAX_FEEDBACK_MESSAGE_LEN + 1);
        assert!(build_feedback_payload("0.2.2", "bug", &huge).is_err());
    }

    #[test]
    fn validate_feedback_url_allows_https_and_loopback_only() {
        assert!(validate_feedback_url("https://example.com/api/feedback/").is_ok());
        assert_eq!(
            validate_feedback_url("https://example.com/api/feedback/").unwrap(),
            "https://example.com/api/feedback"
        );
        assert!(validate_feedback_url("http://127.0.0.1:8080/feedback").is_ok());
        assert!(validate_feedback_url("http://localhost:3000/feedback").is_ok());

        assert!(validate_feedback_url("http://example.com/api/feedback").is_err());
        assert!(validate_feedback_url("").is_err());
    }

    #[test]
    fn rate_limiter_blocks_until_interval_elapses() {
        let t0 = Instant::now();
        let mut limiter = FeedbackRateLimiter::new(Duration::from_secs(30));

        assert!(limiter.try_acquire(t0).is_ok());
        assert!(limiter.try_acquire(t0 + Duration::from_secs(10)).is_err());
        assert!(limiter.try_acquire(t0 + Duration::from_secs(30)).is_ok());
    }

    #[tokio::test]
    async fn sign_feedback_request_produces_verifiable_ed25519_and_hmac() {
        let dir = std::env::temp_dir().join(format!("exm_fb_sig_{}", Uuid::new_v4()));
        let ident = load_or_create_identity(&dir.join("identity.json"))
            .await
            .expect("identity");

        let body = br#"{"app":"exmlauncher","message":"hello"}"#;
        let ts = 1_766_340_000_i64;
        let nonce = "11111111-2222-4333-8444-555555555555";
        let secret = "test-product-secret";

        let headers = sign_feedback_request(&ident, Some(secret), "exmlauncher", ts, nonce, body)
            .expect("sign");

        assert_eq!(headers.app, "exmlauncher");
        assert_eq!(headers.instance_id, ident.node_id.0);
        assert_eq!(headers.instance_sig_hex.len(), 128);
        assert!(headers.product_sig_hex.is_some());

        let canonical = canonical_signing_message("exmlauncher", &ident.node_id.0, ts, nonce, body);
        let sig_bytes: [u8; 64] = hex::decode(&headers.instance_sig_hex)
            .unwrap()
            .try_into()
            .unwrap();
        let pub_key = iroh::PublicKey::from_bytes(&ident.public_key).unwrap();
        let sig = iroh::Signature::from_bytes(&sig_bytes);
        pub_key
            .verify(canonical.as_bytes(), &sig)
            .expect("Ed25519 signature must verify");

        let hmac_bytes = hex::decode(headers.product_sig_hex.unwrap()).unwrap();
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
        hmac::verify(&key, canonical.as_bytes(), &hmac_bytes).expect("HMAC-SHA256 must verify");

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    async fn read_one_http_request(
        listener: &tokio::net::TcpListener,
    ) -> (String, String, Vec<u8>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut sock, _) = listener.accept().await.expect("accept");
        let mut buf = vec![0u8; 8192];
        let mut filled = 0usize;
        let header_end = loop {
            let n = sock.read(&mut buf[filled..]).await.expect("read");
            assert!(n > 0, "unexpected eof");
            filled += n;
            if let Some(pos) = buf[..filled].windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let first_line = header_text.lines().next().unwrap_or("").to_owned();
        let content_len = header_text
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        while filled - header_end < content_len {
            let n = sock.read(&mut buf[filled..]).await.expect("read body");
            if n == 0 {
                break;
            }
            filled += n;
        }
        let body = buf[header_end..header_end + content_len].to_vec();

        let (status, resp_json) = if first_line.contains("/register ") {
            ("201 Created", r#"{"instance_id":"ok","status":"registered"}"#)
        } else {
            ("201 Created", r#"{"id":"fb-1","status":"accepted"}"#)
        };
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_json}",
            resp_json.len()
        );
        sock.write_all(resp.as_bytes()).await.expect("write");
        (first_line, header_text, body)
    }

    #[test]
    fn inactive_feedback_client_reports_inactive_status() {
        let client = FeedbackClient::new(None, None);
        assert_eq!(client.status(), FeedbackServiceStatus::Inactive);
        assert!(!client.is_active());

        let invalid = FeedbackClient::new(Some("http://insecure.example/api".into()), None);
        assert_eq!(invalid.status(), FeedbackServiceStatus::Inactive);
        assert!(!invalid.is_active());
    }

    #[tokio::test]
    async fn feedback_client_registers_then_submits_over_loopback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/api/feedback");

        let server = tokio::spawn(async move {
            let reg = read_one_http_request(&listener).await;
            let sub = read_one_http_request(&listener).await;
            (reg, sub)
        });

        let dir = std::env::temp_dir().join(format!("exm_fb_loop_{}", Uuid::new_v4()));
        let ident = load_or_create_identity(&dir.join("identity.json"))
            .await
            .expect("identity");
        let mut fb = FeedbackClient::new(Some(base_url), Some("secret-key".into()));
        assert!(fb.is_active());

        let http = reqwest::Client::new();
        let receipt = fb
            .send(&http, &ident, "0.2.2", "bug", "Test loopback report")
            .await
            .expect("send should succeed");
        assert_eq!(receipt.id, "fb-1");
        assert_eq!(receipt.status, "accepted");

        let ((reg_line, reg_hdrs, _), (sub_line, sub_hdrs, sub_body)) = server.await.unwrap();
        assert!(reg_line.starts_with("POST /api/feedback/register "));
        assert!(reg_hdrs.to_ascii_lowercase().contains("x-instance-sig:"));
        assert!(reg_hdrs.to_ascii_lowercase().contains("x-product-sig:"));

        assert!(sub_line.starts_with("POST /api/feedback "));
        assert!(sub_hdrs.to_ascii_lowercase().contains("x-instance-sig:"));
        assert!(String::from_utf8_lossy(&sub_body).contains("Test loopback report"));

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
