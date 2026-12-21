//! Запуск процесу Minecraft (Фаза 1.7): збірка classpath/аргументів, хуки
//! `pre-launch` / `wrapper` / `post-exit`, стрім `stdout`/`stderr` у UI та `Kill`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::Utc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

use exm_core::config::JvmProfile;
use exm_core::contract::{CoreEvent, QuickPlay};
use crate::discord_rpc::DiscordPresenceInfo;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::{atomic, safe_join};
use exm_core::instance::InstanceManager;
use crate::meta::{RuleContext, VersionDetails};
use exm_core::model::account::AuthSession;
use exm_core::model::{InstanceConfig, InstanceId, InstanceState, LogLevel, MemorySettings};
use exm_core::task::EventSink;
use crate::store::LibraryStore;

#[cfg(windows)]
const CP_SEP: &str = ";";
#[cfg(not(windows))]
const CP_SEP: &str = ":";

/// Усе, що потрібно для побудови командного рядка гри.
pub struct LaunchPlan<'a> {
    pub details: &'a VersionDetails,
    pub config: &'a InstanceConfig,
    pub session: &'a AuthSession,
    pub java: PathBuf,
    pub java_major: u32,
    pub instance_dir: PathBuf,
    pub libraries: &'a LibraryStore,
    pub assets_root: PathBuf,
    /// Шлях для `${game_assets}` у legacy-версіях (`virtual: true`).
    pub assets_virtual_root: Option<PathBuf>,
    pub memory: MemorySettings,
    pub quick_play: Option<QuickPlay>,
    pub prefer_discrete_gpu: bool,
    pub jvm_profile: JvmProfile,
    pub enable_wayland: bool,
    pub wayland_glfw_path: Option<PathBuf>,
    pub enable_gamemode: bool,
    pub enable_mangohud: bool,
    pub mangohud_portable_lib: Option<PathBuf>,
    pub discord_presence: Option<DiscordPresenceInfo>,
}

/// Готова команда: програма + аргументи + робоча директорія.
#[derive(Debug, Clone)]
pub struct BuiltCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub game_dir: PathBuf,
    pub natives_dir: PathBuf,
    pub java_major: u32,
    pub prefer_discrete_gpu: bool,
    pub enable_wayland: bool,
    pub enable_gamemode: bool,
    pub enable_mangohud: bool,
    pub mangohud_portable_lib: Option<PathBuf>,
    pub discord_presence: Option<DiscordPresenceInfo>,
}

impl BuiltCommand {
    /// Командний рядок для консолі з прихованим токеном доступу.
    pub fn display_masked(&self, token: &str) -> String {
        let mut s = self.program.display().to_string();
        for a in &self.args {
            s.push(' ');
            if !token.is_empty() && token != "0" && a.contains(token) {
                s.push_str("***");
            } else {
                s.push_str(a);
            }
        }
        s
    }
}

