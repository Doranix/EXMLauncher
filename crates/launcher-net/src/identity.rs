//! Криптографічна ідентичність вузла (Ed25519 для `iroh` P2P/Relay), глобальний Friend Code
//! (`EXM-<base64url-pubkey>`) та локальний список друзів (`friends.json`).

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::atomic;
use launcher_core::model::{
    FriendCode, FriendNode, FriendshipState, NodeId, PresenceStatus, WorldSessionId,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalIdentity {
    pub node_id: NodeId,
    pub display_name: String,
    pub friend_code: FriendCode,
    pub public_key: [u8; 32],
    /// 32-байтний Ed25519 seed для `iroh::SecretKey` у base64url (права `0600` на Unix).
    #[serde(default)]
    secret_seed_b64: String,
}

impl LocalIdentity {
    /// Повертає `iroh::SecretKey` для підняття глобального P2P/Relay ендпоінта.
    pub fn iroh_secret_key(&self) -> CoreResult<iroh::SecretKey> {
        let bytes = URL_SAFE_NO_PAD
            .decode(self.secret_seed_b64.trim())
            .map_err(|_| CoreError::Internal("некоректний Ed25519 seed в identity.json".into()))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| CoreError::Internal("довжина Ed25519 seed != 32 байти".into()))?;
        Ok(iroh::SecretKey::from_bytes(&arr))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteToken {
    pub node_id: NodeId,
    pub host_name: String,
    pub endpoint: String,
    /// Глобальний 32-байтний Ed25519 `EndpointId` хоста (`iroh`, base64url) для P2P/Relay через інтернет.
    #[serde(default)]
    pub iroh_public_key: Option<String>,
    pub session_id: WorldSessionId,
    pub world_name: String,
    pub minecraft_version: String,
    pub sync_manifest_sha256: Option<String>,
}

impl InviteToken {
    pub fn encode(&self) -> CoreResult<String> {
        let json = serde_json::to_vec(self)?;
        Ok(format!("EXM-JOIN-{}", URL_SAFE_NO_PAD.encode(json)))
    }

    pub fn decode(raw: &str) -> CoreResult<Self> {
        let trimmed = raw.trim();
        let payload = trimmed.strip_prefix("EXM-JOIN-").ok_or_else(|| {
            CoreError::InvalidConfig("код запрошення має починатися з EXM-JOIN-".into())
        })?;
        let bytes = URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|e| CoreError::InvalidConfig(format!("некоректний код запрошення: {e}")))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Витягує 32-байтний публічний ключ хоста для `iroh`, якщо присутній у токені.
    pub fn iroh_key_bytes(&self) -> Option<[u8; 32]> {
        let raw = self.iroh_public_key.as_deref()?.trim();
        let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
        bytes.try_into().ok()
    }
}

/// Завантажує або генерує нову пару ключів Ed25519 (`iroh::SecretKey`) у `identity.json`.
pub async fn load_or_create_identity(path: &Path) -> CoreResult<LocalIdentity> {
    if let Ok(raw) = tokio::fs::read_to_string(path).await
        && let Ok(mut id) = serde_json::from_str::<LocalIdentity>(&raw)
        && let Ok(sk) = id.iroh_secret_key()
    {
        // Синхронізуємо публічний ключ і глобальний Friend Code на випадок оновлення формату.
        let pub_bytes: [u8; 32] = *sk.public().as_bytes();
        let expected_code = derive_friend_code(&pub_bytes);
        let expected_node = NodeId(hex::encode(&pub_bytes[..16]));
        if id.public_key != pub_bytes
            || id.friend_code != expected_code
            || id.node_id != expected_node
        {
            id.public_key = pub_bytes;
            id.friend_code = expected_code;
            id.node_id = expected_node;
            let _ = save_identity(path, &id).await;
        }
        return Ok(id);
    }

    let rng = SystemRandom::new();
    let mut seed = [0u8; 32];
    rng.fill(&mut seed)
        .map_err(|_| CoreError::Internal("не вдалося згенерувати випадковий Ed25519 seed".into()))?;
    let sk = iroh::SecretKey::from_bytes(&seed);
    let pub_bytes: [u8; 32] = *sk.public().as_bytes();

    let friend_code = derive_friend_code(&pub_bytes);
    let display_name = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "EXMPlayer".into());

    let identity = LocalIdentity {
        node_id: NodeId(hex::encode(&pub_bytes[..16])),
        display_name,
        friend_code,
        public_key: pub_bytes,
        secret_seed_b64: URL_SAFE_NO_PAD.encode(seed),
    };

    save_identity(path, &identity).await?;
    Ok(identity)
}

pub async fn save_identity(path: &Path, identity: &LocalIdentity) -> CoreResult<()> {
    atomic::write_json(path, identity).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).await;
    }
    Ok(())
}

/// Глобально маршрутизований Friend Code `EXM-<base64url(Ed25519 pubkey)>`,
/// за яким будь-який лаунчер у світі знаходить вузол через `iroh` (Pkarr/DNS + DERP relay).
pub fn derive_friend_code(public_key: &[u8; 32]) -> FriendCode {
    FriendCode(format!("EXM-{}", URL_SAFE_NO_PAD.encode(public_key)))
}

