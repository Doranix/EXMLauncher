//! Підготовка файлів клієнта (Meta, Java, Assets, Libraries, Loader) і запуск Minecraft.

use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

use exm_core::config::load_global_config;
use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::instance::InstanceManager;
use exm_core::model::{InstanceId, InstanceState, LoaderKind, TaskId, TaskOutcome, TaskStage};
use exm_net::net_job::{DownloadItem, NetJob, NetJobConfig};

use crate::launch::LaunchPlan;
use crate::meta::{MetaClient, RuleContext, VersionDetails};
use crate::store::{AssetIndex, AssetStore, LibraryStore};

use super::handlers::{emit_accounts, ensure_skin_server};
use super::RuntimeContext;

pub(super) struct PreparedInstance {
    details: VersionDetails,
    java_path: PathBuf,
    java_major: u32,
    assets_virtual_root: Option<PathBuf>,
}

/// Повний цикл підготовки інстансу:
/// 1. Mojang `<version>.json` + індекс асетів + ванільні бібліотеки/асети;
/// 2. Добір або автозавантаження Java (Adoptium Temurin);
/// 3. Встановлення/злиття мод-лоадера (Fabric / Quilt / NeoForge / Forge) і дозавантаження його бібліотек;
/// 4. Розпакування `natives/` та матеріалізація legacy/virtual assets.
pub(super) async fn prepare_instance_full(
    ctx: &RuntimeContext,
    instance_id: InstanceId,
) -> CoreResult<PreparedInstance> {
    let mgr = InstanceManager::new(ctx.paths.instances_dir());
    let cfg = mgr.load(instance_id).await?;
    let components = mgr.load_components(instance_id).await?;
    let mc_version = components
        .minecraft_version()
        .ok_or_else(|| {
            CoreError::InvalidManifest("інстанс не має компонента net.minecraft".into())
        })?
        .to_owned();
    let loader = components
        .loader()
        .map(|(k, v)| (k, v.to_owned()));

    let task_id = TaskId::new();
    let cancel = ctx.tasks.register_for_instance(task_id, Some(instance_id));

    ctx.sink
        .emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Підготовка «{}» (MC {mc_version})", cfg.name),
            instance_id: Some(instance_id),
        })
        .await;
    ctx.sink
        .emit(CoreEvent::InstanceStateChanged {
            instance_id,
            state: InstanceState::Preparing { task_id },
        })
        .await;

    let result = prepare_instance_inner(
        ctx,
        &mgr,
        instance_id,
        &cfg,
        &mc_version,
        loader,
        task_id,
        cancel,
    )
    .await;

    ctx.tasks.unregister(task_id);
    ctx.sink
        .emit(CoreEvent::InstanceStateChanged {
            instance_id,
            state: InstanceState::Idle,
        })
        .await;

    match &result {
        Ok(_) => {
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Succeeded,
                })
                .await;
        }
        Err(CoreError::Cancelled) => {
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Cancelled,
                })
                .await;
        }
        Err(err) => {
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Failed {
                        message: err.to_string(),
                    },
                })
                .await;
        }
    }

    result
}

