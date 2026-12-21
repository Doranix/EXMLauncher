//! Інкрементальні контентно-адресовані бекапи світів Minecraft (Ідея #10).
//!
//! Структура сховища у `backup_root` (наприклад `<data_dir>/backups/<instance_id>/`):
//! - `blobs/<aa>/<sha256>` — дедупліковані файли (read-only), спільні між снепшотами;
//! - `snapshots/<snapshot_id>.json` — маніфести знімків із переліком відносних шляхів та хешів.
//!
//! Усі записи виконуються атомарно ([`AtomicFileWriter`]), а шляхи при відновленні
//! перевіряються через [`crate::fs::safe_join`] (захист від Path Traversal).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::fs::{atomic, safe_join};
use crate::store;

/// Опис одного файлу у знімку світу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupFileEntry {
    /// Відносний шлях із `/` (напр. `level.dat`, `region/r.0.0.mca`).
    pub rel_path: String,
    /// SHA-256 вмісту файлу (hex у нижньому регістрі).
    pub sha256: String,
    /// Розмір файлу в байтах.
    pub size: u64,
}

/// Метадані збереженого знімка світу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub id: String,
    pub world_name: String,
    #[serde(default)]
    pub label: Option<String>,
    pub created_at: DateTime<Utc>,
    /// Повний логічний розмір усіх файлів світу.
    pub total_bytes: u64,
    /// Скільки нових байтів реально записано у `blobs/` (показує економію дедуплікації).
    pub new_blob_bytes: u64,
    pub files: Vec<BackupFileEntry>,
}

/// Підсумок ротації та очищення невикористаних блобів.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotationReport {
    pub removed_snapshots: usize,
    pub removed_blobs: usize,
    pub reclaimed_bytes: u64,
}

