//! Локальний Crash Analyzer (Ідея #10): розбирає хвіст логу та свіжий `crash-reports/*.txt`
//! після падіння Minecraft із ненульовим exit code і повертає зрозумілий діагноз українською.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Людський діагноз причини вильоту Minecraft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashDiagnosis {
    pub title: String,
    pub explanation: String,
    pub suggestion: String,
    #[serde(default)]
    pub culprit: Option<String>,
    #[serde(default)]
    pub crash_file: Option<PathBuf>,
}

/// Аналізує буфер останніх рядків логу та найсвіжіший файл у `game_dir/crash-reports/`.
pub fn analyze_crash(log_tail: &[String], game_dir: &Path, exit_code: i32) -> CrashDiagnosis {
    let newest_report = find_newest_crash_report(&game_dir.join("crash-reports"));
    let report_text = newest_report
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();

    let mut combined = String::with_capacity(report_text.len() + log_tail.len() * 80);
    for line in log_tail {
        combined.push_str(line);
        combined.push('\n');
    }
    combined.push_str(&report_text);

    // 1. Нестача пам'яті (OutOfMemoryError)
    if combined.contains("java.lang.OutOfMemoryError") {
        return CrashDiagnosis {
            title: "Недостатньо оперативної пам'яті (OutOfMemoryError)".into(),
            explanation: "JVM вичерпала виділений ліміт ОЗП під час завантаження модів або світу."
                .into(),
            suggestion: "Збільште ліміт RAM (Xmx) у вкладці «Параметри» інстансу або Налаштуваннях."
                .into(),
            culprit: None,
            crash_file: newest_report,
        };
    }

    // 2. Невідповідність версії Java (UnsupportedClassVersionError)
    if combined.contains("UnsupportedClassVersionError")
        || combined.contains("has been compiled by a more recent version of the Java Runtime")
    {
        return CrashDiagnosis {
            title: "Невідповідна версія Java".into(),
            explanation: "Minecraft або один із модів вимагає новішу версію Java, ніж обрана для запуску."
                .into(),
            suggestion: "Перейдіть у Налаштування → Java Manager, завантажте актуальну Java (напр. 21 або 25) та залиште автопідбір."
                .into(),
            culprit: None,
            crash_file: newest_report,
        };
    }

    // 3. Конфлікт або відсутня залежність модів (Fabric / Quilt / Forge / NeoForge)
    if combined.contains("ModResolutionException")
        || combined.contains("Incompatible mods found")
        || combined.contains("Missing or unsupported mandatory dependencies")
        || combined.contains("MissingModException")
    {
        let detail = extract_first_matching_line(
            &combined,
            &[
                "Install ",
                "Requires ",
                "Missing ",
                "Mod ID:",
                "Replace mod ",
                "Incompatible",
            ],
        );
        return CrashDiagnosis {
            title: "Конфлікт або відсутня залежність мода".into(),
            explanation: detail.unwrap_or_else(|| {
                "Лоадер виявив несумісну версію мода або відсутню обов'язкову бібліотеку (напр. Fabric API)."
                    .into()
            }),
            suggestion: "Перевірте вкладку «Лог», встановіть відсутню залежність із Каталогу або тимчасово вимкніть проблемний мод."
                .into(),
            culprit: None,
            crash_file: newest_report,
        };
    }

    // 4. Помилка Mixin (часто вказує конкретний мод)
    if combined.contains("MixinApplyError")
        || combined.contains("MixinTransformerError")
        || combined.contains("InvalidInjectionException")
    {
        let culprit = extract_mixin_culprit(&combined);
        let explain = if let Some(ref c) = culprit {
            format!("Помилка ін'єкції Mixin у моді або конфігу «{c}» — імовірно, несумісність із цією версією Minecraft чи іншим модом.")
        } else {
            "Один із модів не зміг застосувати Mixin-патч до класів гри (несумісна версія або конфлікт модів)."
                .into()
        };
        return CrashDiagnosis {
            title: "Помилка Mixin-патча мода".into(),
            explanation: explain,
            suggestion: "Спробуйте оновити моди через «Оновити все» або вимкнути підозрілий мод тумблером у списку."
                .into(),
            culprit,
            crash_file: newest_report,
        };
    }

    // 5. Драйвер OpenGL / GLFW
    if combined.contains("GLFW_FORMAT_UNAVAILABLE")
        || combined.contains("GLFW error 65542")
        || combined.contains("WGL: The driver does not appear to support OpenGL")
        || combined.contains("GLX: Failed to create context")
    {
        return CrashDiagnosis {
            title: "Помилка графічного драйвера OpenGL / GLFW".into(),
            explanation: "Не вдалося створити OpenGL-контекст для вікна гри.".into(),
            suggestion: "Оновіть драйвери відеокарти або перемкніть опцію «Дискретна відеокарта» в Налаштуваннях."
                .into(),
            culprit: None,
            crash_file: newest_report,
        };
    }

    // 6. Загальний фолбек із витягом першої Exception-лінії
    let first_exc = extract_first_matching_line(
        &combined,
        &["Exception:", "Error:", "Caused by:", "Description:"],
    );
    CrashDiagnosis {
        title: format!("Гра аварійно завершилася (код {exit_code})"),
        explanation: first_exc.unwrap_or_else(|| {
            "Не вдалося автоматично визначити одну причину. Деталі дивіться у вкладці «Лог»."
                .into()
        }),
        suggestion: "Натисніть «↑ mclo.gs», щоб поділитися логом, або відкрийте останній crash-report."
            .into(),
        culprit: None,
        crash_file: newest_report,
    }
}

fn find_newest_crash_report(dir: &Path) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let now = std::time::SystemTime::now();
    rd.filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("txt"))
        .filter_map(|e| {
            let mtime = e.metadata().ok()?.modified().ok()?;
            // Беремо тільки свіжі репорти (не старіші 5 хв)
            let age = now.duration_since(mtime).ok()?;
            if age.as_secs() <= 300 {
                Some((mtime, e.path()))
            } else {
                None
            }
        })
        .max_by_key(|(mtime, _)| *mtime)
        .map(|(_, path)| path)
}

fn extract_first_matching_line(text: &str, needles: &[&str]) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if needles.iter().any(|n| trimmed.contains(n)) && trimmed.len() <= 240 {
            return Some(trimmed.to_owned());
        }
    }
    None
}

fn extract_mixin_culprit(text: &str) -> Option<String> {
    // Шукаємо патерн `from mod <id>` або `<name>.mixins.json`
    for line in text.lines() {
        if let Some(idx) = line.find("from mod ") {
            let rest = &line[idx + 9..];
            let token: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if !token.is_empty() {
                return Some(token);
            }
        }
        if let Some(idx) = line.find(".mixins.json") {
            let before = &line[..idx];
            let token = before
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
                .next()
                .unwrap_or("");
            if !token.is_empty() {
                return Some(token.to_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_oom_and_mixin_culprit() {
        let oom = analyze_crash(
            &["Exception in thread \"main\" java.lang.OutOfMemoryError: Java heap space".into()],
            Path::new("/nonexistent"),
            1,
        );
        assert!(oom.title.contains("OutOfMemoryError"));

        let mixin = analyze_crash(
            &[
                "org.spongepowered.asm.mixin.transformer.throwables.MixinTransformerError: failed".into(),
                "Caused by: Mixin apply for mod sodium failed sodium.mixins.json:ChunkMixin from mod sodium".into(),
            ],
            Path::new("/nonexistent"),
            1,
        );
        assert_eq!(mixin.culprit.as_deref(), Some("sodium"));
    }
}
