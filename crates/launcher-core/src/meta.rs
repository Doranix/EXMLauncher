//! Метадані версій Minecraft (Mojang Piston Meta v2) із локальним кешем
//! та парсингом `<version>.json` (`assetIndex`, `downloads`, `libraries`, `rules`, `natives`, `arguments`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::fs::atomic;
use crate::model::ComponentList;
use crate::store;

/// Офіційний URL маніфесту версій Mojang (Piston Meta v2).
pub const VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

/// Базовий URL CDN асетів Mojang.
pub const ASSETS_BASE_URL: &str = "https://resources.download.minecraft.net";

/// Базовий Maven-репозиторій бібліотек Minecraft.
pub const MOJANG_LIBRARIES_URL: &str = "https://libraries.minecraft.net/";

/// TTL локального кешу `version_manifest_v2.json`.
const MANIFEST_CACHE_TTL: Duration = Duration::from_secs(60 * 60);

/// Тип версії Minecraft у маніфесті Mojang.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    Release,
    Snapshot,
    OldBeta,
    OldAlpha,
    #[serde(other)]
    Other,
}

impl VersionKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Snapshot => "Snapshot",
            Self::OldBeta => "Old Beta",
            Self::OldAlpha => "Old Alpha",
            Self::Other => "Other",
        }
    }
}

/// Запис про одну версію у `version_manifest_v2.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: VersionKind,
    pub url: String,
    #[serde(default)]
    pub time: String,
    #[serde(rename = "releaseTime", default)]
    pub release_time: String,
    #[serde(default)]
    pub sha1: String,
}

/// Останні стабільна та snapshot версії.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatestVersions {
    #[serde(default)]
    pub release: String,
    #[serde(default)]
    pub snapshot: String,
}

/// Вміст `version_manifest_v2.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionManifest {
    #[serde(default)]
    pub latest: LatestVersions,
    #[serde(default)]
    pub versions: Vec<VersionEntry>,
}

impl VersionManifest {
    /// Фільтрує версії: `Release` (або `Release` + `Snapshot`, якщо `include_snapshots = true`).
    pub fn filter(&self, include_snapshots: bool) -> Vec<&VersionEntry> {
        self.versions
            .iter()
            .filter(|v| match v.kind {
                VersionKind::Release => true,
                VersionKind::Snapshot => include_snapshots,
                _ => false,
            })
            .collect()
    }

    /// Пошук запису версії за ідентифікатором (наприклад, `"1.21.4"`).
    pub fn find(&self, id: &str) -> Option<&VersionEntry> {
        self.versions.iter().find(|v| v.id == id)
    }
}

/// Посилання на індекс асетів у `<version>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    #[serde(default)]
    pub total_size: u64,
    pub url: String,
}

/// Один артефакт завантаження (`client`, `server`, тощо).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadArtifact {
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

/// Секція `downloads` у `<version>.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionDownloads {
    #[serde(default)]
    pub client: Option<DownloadArtifact>,
    #[serde(default)]
    pub server: Option<DownloadArtifact>,
}

/// Інформація про рекомендовану версію Java.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersionInfo {
    pub component: String,
    pub major_version: u32,
}

/// Дія правила Mojang (`allow` / `disallow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    Allow,
    Disallow,
}

/// Фільтр ОС у правилі Mojang.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OsRule {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

/// Правило застосування бібліотеки або аргументу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub action: RuleAction,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: BTreeMap<String, bool>,
}

/// Контекст платформи для обчислення [`Rule`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleContext {
    /// Назва ОС у термінах Mojang: `"linux"`, `"windows"`, `"osx"`.
    pub os_name: String,
    /// Архітектура: `"x86_64"`, `"x86"`, `"arm64"`.
    pub arch: String,
    /// Увімкнені прапорці фіч (`is_demo_user`, `has_custom_resolution`, `has_quick_plays_support`…).
    pub features: BTreeMap<String, bool>,
}

impl RuleContext {
    /// Поточна платформа компіляції.
    pub fn current() -> Self {
        let os_name = if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "macos") {
            "osx"
        } else {
            "linux"
        };

