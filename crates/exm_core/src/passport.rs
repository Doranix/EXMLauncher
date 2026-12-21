//! Портативний «Цифровий паспорт» профілю `.exmpass` (Ідея #11).
//!
//! Пакує легкий архів профілю (без `.jar`-файлів, збережень світів і логів) для перенесення
//! між пристроями:
//! - `manifest.json` — метадані, версія формату та SHA-256 усіх файлів усередині архіву;
//! - `config.toml` — очищена глобальна конфігурація (без `curseforge_api_key` та `msa_client_id`);
//! - `identity.json.enc` — зашифрований `identity.json` (Ed25519) через `PBKDF2-HMAC-SHA256`
//!   (600 000 ітерацій) + `AES-256-GCM` із доменно-розділеним AAD;
//! - `friends.json` — список друзів (якщо є);
//! - `skins/wardrobe.json` та пов'язані PNG у `skins/` і `capes/`;
//! - `instances/<id>/{instance.toml,components.json,sync-manifest.json}` — лише легкі маніфести.
//!
//! Гарантії безпеки:
//! - Експорт приватного ключа `identity.json` без непорожнього пароля заборонено.
//! - На імпорті діють allowlist шляхів, `fs::safe_join`, ліміти розміру/кількості (anti zip-bomb),
//!   обов'язкова звірка SHA-256 кожного файлу, атомарний запис і права `0600` на Unix для `identity.json`.
//! - При невірному паролі або пошкодженні архіву жодні файли не перезаписуються.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2::{self, PBKDF2_HMAC_SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::config::{GlobalConfig, load_global_config};
use crate::error::{CoreError, CoreResult};
use crate::fs::{atomic, safe_join};
use crate::model::WardrobeState;
use crate::paths::AppPaths;
use crate::store;

/// Поточна версія формату архіву `.exmpass`.
pub const EXMPASS_FORMAT_VERSION: u32 = 1;
/// Версія зашифрованого конверта приватного ключа.
pub const ENVELOPE_VERSION: u32 = 1;
/// Кількість ітерацій PBKDF2-HMAC-SHA256 для експорту (OWASP 2023+).
const DEFAULT_PBKDF2_ITERATIONS: u32 = 600_000;
const MIN_PBKDF2_ITERATIONS: u32 = 100_000;
const MAX_PBKDF2_ITERATIONS: u32 = 5_000_000;
const IDENTITY_AAD: &[u8] = b"EXMLauncher/exmpass/v1/identity.json";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

/// Ліміти захисту від zip-bomb під час імпорту.
const MAX_ARCHIVE_ENTRIES: usize = 2048;
const MAX_SINGLE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_EXTRACTED_BYTES: u64 = 128 * 1024 * 1024;

/// Запис про один файл усередині `.exmpass` (для перевірки цілісності).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExmPassFileEntry {
    /// Безпечний відносний шлях із `/`.
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

/// Зашифрований конверт для `identity.json.enc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    pub version: u32,
    pub kdf: String,
    pub iterations: u32,
    pub cipher: String,
    pub salt_hex: String,
    pub nonce_hex: String,
    pub ciphertext_hex: String,
}

/// Маніфест `manifest.json` всередині архіву `.exmpass`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExmPassManifest {
    pub format_version: u32,
    pub app_version: String,
    pub exported_at: DateTime<Utc>,
    pub includes_identity: bool,
    pub includes_friends: bool,
    pub includes_config: bool,
    pub skin_count: usize,
    pub cape_count: usize,
    pub instance_ids: Vec<String>,
    pub files: Vec<ExmPassFileEntry>,
}

/// Параметри експорту `.exmpass`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassportExportOptions {
    /// Включати приватний ключ `identity.json` (вимагає непорожній `password`).
    pub include_identity: bool,
    pub include_friends: bool,
    pub include_config: bool,
    pub include_wardrobe: bool,
    pub include_instance_manifests: bool,
    /// Пароль для шифрування `identity.json` (`PBKDF2-HMAC-SHA256` + `AES-256-GCM`).
    pub password: Option<String>,
}

impl Default for PassportExportOptions {
    fn default() -> Self {
        Self {
            include_identity: true,
            include_friends: true,
            include_config: true,
            include_wardrobe: true,
            include_instance_manifests: true,
            password: None,
        }
    }
}

