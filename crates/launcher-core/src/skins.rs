//! Система скінів EXMLauncher:
//! - **WardrobeManager**: локальна бібліотека скінів (64×64, 64×32, HD 128×128..512×512) і плащів (Capes),
//!   автовизначення Classic/Slim та екстракція чітких 64×64 PNG-аватарів голови з 2-м шаром (hat);
//! - **Онлайн-пошук**: за ніком гравця (Mojang Official + Ely.by) та за ключовими словами (MineSkin);
//! - **LocalSkinServer**: легкий вбудований Yggdrasil HTTP-сервер (`127.0.0.1:<port>`) для `authlib-injector`
//!   із каскадним проксіюванням скінів інших гравців (Mojang → Ely.by), щоб бачити скіни з інших лаунчерів.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::Utc;
use image::{GenericImageView, ImageFormat, Rgba, RgbaImage};
use num_bigint::BigUint;
use serde::Deserialize;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use crate::error::{CoreError, CoreResult};
use crate::fs::{atomic, safe_join};
use crate::model::{AccountProfile, CapeItem, OnlineSkinHit, SkinItem, SkinModel, WardrobeState};
use crate::paths::AppPaths;

/// Валідний DER/PEM RSA-2048 SubjectPublicKeyInfo для `authlib-injector` і `YggdrasilMinecraftSessionService`
/// (відповідає локальному ключу `YGGDRASIL_RSA_N_HEX` / `YGGDRASIL_RSA_D_HEX` для реального `SHA1withRSA` підпису).
const YGGDRASIL_PUBLIC_KEY_PEM: &str = "-----BEGIN PUBLIC KEY-----\n\
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEApG7rxPlxoK4DqbPtWQB7\n\
eGcmzu9/UKRnc6vhzKYjpPhhgpTfNJZ5HwsZp7uS8qo4Zc2W2kvb2+Sv9ig1EuQf\n\
zimx07GLjegvwAE+zXIiniKdz3xb0jFalU8MeeDspMJIY1Gfjc4pg6n20jYTRm1G\n\
hZT3ch062RMno862Ac5N4xuS5UAs44E/ZZKQHvIy7lJ9FR+adW0h+x734GxaS61W\n\
AVHIenJNFUEbCqEScUhPE4fhxDVMedrHmEOwNcRPs2sG+IO4e3y9w33ifKfGM8Wv\n\
l6iQdcTbTh253VzVpo63Z+xc5vgNTSLDRcj0aauMl5w0qe6nouDdaXc3L8FSFsez\n\
yQIDAQAB\n\
-----END PUBLIC KEY-----\n";

const YGGDRASIL_RSA_N_HEX: &str = "a46eebc4f971a0ae03a9b3ed59007b786726ceef7f50a46773abe1cca623a4f8618294df3496791f0b19a7bb92f2aa3865cd96da4bdbdbe4aff6283512e41fce29b1d3b18b8de82fc0013ecd72229e229dcf7c5bd2315a954f0c79e0eca4c24863519f8dce2983a9f6d23613466d468594f7721d3ad91327a3ceb601ce4de31b92e5402ce3813f6592901ef232ee527d151f9a756d21fb1ef7e06c5a4bad560151c87a724d15411b0aa11271484f1387e1c4354c79dac79843b035c44fb36b06f883b87b7cbdc37de27ca7c633c5af97a89075c4db4e1db9dd5cd5a68eb767ec5ce6f80d4d22c345c8f469ab8c979c34a9eea7a2e0dd6977372fc15216c7b3c9";

const YGGDRASIL_RSA_D_HEX: &str = "9b3527ce513573d94d13ce05e6d091bae082bd294b1f2f4f86db62d2ecaf10747275f3578c27cc4405123e44cb3bca78597f6938bc09d6d151562435949347822dd0f064d1b92cc48593a757fcb7b8542c694094db1e42c6544b0e6fc46ef003abdbcba2ea4a3d411cfce695e3101a54d47b8c7712a8fb6f9b2aee995dc61eead08859df6dd3589d185fb10f8a3550ada7d93d1da2eec2ae0f848ca532b9eb29303071ca4353513de231988390cd6a8341700bc9a6843a6e276e21697652fdb1292f84030ea2aaa51b2fc2ccb1250499586fd53e391362efb5ec9ff05eb07d819385a073adc8b9cb44fdb294f79dc85657a22ca2a1012b6f8493a8d29b620a5";

/// Обчислює криптографічно валідний `SHA1withRSA` (RSASSA-PKCS1-v1_5) підпис для Yggdrasil `properties[0].signature`,
/// який приймає `YggdrasilMinecraftSessionService` у Minecraft 1.7..1.21..26.4.
fn yggdrasil_rsa_sha1_sign(data: &[u8]) -> String {
    const SHA1_DER_PREFIX: [u8; 15] = [
        0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14,
    ];
    let digest = Sha1::digest(data);
    let mut em = Vec::with_capacity(256);
    em.push(0x00);
    em.push(0x01);
    em.resize(256 - 1 - SHA1_DER_PREFIX.len() - digest.len(), 0xFF);
    em.push(0x00);
    em.extend_from_slice(&SHA1_DER_PREFIX);
    em.extend_from_slice(&digest);

    let m = BigUint::from_bytes_be(&em);
    let n = BigUint::parse_bytes(YGGDRASIL_RSA_N_HEX.as_bytes(), 16).expect("valid RSA N");
    let d = BigUint::parse_bytes(YGGDRASIL_RSA_D_HEX.as_bytes(), 16).expect("valid RSA D");
    let sig_bytes = m.modpow(&d, &n).to_bytes_be();
    let mut padded = vec![0u8; 256usize.saturating_sub(sig_bytes.len())];
    padded.extend_from_slice(&sig_bytes);
    B64.encode(padded)
}

