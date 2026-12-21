//! Безпечні файлові операції: атомарний запис і захист від Path Traversal.

use std::path::{Component, Path, PathBuf};

use crate::error::{CoreError, CoreResult};

/// Атомарний запис файлів (temp-файл у тій саймій ФС → `sync_all` → `rename`).
pub mod atomic {
    use std::path::{Path, PathBuf};

    use tokio::io::AsyncWriteExt;
    use uuid::Uuid;

    use crate::error::{CoreError, CoreResult};

    /// Потоковий атомарний записувач: пише у тимчасовий файл у тій самій директорії,
    /// а при `commit()` робить `sync_all` + `rename`. При `abort()`/помилці видаляє temp-файл.
    pub struct AtomicFileWriter {
        dest: PathBuf,
        tmp_path: PathBuf,
        file: Option<tokio::fs::File>,
    }

    impl AtomicFileWriter {
        pub async fn create(dest: &Path) -> CoreResult<Self> {
            let parent = dest
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));

            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| CoreError::io(parent, e))?;

            let file_name = dest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file");
            let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

            let file = tokio::fs::File::create(&tmp_path)
                .await
                .map_err(|e| CoreError::io(&tmp_path, e))?;

            Ok(Self {
                dest: dest.to_path_buf(),
                tmp_path,
                file: Some(file),
            })
        }

        pub async fn write_all(&mut self, data: &[u8]) -> CoreResult<()> {
            let file = self
                .file
                .as_mut()
                .ok_or_else(|| CoreError::Internal("AtomicFileWriter вже закритий".into()))?;
            file.write_all(data)
                .await
                .map_err(|e| CoreError::io(&self.tmp_path, e))
        }

        pub async fn commit(mut self) -> CoreResult<()> {
            if let Some(file) = self.file.take() {
                file.sync_all()
                    .await
                    .map_err(|e| CoreError::io(&self.tmp_path, e))?;
                drop(file);
            }
            if let Err(err) = tokio::fs::rename(&self.tmp_path, &self.dest).await {
                let _ = tokio::fs::remove_file(&self.tmp_path).await;
                return Err(CoreError::io(&self.dest, err));
            }
            Ok(())
        }

        pub async fn abort(mut self) {
            drop(self.file.take());
            let _ = tokio::fs::remove_file(&self.tmp_path).await;
        }
    }

    /// Атомарно записує байти у `path` через тимчасовий файл у тій самій директорії.
    pub async fn write_bytes(path: &Path, data: &[u8]) -> CoreResult<()> {
        let mut writer = AtomicFileWriter::create(path).await?;
        if let Err(err) = writer.write_all(data).await {
            writer.abort().await;
            return Err(err);
        }
        writer.commit().await
    }

    pub async fn write_toml<T: serde::Serialize + Sync>(path: &Path, value: &T) -> CoreResult<()> {
        let rendered = toml::to_string_pretty(value)?;
        write_bytes(path, rendered.as_bytes()).await
    }

    pub async fn write_json<T: serde::Serialize + Sync>(path: &Path, value: &T) -> CoreResult<()> {
        let rendered = serde_json::to_vec_pretty(value)?;
        write_bytes(path, &rendered).await
    }
}

/// Перевіряє, що `rel` не виходить за межі `base` (захист від Path Traversal).
pub fn safe_join(base: &Path, rel: &Path) -> CoreResult<PathBuf> {
    if rel.is_absolute() {
        return Err(CoreError::PathTraversal(rel.to_path_buf()));
    }

    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if !clean.pop() {
                    return Err(CoreError::PathTraversal(rel.to_path_buf()));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::PathTraversal(rel.to_path_buf()));
            }
        }
    }

    Ok(base.join(clean))
}