#[allow(clippy::too_many_arguments)]
async fn prepare_instance_inner(
    ctx: &RuntimeContext,
    mgr: &InstanceManager,
    instance_id: InstanceId,
    cfg: &exm_core::model::InstanceConfig,
    mc_version: &str,
    loader: Option<(LoaderKind, String)>,
    task_id: TaskId,
    cancel: CancellationToken,
) -> CoreResult<PreparedInstance> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let global = load_global_config(&ctx.paths.config_file())
        .await
        .unwrap_or_default();
    let max_conc = if global.low_spec_mode {
        global.max_concurrent_downloads.clamp(1, 6)
    } else {
        global.max_concurrent_downloads.clamp(1, 32)
    };
    let net_cfg = NetJobConfig {
        max_concurrency: max_conc,
        ..NetJobConfig::default()
    };

    ctx.sink
        .emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::ResolvingMetadata,
            bytes_done: 0,
            bytes_total: None,
        })
        .await;

    let meta = MetaClient::new(ctx.http.clone(), ctx.paths.meta_dir());
    let base_details = tokio::select! {
        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
        res = meta.fetch_version_by_id(mc_version) => res?,
    };

    let lib_store = LibraryStore::new(ctx.paths.libraries_dir());
    let asset_store = AssetStore::new(ctx.paths.assets_dir());
    lib_store.verify().await?;
    asset_store.verify().await?;

    // 1. Визначаємо/докачуємо потрібну Java (потрібна й для Forge/NeoForge процесорів).
    let required_java = base_details
        .java_version
        .as_ref()
        .map_or(8, |j| j.major_version);
    let (java_path, java_major) = resolve_java_for_instance(
        ctx,
        cfg,
        required_java,
        task_id,
        cancel.clone(),
    )
    .await?;

    // 2. Індекс асетів.
    let asset_index_path = asset_store.index_path(&base_details.asset_index.id)?;
    let index_valid =
        crate::store::verify_sha1_file(&asset_index_path, &base_details.asset_index.sha1).await?;
    if !index_valid {
        NetJob::with_config(
            vec![DownloadItem {
                url: base_details.asset_index.url.clone(),
                dest: asset_index_path,
                sha1: Some(base_details.asset_index.sha1.clone()),
                sha256: None,
                size: Some(base_details.asset_index.size),
            }],
            net_cfg.clone(),
        )
        .execute_with_progress(
            &ctx.http,
            task_id,
            TaskStage::ResolvingMetadata,
            Some(&ctx.sink),
            cancel.clone(),
        )
        .await?;
    }

    let asset_index: AssetIndex = asset_store.load_index(&base_details.asset_index.id).await?;

    // 3. Якщо вибрано мод-лоадер — спершу переконуємось, що client.jar існує (потрібен Forge/NeoForge).
    let rule_ctx = RuleContext::current();
    let details = if let Some((kind, ver)) = loader
        && kind != LoaderKind::Vanilla
    {
        if matches!(kind, LoaderKind::Forge | LoaderKind::NeoForge)
            && let Some(client) = &base_details.downloads.client
        {
            let client_dest = lib_store.client_jar_path(&base_details.id)?;
            if !crate::store::verify_sha1_file(&client_dest, &client.sha1).await? {
                NetJob::with_config(
                    vec![DownloadItem {
                        url: client.url.clone(),
                        dest: client_dest,
                        sha1: Some(client.sha1.clone()),
                        sha256: None,
                        size: Some(client.size),
                    }],
                    net_cfg.clone(),
                )
                .execute_with_progress(
                    &ctx.http,
                    task_id,
                    TaskStage::Downloading,
                    Some(&ctx.sink),
                    cancel.clone(),
                )
                .await?;
            }
        }
        Box::pin(crate::loaders::resolve_and_install_loader(
            &ctx.http,
            &ctx.paths.meta_dir(),
            &lib_store,
            Some(&java_path),
            base_details,
            kind,
            &ver,
            task_id,
            Some(&ctx.sink),
            cancel.clone(),
        ))
        .await?
    } else {
        base_details
    };

    ctx.sink
        .emit(CoreEvent::TaskProgress {
            task_id,
            stage: TaskStage::Verifying,
            bytes_done: 0,
            bytes_total: None,
        })
        .await;

    let mut items = lib_store
        .missing_version_downloads(&details, &rule_ctx)
        .await?;
    let missing_assets = asset_store.missing_object_downloads(&asset_index).await?;
    items.extend(missing_assets);

    if !items.is_empty() {
        NetJob::with_config(items, net_cfg)
            .execute_with_progress(
                &ctx.http,
                task_id,
                TaskStage::Downloading,
                Some(&ctx.sink),
                cancel,
            )
            .await?;
    }

    // 4. Розпаковуємо native-бібліотеки у `instances/<id>/natives/`.
    let inst_dir = mgr.instance_dir(instance_id);
    let natives_dir = inst_dir.join("natives");
    let _ = crate::launch::extract_natives(&details, &rule_ctx, &lib_store, &natives_dir).await?;

    // 5. Матеріалізуємо legacy/virtual асети, якщо індекс цього вимагає.
    let assets_virtual_root = if asset_index.is_virtual {
        Some(
            asset_store
                .materialize_legacy_assets(&details.asset_index.id, &asset_index, None)
                .await?,
        )
    } else if asset_index.map_to_resources {
        let res_dir = inst_dir.join(&cfg.game_dir_name).join("resources");
        Some(
            asset_store
                .materialize_legacy_assets(&details.asset_index.id, &asset_index, Some(&res_dir))
                .await?,
        )
    } else {
        None
    };

    Ok(PreparedInstance {
        details,
        java_path,
        java_major,
        assets_virtual_root,
    })
}