/// Створює інкрементальний знімок директорії світу `world_dir` у сховищі `backup_root`.
///
/// Незмінені файли повторно не копіюються — снепшот лише посилається на вже наявні блоби.
/// Файл блокування `session.lock` пропускається.
pub async fn create_snapshot(
    backup_root: &Path,
    world_dir: &Path,
    world_name: &str,
    label: Option<String>,
) -> CoreResult<WorldSnapshot> {
    let meta = tokio::fs::metadata(world_dir)
        .await
        .map_err(|e| CoreError::io(world_dir, e))?;
    if !meta.is_dir() {
        return Err(CoreError::InvalidConfig(format!(
            "Шлях світу не є директорією: {}",
            world_dir.display()
        )));
    }

    let mut rel_files = Vec::new();
    collect_world_files(world_dir, world_dir, &mut rel_files).await?;
    rel_files.sort();

    let mut files = Vec::with_capacity(rel_files.len());
    let mut total_bytes = 0u64;
    let mut new_blob_bytes = 0u64;

    for rel in rel_files {
        let abs_path = safe_join(world_dir, Path::new(&rel))?;
        let file_meta = tokio::fs::metadata(&abs_path)
            .await
            .map_err(|e| CoreError::io(&abs_path, e))?;
        let size = file_meta.len();
        let sha256 = store::sha256_hex_file(&abs_path).await?;

        let blob_path = blob_path_for(backup_root, &sha256)?;
        if tokio::fs::metadata(&blob_path).await.is_err() {
            copy_file_atomic(&abs_path, &blob_path).await?;
            set_readonly(&blob_path, true).await;
            new_blob_bytes = new_blob_bytes.saturating_add(size);
        }

        total_bytes = total_bytes.saturating_add(size);
        files.push(BackupFileEntry {
            rel_path: rel,
            sha256,
            size,
        });
    }

    let id = format!(
        "{}-{}",
        Utc::now().format("%Y%m%dT%H%M%SZ"),
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let snapshot = WorldSnapshot {
        id: id.clone(),
        world_name: world_name.to_owned(),
        label,
        created_at: Utc::now(),
        total_bytes,
        new_blob_bytes,
        files,
    };

    let manifest_path = snapshot_manifest_path(backup_root, &id)?;
    atomic::write_json(&manifest_path, &snapshot).await?;

    Ok(snapshot)
}

/// Повертає список усіх знімків у сховищі (від найновішого до найстарішого).
///
/// Якщо вказано `world_name`, фільтрує лише знімки цього світу.
pub async fn list_snapshots(
    backup_root: &Path,
    world_name: Option<&str>,
) -> CoreResult<Vec<WorldSnapshot>> {
    let dir = snapshots_dir(backup_root);
    let mut rd = match tokio::fs::read_dir(&dir).await {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(CoreError::io(&dir, err)),
    };

    let mut out = Vec::new();
    while let Some(entry) = rd.next_entry().await.map_err(|e| CoreError::io(&dir, e))? {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = tokio::fs::read(&path).await else {
            continue;
        };
        let Ok(snap) = serde_json::from_slice::<WorldSnapshot>(&raw) else {
            continue;
        };
        if let Some(target) = world_name
            && snap.world_name != target
        {
            continue;
        }
        out.push(snap);
    }

    out.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(out)
}

/// Відновлює знімок `snapshot_id` у директорію `dest_world_dir`.
///
/// Перед записом кожного файлу перевіряється шлях (`safe_join`) і цілісність блоба (`SHA-256`).
pub async fn restore_snapshot(
    backup_root: &Path,
    snapshot_id: &str,
    dest_world_dir: &Path,
) -> CoreResult<WorldSnapshot> {
    let manifest_path = snapshot_manifest_path(backup_root, snapshot_id)?;
    let raw = tokio::fs::read(&manifest_path)
        .await
        .map_err(|e| CoreError::io(&manifest_path, e))?;
    let snapshot: WorldSnapshot = serde_json::from_slice(&raw)?;

    tokio::fs::create_dir_all(dest_world_dir)
        .await
        .map_err(|e| CoreError::io(dest_world_dir, e))?;

    for entry in &snapshot.files {
        let dest = safe_join(dest_world_dir, Path::new(&entry.rel_path))?;
        let blob = blob_path_for(backup_root, &entry.sha256)?;
        copy_and_verify_sha256_atomic(&blob, &dest, &entry.sha256).await?;
    }

    Ok(snapshot)
}

/// Видаляє старі знімки світу, залишаючи останні `keep_last`, та прибирає невикористані блоби.
pub async fn rotate_snapshots(
    backup_root: &Path,
    world_name: &str,
    keep_last: usize,
) -> CoreResult<RotationReport> {
    let snaps = list_snapshots(backup_root, Some(world_name)).await?;
    let mut removed_snapshots = 0usize;

    for old in snaps.iter().skip(keep_last) {
        let manifest_path = snapshot_manifest_path(backup_root, &old.id)?;
        match tokio::fs::remove_file(&manifest_path).await {
            Ok(()) => removed_snapshots += 1,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::io(&manifest_path, err)),
        }
    }

    let (removed_blobs, reclaimed_bytes) = prune_unused_blobs(backup_root).await?;
    Ok(RotationReport {
        removed_snapshots,
        removed_blobs,
        reclaimed_bytes,
    })
}

