//! Локальна дедуплікована мод-база `store/mods/<sha256>.jar` + індекс `.index/*.pw.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::model::{ArtifactMetadata, ModSource, StoredMod};
use exm_core::store::sha256_hex_file;

const STORE_INDEX_FILE: &str = "index.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoreIndexFile {
    #[serde(default = "index_format")]
    format_version: u32,
    #[serde(default)]
    mods: BTreeMap<String, StoredMod>,
}

fn index_format() -> u32 {
    1
}

/// Виставляє або знімає атрибут `read-only` для файлу в `ContentStore` (#16).
async fn set_file_readonly(path: &Path, readonly: bool) -> CoreResult<()> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| CoreError::io(path, e))?;
    let mut perms = meta.permissions();
    if perms.readonly() != readonly {
        perms.set_readonly(readonly);
        tokio::fs::set_permissions(path, perms)
            .await
            .map_err(|e| CoreError::io(path, e))?;
    }
    Ok(())
}

/// Безпечно видаляє файл зі сховища, попередньо знявши `read-only`
/// (критично для Windows, де `remove_file` падає з `PermissionDenied`).
async fn remove_readonly_file(path: &Path) -> std::io::Result<()> {
    if let Ok(meta) = tokio::fs::metadata(path).await {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = tokio::fs::set_permissions(path, perms).await;
        }
    }
    tokio::fs::remove_file(path).await
}

/// Локальне сховище завантажених модів `store/mods/`.
#[derive(Debug, Clone)]
pub struct ContentStore {
    pub root: PathBuf,
}

