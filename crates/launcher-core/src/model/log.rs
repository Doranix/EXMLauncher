//! Лог-рядки гри, сервера та лаунчера.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Рівень логу (евристично визначається з рядка log4j / stderr).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl LogLevel {
    /// Евристичне визначення рівня з сирого рядка (`[main/WARN]`, `ERROR`, stderr…).
    pub fn detect(line: &str, from_stderr: bool) -> Self {
        // Шукаємо лише в «шапці» рядка, щоб не реагувати на слова в тексті повідомлення.
        let head: String = line.chars().take(96).collect::<String>().to_ascii_uppercase();

        const MARKERS: &[(&str, LogLevel)] = &[
            ("/FATAL]", LogLevel::Fatal),
            ("[FATAL]", LogLevel::Fatal),
            ("/ERROR]", LogLevel::Error),
            ("[ERROR]", LogLevel::Error),
            ("/WARN]", LogLevel::Warn),
            ("[WARN]", LogLevel::Warn),
            ("[WARNING]", LogLevel::Warn),
            ("/INFO]", LogLevel::Info),
            ("[INFO]", LogLevel::Info),
            ("/DEBUG]", LogLevel::Debug),
            ("[DEBUG]", LogLevel::Debug),
            ("/TRACE]", LogLevel::Trace),
            ("[TRACE]", LogLevel::Trace),
        ];

        for (marker, level) in MARKERS {
            if head.contains(marker) {
                return *level;
            }
        }

        let trimmed = line.trim_start();
        if trimmed.starts_with("Exception in thread")
            || trimmed.starts_with("Caused by:")
            || trimmed.starts_with("at ")
            || trimmed.starts_with("java.lang.")
        {
            return LogLevel::Error;
        }

        if from_stderr { LogLevel::Warn } else { LogLevel::Info }
    }
}

/// Рядок логу з часовою міткою (для буфера консолі та експорту на mclo.gs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    pub at: DateTime<Utc>,
    pub level: LogLevel,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_log4j_levels_and_stack_traces() {
        assert_eq!(
            LogLevel::detect("[12:00:01] [Render thread/WARN]: Missing sound", false),
            LogLevel::Warn
        );
        assert_eq!(
            LogLevel::detect("[12:00:01] [main/ERROR]: Boom", false),
            LogLevel::Error
        );
        assert_eq!(
            LogLevel::detect("[12:00:01] [main/INFO]: Setting user: Steve", true),
            LogLevel::Info
        );
        assert_eq!(
            LogLevel::detect("\tat net.minecraft.client.Main.main(Main.java:1)", false),
            LogLevel::Error
        );
        assert_eq!(LogLevel::detect("plain stdout", false), LogLevel::Info);
        assert_eq!(LogLevel::detect("plain stderr", true), LogLevel::Warn);
    }
}
