//! Вбудований сервер-менеджер (Фаза 5):
//! - Конвертація клієнтського інстансу у виділений сервер в один клік (server JAR + фільтр `client-only` модів);
//! - Генерація `eula.txt`, `server.properties` (підтримка `PrivateTunnel`, `Online`, `AlternativeAuth`);
//! - Запуск/зупинка Java-сервера, інтерактивна консоль (`stdin`/`stdout`), моніторинг RAM/TPS/гравців та автобекапи світу.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::atomic;
use exm_core::instance::InstanceManager;
use crate::meta::MetaClient;
use exm_core::model::server::BackupPolicy;
use exm_core::model::{
    InstanceId, LogLevel, MemorySettings, OnlineModePolicy, ServerConfig, ServerId, ServerState,
    ServerStats,
};
use exm_net::net_job::{DownloadItem, NetJob};
use exm_core::paths::AppPaths;
use exm_core::task::EventSink;

const SERVER_CONFIG_FILE: &str = "server.toml";

/// Стандартний таймаут простою перед авто-сплячкою сервера без гравців (10 хвилин, #18).
pub const DEFAULT_IDLE_HIBERNATE_SECS: u64 = 600;

/// Чи пора переводити сервер у стан сплячки при 0 гравців онлайн (#18).
pub fn should_hibernate(players_online: u32, idle_secs: u64, timeout_secs: u64) -> bool {
    players_online == 0 && timeout_secs > 0 && idle_secs >= timeout_secs
}

/// Витягує орієнтовний TPS із рядка логу сервера (#18):
/// - Paper/Spigot/Spark: `TPS from last 1m, 5m, 15m: 19.8, 19.9, 20.0`
/// - Vanilla overload: `Can't keep up! ... Running 2500ms or 50 ticks behind`
pub fn parse_tps_from_log(line: &str) -> Option<f32> {
    if let Some((_, rest)) = line.split_once("TPS from last")
        && let Some((_, values)) = rest.split_once(':')
    {
        let first = values.split(',').next()?.trim().trim_start_matches('*');
        let tps: f32 = first.parse().ok()?;
        if tps.is_finite() {
            return Some(tps.clamp(0.0, 20.0));
        }
    }
    if line.contains("Can't keep up!")
        && let Some((_, rest)) = line.split_once("Running ")
        && let Some(ms_str) = rest.split("ms").next()
        && let Ok(behind_ms) = ms_str.trim().parse::<f32>()
        && behind_ms > 0.0
    {
        let est = (20.0 / (1.0 + behind_ms / 1000.0)).clamp(1.0, 19.9);
        return Some((est * 10.0).round() / 10.0);
    }
    None
}

/// Живий процес виділеного сервера.
pub struct RunningServer {
    pub stdin: Arc<Mutex<ChildStdin>>,
    pub cancel: CancellationToken,
}

