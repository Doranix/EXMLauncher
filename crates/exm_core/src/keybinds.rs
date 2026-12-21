//! Передпольотний радар конфліктів клавіш (Ідея #24).
//!
//! Розбирає рядки `key_*` із `options.txt` Minecraft, групує прив'язки за кодом клавіші
//! (із урахуванням модифікаторів `CONTROL`/`SHIFT`/`ALT` та ігноруванням неактивних
//! або безпечних контекстних перекриттів) і повертає відсортований звіт конфліктів.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Один запис прив'язки клавіші.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeybindEntry {
    /// Внутрішній ідентифікатор дії (напр. `key.inventory`, `key.jei.showRecipe`).
    pub action_id: String,
    /// Людиночитана назва дії для показу в UI.
    pub label: String,
    /// Нормалізований код клавіші (напр. `key.keyboard.r` або `key.keyboard.r:control`).
    pub key_code: String,
    /// Короткий підпис клавіші (напр. `R`, `Ctrl+R`, `Left Shift`, `Mouse 4`).
    pub display_key: String,
    /// Джерело прив'язки (напр. `options.txt`).
    pub source: String,
}

/// Група конфліктних дій, призначених на одну й ту саму клавішу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeybindConflict {
    /// Нормалізований код клавіші.
    pub key_code: String,
    /// Короткий підпис клавіші.
    pub display_key: String,
    /// Усі конфліктні прив'язки на цій клавіші (завжди `>= 2`).
    pub entries: Vec<KeybindEntry>,
}

/// Результат передпольотного сканування клавіш інстансу.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeybindReport {
    /// Загальна кількість активних (призначених) прив'язок.
    pub total_bindings: usize,
    /// Виявлені конфлікти, відсортовані від найбільшої кількості накладань.
    pub conflicts: Vec<KeybindConflict>,
}

impl KeybindReport {
    /// Повертає `true`, якщо знайдено принаймні один конфлікт клавіш.
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

/// Сканує `<game_dir>/options.txt` на наявність конфліктів клавіш.
///
/// Якщо файл ще не створений або недоступний для читання, повертає порожній [`KeybindReport`].
pub fn scan_game_dir(game_dir: &Path) -> KeybindReport {
    let options_path = game_dir.join("options.txt");
    let Ok(content) = std::fs::read_to_string(options_path) else {
        return KeybindReport::default();
    };
    scan_options_txt_str(&content)
}

/// Парсить вміст `options.txt` і формує [`KeybindReport`].
pub fn scan_options_txt_str(content: &str) -> KeybindReport {
    let mut entries = Vec::new();
    let mut seen_actions = HashSet::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if !line.starts_with("key_") {
            continue;
        }
        let Some((raw_key, raw_val)) = line.split_once(':') else {
            continue;
        };
        let action_id = raw_key.strip_prefix("key_").unwrap_or(raw_key).trim();
        if action_id.is_empty() {
            continue;
        }
        let Some(key_code) = normalize_key_code(raw_val) else {
            continue;
        };
        if !seen_actions.insert(action_id.to_owned()) {
            continue;
        }

        let display_key = format_key_display(&key_code);
        let label = format_action_label(action_id);
        entries.push(KeybindEntry {
            action_id: action_id.to_owned(),
            label,
            key_code,
            display_key,
            source: "options.txt".to_owned(),
        });
    }

    let total_bindings = entries.len();
    let conflicts = find_conflicts(&entries);

    KeybindReport {
        total_bindings,
        conflicts,
    }
}

/// Групує прив'язки за кодом клавіші та повертає реальні конфлікти.
///
/// Пропускає неактивні (`unknown` / `none` / `0`) клавіші та вузький перелік
/// безпечних контекстних перекриттів (наприклад, креативні `saveToolbarActivator` /
/// `loadToolbarActivator` і режим спостерігача `spectatorOutlines`).
pub fn find_conflicts(entries: &[KeybindEntry]) -> Vec<KeybindConflict> {
    let mut by_key: BTreeMap<String, Vec<KeybindEntry>> = BTreeMap::new();
    for entry in entries {
        if is_unbound(&entry.key_code) {
            continue;
        }
        by_key
            .entry(entry.key_code.clone())
            .or_default()
            .push(entry.clone());
    }

    let mut conflicts = Vec::new();
    for (key_code, group) in by_key {
        if group.len() < 2 {
            continue;
        }

        // Відкидаємо записи, які мають лише контекстно-безпечне перекриття з рештою групи.
        let filtered: Vec<KeybindEntry> = group
            .iter()
            .filter(|entry| {
                group.iter().any(|other| {
                    other.action_id != entry.action_id
                        && !is_benign_overlap(&entry.action_id, &other.action_id)
                })
            })
            .cloned()
            .collect();

        if filtered.len() < 2 {
            continue;
        }

        let display_key = filtered[0].display_key.clone();
        conflicts.push(KeybindConflict {
            key_code,
            display_key,
            entries: filtered,
        });
    }

    conflicts.sort_by(|a, b| {
        b.entries
            .len()
            .cmp(&a.entries.len())
            .then_with(|| a.display_key.cmp(&b.display_key))
    });
    conflicts
}

