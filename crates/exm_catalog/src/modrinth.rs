//! Клієнт Modrinth API v2 (`https://api.modrinth.com/v2`).

use std::collections::HashMap;

use serde::Deserialize;

use exm_core::error::{CoreError, CoreResult};
use exm_core::model::{
    ArtifactMetadata, ContentPlatform, ContentQuery, ContentSearchHit, ContentType, LoaderKind,
};

const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";

#[derive(Debug, Clone)]
pub struct ModrinthClient {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    hits: Vec<SearchHitRaw>,
    #[serde(default)]
    total_hits: u32,
}

#[derive(Debug, Deserialize)]
struct SearchHitRaw {
    project_id: String,
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    versions: Vec<String>,
    #[serde(default)]
    categories: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthProject {
    pub id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub project_type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthVersion {
    pub id: String,
    pub project_id: String,
    pub name: String,
    #[serde(default)]
    pub version_number: String,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub files: Vec<ModrinthFile>,
    #[serde(default)]
    pub dependencies: Vec<ModrinthDependency>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthFile {
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub hashes: HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthDependency {
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub dependency_type: String,
}

impl ModrinthVersion {
    pub fn primary_file(&self) -> Option<&ModrinthFile> {
        self.files
            .iter()
            .find(|f| f.primary)
            .or_else(|| self.files.first())
    }

    pub fn parsed_loaders(&self) -> Vec<LoaderKind> {
        parse_loader_strings(&self.loaders)
    }
}

impl ModrinthClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    pub async fn search(&self, query: &ContentQuery) -> CoreResult<(Vec<ContentSearchHit>, u32)> {
        let project_type = match query.content_type {
            ContentType::Mod => "mod",
            ContentType::Modpack => "modpack",
            ContentType::ResourcePack => "resourcepack",
            ContentType::ShaderPack => "shader",
        };

        let mut facets: Vec<Vec<String>> = vec![vec![format!("project_type:{project_type}")]];
        if let Some(gv) = query
            .game_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            facets.push(vec![format!("versions:{gv}")]);
        }
        if let Some(loader) = query.loader
            && let Some(slug) = loader_slug(loader)
            && matches!(query.content_type, ContentType::Mod | ContentType::Modpack)
        {
            facets.push(vec![format!("categories:{slug}")]);
        }

        let facets_json = serde_json::to_string(&facets)?;
        let limit = query.limit.clamp(1, 50).to_string();
        let offset = query.offset.to_string();

        let resp: SearchResponse = self
            .http
            .get(format!("{MODRINTH_API_BASE}/search"))
            .query(&[
                ("query", query.text.trim()),
                ("facets", facets_json.as_str()),
                ("limit", limit.as_str()),
                ("offset", offset.as_str()),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let gv_filter = query
            .game_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let loader_filter = query.loader.filter(|l| {
            *l != LoaderKind::Vanilla
                && matches!(query.content_type, ContentType::Mod | ContentType::Modpack)
        });

        let hits: Vec<ContentSearchHit> = resp
            .hits
            .into_iter()
            .map(|h| ContentSearchHit {
                platform: ContentPlatform::Modrinth,
                project_id: h.project_id,
                slug: h.slug,
                title: h.title,
                summary: h.description,
                icon_url: h.icon_url,
                downloads: h.downloads,
                game_versions: h.versions,
                loaders: parse_loader_strings(&h.categories),
            })
            .filter(|hit| {
                let gv_ok = gv_filter.is_none_or(|gv| {
                    hit.game_versions.is_empty() || hit.game_versions.iter().any(|v| v == gv)
                });
                let loader_ok = loader_filter.is_none_or(|ld| {
                    hit.loaders.is_empty() || hit.loaders.contains(&ld)
                });
                gv_ok && loader_ok
            })
            .collect();

        Ok((hits, resp.total_hits))
    }

    pub async fn get_project(&self, project_id: &str) -> CoreResult<ModrinthProject> {
        let url = format!("{MODRINTH_API_BASE}/project/{project_id}");
        let resp = self.http.get(&url).send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(CoreError::NotFound(url));
        }
        Ok(resp.error_for_status()?.json().await?)
    }

    pub async fn get_version(&self, version_id: &str) -> CoreResult<ModrinthVersion> {
        let url = format!("{MODRINTH_API_BASE}/version/{version_id}");
        let resp = self.http.get(&url).send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(CoreError::NotFound(url));
        }
        Ok(resp.error_for_status()?.json().await?)
    }

    pub async fn get_project_versions(
        &self,
        project_id: &str,
        game_version: Option<&str>,
        loader: Option<LoaderKind>,
    ) -> CoreResult<Vec<ModrinthVersion>> {
        let url = format!("{MODRINTH_API_BASE}/project/{project_id}/version");
        let mut req = self.http.get(&url);

        let gv_json = game_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|v| serde_json::to_string(&vec![v]).unwrap_or_default());
        if let Some(ref gvj) = gv_json {
            req = req.query(&[("game_versions", gvj.as_str())]);
        }

        let loader_json = loader
            .and_then(loader_slug)
            .map(|l| serde_json::to_string(&vec![l]).unwrap_or_default());
        if let Some(ref lj) = loader_json {
            req = req.query(&[("loaders", lj.as_str())]);
        }

        let resp = req.send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(CoreError::NotFound(url));
        }
        Ok(resp.error_for_status()?.json().await?)
    }