/// Декодує глобальний Friend Code (`EXM-<base64url>` або сирий `iroh::PublicKey`, опційно `@Ім'я`).
pub fn parse_friend_code(raw: &str) -> CoreResult<([u8; 32], FriendCode, Option<String>)> {
    let trimmed = raw.trim();
    let (code_part, custom_name) = match trimmed.split_once('@') {
        Some((c, n)) => (
            c.trim(),
            Some(n.trim().to_owned()).filter(|s| !s.is_empty()),
        ),
        None => (trimmed, None),
    };

    // 1. Стандартний формат EXM-<base64url(32 bytes)>
    if let Some(payload) = code_part
        .strip_prefix("EXM-")
        .or_else(|| code_part.strip_prefix("exm-"))
    {
        if payload.len() <= 12 && payload.contains('-') {
            return Err(CoreError::InvalidConfig(
                "Застарілий короткий код (лише для LAN). Попросіть друга скопіювати оновлений глобальний Friend Code із EXMLauncher v0.2+."
                    .into(),
            ));
        }
        if let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload)
            && let Ok(arr) = <[u8; 32]>::try_from(bytes.as_slice())
            && iroh::PublicKey::from_bytes(&arr).is_ok()
        {
            return Ok((arr, derive_friend_code(&arr), custom_name));
        }
    }

    // 2. Фолбек: сирий hex/z32 ключ `iroh::PublicKey`
    if let Ok(pk) = code_part.parse::<iroh::PublicKey>() {
        let arr: [u8; 32] = *pk.as_bytes();
        return Ok((arr, derive_friend_code(&arr), custom_name));
    }

    Err(CoreError::InvalidConfig(
        "Некоректний Friend Code. Скопіюйте повний код друга (починається з EXM-…) із вкладки «Друзі»."
            .into(),
    ))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct FriendsFile {
    #[serde(default = "one")]
    format_version: u32,
    #[serde(default)]
    friends: Vec<FriendNode>,
}

fn one() -> u32 {
    1
}

pub async fn load_friends(path: &Path) -> CoreResult<Vec<FriendNode>> {
    match tokio::fs::read_to_string(path).await {
        Ok(raw) => Ok(serde_json::from_str::<FriendsFile>(&raw)?.friends),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(CoreError::io(path, err)),
    }
}

pub async fn save_friends(path: &Path, friends: &[FriendNode]) -> CoreResult<()> {
    let file = FriendsFile {
        format_version: 2,
        friends: friends.to_vec(),
    };
    atomic::write_json(path, &file).await
}

/// Створює вихідний запит на дружбу (`OutgoingPending`) за глобальним Friend Code.
pub fn friend_from_code(code: FriendCode) -> CoreResult<FriendNode> {
    let (pub_key, clean_code, custom_name) = parse_friend_code(&code.0)?;
    let short_tag = hex::encode(&pub_key[..3]).to_ascii_uppercase();
    let display_name = custom_name.unwrap_or_else(|| format!("Гравець #{short_tag}"));

    Ok(FriendNode {
        node_id: NodeId(hex::encode(&pub_key[..16])),
        display_name,
        friend_code: clean_code,
        public_key: pub_key,
        relation: FriendshipState::OutgoingPending,
        added_at: Utc::now(),
        presence: PresenceStatus::Offline,
        open_world: None,
        last_seen: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn generates_ed25519_identity_and_roundtrips_invite() {
        let dir = std::env::temp_dir().join(format!("exm_id_test_{}", Uuid::new_v4()));
        let path = dir.join("identity.json");
        let id1 = load_or_create_identity(&path).await.unwrap();
        let id2 = load_or_create_identity(&path).await.unwrap();
        assert_eq!(id1.friend_code, id2.friend_code);
        assert!(id1.friend_code.0.starts_with("EXM-"));
        assert_eq!(id1.friend_code.0.len(), 47);

        let (parsed_key, parsed_code, custom) =
            parse_friend_code(&format!("{}@Alex", id1.friend_code.0)).unwrap();
        assert_eq!(parsed_key, id1.public_key);
        assert_eq!(parsed_code, id1.friend_code);
        assert_eq!(custom.as_deref(), Some("Alex"));

        let token = InviteToken {
            node_id: id1.node_id,
            host_name: "N1nd0r".into(),
            endpoint: "192.168.1.10:42311".into(),
            iroh_public_key: Some(URL_SAFE_NO_PAD.encode(id1.public_key)),
            session_id: WorldSessionId::new(),
            world_name: "Survival".into(),
            minecraft_version: "1.21.4".into(),
            sync_manifest_sha256: Some("abc123".into()),
        };
        let encoded = token.encode().unwrap();
        let decoded = InviteToken::decode(&encoded).unwrap();
        assert_eq!(decoded.endpoint, "192.168.1.10:42311");
        assert_eq!(decoded.iroh_key_bytes(), Some(id1.public_key));
        assert_eq!(decoded.world_name, "Survival");

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
