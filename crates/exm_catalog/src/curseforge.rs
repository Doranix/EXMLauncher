//! Клієнт CurseForge API v1 (`https://api.curseforge.com/v1`) та Murmur2-fingerprint.
//!
//! З 16 липня 2026 року API-ключ обов'язковий для запитів до API та CDN CurseForge.

use serde::Deserialize;

use exm_core::error::{CoreError, CoreResult};
use exm_core::model::{
    ArtifactMetadata, ContentPlatform, ContentQuery, ContentSearchHit, ContentType, LoaderKind,
};

const CF_API_BASE: &str = "https://api.curseforge.com/v1";
const MINECRAFT_GAME_ID: u32 = 432;

#[derive(Debug, Clone)]
pub struct CurseForgeClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct CfEnvelope<T> {
    data: T,
    #[serde(default)]
    pagination: Option<CfPagination>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfPagination {
    #[serde(default)]
    total_count: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfMod {
    pub id: u64,
    #[serde(default)]
    pub class_id: u32,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub logo: Option<CfLogo>,
    #[serde(default)]
    pub latest_files_indexes: Vec<CfFileIndex>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfLogo {
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFileIndex {
    #[serde(default)]
    pub game_version: String,
    #[serde(default)]
    pub mod_loader: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFile {
    pub id: u64,
    pub mod_id: u64,
    pub display_name: String,
    pub file_name: String,
    #[serde(default)]
    pub file_length: u64,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub hashes: Vec<CfHash>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<CfDependency>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CfHash {
    pub value: String,
    /// 1 = SHA-1, 2 = MD5
    pub algo: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfDependency {
    pub mod_id: u64,
    /// 3 = RequiredDependency
    pub relation_type: u32,
}

impl CfFile {
    pub fn sha1(&self) -> Option<&str> {
        self.hashes
            .iter()
            .find(|h| h.algo == 1)
            .map(|h| h.value.as_str())
    }
}

impl CurseForgeClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    fn require_key(api_key: Option<&str>) -> CoreResult<&str> {
        api_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or(CoreError::MissingApiKey("CurseForge"))
    }

    pub async fn search(
        &self,
        api_key: Option<&str>,
        query: &ContentQuery,
    ) -> CoreResult<(Vec<ContentSearchHit>, u32)> {
        let key = Self::require_key(api_key)?;
        let class_id = match query.content_type {
            ContentType::Mod => 6u32,
            ContentType::Modpack => 4471u32,
            ContentType::ResourcePack => 12u32,
            ContentType::ShaderPack => 6552u32,
        };

        let mut params: Vec<(&str, String)> = vec![
            ("gameId", MINECRAFT_GAME_ID.to_string()),
            ("classId", class_id.to_string()),
            ("searchFilter", query.text.trim().to_owned()),
            ("pageSize", query.limit.clamp(1, 50).to_string()),
            ("index", query.offset.to_string()),
            ("sortField", "2".to_owned()), // Popularity
            ("sortOrder", "desc".to_owned()),
        ];

        if let Some(gv) = query
            .game_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            params.push(("gameVersion", gv.to_owned()));
        }
        if let Some(loader) = query.loader
            && let Some(id) = cf_loader_id(loader)
            && matches!(query.content_type, ContentType::Mod | ContentType::Modpack)
        {
            params.push(("modLoaderType", id.to_string()));
        }

        let resp: CfEnvelope<Vec<CfMod>> = self
            .http
            .get(format!("{CF_API_BASE}/mods/search"))
            .header("x-api-key", key)
            .query(&params)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let total = resp
            .pagination
            .map(|p| p.total_count)
            .unwrap_or(resp.data.len() as u32);

        let hits = resp
            .data
            .into_iter()
            .map(|m| {
                let mut gvs = Vec::new();
                let mut loaders = Vec::new();
                for idx in &m.latest_files_indexes {
                    if !idx.game_version.is_empty() && !gvs.contains(&idx.game_version) {
                        gvs.push(idx.game_version.clone());
                    }
                    if let Some(l) = idx.mod_loader.and_then(cf_id_to_loader)
                        && !loaders.contains(&l)
                    {
                        loaders.push(l);
                    }
                }
                ContentSearchHit {
                    platform: ContentPlatform::CurseForge,
                    project_id: m.id.to_string(),
                    slug: m.slug,
                    title: m.name,
                    summary: m.summary,
                    icon_url: m
                        .logo
                        .and_then(|l| l.thumbnail_url.or(l.url)),
                    downloads: m.download_count,
                    game_versions: gvs,
                    loaders,
                }
            })
            .collect();

        Ok((hits, total))
    }

    pub async fn get_mod(&self, api_key: Option<&str>, mod_id: u64) -> CoreResult<CfMod> {
        let key = Self::require_key(api_key)?;
        let resp: CfEnvelope<CfMod> = self
            .http
            .get(format!("{CF_API_BASE}/mods/{mod_id}"))
            .header("x-api-key", key)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.data)
    }

    pub async fn get_file(
        &self,
        api_key: Option<&str>,
        mod_id: u64,
        file_id: u64,
    ) -> CoreResult<CfFile> {
        let key = Self::require_key(api_key)?;
        let resp: CfEnvelope<CfFile> = self
            .http
            .get(format!("{CF_API_BASE}/mods/{mod_id}/files/{file_id}"))
            .header("x-api-key", key)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.data)
    }

    pub async fn get_mod_files(
        &self,
        api_key: Option<&str>,
        mod_id: u64,
        game_version: Option<&str>,
        loader: Option<LoaderKind>,
    ) -> CoreResult<Vec<CfFile>> {
        let key = Self::require_key(api_key)?;
        let mut params: Vec<(&str, String)> = vec![("pageSize", "20".into())];
        if let Some(gv) = game_version.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("gameVersion", gv.to_owned()));
        }
        if let Some(l) = loader.and_then(cf_loader_id) {
            params.push(("modLoaderType", l.to_string()));
        }

        let resp: CfEnvelope<Vec<CfFile>> = self
            .http
            .get(format!("{CF_API_BASE}/mods/{mod_id}/files"))
            .header("x-api-key", key)
            .query(&params)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.data)
    }

