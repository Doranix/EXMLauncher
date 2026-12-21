//! Вбудований локальний Yggdrasil HTTP Skin & Proxy Server (`127.0.0.1:<port>`).

use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::Utc;
use image::{GenericImageView, ImageFormat};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::model::{AccountProfile, SkinModel};
use exm_core::paths::AppPaths;

use super::online::{lookup_ely_skin_by_name, lookup_mojang_skin_by_name};
use super::rsa::{
    mc26_discovery_json, yggdrasil_publickeys_json, yggdrasil_root_metadata_json,
    yggdrasil_rsa_sha1_sign,
};


const PROXY_CACHE_TTL: Duration = Duration::from_secs(600);

/// Вбудований zero-dependency Java-агент (Java 8..25), який пасивно розблоковує

// ───────────────────── 3. Вбудований локальний Yggdrasil Skin & Proxy Server ─────────────────────

#[derive(Debug, Clone)]
struct LocalAccountSkin {
    uuid_nodash: String,
    username: String,
    skin_id: Option<String>,
    skin_model: SkinModel,
    cape_id: Option<String>,
}

/// Перевизначення скіна/плаща для конкретної запущеної збірки (#20).
#[derive(Debug, Clone)]
struct InstanceCosmeticOverride {
    uuid_nodash: String,
    skin_override_id: Option<String>,
    skin_model_override: Option<SkinModel>,
    cape_override_id: Option<String>,
}

#[derive(Debug, Clone)]
struct CachedExternalProfile {
    json_body: String,
    fetched_at: Instant,
}

#[derive(Default)]
struct SkinServerState {
    /// uuid_nodash (lowercase) -> локальний акаунт
    by_uuid: HashMap<String, LocalAccountSkin>,
    /// username (lowercase) -> uuid_nodash
    by_name: HashMap<String, String>,
    /// uuid_nodash -> username (запам'ятовуємо інших гравців для фолбек-резолву скінів на офлайн-серверах)
    known_names: HashMap<String, String>,
    /// Кеш зовнішніх профілів (Mojang / Ely.by)
    external_cache: HashMap<String, CachedExternalProfile>,
    /// Тимчасове перевизначення косметики для активного запущеного інстансу (#20).
    instance_override: Option<InstanceCosmeticOverride>,
    /// Монотонний лічильник версії текстур для гарячої заміни скіна без кеш-колізій (#19).
    texture_revision: u64,
    /// Чи встановлено в інстансі HD-мод на скіни (CustomSkinLoader / HDSkins);
    /// якщо `false`, автоматично віддаємо сумісні 64×64 (скін) і 64×32 (плащ) для ванільного SkinTextureDownloader!
    allow_hd_textures: bool,
}

/// Локальний Yggdrasil-сервер скінів (`127.0.0.1:<port>`), сумісний із `authlib-injector`.
/// - Для локальних профілів EXMLauncher віддає обрані скін + модель Classic/Slim + плащ;
/// - Для інших гравців працює як каскадний проксі (Mojang → Ely.by), щоб бачити скіни інших лаунчерів.
#[derive(Clone)]
pub struct LocalSkinServer {
    port: u16,
    state: Arc<RwLock<SkinServerState>>,
}

