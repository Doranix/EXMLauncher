//! Автоматичний підбір безконфліктних оптимізаційних модів FPS під версію Minecraft і лоадер,
//! із профілями (`#1`), аналізом сумісності модів та генератором конфіг-патчів із бекапом (`#17`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::model::{InstalledMod, LoaderKind};
pub use exm_core::model::{
    ConfigPatch, ConfigPatchFormat, OptProfile, OptWarning, OptWarningSeverity, OptimizationPlan,
    PlannedOptSlot,
};

const OPT_BACKUP_DIR: &str = ".opt-backup";

/// Взаємовиключний слот оптимізації: обирається перший сумісний кандидат із `candidates`,
/// і слот пропускається цілком, якщо вже встановлено будь-який мод із `conflict_keys`.
pub(crate) struct OptSlot {
    pub(crate) candidates: &'static [(&'static str, &'static str)],
    pub(crate) conflict_keys: &'static [&'static str],
}

fn parse_mc_major_minor(mc_version: Option<&str>) -> (u32, u32) {
    let Some(v) = mc_version else {
        return (1, 21);
    };
    let mut parts = v.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
    let minor = parts
        .next()
        .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    (major, minor)
}

pub(crate) fn slot_has_conflict_or_present(
    existing: &[exm_core::model::InstalledMod],
    conflict_keys: &[&str],
) -> bool {
    existing.iter().any(|m| {
        let hay = format!(
            "{} {} {}",
            m.file_name.to_ascii_lowercase(),
            m.display_name.to_ascii_lowercase(),
            m.mod_id.as_deref().unwrap_or("").to_ascii_lowercase()
        );
        conflict_keys.iter().any(|k| hay.contains(k))
    })
}

