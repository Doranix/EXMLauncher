//! Криптографічна верифікація `.jar`-файлів (#9) через Modrinth та CurseForge API
//! із локальним журналом статусів (`verification.json`) у корені `ContentStore`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::atomic;
use exm_core::model::{ArtifactHashes, ArtifactMetadata, ContentPlatform};
use exm_core::store::{sha1_hex_file, sha256_hex_file, sha512_hex_file};

use crate::curseforge::{CurseForgeClient, compute_cf_murmur2};
use crate::modrinth::ModrinthClient;

const VERIFICATION_FILE: &str = "verification.json";

/// Результат криптографічної перевірки `.jar`-файлу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum VerificationStatus {
    /// Хеш підтверджено офіційним каталогом.
    Verified {
        platform: ContentPlatform,
        algorithm: String,
        matched_hash: String,
    },
    /// Файл не знайдено у каталогах (самописний/офлайн мод) або API недоступний.
    /// Не блокує імпорт — слугує м'яким попередженням для користувача.
    Unknown { reason: String },
    /// Офіційний API повернув інший хеш для цього артефакту (пошкодження або підміна).
    Mismatch {
        platform: ContentPlatform,
        algorithm: String,
        expected: String,
        actual: String,
    },
}

/// Повний звіт верифікації файлу `.jar`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationReport {
    pub status: VerificationStatus,
    pub hashes: ArtifactHashes,
    pub metadata: Option<ArtifactMetadata>,
}

impl VerificationReport {
    pub fn is_verified(&self) -> bool {
        matches!(self.status, VerificationStatus::Verified { .. })
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self.status, VerificationStatus::Unknown { .. })
    }

    pub fn is_mismatch(&self) -> bool {
        matches!(self.status, VerificationStatus::Mismatch { .. })
    }
}

/// Збережений запис верифікації у `store/mods/verification.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationRecord {
    pub status: VerificationStatus,
    pub file_name: String,
    pub checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VerificationCacheFile {
    #[serde(default = "cache_format_version")]
    format_version: u32,
    #[serde(default)]
    entries: BTreeMap<String, VerificationRecord>,
}

fn cache_format_version() -> u32 {
    1
}

/// Обчислює `SHA-1`, `SHA-256`, `SHA-512` та CurseForge `Murmur2` для файлу.
pub async fn compute_artifact_hashes(path: &Path) -> CoreResult<ArtifactHashes> {
    if !path.is_file() {
        return Err(CoreError::NotFound(path.display().to_string()));
    }
    let sha1 = sha1_hex_file(path).await.ok();
    let sha256 = sha256_hex_file(path).await.ok();
    let sha512 = sha512_hex_file(path).await.ok();
    let murmur2 = {
        let p = path.to_path_buf();
        tokio::task::spawn_blocking(move || std::fs::read(&p).ok().map(|b| compute_cf_murmur2(&b)))
            .await
            .ok()
            .flatten()
    };

    Ok(ArtifactHashes {
        sha1,
        sha256,
        sha512,
        murmur2,
    })
}

/// Чиста перевірка обчислених хешів проти очікуваних значень від каталогу.
///
/// Повертає `Some(Mismatch)`, якщо хоча б один очікуваний хеш не збігається,
/// `Some(Verified)`, якщо збігається щонайменше один, і `None`, якщо очікуваних хешів немає.
pub fn verify_hashes_against_expected(
    computed: &ArtifactHashes,
    expected_sha512: Option<&str>,
    expected_sha1: Option<&str>,
    platform: ContentPlatform,
) -> Option<VerificationStatus> {
    if let (Some(exp), Some(act)) = (expected_sha512, computed.sha512.as_deref()) {
        if !exp.eq_ignore_ascii_case(act) {
            return Some(VerificationStatus::Mismatch {
                platform,
                algorithm: "sha512".into(),
                expected: exp.to_ascii_lowercase(),
                actual: act.to_ascii_lowercase(),
            });
        }
        return Some(VerificationStatus::Verified {
            platform,
            algorithm: "sha512".into(),
            matched_hash: act.to_ascii_lowercase(),
        });
    }

    if let (Some(exp), Some(act)) = (expected_sha1, computed.sha1.as_deref()) {
        if !exp.eq_ignore_ascii_case(act) {
            return Some(VerificationStatus::Mismatch {
                platform,
                algorithm: "sha1".into(),
                expected: exp.to_ascii_lowercase(),
                actual: act.to_ascii_lowercase(),
            });
        }
        return Some(VerificationStatus::Verified {
            platform,
            algorithm: "sha1".into(),
            matched_hash: act.to_ascii_lowercase(),
        });
    }

    None
}