/// Будує classpath, JVM- та ігрові аргументи з `<version>.json`.
pub fn build_command(plan: &LaunchPlan<'_>) -> CoreResult<BuiltCommand> {
    let details = plan.details;
    let cfg = plan.config;
    let game_dir = plan.instance_dir.join(&cfg.game_dir_name);
    let natives_dir = plan.instance_dir.join("natives");

    // Контекст правил: кастомна роздільність і Quick Play вмикають відповідні аргументи.
    let mut ctx = RuleContext::current();
    if !cfg.window.fullscreen {
        ctx.features.insert("has_custom_resolution".into(), true);
    }
    let mut quick_mp = String::new();
    let mut quick_sp = String::new();
    match &plan.quick_play {
        Some(QuickPlay::Multiplayer { host, port }) => {
            ctx.features.insert("is_quick_play_multiplayer".into(), true);
            quick_mp = format!("{host}:{port}");
        }
        Some(QuickPlay::Singleplayer { world }) => {
            ctx.features.insert("is_quick_play_singleplayer".into(), true);
            quick_sp = world.clone();
        }
        None => {}
    }

    // Classpath: активні бібліотеки (без дублікатів) + client.jar останнім.
    let mut seen = HashSet::new();
    let mut cp: Vec<String> = Vec::new();
    for lib in details.active_libraries(&ctx) {
        if let Some((rel, _)) = lib.primary_artifact()? {
            let p = plan.libraries.library_path(&rel)?;
            if seen.insert(p.clone()) {
                cp.push(p.display().to_string());
            }
        }
    }
    cp.push(plan.libraries.client_jar_path(&details.id)?.display().to_string());
    let classpath = cp.join(CP_SEP);

    let assets_index = details
        .assets
        .clone()
        .unwrap_or_else(|| details.asset_index.id.clone());

    let game_assets_dir = plan
        .assets_virtual_root
        .as_deref()
        .unwrap_or(&plan.assets_root);

    let mut vars: BTreeMap<&str, String> = BTreeMap::new();
    vars.insert("auth_player_name", plan.session.username.clone());
    vars.insert("version_name", details.id.clone());
    vars.insert("game_directory", game_dir.display().to_string());
    vars.insert("assets_root", plan.assets_root.display().to_string());
    vars.insert("game_assets", game_assets_dir.display().to_string());
    vars.insert("assets_index_name", assets_index);
    vars.insert("auth_uuid", plan.session.player_uuid.simple().to_string());
    vars.insert("auth_access_token", plan.session.access_token.expose().to_owned());
    vars.insert(
        "auth_session",
        format!("token:{}", plan.session.access_token.expose()),
    );
    vars.insert("clientid", String::new());
    vars.insert(
        "auth_xuid",
        plan.session.xuid.clone().unwrap_or_else(|| "0".into()),
    );
    vars.insert("user_type", plan.session.user_type.to_owned());
    vars.insert("user_properties", "{}".into());
    vars.insert("version_type", "EXMLauncher".into());
    vars.insert("natives_directory", natives_dir.display().to_string());
    vars.insert("launcher_name", "EXMLauncher".into());
    vars.insert("launcher_version", exm_core::CORE_VERSION.into());
    vars.insert("classpath", classpath.clone());
    vars.insert("classpath_separator", CP_SEP.into());
    vars.insert("library_directory", plan.libraries.root.display().to_string());
    vars.insert("resolution_width", cfg.window.width.to_string());
    vars.insert("resolution_height", cfg.window.height.to_string());
    vars.insert("quickPlayMultiplayer", quick_mp.clone());
    vars.insert("quickPlaySingleplayer", quick_sp);
    vars.insert("quickPlayPath", game_dir.join("quickPlay.json").display().to_string());

    let subst = |s: &str| substitute(s, &vars);

    let mut args: Vec<String> = Vec::new();
    args.push(format!("-Xms{}M", plan.memory.min_mib.min(plan.memory.max_mib)));
    args.push(format!("-Xmx{}M", plan.memory.max_mib));
    args.extend(jvm_flags_for_profile(
        plan.jvm_profile,
        plan.java_major,
        &cfg.java.extra_jvm_args,
    ));
    // Базовий захист від Log4Shell для версій 1.7–1.18 (нешкідливий на новіших).
    args.push("-Dlog4j2.formatMsgNoLookups=true".into());
    if plan.enable_wayland
        && cfg!(target_os = "linux")
        && let Some(glfw) = &plan.wayland_glfw_path
    {
        args.push(format!("-Dorg.lwjgl.glfw.libname={}", glfw.display()));
    }
    args.extend(cfg.java.extra_jvm_args.iter().cloned());
    args.extend(plan.session.extra_jvm_args.iter().cloned());

    if details.arguments.is_some() {
        args.extend(details.resolved_jvm_args(&ctx).iter().map(|a| subst(a)));
    } else {
        // Legacy (до 1.13): мінімальний набір JVM-аргументів.
        args.push(subst("-Djava.library.path=${natives_directory}"));
        args.push("-cp".into());
        args.push(classpath);
    }

    args.push(details.main_class.clone());

    let game_args: Vec<String> = details
        .resolved_game_args(&ctx)
        .iter()
        .map(|a| subst(a))
        .collect();
    args.extend(game_args);

    if details.arguments.is_none() {
        if cfg.window.fullscreen {
            args.push("--fullscreen".into());
        } else {
            args.extend([
                "--width".into(),
                cfg.window.width.to_string(),
                "--height".into(),
                cfg.window.height.to_string(),
            ]);
        }
        if let Some(QuickPlay::Multiplayer { host, port }) = &plan.quick_play {
            args.extend(["--server".into(), host.clone(), "--port".into(), port.to_string()]);
        }
    }

    Ok(BuiltCommand {
        program: plan.java.clone(),
        args,
        game_dir,
        natives_dir,
        java_major: plan.java_major,
        prefer_discrete_gpu: plan.prefer_discrete_gpu,
        enable_wayland: plan.enable_wayland,
        enable_gamemode: plan.enable_gamemode,
        enable_mangohud: plan.enable_mangohud,
        mangohud_portable_lib: plan.mangohud_portable_lib.clone(),
        discord_presence: plan.discord_presence.clone(),
    })
}