/// Читає всі збережені сервери з `servers/*/server.toml`.
pub async fn list_servers(servers_dir: &Path) -> CoreResult<Vec<ServerConfig>> {
    let mut rd = match tokio::fs::read_dir(servers_dir).await {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(CoreError::io(servers_dir, err)),
    };

    let mut out = Vec::new();
    while let Some(entry) = rd
        .next_entry()
        .await
        .map_err(|e| CoreError::io(servers_dir, e))?
    {
        let cfg_path = entry.path().join(SERVER_CONFIG_FILE);
        if let Ok(raw) = tokio::fs::read_to_string(&cfg_path).await
            && let Ok(cfg) = toml::from_str::<ServerConfig>(&raw)
        {
            out.push(cfg);
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

pub async fn load_server(servers_dir: &Path, server_id: ServerId) -> CoreResult<ServerConfig> {
    let path = servers_dir.join(server_id.to_string()).join(SERVER_CONFIG_FILE);
    let raw = tokio::fs::read_to_string(&path)
        .await
        .map_err(|_| CoreError::ServerFailed(format!("сервер {server_id} не знайдено")))?;
    Ok(toml::from_str(&raw)?)
}

/// Конвертує клієнтський інстанс у готовий виділений сервер у `servers/<server_id>/`.
pub async fn create_server_from_instance(
    paths: &AppPaths,
    http: &reqwest::Client,
    instance_id: InstanceId,
    name: String,
) -> CoreResult<ServerConfig> {
    let mgr = InstanceManager::new(paths.instances_dir());
    let inst_cfg = mgr.load(instance_id).await?;
    let comps = mgr.load_components(instance_id).await?;
    let mc_version = comps
        .minecraft_version()
        .ok_or_else(|| CoreError::ServerFailed("інстанс не містить версії Minecraft".into()))?
        .to_owned();
    let loader = comps.loader().map(|(k, v)| (k, v.to_owned()));

    let server_id = ServerId::new();
    let srv_dir = paths.servers_dir().join(server_id.to_string());
    let srv_mods_dir = srv_dir.join("mods");
    tokio::fs::create_dir_all(&srv_mods_dir)
        .await
        .map_err(|e| CoreError::io(&srv_mods_dir, e))?;

    // 1. Завантажуємо офіційний `server.jar` із маніфесту версії Mojang.
    let meta = MetaClient::new(http.clone(), paths.meta_dir());
    let details = meta.fetch_version_by_id(&mc_version).await?;
    let server_dl = details.downloads.server.as_ref().ok_or_else(|| {
        CoreError::ServerFailed(format!("версія {mc_version} не має server.jar у маніфесті"))
    })?;

    let server_jar = srv_dir.join("server.jar");
    NetJob::new(vec![DownloadItem {
        url: server_dl.url.clone(),
        dest: server_jar,
        sha1: Some(server_dl.sha1.clone()),
        sha256: None,
        size: Some(server_dl.size),
    }])
    .execute()
    .await?;

    // 2. Копіюємо моди інстансу, відфільтровуючи client-only моди!
    let src_game_dir = mgr.instance_dir(instance_id).join(&inst_cfg.game_dir_name);
    let src_mods_dir = src_game_dir.join("mods");
    let mut excluded_mods = Vec::new();

    if let Ok(mut rd) = tokio::fs::read_dir(&src_mods_dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let path = entry.path();
            let fname = entry.file_name().to_string_lossy().into_owned();
            if !fname.ends_with(".jar") {
                continue;
            }
            let p_clone = path.clone();
            let is_client_only = tokio::task::spawn_blocking(move || is_client_only_mod(&p_clone))
                .await
                .unwrap_or(false);
            if is_client_only {
                excluded_mods.push(fname);
                continue;
            }
            let dst = srv_mods_dir.join(&fname);
            if tokio::fs::hard_link(&path, &dst).await.is_err() {
                let _ = tokio::fs::copy(&path, &dst).await;
            }
        }
    }

    // Копіюємо конфіги (якщо є).
    let src_cfg_dir = src_game_dir.join("config");
    if src_cfg_dir.is_dir() {
        let dst_cfg_dir = srv_dir.join("config");
        let _ = copy_dir_async(src_cfg_dir, dst_cfg_dir).await;
    }

    let config = ServerConfig {
        id: server_id,
        name: if name.trim().is_empty() {
            format!("Сервер {}", inst_cfg.name)
        } else {
            name.trim().to_owned()
        },
        source_instance: Some(instance_id),
        minecraft_version: mc_version,
        loader,
        memory: inst_cfg.memory.unwrap_or(MemorySettings {
            min_mib: 1024,
            max_mib: 4096,
        }),
        port: 25565,
        online_mode: OnlineModePolicy::PrivateTunnel,
        eula_accepted: true,
        backup: Some(BackupPolicy {
            interval_minutes: 30,
            keep_last: 5,
        }),
        excluded_mods,
    };

    write_server_files(&srv_dir, &config).await?;
    atomic::write_toml(&srv_dir.join(SERVER_CONFIG_FILE), &config).await?;

    Ok(config)
}

/// Записує `eula.txt` та `server.properties` з урахуванням політики автентифікації.
pub async fn write_server_files(srv_dir: &Path, cfg: &ServerConfig) -> CoreResult<()> {
    let eula = format!(
        "# Generated by EXMLauncher\neula={}\n",
        if cfg.eula_accepted { "true" } else { "false" }
    );
    atomic::write_bytes(&srv_dir.join("eula.txt"), eula.as_bytes()).await?;

    let (online_mode, server_ip) = match &cfg.online_mode {
        OnlineModePolicy::Online => ("true", ""),
        OnlineModePolicy::PrivateTunnel => ("false", "127.0.0.1"),
        OnlineModePolicy::AlternativeAuth { .. } => ("true", ""),
    };

    let props = format!(
        "# Generated by EXMLauncher\n\
         motd={}\n\
         server-port={}\n\
         server-ip={server_ip}\n\
         online-mode={online_mode}\n\
         enable-command-block=true\n\
         max-players=20\n\
         view-distance=10\n",
        cfg.name, cfg.port
    );
    atomic::write_bytes(&srv_dir.join("server.properties"), props.as_bytes()).await?;
    Ok(())
}

/// Перевіряє чи є `.jar` клієнтським модом (через `fabric.mod.json` `environment == "client"`
/// або типові клієнтські назви на кшталт Sodium / Iris / Oculus / ReplayMod).
pub fn is_client_only_mod(jar_path: &Path) -> bool {
    let fname_lc = jar_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    const KNOWN_CLIENT_PREFIXES: &[&str] = &[
        "sodium-",
        "iris-",
        "oculus-",
        "embeddium-",
        "rubidium-",
        "entityculling-",
        "modmenu-",
        "replaymod-",
        "immediatelyfast-",
        "zoomify-",
        "betterf3-",
    ];
    if KNOWN_CLIENT_PREFIXES
        .iter()
        .any(|p| fname_lc.starts_with(p))
    {
        return true;
    }

    let Ok(file) = std::fs::File::open(jar_path) else {
        return false;
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return false;
    };

    if let Ok(mut entry) = archive.by_name("fabric.mod.json") {
        let mut raw = String::new();
        if entry.read_to_string(&mut raw).is_ok()
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && val.get("environment").and_then(|e| e.as_str()) == Some("client")
        {
            return true;
        }
    }

    if let Ok(mut entry) = archive.by_name("quilt.mod.json") {
        let mut raw = String::new();
        if entry.read_to_string(&mut raw).is_ok()
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && val
                .get("minecraft")
                .and_then(|m| m.get("environment"))
                .and_then(|e| e.as_str())
                == Some("client")
        {
            return true;
        }
    }

    false
}

/// Запускає виділений сервер, підключає стрім логів, моніторинг ОЗП/гравців та автобекапи.
pub async fn start_server(
    paths: &AppPaths,
    server_id: ServerId,
    running: Arc<Mutex<HashMap<ServerId, RunningServer>>>,
    sink: EventSink,
) -> CoreResult<()> {
    if running.lock().await.contains_key(&server_id) {
        return Err(CoreError::ServerFailed("сервер уже запущено".into()));
    }

    let cfg = load_server(&paths.servers_dir(), server_id).await?;
    let srv_dir = paths.servers_dir().join(server_id.to_string());
    let server_jar = srv_dir.join("server.jar");
    if !server_jar.is_file() {
        return Err(CoreError::ServerFailed("відсутній server.jar".into()));
    }

    write_server_files(&srv_dir, &cfg).await?;

    let installs = crate::java::discover_installations(&paths.java_dir()).await?;
    let java = crate::java::select_for_major(&installs, 21)
        .or_else(|| crate::java::select_for_major(&installs, 17))
        .or_else(|| installs.first())
        .map(|j| j.path.clone())
        .ok_or_else(|| CoreError::JavaNotFound("21+".into()))?;

    sink.emit(CoreEvent::ServerStateChanged {
        server_id,
        state: ServerState::Starting,
    })
    .await;

    let mut cmd = tokio::process::Command::new(&java);
    cmd.arg(format!("-Xms{}M", cfg.memory.min_mib.min(cfg.memory.max_mib)))
        .arg(format!("-Xmx{}M", cfg.memory.max_mib));

    if let OnlineModePolicy::AlternativeAuth { auth_server_url } = &cfg.online_mode
        && paths.authlib_injector_jar().is_file()
    {
        cmd.arg(format!(
            "-javaagent:{}={auth_server_url}",
            paths.authlib_injector_jar().display()
        ));
    }

    cmd.arg("-jar")
        .arg(&server_jar)
        .arg("nogui")
        .current_dir(&srv_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::ServerFailed(format!("запуск сервера: {e}")))?;
    let pid = child.id().unwrap_or(0);
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| CoreError::ServerFailed("немає stdin сервера".into()))?;
    let stdin_arc = Arc::new(Mutex::new(stdin));
    let cancel = CancellationToken::new();

    running.lock().await.insert(
        server_id,
        RunningServer {
            stdin: Arc::clone(&stdin_arc),
            cancel: cancel.clone(),
        },
    );

    let players = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let last_tps_x10 = Arc::new(std::sync::atomic::AtomicU32::new(200));

    // Стрім stdout
    if let Some(out) = child.stdout.take() {
        let sink_out = sink.clone();
        let players_out = Arc::clone(&players);
        let tps_out = Arc::clone(&last_tps_x10);
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.contains("Done (") && line.contains("For help, type") {
                    sink_out
                        .emit(CoreEvent::ServerStateChanged {
                            server_id,
                            state: ServerState::Running,
                        })
                        .await;
                }
                if line.contains("joined the game") {
                    players_out.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                } else if line.contains("left the game") {
                    let _ = players_out.fetch_update(
                        std::sync::atomic::Ordering::Relaxed,
                        std::sync::atomic::Ordering::Relaxed,
                        |v| Some(v.saturating_sub(1)),
                    );
                }
                if let Some(tps) = parse_tps_from_log(&line) {
                    let scaled = (tps * 10.0).round().clamp(0.0, 200.0) as u32;
                    tps_out.store(scaled, std::sync::atomic::Ordering::Relaxed);
                }
                let level = LogLevel::detect(&line, false);
                sink_out
                    .emit(CoreEvent::ServerLogLine {
                        server_id,
                        level,
                        text: line,
                    })
                    .await;
            }
        });
    }

    // Стрім stderr
    if let Some(err) = child.stderr.take() {
        let sink_err = sink.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let level = LogLevel::detect(&line, true);
                sink_err
                    .emit(CoreEvent::ServerLogLine {
                        server_id,
                        level,
                        text: line,
                    })
                    .await;
            }
        });
    }

    // Моніторинг RAM + автобекапи світу.
    let cancel_stats = cancel.clone();
    let sink_stats = sink.clone();
    let srv_dir_bkp = srv_dir.clone();
    let backup_policy = cfg.backup;
    tokio::spawn(async move {
        let mut ticks: u64 = 0;
        loop {
            tokio::select! {
                _ = cancel_stats.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(5)) => {
                    ticks += 1;
                    let ram_mib = read_process_rss_mib(pid);
                    let tps_val =
                        last_tps_x10.load(std::sync::atomic::Ordering::Relaxed) as f32 / 10.0;
                    sink_stats.emit(CoreEvent::ServerStatsUpdated {
                        server_id,
                        stats: ServerStats {
                            ram_used_mib: ram_mib,
                            tps: Some(tps_val),
                            players_online: players.load(std::sync::atomic::Ordering::Relaxed),
                        },
                    }).await;

                    if let Some(bp) = backup_policy
                        && bp.interval_minutes > 0
                        && ticks.is_multiple_of((u64::from(bp.interval_minutes) * 60) / 5)
                    {
                        let _ = create_world_backup(&srv_dir_bkp, bp.keep_last).await;
                    }
                }
            }
        }
    });

    // Очікування завершення процесу.
    let running_wait = Arc::clone(&running);
    let cancel_wait = cancel.clone();
    tokio::spawn(async move {
        let status = tokio::select! {
            st = child.wait() => st.ok(),
            _ = cancel_wait.cancelled() => {
                sink.emit(CoreEvent::ServerStateChanged {
                    server_id,
                    state: ServerState::Stopping,
                }).await;
                {
                    let mut guard = stdin_arc.lock().await;
                    let _ = guard.write_all(b"stop\n").await;
                    let _ = guard.flush().await;
                }
                match tokio::time::timeout(Duration::from_secs(12), child.wait()).await {
                    Ok(res) => res.ok(),
                    Err(_) => {
                        let _ = child.kill().await;
                        child.wait().await.ok()
                    }
                }
            }
        };

        cancel_wait.cancel();
        running_wait.lock().await.remove(&server_id);

        let code = status.and_then(|s| s.code());
        let state = if code == Some(0) || code.is_none() {
            ServerState::Stopped
        } else {
            ServerState::Crashed { exit_code: code }
        };
        sink.emit(CoreEvent::ServerStateChanged { server_id, state })
            .await;
    });

    Ok(())
}