/// Параметри імпорту `.exmpass`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassportImportOptions {
    /// Пароль для розшифрування `identity.json.enc` (якщо він є в архіві).
    pub password: Option<String>,
    /// Перезаписувати наявний `identity.json`, якщо він уже існує.
    pub overwrite_identity: bool,
    /// Перезаписувати наявний `config.toml`.
    pub overwrite_config: bool,
    /// Імпортувати список друзів `friends.json`.
    pub import_friends: bool,
    /// Імпортувати Гардероб (`skins/wardrobe.json` + PNG).
    pub import_wardrobe: bool,
    /// Імпортувати легкі маніфести інстансів (`instance.toml`, `components.json`, `sync-manifest.json`).
    pub import_instance_manifests: bool,
}

impl PassportImportOptions {
    /// Зручний пресет: імпортувати все доступне з перезаписом конфігу й ідентичності.
    pub fn full(password: Option<String>) -> Self {
        Self {
            password,
            overwrite_identity: true,
            overwrite_config: true,
            import_friends: true,
            import_wardrobe: true,
            import_instance_manifests: true,
        }
    }
}

/// Підсумок імпорту `.exmpass`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassportImportReport {
    pub manifest: ExmPassManifest,
    pub imported_files: usize,
    pub identity_restored: bool,
    pub skipped_existing_identity: bool,
    pub skipped_existing_config: bool,
    pub instance_ids: Vec<String>,
}