/// Видаляє з `blobs/` файли, на які не посилається жоден наявний снепшот.
pub async fn prune_unused_blobs(backup_root: &Path) -> CoreResult<(usize, u64)> {
    let all_snaps = list_snapshots(backup_root, None).await?;
    let mut live_hashes: HashSet<String> = HashSet::new();
    for snap in all_snaps {
        for file in snap.files {
            live_hashes.insert(file.sha256.to_ascii_lowercase());
        }
    }

    let root = blobs_dir(backup_root);
    let mut prefix_rd = match tokio::fs::read_dir(&root).await {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(err) => return Err(CoreError::io(&root, err)),
    };

    let mut removed = 0usize;
    let mut reclaimed = 0u64;

    while let Some(prefix_entry) = prefix_rd
        .next_entry()
        .await
        .map_err(|e| CoreError::io(&root, e))?
    {
        let prefix_path = prefix_entry.path();
        if !prefix_path.is_dir() {
            continue;
        }
        let mut blob_rd = match tokio::fs::read_dir(&prefix_path).await {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        let mut remaining_in_prefix = 0usize;
        while let Some(blob_entry) = blob_rd
            .next_entry()
            .await
            .map_err(|e| CoreError::io(&prefix_path, e))?
        {
            let blob_path = blob_entry.path();
            let Some(name) = blob_path.file_name().and_then(|n| n.to_str()) else {
                remaining_in_prefix += 1;
                continue;
            };
            if live_hashes.contains(&name.to_ascii_lowercase()) {
                remaining_in_prefix += 1;
                continue;
            }
            let size = tokio::fs::metadata(&blob_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            // Для сумісності з Windows перед видаленням знімаємо атрибут read-only.
            set_readonly(&blob_path, false).await;
            if tokio::fs::remove_file(&blob_path).await.is_ok() {
                removed += 1;
                reclaimed = reclaimed.saturating_add(size);
            } else {
                remaining_in_prefix += 1;
            }
        }
        if remaining_in_prefix == 0 {
            let _ = tokio::fs::remove_dir(&prefix_path).await;
        }
    }

    Ok((removed, reclaimed))
}

fn snapshots_dir(backup_root: &Path) -> PathBuf {
    backup_root.join("snapshots")
}

fn blobs_dir(backup_root: &Path) -> PathBuf {
    backup_root.join("blobs")
}

fn snapshot_manifest_path(backup_root: &Path, snapshot_id: &str) -> CoreResult<PathBuf> {
    if snapshot_id.is_empty()
        || !snapshot_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(CoreError::PathTraversal(PathBuf::from(snapshot_id)));
    }
    Ok(snapshots_dir(backup_root).join(format!("{snapshot_id}.json")))
}

fn blob_path_for(backup_root: &Path, sha256: &str) -> CoreResult<PathBuf> {
    let clean = sha256.trim().to_ascii_lowercase();
    if clean.len() != 64 || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(CoreError::InvalidManifest(format!(
            "Некоректний SHA-256 хеш блоба: {sha256}"
        )));
    }
    Ok(blobs_dir(backup_root).join(&clean[..2]).join(&clean))
}

async fn collect_world_files(
    root: &Path,
    current: &Path,
    out: &mut Vec<String>,
) -> CoreResult<()> {
    let mut rd = tokio::fs::read_dir(current)
        .await
        .map_err(|e| CoreError::io(current, e))?;

    while let Some(entry) = rd
        .next_entry()
        .await
        .map_err(|e| CoreError::io(current, e))?
    {
        let path = entry.path();
        let file_type = entry
            .file_type()
            .await
            .map_err(|e| CoreError::io(&path, e))?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            Box::pin(collect_world_files(root, &path, out)).await?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if file_name == "session.lock" {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|_| CoreError::PathTraversal(path.clone()))?;
        let normalized = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if !normalized.is_empty() {
            out.push(normalized);
        }
    }

    Ok(())
}

async fn copy_file_atomic(src: &Path, dest: &Path) -> CoreResult<()> {
    let mut input = tokio::fs::File::open(src)
        .await
        .map_err(|e| CoreError::io(src, e))?;
    let mut writer = atomic::AtomicFileWriter::create(dest).await?;
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        let n = input
            .read(&mut buf)
            .await
            .map_err(|e| CoreError::io(src, e))?;
        if n == 0 {
            break;
        }
        if let Err(err) = writer.write_all(&buf[..n]).await {
            writer.abort().await;
            return Err(err);
        }
    }

    writer.commit().await
}

