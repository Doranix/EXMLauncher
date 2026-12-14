//! Локальний парсер метаданих та іконок із `.jar` модів (Fabric, Quilt, NeoForge, Forge)
//! із кешуванням на диску в `.cache/mod_meta/`.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};

const MAX_ICON_BYTES: usize = 512 * 1024;

/// Витягнуті метадані локального `.jar` мода.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JarModMeta {
    #[serde(default)]
    pub mod_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
    /// Шлях до закешованої PNG-іконки на диску (якщо мод містив іконку).
    #[serde(default)]
    pub icon_path: Option<PathBuf>,
}

/// Асинхронно читає метадані `.jar` із дисковим кешем за `(size, mtime)` або `sha256`.
pub async fn inspect_mod_jar_cached(jar_path: &Path, cache_root: &Path) -> JarModMeta {
    let jar = jar_path.to_path_buf();
    let cache = cache_root.join("mod_meta");
    tokio::task::spawn_blocking(move || inspect_mod_jar_sync(&jar, &cache))
        .await
        .unwrap_or_default()
}

/// Синхронний парсер `.jar` з кешуванням у `cache_dir`.
pub fn inspect_mod_jar_sync(jar_path: &Path, cache_dir: &Path) -> JarModMeta {
    let Ok(bytes) = std::fs::read(jar_path) else {
        return JarModMeta::default();
    };
    let sha256 = hex::encode(Sha256::digest(&bytes));
    let sha512 = hex::encode(Sha512::digest(&bytes));

    let meta_json_path = cache_dir.join(format!("{sha256}.json"));
    let icon_png_path = cache_dir.join(format!("{sha256}.png"));

    if let Ok(raw) = std::fs::read_to_string(&meta_json_path)
        && let Ok(mut cached) = serde_json::from_str::<JarModMeta>(&raw)
    {
        cached.sha256 = Some(sha256);
        cached.sha512 = Some(sha512);
        if icon_png_path.is_file() {
            cached.icon_path = Some(icon_png_path);
        }
        return cached;
    }

    let cursor = std::io::Cursor::new(&bytes);
    let Ok(mut archive) = zip::ZipArchive::new(cursor) else {
        return JarModMeta {
            sha256: Some(sha256),
            sha512: Some(sha512),
            ..Default::default()
        };
    };

    let (mut meta, icon_entry) = parse_fabric(&mut archive)
        .or_else(|| parse_quilt(&mut archive))
        .or_else(|| parse_forge_toml(&mut archive, "META-INF/neoforge.mods.toml"))
        .or_else(|| parse_forge_toml(&mut archive, "META-INF/mods.toml"))
        .unwrap_or_else(|| (JarModMeta::default(), None));

    meta.sha256 = Some(sha256);
    meta.sha512 = Some(sha512);

    let _ = std::fs::create_dir_all(cache_dir);
    if let Some(icon_name) = icon_entry
        && let Some(icon_bytes) = read_zip_bytes(&mut archive, &icon_name, MAX_ICON_BYTES)
        && std::fs::write(&icon_png_path, &icon_bytes).is_ok()
    {
        meta.icon_path = Some(icon_png_path);
    }

    if let Ok(json) = serde_json::to_vec(&meta) {
        let _ = std::fs::write(&meta_json_path, json);
    }
    meta
}

fn parse_fabric(
    archive: &mut zip::ZipArchive<std::io::Cursor<&Vec<u8>>>,
) -> Option<(JarModMeta, Option<String>)> {
    let raw = read_zip_string(archive, "fabric.mod.json")?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let mod_id = val.get("id").and_then(|v| v.as_str()).map(str::to_owned);
    let name = val
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("${"))
        .map(str::to_owned);
    let description = val
        .get("description")
        .and_then(|v| v.as_str())
        .map(clean_description)
        .filter(|s| !s.is_empty());

    let icon = match val.get("icon") {
        Some(serde_json::Value::String(s)) => Some(s.trim_start_matches('/').to_owned()),
        Some(serde_json::Value::Object(map)) => map
            .iter()
            .filter_map(|(k, v)| Some((k.parse::<u32>().unwrap_or(0), v.as_str()?)))
            .max_by_key(|(sz, _)| *sz)
            .map(|(_, path)| path.trim_start_matches('/').to_owned()),
        _ => None,
    };

    Some((
        JarModMeta {
            mod_id,
            name,
            version,
            description,
            ..Default::default()
        },
        icon,
    ))
}