const PROXY_CACHE_TTL: Duration = Duration::from_secs(600);

/// Вбудований zero-dependency Java-агент (Java 8..25), який пасивно розблоковує
/// завантаження HD-скінів (128×128, 256×256, 512×512) у `SkinTextureDownloader` Minecraft
/// без сторонніх модів у `mods/`.
const HDSKINS_AGENT_JAR_BYTES: &[u8] = include_bytes!("../assets/exm-hdskins-agent.jar");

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

// ───────────────────── 1. Локальний Гардероб (PNG, HD, Аватари) ─────────────────────

#[derive(Debug, Clone)]
pub struct WardrobeManager {
    paths: AppPaths,
}

impl WardrobeManager {
    pub fn new(paths: AppPaths) -> Self {
        Self { paths }
    }

    pub async fn load(&self) -> CoreResult<WardrobeState> {
        let index = self.paths.skins_index_file();
        let mut state: WardrobeState = match tokio::fs::read_to_string(&index).await {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => WardrobeState::default(),
            Err(err) => return Err(CoreError::io(&index, err)),
        };
        // Прибираємо записи, чиї файли було видалено вручну.
        state.skins.retain(|s| s.file_path.is_file());
        state.capes.retain(|c| c.file_path.is_file());
        Ok(state)
    }

    pub async fn save_state(&self, state: &WardrobeState) -> CoreResult<()> {
        tokio::fs::create_dir_all(self.paths.skins_dir())
            .await
            .map_err(|e| CoreError::io(self.paths.skins_dir(), e))?;
        atomic::write_json(&self.paths.skins_index_file(), state).await
    }

    async fn save(&self, state: &WardrobeState) -> CoreResult<()> {
        self.save_state(state).await
    }

    /// Одноразово додає у Гардероб фірмовий комплект v3 «Кібер-розвідник: Аркан-Техно HD» (512×512 HD + окремий плащ 256×128).
    /// Повертає `(skin_id, cape_id)`, якщо комплект щойно додано.
    pub async fn ensure_signature_hd_wardrobe(&self) -> CoreResult<Option<(String, String)>> {
        const TARGET_VER: u32 = 4;
        let state = self.load().await?;
        if state.signature_version >= TARGET_VER {
            return Ok(None);
        }
        let skin_png = crate::skins_preset::generate_cyber_mystic_skin_512()?;
        let cape_png = crate::skins_preset::generate_cyber_mystic_cape_256()?;
        let skin = self
            .import_skin_bytes(
                "Кібер-розвідник: Аркан-Техно".into(),
                skin_png,
                Some(SkinModel::Classic),
                "EXM Studio HD".into(),
            )
            .await?;
        let cape = self
            .import_cape_bytes("Арканна мантія EXM".into(), cape_png)
            .await?;

        let mut updated = self.load().await?;
        updated.signature_seeded = true;
        updated.signature_version = TARGET_VER;
        self.save_state(&updated).await?;
        Ok(Some((skin.id, cape.id)))
    }

    /// Імпортує PNG-скін із байтів (64×64, 64×32 або HD 128×128..512×512), генерує аватар голови.
    pub async fn import_skin_bytes(
        &self,
        name: String,
        png_bytes: Vec<u8>,
        model_override: Option<SkinModel>,
        source_label: String,
    ) -> CoreResult<SkinItem> {
        let skins_dir = self.paths.skins_dir();
        tokio::fs::create_dir_all(&skins_dir)
            .await
            .map_err(|e| CoreError::io(&skins_dir, e))?;

        struct DecodedSkinImport {
            id: String,
            width: u32,
            height: u32,
            model: SkinModel,
            avatar_png: Vec<u8>,
            preview_png: Vec<u8>,
            raw_png: Vec<u8>,
        }

        let decoded = tokio::task::spawn_blocking(move || -> CoreResult<DecodedSkinImport> {
            let img = image::load_from_memory_with_format(&png_bytes, ImageFormat::Png)
                .map_err(|e| {
                    CoreError::InvalidConfig(format!("некоректний PNG-файл скіна: {e}"))
                })?;
            let (w, h) = img.dimensions();
            if !is_valid_skin_dimensions(w, h) {
                return Err(CoreError::InvalidConfig(format!(
                    "непідтримуваний розмір скіна {w}×{h} (потрібно 64×64, 64×32 або HD 128×128 / 256×256 / 512×512)"
                )));
            }
            let rgba = img.to_rgba8();
            let model = model_override.unwrap_or_else(|| detect_skin_model(&rgba));
            let avatar_png = render_head_avatar_png(&rgba)?;
            let preview_png = render_body_preview_png(&rgba, model)?;
            let hash = hex::encode(Sha256::digest(&png_bytes));
            let short_id = hash[..16].to_owned();
            Ok(DecodedSkinImport {
                id: short_id,
                width: w,
                height: h,
                model,
                avatar_png,
                preview_png,
                raw_png: png_bytes,
            })
        })
        .await
        .map_err(|e| CoreError::Internal(format!("збій декодування скіна: {e}")))??;

        let id = decoded.id;
        let file_path = safe_join(&skins_dir, Path::new(&format!("{id}.png")))?;
        let avatar_path = safe_join(&skins_dir, Path::new(&format!("{id}_avatar.png")))?;
        let preview_path = safe_join(&skins_dir, Path::new(&format!("{id}_preview.png")))?;
        atomic::write_bytes(&file_path, &decoded.raw_png).await?;
        atomic::write_bytes(&avatar_path, &decoded.avatar_png).await?;
        atomic::write_bytes(&preview_path, &decoded.preview_png).await?;

        let mut state = self.load().await?;
        let clean_name = name.trim();
        let display_name = if clean_name.is_empty() {
            format!("Скін {id}")
        } else {
            clean_name.to_owned()
        };

        let item = SkinItem {
            id: id.clone(),
            name: display_name,
            model: decoded.model,
            file_path,
            avatar_path,
            preview_path: Some(preview_path),
            width: decoded.width,
            height: decoded.height,
            is_hd: decoded.width > 64,
            source_label,
            created_at: Utc::now(),
        };

        state.skins.retain(|s| s.id != id);
        state.skins.insert(0, item.clone());
        self.save(&state).await?;
        Ok(item)
    }

