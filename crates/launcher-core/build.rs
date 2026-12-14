//! Підхоплює build-time ключ проєкту (`EXM_CF_API_KEY`) зі змінних середовища
//! або кореневого `.env` (який ігнорується Git), щоб кінцевий користувач ніколи не вводив API-ключі вручну.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=EXM_CF_API_KEY");

    let env_path = Path::new("../../.env");
    println!("cargo:rerun-if-changed={}", env_path.display());

    let dotenv = std::fs::read_to_string(env_path).unwrap_or_default();
    let value = std::env::var("EXM_CF_API_KEY")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| parse_dotenv_key(&dotenv, "EXM_CF_API_KEY"));

    if let Some(val) = value {
        println!("cargo:rustc-env=EXM_BUILD_CF_API_KEY={}", val.trim());
    }
}

fn parse_dotenv_key(content: &str, key: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if k.trim() == key {
            let unquoted = v
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_owned();
            if !unquoted.is_empty() {
                return Some(unquoted);
            }
        }
    }
    None
}