        let arch = if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else if cfg!(target_arch = "x86") {
            "x86"
        } else if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            std::env::consts::ARCH
        };

        Self {
            os_name: os_name.to_owned(),
            arch: arch.to_owned(),
            features: BTreeMap::new(),
        }
    }

    /// Явний контекст Linux x86_64 (для тестування й детермінованого резолву).
    pub fn linux_x86_64() -> Self {
        Self {
            os_name: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            features: BTreeMap::new(),
        }
    }

    /// Значення плейсхолдера `${arch}` у `natives` (`"64"` або `"32"`).
    pub fn arch_bits(&self) -> &'static str {
        if self.arch == "x86" { "32" } else { "64" }
    }
}

/// Перевіряє список правил Mojang у заданому контексті платформи.
///
/// За специфікацією Mojang:
/// - порожній список правил означає `true` (дозволено);
/// - інакше стартовий стан `false`, правила застосовуються послідовно,
///   і останнє правило, умови якого збіглися, визначає результат.
pub fn evaluate_rules(rules: &[Rule], ctx: &RuleContext) -> bool {
    if rules.is_empty() {
        return true;
    }

    let mut allowed = false;
    for rule in rules {
        if rule_matches(rule, ctx) {
            allowed = matches!(rule.action, RuleAction::Allow);
        }
    }
    allowed
}

fn rule_matches(rule: &Rule, ctx: &RuleContext) -> bool {
    if let Some(os) = &rule.os {
        if let Some(name) = &os.name
            && !name.eq_ignore_ascii_case(&ctx.os_name)
        {
            return false;
        }
        if let Some(arch) = &os.arch
            && !arch_matches(arch, &ctx.arch)
        {
            return false;
        }
    }

    for (feat, expected) in &rule.features {
        let actual = ctx.features.get(feat).copied().unwrap_or(false);
        if actual != *expected {
            return false;
        }
    }

    true
}

fn arch_matches(rule_arch: &str, ctx_arch: &str) -> bool {
    let r = rule_arch.to_ascii_lowercase();
    let c = ctx_arch.to_ascii_lowercase();
    match r.as_str() {
        "x86" => c == "x86" || c == "i686",
        "x86_64" | "amd64" => c == "x86_64" || c == "amd64",
        "arm64" | "aarch64" => c == "arm64" || c == "aarch64",
        _ => r == c,
    }
}

/// Файл бібліотеки з `downloads.artifact` або `downloads.classifiers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryArtifact {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub url: String,
}

/// Правила виключення файлів при розпакуванні native-бібліотек.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryExtract {
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// Завантаження бібліотеки (основний JAR + платформозалежні classifiers).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryDownloads {
    #[serde(default)]
    pub artifact: Option<LibraryArtifact>,
    #[serde(default)]
    pub classifiers: BTreeMap<String, LibraryArtifact>,
}

/// Опис бібліотеки в `<version>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    pub name: String,
    #[serde(default)]
    pub downloads: Option<LibraryDownloads>,
    #[serde(default)]
    pub natives: BTreeMap<String, String>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub extract: Option<LibraryExtract>,
}

impl Library {
    /// Чи потрібна ця бібліотека на платформі `ctx`.
    pub fn is_allowed(&self, ctx: &RuleContext) -> bool {
        evaluate_rules(&self.rules, ctx)
    }

    /// Повертає головний артефакт (релативний Maven-шлях + опис завантаження), якщо він присутній.
    pub fn primary_artifact(&self) -> CoreResult<Option<(String, LibraryArtifact)>> {
        if let Some(dl) = &self.downloads {
            if let Some(art) = &dl.artifact {
                let rel_path = match &art.path {
                    Some(p) if !p.is_empty() => p.clone(),
                    _ => maven_coordinate_to_path(&self.name)?,
                };
                return Ok(Some((rel_path, art.clone())));
            }
            // Бібліотека може мати лише natives-classifiers без головного artifact.
            return Ok(None);
        }

        // Фолбек для бібліотек без секції `downloads` (Maven URL + координата).
        let rel_path = maven_coordinate_to_path(&self.name)?;
        let base = self.url.as_deref().unwrap_or(MOJANG_LIBRARIES_URL);
        let url = format!("{}/{}", base.trim_end_matches('/'), rel_path);
        Ok(Some((
            rel_path.clone(),
            LibraryArtifact {
                path: Some(rel_path),
                sha1: None,
                size: None,
                url,
            },
        )))
    }