/// Збирає й атомарно зберігає компактний архів `.exmpass` за шляхом `dest_path`.
pub async fn export_passport(
    paths: &AppPaths,
    dest_path: &Path,
    opts: &PassportExportOptions,
) -> CoreResult<ExmPassManifest> {
    let mut payload: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut includes_identity = false;
    let mut includes_friends = false;
    let mut includes_config = false;
    let mut skin_count = 0usize;
    let mut cape_count = 0usize;
    let mut instance_ids = Vec::new();

    // 1. Приватний ключ Ed25519 (обов'язково під паролем).
    if opts.include_identity {
        let identity_path = paths.data_dir.join("identity.json");
        if tokio::fs::metadata(&identity_path).await.is_ok() {
            let password = opts
                .password
                .as_deref()
                .filter(|p| !p.is_empty())
                .ok_or_else(|| {
                    CoreError::InvalidConfig(
                        "Для експорту identity.json потрібно задати непорожній пароль".into(),
                    )
                })?;
            let raw_identity = tokio::fs::read(&identity_path)
                .await
                .map_err(|e| CoreError::io(&identity_path, e))?;
            let pwd = password.to_owned();
            let envelope = tokio::task::spawn_blocking(move || {
                encrypt_identity_bytes(&raw_identity, &pwd)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("Помилка потоку шифрування: {e}")))??;
            let enc_bytes = serde_json::to_vec_pretty(&envelope)?;
            payload.insert("identity.json.enc".to_owned(), enc_bytes);
            includes_identity = true;
        }
    }

    // 2. Список друзів.
    if opts.include_friends {
        let friends_path = paths.data_dir.join("friends.json");
        if let Ok(bytes) = tokio::fs::read(&friends_path).await {
            payload.insert("friends.json".to_owned(), bytes);
            includes_friends = true;
        }
    }

    // 3. Очищений `config.toml` (без API-ключів та токенів).
    if opts.include_config {
        let cfg_path = paths.config_file();
        if tokio::fs::metadata(&cfg_path).await.is_ok() {
            let mut cfg: GlobalConfig = load_global_config(&cfg_path).await?;
            cfg.curseforge_api_key = None;
            cfg.msa_client_id = None;
            let rendered = toml::to_string_pretty(&cfg)?;
            payload.insert("config.toml".to_owned(), rendered.into_bytes());
            includes_config = true;
        }
    }

    // 4. Гардероб: `skins/wardrobe.json` + усі пов'язані PNG у `skins/` і `capes/`.
    if opts.include_wardrobe {
        let wardrobe_path = paths.skins_index_file();
        if let Ok(raw) = tokio::fs::read(&wardrobe_path).await {
            let mut wardrobe: WardrobeState = serde_json::from_slice(&raw)?;
            let mut added_assets = BTreeSet::new();

            for skin in &mut wardrobe.skins {
                skin.file_path =
                    add_wardrobe_asset(&paths.data_dir, &skin.file_path, "skins", &mut added_assets, &mut payload).await?;
                skin.avatar_path =
                    add_wardrobe_asset(&paths.data_dir, &skin.avatar_path, "skins", &mut added_assets, &mut payload).await?;
                if let Some(prev) = &skin.preview_path {
                    let mapped =
                        add_wardrobe_asset(&paths.data_dir, prev, "skins", &mut added_assets, &mut payload).await?;
                    skin.preview_path = Some(mapped);
                }
            }

            for cape in &mut wardrobe.capes {
                cape.file_path =
                    add_wardrobe_asset(&paths.data_dir, &cape.file_path, "capes", &mut added_assets, &mut payload).await?;
                if let Some(prev) = &cape.preview_path {
                    let mapped =
                        add_wardrobe_asset(&paths.data_dir, prev, "capes", &mut added_assets, &mut payload).await?;
                    cape.preview_path = Some(mapped);
                }
            }

            skin_count = wardrobe.skins.len();
            cape_count = wardrobe.capes.len();
            let normalized_index = serde_json::to_vec_pretty(&wardrobe)?;
            payload.insert("skins/wardrobe.json".to_owned(), normalized_index);
        }
    }

    // 5. Легкі маніфести інстансів (без `.jar`, `saves/`, `logs/`).
    if opts.include_instance_manifests {
        let instances_root = paths.instances_dir();
        if let Ok(mut rd) = tokio::fs::read_dir(&instances_root).await {
            let mut dirs = Vec::new();
            while let Some(entry) = rd
                .next_entry()
                .await
                .map_err(|e| CoreError::io(&instances_root, e))?
            {
                let path = entry.path();
                if path.is_dir()
                    && let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && is_safe_segment(name)
                {
                    dirs.push((name.to_owned(), path));
                }
            }
            dirs.sort_by(|a, b| a.0.cmp(&b.0));

            for (name, inst_dir) in dirs {
                let mut has_any = false;
                for file_name in ["instance.toml", "components.json", "sync-manifest.json"] {
                    let src = inst_dir.join(file_name);
                    if let Ok(bytes) = tokio::fs::read(&src).await {
                        payload.insert(format!("instances/{name}/{file_name}"), bytes);
                        has_any = true;
                    }
                }
                if has_any {
                    instance_ids.push(name);
                }
            }
        }
    }

    let mut files = Vec::with_capacity(payload.len());
    for (rel, bytes) in &payload {
        files.push(ExmPassFileEntry {
            path: rel.clone(),
            sha256: store::sha256_hex_bytes(bytes),
            size: bytes.len() as u64,
        });
    }

    let manifest = ExmPassManifest {
        format_version: EXMPASS_FORMAT_VERSION,
        app_version: crate::CORE_VERSION.to_owned(),
        exported_at: Utc::now(),
        includes_identity,
        includes_friends,
        includes_config,
        skin_count,
        cape_count,
        instance_ids,
        files,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    let archive_bytes = tokio::task::spawn_blocking(move || {
        build_zip_bytes(&manifest_bytes, payload)
    })
    .await
    .map_err(|e| CoreError::Internal(format!("Помилка потоку архівації .exmpass: {e}")))??;

    atomic::write_bytes(dest_path, &archive_bytes).await?;
    Ok(manifest)
}

/// Читає лише маніфест `.exmpass` без розпакування файлів (для прев'ю в UI перед імпортом).
pub async fn inspect_passport(archive_path: &Path) -> CoreResult<ExmPassManifest> {
    let raw = tokio::fs::read(archive_path)
        .await
        .map_err(|e| CoreError::io(archive_path, e))?;
    tokio::task::spawn_blocking(move || {
        let mut archive = ZipArchive::new(Cursor::new(raw))
            .map_err(|e| CoreError::InvalidManifest(format!("Некоректний ZIP .exmpass: {e}")))?;
        read_and_validate_manifest(&mut archive)
    })
    .await
    .map_err(|e| CoreError::Internal(format!("Помилка читання .exmpass: {e}")))?
}

/// Перевіряє цілісність, розшифровує `identity.json.enc` (за потреби) і атомарно імпортує
/// вибрані частини архіву `.exmpass` у `paths`.
///
/// Усі перевірки (версія формату, allowlist шляхів, SHA-256, пароль) виконуються **до** запису
/// першого файлу на диск.
pub async fn import_passport(
    paths: &AppPaths,
    archive_path: &Path,
    opts: &PassportImportOptions,
) -> CoreResult<PassportImportReport> {
    let raw = tokio::fs::read(archive_path)
        .await
        .map_err(|e| CoreError::io(archive_path, e))?;

    let (manifest, entries) = tokio::task::spawn_blocking(move || read_and_verify_archive(raw))
        .await
        .map_err(|e| CoreError::Internal(format!("Помилка розпакування .exmpass: {e}")))??;

    // 1. Завчасно розшифровуємо `identity.json.enc` у пам'яті, щоб невірний пароль не лишив сміття.
    let identity_path = paths.data_dir.join("identity.json");
    let identity_exists = tokio::fs::metadata(&identity_path).await.is_ok();
    let mut decrypted_identity: Option<Vec<u8>> = None;
    let mut skipped_existing_identity = false;

    if let Some(enc_bytes) = entries.get("identity.json.enc") {
        if identity_exists && !opts.overwrite_identity {
            skipped_existing_identity = true;
        } else {
            let password = opts
                .password
                .as_deref()
                .filter(|p| !p.is_empty())
                .ok_or_else(|| {
                    CoreError::AuthFailed(
                        "Архів .exmpass містить зашифрований identity.json — введіть пароль".into(),
                    )
                })?;
            let envelope: EncryptedEnvelope = serde_json::from_slice(enc_bytes)?;
            let pwd = password.to_owned();
            let plain = tokio::task::spawn_blocking(move || {
                decrypt_identity_bytes(&envelope, &pwd)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("Помилка потоку розшифрування: {e}")))??;
            decrypted_identity = Some(plain);
        }
    }

    // 2. Атомарно застосовуємо перевірені файли.
    let mut imported_files = 0usize;
    let mut identity_restored = false;
    let mut skipped_existing_config = false;

    if let Some(plain_identity) = decrypted_identity {
        atomic::write_bytes(&identity_path, &plain_identity).await?;
        set_owner_only_permissions(&identity_path).await;
        imported_files += 1;
        identity_restored = true;
    }

    if opts.import_friends
        && let Some(friends_bytes) = entries.get("friends.json")
    {
        let dest = paths.data_dir.join("friends.json");
        atomic::write_bytes(&dest, friends_bytes).await?;
        imported_files += 1;
    }

    if let Some(cfg_bytes) = entries.get("config.toml") {
        let dest = paths.config_file();
        if tokio::fs::metadata(&dest).await.is_ok() && !opts.overwrite_config {
            skipped_existing_config = true;
        } else {
            // Додаткова перевірка: секрети ніколи не імпортуються з .exmpass.
            let cfg_text = std::str::from_utf8(cfg_bytes)
                .map_err(|_| CoreError::InvalidConfig("config.toml у .exmpass не є UTF-8".into()))?;
            let mut cfg: GlobalConfig = toml::from_str(cfg_text)?;
            cfg.curseforge_api_key = None;
            cfg.msa_client_id = None;
            atomic::write_toml(&dest, &cfg).await?;
            imported_files += 1;
        }
    }

    for (rel, bytes) in &entries {
        if rel == "identity.json.enc" || rel == "friends.json" || rel == "config.toml" {
            continue;
        }
        if (rel.starts_with("skins/") || rel.starts_with("capes/")) && opts.import_wardrobe {
            let dest = safe_join(&paths.data_dir, Path::new(rel))?;
            if rel == "skins/wardrobe.json" {
                let mut wardrobe: WardrobeState = serde_json::from_slice(bytes)?;
                resolve_wardrobe_paths(&paths.data_dir, &mut wardrobe)?;
                atomic::write_json(&dest, &wardrobe).await?;
            } else {
                atomic::write_bytes(&dest, bytes).await?;
            }
            imported_files += 1;
        } else if rel.starts_with("instances/") && opts.import_instance_manifests {
            let dest = safe_join(&paths.data_dir, Path::new(rel))?;
            atomic::write_bytes(&dest, bytes).await?;
            imported_files += 1;
        }
    }

    let instance_ids = manifest.instance_ids.clone();
    Ok(PassportImportReport {
        manifest,
        imported_files,
        identity_restored,
        skipped_existing_identity,
        skipped_existing_config,
        instance_ids,
    })
}

/// Шифрує байти `identity.json` через `PBKDF2-HMAC-SHA256` (600 000) + `AES-256-GCM`.
pub fn encrypt_identity_bytes(plaintext: &[u8], password: &str) -> CoreResult<EncryptedEnvelope> {
    if password.is_empty() {
        return Err(CoreError::InvalidConfig(
            "Пароль шифрування не може бути порожнім".into(),
        ));
    }

    let rng = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut salt)
        .map_err(|_| CoreError::Internal("Помилка CSPRNG під час генерації солі".into()))?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| CoreError::Internal("Помилка CSPRNG під час генерації nonce".into()))?;

    let mut key_bytes = [0u8; KEY_LEN];
    let iters = NonZeroU32::new(DEFAULT_PBKDF2_ITERATIONS).expect("non-zero");
    pbkdf2::derive(
        PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        password.as_bytes(),
        &mut key_bytes,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| CoreError::Internal("Помилка ініціалізації AES-256-GCM".into()))?;
    wipe_bytes(&mut key_bytes);
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);

    let mut in_out = plaintext.to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(IDENTITY_AAD), &mut in_out)
        .map_err(|_| CoreError::Internal("Помилка шифрування identity.json".into()))?;

    Ok(EncryptedEnvelope {
        version: ENVELOPE_VERSION,
        kdf: "pbkdf2-hmac-sha256".to_owned(),
        iterations: DEFAULT_PBKDF2_ITERATIONS,
        cipher: "aes-256-gcm".to_owned(),
        salt_hex: hex::encode(salt),
        nonce_hex: hex::encode(nonce_bytes),
        ciphertext_hex: hex::encode(in_out),
    })
}