    pub async fn import_skin_file(
        &self,
        path: &Path,
        model_override: Option<SkinModel>,
    ) -> CoreResult<SkinItem> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| CoreError::io(path, e))?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Мій скін")
            .to_owned();
        self.import_skin_bytes(name, bytes, model_override, "Локальний файл".into())
            .await
    }

    /// Імпортує PNG-плащ (64×32, 128×64, 256×128, 512×256 або 22×17).
    pub async fn import_cape_bytes(&self, name: String, png_bytes: Vec<u8>) -> CoreResult<CapeItem> {
        let capes_dir = self.paths.capes_dir();
        tokio::fs::create_dir_all(&capes_dir)
            .await
            .map_err(|e| CoreError::io(&capes_dir, e))?;

        struct DecodedCapeImport {
            id: String,
            width: u32,
            height: u32,
            preview_png: Vec<u8>,
            raw_png: Vec<u8>,
        }

        let decoded = tokio::task::spawn_blocking(move || -> CoreResult<DecodedCapeImport> {
            let img = image::load_from_memory_with_format(&png_bytes, ImageFormat::Png)
                .map_err(|e| {
                    CoreError::InvalidConfig(format!("некоректний PNG-файл плаща: {e}"))
                })?;
            let (w, h) = img.dimensions();
            let valid = (w >= 22 && h >= 17 && w <= 1024 && h <= 512)
                && (w == h * 2 || (w == 22 && h == 17));
            if !valid {
                return Err(CoreError::InvalidConfig(format!(
                    "непідтримуваний розмір плаща {w}×{h} (потрібно 64×32 або HD 128×64 / 256×128)"
                )));
            }
            let preview_png = render_cape_preview_png(&img.to_rgba8())?;
            let hash = hex::encode(Sha256::digest(&png_bytes));
            Ok(DecodedCapeImport {
                id: hash[..16].to_owned(),
                width: w,
                height: h,
                preview_png,
                raw_png: png_bytes,
            })
        })
        .await
        .map_err(|e| CoreError::Internal(format!("збій декодування плаща: {e}")))??;

        let id = decoded.id;
        let file_path = safe_join(&capes_dir, Path::new(&format!("{id}.png")))?;
        let preview_path = safe_join(&capes_dir, Path::new(&format!("{id}_preview.png")))?;
        atomic::write_bytes(&file_path, &decoded.raw_png).await?;
        atomic::write_bytes(&preview_path, &decoded.preview_png).await?;

        let mut state = self.load().await?;
        let clean_name = name.trim();
        let item = CapeItem {
            id: id.clone(),
            name: if clean_name.is_empty() {
                format!("Плащ {id}")
            } else {
                clean_name.to_owned()
            },
            file_path,
            preview_path: Some(preview_path),
            width: decoded.width,
            height: decoded.height,
            created_at: Utc::now(),
        };
        state.capes.retain(|c| c.id != id);
        state.capes.insert(0, item.clone());
        self.save(&state).await?;
        Ok(item)
    }

    pub async fn import_cape_file(&self, path: &Path) -> CoreResult<CapeItem> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| CoreError::io(path, e))?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Мій плащ")
            .to_owned();
        self.import_cape_bytes(name, bytes).await
    }

    pub async fn update_skin_model(&self, skin_id: &str, model: SkinModel) -> CoreResult<()> {
        let mut state = self.load().await?;
        if let Some(s) = state.skins.iter_mut().find(|s| s.id == skin_id) {
            s.model = model;
            self.save(&state).await?;
        }
        Ok(())
    }

    pub async fn remove_skin(&self, skin_id: &str) -> CoreResult<()> {
        let mut state = self.load().await?;
        if let Some(pos) = state.skins.iter().position(|s| s.id == skin_id) {
            let removed = state.skins.remove(pos);
            let _ = tokio::fs::remove_file(removed.file_path).await;
            let _ = tokio::fs::remove_file(removed.avatar_path).await;
            self.save(&state).await?;
        }
        Ok(())
    }

    pub async fn remove_cape(&self, cape_id: &str) -> CoreResult<()> {
        let mut state = self.load().await?;
        if let Some(pos) = state.capes.iter().position(|c| c.id == cape_id) {
            let removed = state.capes.remove(pos);
            let _ = tokio::fs::remove_file(removed.file_path).await;
            if let Some(pp) = removed.preview_path {
                let _ = tokio::fs::remove_file(pp).await;
            }
            self.save(&state).await?;
        }
        Ok(())
    }
}

pub fn is_valid_skin_dimensions(w: u32, h: u32) -> bool {
    (64..=1024).contains(&w) && w.is_multiple_of(64) && (h == w || h == w / 2)
}