fn parse_quilt(
    archive: &mut zip::ZipArchive<std::io::Cursor<&Vec<u8>>>,
) -> Option<(JarModMeta, Option<String>)> {
    let raw = read_zip_string(archive, "quilt.mod.json")?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let ql = val.get("quilt_loader")?;
    let md = ql.get("metadata");
    let mod_id = ql.get("id").and_then(|v| v.as_str()).map(str::to_owned);
    let version = ql
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let name = md
        .and_then(|m| m.get("name"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let description = md
        .and_then(|m| m.get("description"))
        .and_then(|v| v.as_str())
        .map(clean_description)
        .filter(|s| !s.is_empty());
    let icon = md.and_then(|m| m.get("icon")).and_then(|ic| match ic {
        serde_json::Value::String(s) => Some(s.trim_start_matches('/').to_owned()),
        serde_json::Value::Object(map) => map
            .values()
            .filter_map(|v| v.as_str())
            .next_back()
            .map(|s| s.trim_start_matches('/').to_owned()),
        _ => None,
    });
    Some((
        JarModMeta {
            mod_id,
            name,
            version,
            description,
            ..Default::default()
        },
        icon,
    ))
}

fn parse_forge_toml(
    archive: &mut zip::ZipArchive<std::io::Cursor<&Vec<u8>>>,
    entry_path: &str,
) -> Option<(JarModMeta, Option<String>)> {
    let raw = read_zip_string(archive, entry_path)?;
    let val: toml::Value = toml::from_str(&raw).ok()?;
    let first = val.get("mods")?.as_array()?.first()?;
    let mod_id = first
        .get("modId")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let name = first
        .get("displayName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut version = first
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("${"))
        .map(str::to_owned);
    if version.is_none()
        && let Some(mf) = read_zip_string(archive, "META-INF/MANIFEST.MF")
    {
        for line in mf.lines() {
            if let Some(v) = line.strip_prefix("Implementation-Version:") {
                let v = v.trim();
                if !v.is_empty() {
                    version = Some(v.to_owned());
                    break;
                }
            }
        }
    }
    let description = first
        .get("description")
        .and_then(|v| v.as_str())
        .map(clean_description)
        .filter(|s| !s.is_empty());
    let icon = first
        .get("logoFile")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_start_matches('/').to_owned())
        .filter(|s| !s.is_empty());
    Some((
        JarModMeta {
            mod_id,
            name,
            version,
            description,
            ..Default::default()
        },
        icon,
    ))
}

fn read_zip_string(
    archive: &mut zip::ZipArchive<std::io::Cursor<&Vec<u8>>>,
    name: &str,
) -> Option<String> {
    let mut file = archive.by_name(name).ok()?;
    let mut out = String::new();
    file.read_to_string(&mut out).ok()?;
    Some(out)
}

fn read_zip_bytes(
    archive: &mut zip::ZipArchive<std::io::Cursor<&Vec<u8>>>,
    name: &str,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    let file = archive.by_name(name).ok()?;
    if file.size() as usize > max_bytes {
        return None;
    }
    let mut out = Vec::with_capacity(file.size() as usize);
    file.take(max_bytes as u64).read_to_end(&mut out).ok()?;
    Some(out)
}

fn clean_description(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use uuid::Uuid;

    #[test]
    fn parses_fabric_mod_json_and_icon() {
        let dir = std::env::temp_dir().join(format!("exm_mod_meta_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let jar_path = dir.join("sodium.jar");
        let cache_dir = dir.join("cache");

        {
            let f = std::fs::File::create(&jar_path).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("fabric.mod.json", opts).unwrap();
            zip.write_all(
                br#"{"id":"sodium","name":"Sodium","version":"0.6.5","description":"Fast rendering engine","icon":"assets/sodium/icon.png"}"#,
            )
            .unwrap();
            zip.start_file("assets/sodium/icon.png", opts).unwrap();
            zip.write_all(b"\x89PNG\r\n\x1a\nFAKEPNG").unwrap();
            zip.finish().unwrap();
        }

        let meta = inspect_mod_jar_sync(&jar_path, &cache_dir);
        assert_eq!(meta.mod_id.as_deref(), Some("sodium"));
        assert_eq!(meta.name.as_deref(), Some("Sodium"));
        assert_eq!(meta.version.as_deref(), Some("0.6.5"));
        assert_eq!(meta.description.as_deref(), Some("Fast rendering engine"));
        assert!(meta.icon_path.as_ref().is_some_and(|p| p.is_file()));
        assert!(meta.sha256.is_some());
        assert!(meta.sha512.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
