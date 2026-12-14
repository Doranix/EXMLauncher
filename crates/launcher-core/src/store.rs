//! Глобальні дедупліковані кеші бібліотек (`libraries/`), клієнтських JAR та асетів (`assets/`),
//! включно з потоковою перевіркою цілісності за SHA-1 / SHA-256 / SHA-512.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha512};
use tokio::io::AsyncReadExt;

use crate::error::{CoreError, CoreResult};
use crate::fs::{atomic, safe_join};
use crate::meta::{ASSETS_BASE_URL, RuleContext, VersionDetails};
use crate::net_job::DownloadItem;

/// Обчислює SHA-1 (hex у нижньому регістрі) для зрізу байтів.
pub fn sha1_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Обчислює SHA-256 (hex у нижньому регістрі) для зрізу байтів.
pub fn sha256_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Потоково обчислює SHA-1 для файлу на диску (буфер 64 КіБ).
pub async fn sha1_hex_file(path: &Path) -> CoreResult<String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| CoreError::io(path, e))?;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|e| CoreError::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    Ok(hex::encode(hasher.finalize()))
}

/// Потоково обчислює SHA-256 для файлу на диску (буфер 64 КіБ).
pub async fn sha256_hex_file(path: &Path) -> CoreResult<String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| CoreError::io(path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|e| CoreError::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    Ok(hex::encode(hasher.finalize()))
}

/// Потоково обчислює SHA-512 для файлу на диску (буфер 64 КіБ).
pub async fn sha512_hex_file(path: &Path) -> CoreResult<String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| CoreError::io(path, e))?;
    let mut hasher = Sha512::new();
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|e| CoreError::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    Ok(hex::encode(hasher.finalize()))
}

/// Перевіряє, чи існує файл і чи збігається його SHA-1 із `expected_sha1`.
pub async fn verify_sha1_file(path: &Path, expected_sha1: &str) -> CoreResult<bool> {
    match sha1_hex_file(path).await {
        Ok(actual) => Ok(actual.eq_ignore_ascii_case(expected_sha1.trim())),
        Err(CoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// Перевіряє, чи існує файл і чи збігається його SHA-256 із `expected_sha256`.
pub async fn verify_sha256_file(path: &Path, expected_sha256: &str) -> CoreResult<bool> {
    match sha256_hex_file(path).await {
        Ok(actual) => Ok(actual.eq_ignore_ascii_case(expected_sha256.trim())),
        Err(CoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// Перевіряє, чи файл вже валідний у кеші за SHA-1 і/або SHA-256 і/або розміром.
pub async fn is_cached_file_valid_hashes(
    path: &Path,
    expected_sha1: Option<&str>,
    expected_sha256: Option<&str>,
    expected_size: Option<u64>,
) -> CoreResult<bool> {
    if let Some(sha256) = expected_sha256
        && !sha256.trim().is_empty()
    {
        if !verify_sha256_file(path, sha256).await? {
            return Ok(false);
        }
        if let Some(sha1) = expected_sha1
            && !sha1.trim().is_empty()
        {
            return verify_sha1_file(path, sha1).await;
        }
        return Ok(true);
    }

    if let Some(sha1) = expected_sha1
        && !sha1.trim().is_empty()
    {
        return verify_sha1_file(path, sha1).await;
    }

    match tokio::fs::metadata(path).await {
        Ok(meta) => Ok(expected_size.map_or(meta.len() > 0, |sz| meta.len() == sz)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(CoreError::io(path, err)),
    }
}

/// Перевіряє, чи файл вже валідний у кеші за SHA-1 (зворотна сумісність).
pub async fn is_cached_file_valid(
    path: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
) -> CoreResult<bool> {
    is_cached_file_valid_hashes(path, expected_sha1, None, expected_size).await
}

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

    #[test]
    fn sha1_and_sha256_match_known_vectors() {
        assert_eq!(
            sha1_hex_bytes(b""),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            sha1_hex_bytes(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            sha256_hex_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[tokio::test]
    async fn verify_sha1_and_sha256_file_detects_valid_corrupted_and_missing() {
        let dir = std::env::temp_dir().join(format!("exm_sha_test_{}", Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let file_path = dir.join("sample.bin");

        assert!(
            !verify_sha1_file(&file_path, "a9993e364706816aba3e25717850c26c9cd0d89d")
                .await
                .unwrap()
        );

        atomic::write_bytes(&file_path, b"abc").await.unwrap();
        assert!(
            verify_sha1_file(&file_path, "A9993E364706816ABA3E25717850C26C9CD0D89D")
                .await
                .unwrap()
        );
        assert!(
            verify_sha256_file(
                &file_path,
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            )
            .await
            .unwrap()
        );
        assert!(
            !verify_sha256_file(&file_path, "0000000000000000000000000000000000000000")
                .await
                .unwrap()
        );

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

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