/// Повертає підібраний безконфліктний набір оптимізаційних слотів під конкретну версію MC та лоадер.
pub(crate) fn optimization_slots_for(
    mc_version: Option<&str>,
    loader: exm_core::model::LoaderKind,
) -> Vec<OptSlot> {
    use exm_core::model::LoaderKind;

    let (major, minor) = parse_mc_major_minor(mc_version);
    // У MC 1.20+ (та 26.x+) рушій освітлення вже переписаний (Starlight не потрібен).
    let needs_starlight = major == 1 && (16..20).contains(&minor);
    let is_legacy_112 = major == 1 && minor <= 12;

    if is_legacy_112 {
        return match loader {
            LoaderKind::Forge => vec![
                OptSlot {
                    candidates: &[("vintagefix", "VintageFix")],
                    conflict_keys: &["vintagefix", "foamfix"],
                },
                OptSlot {
                    candidates: &[("phosphor", "Phosphor")],
                    conflict_keys: &["phosphor", "alfheim", "starlight"],
                },
            ],
            _ => Vec::new(),
        };
    }

    let mut slots = Vec::new();

    match loader {
        LoaderKind::Fabric | LoaderKind::Quilt => {
            slots.push(OptSlot {
                candidates: &[("sodium", "Sodium")],
                conflict_keys: &["sodium", "embeddium", "rubidium", "optifine", "vulkanmod"],
            });
            slots.push(OptSlot {
                candidates: &[("lithium", "Lithium")],
                conflict_keys: &["lithium", "radium", "canary"],
            });
            if needs_starlight {
                slots.push(OptSlot {
                    candidates: &[("starlight", "Starlight")],
                    conflict_keys: &["starlight", "phosphor", "scalablelux"],
                });
            }
            slots.push(OptSlot {
                candidates: &[("ferrite-core", "FerriteCore")],
                conflict_keys: &["ferritecore", "ferrite-core"],
            });
            slots.push(OptSlot {
                candidates: &[("modernfix", "ModernFix")],
                conflict_keys: &["modernfix"],
            });
            slots.push(OptSlot {
                candidates: &[("immediatelyfast", "ImmediatelyFast")],
                conflict_keys: &["immediatelyfast"],
            });
            slots.push(OptSlot {
                candidates: &[("entityculling", "Entity Culling")],
                conflict_keys: &["entityculling"],
            });
            slots.push(OptSlot {
                candidates: &[("moreculling", "More Culling")],
                conflict_keys: &["moreculling"],
            });
            slots.push(OptSlot {
                candidates: &[("badoptimizations", "BadOptimizations")],
                conflict_keys: &["badoptimizations"],
            });
            slots.push(OptSlot {
                candidates: &[("dynamic-fps", "Dynamic FPS")],
                conflict_keys: &["dynamic-fps", "dynamicfps"],
            });
        }
        LoaderKind::NeoForge => {
            slots.push(OptSlot {
                candidates: &[("sodium", "Sodium"), ("embeddium", "Embeddium")],
                conflict_keys: &["sodium", "embeddium", "rubidium", "optifine", "vulkanmod"],
            });
            slots.push(OptSlot {
                candidates: &[("lithium", "Lithium"), ("radium", "Radium")],
                conflict_keys: &["lithium", "radium", "canary"],
            });
            slots.push(OptSlot {
                candidates: &[("ferrite-core", "FerriteCore")],
                conflict_keys: &["ferritecore", "ferrite-core"],
            });
            slots.push(OptSlot {
                candidates: &[("modernfix", "ModernFix")],
                conflict_keys: &["modernfix"],
            });
            slots.push(OptSlot {
                candidates: &[("immediatelyfast", "ImmediatelyFast")],
                conflict_keys: &["immediatelyfast"],
            });
            slots.push(OptSlot {
                candidates: &[("entityculling", "Entity Culling")],
                conflict_keys: &["entityculling"],
            });
            slots.push(OptSlot {
                candidates: &[("moreculling", "More Culling")],
                conflict_keys: &["moreculling"],
            });
            slots.push(OptSlot {
                candidates: &[("badoptimizations", "BadOptimizations")],
                conflict_keys: &["badoptimizations"],
            });
            slots.push(OptSlot {
                candidates: &[("dynamic-fps", "Dynamic FPS")],
                conflict_keys: &["dynamic-fps", "dynamicfps"],
            });
        }
        LoaderKind::Forge => {
            slots.push(OptSlot {
                candidates: &[("embeddium", "Embeddium"), ("rubidium", "Rubidium")],
                conflict_keys: &["embeddium", "sodium", "rubidium", "optifine", "vulkanmod"],
            });
            slots.push(OptSlot {
                candidates: &[("radium", "Radium"), ("canary", "Canary")],
                conflict_keys: &["radium", "lithium", "canary"],
            });
            if needs_starlight {
                slots.push(OptSlot {
                    candidates: &[("starlight-forge", "Starlight")],
                    conflict_keys: &["starlight", "phosphor", "scalablelux"],
                });
            }
            slots.push(OptSlot {
                candidates: &[("ferrite-core", "FerriteCore")],
                conflict_keys: &["ferritecore", "ferrite-core"],
            });
            slots.push(OptSlot {
                candidates: &[("modernfix", "ModernFix")],
                conflict_keys: &["modernfix"],
            });
            slots.push(OptSlot {
                candidates: &[("immediatelyfast", "ImmediatelyFast")],
                conflict_keys: &["immediatelyfast"],
            });
            slots.push(OptSlot {
                candidates: &[("entityculling", "Entity Culling")],
                conflict_keys: &["entityculling"],
            });
            slots.push(OptSlot {
                candidates: &[("badoptimizations", "BadOptimizations")],
                conflict_keys: &["badoptimizations"],
            });
            slots.push(OptSlot {
                candidates: &[("dynamic-fps", "Dynamic FPS")],
                conflict_keys: &["dynamic-fps", "dynamicfps"],
            });
        }
        LoaderKind::Vanilla | LoaderKind::LiteLoader => {}
    }

    slots
}

