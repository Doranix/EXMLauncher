//! Онлайн-пошук скінів (Mojang Official, Ely.by, MineSkin, LittleSkin).

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use image::{GenericImageView, ImageFormat};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use exm_core::error::CoreResult;
use exm_core::fs::atomic;
use exm_core::model::{OnlineSkinHit, SkinModel};

use super::wardrobe::{
    detect_skin_model, is_valid_skin_dimensions, render_body_preview_png, render_head_avatar_png,
};

// ───────────────────── 2. Онлайн-пошук скінів (Нік + Каталог) ─────────────────────

#[derive(Debug, Deserialize)]
struct MojangProfileLookup {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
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

pub(super) async fn lookup_mojang_skin_by_name(http: &reqwest::Client, name: &str) -> Option<OnlineSkinHit> {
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

pub(super) async fn lookup_ely_skin_by_name(http: &reqwest::Client, name: &str) -> Option<OnlineSkinHit> {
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