/// Звіряє локальний `.jar` через Modrinth (`GET /v2/version_file/{hash}`) та CurseForge
/// (`POST /v1/fingerprints/432`). Повертає `Unknown` як м'який фолбек для офлайн/кастомних модів.
pub async fn verify_jar_file(
    path: &Path,
    http: &reqwest::Client,
    cf_api_key: Option<&str>,
) -> CoreResult<VerificationReport> {
    let hashes = compute_artifact_hashes(path).await?;
    let mr = ModrinthClient::new(http.clone());
    let mut network_errors = 0u32;

    // 1. Modrinth за SHA-512
    if let Some(ref h512) = hashes.sha512 {
        match mr.lookup_version_by_hash(h512, "sha512").await {
            Ok(Some((ver, meta))) => {
                let expected_file = ver
                    .files
                    .iter()
                    .find(|f| {
                        f.hashes
                            .get("sha512")
                            .is_some_and(|h| h.eq_ignore_ascii_case(h512))
                    })
                    .or_else(|| ver.primary_file());
                let status = expected_file
                    .and_then(|f| {
                        verify_hashes_against_expected(
                            &hashes,
                            f.hashes.get("sha512").map(String::as_str),
                            f.hashes.get("sha1").map(String::as_str),
                            ContentPlatform::Modrinth,
                        )
                    })
                    .unwrap_or_else(|| VerificationStatus::Verified {
                        platform: ContentPlatform::Modrinth,
                        algorithm: "sha512".into(),
                        matched_hash: h512.to_ascii_lowercase(),
                    });
                return Ok(VerificationReport {
                    status,
                    hashes,
                    metadata: Some(meta),
                });
            }
            Ok(None) => {}
            Err(_) => network_errors += 1,
        }
    }

    // 2. Modrinth за SHA-1 (фолбек)
    if let Some(ref h1) = hashes.sha1 {
        match mr.lookup_version_by_hash(h1, "sha1").await {
            Ok(Some((ver, meta))) => {
                let expected_file = ver
                    .files
                    .iter()
                    .find(|f| {
                        f.hashes
                            .get("sha1")
                            .is_some_and(|h| h.eq_ignore_ascii_case(h1))
                    })
                    .or_else(|| ver.primary_file());
                let status = expected_file
                    .and_then(|f| {
                        verify_hashes_against_expected(
                            &hashes,
                            f.hashes.get("sha512").map(String::as_str),
                            f.hashes.get("sha1").map(String::as_str),
                            ContentPlatform::Modrinth,
                        )
                    })
                    .unwrap_or_else(|| VerificationStatus::Verified {
                        platform: ContentPlatform::Modrinth,
                        algorithm: "sha1".into(),
                        matched_hash: h1.to_ascii_lowercase(),
                    });
                return Ok(VerificationReport {
                    status,
                    hashes,
                    metadata: Some(meta),
                });
            }
            Ok(None) => {}
            Err(_) => network_errors += 1,
        }
    }

    // 3. CurseForge за Murmur2-fingerprint + звірка SHA-1 (якщо присутній у відповіді)
    if let Some(fp) = hashes.murmur2 {
        let cf = CurseForgeClient::new(http.clone());
        match cf.lookup_file_by_fingerprint(cf_api_key, fp).await {
            Ok(Some((file, meta))) => {
                let status = verify_hashes_against_expected(
                    &hashes,
                    None,
                    file.sha1(),
                    ContentPlatform::CurseForge,
                )
                .unwrap_or_else(|| VerificationStatus::Verified {
                    platform: ContentPlatform::CurseForge,
                    algorithm: "murmur2".into(),
                    matched_hash: fp.to_string(),
                });
                return Ok(VerificationReport {
                    status,
                    hashes,
                    metadata: Some(meta),
                });
            }
            Ok(None) => {}
            Err(_) => network_errors += 1,
        }
    }

    let reason = if network_errors > 0 {
        "не вдалося звернутися до каталогів (офлайн або помилка мережі)".to_owned()
    } else {
        "файл не знайдено у Modrinth або CurseForge (може бути самописним/приватним модом)"
            .to_owned()
    };

    Ok(VerificationReport {
        status: VerificationStatus::Unknown { reason },
        hashes,
        metadata: None,
    })
}