/// Повертає розширений набір оптимізаційних слотів із урахуванням обраного [`OptProfile`] (#1, #17).
pub(crate) fn optimization_slots_for_profile(
    mc_version: Option<&str>,
    loader: LoaderKind,
    profile: OptProfile,
) -> Vec<OptSlot> {
    let base = optimization_slots_for(mc_version, loader);
    if base.is_empty() {
        return base;
    }

    match profile {
        OptProfile::Minimal => base
            .into_iter()
            .filter(|s| {
                let slug = s.candidates[0].0;
                matches!(
                    slug,
                    "lithium"
                        | "radium"
                        | "ferrite-core"
                        | "modernfix"
                        | "entityculling"
                        | "vintagefix"
                        | "phosphor"
                )
            })
            .collect(),
        OptProfile::Balanced => base,
        OptProfile::MaxIgpu => {
            let mut slots = base;
            if matches!(loader, LoaderKind::Fabric | LoaderKind::Quilt) {
                slots.push(OptSlot {
                    candidates: &[("noisium", "Noisium")],
                    conflict_keys: &["noisium"],
                });
                slots.push(OptSlot {
                    candidates: &[("c2me-fabric", "C2ME")],
                    conflict_keys: &["c2me", "c2me-fabric"],
                });
            } else if matches!(loader, LoaderKind::NeoForge) {
                slots.push(OptSlot {
                    candidates: &[("noisium", "Noisium")],
                    conflict_keys: &["noisium"],
                });
            }
            slots
        }
        OptProfile::ShadersReady => {
            let mut slots = base;
            match loader {
                LoaderKind::Fabric | LoaderKind::Quilt | LoaderKind::NeoForge => {
                    slots.push(OptSlot {
                        candidates: &[("iris", "Iris Shaders")],
                        conflict_keys: &["iris", "oculus", "optifine"],
                    });
                }
                LoaderKind::Forge => {
                    slots.push(OptSlot {
                        candidates: &[("oculus", "Oculus")],
                        conflict_keys: &["oculus", "iris", "optifine"],
                    });
                }
                _ => {}
            }
            slots
        }
    }
}

/// Аналізує встановлені моди на конфлікти з оптимізаторами та обраним профілем (#17).
pub fn analyze_compatibility(existing: &[InstalledMod], profile: OptProfile) -> Vec<OptWarning> {
    let mut warnings = Vec::new();

    let has = |keys: &[&str]| -> Option<String> {
        existing.iter().find_map(|m| {
            let hay = format!(
                "{} {} {}",
                m.file_name.to_ascii_lowercase(),
                m.display_name.to_ascii_lowercase(),
                m.mod_id.as_deref().unwrap_or("").to_ascii_lowercase()
            );
            keys.iter()
                .any(|k| hay.contains(k))
                .then(|| m.display_name.clone())
        })
    };

    if let Some(name) = has(&["optifine"]) {
        warnings.push(OptWarning {
            severity: OptWarningSeverity::Warning,
            mod_name: name,
            message: "OptiFine несумісний із сучасними рендер-оптимізаторами (Sodium/Embeddium/Iris).".into(),
            recommendation: "Видаліть OptiFine, якщо хочете перейти на сучасний стек FPS.".into(),
        });
    }

    if let Some(name) = has(&["vulkanmod"]) {
        warnings.push(OptWarning {
            severity: OptWarningSeverity::Warning,
            mod_name: name,
            message: "VulkanMod використовує власний Vulkan-рендерер і конфліктує з Sodium та більшістю шейдерпаків.".into(),
            recommendation: if profile == OptProfile::ShadersReady {
                "Для шейдерів краще замінити VulkanMod на Sodium + Iris.".into()
            } else {
                "Слот Sodium/Embeddium буде автоматично пропущено.".into()
            },
        });
    }

    if let Some(name) = has(&["create"]) && has(&["iris", "oculus"]).is_some() {
        warnings.push(OptWarning {
            severity: OptWarningSeverity::Warning,
            mod_name: name,
            message: "Create разом із шейдерами може мати просідання FPS або артефакти кінетики Flywheel.".into(),
            recommendation: "Переконайтеся, що встановлено сумісний Flywheel-адаптер для шейдерів.".into(),
        });
    }

    if profile == OptProfile::MaxIgpu {
        if let Some(name) = has(&["mekanism", "thermal", "botania"]) {
            warnings.push(OptWarning {
                severity: OptWarningSeverity::Info,
                mod_name: name,
                message: "Важкий індустріальний/магічний мод у поєднанні з агресивним cull-профілем може миготіти на дальніх машинах.".into(),
                recommendation: "За появи артефактів оберіть профіль «Збалансований».".into(),
            });
        }
        if let Some(name) = has(&["iris", "oculus"]) {
            warnings.push(OptWarning {
                severity: OptWarningSeverity::Info,
                mod_name: name,
                message: "У збірці вже встановлено рушій шейдерів.".into(),
                recommendation: "Розгляньте профіль «Під шейдери» для плавнішого фреймтайму.".into(),
            });
        }
    }

    if let Some(name) = has(&["appliedenergistics2", "ae2"]) && has(&["modernfix"]).is_some() {
        warnings.push(OptWarning {
            severity: OptWarningSeverity::Info,
            mod_name: name,
            message: "AE2 + ModernFix: іноді моделі терміналів повільніше прогріваються з увімкненим dynamic resources.".into(),
            recommendation: "Якщо текстури мерехтять, вимкніть dynamicResources у конфізі ModernFix.".into(),
        });
    }

    warnings
}