/// Розшифровує `EncryptedEnvelope` із перевіркою параметрів KDF та тегу AES-256-GCM.
pub fn decrypt_identity_bytes(
    envelope: &EncryptedEnvelope,
    password: &str,
) -> CoreResult<Vec<u8>> {
    if envelope.version != ENVELOPE_VERSION {
        return Err(CoreError::InvalidManifest(format!(
            "Непідтримувана версія конверта: {}",
            envelope.version
        )));
    }
    if envelope.kdf != "pbkdf2-hmac-sha256" || envelope.cipher != "aes-256-gcm" {
        return Err(CoreError::InvalidManifest(format!(
            "Непідтримувані параметри шифрування: {} / {}",
            envelope.kdf, envelope.cipher
        )));
    }
    if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&envelope.iterations) {
        return Err(CoreError::InvalidManifest(format!(
            "Некоректна кількість ітерацій KDF: {}",
            envelope.iterations
        )));
    }

    let salt = hex::decode(&envelope.salt_hex)
        .map_err(|_| CoreError::InvalidManifest("Некоректний salt_hex".into()))?;
    let nonce_raw = hex::decode(&envelope.nonce_hex)
        .map_err(|_| CoreError::InvalidManifest("Некоректний nonce_hex".into()))?;
    let nonce_arr: [u8; NONCE_LEN] = nonce_raw
        .try_into()
        .map_err(|_| CoreError::InvalidManifest("Некоректна довжина nonce".into()))?;
    let mut ciphertext = hex::decode(&envelope.ciphertext_hex)
        .map_err(|_| CoreError::InvalidManifest("Некоректний ciphertext_hex".into()))?;

    let mut key_bytes = [0u8; KEY_LEN];
    let iters = NonZeroU32::new(envelope.iterations).expect("validated > 0");
    pbkdf2::derive(
        PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        password.as_bytes(),
        &mut key_bytes,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| CoreError::Internal("Помилка ініціалізації AES-256-GCM".into()))?;
    wipe_bytes(&mut key_bytes);
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_arr);

    let plain = key
        .open_in_place(nonce, Aad::from(IDENTITY_AAD), &mut ciphertext)
        .map_err(|_| CoreError::AuthFailed("Невірний пароль або пошкоджений identity.json.enc".into()))?;

    Ok(plain.to_vec())
}