/// Підбирає безпечні та актуальні JVM-прапорці збирача сміття й пам'яті під версію Java.
/// Якщо користувач уже задав власний GC (`-XX:+Use*GC`), автоматичні GC-прапорці не додаються.
pub fn jvm_flags_for_profile(
    profile: JvmProfile,
    java_major: u32,
    user_extra_args: &[String],
) -> Vec<String> {
    if profile == JvmProfile::Vanilla {
        return Vec::new();
    }
    let user_picked_gc = user_extra_args.iter().any(|a| {
        a.starts_with("-XX:+Use") && a.ends_with("GC")
    });
    if user_picked_gc {
        return Vec::new();
    }

    match profile {
        JvmProfile::Vanilla => Vec::new(),
        JvmProfile::Auto | JvmProfile::LowLatencyZgc => {
            if java_major >= 25 {
                // Java 25: Generational ZGC уже єдиний режим за замовчуванням + JEP 519 Compact Object Headers!
                vec![
                    "-XX:+UseZGC".into(),
                    "-XX:+UseCompactObjectHeaders".into(),
                    "-XX:+AlwaysPreTouch".into(),
                ]
            } else if java_major == 24 {
                // Java 24: Generational ZGC за замовчуванням (прапорець -XX:+ZGenerational застарів).
                vec!["-XX:+UseZGC".into(), "-XX:+AlwaysPreTouch".into()]
            } else if java_major >= 21 {
                vec![
                    "-XX:+UseZGC".into(),
                    "-XX:+ZGenerational".into(),
                    "-XX:+AlwaysPreTouch".into(),
                ]
            } else {
                // Java 8..17: оптимізований клієнтський G1GC.
                vec![
                    "-XX:+UseG1GC".into(),
                    "-XX:+UnlockExperimentalVMOptions".into(),
                    "-XX:G1NewSizePercent=20".into(),
                    "-XX:G1ReservePercent=20".into(),
                    "-XX:MaxGCPauseMillis=50".into(),
                    "-XX:G1HeapRegionSize=32M".into(),
                ]
            }
        }
        JvmProfile::BalancedG1 => {
            if java_major >= 25 {
                vec![
                    "-XX:+UseG1GC".into(),
                    "-XX:+UseCompactObjectHeaders".into(),
                    "-XX:MaxGCPauseMillis=50".into(),
                ]
            } else {
                vec!["-XX:+UseG1GC".into(), "-XX:MaxGCPauseMillis=50".into()]
            }
        }
    }
}