/// Нормалізує значення клавіші з `options.txt`; повертає `None`, якщо клавіша не призначена.
pub fn normalize_key_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if is_unbound(&lower) {
        return None;
    }

    // Формат Forge/NeoForge: `<key_code>:<MODIFIER>` (наприклад `key.keyboard.r:CONTROL`).
    if let Some((base, modifier)) = lower.split_once(':') {
        let base = base.trim();
        let modifier = modifier.trim();
        if base.is_empty() || is_unbound(base) {
            return None;
        }
        if modifier.is_empty() || modifier == "none" {
            return Some(base.to_owned());
        }
        return Some(format!("{base}:{modifier}"));
    }

    Some(lower)
}

fn is_unbound(key_code: &str) -> bool {
    matches!(
        key_code,
        "" | "0" | "none" | "unknown" | "key.keyboard.unknown" | "key.mouse.unknown"
    )
}

/// Контекстно-безпечні пари (активні в різних режимах гри).
fn is_benign_overlap(a: &str, b: &str) -> bool {
    const CONTEXT_ONLY: &[&str] = &[
        "key.saveToolbarActivator",
        "key.loadToolbarActivator",
        "key.spectatorOutlines",
    ];
    CONTEXT_ONLY.contains(&a) || CONTEXT_ONLY.contains(&b)
}

/// Перетворює технічний код клавіші (`key.keyboard.left.shift`, `key.keyboard.r:control`)
/// на зручний для людини підпис (`Left Shift`, `Ctrl+R`).
pub fn format_key_display(key_code: &str) -> String {
    let (base, modifier) = match key_code.split_once(':') {
        Some((b, m)) => (b, Some(m)),
        None => (key_code, None),
    };

    let base_label = if let Some(rest) = base.strip_prefix("key.keyboard.") {
        rest.split('.')
            .map(capitalize_token)
            .collect::<Vec<_>>()
            .join(" ")
    } else if let Some(rest) = base.strip_prefix("key.mouse.") {
        format!("Mouse {}", capitalize_token(rest))
    } else {
        base.to_owned()
    };

    match modifier {
        Some("control") | Some("ctrl") => format!("Ctrl+{base_label}"),
        Some("shift") => format!("Shift+{base_label}"),
        Some("alt") => format!("Alt+{base_label}"),
        Some(other) => format!("{}+{base_label}", capitalize_token(other)),
        None => base_label,
    }
}

/// Формує читабельну назву дії за її `action_id`.
pub fn format_action_label(action_id: &str) -> String {
    let clean = action_id.strip_prefix("key.").unwrap_or(action_id);
    clean
        .replace(['.', '_'], " ")
        .split_whitespace()
        .map(capitalize_token)
        .collect::<Vec<_>>()
        .join(" ")
}

fn capitalize_token(token: &str) -> String {
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(token.len());
    out.extend(first.to_uppercase());
    out.push_str(chars.as_str());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_real_conflicts_and_ignores_unbound() {
        let sample = "\
version:3955
lang:uk_ua
key_key.inventory:key.keyboard.e
key_key.mod_a.open:key.keyboard.r
key_key.mod_b.reload:key.keyboard.r
key_key.mod_c.ability:key.keyboard.r
key_key.unused_1:key.keyboard.unknown
key_key.unused_2:key.keyboard.unknown
key_key.legacy_unbound:0
key_key.drop:key.keyboard.q
";
        let report = scan_options_txt_str(sample);
        assert_eq!(report.total_bindings, 5);
        assert!(report.has_conflicts());
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].key_code, "key.keyboard.r");
        assert_eq!(report.conflicts[0].display_key, "R");
        assert_eq!(report.conflicts[0].entries.len(), 3);
    }

    #[test]
    fn respects_forge_modifiers_and_benign_creative_overlaps() {
        let sample = "\
key_key.mod_a.menu:key.keyboard.r
key_key.mod_b.alt_menu:key.keyboard.r:CONTROL
key_key.saveToolbarActivator:key.keyboard.c
key_key.zoom.activate:key.keyboard.c
key_key.spectatorOutlines:key.keyboard.x
key_key.minimap.toggle:key.keyboard.x
";
        let report = scan_options_txt_str(sample);
        assert_eq!(report.total_bindings, 6);
        assert!(!report.has_conflicts(), "unexpected conflicts: {:?}", report.conflicts);
    }

    #[test]
    fn sorts_conflicts_by_severity_and_formats_display_keys() {
        let sample = "\
key_key.a:key.keyboard.left.shift
key_key.b:key.keyboard.left.shift
key_key.c:key.keyboard.r
key_key.d:key.keyboard.r
key_key.e:key.keyboard.r
key_key.f:key.mouse.4
key_key.g:key.mouse.4
";
        let report = scan_options_txt_str(sample);
        assert_eq!(report.conflicts.len(), 3);
        assert_eq!(report.conflicts[0].display_key, "R");
        assert_eq!(report.conflicts[0].entries.len(), 3);
        assert_eq!(report.conflicts[1].display_key, "Left Shift");
        assert_eq!(report.conflicts[2].display_key, "Mouse 4");
    }

    #[test]
    fn missing_options_txt_returns_empty_report() {
        let dir = std::env::temp_dir().join("exm_core_keybinds_missing_dir");
        let report = scan_game_dir(&dir);
        assert_eq!(report.total_bindings, 0);
        assert!(!report.has_conflicts());
    }
}
