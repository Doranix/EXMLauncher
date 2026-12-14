//! Криптографічна ідентичність вузла (Ed25519 через `ring`), Friend Code (`EXM-XXXX-XXXX`)
//! та локальний список друзів (`friends.json`).

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::atomic;
use launcher_core::model::{FriendCode, FriendNode, NodeId, PresenceStatus, WorldSessionId};

const BASE32_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalIdentity {
    pub node_id: NodeId,
    pub display_name: String,
    pub friend_code: FriendCode,
    pub public_key: [u8; 32],
    /// PKCS#8 приватний ключ у base64url (файл має права `0600` на Unix).
    pkcs8_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteToken {
    pub node_id: NodeId,
    pub host_name: String,
    pub endpoint: String,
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
        let payload = trimmed
            .strip_prefix("EXM-JOIN-")
            .ok_or_else(|| CoreError::InvalidConfig("код запрошення має починатися з EXM-JOIN-".into()))?;
        let bytes = URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|e| CoreError::InvalidConfig(format!("некоректний код запрошення: {e}")))?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

/// Завантажує або генерує нову пару ключів Ed25519 у `identity.json`.
pub async fn load_or_create_identity(path: &Path) -> CoreResult<LocalIdentity> {
    if let Ok(raw) = tokio::fs::read_to_string(path).await
        && let Ok(id) = serde_json::from_str::<LocalIdentity>(&raw)
    {
        return Ok(id);
    }

    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| CoreError::Internal("не вдалося згенерувати ключ Ed25519".into()))?;
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| CoreError::Internal("пошкоджений ключ Ed25519".into()))?;

    let mut pub_bytes = [0u8; 32];
    pub_bytes.copy_from_slice(pair.public_key().as_ref());

    let friend_code = derive_friend_code(&pub_bytes);
    let display_name = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "EXMPlayer".into());

    let identity = LocalIdentity {
        node_id: NodeId(hex::encode(&pub_bytes[..16])),
        display_name,
        friend_code,
        public_key: pub_bytes,
        pkcs8_b64: URL_SAFE_NO_PAD.encode(pkcs8.as_ref()),
    };

    atomic::write_json(path, &identity).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).await;
    }

    Ok(identity)
}

/// Детермінований короткий Friend Code `EXM-XXXX-XXXX` із SHA-256 публічного ключа.
pub fn derive_friend_code(public_key: &[u8; 32]) -> FriendCode {
    let hash = Sha256::digest(public_key);
    let mut chars = [b'0'; 8];
    for i in 0..8 {
        chars[i] = BASE32_ALPHABET[(hash[i] & 0x1F) as usize];
    }
    let s = std::str::from_utf8(&chars).unwrap_or("00000000");
    FriendCode(format!("EXM-{}-{}", &s[..4], &s[4..8]))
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
        format_version: 1,
        friends: friends.to_vec(),
    };
    atomic::write_json(path, &file).await
}

/// Створює запис друга за кодом `EXM-XXXX-XXXX` (або `EXM-XXXX-XXXX@Ім'я`).
pub fn friend_from_code(code: FriendCode) -> CoreResult<FriendNode> {
    let raw = code.0.trim();
    let (clean_code, custom_name) = match raw.split_once('@') {
        Some((c, n)) => (c.trim().to_ascii_uppercase(), Some(n.trim().to_owned())),
        None => (raw.to_ascii_uppercase(), None),
    };
    if !clean_code.starts_with("EXM-") || clean_code.len() < 8 {
        return Err(CoreError::InvalidConfig(
            "код друга має формат EXM-XXXX-XXXX (опційно @Ім'я)".into(),
        ));
    }
    let display_name = custom_name
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Друг {}", &clean_code[4..]));

    let mut pseudo_key = [0u8; 32];
    let h = Sha256::digest(clean_code.as_bytes());
    pseudo_key.copy_from_slice(&h);

    Ok(FriendNode {
        node_id: NodeId(hex::encode(&pseudo_key[..16])),
        display_name,
        friend_code: FriendCode(clean_code),
        public_key: pseudo_key,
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
        assert_eq!(id1.friend_code.0.len(), 13);

        let token = InviteToken {
            node_id: id1.node_id,
            host_name: "N1nd0r".into(),
            endpoint: "192.168.1.10:42311".into(),
            session_id: WorldSessionId::new(),
            world_name: "Survival".into(),
            minecraft_version: "1.21.4".into(),
            sync_manifest_sha256: Some("abc123".into()),
        };
        let encoded = token.encode().unwrap();
        let decoded = InviteToken::decode(&encoded).unwrap();
        assert_eq!(decoded.endpoint, "192.168.1.10:42311");
        assert_eq!(decoded.world_name, "Survival");

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