async fn resolve_java_for_instance(
    ctx: &RuntimeContext,
    cfg: &exm_core::model::InstanceConfig,
    required_major: u32,
    task_id: TaskId,
    cancel: CancellationToken,
) -> CoreResult<(PathBuf, u32)> {
    if let Some(custom_path) = &cfg.java.path {
        let major = crate::java::probe_java(custom_path)
            .await
            .map(|j| j.major_version)
            .unwrap_or(required_major);
        return Ok((custom_path.clone(), major));
    }

    let global = load_global_config(&ctx.paths.config_file())
        .await
        .unwrap_or_default();
    let installs = crate::java::discover_installations_with_custom(
        &ctx.paths.java_dir(),
        &global.custom_java_paths,
    )
    .await?;
    if let Some(found) = crate::java::select_for_major(&installs, required_major) {
        return Ok((found.path.clone(), found.major_version));
    }

    if cfg.java.auto_provision {
        let provisioned = Box::pin(crate::java::provision_java(
            &ctx.http,
            required_major,
            &ctx.paths.java_dir(),
            task_id,
            Some(&ctx.sink),
            cancel,
        ))
        .await?;
        let updated = crate::java::discover_installations_with_custom(
            &ctx.paths.java_dir(),
            &global.custom_java_paths,
        )
        .await?;
        ctx.sink
            .emit(CoreEvent::JavaListed {
                installations: updated,
            })
            .await;
        return Ok((provisioned.path, provisioned.major_version));
    }

    Err(CoreError::JavaNotFound(required_major.to_string()))
}


