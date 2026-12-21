//! Локальний Гардероб скінів і плащів (PNG/HD, аватари, прев'ю).

use std::io::Cursor;
use std::path::Path;

use chrono::Utc;
use image::{GenericImageView, ImageFormat, Rgba, RgbaImage};
use sha2::{Digest, Sha256};

use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::model::{CapeItem, SkinItem, SkinModel, WardrobeState};
use exm_core::paths::AppPaths;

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