/// Формує безпечні патчі конфігурації під обраний профіль (#17), не чіпаючи керування чи звук.
pub fn generate_config_patches(profile: OptProfile) -> Vec<ConfigPatch> {
    let mut opts = BTreeMap::new();
    match profile {
        OptProfile::Minimal => {}
        OptProfile::Balanced => {
            opts.insert("entityDistanceScaling".into(), "0.85".into());
            opts.insert("simulationDistance".into(), "8".into());
            opts.insert("mipmapLevels".into(), "2".into());
        }
        OptProfile::MaxIgpu => {
            opts.insert("renderDistance".into(), "8".into());
            opts.insert("simulationDistance".into(), "6".into());
            opts.insert("entityDistanceScaling".into(), "0.65".into());
            opts.insert("mipmapLevels".into(), "1".into());
            opts.insert("graphicsMode".into(), "0".into()); // Fast
            opts.insert("ao".into(), "false".into());
            opts.insert("particles".into(), "1".into()); // Decreased
            opts.insert("renderClouds".into(), "\"false\"".into());
        }
        OptProfile::ShadersReady => {
            opts.insert("simulationDistance".into(), "8".into());
            opts.insert("entityDistanceScaling".into(), "0.9".into());
            opts.insert("mipmapLevels".into(), "4".into());
            opts.insert("ao".into(), "true".into());
        }
    }

    let mut patches = Vec::new();
    if !opts.is_empty() {
        patches.push(ConfigPatch {
            relative_path: "options.txt".into(),
            summary: format!("Налаштування графіки для профілю «{}»", profile.display_name()),
            format: ConfigPatchFormat::KeyValueTxt,
            entries: opts,
        });
    }

    let mut culling = BTreeMap::new();
    match profile {
        OptProfile::MaxIgpu => {
            culling.insert("tracingDistance".into(), "64".into());
            culling.insert("sleepDelay".into(), "10".into());
        }
        OptProfile::Balanced | OptProfile::ShadersReady => {
            culling.insert("tracingDistance".into(), "96".into());
            culling.insert("sleepDelay".into(), "10".into());
        }
        OptProfile::Minimal => {}
    }
    if !culling.is_empty() {
        patches.push(ConfigPatch {
            relative_path: "config/entityculling.json".into(),
            summary: "Баланс дистанції відсікання прихованих сутностей".into(),
            format: ConfigPatchFormat::JsonMerge,
            entries: culling,
        });
    }

    patches
}

/// Будує повний [`OptimizationPlan`] (слоти, пропущені конфлікти, попередження, патчі конфігів).
pub fn build_optimization_plan(
    mc_version: Option<&str>,
    loader: LoaderKind,
    existing: &[InstalledMod],
    profile: OptProfile,
) -> OptimizationPlan {
    let raw_slots = optimization_slots_for_profile(mc_version, loader, profile);
    let mut slots_to_install = Vec::new();
    let mut skipped_slots = Vec::new();

    for slot in raw_slots {
        let (slug, name) = slot.candidates[0];
        if slot_has_conflict_or_present(existing, slot.conflict_keys) {
            skipped_slots.push(PlannedOptSlot {
                primary_slug: slug.to_owned(),
                display_name: name.to_owned(),
                skipped_reason: Some("вже встановлено або є альтернатива".into()),
            });
        } else {
            slots_to_install.push(PlannedOptSlot {
                primary_slug: slug.to_owned(),
                display_name: name.to_owned(),
                skipped_reason: None,
            });
        }
    }

    OptimizationPlan {
        profile,
        slots_to_install,
        skipped_slots,
        warnings: analyze_compatibility(existing, profile),
        config_patches: generate_config_patches(profile),
    }
}