impl ContentStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn index_path(&self) -> PathBuf {
        self.root.join(STORE_INDEX_FILE)
    }

    pub fn blob_path(&self, sha256: &str) -> CoreResult<PathBuf> {
        if sha256.len() < 8 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CoreError::InvalidManifest(format!(
                "некоректний SHA-256: {sha256}"
            )));
        }
        safe_join(&self.root, Path::new(&format!("{sha256}.jar")))
    }

    async fn load_index(&self) -> CoreResult<StoreIndexFile> {
        let path = self.index_path();
        match tokio::fs::read_to_string(&path).await {
            Ok(raw) => Ok(serde_json::from_str(&raw)?),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(StoreIndexFile {
                format_version: 1,
                mods: BTreeMap::new(),
            }),
            Err(err) => Err(CoreError::io(&path, err)),
        }
    }

    async fn save_index(&self, index: &StoreIndexFile) -> CoreResult<()> {
        atomic::write_json(&self.index_path(), index).await
    }

    /// Додає файл у `store/mods/<sha256>.jar` (дедуплікація за SHA-256) і оновлює індекс.
    pub async fn ingest_file(
        &self,
        src_path: &Path,
        file_name: String,
        metadata: Option<ArtifactMetadata>,
        source: Option<ModSource>,
    ) -> CoreResult<StoredMod> {
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|e| CoreError::io(&self.root, e))?;

        let sha256 = sha256_hex_file(src_path).await?;
        let size = tokio::fs::metadata(src_path)
            .await
            .map_err(|e| CoreError::io(src_path, e))?
            .len();

        let blob = self.blob_path(&sha256)?;
        if !blob.is_file() {
            let tmp = self.root.join(format!(".{sha256}.{}.tmp", uuid::Uuid::new_v4()));
            if let Err(err) = tokio::fs::copy(src_path, &tmp).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(CoreError::io(&tmp, err));
            }
            let actual_sha = match sha256_hex_file(&tmp).await {
                Ok(h) => h,
                Err(err) => {
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(err);
                }
            };
            if !actual_sha.eq_ignore_ascii_case(&sha256) {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(CoreError::HashMismatch {
                    path: blob,
                    expected: sha256,
                    actual: actual_sha,
                });
            }
            if let Err(err) = tokio::fs::rename(&tmp, &blob).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(CoreError::io(&blob, err));
            }
        }
        set_file_readonly(&blob, true).await?;

        let mut index = self.load_index().await?;
        let entry = StoredMod {
            sha256: sha256.clone(),
            file_name,
            size,
            added_at: Utc::now(),
            metadata,
            source,
            used_by: 0,
            used_by_instances: Vec::new(),
        };
        index.mods.insert(sha256, entry.clone());
        self.save_index(&index).await?;
        Ok(entry)
    }

    /// Прокидає файл із `store/mods/<sha256>.jar` у цільову директорію інстансу через hardlink
    /// (із фолбеком на копіювання, якщо різні томи/ФС).
    pub async fn link_to_dir(
        &self,
        sha256: &str,
        file_name: &str,
        dest_dir: &Path,
    ) -> CoreResult<PathBuf> {
        let blob = self.blob_path(sha256)?;
        if !blob.is_file() {
            return Err(CoreError::NotFound(format!(
                "мод {sha256} відсутній у локальній мод-базі"
            )));
        }

        tokio::fs::create_dir_all(dest_dir)
            .await
            .map_err(|e| CoreError::io(dest_dir, e))?;
        let dest = safe_join(dest_dir, Path::new(file_name))?;

        if dest.exists() {
            let _ = remove_readonly_file(&dest).await;
            let _ = set_file_readonly(&blob, true).await;
        }
        if tokio::fs::hard_link(&blob, &dest).await.is_err() {
            tokio::fs::copy(&blob, &dest)
                .await
                .map_err(|e| CoreError::io(&dest, e))?;
        }

        Ok(dest)
    }

    pub async fn get(&self, sha256: &str) -> CoreResult<Option<StoredMod>> {
        let index = self.load_index().await?;
        Ok(index.mods.get(sha256).cloned())
    }

    /// Перевіряє до HTTP-завантаження, чи точний файл моду вже є у спільному сховищі (Ідея #14).
    pub async fn find_cached(
        &self,
        platform: exm_core::model::ContentPlatform,
        project_id: &str,
        version_id: &str,
        file_name: &str,
    ) -> Option<StoredMod> {
        let index = self.load_index().await.ok()?;
        let found = index.mods.values().find(|m| {
            let exact_meta = m.metadata.as_ref().is_some_and(|meta| {
                meta.platform == platform
                    && meta.project_id == project_id
                    && meta.version_id.as_deref() == Some(version_id)
            });
            let exact_name = m.file_name == file_name
                && m.metadata
                    .as_ref()
                    .is_some_and(|meta| meta.platform == platform && meta.project_id == project_id);
            exact_meta || exact_name
        })?;
        let blob = self.blob_path(&found.sha256).ok()?;
        blob.is_file().then(|| found.clone())
    }

    /// Видаляє конкретний мод зі сховища `store/mods/` (активні інстанси з hardlink лишаються цілими).
    pub async fn remove(&self, sha256: &str) -> CoreResult<()> {
        let mut index = self.load_index().await?;
        index.mods.remove(sha256);
        if let Ok(blob) = self.blob_path(sha256)
            && blob.is_file()
        {
            let _ = remove_readonly_file(&blob).await;
        }
        self.save_index(&index).await
    }

    /// Видаляє всі невикористовувані (`used_by == 0`) моди зі сховища `store/mods/`.
    pub async fn prune_unused(&self, instances_dir: &Path) -> CoreResult<usize> {
        let with_usage = self.list_with_usage(instances_dir).await?;
        let unused: Vec<String> = with_usage
            .into_iter()
            .filter(|m| m.used_by == 0)
            .map(|m| m.sha256)
            .collect();
        if unused.is_empty() {
            return Ok(0);
        }
        let mut index = self.load_index().await?;
        let mut removed = 0usize;
        for sha in unused {
            index.mods.remove(&sha);
            if let Ok(blob) = self.blob_path(&sha)
                && blob.is_file()
                && remove_readonly_file(&blob).await.is_ok()
            {
                removed += 1;
            }
        }
        self.save_index(&index).await?;
        Ok(removed)
    }

    /// Повертає всі моди локальної мод-бази з підрахунком `used_by` по інстансах.
    pub async fn list_with_usage(&self, instances_dir: &Path) -> CoreResult<Vec<StoredMod>> {
        let mut index = self.load_index().await?;

        // Підраховуємо використання за іменами файлів у `instances/*/minecraft/mods/` + реальні назви інстансів.
        let mut usage: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if let Ok(mut inst_rd) = tokio::fs::read_dir(instances_dir).await {
            while let Ok(Some(inst_entry)) = inst_rd.next_entry().await {
                let inst_dir = inst_entry.path();
                let inst_name = tokio::fs::read_to_string(inst_dir.join("instance.toml"))
                    .await
                    .ok()
                    .and_then(|raw| toml::from_str::<toml::Value>(&raw).ok())
                    .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_owned))
                    .unwrap_or_else(|| {
                        inst_entry
                            .file_name()
                            .to_str()
                            .unwrap_or("Інстанс")
                            .to_owned()
                    });

                let mods_dir = inst_dir.join("minecraft").join("mods");
                let Ok(mut mrd) = tokio::fs::read_dir(&mods_dir).await else {
                    continue;
                };
                while let Ok(Some(me)) = mrd.next_entry().await {
                    if let Some(name) = me.file_name().to_str() {
                        let base = name
                            .strip_suffix(".disabled")
                            .unwrap_or(name)
                            .to_owned();
                        let list = usage.entry(base).or_default();
                        if !list.contains(&inst_name) {
                            list.push(inst_name.clone());
                        }
                    }
                }
            }
        }

        // Прибираємо записи, чиї blob-файли видалено вручну.
        let mut out = Vec::new();
        for (sha, mut item) in index.mods.drain_filter_compat() {
            if let Ok(p) = self.blob_path(&sha)
                && p.is_file()
            {
                let insts = usage.remove(&item.file_name).unwrap_or_default();
                item.used_by = insts.len() as u32;
                item.used_by_instances = insts;
                out.push(item);
            }
        }

        out.sort_by_key(|a| std::cmp::Reverse(a.added_at));
        Ok(out)
    }
}