    /// Повертає native-артефакт для платформи `ctx` (якщо визначено `natives[os]`).
    pub fn native_artifact(&self, ctx: &RuleContext) -> CoreResult<Option<(String, LibraryArtifact)>> {
        let Some(template) = self.natives.get(&ctx.os_name) else {
            return Ok(None);
        };
        let classifier = template.replace("${arch}", ctx.arch_bits());

        let Some(dl) = &self.downloads else {
            return Ok(None);
        };
        let Some(art) = dl.classifiers.get(&classifier) else {
            return Ok(None);
        };

        let rel_path = match &art.path {
            Some(p) if !p.is_empty() => p.clone(),
            _ => maven_coordinate_to_path(&format!("{}:{classifier}", self.name))?,
        };
        Ok(Some((rel_path, art.clone())))
    }
}

/// Один або кілька рядків у значенні аргументу Mojang (`"value": "..."` або `"value": [...]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

impl StringOrVec {
    pub fn as_vec(&self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

/// Елемент списку `arguments.game` / `arguments.jvm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgumentValue {
    Simple(String),
    Conditional {
        #[serde(default)]
        rules: Vec<Rule>,
        value: StringOrVec,
    },
}

impl ArgumentValue {
    /// Розгортає аргумент у вектор рядків, якщо його правила дозволяють `ctx`.
    pub fn resolve(&self, ctx: &RuleContext) -> Vec<String> {
        match self {
            Self::Simple(s) => vec![s.clone()],
            Self::Conditional { rules, value } => {
                if evaluate_rules(rules, ctx) {
                    value.as_vec()
                } else {
                    Vec::new()
                }
            }
        }
    }
}

/// Сучасна секція `arguments` у `<version>.json` (Minecraft 1.13+).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<ArgumentValue>,
    #[serde(default)]
    pub jvm: Vec<ArgumentValue>,
}

/// Розпарсений `<version>.json` конкретної версії Minecraft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDetails {
    pub id: String,
    pub main_class: String,
    pub asset_index: AssetIndexRef,
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub downloads: VersionDownloads,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub arguments: Option<Arguments>,
    /// Формат аргументів для версій до 1.13.
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub java_version: Option<JavaVersionInfo>,
}

impl VersionDetails {
    /// Повертає бібліотеки, дозволені правилами для контексту `ctx`.
    pub fn active_libraries<'a>(&'a self, ctx: &'a RuleContext) -> impl Iterator<Item = &'a Library> {
        self.libraries.iter().filter(|lib| lib.is_allowed(ctx))
    }

    /// Розгортає JVM-аргументи під контекст `ctx`.
    pub fn resolved_jvm_args(&self, ctx: &RuleContext) -> Vec<String> {
        self.arguments
            .as_ref()
            .map(|a| a.jvm.iter().flat_map(|v| v.resolve(ctx)).collect())
            .unwrap_or_default()
    }

    /// Розгортає ігрові аргументи під контекст `ctx` (підтримує і новий `arguments.game`, і legacy `minecraftArguments`).
    pub fn resolved_game_args(&self, ctx: &RuleContext) -> Vec<String> {
        if let Some(args) = &self.arguments {
            args.game.iter().flat_map(|v| v.resolve(ctx)).collect()
        } else if let Some(legacy) = &self.minecraft_arguments {
            legacy.split_whitespace().map(str::to_owned).collect()
        } else {
            Vec::new()
        }
    }
}