fn read_process_rss_mib(pid: u32) -> u32 {
    if pid == 0 {
        return 0;
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(raw) = std::fs::read_to_string(format!("/proc/{pid}/status")) {
            for line in raw.lines() {
                if let Some(rest) = line.strip_prefix("VmRSS:") {
                    let kb: u64 = rest
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    return (kb / 1024) as u32;
                }
            }
        }
    }
    0
}

async fn create_world_backup(srv_dir: &Path, keep_last: u32) -> CoreResult<()> {
    let world_dir = srv_dir.join("world");
    if !world_dir.is_dir() {
        return Ok(());
    }
    let backups_dir = srv_dir.join("backups");
    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let archive_path = backups_dir.join(format!("world-{ts}.zip"));

    let bkp_dir_clone = backups_dir.clone();
    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        std::fs::create_dir_all(&bkp_dir_clone).map_err(|e| CoreError::io(&bkp_dir_clone, e))?;
        let file =
            std::fs::File::create(&archive_path).map_err(|e| CoreError::io(&archive_path, e))?;
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip_dir_sync(&mut zip, &world_dir, "world", opts)?;
        zip.finish()
            .map_err(|e| CoreError::ServerFailed(e.to_string()))?;

        // Залишаємо лише `keep_last` найновіших бекапів.
        let mut archives: Vec<PathBuf> = std::fs::read_dir(&bkp_dir_clone)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("zip"))
            .collect();
        archives.sort();
        while archives.len() > keep_last as usize {
            if let Some(oldest) = archives.first().cloned() {
                let _ = std::fs::remove_file(oldest);
                archives.remove(0);
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| CoreError::ServerFailed(e.to_string()))?
}