/// Розпаковує native-бібліотеки (`.so`/`.dll`/`.dylib`/`.jnilib`) із native JAR-архівів у `natives_dir`.
/// Захищено від Path Traversal через [`safe_join`].
pub async fn extract_natives(
    details: &VersionDetails,
    ctx: &RuleContext,
    libraries: &LibraryStore,
    natives_dir: &Path,
) -> CoreResult<usize> {
    let mut archives = Vec::new();
    for lib in details.active_libraries(ctx) {
        if let Some((rel, _)) = lib.native_artifact(ctx)? {
            let jar_path = libraries.library_path(&rel)?;
            let excludes = lib
                .extract
                .as_ref()
                .map(|e| e.exclude.clone())
                .unwrap_or_default();
            if jar_path.is_file() {
                archives.push((jar_path, excludes));
            }
        }
    }

    if archives.is_empty() {
        return Ok(0);
    }

    let natives_dir = natives_dir.to_path_buf();
    tokio::task::spawn_blocking(move || -> CoreResult<usize> {
        std::fs::create_dir_all(&natives_dir).map_err(|e| CoreError::io(&natives_dir, e))?;
        let mut extracted = 0usize;

        for (jar_path, excludes) in archives {
            let file = std::fs::File::open(&jar_path).map_err(|e| CoreError::io(&jar_path, e))?;
            let mut archive = zip::ZipArchive::new(file)
                .map_err(|e| CoreError::InvalidManifest(format!("ZIP {}: {e}", jar_path.display())))?;

            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index(i)
                    .map_err(|e| CoreError::InvalidManifest(format!("ZIP entry: {e}")))?;
                if entry.is_dir() {
                    continue;
                }
                let name = entry.name().to_owned();
                if name.starts_with("META-INF/")
                    || excludes.iter().any(|ex| name.starts_with(ex.as_str()))
                {
                    continue;
                }
                let lower = name.to_ascii_lowercase();
                let is_native = lower.ends_with(".so")
                    || lower.contains(".so.")
                    || lower.ends_with(".dll")
                    || lower.ends_with(".dylib")
                    || lower.ends_with(".jnilib");
                if !is_native {
                    continue;
                }

                let dest = safe_join(&natives_dir, Path::new(&name))?;
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
                }
                let mut out = std::fs::File::create(&dest).map_err(|e| CoreError::io(&dest, e))?;
                std::io::copy(&mut entry, &mut out).map_err(|e| CoreError::io(&dest, e))?;
                extracted += 1;
            }
        }
        Ok(extracted)
    })
    .await
    .map_err(|e| CoreError::Internal(format!("збій розпакування natives: {e}")))?
}

/// Форматує список аргументів для JVM `@argfile` (Java 9+, обхід ліміту довжини CLI на Windows).
pub fn format_argfile(args: &[String]) -> String {
    let mut out = String::new();
    for arg in args {
        let needs_quote = arg.is_empty()
            || arg.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\' || c == '#');
        if needs_quote {
            out.push('"');
            for ch in arg.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    _ => out.push(ch),
                }
            }
            out.push('"');
        } else {
            out.push_str(arg);
        }
        out.push('\n');
    }
    out
}