trait DrainCompat<K, V> {
    fn drain_filter_compat(&mut self) -> Vec<(K, V)>;
}

impl<K: Ord, V> DrainCompat<K, V> for BTreeMap<K, V> {
    fn drain_filter_compat(&mut self) -> Vec<(K, V)> {
        std::mem::take(self).into_iter().collect()
    }
}

/// Записує packwiz-метадані `.index/<slug>.pw.toml` поруч із модом в інстансі.
pub async fn write_packwiz_index(
    mods_dir: &Path,
    slug: &str,
    display_name: &str,
    file_name: &str,
    download_url: Option<&str>,
    sha256: &str,
    source: Option<&ModSource>,
) -> CoreResult<PathBuf> {
    let clean_slug: String = slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let clean_slug = clean_slug.trim_matches('-');
    let slug_final = if clean_slug.is_empty() {
        "mod"
    } else {
        clean_slug
    };

    let index_dir = mods_dir.join(".index");
    let toml_path = safe_join(&index_dir, Path::new(&format!("{slug_final}.pw.toml")))?;

    let mut root = toml::map::Map::new();
    root.insert("name".into(), toml::Value::String(display_name.to_owned()));
    root.insert(
        "filename".into(),
        toml::Value::String(file_name.to_owned()),
    );
    root.insert("side".into(), toml::Value::String("both".into()));

    let mut download = toml::map::Map::new();
    download.insert("hash-format".into(), toml::Value::String("sha256".into()));
    download.insert("hash".into(), toml::Value::String(sha256.to_owned()));
    if let Some(url) = download_url {
        download.insert("url".into(), toml::Value::String(url.to_owned()));
        download.insert("mode".into(), toml::Value::String("url".into()));
    } else {
        download.insert(
            "mode".into(),
            toml::Value::String("metadata:curseforge".into()),
        );
    }
    root.insert("download".into(), toml::Value::Table(download));

    if let Some(src) = source {
        let mut update = toml::map::Map::new();
        match src {
            ModSource::Modrinth {
                project_id,
                version_id,
            } => {
                let mut mr = toml::map::Map::new();
                mr.insert("mod-id".into(), toml::Value::String(project_id.clone()));
                mr.insert("version".into(), toml::Value::String(version_id.clone()));
                update.insert("modrinth".into(), toml::Value::Table(mr));
            }
            ModSource::CurseForge {
                project_id,
                file_id,
            } => {
                let mut cf = toml::map::Map::new();
                cf.insert(
                    "project-id".into(),
                    toml::Value::Integer(*project_id as i64),
                );
                cf.insert("file-id".into(), toml::Value::Integer(*file_id as i64));
                update.insert("curseforge".into(), toml::Value::Table(cf));
            }
            ModSource::CustomHostOnly => {}
        }
        if !update.is_empty() {
            root.insert("update".into(), toml::Value::Table(update));
        }
    }

    let rendered = toml::to_string_pretty(&toml::Value::Table(root))?;
    atomic::write_bytes(&toml_path, rendered.as_bytes()).await?;
    Ok(toml_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn content_store_deduplicates_and_links() {
        let root = std::env::temp_dir().join(format!("exm_store_test_{}", Uuid::new_v4()));
        let store = ContentStore::new(root.join("store/mods"));
        let src = root.join("sodium.jar");
        tokio::fs::create_dir_all(&root).await.unwrap();
        tokio::fs::write(&src, b"jar-payload-123").await.unwrap();

        let stored = store
            .ingest_file(&src, "sodium.jar".into(), None, None)
            .await
            .unwrap();
        assert_eq!(stored.size, 15);

        let inst_mods = root.join("instances/inst1/minecraft/mods");
        let linked = store
            .link_to_dir(&stored.sha256, "sodium.jar", &inst_mods)
            .await
            .unwrap();
        assert!(linked.is_file());

        write_packwiz_index(
            &inst_mods,
            "sodium",
            "Sodium",
            "sodium.jar",
            Some("https://cdn.modrinth.com/sodium.jar"),
            &stored.sha256,
            Some(&ModSource::Modrinth {
                project_id: "AANobbMI".into(),
                version_id: "ver1".into(),
            }),
        )
        .await
        .unwrap();
        assert!(inst_mods.join(".index/sodium.pw.toml").is_file());

        let listed = store.list_with_usage(&root.join("instances")).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].used_by, 1);

        let _ = tokio::fs::remove_dir_all(&root).await;
    }

    #[tokio::test]
    async fn content_store_sets_readonly_and_removes_cleanly() {
        let root = std::env::temp_dir().join(format!("exm_store_ro_test_{}", Uuid::new_v4()));
        let store = ContentStore::new(root.join("store/mods"));
        let instances_dir = root.join("instances");
        tokio::fs::create_dir_all(&instances_dir).await.unwrap();

        let src_a = root.join("mod_a.jar");
        let src_b = root.join("mod_b.jar");
        tokio::fs::write(&src_a, b"readonly-mod-a").await.unwrap();
        tokio::fs::write(&src_b, b"readonly-mod-b").await.unwrap();

        let stored_a = store
            .ingest_file(&src_a, "mod_a.jar".into(), None, None)
            .await
            .unwrap();
        let stored_b = store
            .ingest_file(&src_b, "mod_b.jar".into(), None, None)
            .await
            .unwrap();

        let blob_a = store.blob_path(&stored_a.sha256).unwrap();
        let blob_b = store.blob_path(&stored_b.sha256).unwrap();
        assert!(tokio::fs::metadata(&blob_a).await.unwrap().permissions().readonly());
        assert!(tokio::fs::metadata(&blob_b).await.unwrap().permissions().readonly());

        // Видалення напряму знімає read-only і видаляє blob.
        store.remove(&stored_a.sha256).await.unwrap();
        assert!(!blob_a.exists());

        // prune_unused також коректно видаляє невикористані read-only blob-файли.
        let removed = store.prune_unused(&instances_dir).await.unwrap();
        assert_eq!(removed, 1);
        assert!(!blob_b.exists());

        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
