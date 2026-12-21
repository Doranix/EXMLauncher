//! Система скінів EXMLauncher: Гардероб, онлайн-пошук та вбудований Yggdrasil HTTP Skin Server.

pub mod online;
pub mod rsa;
pub mod server;
pub mod wardrobe;

pub use online::search_online_skins;
pub use server::LocalSkinServer;
pub use wardrobe::{
    WardrobeManager, detect_skin_model, is_valid_skin_dimensions, render_body_preview_png,
    render_cape_preview_png, render_head_avatar_png,
};

use std::path::{Path, PathBuf};

use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::atomic;

/// завантаження HD-скінів (128×128, 256×256, 512×512) у `SkinTextureDownloader` Minecraft
/// без сторонніх модів у `mods/`.
const HDSKINS_AGENT_JAR_BYTES: &[u8] = include_bytes!("../../assets/exm-hdskins-agent.jar");

/// Розпаковує вбудований `exm-hdskins-agent.jar` у `dest` (оновлює лише якщо файл відсутній або відрізняється).
pub async fn ensure_hdskins_agent_jar(dest: &Path) -> CoreResult<PathBuf> {
    if let Ok(existing) = tokio::fs::read(dest).await
        && existing == HDSKINS_AGENT_JAR_BYTES
    {
        return Ok(dest.to_path_buf());
    }
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| CoreError::io(parent, e))?;
    }
    atomic::write_bytes(dest, HDSKINS_AGENT_JAR_BYTES).await?;
    Ok(dest.to_path_buf())
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::time::Duration;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;
    use image::{ImageFormat, Rgba, RgbaImage};
    use num_bigint::BigUint;
    use sha1::Sha1;
    use sha2::Digest;
    use exm_core::model::{AccountProfile, SkinModel};
    use exm_core::paths::AppPaths;
    use super::rsa::YGGDRASIL_RSA_N_HEX;
    use uuid::Uuid;

    #[tokio::test]
    async fn imports_hd_skin_extracts_avatar_and_serves_yggdrasil() {
        let dir = std::env::temp_dir().join(format!("exm_skins_{}", Uuid::new_v4()));
        let paths = AppPaths::from_root(dir.clone());
        paths.ensure_layout().await.unwrap();

        // Створюємо синтетичний HD 128×128 скін (прозорі крайні пікселі руки → Slim)
        let mut img = RgbaImage::from_pixel(128, 128, Rgba([60, 140, 220, 255]));
        img.put_pixel(54 * 2, 20 * 2, Rgba([0, 0, 0, 0]));
        img.put_pixel(55 * 2, 20 * 2, Rgba([0, 0, 0, 0]));
        let mut png_bytes = Cursor::new(Vec::new());
        img.write_to(&mut png_bytes, ImageFormat::Png).unwrap();

        let mgr = WardrobeManager::new(paths.clone());
        let item = mgr
            .import_skin_bytes("Hero HD".into(), png_bytes.into_inner(), None, "Test".into())
            .await
            .expect("import hd skin");

        assert!(item.is_hd);
        assert_eq!(item.width, 128);
        assert_eq!(item.height, 128);
        assert_eq!(item.model, SkinModel::Slim);
        assert!(item.avatar_path.is_file());
        let prev_path = item.preview_path.as_ref().expect("body preview generated");
        assert!(prev_path.is_file());
        let prev_img = image::open(prev_path).expect("valid preview png");
        assert_eq!(prev_img.width(), 128);
        assert_eq!(prev_img.height(), 256);

        // Перевіряємо вбудований локальний Yggdrasil сервер
        let http = exm_net::net_job::build_http_client(Duration::from_secs(3)).unwrap();
        let server = LocalSkinServer::start(paths, http.clone()).await.unwrap();
        let test_uuid = crate::auth::offline_player_uuid("TestHero");
        server
            .sync_accounts(&[AccountProfile {
                id: exm_core::model::AccountId::new(),
                kind: exm_core::model::AccountKind::Offline,
                username: "TestHero".into(),
                player_uuid: test_uuid,
                skin_url: None,
                skin_id: Some(item.id.clone()),
                skin_model: SkinModel::Slim,
                cape_id: None,
                avatar_path: Some(item.avatar_path.clone()),
                is_default: true,
                last_used: None,
            }])
            .await;

        let root_resp = http.get(server.api_root_url()).send().await.unwrap();
        assert_eq!(root_resp.status(), reqwest::StatusCode::OK);
        let root_json: serde_json::Value = root_resp.json().await.unwrap();
        assert!(root_json["signaturePublickey"].as_str().unwrap().contains("BEGIN PUBLIC KEY"));

        // Перевіряємо Minecraft 26.x Service Discovery + PublicKeys
        let disc_url = format!(
            "{}/https/discovery.minecraftservices.com/minecraft/client",
            server.api_root_url()
        );
        let disc_json: serde_json::Value = http.get(&disc_url).send().await.unwrap().json().await.unwrap();
        assert!(disc_json["session"]["endpoints"]["getProfileById"]["uri"]
            .as_str()
            .unwrap()
            .contains("/sessionserver/session/minecraft/profile/"));
        let pk_url = format!("{}/publickeys", server.api_root_url());
        let pk_json: serde_json::Value = http.get(&pk_url).send().await.unwrap().json().await.unwrap();
        assert!(!pk_json["profilePropertyKeys"][0]["publicKey"].as_str().unwrap().is_empty());

        let prof_url = format!(
            "{}/sessionserver/session/minecraft/profile/{}",
            server.api_root_url(),
            test_uuid.simple()
        );
        let prof_resp = http.get(&prof_url).send().await.unwrap();
        assert_eq!(prof_resp.status(), reqwest::StatusCode::OK);
        let prof_json: serde_json::Value = prof_resp.json().await.unwrap();
        assert_eq!(prof_json["name"], "TestHero");

        // Перевіряємо валідність RSA-SHA1 підпису (sig^e mod n == PKCS#1 v1.5 SHA-1 EM)
        let prop = &prof_json["properties"][0];
        let val_str = prop["value"].as_str().expect("textures value");
        let sig_b64 = prop["signature"].as_str().expect("textures signature");
        let sig_bytes = B64.decode(sig_b64).expect("valid base64 sig");
        assert_eq!(sig_bytes.len(), 256);
        let sig_num = BigUint::from_bytes_be(&sig_bytes);
        let n = BigUint::parse_bytes(YGGDRASIL_RSA_N_HEX.as_bytes(), 16).unwrap();
        let e = BigUint::from(65537u32);
        let recovered = sig_num.modpow(&e, &n).to_bytes_be();
        let expected_sha1 = Sha1::digest(val_str.as_bytes());
        assert!(recovered.ends_with(&expected_sha1));

        // Без HD-мода сервер автоматично віддає сумісний 64×64 PNG для ванільного SkinTextureDownloader
        let tex_url = format!("{}/textures/skin/{}.png", server.api_root_url(), item.id);
        let tex_resp = http.get(&tex_url).send().await.unwrap();
        assert_eq!(tex_resp.status(), reqwest::StatusCode::OK);
        let tex_bytes = tex_resp.bytes().await.unwrap();
        let served_64 = image::load_from_memory(&tex_bytes).unwrap();
        assert_eq!((served_64.width(), served_64.height()), (64, 64));

        // З HD-модом віддає повний 128×128 HD оригінал
        server.set_allow_hd(true).await;
        let tex_hd_bytes = http.get(&tex_url).send().await.unwrap().bytes().await.unwrap();
        let served_hd = image::load_from_memory(&tex_hd_bytes).unwrap();
        assert_eq!((served_hd.width(), served_hd.height()), (128, 128));

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn unpacks_embedded_hdskins_agent_jar() {
        let dir = std::env::temp_dir().join(format!("exm_hdagent_{}", Uuid::new_v4()));
        let paths = AppPaths::from_root(dir.clone());
        let jar_path = ensure_hdskins_agent_jar(&paths.hdskins_agent_jar())
            .await
            .expect("unpack hdskins agent jar");
        assert!(jar_path.is_file());
        let bytes = tokio::fs::read(&jar_path).await.unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"), "valid jar/zip header");
        assert_eq!(bytes, HDSKINS_AGENT_JAR_BYTES);
        // Ідемпотентний повторний виклик
        let jar_path_2 = ensure_hdskins_agent_jar(&paths.hdskins_agent_jar())
            .await
            .expect("idempotent unpack");
        assert_eq!(jar_path, jar_path_2);
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