fn cache_path(store_root: &Path) -> PathBuf {
    store_root.join(VERIFICATION_FILE)
}

async fn load_cache(store_root: &Path) -> CoreResult<VerificationCacheFile> {
    let path = cache_path(store_root);
    match tokio::fs::read_to_string(&path).await {
        Ok(raw) => Ok(serde_json::from_str(&raw)?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(VerificationCacheFile::default())
        }
        Err(err) => Err(CoreError::io(&path, err)),
    }
}

/// Зберігає результат верифікації для `sha256` у `store/mods/verification.json`.
pub async fn record_verification(
    store_root: &Path,
    sha256: &str,
    file_name: &str,
    status: VerificationStatus,
) -> CoreResult<()> {
    tokio::fs::create_dir_all(store_root)
        .await
        .map_err(|e| CoreError::io(store_root, e))?;
    let mut cache = load_cache(store_root).await?;
    cache.entries.insert(
        sha256.to_ascii_lowercase(),
        VerificationRecord {
            status,
            file_name: file_name.to_owned(),
            checked_at: Utc::now(),
        },
    );
    atomic::write_json(&cache_path(store_root), &cache).await
}

/// Повертає збережений статус верифікації для `sha256` (якщо перевірявся раніше).
pub async fn get_verification(
    store_root: &Path,
    sha256: &str,
) -> CoreResult<Option<VerificationRecord>> {
    let cache = load_cache(store_root).await?;
    Ok(cache.entries.get(&sha256.to_ascii_lowercase()).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn hash_verification_detects_verified_and_mismatch() {
        let hashes = ArtifactHashes {
            sha1: Some("aaaa1111".into()),
            sha256: Some("bbbb2222".into()),
            sha512: Some("cccc3333".into()),
            murmur2: Some(42),
        };

        assert_eq!(
            verify_hashes_against_expected(
                &hashes,
                Some("CCCC3333"),
                None,
                ContentPlatform::Modrinth
            ),
            Some(VerificationStatus::Verified {
                platform: ContentPlatform::Modrinth,
                algorithm: "sha512".into(),
                matched_hash: "cccc3333".into(),
            })
        );

        assert_eq!(
            verify_hashes_against_expected(
                &hashes,
                Some("deadbeef"),
                None,
                ContentPlatform::Modrinth
            ),
            Some(VerificationStatus::Mismatch {
                platform: ContentPlatform::Modrinth,
                algorithm: "sha512".into(),
                expected: "deadbeef".into(),
                actual: "cccc3333".into(),
            })
        );

        assert_eq!(
            verify_hashes_against_expected(
                &hashes,
                None,
                Some("AAAA1111"),
                ContentPlatform::CurseForge
            ),
            Some(VerificationStatus::Verified {
                platform: ContentPlatform::CurseForge,
                algorithm: "sha1".into(),
                matched_hash: "aaaa1111".into(),
            })
        );

        assert_eq!(
            verify_hashes_against_expected(&hashes, None, None, ContentPlatform::Modrinth),
            None
        );
    }

    #[tokio::test]
    async fn verification_cache_persists_status_per_sha256() {
        let root = std::env::temp_dir().join(format!("exm_verify_test_{}", Uuid::new_v4()));
        let sha = "abcdef0123456789";

        assert!(get_verification(&root, sha).await.unwrap().is_none());

        record_verification(
            &root,
            sha,
            "sodium.jar",
            VerificationStatus::Verified {
                platform: ContentPlatform::Modrinth,
                algorithm: "sha512".into(),
                matched_hash: "deadbeef".into(),
            },
        )
        .await
        .unwrap();

        let rec = get_verification(&root, &sha.to_ascii_uppercase())
            .await
            .unwrap()
            .expect("запис має бути збережено");
        assert_eq!(rec.file_name, "sodium.jar");
        assert!(matches!(
            rec.status,
            VerificationStatus::Verified {
                platform: ContentPlatform::Modrinth,
                ..
            }
        ));

        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