/// Перетворює Maven-координату `group:artifact:version[:classifier][@ext]`
/// на відносний шлях `group/path/artifact/version/artifact-version[-classifier].ext`.
pub fn maven_coordinate_to_path(coord: &str) -> CoreResult<String> {
    let (main_part, ext) = match coord.split_once('@') {
        Some((left, right)) if !right.is_empty() => (left, right),
        _ => (coord, "jar"),
    };

    let parts: Vec<&str> = main_part.split(':').collect();
    if parts.len() < 3 || parts.len() > 4 || parts.iter().any(|p| p.is_empty()) {
        return Err(CoreError::InvalidManifest(format!(
            "некоректна Maven-координата: `{coord}`"
        )));
    }

    let group_path = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let file_name = if let Some(classifier) = parts.get(3) {
        format!("{artifact}-{version}-{classifier}.{ext}")
    } else {
        format!("{artifact}-{version}.{ext}")
    };

    Ok(format!("{group_path}/{artifact}/{version}/{file_name}"))
}

/// Клієнт метаданих Mojang із локальним дисковим кешем у `meta/`.
#[derive(Debug, Clone)]
pub struct MetaClient {
    client: reqwest::Client,
    meta_dir: PathBuf,
}

impl MetaClient {
    pub fn new(client: reqwest::Client, meta_dir: PathBuf) -> Self {
        Self { client, meta_dir }
    }

    pub fn manifest_cache_path(&self) -> PathBuf {
        self.meta_dir.join("version_manifest_v2.json")
    }

    pub fn version_cache_path(&self, version_id: &str) -> PathBuf {
        self.meta_dir
            .join("versions")
            .join(format!("{version_id}.json"))
    }

    /// Завантажує `version_manifest_v2.json` із використанням локального кешу.
    ///
    /// Якщо кеш свіжий (до 1 години) і `force_refresh == false`, повертає кешовану копію.
    /// Якщо мережевий запит не вдався, але є кеш — повертає кеш як фолбек.
    pub async fn fetch_manifest(&self, force_refresh: bool) -> CoreResult<VersionManifest> {
        let cache_path = self.manifest_cache_path();

        if !force_refresh && is_cache_fresh(&cache_path, MANIFEST_CACHE_TTL).await {
            if let Ok(raw) = tokio::fs::read_to_string(&cache_path).await
                && let Ok(manifest) = serde_json::from_str::<VersionManifest>(&raw)
            {
                return Ok(manifest);
            }
        }

        match self.download_bytes(VERSION_MANIFEST_URL).await {
            Ok(bytes) => {
                let manifest: VersionManifest = serde_json::from_slice(&bytes)?;
                atomic::write_bytes(&cache_path, &bytes).await?;
                Ok(manifest)
            }
            Err(net_err) => {
                if let Ok(raw) = tokio::fs::read_to_string(&cache_path).await
                    && let Ok(manifest) = serde_json::from_str::<VersionManifest>(&raw)
                {
                    tracing::warn!(%net_err, "не вдалося оновити маніфест Mojang, використано локальний кеш");
                    return Ok(manifest);
                }
                Err(net_err)
            }
        }
    }

    /// Завантажує та парсить `<version>.json` із кешуванням і перевіркою SHA-1.
    pub async fn fetch_version_details(&self, entry: &VersionEntry) -> CoreResult<VersionDetails> {
        let cache_path = self.version_cache_path(&entry.id);

        if !entry.sha1.is_empty()
            && store::verify_sha1_file(&cache_path, &entry.sha1).await.unwrap_or(false)
            && let Ok(raw) = tokio::fs::read_to_string(&cache_path).await
            && let Ok(details) = serde_json::from_str::<VersionDetails>(&raw)
        {
            return Ok(details);
        }

        let bytes = self.download_bytes(&entry.url).await?;
        if !entry.sha1.is_empty() {
            let actual = store::sha1_hex_bytes(&bytes);
            if !actual.eq_ignore_ascii_case(&entry.sha1) {
                return Err(CoreError::HashMismatch {
                    path: cache_path,
                    expected: entry.sha1.clone(),
                    actual,
                });
            }
        }

        let details: VersionDetails = serde_json::from_slice(&bytes)?;
        atomic::write_bytes(&cache_path, &bytes).await?;
        Ok(details)
    }

