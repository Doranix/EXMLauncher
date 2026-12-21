//! Завантаження логів на `mclo.gs` із попередньою автоцензурою IP-адрес, токенів і шляхів.

use serde::Deserialize;

use exm_core::error::{CoreError, CoreResult};

const MCLO_GS_API: &str = "https://api.mclo.gs/1/log";

#[derive(Debug, Deserialize)]
struct MclogsResponse {
    success: bool,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Автоцензура чутливих даних перед відправкою логу на зовнішній сервіс:
/// маскує IPv4-адреси (крім `127.0.0.1`/`0.0.0.0`), accessToken / Bearer, домашній каталог користувача.
pub fn redact_sensitive_log(raw: &str) -> String {
    let mut out = raw.to_owned();

    // Маскуємо домашній шлях користувача
    if let Ok(home) = std::env::var("HOME")
        && home.len() > 3
    {
        out = out.replace(&home, "~");
    }
    if let Ok(user_profile) = std::env::var("USERPROFILE")
        && user_profile.len() > 3
    {
        out = out.replace(&user_profile, "~");
    }

    // Маскуємо токени в аргументах та рядках
    let mut sanitized_lines = Vec::with_capacity(out.lines().count());
    for line in out.lines() {
        let mut line = mask_token_flag(line, "--accessToken");
        line = mask_token_flag(&line, "token:");
        line = mask_token_flag(&line, "Bearer");
        line = mask_ipv4_addresses(&line);
        sanitized_lines.push(line);
    }

    sanitized_lines.join("\n")
}

fn mask_token_flag(line: &str, marker: &str) -> String {
    if !line.contains(marker) {
        return line.to_owned();
    }
    let mut result = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(idx) = rest.find(marker) {
        result.push_str(&rest[..idx + marker.len()]);
        let after = &rest[idx + marker.len()..];
        if marker.ends_with(':') {
            let end = after
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',' || c == '}')
                .unwrap_or(after.len());
            result.push_str("***");
            rest = &after[end..];
        } else {
            let ws_len = after.len() - after.trim_start().len();
            result.push_str(&after[..ws_len]);
            let trimmed = &after[ws_len..];
            let end = trimmed
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',')
                .unwrap_or(trimmed.len());
            if end > 0 {
                result.push_str("***");
                rest = &trimmed[end..];
            } else {
                rest = trimmed;
            }
        }
    }
    result.push_str(rest);
    result
}

fn mask_ipv4_addresses(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut dots = 0usize;
            let mut j = i;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                if bytes[j] == b'.' {
                    dots += 1;
                }
                j += 1;
            }
            let candidate = &line[start..j];
            if dots == 3
                && let Some(octets) = parse_ipv4(candidate)
            {
                if octets == [127, 0, 0, 1] || octets == [0, 0, 0, 0] {
                    out.push_str(candidate);
                } else {
                    out.push_str("[REDACTED_IP]");
                }
                i = j;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn parse_ipv4(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (idx, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 {
            return None;
        }
        octets[idx] = p.parse::<u8>().ok()?;
    }
    Some(octets)
}

/// Завантажує очищений лог на `https://api.mclo.gs/1/log` і повертає URL.
pub async fn upload_to_mclogs(client: &reqwest::Client, raw_log: &str) -> CoreResult<String> {
    let cleaned = redact_sensitive_log(raw_log);
    if cleaned.trim().is_empty() {
        return Err(CoreError::InvalidConfig("лог порожній — нічого завантажувати".into()));
    }

    let resp = client
        .post(MCLO_GS_API)
        .form(&[("content", cleaned.as_str())])
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        return Err(CoreError::Internal(format!(
            "mclo.gs повернув HTTP {status}"
        )));
    }

    let parsed: MclogsResponse = resp.json().await?;
    if parsed.success {
        parsed
            .url
            .ok_or_else(|| CoreError::Internal("mclo.gs не повернув URL".into()))
    } else {
        Err(CoreError::Internal(
            parsed
                .error
                .unwrap_or_else(|| "невідома помилка mclo.gs".into()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_tokens_and_ips() {
        let sample = "Args: --accessToken eyJhbGciOi.secret.tok --userType msa\nConnecting to 192.168.1.45:25565 (local 127.0.0.1)\nHeader: Bearer abc123xyz";
        let redacted = redact_sensitive_log(sample);
        assert!(!redacted.contains("eyJhbGciOi"));
        assert!(!redacted.contains("192.168.1.45"));
        assert!(redacted.contains("127.0.0.1"));
        assert!(!redacted.contains("abc123xyz"));
        assert!(redacted.contains("[REDACTED_IP]"));
    }
}