/// Підставляє `${name}` зі словника; невідомі плейсхолдери лишаються як є.
fn substitute(input: &str, vars: &BTreeMap<&str, String>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match vars.get(key) {
                    Some(v) => out.push_str(v),
                    None => {
                        out.push_str("${");
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Сервіс запуску та контролю ігрових процесів (один процес на інстанс).
#[derive(Debug, Clone, Default)]
pub struct LaunchService {
    running: Arc<Mutex<HashMap<InstanceId, CancellationToken>>>,
}

impl LaunchService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_running(&self, id: InstanceId) -> bool {
        self.running
            .lock()
            .map(|g| g.contains_key(&id))
            .unwrap_or(false)
    }

    pub fn running_ids(&self) -> Vec<InstanceId> {
        self.running
            .lock()
            .map(|g| g.keys().copied().collect())
            .unwrap_or_default()
    }

    /// Запускає зібрану команду й повертає PID. Моніторинг процесу йде у фоновій задачі.
    pub async fn spawn(
        &self,
        instance_id: InstanceId,
        built: BuiltCommand,
        config: InstanceConfig,
        instances: InstanceManager,
        sink: EventSink,
        social_net: Option<Arc<dyn exm_core::ports::SocialNetPort>>,
    ) -> CoreResult<u32> {
        if self.is_running(instance_id) {
            return Err(CoreError::LaunchFailed("цей інстанс уже запущений".into()));
        }

        tokio::fs::create_dir_all(&built.game_dir)
            .await
            .map_err(|e| CoreError::io(&built.game_dir, e))?;
        tokio::fs::create_dir_all(&built.natives_dir)
            .await
            .map_err(|e| CoreError::io(&built.natives_dir, e))?;

        let mut hook_env = hook_env(&config, &built);
        if built.prefer_discrete_gpu && cfg!(target_os = "linux") {
            hook_env.push(("DRI_PRIME".into(), "1".into()));
            hook_env.push(("__NV_PRIME_RENDER_OFFLOAD".into(), "1".into()));
            hook_env.push(("__GLX_VENDOR_LIBRARY_NAME".into(), "nvidia".into()));
            hook_env.push(("__VK_LAYER_NV_optimus".into(), "NVIDIA_only".into()));
        }
        if built.enable_wayland && cfg!(target_os = "linux") {
            hook_env.push(("SDL_VIDEODRIVER".into(), "wayland".into()));
        }

        // Автоматичні обгортки Linux: GameMode та системний/портативний MangoHud.
        let mut auto_wrappers: Vec<String> = Vec::new();
        if built.enable_gamemode
            && cfg!(target_os = "linux")
            && crate::tools::which_in_path("gamemoderun").is_some()
        {
            auto_wrappers.push("gamemoderun".into());
        }
        if built.enable_mangohud && cfg!(target_os = "linux") {
            if let Some(ref mh_lib) = built.mangohud_portable_lib {
                let mut preload_parts: Vec<String> = Vec::new();
                if let Some(shim) = crate::tools::mangohud_shim_beside(mh_lib) {
                    preload_parts.push(shim.display().to_string());
                }
                preload_parts.push(mh_lib.display().to_string());
                if let Ok(existing) = std::env::var("LD_PRELOAD")
                    && !existing.trim().is_empty()
                {
                    preload_parts.push(existing);
                }
                hook_env.push(("MANGOHUD".into(), "1".into()));
                hook_env.push(("MANGOHUD_DLSYM".into(), "1".into()));
                hook_env.push(("LD_PRELOAD".into(), preload_parts.join(":")));
            } else if crate::tools::which_in_path("mangohud").is_some() {
                auto_wrappers.push("mangohud".into());
            }
        }

        // Якщо довжина CLI велика і Java >= 9, використовуємо `@argfile` (критично для Windows).
        let total_arg_len: usize = built.args.iter().map(|a| a.len() + 1).sum();
        let effective_args: Vec<String> = if built.java_major >= 9
            && (total_arg_len > 24_000 || (cfg!(windows) && total_arg_len > 7_000))
        {
            let inst_root = built.game_dir.parent().unwrap_or(&built.game_dir);
            let argfile_path = inst_root.join("launch.argfile");
            let rendered = format_argfile(&built.args);
            atomic::write_bytes(&argfile_path, rendered.as_bytes()).await?;
            vec![format!("@{}", argfile_path.display())]
        } else {
            built.args.clone()
        };

        if let Some(pre) = config.hooks.pre_launch.as_deref().filter(|s| !s.trim().is_empty()) {
            log(&sink, instance_id, LogLevel::Info, format!("pre-launch: {pre}")).await;
            let status = shell(pre)
                .envs(hook_env.clone())
                .current_dir(&built.game_dir)
                .status()
                .await
                .map_err(|e| CoreError::LaunchFailed(format!("pre-launch: {e}")))?;
            if !status.success() {
                return Err(CoreError::LaunchFailed(format!(
                    "pre-launch завершився з кодом {:?}",
                    status.code()
                )));
            }
        }

        // `wrapper` (наприклад, `gamemoderun` або `prime-run`) стає програмою, java — її аргументом.
        let mut wrapper: Vec<String> = auto_wrappers;
        if let Some(w) = config.hooks.wrapper.as_deref() {
            for part in w.split_whitespace() {
                if !wrapper.iter().any(|existing| existing == part) {
                    wrapper.push(part.to_owned());
                }
            }
        }
        // На Windows для запуску самої гри надаємо перевагу `javaw.exe` (без зайвої консолі Java, #19).
        let effective_program: PathBuf = {
            #[cfg(windows)]
            {
                let is_java_exe = built
                    .program
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("java.exe"));
                if is_java_exe {
                    let javaw = built.program.with_file_name("javaw.exe");
                    if javaw.is_file() {
                        javaw
                    } else {
                        built.program.clone()
                    }
                } else {
                    built.program.clone()
                }
            }
            #[cfg(not(windows))]
            {
                built.program.clone()
            }
        };

        let mut cmd = if let Some((first, rest)) = wrapper.split_first() {
            let mut c = tokio::process::Command::new(first);
            c.args(rest).arg(&effective_program);
            c
        } else {
            tokio::process::Command::new(&effective_program)
        };
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        cmd.args(&effective_args)
            .current_dir(&built.game_dir)
            .envs(hook_env.clone())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| CoreError::LaunchFailed(format!("{}: {e}", built.program.display())))?;
        let pid = child.id().unwrap_or(0);

        let token = CancellationToken::new();
        if let Ok(mut g) = self.running.lock() {
            g.insert(instance_id, token.clone());
        }

        let rpc_cancel = CancellationToken::new();
        if let Some(info) = built.discord_presence.clone() {
            crate::discord_rpc::spawn_presence_task(info, rpc_cancel.clone());
        }

        // Оновлюємо час останнього запуску.
        let mut cfg_now = config.clone();
        cfg_now.last_launch = Some(Utc::now());
        let _ = instances.save(&cfg_now).await;

        sink.emit(CoreEvent::InstanceStateChanged {
            instance_id,
            state: InstanceState::Running { pid },
        })
        .await;

        let log_tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::with_capacity(180)));

        if let Some(out) = child.stdout.take() {
            let sink = sink.clone();
            let tail = Arc::clone(&log_tail);
            let social_opt = social_net.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let level = LogLevel::detect(&line, false);
                    if let Some(port) = detect_lan_port(&line) {
                        sink.emit(CoreEvent::LanPortDetected { instance_id, port })
                            .await;
                        if let Some(ref sn) = social_opt {
                            let _ = sn.update_host_lan_port(instance_id, port).await;
                        }
                    }
                    if let Ok(mut buf) = tail.lock() {
                        if buf.len() >= 180 {
                            buf.pop_front();
                        }
                        buf.push_back(line.clone());
                    }
                    log(&sink, instance_id, level, line).await;
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let sink = sink.clone();
            let tail = Arc::clone(&log_tail);
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let level = LogLevel::detect(&line, true);
                    if let Ok(mut buf) = tail.lock() {
                        if buf.len() >= 180 {
                            buf.pop_front();
                        }
                        buf.push_back(line.clone());
                    }
                    log(&sink, instance_id, level, line).await;
                }
            });
        }

        let running = Arc::clone(&self.running);
        let started = Instant::now();
        let tail_for_crash = Arc::clone(&log_tail);
        tokio::spawn(async move {
            let status = tokio::select! {
                st = child.wait() => st.ok(),
                _ = token.cancelled() => {
                    sink.emit(CoreEvent::InstanceStateChanged {
                        instance_id,
                        state: InstanceState::Stopping,
                    }).await;
                    let _ = child.kill().await;
                    child.wait().await.ok()
                }
            };

            rpc_cancel.cancel();

            if let Ok(mut g) = running.lock() {
                g.remove(&instance_id);
            }

            let code = status.and_then(|s| s.code());
            let killed = token.is_cancelled();
            let played = started.elapsed().as_secs();

            if let Ok(mut cfg) = instances.load(instance_id).await {
                cfg.total_played_secs = cfg.total_played_secs.saturating_add(played);
                let _ = instances.save(&cfg).await;
            }

            let (level, msg) = match (killed, code) {
                (true, _) => (LogLevel::Warn, "Процес примусово зупинено.".to_owned()),
                (false, Some(0)) => (LogLevel::Info, "Гру закрито (код 0).".to_owned()),
                (false, c) => (LogLevel::Error, format!("Гра завершилась аварійно, код {c:?}.")),
            };
            log(&sink, instance_id, level, format!("[EXMLauncher] {msg}")).await;

            if !killed && code != Some(0) {
                let tail_lines: Vec<String> = tail_for_crash
                    .lock()
                    .map(|b| b.iter().cloned().collect())
                    .unwrap_or_default();
                let gd = built.game_dir.clone();
                let exit_c = code.unwrap_or(-1);
                if let Ok(diag) = tokio::task::spawn_blocking(move || {
                    exm_core::crash::analyze_crash(&tail_lines, &gd, exit_c)
                })
                .await
                {
                    sink.emit(CoreEvent::CrashReportDetected {
                        instance_id,
                        diagnosis: Box::new(diag),
                    })
                    .await;
                }
            }

            if let Some(post) = config.hooks.post_exit.as_deref().filter(|s| !s.trim().is_empty())
            {
                let _ = shell(post)
                    .envs(hook_env)
                    .current_dir(&built.game_dir)
                    .status()
                    .await;
            }

            let state = if killed || code == Some(0) {
                InstanceState::Idle
            } else {
                InstanceState::Crashed { exit_code: code }
            };
            sink.emit(CoreEvent::InstanceStateChanged { instance_id, state })
                .await;
        });

        Ok(pid)
    }

    pub async fn kill(&self, id: InstanceId) -> CoreResult<()> {
        let token = self
            .running
            .lock()
            .ok()
            .and_then(|g| g.get(&id).cloned())
            .ok_or_else(|| CoreError::LaunchFailed("інстанс не запущений".into()))?;
        token.cancel();
        Ok(())
    }

    pub fn kill_all(&self) {
        if let Ok(g) = self.running.lock() {
            for t in g.values() {
                t.cancel();
            }
        }
    }
}