/// Оновлює ключі у `options.txt`-подібному тексті, зберігаючи порядок та всі інші рядки.
fn merge_key_value_txt(existing: &str, entries: &BTreeMap<String, String>) -> String {
    let mut remaining = entries.clone();
    let mut lines: Vec<String> = existing
        .lines()
        .map(|line| {
            if let Some((k, _)) = line.split_once(':')
                && let Some(new_val) = remaining.remove(k)
            {
                format!("{k}:{new_val}")
            } else {
                line.to_owned()
            }
        })
        .collect();
    for (k, v) in remaining {
        lines.push(format!("{k}:{v}"));
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Застосовує [`ConfigPatch`] до `game_dir`, попередньо створюючи бекап у `.opt-backup/`.
pub async fn apply_config_patches_with_backup(
    game_dir: &Path,
    patches: &[ConfigPatch],
) -> CoreResult<Vec<PathBuf>> {
    let backup_root = game_dir.join(OPT_BACKUP_DIR);
    let mut backed_up = Vec::new();

    for patch in patches {
        let target = safe_join(game_dir, Path::new(&patch.relative_path))?;
        let backup = safe_join(&backup_root, Path::new(&patch.relative_path))?;

        if target.is_file() {
            if let Some(parent) = backup.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| CoreError::io(parent, e))?;
            }
            tokio::fs::copy(&target, &backup)
                .await
                .map_err(|e| CoreError::io(&backup, e))?;
            backed_up.push(backup);
        }

        let current = tokio::fs::read_to_string(&target).await.unwrap_or_default();
        let updated = match patch.format {
            ConfigPatchFormat::KeyValueTxt => merge_key_value_txt(&current, &patch.entries),
            ConfigPatchFormat::JsonMerge => {
                let mut obj = serde_json::from_str::<serde_json::Value>(&current)
                    .ok()
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                for (k, v) in &patch.entries {
                    let parsed = v
                        .parse::<i64>()
                        .map(serde_json::Value::from)
                        .or_else(|_| v.parse::<bool>().map(serde_json::Value::from))
                        .unwrap_or_else(|_| serde_json::Value::String(v.clone()));
                    obj.insert(k.clone(), parsed);
                }
                serde_json::to_string_pretty(&serde_json::Value::Object(obj))? + "\n"
            }
        };

        atomic::write_bytes(&target, updated.as_bytes()).await?;
    }

    Ok(backed_up)
}

/// Відновлює збережені бекапи конфігів із `.opt-backup/` і прибирає директорію бекапу.
pub async fn restore_config_backup(game_dir: &Path) -> CoreResult<usize> {
    let backup_root = game_dir.join(OPT_BACKUP_DIR);
    if !backup_root.is_dir() {
        return Ok(0);
    }

    let mut restored = 0usize;
    let mut stack = vec![backup_root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file()
                && let Ok(rel) = path.strip_prefix(&backup_root)
            {
                let dst = safe_join(game_dir, rel)?;
                if let Some(parent) = dst.parent() {
                    tokio::fs::create_dir_all(parent)
                        .await
                        .map_err(|e| CoreError::io(parent, e))?;
                }
                tokio::fs::copy(&path, &dst)
                    .await
                    .map_err(|e| CoreError::io(&dst, e))?;
                restored += 1;
            }
        }
    }

    let _ = tokio::fs::remove_dir_all(&backup_root).await;
    Ok(restored)
}


#[cfg(test)]
mod opt_pack_tests {
    use super::*;
    use exm_core::model::LoaderKind;