fn build_zip_bytes(manifest_bytes: &[u8], payload: BTreeMap<String, Vec<u8>>) -> CoreResult<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buf);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        writer
            .start_file("manifest.json", options)
            .map_err(|e| CoreError::Internal(format!("ZIP start_file manifest.json: {e}")))?;
        writer
            .write_all(manifest_bytes)
            .map_err(|e| CoreError::Internal(format!("ZIP write manifest.json: {e}")))?;

        for (rel, bytes) in payload {
            writer
                .start_file(&rel, options)
                .map_err(|e| CoreError::Internal(format!("ZIP start_file {rel}: {e}")))?;
            writer
                .write_all(&bytes)
                .map_err(|e| CoreError::Internal(format!("ZIP write {rel}: {e}")))?;
        }

        writer
            .finish()
            .map_err(|e| CoreError::Internal(format!("ZIP finish: {e}")))?;
    }
    Ok(buf.into_inner())
}

fn read_and_validate_manifest(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
) -> CoreResult<ExmPassManifest> {
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(CoreError::InvalidManifest(
            "Архів .exmpass містить забагато файлів".into(),
        ));
    }
    let mut file = archive
        .by_name("manifest.json")
        .map_err(|_| CoreError::InvalidManifest("У .exmpass відсутній manifest.json".into()))?;
    let bytes = read_limited(&mut file, MAX_SINGLE_FILE_BYTES, "manifest.json")?;
    let manifest: ExmPassManifest = serde_json::from_slice(&bytes)?;
    if manifest.format_version != EXMPASS_FORMAT_VERSION {
        return Err(CoreError::InvalidManifest(format!(
            "Непідтримувана версія .exmpass: {}",
            manifest.format_version
        )));
    }
    Ok(manifest)
}

