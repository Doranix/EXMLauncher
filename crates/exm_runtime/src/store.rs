//! Глобальні дедупліковані кеші бібліотек (`libraries/`), клієнтських JAR та асетів (`assets/`).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use exm_core::store::{
    is_cached_file_valid, is_cached_file_valid_hashes, sha1_hex_bytes, sha1_hex_file,
    sha256_hex_bytes, sha256_hex_file, sha512_hex_file, verify_sha1_file, verify_sha256_file,
};
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_net::net_job::DownloadItem;

use crate::meta::{ASSETS_BASE_URL, RuleContext, VersionDetails};

/// Один запис в індексі асетів `assets/indexes/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

/// Вміст файлу індексу асетів `assets/indexes/<id>.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetIndex {
    #[serde(default)]
    pub objects: BTreeMap<String, AssetObject>,
    /// Legacy-індекси (`pre-1.6`, `legacy`) вимагають матеріалізації в `assets/virtual/legacy/`.
    #[serde(rename = "virtual", default)]
    pub is_virtual: bool,
    /// Деякі дуже старі версії очікують копії у `<game_dir>/resources/`.
    #[serde(default)]
    pub map_to_resources: bool,
}

/// Сховище бібліотек та клієнтських JAR (`libraries/`).
#[derive(Debug, Clone)]
pub struct LibraryStore {
    pub root: PathBuf,
}

impl LibraryStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Безпечно будує абсолютний шлях до бібліотеки за відносним Maven-шляхом.
    pub fn library_path(&self, rel_maven_path: &str) -> CoreResult<PathBuf> {
        safe_join(&self.root, Path::new(rel_maven_path))
    }

    /// Дедуплікований шлях клієнтського `client.jar` у Maven-ієрархії.
    pub fn client_jar_path(&self, version_id: &str) -> CoreResult<PathBuf> {
        let rel = format!("com/mojang/minecraft/{version_id}/minecraft-{version_id}-client.jar");
        self.library_path(&rel)
    }

    /// Збирає список завантажень (client JAR + активні бібліотеки + natives),
    /// пропускаючи файли, які вже існують у кеші з валідним SHA-1.
    pub async fn missing_version_downloads(
        &self,
        details: &VersionDetails,
        ctx: &RuleContext,
    ) -> CoreResult<Vec<DownloadItem>> {
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();

        if let Some(client) = &details.downloads.client {
            let dest = self.client_jar_path(&details.id)?;
            if seen.insert(dest.clone()) {
                candidates.push(DownloadItem {
                    url: client.url.clone(),
                    dest,
                    sha1: Some(client.sha1.clone()),
                    sha256: None,
                    size: Some(client.size),
                });
            }
        }

        for lib in details.active_libraries(ctx) {
            if let Some((rel_path, art)) = lib.primary_artifact()? {
                let dest = self.library_path(&rel_path)?;
                if !art.url.is_empty() && seen.insert(dest.clone()) {
                    candidates.push(DownloadItem {
                        url: art.url,
                        dest,
                        sha1: art.sha1,
                        sha256: None,
                        size: art.size,
                    });
                }
            }

            if let Some((rel_path, art)) = lib.native_artifact(ctx)? {
                let dest = self.library_path(&rel_path)?;
                if !art.url.is_empty() && seen.insert(dest.clone()) {
                    candidates.push(DownloadItem {
                        url: art.url,
                        dest,
                        sha1: art.sha1,
                        sha256: None,
                        size: art.size,
                    });
                }
            }
        }

        let mut missing = Vec::new();
        for item in candidates {
            if !is_cached_file_valid_hashes(
                &item.dest,
                item.sha1.as_deref(),
                item.sha256.as_deref(),
                item.size,
            )
            .await?
            {
                missing.push(item);
            }
        }
        Ok(missing)
    }

    pub async fn verify(&self) -> CoreResult<()> {
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|e| CoreError::io(&self.root, e))
    }
}

/// Сховище асетів (`assets/indexes/` та `assets/objects/<2-hex>/<sha1>`).
#[derive(Debug, Clone)]
pub struct AssetStore {
    pub root: PathBuf,
}

