//! Автентифікація: офлайн-профілі, Microsoft (MSA OAuth 2.0 Device Code → XBL → XSTS → MC)
//! та `authlib-injector` (Ely.by / кастомні Yggdrasil-сервери).
//!
//! Профілі зберігаються в `accounts.json` атомарно; секрети — у системному сховищі ключів
//! (`keyring`) із безпечним локальним фолбеком (`0600`), якщо демон Secret Service недоступний.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::atomic;
use exm_core::model::account::{AuthSession, SecretString};
use exm_core::model::{AccountId, AccountKind, AccountProfile};
use exm_net::net_job::{DownloadItem, NetJob};

const AUTHLIB_INJECTOR_LATEST_URL: &str =
    "https://authlib-injector.yushi.moe/artifact/latest.json";

/// Збережені секрети для authlib-injector (серіалізуються лише в keyring / `.secrets.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StoredSecret {
    Authlib {
        access_token: String,
        client_token: String,
    },
}

/// Сховище секретів (системний `keyring` + фолбек-файл із правами `0600` для систем без Secret Service).
pub mod store {
    use std::collections::BTreeMap;
    use std::path::Path;

    use exm_core::error::CoreResult;
    use exm_core::fs::atomic;
    use exm_core::model::AccountId;
    use exm_core::model::account::SecretString;

    const SERVICE_NAME: &str = "exmlauncher";

    pub async fn save_token(
        account_id: AccountId,
        token: &SecretString,
        fallback_path: &Path,
    ) -> CoreResult<()> {
        let key = account_id.to_string();
        let val = token.expose().to_owned();
        let kr_res = tokio::task::spawn_blocking(move || {
            let entry = keyring::Entry::new(SERVICE_NAME, &key)?;
            entry.set_password(&val)
        })
        .await;

        if matches!(kr_res, Ok(Ok(()))) {
            return Ok(());
        }

        // Фолбек, якщо у системі не запущено D-Bus Secret Service / Keychain.
        let mut map = read_fallback(fallback_path).await;
        map.insert(account_id.to_string(), token.expose().to_owned());
        write_fallback(fallback_path, &map).await
    }

    pub async fn load_token(
        account_id: AccountId,
        fallback_path: &Path,
    ) -> CoreResult<Option<SecretString>> {
        let key = account_id.to_string();
        let kr_res = tokio::task::spawn_blocking(move || {
            let entry = keyring::Entry::new(SERVICE_NAME, &key)?;
            entry.get_password()
        })
        .await;

        if let Ok(Ok(pw)) = kr_res {
            return Ok(Some(SecretString::new(pw)));
        }

        let map = read_fallback(fallback_path).await;
        Ok(map.get(&account_id.to_string()).map(SecretString::new))
    }

    pub async fn delete_token(account_id: AccountId, fallback_path: &Path) -> CoreResult<()> {
        let key = account_id.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(entry) = keyring::Entry::new(SERVICE_NAME, &key) {
                let _ = entry.delete_credential();
            }
        })
        .await;

        let mut map = read_fallback(fallback_path).await;
        if map.remove(&account_id.to_string()).is_some() {
            let _ = write_fallback(fallback_path, &map).await;
        }
        Ok(())
    }

    async fn read_fallback(path: &Path) -> BTreeMap<String, String> {
        match tokio::fs::read_to_string(path).await {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => BTreeMap::new(),
        }
    }

    async fn write_fallback(path: &Path, map: &BTreeMap<String, String>) -> CoreResult<()> {
        atomic::write_json(path, map).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).await;
        }
        Ok(())
    }
}

/// Вміст `accounts.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AccountsFile {
    #[serde(default = "accounts_format")]
    format_version: u32,
    #[serde(default)]
    accounts: Vec<AccountProfile>,
}

fn accounts_format() -> u32 {
    1
}

/// UUID офлайн-гравця, сумісний із ванільним сервером:
/// Java `UUID.nameUUIDFromBytes(("OfflinePlayer:" + name).getBytes(UTF_8))` (MD5, версія 3).
pub fn offline_player_uuid(username: &str) -> Uuid {
    let mut hasher = Md5::new();
    hasher.update(format!("OfflinePlayer:{username}").as_bytes());
    let mut bytes: [u8; 16] = hasher.finalize().into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Перевіряє нік за правилами Minecraft: 3–16 символів `[A-Za-z0-9_]`.
pub fn validate_username(username: &str) -> CoreResult<()> {
    let len = username.chars().count();
    if !(3..=16).contains(&len) {
        return Err(CoreError::InvalidConfig(
            "нік має містити від 3 до 16 символів".into(),
        ));
    }
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(CoreError::InvalidConfig(
            "нік може містити лише латинські літери, цифри та `_`".into(),
        ));
    }
    Ok(())
}