/// Автовизначає модель `Slim` (Alex) для 64×64+ скінів, перевіряючи прозорість 2 крайніх пікселів правої руки.
pub fn detect_skin_model(img: &RgbaImage) -> SkinModel {
    let (w, h) = img.dimensions();
    if h != w {
        return SkinModel::Classic;
    }
    let scale = w / 64;
    let x1 = 54 * scale;
    let x2 = 55 * scale;
    let y = 20 * scale;
    if x2 < w && y < h && img.get_pixel(x1, y)[3] == 0 && img.get_pixel(x2, y)[3] == 0 {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    }
}

/// Вирізає обличчя + накладає 2-й шар (hat) та масштабує до чіткого 64×64 PNG (nearest-neighbor).
pub fn render_head_avatar_png(img: &RgbaImage) -> CoreResult<Vec<u8>> {
    let (w, h) = img.dimensions();
    let scale = (w / 64).max(1);
    let head_px = 8 * scale;

    let mut out = RgbaImage::new(64, 64);
    for oy in 0..64u32 {
        for ox in 0..64u32 {
            let sx = (ox * head_px) / 64;
            let sy = (oy * head_px) / 64;

            let base = *img.get_pixel((8 * scale + sx).min(w - 1), (8 * scale + sy).min(h - 1));
            let hat = *img.get_pixel((40 * scale + sx).min(w - 1), (8 * scale + sy).min(h - 1));
            let blended = alpha_over(base, hat);
            out.put_pixel(ox, oy, blended);
        }
    }

    let mut buf = Cursor::new(Vec::new());
    out.write_to(&mut buf, ImageFormat::Png)
        .map_err(|e| CoreError::Internal(format!("PNG encode avatar: {e}")))?;
    Ok(buf.into_inner())
}

/// Рендерить чітке повнозростове прев'ю персонажа спереду (`128×256` PNG, 16×32 × 8) із повним 2-м шаром
/// та нативною підтримкою HD-скінів (128×128 / 256×256 / 512×512).
pub fn render_body_preview_png(img: &RgbaImage, model: SkinModel) -> CoreResult<Vec<u8>> {
    let (w, h) = img.dimensions();
    let is_legacy = h * 2 == w;
    let s = (w / 64).max(1);
    let arm_w: u32 = if model == SkinModel::Slim { 3 } else { 4 };
    let r_arm_x: u32 = if model == SkinModel::Slim { 1 } else { 0 };
    let l_arm_x: u32 = 12;

    const ZOOM: u32 = 8;
    let mut out = RgbaImage::from_pixel(16 * ZOOM, 32 * ZOOM, Rgba([0, 0, 0, 0]));

    let mut blit = |dst_x: u32, dst_y: u32, rw: u32, rh: u32, src_x: u32, src_y: u32| {
        let out_w = rw * ZOOM;
        let out_h = rh * ZOOM;
        let tex_w = rw * s;
        let tex_h = rh * s;
        for py in 0..out_h {
            for px in 0..out_w {
                let tx = (src_x * s + (px * tex_w) / out_w).min(w - 1);
                let ty = (src_y * s + (py * tex_h) / out_h).min(h - 1);
                let src_px = *img.get_pixel(tx, ty);
                if src_px[3] == 0 {
                    continue;
                }
                let ox = dst_x * ZOOM + px;
                let oy = dst_y * ZOOM + py;
                let cur = *out.get_pixel(ox, oy);
                out.put_pixel(ox, oy, alpha_over(cur, src_px));
            }
        }
    };

    // Базовий шар (голова, торс, руки, ноги)
    blit(4, 0, 8, 8, 8, 8);
    blit(4, 8, 8, 12, 20, 20);
    blit(r_arm_x, 8, arm_w, 12, 44, 20);
    blit(l_arm_x, 8, arm_w, 12, if is_legacy { 44 } else { 36 }, if is_legacy { 20 } else { 52 });
    blit(4, 20, 4, 12, 4, 20);
    blit(8, 20, 4, 12, if is_legacy { 4 } else { 20 }, if is_legacy { 20 } else { 52 });

    // 2-й об'ємний шар поверх бази (шолом/волосся, куртка, рукави, штани)
    blit(4, 0, 8, 8, 40, 8);
    if !is_legacy {
        blit(4, 8, 8, 12, 20, 36);
        blit(r_arm_x, 8, arm_w, 12, 44, 36);
        blit(l_arm_x, 8, arm_w, 12, 52, 52);
        blit(4, 20, 4, 12, 4, 36);
        blit(8, 20, 4, 12, 4, 52);
    }

    let mut buf = Cursor::new(Vec::new());
    out.write_to(&mut buf, ImageFormat::Png)
        .map_err(|e| CoreError::Internal(format!("PNG encode preview: {e}")))?;
    Ok(buf.into_inner())
}

/// Рендерить чітке прев'ю лицьової сторони плаща (`120×192` PNG, 10×16 × 12) для картки Гардероба.
pub fn render_cape_preview_png(img: &RgbaImage) -> CoreResult<Vec<u8>> {
    let (w, h) = img.dimensions();
    let sx = w as f32 / 64.0;
    let sy = h as f32 / 32.0;
    let out_w = 120u32;
    let out_h = 192u32;
    let mut out = RgbaImage::from_pixel(out_w, out_h, Rgba([0, 0, 0, 0]));
    for oy in 0..out_h {
        for ox in 0..out_w {
            let tx = (((1.0 + (ox as f32 / out_w as f32) * 10.0) * sx) as u32).min(w - 1);
            let ty = (((1.0 + (oy as f32 / out_h as f32) * 16.0) * sy) as u32).min(h - 1);
            out.put_pixel(ox, oy, *img.get_pixel(tx, ty));
        }
    }
    let mut buf = Cursor::new(Vec::new());
    out.write_to(&mut buf, ImageFormat::Png)
        .map_err(|e| CoreError::Internal(format!("PNG encode cape preview: {e}")))?;
    Ok(buf.into_inner())
}