fn read_and_verify_archive(
    raw: Vec<u8>,
) -> CoreResult<(ExmPassManifest, BTreeMap<String, Vec<u8>>)> {
    let mut archive = ZipArchive::new(Cursor::new(raw))
        .map_err(|e| CoreError::InvalidManifest(format!("Некоректний ZIP .exmpass: {e}")))?;
    let manifest = read_and_validate_manifest(&mut archive)?;

    let expected_map: BTreeMap<&str, &ExmPassFileEntry> = manifest
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();

    let mut total_bytes = 0u64;
    let mut extracted: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CoreError::InvalidManifest(format!("Пошкоджений запис ZIP: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        if name == "manifest.json" {
            continue;
        }
        if !is_allowed_archive_path(&name) {
            return Err(CoreError::PathTraversal(PathBuf::from(name)));
        }
        if extracted.contains_key(&name) {
            return Err(CoreError::InvalidManifest(format!(
                "Дублікат запису в .exmpass: {name}"
            )));
        }
        let Some(expected) = expected_map.get(name.as_str()) else {
            return Err(CoreError::InvalidManifest(format!(
                "Неочікуваний файл у .exmpass (відсутній у manifest.json): {name}"
            )));
        };

        let bytes = read_limited(&mut entry, MAX_SINGLE_FILE_BYTES, &name)?;
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if total_bytes > MAX_TOTAL_EXTRACTED_BYTES {
            return Err(CoreError::InvalidManifest(
                "Перевищено допустимий розмір розпакованого .exmpass".into(),
            ));
        }

        if bytes.len() as u64 != expected.size {
            return Err(CoreError::InvalidManifest(format!(
                "Розмір файлу {name} не збігається з маніфестом"
            )));
        }
        let actual_sha = store::sha256_hex_bytes(&bytes);
        if !actual_sha.eq_ignore_ascii_case(&expected.sha256) {
            return Err(CoreError::HashMismatch {
                path: PathBuf::from(&name),
                expected: expected.sha256.clone(),
                actual: actual_sha,
            });
        }
        extracted.insert(name, bytes);
    }

    for entry in &manifest.files {
        if !extracted.contains_key(&entry.path) {
            return Err(CoreError::InvalidManifest(format!(
                "У .exmpass відсутній заявлений файл: {}",
                entry.path
            )));
        }
    }

    Ok((manifest, extracted))
}

fn read_limited<R: Read>(reader: &mut R, max_bytes: u64, label: &str) -> CoreResult<Vec<u8>> {
    let mut limited = reader.take(max_bytes + 1);
    let mut out = Vec::new();
    limited
        .read_to_end(&mut out)
        .map_err(|e| CoreError::InvalidManifest(format!("Помилка читання {label}: {e}")))?;
    if out.len() as u64 > max_bytes {
        return Err(CoreError::InvalidManifest(format!(
            "Файл {label} перевищує безпечний ліміт розміру"
        )));
    }
    Ok(out)
}

/// Суворий allowlist шляхів усередині архіву `.exmpass`.
fn is_allowed_archive_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.ends_with('/') {
        return false;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.iter().any(|p| !is_safe_segment(p)) {
        return false;
    }

    match parts.as_slice() {
        ["identity.json.enc"] | ["friends.json"] | ["config.toml"] => true,
        ["skins", "wardrobe.json"] => true,
        ["skins", file] | ["capes", file] => {
            file.to_ascii_lowercase().ends_with(".png")
        }
        ["instances", _id, file] => matches!(
            *file,
            "instance.toml" | "components.json" | "sync-manifest.json"
        ),
        _ => false,
    }
}

fn is_safe_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.contains('\\')
        && !seg.contains('/')
        && !seg.contains('\0')
}