async fn copy_and_verify_sha256_atomic(
    src: &Path,
    dest: &Path,
    expected_sha256: &str,
) -> CoreResult<()> {
    let mut input = tokio::fs::File::open(src)
        .await
        .map_err(|e| CoreError::io(src, e))?;
    let mut writer = atomic::AtomicFileWriter::create(dest).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        let n = input
            .read(&mut buf)
            .await
            .map_err(|e| CoreError::io(src, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        if let Err(err) = writer.write_all(&buf[..n]).await {
            writer.abort().await;
            return Err(err);
        }
    }

    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected_sha256.trim()) {
        writer.abort().await;
        return Err(CoreError::HashMismatch {
            path: src.to_path_buf(),
            expected: expected_sha256.to_owned(),
            actual,
        });
    }

    writer.commit().await
}

async fn set_readonly(path: &Path, readonly: bool) {
    if let Ok(meta) = tokio::fs::metadata(path).await {
        let mut perms = meta.permissions();
        perms.set_readonly(readonly);
        let _ = tokio::fs::set_permissions(path, perms).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn deduplicates_unchanged_files_and_restores_snapshot() {
        let base = std::env::temp_dir().join(format!("exm_backup_test_{}", Uuid::new_v4()));
        let backup_root = base.join("backups");
        let world_dir = base.join("world");
        let restore_dir = base.join("restored");

        tokio::fs::create_dir_all(world_dir.join("region"))
            .await
            .unwrap();
        atomic::write_bytes(&world_dir.join("level.dat"), b"level-v1")
            .await
            .unwrap();
        atomic::write_bytes(&world_dir.join("region/r.0.0.mca"), b"chunk-data-unchanged")
            .await
            .unwrap();
        atomic::write_bytes(&world_dir.join("session.lock"), b"lock")
            .await
            .unwrap();

        let snap1 = create_snapshot(&backup_root, &world_dir, "MyWorld", Some("before".into()))
            .await
            .unwrap();
        assert_eq!(snap1.files.len(), 2, "session.lock має пропускатися");
        assert_eq!(snap1.new_blob_bytes, snap1.total_bytes);

        // Змінюємо лише level.dat — регіон має дедуплікуватися.
        atomic::write_bytes(&world_dir.join("level.dat"), b"level-v2-longer")
            .await
            .unwrap();
        let snap2 = create_snapshot(&backup_root, &world_dir, "MyWorld", None)
            .await
            .unwrap();
        assert_eq!(snap2.new_blob_bytes, b"level-v2-longer".len() as u64);
        assert!(snap2.new_blob_bytes < snap2.total_bytes);

        // Відновлюємо перший знімок і перевіряємо вміст.
        restore_snapshot(&backup_root, &snap1.id, &restore_dir)
            .await
            .unwrap();
        assert_eq!(
            tokio::fs::read(restore_dir.join("level.dat"))
                .await
                .unwrap(),
            b"level-v1"
        );
        assert_eq!(
            tokio::fs::read(restore_dir.join("region/r.0.0.mca"))
                .await
                .unwrap(),
            b"chunk-data-unchanged"
        );

        // Ротація з keep_last = 1 має видалити snap1 і блоб "level-v1",
        // але зберегти спільний регіон і "level-v2-longer".
        let report = rotate_snapshots(&backup_root, "MyWorld", 1).await.unwrap();
        assert_eq!(report.removed_snapshots, 1);
        assert_eq!(report.removed_blobs, 1);
        assert_eq!(report.reclaimed_bytes, b"level-v1".len() as u64);

        let left = list_snapshots(&backup_root, Some("MyWorld")).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, snap2.id);

        let _ = tokio::fs::remove_dir_all(&base).await;
    }

    #[tokio::test]
    async fn rejects_traversal_in_snapshot_id_and_manifest() {
        let base = std::env::temp_dir().join(format!("exm_backup_sec_{}", Uuid::new_v4()));
        let backup_root = base.join("backups");
        assert!(snapshot_manifest_path(&backup_root, "../evil").is_err());
        assert!(blob_path_for(&backup_root, "not-a-sha256").is_err());
        let _ = tokio::fs::remove_dir_all(&base).await;
    }
}