/// Сервіс керування акаунтами. Клонується дешево; запис серіалізується спільним м'ютексом.
#[derive(Debug, Clone)]
pub struct AuthService {
    accounts_file: PathBuf,
    secrets_fallback: PathBuf,
    authlib_jar_path: PathBuf,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl AuthService {
    pub fn new(accounts_file: PathBuf, secrets_fallback: PathBuf, authlib_jar_path: PathBuf) -> Self {
        Self {
            accounts_file,
            secrets_fallback,
            authlib_jar_path,
            lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    async fn read(&self) -> CoreResult<AccountsFile> {
        match tokio::fs::read_to_string(&self.accounts_file).await {
            Ok(raw) => Ok(serde_json::from_str(&raw)?),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(AccountsFile {
                format_version: 1,
                accounts: Vec::new(),
            }),
            Err(err) => Err(CoreError::io(&self.accounts_file, err)),
        }
    }

    async fn write(&self, mut file: AccountsFile) -> CoreResult<()> {
        if !file.accounts.is_empty() && !file.accounts.iter().any(|a| a.is_default) {
            file.accounts[0].is_default = true;
        }
        atomic::write_json(&self.accounts_file, &file).await
    }

    pub async fn list_accounts(&self) -> CoreResult<Vec<AccountProfile>> {
        let _guard = self.lock.lock().await;
        Ok(self.read().await?.accounts)
    }

    pub async fn add_offline(&self, username: String) -> CoreResult<AccountProfile> {
        let username = username.trim().to_owned();
        validate_username(&username)?;

        let _guard = self.lock.lock().await;
        let mut file = self.read().await?;

        if let Some(existing) = file.accounts.iter().find(|a| {
            matches!(a.kind, AccountKind::Offline) && a.username.eq_ignore_ascii_case(&username)
        }) {
            return Ok(existing.clone());
        }

        let profile = AccountProfile {
            id: AccountId::new(),
            kind: AccountKind::Offline,
            player_uuid: offline_player_uuid(&username),
            username,
            skin_url: None,
            skin_id: None,
            skin_model: exm_core::model::SkinModel::Classic,
            cape_id: None,
            avatar_path: None,
            is_default: file.accounts.is_empty(),
            last_used: None,
        };
        file.accounts.push(profile.clone());
        self.write(file).await?;
        Ok(profile)
    }

    /// Додає акаунт через `authlib-injector` (напр. `ely.by` або кастомний Yggdrasil URL).
    pub async fn add_authlib(
        &self,
        http: &reqwest::Client,
        server_url: String,
        username: String,
        password: String,
    ) -> CoreResult<AccountProfile> {
        let normalized_url = normalize_authlib_url(&server_url);
        let (api_root, server_name) = resolve_authlib_metadata(http, &normalized_url).await?;

        let client_token = Uuid::new_v4().simple().to_string();
        let auth_url = format!("{}/authserver/authenticate", api_root.trim_end_matches('/'));

        let payload = serde_json::json!({
            "agent": { "name": "Minecraft", "version": 1 },
            "username": username.trim(),
            "password": password,
            "clientToken": client_token,
            "requestUser": false
        });

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct YggProfile {
            id: String,
            name: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct YggAuthResp {
            access_token: String,
            #[serde(default)]
            client_token: Option<String>,
            selected_profile: Option<YggProfile>,
            #[serde(default)]
            available_profiles: Vec<YggProfile>,
        }

        let resp = http.post(&auth_url).json(&payload).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::AuthFailed(format!(
                "Yggdrasil HTTP {status}: {body}"
            )));
        }

        let parsed: YggAuthResp = resp.json().await?;
        let selected = parsed
            .selected_profile
            .or_else(|| parsed.available_profiles.into_iter().next())
            .ok_or_else(|| {
                CoreError::AuthFailed("сервер автентифікації не повернув ігровий профіль".into())
            })?;

        let player_uuid = Uuid::parse_str(&selected.id)
            .map_err(|e| CoreError::AuthFailed(format!("некоректний UUID профілю: {e}")))?;

        let _guard = self.lock.lock().await;
        let mut file = self.read().await?;

        let account_id = AccountId::new();
        let profile = AccountProfile {
            id: account_id,
            kind: AccountKind::AuthlibInjector {
                server_url: api_root,
                server_name,
            },
            username: selected.name,
            player_uuid,
            skin_url: None,
            skin_id: None,
            skin_model: exm_core::model::SkinModel::Classic,
            cape_id: None,
            avatar_path: None,
            is_default: file.accounts.is_empty(),
            last_used: Some(Utc::now()),
        };

        let secret_json = serde_json::to_string(&StoredSecret::Authlib {
            access_token: parsed.access_token,
            client_token: parsed.client_token.unwrap_or(client_token),
        })?;
        store::save_token(account_id, &SecretString::new(secret_json), &self.secrets_fallback)
            .await?;

        file.accounts.push(profile.clone());
        self.write(file).await?;
        Ok(profile)
    }

    pub async fn remove_account(&self, id: AccountId) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut file = self.read().await?;
        let before = file.accounts.len();
        file.accounts.retain(|a| a.id != id);
        if file.accounts.len() == before {
            return Err(CoreError::AccountNotFound(id.to_string()));
        }
        let _ = store::delete_token(id, &self.secrets_fallback).await;
        self.write(file).await
    }

    pub async fn set_default(&self, id: AccountId) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut file = self.read().await?;
        if !file.accounts.iter().any(|a| a.id == id) {
            return Err(CoreError::AccountNotFound(id.to_string()));
        }
        for acc in &mut file.accounts {
            acc.is_default = acc.id == id;
        }
        self.write(file).await
    }