    /// Масова перевірка оновлень за SHA-512 хешами файлів (`POST /v2/version_files/update`).
    pub async fn check_updates_bulk(
        &self,
        sha512_hashes: &[String],
        loader: Option<LoaderKind>,
        game_version: Option<&str>,
    ) -> CoreResult<HashMap<String, ModrinthVersion>> {
        if sha512_hashes.is_empty() {
            return Ok(HashMap::new());
        }
        let loaders: Vec<&str> = loader.and_then(loader_slug).into_iter().collect();
        let game_versions: Vec<&str> = game_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect();
        let body = serde_json::json!({
            "hashes": sha512_hashes,
            "algorithm": "sha512",
            "loaders": loaders,
            "game_versions": game_versions,
        });
        let url = format!("{MODRINTH_API_BASE}/version_files/update");
        let resp = self
            .http
            .post(&url)
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        let map: HashMap<String, ModrinthVersion> = resp.json().await?;
        Ok(map)
    }

    /// Пошук версії та проєкту за SHA-512 або SHA-1 (Рівень 3 `download-interceptor`).
    pub async fn lookup_by_hash(
        &self,
        hash: &str,
        algorithm: &str,
    ) -> CoreResult<Option<ArtifactMetadata>> {
        let Some((ver, meta)) = self.lookup_version_by_hash(hash, algorithm).await? else {
            return Ok(None);
        };
        let _ = ver;
        Ok(Some(meta))
    }

    /// Пошук повної версії та метаданих проєкту за SHA-512 або SHA-1 для верифікації (#9).
    pub async fn lookup_version_by_hash(
        &self,
        hash: &str,
        algorithm: &str,
    ) -> CoreResult<Option<(ModrinthVersion, ArtifactMetadata)>> {
        let url = format!("{MODRINTH_API_BASE}/version_file/{hash}");
        let resp = self
            .http
            .get(&url)
            .query(&[("algorithm", algorithm)])
            .send()
            .await?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Ok(None);
        }

        let ver: ModrinthVersion = resp.json().await?;
        let proj = self.get_project(&ver.project_id).await.ok();

        let meta = ArtifactMetadata {
            platform: ContentPlatform::Modrinth,
            title: proj
                .as_ref()
                .map(|p| p.title.clone())
                .unwrap_or_else(|| ver.name.clone()),
            slug: proj.as_ref().map(|p| p.slug.clone()),
            project_id: ver.project_id.clone(),
            version_id: Some(ver.id.clone()),
            version_name: Some(ver.version_number.clone()),
            icon_url: proj.and_then(|p| p.icon_url),
            game_versions: ver.game_versions.clone(),
            loaders: ver.parsed_loaders(),
        };
        Ok(Some((ver, meta)))
    }
}

pub fn loader_slug(kind: LoaderKind) -> Option<&'static str> {
    match kind {
        LoaderKind::Fabric => Some("fabric"),
        LoaderKind::Quilt => Some("quilt"),
        LoaderKind::Forge => Some("forge"),
        LoaderKind::NeoForge => Some("neoforge"),
        LoaderKind::LiteLoader => Some("liteloader"),
        LoaderKind::Vanilla => None,
    }
}

pub fn parse_loader_strings(items: &[String]) -> Vec<LoaderKind> {
    let mut out = Vec::new();
    for s in items {
        let k = match s.to_ascii_lowercase().as_str() {
            "fabric" => Some(LoaderKind::Fabric),
            "quilt" => Some(LoaderKind::Quilt),
            "forge" => Some(LoaderKind::Forge),
            "neoforge" => Some(LoaderKind::NeoForge),
            "liteloader" => Some(LoaderKind::LiteLoader),
            _ => None,
        };
        if let Some(kind) = k
            && !out.contains(&kind)
        {
            out.push(kind);
        }
    }
    out
}