fn zip_dir_sync(
    zip: &mut zip::ZipWriter<std::fs::File>,
    src: &Path,
    prefix: &str,
    opts: zip::write::SimpleFileOptions,
) -> CoreResult<()> {
    for entry in std::fs::read_dir(src).map_err(|e| CoreError::io(src, e))? {
        let entry = entry.map_err(|e| CoreError::io(src, e))?;
        let path = entry.path();
        let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
        if path.is_dir() {
            zip_dir_sync(zip, &path, &name, opts)?;
        } else if path.is_file() {
            zip.start_file(&name, opts)
                .map_err(|e| CoreError::ServerFailed(e.to_string()))?;
            let mut f = std::fs::File::open(&path).map_err(|e| CoreError::io(&path, e))?;
            std::io::copy(&mut f, zip).map_err(|e| CoreError::io(&path, e))?;
        }
    }
    Ok(())
}

async fn copy_dir_async(src: PathBuf, dst: PathBuf) -> CoreResult<()> {
    tokio::task::spawn_blocking(move || copy_dir_sync(&src, &dst))
        .await
        .map_err(|e| CoreError::ServerFailed(e.to_string()))?
}

fn copy_dir_sync(src: &Path, dst: &Path) -> CoreResult<()> {
    std::fs::create_dir_all(dst).map_err(|e| CoreError::io(dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| CoreError::io(src, e))? {
        let entry = entry.map_err(|e| CoreError::io(src, e))?;
        let target = dst.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir_sync(&entry.path(), &target)?;
        } else if entry.path().is_file() {
            std::fs::copy(entry.path(), &target).map_err(|e| CoreError::io(&target, e))?;
        }
    }
    Ok(())
}