fn alpha_over(dst: Rgba<u8>, src: Rgba<u8>) -> Rgba<u8> {
    let sa = u32::from(src[3]);
    if sa == 0 {
        return dst;
    }
    if sa == 255 {
        return src;
    }
    let inv = 255 - sa;
    let r = (u32::from(src[0]) * sa + u32::from(dst[0]) * inv) / 255;
    let g = (u32::from(src[1]) * sa + u32::from(dst[1]) * inv) / 255;
    let b = (u32::from(src[2]) * sa + u32::from(dst[2]) * inv) / 255;
    Rgba([r as u8, g as u8, b as u8, 255])
}

// ───────────────────── 2. Онлайн-пошук скінів (Нік + Каталог) ─────────────────────

#[derive(Debug, Deserialize)]
struct MojangProfileLookup {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct SessionProfileResp {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    properties: Vec<SessionProperty>,
}

#[derive(Debug, Deserialize)]
struct SessionProperty {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
struct TexturesPayload {
    #[serde(default)]
    textures: TexturesInner,
}

#[derive(Debug, Default, Deserialize)]
struct TexturesInner {
    #[serde(rename = "SKIN")]
    skin: Option<TextureEntry>,
}

#[derive(Debug, Deserialize)]
struct TextureEntry {
    url: String,
    #[serde(default)]
    metadata: Option<TextureMeta>,
}

#[derive(Debug, Deserialize)]
struct TextureMeta {
    #[serde(default)]
    model: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ElyTexturesResp {
    #[serde(rename = "SKIN")]
    skin: Option<TextureEntry>,
}

#[derive(Debug, Deserialize)]
struct MineSkinListResp {
    #[serde(default)]
    skins: Vec<MineSkinEntry>,
}

#[derive(Debug, Deserialize)]
struct MineSkinEntry {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
}

#[derive(Debug, Deserialize)]
struct LittleSkinListResp {
    #[serde(default)]
    data: Vec<LittleSkinItem>,
}

#[derive(Debug, Deserialize)]
struct LittleSkinItem {
    tid: u64,
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    hd: bool,
}

#[derive(Debug, Deserialize)]
struct LittleSkinInfoResp {
    #[serde(default)]
    hash: String,
}

/// Популярні відомі ніки для початкової вітрини, коли рядок пошуку порожній.
const FEATURED_NICKS: &[&str] = &[
    "Technoblade",
    "Mumbo",
    "Grian",
    "Dream",
    "Philza",
    "Notch",
    "Jeb_",
    "Etho",
    "DanTDM",
    "CaptainSparklez",
    "GoodTimesWithScar",
    "BdoubleO100",
];

/// Шукає скіни онлайн із реальними назвами, підтримкою **HD (128×128 / 256×256 / 512×512)**
/// та паралельно генерує локальні PNG-прев'ю в повний зріст:
/// 1) **LittleSkin HD** (`littleskin.cn`, Blessing Skin) — реальні HD-скіни високої роздільності;
/// 2) Якщо запит схожий на нік (`3..=16` символів) і не ввімкнено `hd_only` — Mojang Official + Ely.by;
/// 3) Іменовані скіни MineSkin (та вітрина відомих гравців при порожньому запиті).
pub async fn search_online_skins(
    http: &reqwest::Client,
    query: &str,
    hd_only: bool,
    cache_dir: &Path,
) -> CoreResult<Vec<OnlineSkinHit>> {
    let q = query.trim();
    let mut results = Vec::new();

    // 1. LittleSkin (Blessing Skin) — основне джерело справжніх HD-скінів (128×128, 256×256, 512×512)
    let ls_limit = if hd_only { 16 } else { 10 };
    let ls_fut = search_littleskin_skins(http, q, hd_only, ls_limit);

    // 2. Класичні 64×64 джерела (Mojang, Ely.by, MineSkin) — тільки якщо не активний фільтр «Тільки HD»
    let is_username = !hd_only
        && !q.is_empty()
        && (3..=16).contains(&q.len())
        && q.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');

    let (ls_hits, nick_hits, ms_hits) = tokio::join!(
        ls_fut,
        async {
            let mut out = Vec::new();
            if is_username {
                let (mj, ely) = tokio::join!(
                    lookup_mojang_skin_by_name(http, q),
                    lookup_ely_skin_by_name(http, q)
                );
                if let Some(hit) = mj {
                    out.push(hit);
                }
                if let Some(hit) = ely
                    && !out.iter().any(|r: &OnlineSkinHit| r.texture_url == hit.texture_url)
                {
                    out.push(hit);
                }
            }
            out
        },
        async {
            if hd_only {
                Vec::new()
            } else {
                search_mineskin_named(http, q).await
            }
        }
    );

    // Спершу HD-скіни LittleSkin, потім точний нік Mojang/Ely.by, потім іменовані MineSkin
    for hit in ls_hits.into_iter().chain(nick_hits).chain(ms_hits) {
        if !results.iter().any(|r: &OnlineSkinHit| r.texture_url == hit.texture_url) {
            results.push(hit);
        }
        if results.len() >= 20 {
            break;
        }
    }

    // 3. Якщо пошук порожній, `hd_only == false` і результатів ще небагато — додаємо кілька відомих гравців
    if !hd_only && q.is_empty() && results.len() < 16 {
        let futs = FEATURED_NICKS
            .iter()
            .take(8)
            .map(|nick| lookup_mojang_skin_by_name(http, nick));
        let featured = futures::future::join_all(futs).await;
        for hit in featured.into_iter().flatten() {
            if !results.iter().any(|r| r.texture_url == hit.texture_url) {
                results.push(hit);
            }
            if results.len() >= 20 {
                break;
            }
        }
    }

    // 4. Паралельно підвантажуємо PNG-текстури й генеруємо локальні прев'ю `128×256` + аватари голови!
    let preview_dir = cache_dir.join("online_skins");
    let _ = tokio::fs::create_dir_all(&preview_dir).await;
    let enrich_futs = results
        .into_iter()
        .take(20)
        .map(|hit| enrich_online_skin_preview(http, hit, preview_dir.clone()));
    let mut enriched: Vec<OnlineSkinHit> = futures::future::join_all(enrich_futs)
        .await
        .into_iter()
        .filter(|h| h.preview_path.is_some())
        .filter(|h| !hd_only || h.width >= 128 || h.height >= 128)
        .collect();

    // HD-скіни (вища роздільність) завжди нагорі видачі!
    enriched.sort_by_key(|h| std::cmp::Reverse((h.width >= 128 || h.height >= 128, h.width)));

    Ok(enriched)
}

async fn search_mineskin_named(http: &reqwest::Client, q: &str) -> Vec<OnlineSkinHit> {
    let mut out = Vec::new();
    let ms_url = if q.is_empty() {
        "https://api.mineskin.org/get/list/1?size=48".to_owned()
    } else {
        format!(
            "https://api.mineskin.org/get/list/1?size=40&filter={}",
            url_encode(q)
        )
    };
    if let Ok(resp) = http
        .get(&ms_url)
        .timeout(Duration::from_secs(7))
        .send()
        .await
        && resp.status().is_success()
        && let Ok(parsed) = resp.json::<MineSkinListResp>().await
    {
        for s in parsed.skins {
            let name_clean = s.name.trim();
            if s.url.is_empty() || !is_meaningful_skin_name(name_clean) {
                continue;
            }
            if out.iter().any(|r: &OnlineSkinHit| r.texture_url == s.url) {
                continue;
            }
            out.push(OnlineSkinHit {
                id: format!("ms-{}", s.uuid),
                name: name_clean.to_owned(),
                model: SkinModel::Classic,
                texture_url: s.url,
                preview_url: None,
                preview_path: None,
                avatar_path: None,
                cached_texture_path: None,
                width: 64,
                height: 64,
                source: "MineSkin".into(),
            });
            if out.len() >= 10 {
                break;
            }
        }
    }
    out
}

async fn fetch_littleskin_page(
    http: &reqwest::Client,
    keyword: &str,
    page: u32,
) -> Vec<LittleSkinItem> {
    let url = format!(
        "https://littleskin.cn/skinlib/list?filter=skin&sort=likes&keyword={}&page={page}",
        url_encode(keyword)
    );
    let Ok(resp) = http
        .get(&url)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(8))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    resp.json::<LittleSkinListResp>()
        .await
        .map(|r| r.data)
        .unwrap_or_default()
}

/// Пошук реальних HD-скінів (128×128, 256×256, 512×512) у публічній бібліотеці LittleSkin.
async fn search_littleskin_skins(
    http: &reqwest::Client,
    query: &str,
    hd_only: bool,
    limit: usize,
) -> Vec<OnlineSkinHit> {
    let keywords: Vec<String> = if query.is_empty() {
        vec!["HD".to_owned(), "128".to_owned(), "256".to_owned()]
    } else if hd_only {
        vec![
            format!("{query} HD"),
            format!("{query} 128"),
            query.to_owned(),
        ]
    } else {
        vec![format!("{query} HD"), query.to_owned()]
    };

    let page_futs = keywords
        .iter()
        .map(|kw| fetch_littleskin_page(http, kw, 1));
    let pages = futures::future::join_all(page_futs).await;

    let mut seen_tid = std::collections::HashSet::new();
    let mut hd_items = Vec::new();
    let mut std_items = Vec::new();

    for items in pages {
        for item in items {
            if !seen_tid.insert(item.tid) {
                continue;
            }
            let clean = item.name.trim();
            if !is_meaningful_skin_name(clean) {
                continue;
            }
            if item.hd {
                hd_items.push(item);
            } else if !hd_only {
                std_items.push(item);
            }
        }
    }

    // Якщо користувач увімкнув «Тільки HD», але за конкретним запитом знайдено мало HD-скінів,
    // перевіряємо також 2-гу сторінку популярних HD-скінів при порожньому запиті.
    if hd_only && query.is_empty() && hd_items.len() < limit {
        for item in fetch_littleskin_page(http, "HD", 2).await {
            if item.hd && seen_tid.insert(item.tid) && is_meaningful_skin_name(item.name.trim()) {
                hd_items.push(item);
            }
        }
    }

    let chosen: Vec<LittleSkinItem> = hd_items
        .into_iter()
        .chain(std_items)
        .take(limit)
        .collect();

    // Паралельно отримуємо SHA-256 hash текстури для кожного `tid` -> прямий PNG на CDN LittleSkin
    let info_futs = chosen.into_iter().map(|item| async move {
        let info_url = format!("https://littleskin.cn/skinlib/info/{}", item.tid);
        let resp = http
            .get(&info_url)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(7))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let info = resp.json::<LittleSkinInfoResp>().await.ok()?;
        let hash = info.hash.trim();
        if hash.len() < 16 {
            return None;
        }
        let model = if item.kind.eq_ignore_ascii_case("alex") {
            SkinModel::Slim
        } else {
            SkinModel::Classic
        };
        let clean_name = item
            .name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        Some(OnlineSkinHit {
            id: format!("ls-{}", item.tid),
            name: clean_name,
            model,
            texture_url: format!("https://littleskin.cn/textures/{hash}"),
            preview_url: None,
            preview_path: None,
            avatar_path: None,
            cached_texture_path: None,
            width: if item.hd { 128 } else { 64 },
            height: if item.hd { 128 } else { 64 },
            source: if item.hd {
                "LittleSkin HD".into()
            } else {
                "LittleSkin".into()
            },
        })
    });