pub(super) async fn launch_instance(
    ctx: &RuntimeContext,
    id: InstanceId,
    account_id: Option<exm_core::model::AccountId>,
    quick_play: Option<exm_core::contract::QuickPlay>,
) -> CoreResult<()> {
    if ctx.launcher.is_running(id) {
        return Err(CoreError::LaunchFailed("цей інстанс уже запущений".into()));
    }

    let global = load_global_config(&ctx.paths.config_file())
        .await
        .unwrap_or_default();

    // Сесію перевіряємо до завантажень.
    let mut session = ctx
        .auth
        .prepare_session(account_id, &ctx.http, None)
        .await?;
    emit_accounts(ctx).await?;

    let mgr = InstanceManager::new(ctx.paths.instances_dir());
    let cfg = mgr.load(id).await?;
    let comps = mgr.load_components(id).await.unwrap_or_default();
    let installed_mods = mgr.list_mods(id).await.unwrap_or_default();
    let active_mods = installed_mods.iter().filter(|m| m.enabled).count();
    let has_hd_skin_mod = installed_mods.iter().any(|m| {
        if !m.enabled {
            return false;
        }
        let n = m.file_name.to_ascii_lowercase();
        let dn = m.display_name.to_ascii_lowercase();
        n.contains("customskinloader")
            || dn.contains("customskinloader")
            || n.contains("moreplayermodels")
    });

    // Вбудований HD-агент: пасивно розблоковує HD-скіни (до 512×512) у ванільному клієнті без сторонніх модів.
    let mut hd_agent_active = false;
    let hd_agent_jar = if global.enable_hd_skins {
        match crate::skins::ensure_hdskins_agent_jar(&ctx.paths.hdskins_agent_jar()).await {
            Ok(path) => {
                hd_agent_active = true;
                Some(path)
            }
            Err(_) => None,
        }
    } else {
        None
    };

    let allow_hd_skins = has_hd_skin_mod || hd_agent_active;

    // Для офлайн-акаунтів піднімаємо вбудований локальний Yggdrasil-сервер скінів + проксі інших лаунчерів!
    let mut skin_proxy_info: Option<(String, bool, bool)> = None;
    if session.extra_jvm_args.is_empty()
        && let Ok(srv) = ensure_skin_server(ctx).await
    {
        let accounts = ctx.auth.list_accounts().await.unwrap_or_default();
        srv.sync_accounts(&accounts).await;
        // Перевизначення скіна/плаща для конкретної збірки (#20).
        if cfg.skin_override_id.is_some() || cfg.cape_override_id.is_some() {
            let wardrobe = crate::skins::WardrobeManager::new(ctx.paths.clone())
                .load()
                .await
                .unwrap_or_default();
            let skin_model_override = cfg.skin_override_id.as_deref().and_then(|sid| {
                wardrobe
                    .skins
                    .iter()
                    .find(|s| s.id == sid)
                    .map(|s| s.model)
            });
            srv.set_instance_override(
                session.player_uuid,
                cfg.skin_override_id.clone(),
                skin_model_override,
                cfg.cape_override_id.clone(),
            )
            .await;
        } else {
            srv.clear_instance_override().await;
        }
        srv.set_allow_hd(allow_hd_skins).await;
        if let Ok(jar_path) = ctx.auth.ensure_authlib_jar(&ctx.http).await {
            let api_url = srv.api_root_url();
            let prefetched = srv.prefetched_metadata_b64();
            session
                .extra_jvm_args
                .push(format!("-javaagent:{}={api_url}", jar_path.display()));
            session
                .extra_jvm_args
                .push("-Dauthlibinjector.side=client".into());
            session
                .extra_jvm_args
                .push(format!("-Dauthlibinjector.yggdrasil.prefetched={prefetched}"));
            skin_proxy_info = Some((api_url, allow_hd_skins, hd_agent_active));
        }
    }

    if let Some(hd_jar_path) = hd_agent_jar {
        session
            .extra_jvm_args
            .push(format!("-javaagent:{}", hd_jar_path.display()));
    }

    // Анти-телеметрія та вимкнення зайвого лог-файлу authlib-injector (для офлайн і Ely.by).
    if global.disable_telemetry
        && session
            .extra_jvm_args
            .iter()
            .any(|a| a.contains("authlib-injector"))
    {
        session
            .extra_jvm_args
            .push("-Dauthlibinjector.mojangAntiFeatures=disabled".into());
        session
            .extra_jvm_args
            .push("-Dauthlibinjector.noLogFile=true".into());
    }

    let prepared = prepare_instance_full(ctx, id).await?;

    let loader_label = comps
        .loader()
        .map(|(k, v)| format!("{} {v}", k.display_name()))
        .unwrap_or_else(|| "Vanilla".into());
    let libraries = LibraryStore::new(ctx.paths.libraries_dir());
    let instance_dir = mgr.instance_dir(id);
    let game_dir = instance_dir.join(&cfg.game_dir_name);

    // Базовий пресет options.txt для нових збірок (ніколи не перезаписує існуючий файл).
    let _ = crate::tools::apply_default_game_options(
        &game_dir,
        crate::tools::DefaultGameOptions {
            ukrainian_lang: global.preset_ukrainian_lang,
            disable_auto_jump: global.preset_disable_auto_jump,
            mute_music: global.preset_mute_music,
        },
    )
    .await;

    // Передпольотний радар конфліктів клавіш (#24): не блокує async/UI потік та не блокує запуск.
    let keybind_dir = game_dir.clone();
    let keybind_report =
        tokio::task::spawn_blocking(move || exm_core::keybinds::scan_game_dir(&keybind_dir))
            .await
            .unwrap_or_default();
    let keybind_warn = format_keybind_conflict_summary(&keybind_report);

    let sys_tools = crate::tools::detect_system_tools(&ctx.paths.tools_dir()).await;
    let discord_presence = if global.enable_discord_rpc {
        Some(crate::discord_rpc::DiscordPresenceInfo {
            instance_name: cfg.name.clone(),
            mc_version: prepared.details.id.clone(),
            loader_label: loader_label.clone(),
        })
    } else {
        None
    };

    let (effective_memory, auto_ram_note) = if let Some(manual) = cfg.memory {
        (manual, None)
    } else if global.auto_ram_enabled {
        let sys_ram = crate::tools::detect_system_ram_mib();
        let rec = crate::tools::recommend_ram_for_instance(
            sys_ram,
            comps.minecraft_version(),
            comps.loader().map(|(k, _)| k),
            &installed_mods,
        );
        (
            exm_core::model::MemorySettings {
                min_mib: rec.min_mib,
                max_mib: rec.max_mib,
            },
            Some(rec.summary),
        )
    } else {
        (global.default_memory, None)
    };

    // Передпольотний контроль вільної ОЗП (#23): захист від OOM-кілера при нестачі вільної пам'яті.
    let (effective_memory, avail_ram_warn) =
        if let Some(avail_mib) = crate::tools::detect_available_ram_mib() {
            crate::tools::clamp_memory_to_available(effective_memory, avail_mib)
        } else {
            (effective_memory, None)
        };

    // Автоматичний інкрементальний бекап світів перед запуском (#10).
    let backup_root = ctx.paths.data_dir.join("backups").join(id.to_string());
    let saves_dir = game_dir.join("saves");
    if saves_dir.is_dir() {
        const AUTO_BACKUP_KEEP_LAST: usize = 5;
        let summary = backup_worlds_before_launch(&backup_root, &saves_dir, AUTO_BACKUP_KEEP_LAST).await;
        if summary.world_count > 0 {
            let new_mb = summary.new_blob_bytes as f64 / (1024.0 * 1024.0);
            let total_mb = summary.total_bytes as f64 / (1024.0 * 1024.0);
            crate::launch::log(
                &ctx.sink,
                id,
                exm_core::model::LogLevel::Info,
                format!(
                    "[EXMLauncher] Автобекап світів ({} шт.): +{new_mb:.1} МБ нових блобів (всього {total_mb:.1} МБ)",
                    summary.world_count
                ),
            )
            .await;
        }
        for warn in summary.warnings {
            crate::launch::log(
                &ctx.sink,
                id,
                exm_core::model::LogLevel::Warn,
                format!("[EXMLauncher] {warn}"),
            )
            .await;
        }
    }

    let plan = LaunchPlan {
        details: &prepared.details,
        config: &cfg,
        session: &session,
        java: prepared.java_path,
        java_major: prepared.java_major,
        instance_dir,
        libraries: &libraries,
        assets_root: ctx.paths.assets_dir(),
        assets_virtual_root: prepared.assets_virtual_root,
        memory: effective_memory,
        quick_play,
        prefer_discrete_gpu: global.prefer_discrete_gpu,
        jvm_profile: global.jvm_profile,
        enable_wayland: global.enable_wayland,
        wayland_glfw_path: sys_tools.wayland_glfw_path,
        enable_gamemode: global.enable_gamemode,
        enable_mangohud: global.enable_mangohud,
        mangohud_portable_lib: sys_tools.mangohud_portable_lib,
        discord_presence,
    };
    let built = crate::launch::build_command(&plan)?;

    if let Some(ref note) = auto_ram_note {
        crate::launch::log(
            &ctx.sink,
            id,
            exm_core::model::LogLevel::Info,
            format!("[EXMLauncher] {note}"),
        )
        .await;
    }

    if let Some(ref warn) = avail_ram_warn {
        crate::launch::log(
            &ctx.sink,
            id,
            exm_core::model::LogLevel::Warn,
            format!("[EXMLauncher] {warn}"),
        )
        .await;
    }

    if let Some(ref kb_warn) = keybind_warn {
        crate::launch::log(
            &ctx.sink,
            id,
            exm_core::model::LogLevel::Warn,
            format!("[EXMLauncher] {kb_warn}"),
        )
        .await;
    }

    if let Some((ref url, hd, by_agent)) = skin_proxy_info {
        let mode_label = if hd && by_agent {
            "HD оригінал (вбудована підтримка EXMLauncher)"
        } else if hd {
            "HD оригінал"
        } else {
            "64×64 сумісний із ванільним клієнтом"
        };
        crate::launch::log(
            &ctx.sink,
            id,
            exm_core::model::LogLevel::Info,
            format!("[EXMLauncher] Сервер скінів активний ({url} · режим: {mode_label})"),
        )
        .await;
    }

    crate::launch::log(
        &ctx.sink,
        id,
        exm_core::model::LogLevel::Info,
        format!(
            "[EXMLauncher] Запуск «{}» ({}, {}, Java {}) від імені {}",
            cfg.name, prepared.details.id, loader_label, prepared.java_major, session.username
        ),
    )
    .await;
    crate::launch::log(
        &ctx.sink,
        id,
        exm_core::model::LogLevel::Info,
        format!(
            "[EXMLauncher] mainClass: {} · gameDir: {} · активних модів у mods/: {}",
            prepared.details.main_class,
            built.game_dir.display(),
            active_mods
        ),
    )
    .await;
    if comps.loader().is_none() && active_mods > 0 {
        crate::launch::log(
            &ctx.sink,
            id,
            exm_core::model::LogLevel::Warn,
            format!(
                "[EXMLauncher] Увага: інстанс налаштовано як Vanilla, тому {active_mods} мод(ів) у mods/ не будуть завантажені. Оберіть Fabric/NeoForge/Forge у вкладці «Версія»."
            ),
        )
        .await;
    }
    crate::launch::log(
        &ctx.sink,
        id,
        exm_core::model::LogLevel::Debug,
        built.display_masked(session.access_token.expose()),
    )
    .await;

    ctx.launcher
        .spawn(
            id,
            built,
            cfg,
            mgr,
            ctx.sink.clone(),
            ctx.services.social_net.clone(),
        )
        .await
        .map(|_| ())
}