async fn add_wardrobe_asset(
    data_dir: &Path,
    original_path: &Path,
    subdir: &str,
    added: &mut BTreeSet<String>,
    payload: &mut BTreeMap<String, Vec<u8>>,
) -> CoreResult<PathBuf> {
    let Some(file_name) = original_path.file_name().and_then(|n| n.to_str()) else {
        return Ok(original_path.to_path_buf());
    };
    if !is_safe_segment(file_name) || !file_name.to_ascii_lowercase().ends_with(".png") {
        return Ok(original_path.to_path_buf());
    }

    let archive_rel = format!("{subdir}/{file_name}");
    if !added.contains(&archive_rel) {
        let candidate = if original_path.is_file() {
            original_path.to_path_buf()
        } else {
            data_dir.join(subdir).join(file_name)
        };
        if let Ok(bytes) = tokio::fs::read(&candidate).await {
            payload.insert(archive_rel.clone(), bytes);
            added.insert(archive_rel.clone());
        }
    }

    Ok(PathBuf::from(archive_rel))
}

fn resolve_wardrobe_paths(data_dir: &Path, wardrobe: &mut WardrobeState) -> CoreResult<()> {
    for skin in &mut wardrobe.skins {
        skin.file_path = rebase_if_relative(data_dir, &skin.file_path)?;
        skin.avatar_path = rebase_if_relative(data_dir, &skin.avatar_path)?;
        if let Some(prev) = &skin.preview_path {
            skin.preview_path = Some(rebase_if_relative(data_dir, prev)?);
        }
    }
    for cape in &mut wardrobe.capes {
        cape.file_path = rebase_if_relative(data_dir, &cape.file_path)?;
        if let Some(prev) = &cape.preview_path {
            cape.preview_path = Some(rebase_if_relative(data_dir, prev)?);
        }
    }
    Ok(())
}

fn rebase_if_relative(data_dir: &Path, path: &Path) -> CoreResult<PathBuf> {
    if path.is_relative() {
        safe_join(data_dir, path)
    } else {
        Ok(path.to_path_buf())
    }
}

fn wipe_bytes(buf: &mut [u8]) {
    for byte in buf.iter_mut() {
        *byte = 0;
    }
    std::hint::black_box(buf);
}

#[cfg(unix)]
async fn set_owner_only_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = tokio::fs::metadata(path).await {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = tokio::fs::set_permissions(path, perms).await;
    }
}