impl LocalSkinServer {
    /// Запускає локальний HTTP-сервер на вільному порту `127.0.0.1`.
    pub async fn start(paths: AppPaths, http: reqwest::Client) -> CoreResult<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| CoreError::Internal(format!("не вдалося підняти локальний сервер скінів: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| CoreError::Internal(format!("local_addr: {e}")))?
            .port();
        let state = Arc::new(RwLock::new(SkinServerState::default()));
        let state_bg = Arc::clone(&state);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let st = Arc::clone(&state_bg);
                let paths_c = paths.clone();
                let http_c = http.clone();
                tokio::spawn(async move {
                    let _ = handle_http_conn(&mut socket, port, st, paths_c, http_c).await;
                });
            }
        });

        tracing::info!(port, "Локальний сервер скінів EXMLauncher запущено");
        Ok(Self { port, state })
    }

    pub fn api_root_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// JSON метаданих Yggdrasil у форматі Base64 для `-Dauthlibinjector.yggdrasil.prefetched=...`
    /// (гарантує миттєву ініціалізацію `authlib-injector` при старті JVM без мережевої затримки).
    pub fn prefetched_metadata_b64(&self) -> String {
        B64.encode(yggdrasil_root_metadata_json().as_bytes())
    }

    /// Налаштовує, чи віддавати оригінальні HD-текстури (>64×64) чи автоматично адаптувати їх до 64×64 / 64×32
    /// для 100% сумісності з ванільним `SkinTextureDownloader` у Minecraft.
    pub async fn set_allow_hd(&self, allow_hd: bool) {
        self.state.write().await.allow_hd_textures = allow_hd;
    }

    /// Синхронізує список локальних акаунтів та їх обраних скінів/плащів у реєстр сервера.
    pub async fn sync_accounts(&self, accounts: &[AccountProfile]) {
        let mut guard = self.state.write().await;
        guard.by_uuid.clear();
        guard.by_name.clear();
        guard.texture_revision = guard.texture_revision.saturating_add(1);
        for acc in accounts {
            let uid = acc.player_uuid.simple().to_string().to_ascii_lowercase();
            let uname_lc = acc.username.to_ascii_lowercase();
            guard.by_name.insert(uname_lc, uid.clone());
            guard.by_uuid.insert(
                uid.clone(),
                LocalAccountSkin {
                    uuid_nodash: uid,
                    username: acc.username.clone(),
                    skin_id: acc.skin_id.clone(),
                    skin_model: acc.skin_model,
                    cape_id: acc.cape_id.clone(),
                },
            );
        }
    }

    /// Задає перевизначення скіна/плаща для конкретної запущеної збірки (#20).
    /// Якщо передано `None` для окремого поля — використовується глобальне значення акаунта.
    pub async fn set_instance_override(
        &self,
        player_uuid: uuid::Uuid,
        skin_override_id: Option<String>,
        skin_model_override: Option<SkinModel>,
        cape_override_id: Option<String>,
    ) {
        let mut guard = self.state.write().await;
        guard.texture_revision = guard.texture_revision.saturating_add(1);
        if skin_override_id.is_none() && cape_override_id.is_none() {
            guard.instance_override = None;
        } else {
            guard.instance_override = Some(InstanceCosmeticOverride {
                uuid_nodash: player_uuid.simple().to_string().to_ascii_lowercase(),
                skin_override_id,
                skin_model_override,
                cape_override_id,
            });
        }
    }

    /// Скидає перевизначення косметики інстансу (повернення до глобального скіна/плаща акаунта).
    pub async fn clear_instance_override(&self) {
        let mut guard = self.state.write().await;
        guard.instance_override = None;
        guard.texture_revision = guard.texture_revision.saturating_add(1);
    }
}