#[derive(Debug, Default)]
struct AutoBackupSummary {
    world_count: usize,
    total_bytes: u64,
    new_blob_bytes: u64,
    warnings: Vec<String>,
}

/// Створює інкрементальний снепшот кожного реального світу (директорія з `level.dat`)
/// та виконує ротацію старих знімків до `keep_last`. Помилки бекапу ніколи не блокують запуск.
async fn backup_worlds_before_launch(
    backup_root: &std::path::Path,
    saves_dir: &std::path::Path,
    keep_last: usize,
) -> AutoBackupSummary {
    let mut summary = AutoBackupSummary::default();
    let Ok(mut rd) = tokio::fs::read_dir(saves_dir).await else {
        return summary;
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let world_dir = entry.path();
        if !world_dir.is_dir() || !world_dir.join("level.dat").is_file() {
            continue;
        }
        let world_name = entry.file_name().to_string_lossy().into_owned();
        match exm_core::backup::create_snapshot(
            backup_root,
            &world_dir,
            &world_name,
            Some("auto-pre-launch".into()),
        )
        .await
        {
            Ok(snap) => {
                summary.world_count += 1;
                summary.total_bytes = summary.total_bytes.saturating_add(snap.total_bytes);
                summary.new_blob_bytes = summary.new_blob_bytes.saturating_add(snap.new_blob_bytes);
                if let Err(err) =
                    exm_core::backup::rotate_snapshots(backup_root, &world_name, keep_last).await
                {
                    summary.warnings.push(format!(
                        "Не вдалося ротувати бекапи світу «{world_name}»: {err}"
                    ));
                }
            }
            Err(err) => {
                summary.warnings.push(format!(
                    "Автобекап світу «{world_name}» пропущено: {err}"
                ));
            }
        }
    }
    summary
}