    /// Пошук артефакту за Murmur2-fingerprint (Рівень 3 `download-interceptor`).
    pub async fn lookup_by_fingerprint(
        &self,
        api_key: Option<&str>,
        fingerprint: u32,
    ) -> CoreResult<Option<ArtifactMetadata>> {
        let Some((_file, meta)) = self.lookup_file_by_fingerprint(api_key, fingerprint).await?
        else {
            return Ok(None);
        };
        Ok(Some(meta))
    }

    /// Пошук повного `CfFile` та метаданих за Murmur2-fingerprint для верифікації (#9).
    pub async fn lookup_file_by_fingerprint(
        &self,
        api_key: Option<&str>,
        fingerprint: u32,
    ) -> CoreResult<Option<(CfFile, ArtifactMetadata)>> {
        let Ok(key) = Self::require_key(api_key) else {
            return Ok(None);
        };

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct FpResp {
            #[serde(default)]
            exact_matches: Vec<FpMatch>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct FpMatch {
            id: u64,
            file: CfFile,
        }

        let resp = self
            .http
            .post(format!("{CF_API_BASE}/fingerprints/{MINECRAFT_GAME_ID}"))
            .header("x-api-key", key)
            .json(&serde_json::json!({ "fingerprints": [fingerprint] }))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(None);
        }

        let parsed: CfEnvelope<FpResp> = resp.json().await?;
        let Some(hit) = parsed.data.exact_matches.into_iter().next() else {
            return Ok(None);
        };
        let cf_mod = self.get_mod(Some(key), hit.id).await.ok();
        let loaders = crate::modrinth::parse_loader_strings(&hit.file.game_versions);
        let game_versions = hit
            .file
            .game_versions
            .iter()
            .filter(|v| v.starts_with("1."))
            .cloned()
            .collect();

        let meta = ArtifactMetadata {
            platform: ContentPlatform::CurseForge,
            title: cf_mod
                .as_ref()
                .map(|m| m.name.clone())
                .unwrap_or_else(|| hit.file.display_name.clone()),
            slug: cf_mod.as_ref().map(|m| m.slug.clone()),
            project_id: hit.id.to_string(),
            version_id: Some(hit.file.id.to_string()),
            version_name: Some(hit.file.display_name.clone()),
            icon_url: cf_mod
                .and_then(|m| m.logo)
                .and_then(|l| l.thumbnail_url.or(l.url)),
            game_versions,
            loaders,
        };
        Ok(Some((hit.file, meta)))
    }
}

pub fn cf_loader_id(kind: LoaderKind) -> Option<u32> {
    match kind {
        LoaderKind::Forge => Some(1),
        LoaderKind::Fabric => Some(4),
        LoaderKind::Quilt => Some(5),
        LoaderKind::NeoForge => Some(6),
        _ => None,
    }
}

fn cf_id_to_loader(id: u32) -> Option<LoaderKind> {
    match id {
        1 => Some(LoaderKind::Forge),
        4 => Some(LoaderKind::Fabric),
        5 => Some(LoaderKind::Quilt),
        6 => Some(LoaderKind::NeoForge),
        _ => None,
    }
}

/// Обчислює CurseForge Murmur2-fingerprint (seed = 1, фільтрація байтів `0x09`, `0x0A`, `0x0D`, `0x20`).
pub fn compute_cf_murmur2(data: &[u8]) -> u32 {
    const M: u32 = 0x5bd1_e995;
    const R: u32 = 24;

    let filtered: Vec<u8> = data
        .iter()
        .copied()
        .filter(|&b| !matches!(b, 9 | 10 | 13 | 32))
        .collect();

    let len = filtered.len() as u32;
    let mut h: u32 = 1 ^ len;

    let mut chunks = filtered.chunks_exact(4);
    for chunk in &mut chunks {
        let mut k = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
    }

    let rem = chunks.remainder();
    if rem.len() >= 3 {
        h ^= u32::from(rem[2]) << 16;
    }
    if rem.len() >= 2 {
        h ^= u32::from(rem[1]) << 8;
    }
    if !rem.is_empty() {
        h ^= u32::from(rem[0]);
        h = h.wrapping_mul(M);
    }

    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur2_ignores_whitespace_bytes() {
        let a = compute_cf_murmur2(b"hello world\r\n\t!");
        let b = compute_cf_murmur2(b"helloworld!");
        assert_eq!(a, b);
    }
}