    /// Знаходить версію за `version_id` у маніфесті та повертає її повний `<version>.json`.
    pub async fn fetch_version_by_id(&self, version_id: &str) -> CoreResult<VersionDetails> {
        let manifest = self.fetch_manifest(false).await?;
        if let Some(entry) = manifest.find(version_id) {
            return self.fetch_version_details(entry).await;
        }

        // Якщо версія не знайдена в кешованому маніфесті — пробуємо оновити з мережі.
        let refreshed = self.fetch_manifest(true).await?;
        let entry = refreshed
            .find(version_id)
            .ok_or_else(|| CoreError::NotFound(format!("версію Minecraft `{version_id}` не знайдено")))?;
        self.fetch_version_details(entry).await
    }

    pub async fn resolve_components(&self, components: &ComponentList) -> CoreResult<VersionDetails> {
        let mc_ver = components
            .minecraft_version()
            .ok_or_else(|| CoreError::InvalidManifest("відсутній компонент net.minecraft".into()))?;
        self.fetch_version_by_id(mc_ver).await
    }

    async fn download_bytes(&self, url: &str) -> CoreResult<Vec<u8>> {
        let resp = self
            .client
            .get(url)
            .timeout(Duration::from_secs(60))
            .send()
            .await?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(CoreError::NotFound(url.to_owned()));
        }

        let resp = resp.error_for_status()?;
        Ok(resp.bytes().await?.to_vec())
    }
}