    futures::future::join_all(info_futs)
        .await
        .into_iter()
        .flatten()
        .collect()
}

fn is_meaningful_skin_name(name: &str) -> bool {
    if name.len() < 2 || name.len() > 48 {
        return false;
    }
    // Відсіюємо сирі UUID / hex-хеші / числові ID без нормальної назви
    let hex_only = name
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == '-' || c == '_');
    if hex_only && name.len() >= 8 {
        return false;
    }
    name.chars().any(|c| c.is_alphabetic())
}

async fn enrich_online_skin_preview(
    http: &reqwest::Client,
    mut hit: OnlineSkinHit,
    cache_dir: PathBuf,
) -> OnlineSkinHit {
    let url_hash = &hex::encode(Sha256::digest(hit.texture_url.as_bytes()))[..16];
    let tex_path = cache_dir.join(format!("{url_hash}.png"));
    let avatar_path = cache_dir.join(format!("{url_hash}_avatar.png"));
    let preview_path = cache_dir.join(format!("{url_hash}_preview_v2.png"));

    if tex_path.is_file() && avatar_path.is_file() && preview_path.is_file() {
        if let Ok((w, h)) = image::image_dimensions(&tex_path) {
            hit.width = w;
            hit.height = h;
        }
        hit.cached_texture_path = Some(tex_path);
        hit.avatar_path = Some(avatar_path);
        hit.preview_path = Some(preview_path);
        return hit;
    }

    let Ok(resp) = http
        .get(&hit.texture_url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
    else {
        return hit;
    };
    if !resp.status().is_success() {
        return hit;
    }
    let Ok(bytes) = resp.bytes().await else {
        return hit;
    };
    let raw = bytes.to_vec();
    let explicit_slim = hit.model == SkinModel::Slim;

    let rendered = tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory_with_format(&raw, ImageFormat::Png).ok()?;
        let (w, h) = img.dimensions();
        if !is_valid_skin_dimensions(w, h) {
            return None;
        }
        let rgba = img.to_rgba8();
        let model = if explicit_slim {
            SkinModel::Slim
        } else {
            detect_skin_model(&rgba)
        };
        let av = render_head_avatar_png(&rgba).ok()?;
        let pv = render_body_preview_png(&rgba, model).ok()?;
        Some((w, h, model, av, pv, raw))
    })
    .await
    .ok()
    .flatten();

    if let Some((w, h, model, av, pv, raw)) = rendered {
        let _ = atomic::write_bytes(&tex_path, &raw).await;
        let _ = atomic::write_bytes(&avatar_path, &av).await;
        let _ = atomic::write_bytes(&preview_path, &pv).await;
        hit.width = w;
        hit.height = h;
        hit.model = model;
        hit.cached_texture_path = Some(tex_path);
        hit.avatar_path = Some(avatar_path);
        hit.preview_path = Some(preview_path);
    }

    hit
}