impl AssetStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn index_path(&self, index_id: &str) -> CoreResult<PathBuf> {
        safe_join(
            &self.root.join("indexes"),
            Path::new(&format!("{index_id}.json")),
        )
    }

    /// Шлях до директорії віртуальних асетів (`assets/virtual/<index_id>`).
    pub fn virtual_dir(&self, index_id: &str) -> CoreResult<PathBuf> {
        safe_join(&self.root.join("virtual"), Path::new(index_id))
    }

    /// Шлях до об'єкта асету `assets/objects/<2-hex>/<sha1>`.
    pub fn object_path(&self, sha1: &str) -> CoreResult<PathBuf> {
        validate_sha1_format(sha1)?;
        let prefix = &sha1[..2];
        safe_join(&self.root.join("objects"), Path::new(&format!("{prefix}/{sha1}")))
    }

    /// URL об'єкта асету на Mojang CDN.
    pub fn object_url(sha1: &str) -> CoreResult<String> {
        validate_sha1_format(sha1)?;
        let prefix = &sha1[..2];
        Ok(format!("{ASSETS_BASE_URL}/{prefix}/{sha1}"))
    }

    /// Завантажує та парсить локальний `assets/indexes/<id>.json`.
    pub async fn load_index(&self, index_id: &str) -> CoreResult<AssetIndex> {
        let path = self.index_path(index_id)?;
        let raw = tokio::fs::read_to_string(&path)
            .await
            .map_err(|e| CoreError::io(&path, e))?;
        Ok(serde_json::from_str(&raw)?)
    }

    /// Атомарно зберігає `assets/indexes/<id>.json`.
    pub async fn save_index(&self, index_id: &str, raw_bytes: &[u8]) -> CoreResult<PathBuf> {
        let path = self.index_path(index_id)?;
        atomic::write_bytes(&path, raw_bytes).await?;
        Ok(path)
    }

    /// Повертає елементи завантаження для всіх відсутніх або пошкоджених об'єктів індексу.
    pub async fn missing_object_downloads(&self, index: &AssetIndex) -> CoreResult<Vec<DownloadItem>> {
        let mut missing = Vec::new();
        let mut seen = HashSet::new();

        for obj in index.objects.values() {
            if !seen.insert(obj.hash.clone()) {
                continue;
            }
            let dest = self.object_path(&obj.hash)?;
            if !verify_sha1_file(&dest, &obj.hash).await? {
                missing.push(DownloadItem {
                    url: Self::object_url(&obj.hash)?,
                    dest,
                    sha1: Some(obj.hash.clone()),
                    sha256: None,
                    size: Some(obj.size),
                });
            }
        }

        Ok(missing)
    }

    /// Матеріалізує legacy/virtual асети (hardlink із фолбеком на копіювання).
    pub async fn materialize_legacy_assets(
        &self,
        index_id: &str,
        index: &AssetIndex,
        target_root: Option<&Path>,
    ) -> CoreResult<PathBuf> {
        let dest_root = match target_root {
            Some(dir) => dir.to_path_buf(),
            None => self.virtual_dir(index_id)?,
        };
        tokio::fs::create_dir_all(&dest_root)
            .await
            .map_err(|e| CoreError::io(&dest_root, e))?;

        for (rel_key, obj) in &index.objects {
            let src = self.object_path(&obj.hash)?;
            let dst = safe_join(&dest_root, Path::new(rel_key))?;
            if tokio::fs::metadata(&dst).await.is_ok() {
                continue;
            }
            if let Some(parent) = dst.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| CoreError::io(parent, e))?;
            }
            if tokio::fs::hard_link(&src, &dst).await.is_err() {
                tokio::fs::copy(&src, &dst)
                    .await
                    .map_err(|e| CoreError::io(&dst, e))?;
            }
        }

        Ok(dest_root)
    }

    pub async fn verify(&self) -> CoreResult<()> {
        tokio::fs::create_dir_all(self.root.join("indexes"))
            .await
            .map_err(|e| CoreError::io(&self.root, e))?;
        tokio::fs::create_dir_all(self.root.join("objects"))
            .await
            .map_err(|e| CoreError::io(&self.root, e))?;
        Ok(())
    }
}

fn validate_sha1_format(sha1: &str) -> CoreResult<()> {
    if sha1.len() < 2 || !sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::InvalidManifest(format!(
            "некоректний SHA-1 хеш: `{sha1}`"
        )));
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn asset_store_skips_already_valid_objects_and_materializes_legacy() {
        let dir = std::env::temp_dir().join(format!("exm_assets_test_{}", Uuid::new_v4()));
        let assets = AssetStore::new(dir.clone());
        let hash_valid = sha1_hex_bytes(b"hello asset");
        let hash_missing = sha1_hex_bytes(b"missing asset");

        let valid_path = assets.object_path(&hash_valid).unwrap();
        atomic::write_bytes(&valid_path, b"hello asset")
            .await
            .unwrap();

        let mut objects = BTreeMap::new();
        objects.insert(
            "sounds/a.txt".into(),
            AssetObject {
                hash: hash_valid,
                size: 11,
            },
        );
        objects.insert(
            "b.txt".into(),
            AssetObject {
                hash: hash_missing.clone(),
                size: 13,
            },
        );
        let index = AssetIndex {
            objects,
            is_virtual: true,
            map_to_resources: false,
        };

        let missing = assets.missing_object_downloads(&index).await.unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].sha1.as_deref(), Some(hash_missing.as_str()));

        // Materialize legacy with valid objects only
        let mut legacy_idx = index.clone();
        legacy_idx.objects.remove("b.txt");
        let vdir = assets
            .materialize_legacy_assets("legacy", &legacy_idx, None)
            .await
            .unwrap();
        let materialized = tokio::fs::read_to_string(vdir.join("sounds/a.txt"))
            .await
            .unwrap();
        assert_eq!(materialized, "hello asset");

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