use async_trait::async_trait;
use tokio::sync::RwLock;
use exm_core::ports::ServerPort;
use exm_net::net_job::build_http_client;

/// Повна реалізація [`ServerPort`] (Фаза 5).
pub struct ServerManagerService {
    paths: AppPaths,
    http: reqwest::Client,
    running: Arc<Mutex<HashMap<ServerId, RunningServer>>>,
    sink: Arc<RwLock<Option<EventSink>>>,
}

impl Default for ServerManagerService {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerManagerService {
    pub fn new() -> Self {
        let paths = AppPaths::discover().unwrap_or_else(|_| AppPaths::from_root(PathBuf::from(".")));
        Self::with_paths(paths)
    }

    pub fn with_paths(paths: AppPaths) -> Self {
        let http = build_http_client(Duration::from_secs(15))
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            paths,
            http,
            running: Arc::new(Mutex::new(HashMap::new())),
            sink: Arc::new(RwLock::new(None)),
        }
    }
}

#[async_trait]
impl ServerPort for ServerManagerService {
    async fn create_server_from_instance(
        &self,
        instance_id: InstanceId,
        name: String,
    ) -> CoreResult<ServerConfig> {
        create_server_from_instance(&self.paths, &self.http, instance_id, name).await
    }

    async fn start_server(&self, server_id: ServerId) -> CoreResult<()> {
        let sink = self
            .sink
            .read()
            .await
            .clone()
            .ok_or_else(|| CoreError::Internal("EventSink не підключено до ServerManager".into()))?;
        start_server(&self.paths, server_id, Arc::clone(&self.running), sink).await
    }