    /// Оновлює прив'язаний скін, модель рук, плащ та аватар голови для акаунта.
    pub async fn update_account_cosmetics(
        &self,
        id: AccountId,
        skin_id: Option<Option<String>>,
        skin_model: Option<exm_core::model::SkinModel>,
        cape_id: Option<Option<String>>,
        avatar_path: Option<Option<PathBuf>>,
    ) -> CoreResult<AccountProfile> {
        let _guard = self.lock.lock().await;
        let mut file = self.read().await?;
        let acc = file
            .accounts
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| CoreError::AccountNotFound(id.to_string()))?;
        if let Some(s) = skin_id {
            acc.skin_id = s;
        }
        if let Some(m) = skin_model {
            acc.skin_model = m;
        }
        if let Some(c) = cape_id {
            acc.cape_id = c;
        }
        if let Some(a) = avatar_path {
            acc.avatar_path = a;
        }
        let updated = acc.clone();
        self.write(file).await?;
        Ok(updated)
    }

    /// Переконується, що `authlib-injector.jar` присутній на диску (для локального сервера скінів).
    pub async fn ensure_authlib_jar(&self, http: &reqwest::Client) -> CoreResult<PathBuf> {
        ensure_authlib_injector_jar(http, &self.authlib_jar_path).await?;
        Ok(self.authlib_jar_path.clone())
    }

    /// Готує сесію для запуску гри. `None` — акаунт за замовчуванням.
    pub async fn prepare_session(
        &self,
        id: Option<AccountId>,
        http: &reqwest::Client,
        _unused: Option<&str>,
    ) -> CoreResult<AuthSession> {
        let _guard = self.lock.lock().await;
        let mut file = self.read().await?;

        let idx = match id {
            Some(id) => file.accounts.iter().position(|a| a.id == id),
            None => file
                .accounts
                .iter()
                .position(|a| a.is_default)
                .or(if file.accounts.is_empty() {
                    None
                } else {
                    Some(0)
                }),
        }
        .ok_or_else(|| {
            CoreError::AccountNotFound("немає жодного акаунта — додайте офлайн-профіль або увійдіть через Ely.by".into())
        })?;

        let account = file.accounts[idx].clone();
        let session = match &account.kind {
            AccountKind::Offline => AuthSession {
                account_id: account.id,
                username: account.username.clone(),
                player_uuid: account.player_uuid,
                access_token: SecretString::new("0"),
                user_type: "legacy",
                xuid: None,
                extra_jvm_args: Vec::new(),
            },
            AccountKind::Microsoft { .. } => {
                return Err(CoreError::AuthFailed(
                    "Авторизацію Microsoft прибрано. Оберіть офлайн-профіль або увійдіть через Ely.by.".into(),
                ));
            }
            AccountKind::AuthlibInjector { server_url, .. } => {
                let raw_secret = store::load_token(account.id, &self.secrets_fallback)
                    .await?
                    .ok_or_else(|| {
                        CoreError::AuthFailed(
                            "токен authlib-injector не знайдено — увійдіть повторно".into(),
                        )
                    })?;
                let stored: StoredSecret = serde_json::from_str(raw_secret.expose())
                    .map_err(|_| CoreError::AuthFailed("пошкоджений токен authlib".into()))?;
                let StoredSecret::Authlib { access_token, .. } = stored;

                ensure_authlib_injector_jar(http, &self.authlib_jar_path).await?;
                let agent_arg = format!(
                    "-javaagent:{}={server_url}",
                    self.authlib_jar_path.display()
                );

                AuthSession {
                    account_id: account.id,
                    username: account.username.clone(),
                    player_uuid: account.player_uuid,
                    access_token: SecretString::new(access_token),
                    user_type: "mojang",
                    xuid: None,
                    extra_jvm_args: vec![agent_arg],
                }
            }
        };

        file.accounts[idx].last_used = Some(Utc::now());
        self.write(file).await?;
        Ok(session)
    }
}