async fn lookup_mojang_skin_by_name(http: &reqwest::Client, name: &str) -> Option<OnlineSkinHit> {
    let url = format!("https://api.mojang.com/users/profiles/minecraft/{name}");
    let prof: MojangProfileLookup = http
        .get(&url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;

    let sess_url = format!(
        "https://sessionserver.mojang.com/session/minecraft/profile/{}?unsigned=true",
        prof.id
    );
    let sess: SessionProfileResp = http
        .get(&sess_url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;

    let prop = sess.properties.iter().find(|p| p.name == "textures")?;
    let decoded = B64.decode(prop.value.trim()).ok()?;
    let payload: TexturesPayload = serde_json::from_slice(&decoded).ok()?;
    let skin = payload.textures.skin?;
    let model = if skin
        .metadata
        .as_ref()
        .and_then(|m| m.model.as_deref())
        .is_some_and(|m| m.eq_ignore_ascii_case("slim"))
    {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    };

    Some(OnlineSkinHit {
        id: format!("mojang-{}", prof.id),
        name: prof.name,
        model,
        texture_url: skin.url,
        preview_url: None,
        preview_path: None,
        avatar_path: None,
        cached_texture_path: None,
        width: 64,
        height: 64,
        source: "Mojang".into(),
    })
}

async fn lookup_ely_skin_by_name(http: &reqwest::Client, name: &str) -> Option<OnlineSkinHit> {
    let url = format!("https://skinsystem.ely.by/textures/{name}");
    let resp: ElyTexturesResp = http
        .get(&url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let skin = resp.skin?;
    let model = if skin
        .metadata
        .as_ref()
        .and_then(|m| m.model.as_deref())
        .is_some_and(|m| m.eq_ignore_ascii_case("slim"))
    {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    };
    Some(OnlineSkinHit {
        id: format!("ely-{}", name.to_ascii_lowercase()),
        name: name.to_owned(),
        model,
        texture_url: skin.url,
        preview_url: None,
        preview_path: None,
        avatar_path: None,
        cached_texture_path: None,
        width: 64,
        height: 64,
        source: "Ely.by".into(),
    })
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ───────────────────── 3. Вбудований локальний Yggdrasil Skin & Proxy Server ─────────────────────

#[derive(Debug, Clone)]
struct LocalAccountSkin {
    uuid_nodash: String,
    username: String,
    skin_id: Option<String>,
    skin_model: SkinModel,
    cape_id: Option<String>,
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
    let (local, allow_hd) = {
        let g = state.read().await;
        (g.by_uuid.get(uuid).cloned(), g.allow_hd_textures)
    };
    if let Some(acc) = local {
        if acc.skin_id.is_some() || acc.cape_id.is_some() {
            let mut textures = serde_json::Map::new();
            let skin_suffix = if allow_hd { ".png" } else { "_mc64.png" };
            let cape_suffix = if allow_hd { ".png" } else { "_mc64x32.png" };
            if let Some(ref sid) = acc.skin_id {
                let mut skin_obj = serde_json::Map::new();
                skin_obj.insert(
                    "url".into(),
                    serde_json::Value::String(format!(
                        "http://127.0.0.1:{port}/textures/skin/{sid}{skin_suffix}"
                    )),
                );
                if acc.skin_model == SkinModel::Slim {
                    skin_obj.insert(
                        "metadata".into(),
                        serde_json::json!({ "model": "slim" }),
                    );
                }
                textures.insert("SKIN".into(), serde_json::Value::Object(skin_obj));
            }
            if let Some(ref cid) = acc.cape_id {
                textures.insert(
                    "CAPE".into(),
                    serde_json::json!({
                        "url": format!("http://127.0.0.1:{port}/textures/cape/{cid}{cape_suffix}")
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

fn yggdrasil_public_key_der_b64() -> String {
    YGGDRASIL_PUBLIC_KEY_PEM
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("")
}

fn yggdrasil_publickeys_json() -> String {
    let pk = yggdrasil_public_key_der_b64();
    serde_json::json!({
        "profilePropertyKeys": [{ "publicKey": pk }],
        "playerCertificateKeys": [{ "publicKey": pk }]
    })
    .to_string()
}

/// Відповідь для нового `MinecraftServicesDiscoveryService` у Minecraft 26.x (`authlib 13+`),
/// яку `authlib-injector` перенаправляє на `/https/discovery.minecraftservices.com/minecraft/client`.
fn mc26_discovery_json(port: u16) -> String {
    let base = format!("http://127.0.0.1:{port}");
    serde_json::json!({
        "authentication": {
            "endpoints": {
                "getPublicKeys": {
                    "uri": format!("{base}/publickeys")
                }
            }
        },
        "session": {
            "endpoints": {
                "getProfileById": {
                    "uri": format!("{base}/sessionserver/session/minecraft/profile/")
                },
                "verify": {
                    "uri": format!("{base}/sessionserver/session/minecraft/hasJoined")
                },
                "join": {
                    "uri": format!("{base}/sessionserver/session/minecraft/join")
                }
            }
        },
        "player": {
            "endpoints": {
                "getAttributes": {
                    "uri": format!("{base}/player/attributes")
                },
                "getBlocklist": {
                    "uri": format!("{base}/blocklist")
                }
            }
        },
        "profiles": {
            "endpoints": {
                "getManyByName": {
                    "uri": format!("{base}/api/profiles/minecraft")
                },
                "getByName": {
                    "uri": format!("{base}/api/users/profiles/minecraft/")
                },
                "getTexture": {
                    "validUris": [
                        format!("{base}/"),
                        "https://textures.minecraft.net/",
                        "https://textures.mojang.com/",
                        "http://skinsystem.ely.by/",
                        "https://skinsystem.ely.by/"
                    ]
                }
            }
        },
        "telemetry": {
            "endpoints": {
                "sendEvents": {
                    "uri": format!("{base}/telemetry/events")
                }
            }
        }
    })
    .to_string()
}

fn yggdrasil_root_metadata_json() -> String {
    serde_json::json!({
        "meta": {
            "serverName": "EXMLauncher Skin Server",
            "implementationName": "exmlauncher-skin-proxy",
            "implementationVersion": crate::CORE_VERSION,
            "feature.non_email_login": true
        },
        "skinDomains": [
            "127.0.0.1",
            "localhost",
            ".minecraft.net",
            ".mojang.com",
            ".ely.by",
            "textures.minecraft.net",
            "skinsystem.ely.by"
        ],
        "signaturePublickey": YGGDRASIL_PUBLIC_KEY_PEM
    })
    .to_string()
}

/// Повертає PNG текстури для гри:
/// - Якщо `allow_hd == true` (у збірці є HD-мод) або текстура вже ≤ 64×64 (скіни) / ≤ 64×32 (плащі) — віддає оригінал;
/// - Інакше (ванільний `SkinTextureDownloader` Minecraft 1.20–26.4!) автоматично масштабує HD-текстуру
///   до `64×64` (скін) або `64×32` (плащ) і кешує поруч, щоб гра ніколи не відкидала HD-скін!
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
        let http = crate::net_job::build_http_client(Duration::from_secs(3)).unwrap();
        let server = LocalSkinServer::start(paths, http.clone()).await.unwrap();
        let test_uuid = crate::auth::offline_player_uuid("TestHero");
        server
            .sync_accounts(&[AccountProfile {
                id: crate::model::AccountId::new(),
                kind: crate::model::AccountKind::Offline,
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