    #[test]
    fn optimization_slots_are_version_aware_and_conflict_free() {
        // 1.19.2 Fabric має Starlight (до рерайту освітлення 1.20)
        let f119 = optimization_slots_for(Some("1.19.2"), LoaderKind::Fabric);
        assert!(f119.iter().any(|s| s.candidates[0].0 == "starlight"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "sodium"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "moreculling"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "badoptimizations"));
        assert!(f119.iter().any(|s| s.candidates[0].0 == "dynamic-fps"));

        // 26.4 Fabric НЕ додає Starlight (освітлення вже в ванілі з 1.20)
        let f26 = optimization_slots_for(Some("26.4"), LoaderKind::Fabric);
        assert!(!f26.iter().any(|s| s.candidates[0].0 == "starlight"));
        assert_eq!(f26.len(), 9);

        // 1.20.1 Forge використовує Embeddium + Radium (не Sodium + Lithium)
        let fg120 = optimization_slots_for(Some("1.20.1"), LoaderKind::Forge);
        assert!(fg120.iter().any(|s| s.candidates[0].0 == "embeddium"));
        assert!(fg120.iter().any(|s| s.candidates[0].0 == "radium"));
        assert!(!fg120.iter().any(|s| s.candidates[0].0 == "starlight-forge"));

        // 1.12.2 Forge використовує ретро-набір VintageFix + Phosphor
        let fg112 = optimization_slots_for(Some("1.12.2"), LoaderKind::Forge);
        assert!(fg112.iter().any(|s| s.candidates[0].0 == "vintagefix"));

        // Захист від конфліктів: якщо вже стоїть VulkanMod або OptiFine, слот Sodium пропускається
        let existing = vec![exm_core::model::InstalledMod {
            file_name: "VulkanMod-1.21.4.jar".into(),
            display_name: "VulkanMod".into(),
            enabled: true,
            size: 1024,
            mod_id: Some("vulkanmod".into()),
            version: None,
            description: None,
            icon_path: None,
            platform: None,
            project_id: None,
            version_id: None,
            sha256: None,
            sha512: None,
        }];
        let renderer_slot = &f26[0];
        assert!(slot_has_conflict_or_present(&existing, renderer_slot.conflict_keys));
    }

    fn make_mod(name: &str, id: &str) -> InstalledMod {
        InstalledMod {
            file_name: format!("{id}-1.0.jar"),
            display_name: name.into(),
            enabled: true,
            size: 1024,
            mod_id: Some(id.into()),
            version: None,
            description: None,
            icon_path: None,
            platform: None,
            project_id: None,
            version_id: None,
            sha256: None,
            sha512: None,
        }
    }

    #[test]
    fn profiles_and_compatibility_warnings_work() {
        let minimal = optimization_slots_for_profile(
            Some("1.21.4"),
            LoaderKind::Fabric,
            OptProfile::Minimal,
        );
        let max_igpu = optimization_slots_for_profile(
            Some("1.21.4"),
            LoaderKind::Fabric,
            OptProfile::MaxIgpu,
        );
        let shaders = optimization_slots_for_profile(
            Some("1.21.4"),
            LoaderKind::Fabric,
            OptProfile::ShadersReady,
        );
        assert!(minimal.len() < max_igpu.len());
        assert!(max_igpu.iter().any(|s| s.candidates[0].0 == "noisium"));
        assert!(shaders.iter().any(|s| s.candidates[0].0 == "iris"));

        let mods = vec![
            make_mod("Create", "create"),
            make_mod("Iris Shaders", "iris"),
            make_mod("Mekanism", "mekanism"),
        ];
        let plan = build_optimization_plan(
            Some("1.21.4"),
            LoaderKind::Fabric,
            &mods,
            OptProfile::MaxIgpu,
        );
        assert!(plan.warnings.len() >= 3);
        assert!(!plan.config_patches.is_empty());
    }

    #[tokio::test]
    async fn config_patches_apply_with_backup_and_restore() {
        let root = std::env::temp_dir().join(format!("exm_opt_patch_{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let options_path = root.join("options.txt");
        tokio::fs::write(
            &options_path,
            "renderDistance:16\nkey_key.jump:key.keyboard.space\n",
        )
        .await
        .unwrap();

        let patches = generate_config_patches(OptProfile::MaxIgpu);
        let backups = apply_config_patches_with_backup(&root, &patches)
            .await
            .unwrap();
        assert!(!backups.is_empty());

        let updated = tokio::fs::read_to_string(&options_path).await.unwrap();
        assert!(updated.contains("renderDistance:8"));
        assert!(updated.contains("key_key.jump:key.keyboard.space"));

        let ec = tokio::fs::read_to_string(root.join("config/entityculling.json"))
            .await
            .unwrap();
        assert!(ec.contains("\"tracingDistance\": 64"));

        let restored = restore_config_backup(&root).await.unwrap();
        assert_eq!(restored, 1);
        let reverted = tokio::fs::read_to_string(&options_path).await.unwrap();
        assert!(reverted.contains("renderDistance:16"));

        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
