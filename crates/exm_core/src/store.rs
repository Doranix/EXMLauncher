//! Потокове обчислення та валідація хешів SHA-1 / SHA-256 / SHA-512 для файлів кешу.

use std::path::Path;

use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha512};
use tokio::io::AsyncReadExt;

use crate::error::{CoreError, CoreResult};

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


#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::atomic;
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

}