async fn handle_http_conn(
    socket: &mut tokio::net::TcpStream,
    port: u16,
    state: Arc<RwLock<SkinServerState>>,
    paths: AppPaths,
    http: reqwest::Client,
) -> std::io::Result<()> {
    let mut buf = vec![0u8; 8192];
    let n = socket.read(&mut buf).await?;
    if n == 0 {
        return Ok(());
    }
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req_str.lines();
    let Some(first_line) = lines.next() else {
        return Ok(());
    };
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let full_target = parts.next().unwrap_or("/");
    let path = full_target.split('?').next().unwrap_or("/");
    let body_str = req_str
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .unwrap_or("");

    // 1. Yggdrasil root metadata (`GET /`)
    if path == "/" || path.is_empty() {
        return write_http_json(socket, 200, &yggdrasil_root_metadata_json()).await;
    }

    // 1b. Minecraft 26.x / authlib 13+ Service Discovery (`GET /https/discovery.minecraftservices.com/minecraft/client`)
    if path.ends_with("/minecraft/client") || path == "/discovery" {
        return write_http_json(socket, 200, &mc26_discovery_json(port)).await;
    }

    // 1c. Публічні RSA-ключі підпису текстур (`GET /publickeys` або `/minecraftservices/publickeys`)
    if path == "/publickeys" || path.ends_with("/publickeys") {
        return write_http_json(socket, 200, &yggdrasil_publickeys_json()).await;
    }

    // 1d. Заглушки для допоміжних запитів authlib 13 (attributes/blocklist/telemetry), щоб не було зайвих помилок у лозі
    if path == "/player/attributes" || path.ends_with("/player/attributes") {
        return write_http_json(socket, 200, r#"{"privileges":{"onlineChat":{"enabled":true},"multiplayerServer":{"enabled":true},"multiplayerRealms":{"enabled":false},"telemetry":{"enabled":false}},"profanityFilterPreferences":{"profanityFilterOn":false}}"#).await;
    }
    if path == "/blocklist" || path.ends_with("/blocklist") {
        return write_http_json(socket, 200, r#"{"blockedProfiles":[]}"#).await;
    }
    if path == "/telemetry/events" || path.ends_with("/telemetry/events") {
        return write_http_empty(socket, 204).await;
    }

    // 2. Локальні PNG-текстури скіна або плаща (окремий суфікс `_mc64.png` обходить кеш `assets/skins/` у Minecraft!)
    if let Some(rest) = path.strip_prefix("/textures/skin/") {
        let (id_opt, force_compat) = if let Some(id) = rest.strip_suffix("_mc64.png") {
            (Some(id), true)
        } else {
            (rest.strip_suffix(".png"), false)
        };
        if let Some(id) = id_opt
            && let Ok(fp) = safe_join(&paths.skins_dir(), Path::new(&format!("{id}.png")))
        {
            let allow_hd = !force_compat && state.read().await.allow_hd_textures;
            if let Some(bytes) = load_compatible_texture_png(&fp, allow_hd, false).await {
                return write_http_bytes(socket, 200, "image/png", &bytes).await;
            }
        }
        return write_http_empty(socket, 404).await;
    }
    if let Some(rest) = path.strip_prefix("/textures/cape/") {
        let (id_opt, force_compat) = if let Some(id) = rest.strip_suffix("_mc64x32.png") {
            (Some(id), true)
        } else {
            (rest.strip_suffix(".png"), false)
        };
        if let Some(id) = id_opt
            && let Ok(fp) = safe_join(&paths.capes_dir(), Path::new(&format!("{id}.png")))
        {
            let allow_hd = !force_compat && state.read().await.allow_hd_textures;
            if let Some(bytes) = load_compatible_texture_png(&fp, allow_hd, true).await {
                return write_http_bytes(socket, 200, "image/png", &bytes).await;
            }
        }
        return write_http_empty(socket, 404).await;
    }

    // 2b. Session join (`POST /sessionserver/session/minecraft/join`)
    if method == "POST" && path == "/sessionserver/session/minecraft/join" {
        return write_http_empty(socket, 204).await;
    }

    // 3. Профіль гравця за UUID (`/sessionserver/session/minecraft/profile/{uuid}`)
    if let Some(uuid_raw) = path.strip_prefix("/sessionserver/session/minecraft/profile/") {
        let uuid = uuid_raw.trim_matches('/').replace('-', "").to_ascii_lowercase();
        if let Some(json) = resolve_profile_by_uuid(&uuid, port, &state, &http).await {
            return write_http_json(socket, 200, &json).await;
        }
        return write_http_empty(socket, 204).await;
    }

    // 4. Пошук UUID за ніком (`GET /api/users/profiles/minecraft/{name}`)
    if let Some(name_raw) = path.strip_prefix("/api/users/profiles/minecraft/") {
        let name = name_raw.trim_matches('/');
        if let Some(json) = resolve_uuid_by_name(name, &state, &http).await {
            return write_http_json(socket, 200, &json).await;
        }
        return write_http_empty(socket, 204).await;
    }

    // 5. Пакетний пошук профілів за іменами (`POST /api/profiles/minecraft`)
    if method == "POST" && path == "/api/profiles/minecraft" {
        let names: Vec<String> = serde_json::from_str(body_str).unwrap_or_default();
        let mut out = Vec::new();
        for n in names.into_iter().take(10) {
            if let Some(raw) = resolve_uuid_by_name(&n, &state, &http).await
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            {
                out.push(val);
            }
        }
        let json = serde_json::to_string(&out).unwrap_or_else(|_| "[]".into());
        return write_http_json(socket, 200, &json).await;
    }

    // 6. hasJoined (для клієнтської/LAN сумісності)
    if path.starts_with("/sessionserver/session/minecraft/hasJoined") {
        let name = full_target
            .split('?')
            .nth(1)
            .and_then(|qs| {
                qs.split('&')
                    .find_map(|kv| kv.strip_prefix("username="))
            })
            .unwrap_or("");
        if !name.is_empty() {
            let uuid_opt = {
                let g = state.read().await;
                g.by_name.get(&name.to_ascii_lowercase()).cloned()
            };
            if let Some(uid) = uuid_opt
                && let Some(json) = resolve_profile_by_uuid(&uid, port, &state, &http).await
            {
                return write_http_json(socket, 200, &json).await;
            }
        }
        return write_http_empty(socket, 204).await;
    }

    write_http_empty(socket, 404).await
}

async fn resolve_profile_by_uuid(
    uuid: &str,
    port: u16,
    state: &Arc<RwLock<SkinServerState>>,
    http: &reqwest::Client,
) -> Option<String> {
    // A. Перевіряємо наші локальні акаунти EXMLauncher!
    let (local, allow_hd, inst_override, tex_rev) = {
        let g = state.read().await;
        let ov = g
            .instance_override
            .as_ref()
            .filter(|o| o.uuid_nodash == uuid)
            .cloned();
        (
            g.by_uuid.get(uuid).cloned(),
            g.allow_hd_textures,
            ov,
            g.texture_revision,
        )
    };
    if let Some(acc) = local {
        let effective_skin_id = inst_override
            .as_ref()
            .and_then(|o| o.skin_override_id.as_deref())
            .or(acc.skin_id.as_deref());
        let effective_skin_model = inst_override
            .as_ref()
            .and_then(|o| o.skin_model_override)
            .unwrap_or(acc.skin_model);
        let effective_cape_id = inst_override
            .as_ref()
            .and_then(|o| o.cape_override_id.as_deref())
            .or(acc.cape_id.as_deref());

        if effective_skin_id.is_some() || effective_cape_id.is_some() {
            let mut textures = serde_json::Map::new();
            let skin_suffix = if allow_hd { ".png" } else { "_mc64.png" };
            let cape_suffix = if allow_hd { ".png" } else { "_mc64x32.png" };
            if let Some(sid) = effective_skin_id {
                let mut skin_obj = serde_json::Map::new();
                skin_obj.insert(
                    "url".into(),
                    serde_json::Value::String(format!(
                        "http://127.0.0.1:{port}/textures/skin/{sid}{skin_suffix}?v={tex_rev}"
                    )),
                );
                if effective_skin_model == SkinModel::Slim {
                    skin_obj.insert(
                        "metadata".into(),
                        serde_json::json!({ "model": "slim" }),
                    );
                }
                textures.insert("SKIN".into(), serde_json::Value::Object(skin_obj));
            }
            if let Some(cid) = effective_cape_id {
                textures.insert(
                    "CAPE".into(),
                    serde_json::json!({
                        "url": format!(
                            "http://127.0.0.1:{port}/textures/cape/{cid}{cape_suffix}?v={tex_rev}"
                        )
                    }),
                );
            }
            let payload = serde_json::json!({
                "timestamp": Utc::now().timestamp_millis(),
                "profileId": acc.uuid_nodash,
                "profileName": acc.username,
                "textures": textures
            });
            let encoded = B64.encode(payload.to_string().as_bytes());
            let signature = yggdrasil_rsa_sha1_sign(encoded.as_bytes());
            let resp = serde_json::json!({
                "id": acc.uuid_nodash,
                "name": acc.username,
                "properties": [
                    {
                        "name": "textures",
                        "value": encoded,
                        "signature": signature
                    }
                ]
            });
            return Some(resp.to_string());
        }
        // Якщо локальний акаунт не вибрав кастомний скін — пробуємо підтягнути його нік із Mojang/Ely.by!
        if let Some(proxied) = proxy_external_profile_by_name(http, &acc.username, uuid).await {
            return Some(proxied);
        }
    }

    // B. Для ІНШИХ гравців (інші лаунчери): перевіряємо кеш
    {
        let g = state.read().await;
        if let Some(cached) = g.external_cache.get(uuid)
            && cached.fetched_at.elapsed() < PROXY_CACHE_TTL
        {
            return Some(cached.json_body.clone());
        }
    }

    // C. Каскадний проксі: 1) Mojang Official → 2) Ely.by → 3) За відомим іменем гравця
    let mut fetched = fetch_raw_profile(
        http,
        &format!("https://sessionserver.mojang.com/session/minecraft/profile/{uuid}?unsigned=true"),
    )
    .await;

    if fetched.is_none() {
        fetched = fetch_raw_profile(
            http,
            &format!("https://skinsystem.ely.by/profile/{uuid}"),
        )
        .await;
    }

    if fetched.is_none() {
        let known_name = {
            let g = state.read().await;
            g.known_names.get(uuid).cloned()
        };
        if let Some(name) = known_name {
            fetched = proxy_external_profile_by_name(http, &name, uuid).await;
        }
    }

    if let Some(ref body) = fetched {
        let mut g = state.write().await;
        g.external_cache.insert(
            uuid.to_owned(),
            CachedExternalProfile {
                json_body: body.clone(),
                fetched_at: Instant::now(),
            },
        );
    }

    fetched
}

async fn resolve_uuid_by_name(
    name: &str,
    state: &Arc<RwLock<SkinServerState>>,
    http: &reqwest::Client,
) -> Option<String> {
    let lc = name.to_ascii_lowercase();
    {
        let g = state.read().await;
        if let Some(uid) = g.by_name.get(&lc)
            && let Some(acc) = g.by_uuid.get(uid)
        {
            return Some(
                serde_json::json!({ "id": acc.uuid_nodash, "name": acc.username }).to_string(),
            );
        }
    }

    // Проксі Mojang → Ely.by
    for url in [
        format!("https://api.mojang.com/users/profiles/minecraft/{name}"),
        format!("https://authserver.ely.by/api/users/profiles/minecraft/{name}"),
    ] {
        if let Ok(resp) = http.get(&url).timeout(Duration::from_secs(4)).send().await
            && resp.status().is_success()
            && let Ok(text) = resp.text().await
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(id) = val.get("id").and_then(|v| v.as_str())
        {
            let mut g = state.write().await;
            g.known_names
                .insert(id.replace('-', "").to_ascii_lowercase(), name.to_owned());
            return Some(text);
        }
    }

    // Фолбек на offline UUID (щоб пізніше ми знали ім'я цього UUID і підтягнули скін!)
    let off_uuid = crate::auth::offline_player_uuid(name)
        .simple()
        .to_string()
        .to_ascii_lowercase();
    {
        let mut g = state.write().await;
        g.known_names.insert(off_uuid.clone(), name.to_owned());
    }
    Some(serde_json::json!({ "id": off_uuid, "name": name }).to_string())
}

async fn fetch_raw_profile(http: &reqwest::Client, url: &str) -> Option<String> {
    let resp = http
        .get(url)
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .ok()?;
    if resp.status() != reqwest::StatusCode::OK {
        return None;
    }
    let text = resp.text().await.ok()?;
    if text.trim().is_empty() || !text.contains("textures") {
        return None;
    }
    // Перепідписуємо property `textures` нашим локальним RSA-ключем (#30),
    // щоб authlib-injector / Minecraft 1.21+ приймали проксійовані профілі Mojang і Ely.by!
    Some(resign_profile_textures(&text).unwrap_or(text))
}

fn resign_profile_textures(raw_json: &str) -> Option<String> {
    let mut val: serde_json::Value = serde_json::from_str(raw_json).ok()?;
    let props = val.get_mut("properties")?.as_array_mut()?;
    for prop in props.iter_mut() {
        if prop.get("name").and_then(|v| v.as_str()) == Some("textures")
            && let Some(encoded) = prop.get("value").and_then(|v| v.as_str())
        {
            let sig = yggdrasil_rsa_sha1_sign(encoded.as_bytes());
            if let Some(obj) = prop.as_object_mut() {
                obj.insert("signature".into(), serde_json::Value::String(sig));
            }
        }
    }
    serde_json::to_string(&val).ok()
}

async fn proxy_external_profile_by_name(
    http: &reqwest::Client,
    name: &str,
    target_uuid: &str,
) -> Option<String> {
    // 1. Mojang
    if let Some(hit) = lookup_mojang_skin_by_name(http, name).await {
        return Some(build_signed_profile_json(target_uuid, name, &hit.texture_url, hit.model));
    }
    // 2. Ely.by
    if let Some(hit) = lookup_ely_skin_by_name(http, name).await {
        return Some(build_signed_profile_json(target_uuid, name, &hit.texture_url, hit.model));
    }
    None
}

fn build_signed_profile_json(
    uuid_nodash: &str,
    name: &str,
    skin_url: &str,
    model: SkinModel,
) -> String {
    let mut skin_obj = serde_json::Map::new();
    skin_obj.insert("url".into(), serde_json::Value::String(skin_url.to_owned()));
    if model == SkinModel::Slim {
        skin_obj.insert("metadata".into(), serde_json::json!({ "model": "slim" }));
    }
    let payload = serde_json::json!({
        "timestamp": Utc::now().timestamp_millis(),
        "profileId": uuid_nodash,
        "profileName": name,
        "textures": {
            "SKIN": skin_obj
        }
    });
    let encoded = B64.encode(payload.to_string().as_bytes());
    let signature = yggdrasil_rsa_sha1_sign(encoded.as_bytes());
    serde_json::json!({
        "id": uuid_nodash,
        "name": name,
        "properties": [{
            "name": "textures",
            "value": encoded,
            "signature": signature
        }]
    })
    .to_string()
}

async fn write_http_json(
    socket: &mut tokio::net::TcpStream,
    code: u16,
    body: &str,
) -> std::io::Result<()> {
    write_http_bytes(socket, code, "application/json; charset=utf-8", body.as_bytes()).await
}

async fn write_http_bytes(
    socket: &mut tokio::net::TcpStream,
    code: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        _ => "Not Found",
    };
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(header.as_bytes()).await?;
    socket.write_all(body).await?;
    socket.flush().await
}


async fn load_compatible_texture_png(path: &Path, allow_hd: bool, is_cape: bool) -> Option<Vec<u8>> {
    if allow_hd {
        return tokio::fs::read(path).await.ok();
    }
    let suffix = if is_cape { "_mc64x32.png" } else { "_mc64.png" };
    let stem = path.file_stem()?.to_str()?;
    let compat_path = path.with_file_name(format!("{stem}{suffix}"));
    if compat_path.is_file()
        && let Ok(bytes) = tokio::fs::read(&compat_path).await
    {
        return Some(bytes);
    }

    let raw = tokio::fs::read(path).await.ok()?;
    let converted = tokio::task::spawn_blocking(move || -> Option<(bool, Vec<u8>)> {
        let img = image::load_from_memory_with_format(&raw, ImageFormat::Png).ok()?;
        let (w, h) = img.dimensions();
        let (target_w, target_h) = if is_cape {
            if w <= 64 && h <= 32 {
                return Some((false, raw));
            }
            (64u32, 32u32)
        } else {
            if w <= 64 && h <= 64 {
                return Some((false, raw));
            }
            (64u32, if h * 2 == w { 32u32 } else { 64u32 })
        };
        let resized = image::imageops::resize(
            &img.to_rgba8(),
            target_w,
            target_h,
            image::imageops::FilterType::Triangle,
        );
        let mut buf = Cursor::new(Vec::new());
        resized.write_to(&mut buf, ImageFormat::Png).ok()?;
        Some((true, buf.into_inner()))
    })
    .await
    .ok()
    .flatten()?;

    if converted.0 {
        let _ = atomic::write_bytes(&compat_path, &converted.1).await;
    }
    Some(converted.1)
}

async fn write_http_empty(socket: &mut tokio::net::TcpStream, code: u16) -> std::io::Result<()> {
    let reason = match code {
        204 => "No Content",
        _ => "Not Found",
    };
    let header = format!("HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    socket.write_all(header.as_bytes()).await?;
    socket.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use exm_core::model::{AccountId, AccountKind};
    use uuid::Uuid;

    fn extract_textures_json(profile_json: &str) -> serde_json::Value {
        let parsed: serde_json::Value = serde_json::from_str(profile_json).expect("profile json");
        let b64 = parsed["properties"][0]["value"].as_str().expect("textures value");
        let raw = B64.decode(b64).expect("decode b64");
        serde_json::from_slice(&raw).expect("textures json")
    }

    #[tokio::test]
    async fn instance_override_wins_and_falls_back_cleanly() {
        let dir = std::env::temp_dir().join(format!("exm_skin_ov_{}", Uuid::new_v4()));
        let paths = AppPaths::from_root(dir);
        let http = reqwest::Client::new();
        let srv = LocalSkinServer::start(paths, http.clone()).await.expect("start");
        let player_uuid = Uuid::new_v4();
        let uid = player_uuid.simple().to_string().to_ascii_lowercase();
        let acc = AccountProfile {
            id: AccountId::new(),
            kind: AccountKind::Offline,
            username: "Steve".into(),
            player_uuid,
            skin_url: None,
            skin_id: Some("global-skin".into()),
            skin_model: SkinModel::Classic,
            cape_id: Some("global-cape".into()),
            avatar_path: None,
            is_default: true,
            last_used: None,
        };
        srv.sync_accounts(&[acc.clone()]).await;
        srv.set_allow_hd(true).await;

        // 1. Без override — глобальний скін і плащ.
        let p0 = resolve_profile_by_uuid(&uid, srv.port, &srv.state, &http)
            .await
            .expect("profile");
        let t0 = extract_textures_json(&p0);
        let u0 = t0["textures"]["SKIN"]["url"].as_str().unwrap();
        assert!(u0.contains("global-skin.png?v="));
        assert!(t0["textures"]["CAPE"]["url"].as_str().unwrap().contains("global-cape.png?v="));
        assert!(t0["textures"]["SKIN"].get("metadata").is_none());

        // 2. Перевизначено лише скін (+ Slim) — плащ лишається глобальним, версія URL зростає (#19).
        srv.set_instance_override(player_uuid, Some("rpg-skin".into()), Some(SkinModel::Slim), None)
            .await;
        // Повторний sync_accounts не повинен скидати активний override.
        srv.sync_accounts(&[acc]).await;
        let p1 = resolve_profile_by_uuid(&uid, srv.port, &srv.state, &http)
            .await
            .expect("profile");
        let t1 = extract_textures_json(&p1);
        let u1 = t1["textures"]["SKIN"]["url"].as_str().unwrap();
        assert!(u1.contains("rpg-skin.png?v="));
        assert_ne!(u0, u1);
        assert_eq!(t1["textures"]["SKIN"]["metadata"]["model"], "slim");
        assert!(t1["textures"]["CAPE"]["url"].as_str().unwrap().contains("global-cape.png?v="));

        // 3. Очищення override повертає глобальний скін і плащ.
        srv.clear_instance_override().await;
        let p2 = resolve_profile_by_uuid(&uid, srv.port, &srv.state, &http)
            .await
            .expect("profile");
        let t2 = extract_textures_json(&p2);
        let u2 = t2["textures"]["SKIN"]["url"].as_str().unwrap();
        assert!(u2.contains("global-skin.png?v="));
        assert_ne!(u0, u2);
        assert!(t2["textures"]["CAPE"]["url"].as_str().unwrap().contains("global-cape.png?v="));
    }
}