async fn is_cache_fresh(path: &Path, ttl: Duration) -> bool {
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .map(|age| age < ttl)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_rules_linux_x86_64_allow_and_disallow() {
        let ctx = RuleContext::linux_x86_64();

        // 1. Порожні rules — бібліотека дозволена за замовчуванням.
        assert!(evaluate_rules(&[], &ctx));

        // 2. Дозволена лише на osx — на Linux має бути відхилена.
        let osx_only: Vec<Rule> = serde_json::from_str(
            r#"[{"action": "allow", "os": {"name": "osx"}}]"#,
        )
        .unwrap();
        assert!(!evaluate_rules(&osx_only, &ctx));

        // 3. Дозволена скрізь, окрім osx — на Linux дозволена.
        let allow_all_except_osx: Vec<Rule> = serde_json::from_str(
            r#"[
                {"action": "allow"},
                {"action": "disallow", "os": {"name": "osx"}}
            ]"#,
        )
        .unwrap();
        assert!(evaluate_rules(&allow_all_except_osx, &ctx));

        // 4. Дозволена скрізь, окрім linux — на Linux відхилена.
        let disallow_linux: Vec<Rule> = serde_json::from_str(
            r#"[
                {"action": "allow"},
                {"action": "disallow", "os": {"name": "linux"}}
            ]"#,
        )
        .unwrap();
        assert!(!evaluate_rules(&disallow_linux, &ctx));

        // 5. Правило на архітектуру x86 (32-bit) не повинно збігатися з x86_64.
        let x86_only: Vec<Rule> = serde_json::from_str(
            r#"[{"action": "allow", "os": {"name": "linux", "arch": "x86"}}]"#,
        )
        .unwrap();
        assert!(!evaluate_rules(&x86_only, &ctx));

        // 6. Правило на linux + x86_64 має збігтися.
        let linux_64: Vec<Rule> = serde_json::from_str(
            r#"[{"action": "allow", "os": {"name": "linux", "arch": "x86_64"}}]"#,
        )
        .unwrap();
        assert!(evaluate_rules(&linux_64, &ctx));
    }

    #[test]
    fn library_natives_and_version_details_parsing() {
        let json = r#"{
            "id": "1.21.4",
            "mainClass": "net.minecraft.client.main.Main",
            "assetIndex": {
                "id": "19",
                "sha1": "0123456789abcdef0123456789abcdef01234567",
                "size": 1234,
                "totalSize": 99999,
                "url": "https://piston-meta.mojang.com/v1/packages/01/19.json"
            },
            "downloads": {
                "client": {
                    "sha1": "abcdefabcdefabcdefabcdefabcdefabcdefabcd",
                    "size": 25000000,
                    "url": "https://piston-data.mojang.com/v1/objects/ab/client.jar"
                }
            },
            "libraries": [
                {
                    "name": "org.lwjgl:lwjgl:3.3.3",
                    "downloads": {
                        "artifact": {
                            "path": "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar",
                            "sha1": "1111111111111111111111111111111111111111",
                            "size": 100,
                            "url": "https://libraries.minecraft.net/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar"
                        },
                        "classifiers": {
                            "natives-linux-64": {
                                "path": "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux-64.jar",
                                "sha1": "2222222222222222222222222222222222222222",
                                "size": 200,
                                "url": "https://libraries.minecraft.net/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux-64.jar"
                            }
                        }
                    },
                    "natives": {
                        "linux": "natives-linux-${arch}",
                        "windows": "natives-windows-${arch}"
                    },
                    "rules": [
                        {"action": "allow", "os": {"name": "linux"}}
                    ]
                },
                {
                    "name": "ca.weblite:java-objc-bridge:1.1",
                    "rules": [
                        {"action": "allow", "os": {"name": "osx"}}
                    ]
                }
            ],
            "arguments": {
                "game": [
                    "--username",
                    "${auth_player_name}",
                    {
                        "rules": [{"action": "allow", "features": {"is_demo_user": true}}],
                        "value": "--demo"
                    }
                ],
                "jvm": [
                    {
                        "rules": [{"action": "allow", "os": {"name": "linux"}}],
                        "value": ["-Djava.library.path=${natives_directory}"]
                    }
                ]
            }
        }"#;

        let details: VersionDetails = serde_json::from_str(json).expect("parse version details");
        let ctx = RuleContext::linux_x86_64();

        let active: Vec<_> = details.active_libraries(&ctx).collect();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].name, "org.lwjgl:lwjgl:3.3.3");

        let (native_path, native_art) = active[0]
            .native_artifact(&ctx)
            .unwrap()
            .expect("linux native artifact");
        assert_eq!(
            native_path,
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux-64.jar"
        );
        assert_eq!(
            native_art.sha1.as_deref(),
            Some("2222222222222222222222222222222222222222")
        );

        assert_eq!(
            details.resolved_game_args(&ctx),
            vec!["--username", "${auth_player_name}"]
        );
        assert_eq!(
            details.resolved_jvm_args(&ctx),
            vec!["-Djava.library.path=${natives_directory}"]
        );
    }

    #[test]
    fn maven_coordinate_conversion() {
        assert_eq!(
            maven_coordinate_to_path("com.google.guava:guava:32.1.2-jre").unwrap(),
            "com/google/guava/guava/32.1.2-jre/guava-32.1.2-jre.jar"
        );
        assert_eq!(
            maven_coordinate_to_path("org.lwjgl:lwjgl:3.3.3:natives-linux").unwrap(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar"
        );
        assert!(maven_coordinate_to_path("broken-coord").is_err());
    }

    #[test]
    fn manifest_filters_releases_and_snapshots() {
        let manifest = VersionManifest {
            latest: LatestVersions {
                release: "1.21.4".into(),
                snapshot: "25w02a".into(),
            },
            versions: vec![
                VersionEntry {
                    id: "25w02a".into(),
                    kind: VersionKind::Snapshot,
                    url: "https://example.invalid/snap.json".into(),
                    time: String::new(),
                    release_time: String::new(),
                    sha1: String::new(),
                },
                VersionEntry {
                    id: "1.21.4".into(),
                    kind: VersionKind::Release,
                    url: "https://example.invalid/rel.json".into(),
                    time: String::new(),
                    release_time: String::new(),
                    sha1: String::new(),
                },
                VersionEntry {
                    id: "b1.7.3".into(),
                    kind: VersionKind::OldBeta,
                    url: "https://example.invalid/beta.json".into(),
                    time: String::new(),
                    release_time: String::new(),
                    sha1: String::new(),
                },
            ],
        };

        let releases = manifest.filter(false);
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].id, "1.21.4");

        let with_snaps = manifest.filter(true);
        assert_eq!(with_snaps.len(), 2);
    }
}