#[cfg(not(unix))]
async fn set_owner_only_permissions(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{SkinItem, SkinModel};
    use uuid::Uuid;

    async fn make_sample_app(base: &Path) -> AppPaths {
        let paths = AppPaths::from_root(base.to_path_buf());
        paths.ensure_layout().await.unwrap();

        atomic::write_bytes(
            &paths.data_dir.join("identity.json"),
            br#"{"node_id":"abc","secret_seed_b64":"super_secret_seed"}"#,
        )
        .await
        .unwrap();
        atomic::write_bytes(
            &paths.data_dir.join("friends.json"),
            br#"[{"display_name":"Alex"}]"#,
        )
        .await
        .unwrap();

        let cfg = GlobalConfig {
            theme: "nordic_frost".to_owned(),
            curseforge_api_key: Some("MUST_NOT_LEAK".to_owned()),
            msa_client_id: Some("MUST_NOT_LEAK_MSA".to_owned()),
            ..GlobalConfig::default()
        };
        atomic::write_toml(&paths.config_file(), &cfg).await.unwrap();

        let skin_png = paths.skins_dir().join("hero.png");
        let avatar_png = paths.skins_dir().join("hero_avatar.png");
        atomic::write_bytes(&skin_png, b"fake-png-skin").await.unwrap();
        atomic::write_bytes(&avatar_png, b"fake-png-avatar").await.unwrap();
        let wardrobe = WardrobeState {
            skins: vec![SkinItem {
                id: "hero".to_owned(),
                name: "Hero".to_owned(),
                model: SkinModel::Classic,
                file_path: skin_png,
                avatar_path: avatar_png,
                preview_path: None,
                width: 64,
                height: 64,
                is_hd: false,
                source_label: "local".to_owned(),
                created_at: Utc::now(),
            }],
            capes: Vec::new(),
            signature_seeded: false,
            signature_version: 0,
        };
        atomic::write_json(&paths.skins_index_file(), &wardrobe)
            .await
            .unwrap();

        let inst_dir = paths.instances_dir().join("inst-1");
        tokio::fs::create_dir_all(inst_dir.join("mods"))
            .await
            .unwrap();
        atomic::write_bytes(&inst_dir.join("instance.toml"), b"name = 'RPG'")
            .await
            .unwrap();
        atomic::write_bytes(&inst_dir.join("sync-manifest.json"), b"{}")
            .await
            .unwrap();
        // Важкий .jar не повинен потрапляти в .exmpass.
        atomic::write_bytes(&inst_dir.join("mods/heavy.jar"), b"huge-jar")
            .await
            .unwrap();

        paths
    }

    #[tokio::test]
    async fn round_trip_encrypts_identity_strips_secrets_and_skips_jars() {
        let base = std::env::temp_dir().join(format!("exm_pass_test_{}", Uuid::new_v4()));
        let src = make_sample_app(&base.join("src")).await;
        let archive = base.join("profile.exmpass");
        let dst = AppPaths::from_root(base.join("dst"));
        dst.ensure_layout().await.unwrap();

        let manifest = export_passport(
            &src,
            &archive,
            &PassportExportOptions {
                password: Some("strong-pass-123".to_owned()),
                ..PassportExportOptions::default()
            },
        )
        .await
        .unwrap();

        assert!(manifest.includes_identity);
        assert!(manifest.includes_friends);
        assert!(manifest.includes_config);
        assert_eq!(manifest.skin_count, 1);
        assert_eq!(manifest.instance_ids, vec!["inst-1"]);
        assert!(
            manifest.files.iter().all(|f| !f.path.contains(".jar")),
            "у .exmpass не мають потрапляти .jar"
        );

        let inspected = inspect_passport(&archive).await.unwrap();
        assert_eq!(inspected.files.len(), manifest.files.len());

        // Невірний пароль має відхилятися і не писати identity.json.
        let wrong = import_passport(
            &dst,
            &archive,
            &PassportImportOptions::full(Some("wrong-pass".to_owned())),
        )
        .await;
        assert!(matches!(wrong, Err(CoreError::AuthFailed(_))));
        assert!(tokio::fs::metadata(dst.data_dir.join("identity.json")).await.is_err());

        // Правильний пароль успішно відновлює все, але без секретів у config.toml.
        let report = import_passport(
            &dst,
            &archive,
            &PassportImportOptions::full(Some("strong-pass-123".to_owned())),
        )
        .await
        .unwrap();
        assert!(report.identity_restored);
        assert_eq!(
            tokio::fs::read(dst.data_dir.join("identity.json"))
                .await
                .unwrap(),
            br#"{"node_id":"abc","secret_seed_b64":"super_secret_seed"}"#
        );
        let imported_cfg = load_global_config(&dst.config_file()).await.unwrap();
        assert_eq!(imported_cfg.theme, "nordic_frost");
        assert!(imported_cfg.curseforge_api_key.is_none());
        assert!(imported_cfg.msa_client_id.is_none());
        assert!(dst.instances_dir().join("inst-1/sync-manifest.json").exists());
        assert!(!dst.instances_dir().join("inst-1/mods/heavy.jar").exists());

        let _ = tokio::fs::remove_dir_all(&base).await;
    }

    #[tokio::test]
    async fn requires_password_when_exporting_identity() {
        let base = std::env::temp_dir().join(format!("exm_pass_nopwd_{}", Uuid::new_v4()));
        let src = make_sample_app(&base.join("src")).await;
        let archive = base.join("profile.exmpass");

        let err = export_passport(&src, &archive, &PassportExportOptions::default()).await;
        assert!(matches!(err, Err(CoreError::InvalidConfig(_))));

        // Без identity.json експорт дозволений без пароля.
        let ok = export_passport(
            &src,
            &archive,
            &PassportExportOptions {
                include_identity: false,
                ..PassportExportOptions::default()
            },
        )
        .await
        .unwrap();
        assert!(!ok.includes_identity);

        let _ = tokio::fs::remove_dir_all(&base).await;
    }

    #[test]
    fn allowlist_blocks_traversal_and_disallowed_files() {
        assert!(is_allowed_archive_path("identity.json.enc"));
        assert!(is_allowed_archive_path("skins/hero.png"));
        assert!(is_allowed_archive_path("instances/abc-1/sync-manifest.json"));

        assert!(!is_allowed_archive_path("../evil.txt"));
        assert!(!is_allowed_archive_path("/etc/passwd"));
        assert!(!is_allowed_archive_path("identity.json")); // unencrypted private key forbidden
        assert!(!is_allowed_archive_path("instances/abc-1/mods/hack.jar"));
        assert!(!is_allowed_archive_path("skins/script.sh"));
    }
}