/// Розпізнає реальний локальний TCP-порт, який Minecraft відкрив після натискання «Open to LAN» (#16).
pub fn detect_lan_port(line: &str) -> Option<u16> {
    let lc = line.to_ascii_lowercase();
    let markers = [
        "local game hosted on port ",
        "started serving on ",
        "listening on port ",
        "на порті ",
        "на порту ",
        "на порте ",
    ];
    for m in markers {
        if let Some(idx) = lc.find(m) {
            let rest = &line[idx + m.len()..];
            let digits: String = rest
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(port) = digits.parse::<u16>()
                && port >= 1024
            {
                return Some(port);
            }
        }
    }
    None
}

pub async fn log(sink: &EventSink, instance_id: InstanceId, level: LogLevel, text: String) {
    sink.emit(CoreEvent::InstanceLogLine {
        instance_id,
        level,
        text,
    })
    .await;
}

fn shell(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut c = tokio::process::Command::new("cmd");
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c.arg("/C").arg(command);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(command);
        c
    }
}

/// Змінні середовища для хуків (сумісні з Prism: `INST_NAME`, `INST_DIR`, `INST_MC_DIR`, `INST_JAVA`).
fn hook_env(cfg: &InstanceConfig, built: &BuiltCommand) -> Vec<(String, String)> {
    let inst_dir: &Path = built.game_dir.parent().unwrap_or(&built.game_dir);
    vec![
        ("INST_NAME".into(), cfg.name.clone()),
        ("INST_ID".into(), cfg.id.to_string()),
        ("INST_DIR".into(), inst_dir.display().to_string()),
        ("INST_MC_DIR".into(), built.game_dir.display().to_string()),
        ("INST_JAVA".into(), built.program.display().to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use exm_core::model::account::SecretString;
    use exm_core::model::AccountId;

    #[test]
    fn substitutes_known_and_keeps_unknown_placeholders() {
        let mut vars = BTreeMap::new();
        vars.insert("a", "1".to_owned());
        assert_eq!(substitute("x${a}y${b}z", &vars), "x1y${b}z");
        assert_eq!(substitute("${a", &vars), "${a");
    }

    #[test]
    fn builds_modern_command_line() {
        let json = r#"{
            "id": "1.21.4",
            "mainClass": "net.minecraft.client.main.Main",
            "assetIndex": {"id": "19", "sha1": "00", "size": 1, "url": "u"},
            "libraries": [
                {"name": "com.google.guava:guava:32.1.2-jre"},
                {"name": "ca.weblite:java-objc-bridge:1.1", "rules": [{"action": "allow", "os": {"name": "osx"}}]}
            ],
            "arguments": {
                "game": ["--username", "${auth_player_name}", "--uuid", "${auth_uuid}",
                         {"rules": [{"action": "allow", "features": {"has_custom_resolution": true}}],
                          "value": ["--width", "${resolution_width}"]}],
                "jvm": ["-cp", "${classpath}"]
            }
        }"#;
        let details: VersionDetails = serde_json::from_str(json).unwrap();
        let cfg = InstanceConfig::new("Test");
        let session = AuthSession {
            account_id: AccountId::new(),
            username: "Steve".into(),
            player_uuid: uuid::Uuid::nil(),
            access_token: SecretString::new("0"),
            user_type: "legacy",
            xuid: None,
            extra_jvm_args: vec![],
        };
        let libs = LibraryStore::new(PathBuf::from("/data/libraries"));
        let plan = LaunchPlan {
            details: &details,
            config: &cfg,
            session: &session,
            java: PathBuf::from("/usr/bin/java"),
            java_major: 21,
            instance_dir: PathBuf::from("/data/instances/x"),
            libraries: &libs,
            assets_root: PathBuf::from("/data/assets"),
            assets_virtual_root: None,
            memory: MemorySettings::default(),
            quick_play: None,
            prefer_discrete_gpu: false,
            jvm_profile: JvmProfile::Vanilla,
            enable_wayland: false,
            wayland_glfw_path: None,
            enable_gamemode: false,
            enable_mangohud: false,
            mangohud_portable_lib: None,
            discord_presence: None,
        };

        let built = build_command(&plan).unwrap();
        let joined = built.args.join(" ");
        assert!(joined.starts_with("-Xms512M -Xmx4096M -Dlog4j2.formatMsgNoLookups=true -cp "));
        assert!(joined.contains("guava-32.1.2-jre.jar"));
        assert!(!cfg!(target_os = "linux") || !joined.contains("java-objc-bridge"));
        assert!(joined.contains("minecraft-1.21.4-client.jar net.minecraft.client.main.Main"));
        assert!(joined.contains("--username Steve"));
        assert!(joined.contains("--width 854"));
        assert_eq!(built.game_dir, PathBuf::from("/data/instances/x/minecraft"));
    }

    #[test]
    fn jvm_profile_picks_correct_flags_per_java_version() {
        let j25 = jvm_flags_for_profile(JvmProfile::Auto, 25, &[]);
        assert!(j25.iter().any(|f| f == "-XX:+UseZGC"));
        assert!(j25.iter().any(|f| f == "-XX:+UseCompactObjectHeaders"));
        assert!(!j25.iter().any(|f| f == "-XX:+ZGenerational"));

        let j21 = jvm_flags_for_profile(JvmProfile::Auto, 21, &[]);
        assert!(j21.iter().any(|f| f == "-XX:+UseZGC"));
        assert!(j21.iter().any(|f| f == "-XX:+ZGenerational"));

        let j17 = jvm_flags_for_profile(JvmProfile::Auto, 17, &[]);
        assert!(j17.iter().any(|f| f == "-XX:+UseG1GC"));

        // Якщо користувач уже задав власний GC, ми його не перебиваємо
        let custom = jvm_flags_for_profile(JvmProfile::Auto, 25, &["-XX:+UseSerialGC".into()]);
        assert!(custom.is_empty());
    }

    #[test]
    fn detects_minecraft_lan_port_from_logs() {
        assert_eq!(
            detect_lan_port("[12:34:56] [Render thread/INFO]: [System] [CHAT] Local game hosted on port 51234"),
            Some(51234)
        );
        assert_eq!(
            detect_lan_port("[Render thread/INFO]: Started serving on 49152"),
            Some(49152)
        );
        assert_eq!(
            detect_lan_port("[CHAT] Локальна гра на порту 38412"),
            Some(38412)
        );
        assert_eq!(
            detect_lan_port("[CHAT] Локальный сервер запущен на порту 41000."),
            Some(41000)
        );
        assert_eq!(detect_lan_port("[INFO]: Loaded 1200 recipes"), None);
    }
}