    async fn stop_server(&self, server_id: ServerId) -> CoreResult<()> {
        if let Some(srv) = self.running.lock().await.get(&server_id) {
            srv.cancel.cancel();
            Ok(())
        } else {
            Err(CoreError::ServerFailed("сервер не запущено".into()))
        }
    }

    async fn send_server_command(&self, server_id: ServerId, line: String) -> CoreResult<()> {
        let stdin = {
            let guard = self.running.lock().await;
            guard
                .get(&server_id)
                .map(|s| Arc::clone(&s.stdin))
                .ok_or_else(|| CoreError::ServerFailed("сервер не запущено".into()))?
        };
        let mut writer = stdin.lock().await;
        writer
            .write_all(format!("{}\n", line.trim()).as_bytes())
            .await
            .map_err(|e| CoreError::ServerFailed(e.to_string()))?;
        writer
            .flush()
            .await
            .map_err(|e| CoreError::ServerFailed(e.to_string()))?;
        Ok(())
    }

    async fn list_servers(&self) -> CoreResult<Vec<ServerConfig>> {
        list_servers(&self.paths.servers_dir()).await
    }

    async fn attach_sink(&self, sink: EventSink) -> CoreResult<()> {
        *self.sink.write().await = Some(sink);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use uuid::Uuid;

    #[test]
    fn detects_client_only_fabric_mod() {
        let dir = std::env::temp_dir().join(format!("exm_srv_mod_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let client_jar = dir.join("custom-hud.jar");
        {
            let f = std::fs::File::create(&client_jar).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(br#"{"id":"hud","environment":"client"}"#)
                .unwrap();
            zw.finish().unwrap();
        }
        assert!(is_client_only_mod(&client_jar));

        let both_jar = dir.join("create.jar");
        {
            let f = std::fs::File::create(&both_jar).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(br#"{"id":"create","environment":"*"}"#)
                .unwrap();
            zw.finish().unwrap();
        }
        assert!(!is_client_only_mod(&both_jar));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_tps_and_hibernate_policy() {
        assert_eq!(
            parse_tps_from_log("[Server thread/INFO]: TPS from last 1m, 5m, 15m: *19.8, 20.0, 20.0"),
            Some(19.8)
        );
        let lag = parse_tps_from_log(
            "[Server thread/WARN]: Can't keep up! Is the server overloaded? Running 3000ms or 60 ticks behind",
        )
        .expect("lag tps");
        assert!(lag < 20.0 && lag >= 1.0);
        assert_eq!(parse_tps_from_log("Hello world"), None);

        assert!(!should_hibernate(1, 900, DEFAULT_IDLE_HIBERNATE_SECS));
        assert!(!should_hibernate(0, 599, DEFAULT_IDLE_HIBERNATE_SECS));
        assert!(should_hibernate(0, 600, DEFAULT_IDLE_HIBERNATE_SECS));
        assert!(!should_hibernate(0, 999, 0));
    }
}