fn normalize_authlib_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("ely.by")
        || trimmed.eq_ignore_ascii_case("https://ely.by")
        || trimmed.eq_ignore_ascii_case("authserver.ely.by")
    {
        return "https://authserver.ely.by/api/authlib-injector".to_owned();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    }
}

async fn resolve_authlib_metadata(
    http: &reqwest::Client,
    url: &str,
) -> CoreResult<(String, String)> {
    let resp = http.get(url).send().await?;
    let api_root = if let Some(loc) = resp
        .headers()
        .get("x-authlib-injector-api-location")
        .and_then(|v| v.to_str().ok())
    {
        if loc.starts_with("http://") || loc.starts_with("https://") {
            loc.to_owned()
        } else {
            url::Url::parse(url)
                .and_then(|base| base.join(loc))
                .map(|u| u.to_string())
                .unwrap_or_else(|_| url.to_owned())
        }
    } else {
        url.to_owned()
    };

    let meta_resp = if api_root != url {
        http.get(&api_root).send().await?
    } else {
        resp
    };

    let server_name = meta_resp
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|v| {
            v.get("meta")
                .and_then(|m| m.get("serverName"))
                .and_then(|n| n.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| {
            url::Url::parse(&api_root)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_else(|| "Custom Auth".to_owned())
        });

    Ok((api_root, server_name))
}

async fn ensure_authlib_injector_jar(http: &reqwest::Client, dest: &Path) -> CoreResult<()> {
    if dest.is_file() {
        return Ok(());
    }

    #[derive(Deserialize)]
    struct AuthlibLatest {
        download_url: String,
        #[serde(default)]
        checksums: BTreeMap<String, String>,
    }

    let info: AuthlibLatest = http
        .get(AUTHLIB_INJECTOR_LATEST_URL)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    NetJob::new(vec![DownloadItem {
        url: info.download_url,
        dest: dest.to_path_buf(),
        sha1: None,
        sha256: info.checksums.get("sha256").cloned(),
        size: None,
    }])
    .execute()
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_vanilla_algorithm() {
        assert_eq!(
            offline_player_uuid("Notch").to_string(),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
    }

    #[test]
    fn username_validation() {
        assert!(validate_username("Steve_01").is_ok());
        assert!(validate_username("ab").is_err());
        assert!(validate_username("Стів").is_err());
        assert!(validate_username("a_very_long_name_17").is_err());
    }

    #[tokio::test]
    async fn offline_accounts_lifecycle() {
        let dir = std::env::temp_dir().join(format!("exm_acc_{}", Uuid::new_v4()));
        let auth = AuthService::new(
            dir.join("accounts.json"),
            dir.join(".secrets.json"),
            dir.join("authlib.jar"),
        );
        let http = exm_net::net_job::build_http_client(std::time::Duration::from_secs(5)).unwrap();

        let a = auth.add_offline("Steve".into()).await.unwrap();
        let b = auth.add_offline("Alex".into()).await.unwrap();
        assert!(a.is_default);
        assert!(!b.is_default);

        auth.set_default(b.id).await.unwrap();
        let session = auth.prepare_session(None, &http, None).await.unwrap();
        assert_eq!(session.username, "Alex");

        auth.remove_account(b.id).await.unwrap();
        let list = auth.list_accounts().await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].is_default);

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
