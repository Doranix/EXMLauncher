//! Імпорт інстансів із Prism Launcher (`instance.cfg` + `mmc-pack.json` + `minecraft`/`.minecraft`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use crate::error::{CoreError, CoreResult};
use crate::fs::atomic;
use crate::instance::{COMPONENTS_FILE, INSTANCE_CONFIG_FILE};
use crate::model::{
    ComponentList, InstanceConfig, LaunchHooks, ManagedPack, ManagedPackKind, MemorySettings,
};

/// Імпортує каталог інстансу Prism (`instance.cfg` + `mmc-pack.json`) у формат EXMLauncher.
pub async fn import_prism_instance(
    source_dir: &Path,
    instances_dir: &Path,
) -> CoreResult<InstanceConfig> {
    let cfg_path = source_dir.join("instance.cfg");
    let pack_path = source_dir.join("mmc-pack.json");

    if !cfg_path.is_file() && !pack_path.is_file() {
        return Err(CoreError::InvalidConfig(format!(
            "у каталозі {} не знайдено instance.cfg або mmc-pack.json",
            source_dir.display()
        )));
    }

    let raw_cfg = match tokio::fs::read_to_string(&cfg_path).await {
        Ok(s) => s,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(CoreError::io(&cfg_path, err)),
    };
    let parsed_ini = parse_prism_ini(&raw_cfg);

    let fallback_name = source_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Imported Prism Instance");
    let name = parsed_ini
        .get("name")
        .filter(|s| !s.trim().is_empty())
        .map(String::as_str)
        .unwrap_or(fallback_name);

    let mut config = InstanceConfig::new(name);

    if let Some(icon) = parsed_ini.get("iconKey").filter(|s| !s.is_empty()) {
        config.icon_key = Some(icon.clone());
    }
    if let Some(notes) = parsed_ini.get("notes") {
        config.notes = notes.replace("\\n", "\n");
    }
    if let Some(ms) = parsed_ini
        .get("lastLaunchTime")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|&ms| ms > 0)
    {
        config.last_launch = DateTime::<Utc>::from_timestamp_millis(ms);
    }
    if let Some(secs) = parsed_ini
        .get("totalTimePlayed")
        .and_then(|v| v.parse::<u64>().ok())
    {
        config.total_played_secs = secs;
    }

    // Java settings
    if parsed_ini.get("OverrideJavaLocation").map(String::as_str) == Some("true")
        && let Some(jp) = parsed_ini.get("JavaPath").filter(|s| !s.trim().is_empty())
    {
        config.java.path = Some(PathBuf::from(jp));
    }
    if parsed_ini.get("OverrideJavaArgs").map(String::as_str) == Some("true")
        && let Some(args) = parsed_ini.get("JvmArgs").filter(|s| !s.trim().is_empty())
    {
        config.java.extra_jvm_args = args.split_whitespace().map(str::to_owned).collect();
    }

    // Memory settings
    if parsed_ini.get("OverrideMemory").map(String::as_str) == Some("true") {
        let min_mib = parsed_ini
            .get("MinMemAlloc")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(512);
        let max_mib = parsed_ini
            .get("MaxMemAlloc")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(4096);
        config.memory = Some(MemorySettings { min_mib, max_mib });
    }

    // Hooks
    if parsed_ini.get("OverrideCommands").map(String::as_str) == Some("true") {
        config.hooks = LaunchHooks {
            pre_launch: parsed_ini
                .get("PreLaunchCommand")
                .filter(|s| !s.trim().is_empty())
                .cloned(),
            wrapper: parsed_ini
                .get("WrapperCommand")
                .filter(|s| !s.trim().is_empty())
                .cloned(),
            post_exit: parsed_ini
                .get("PostExitCommand")
                .filter(|s| !s.trim().is_empty())
                .cloned(),
        };
    }

    // ManagedPack
    if parsed_ini.get("ManagedPack").map(String::as_str) == Some("true") {
        let kind = match parsed_ini
            .get("ManagedPackType")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("modrinth") => Some(ManagedPackKind::Modrinth),
            Some("flame") | Some("curseforge") => Some(ManagedPackKind::CurseForge),
            Some("atlauncher") => Some(ManagedPackKind::AtLauncher),
            Some("technic") => Some(ManagedPackKind::Technic),
            Some("ftb") => Some(ManagedPackKind::Ftb),
            _ => None,
        };
        if let Some(kind) = kind {
            config.managed_pack = Some(ManagedPack {
                kind,
                project_id: parsed_ini
                    .get("ManagedPackID")
                    .cloned()
                    .unwrap_or_default(),
                name: parsed_ini
                    .get("ManagedPackName")
                    .cloned()
                    .unwrap_or_else(|| config.name.clone()),
                version_id: parsed_ini
                    .get("ManagedPackVersionID")
                    .cloned()
                    .unwrap_or_default(),
                version_name: parsed_ini
                    .get("ManagedPackVersionName")
                    .cloned()
                    .unwrap_or_default(),
            });
        }
    }

    // Зберігаємо невідомі ключі для round-trip сумісності.
    const KNOWN_KEYS: &[&str] = &[
        "InstanceType",
        "name",
        "iconKey",
        "notes",
        "lastLaunchTime",
        "lastTimePlayed",
        "totalTimePlayed",
        "OverrideJavaLocation",
        "JavaPath",
        "OverrideJavaArgs",
        "JvmArgs",
        "OverrideMemory",
        "MinMemAlloc",
        "MaxMemAlloc",
        "OverrideCommands",
        "PreLaunchCommand",
        "WrapperCommand",
        "PostExitCommand",
        "ManagedPack",
        "ManagedPackType",
        "ManagedPackID",
        "ManagedPackName",
        "ManagedPackVersionID",
        "ManagedPackVersionName",
    ];
    for (k, v) in &parsed_ini {
        if !KNOWN_KEYS.contains(&k.as_str()) {
            config.extra.insert(k.clone(), v.clone());
        }
    }

    // Парсимо `mmc-pack.json` у `ComponentList`.
    let components: ComponentList = match tokio::fs::read_to_string(&pack_path).await {
        Ok(raw) => serde_json::from_str(&raw)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => ComponentList::default(),
        Err(err) => return Err(CoreError::io(&pack_path, err)),
    };

    // Створюємо цільовий інстанс і копіюємо ігрову папку (`minecraft/` або `.minecraft/`).
    let dest_dir = instances_dir.join(config.id.to_string());
    let dest_game_dir = dest_dir.join(&config.game_dir_name);
    tokio::fs::create_dir_all(&dest_game_dir)
        .await
        .map_err(|e| CoreError::io(&dest_game_dir, e))?;

    let src_game_dir = if source_dir.join("minecraft").is_dir() {
        Some(source_dir.join("minecraft"))
    } else if source_dir.join(".minecraft").is_dir() {
        Some(source_dir.join(".minecraft"))
    } else {
        None
    };

    let src_dir_owned = source_dir.to_path_buf();
    let dest_dir_owned = dest_dir.clone();
    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        if let Some(src_mc) = src_game_dir {
            copy_tree_safe(&src_mc, &dest_game_dir)?;
        }
        // Додаткові каталоги Prism (`patches/`, `.index/`).
        for extra_sub in ["patches", ".index"] {
            let sub_src = src_dir_owned.join(extra_sub);
            if sub_src.is_dir() {
                copy_tree_safe(&sub_src, &dest_dir_owned.join(extra_sub))?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій копіювання інстансу Prism: {e}")))??;

    atomic::write_toml(&dest_dir.join(INSTANCE_CONFIG_FILE), &config).await?;
    atomic::write_json(&dest_dir.join(COMPONENTS_FILE), &components).await?;

    Ok(config)
}

fn parse_prism_ini(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with(';')
            || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            map.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    map
}

fn copy_tree_safe(src: &Path, dst: &Path) -> CoreResult<()> {
    std::fs::create_dir_all(dst).map_err(|e| CoreError::io(dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| CoreError::io(src, e))? {
        let entry = entry.map_err(|e| CoreError::io(src, e))?;
        let ty = entry
            .file_type()
            .map_err(|e| CoreError::io(entry.path(), e))?;
        let target = dst.join(entry.file_name());
        if ty.is_symlink() {
            // Пропускаємо симлінки, щоб уникнути витоку файлів за межі інстансу.
            continue;
        }
        if ty.is_dir() {
            copy_tree_safe(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), &target).map_err(|e| CoreError::io(&target, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::InstanceManager;
    use crate::model::LoaderKind;
    use uuid::Uuid;

    #[tokio::test]
    async fn imports_prism_instance_cfg_and_mmc_pack() {
        let root = std::env::temp_dir().join(format!("exm_prism_import_{}", Uuid::new_v4()));
        let prism_src = root.join("prism_inst");
        let target_instances = root.join("instances");
        tokio::fs::create_dir_all(prism_src.join(".minecraft/mods"))
            .await
            .unwrap();

        let cfg_text = "\
[General]
InstanceType=OneSix
name=Prism Fabric Pack
iconKey=flame
notes=Line1\\nLine2
totalTimePlayed=7200
OverrideMemory=true
MinMemAlloc=1024
MaxMemAlloc=6144
OverrideCommands=true
WrapperCommand=gamemoderun
CustomExtraKey=hello
";
        let pack_json = r#"{
  "formatVersion": 1,
  "components": [
    { "uid": "net.minecraft", "version": "1.21.4", "important": true },
    { "uid": "net.fabricmc.fabric-loader", "version": "0.16.10" }
  ]
}"#;
        tokio::fs::write(prism_src.join("instance.cfg"), cfg_text)
            .await
            .unwrap();
        tokio::fs::write(prism_src.join("mmc-pack.json"), pack_json)
            .await
            .unwrap();
        tokio::fs::write(prism_src.join(".minecraft/mods/sodium.jar"), b"fakejar")
            .await
            .unwrap();

        let imported = import_prism_instance(&prism_src, &target_instances)
            .await
            .unwrap();

        assert_eq!(imported.name, "Prism Fabric Pack");
        assert_eq!(imported.notes, "Line1\nLine2");
        assert_eq!(imported.total_played_secs, 7200);
        assert_eq!(
            imported.memory,
            Some(MemorySettings {
                min_mib: 1024,
                max_mib: 6144
            })
        );
        assert_eq!(imported.hooks.wrapper.as_deref(), Some("gamemoderun"));
        assert_eq!(
            imported.extra.get("CustomExtraKey").map(String::as_str),
            Some("hello")
        );

        let mgr = InstanceManager::new(target_instances.clone());
        let list = mgr.list().await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].minecraft_version, "1.21.4");
        assert_eq!(
            list[0].loader,
            Some((LoaderKind::Fabric, "0.16.10".to_owned()))
        );
        assert_eq!(list[0].mod_count, 1);

        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