/// Формує стислий рядок попередження про конфлікти клавіш для логу запуску (#24).
fn format_keybind_conflict_summary(report: &exm_core::keybinds::KeybindReport) -> Option<String> {
    if !report.has_conflicts() {
        return None;
    }
    let total = report.conflicts.len();
    let preview: Vec<String> = report
        .conflicts
        .iter()
        .take(3)
        .map(|c| format!("{} ({} дії)", c.display_key, c.entries.len()))
        .collect();
    let suffix = if total > 3 {
        format!(" (+ ще {})", total - 3)
    } else {
        String::new()
    };
    Some(format!(
        "Конфлікти клавіш в options.txt ({total}): {}{suffix}",
        preview.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn pre_launch_backup_deduplicates_and_rotates_worlds() {
        let tmp = std::env::temp_dir().join(format!("exm_rt_bk_{}", Uuid::new_v4()));
        let backup_root = tmp.join("backups");
        let saves_dir = tmp.join("saves");
        let world_dir = saves_dir.join("MyWorld");
        let junk_dir = saves_dir.join("NotAWorld");
        tokio::fs::create_dir_all(&world_dir).await.unwrap();
        tokio::fs::create_dir_all(&junk_dir).await.unwrap();
        tokio::fs::write(world_dir.join("level.dat"), b"world-header-bytes").await.unwrap();
        tokio::fs::write(junk_dir.join("readme.txt"), b"ignored").await.unwrap();

        let s1 = backup_worlds_before_launch(&backup_root, &saves_dir, 2).await;
        assert_eq!(s1.world_count, 1);
        assert!(s1.warnings.is_empty());
        assert!(s1.new_blob_bytes > 0);

        // Повторний запуск на незміненому світі — 0 нових блобів (дедуплікація).
        let s2 = backup_worlds_before_launch(&backup_root, &saves_dir, 2).await;
        assert_eq!(s2.world_count, 1);
        assert_eq!(s2.new_blob_bytes, 0);

        // Третій запуск — ротація залишає лише 2 останні снепшоти.
        let _ = backup_worlds_before_launch(&backup_root, &saves_dir, 2).await;
        let snaps = exm_core::backup::list_snapshots(&backup_root, Some("MyWorld"))
            .await
            .unwrap();
        assert_eq!(snaps.len(), 2);

        let _ = tokio::fs::remove_dir_all(&tmp).await;
    }

    #[test]
    fn keybind_conflict_summary_formats_top_conflicts() {
        let empty = exm_core::keybinds::scan_options_txt_str("key_key.jump:key.keyboard.space\n");
        assert!(format_keybind_conflict_summary(&empty).is_none());

        let report = exm_core::keybinds::scan_options_txt_str(
            "key_key.mod_a:key.keyboard.r\nkey_key.mod_b:key.keyboard.r\nkey_key.mod_c:key.keyboard.r\n",
        );
        let msg = format_keybind_conflict_summary(&report).expect("should warn");
        assert!(msg.contains("R"));
        assert!(msg.contains("3"));
    }
}

