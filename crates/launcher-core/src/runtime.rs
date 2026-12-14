//! Актор ядра: приймає [`CoreCommand`], емітить [`CoreEvent`], керує підготовкою,
//! лоадерами, Java, акаунтами, `download-interceptor` та ізолює паніки заглушок.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::CORE_VERSION;
use crate::auth::AuthService;
use crate::config::{load_global_config, save_global_config};
use crate::contract::{CONTRACT_VERSION, CoreCommand, CoreEvent};
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::instance::InstanceManager;
use crate::launch::{LaunchPlan, LaunchService};
use crate::meta::{MetaClient, RuleContext, VersionDetails};
use crate::model::{
    ArtifactDestination, InstanceId, InstanceState, LoaderKind, TaskId, TaskOutcome, TaskStage,
};
use crate::net_job::{DownloadItem, NetJob, NetJobConfig, build_http_client};
use crate::paths::AppPaths;
use crate::ports::{ModPlatformPort, ModSyncPort, ServerPort, SocialNetPort};
use crate::store::{AssetIndex, AssetStore, LibraryStore};
use crate::task::TaskRegistry;

/// Канал публікації подій із ядра в UI.
#[derive(Debug, Clone)]
pub struct EventSink {
    tx: mpsc::Sender<CoreEvent>,
}

impl EventSink {
    pub fn new(tx: mpsc::Sender<CoreEvent>) -> Self {
        Self { tx }
    }

    pub async fn emit(&self, event: CoreEvent) {
        let _ = self.tx.send(event).await;
    }

    pub fn try_emit(&self, event: CoreEvent) {
        let _ = self.tx.try_send(event);
    }
}

/// Зовнішні підсистеми, підключені до ядра через порти.
#[derive(Default, Clone)]
pub struct CoreServices {
    pub mod_platform: Option<Arc<dyn ModPlatformPort>>,
    pub mod_sync: Option<Arc<dyn ModSyncPort>>,
    pub social_net: Option<Arc<dyn SocialNetPort>>,
    pub servers: Option<Arc<dyn ServerPort>>,
}

/// Клієнтський хендл для неблокуючої відправки команд у ядро (використовується UI).
#[derive(Debug, Clone)]
pub struct CoreHandle {
    cmd_tx: mpsc::UnboundedSender<CoreCommand>,
}

impl CoreHandle {
    /// Неблокуюча відправка команди в актор ядра.
    pub fn send(&self, cmd: CoreCommand) -> CoreResult<()> {
        self.cmd_tx
            .send(cmd)
            .map_err(|_| CoreError::Internal("канал команд ядра закритий".into()))
    }
}

/// Спільний контекст рантайму для виконання команд.
#[derive(Clone)]
struct RuntimeContext {
    paths: AppPaths,
    services: CoreServices,
    sink: EventSink,
    http: reqwest::Client,
    tasks: TaskRegistry,
    auth: AuthService,
    launcher: LaunchService,
    provisioning_java: Arc<Mutex<HashSet<u32>>>,
    skin_server: Arc<Mutex<Option<crate::skins::LocalSkinServer>>>,
}

/// Точка запуску рантайму ядра.
pub struct CoreBootstrap;

impl CoreBootstrap {
    /// Запускає актор ядра на поточному Tokio-рантаймі та повертає хендл команд і потік подій.
    pub fn start(
        data_dir: Option<PathBuf>,
        services: CoreServices,
    ) -> CoreResult<(CoreHandle, mpsc::Receiver<CoreEvent>)> {
        let paths = match data_dir {
            Some(dir) => AppPaths::from_root(dir),
            None => AppPaths::discover()?,
        };
        let http = build_http_client(Duration::from_secs(15))?;
        let tasks = TaskRegistry::new();

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<CoreCommand>();
        let (event_tx, event_rx) = mpsc::channel::<CoreEvent>(256);
        let sink = EventSink::new(event_tx);

        let ctx = RuntimeContext {
            services,
            sink,
            auth: AuthService::new(
                paths.accounts_file(),
                paths.secrets_fallback_file(),
                paths.authlib_injector_jar(),
            ),
            launcher: LaunchService::new(),
            provisioning_java: Arc::new(Mutex::new(HashSet::new())),
            skin_server: Arc::new(Mutex::new(None)),
            paths,
            http,
            tasks,
        };

        tokio::spawn(async move {
            if let Err(err) = ctx.paths.ensure_layout().await {
                tracing::warn!(%err, data_dir = ?ctx.paths.data_dir, "не вдалося ініціалізувати структуру каталогів");
                ctx.sink.emit(CoreEvent::from_error(&err)).await;
            }

            // Завантажуємо глобальний конфіг і передаємо налаштування у `mod_platform` + `download-interceptor`.
            let global_cfg = load_global_config(&ctx.paths.config_file())
                .await
                .unwrap_or_default();
            let effective_cf = global_cfg.effective_curseforge_api_key();
            if let Some(mp) = &ctx.services.mod_platform {
                let _ = mp
                    .configure(
                        effective_cf.clone(),
                        global_cfg.watched_dirs.clone(),
                        global_cfg.interceptor_enabled,
                    )
                    .await;
                let _ = mp.attach_sink(ctx.sink.clone()).await;
                let _ = mp.attach_tasks(ctx.tasks.clone()).await;
            }
            if let Some(ms) = &ctx.services.mod_sync {
                let _ = ms.attach_sink(ctx.sink.clone()).await;
            }
            if let Some(sn) = &ctx.services.social_net {
                let _ = sn.attach_sink(ctx.sink.clone()).await;
            }
            if let Some(srv) = &ctx.services.servers {
                let _ = srv.attach_sink(ctx.sink.clone()).await;
            }

            ctx.sink
                .emit(CoreEvent::CoreReady {
                    contract_version: CONTRACT_VERSION,
                    core_version: CORE_VERSION.to_owned(),
                    data_dir: ctx.paths.data_dir.clone(),
                })
                .await;
            ctx.sink
                .emit(CoreEvent::IntegrationStatus {
                    msa_configured: false,
                    curseforge_configured: effective_cf.is_some(),
                })
                .await;
            ctx.sink
                .emit(CoreEvent::GlobalConfigLoaded {
                    config: Box::new(global_cfg),
                })
                .await;

            while let Some(cmd) = cmd_rx.recv().await {
                if matches!(cmd, CoreCommand::Shutdown) {
                    tracing::info!("launcher-core: отримано Shutdown");
                    ctx.tasks.cancel_all();
                    ctx.launcher.kill_all();
                    break;
                }

                if let CoreCommand::CancelTask { task_id } = cmd {
                    let _ = ctx.tasks.cancel(task_id);
                    ctx.sink
                        .emit(CoreEvent::TaskFinished {
                            task_id,
                            outcome: TaskOutcome::Cancelled,
                        })
                        .await;
                    continue;
                }

                let cmd_name = cmd.name();
                let task_ctx = ctx.clone();

                tokio::spawn(async move {
                    let sink = task_ctx.sink.clone();
                    let handle = tokio::spawn(Box::pin(dispatch_command(cmd, task_ctx)));

                    match handle.await {
                        Ok(Ok(())) => {}
                        Ok(Err(CoreError::Cancelled)) => {}
                        Ok(Err(err)) => {
                            sink.emit(CoreEvent::from_error(&err)).await;
                        }
                        Err(join_err) if join_err.is_panic() => {
                            tracing::warn!(command = cmd_name, "команда влучила в заглушку todo!()");
                            sink.emit(CoreEvent::ErrorOccurred {
                                code: ErrorCode::NotImplemented,
                                message: format!("команда `{cmd_name}` ще не реалізована"),
                                recoverable_hint: None,
                            })
                            .await;
                        }
                        Err(join_err) => {
                            sink.emit(CoreEvent::ErrorOccurred {
                                code: ErrorCode::Internal,
                                message: format!("збій задачі `{cmd_name}`: {join_err}"),
                                recoverable_hint: None,
                            })
                            .await;
                        }
                    }
                });
            }
        });

        Ok((CoreHandle { cmd_tx }, event_rx))
    }
}

async fn emit_instances(ctx: &RuntimeContext) -> CoreResult<()> {
    let mgr = InstanceManager::new(ctx.paths.instances_dir());
    let mut instances = mgr.list().await?;
    let running = ctx.launcher.running_ids();
    for inst in &mut instances {
        if running.contains(&inst.id) {
            inst.state = InstanceState::Running { pid: 0 };
        }
    }
    ctx.sink
        .emit(CoreEvent::InstancesListed { instances })
        .await;
    Ok(())
}

async fn emit_instance_detail(ctx: &RuntimeContext, id: InstanceId) -> CoreResult<()> {
    let mgr = InstanceManager::new(ctx.paths.instances_dir());
    let cfg = mgr.load(id).await?;
    let components = mgr.load_components(id).await?;
    let mods = mgr
        .list_mods_with_cache(id, Some(&ctx.paths.cache_dir()))
        .await?;
    let assets = mgr
        .list_assets_with_cache(id, Some(&ctx.paths.cache_dir()))
        .await
        .unwrap_or_default();
    ctx.sink
        .emit(CoreEvent::InstanceDetailLoaded {
            config: Box::new(cfg),
            components,
            mods,
            assets,
        })
        .await;
    Ok(())
}

async fn dispatch_command(cmd: CoreCommand, ctx: RuntimeContext) -> CoreResult<()> {
    match cmd {
        CoreCommand::GetGlobalConfig => {
            let cfg = load_global_config(&ctx.paths.config_file()).await?;
            ctx.sink
                .emit(CoreEvent::GlobalConfigLoaded {
                    config: Box::new(cfg),
                })
                .await;
            Ok(())
        }
        CoreCommand::UpdateGlobalConfig { config } => {
            save_global_config(&ctx.paths.config_file(), &config).await?;
            let effective_cf = config.effective_curseforge_api_key();
            if let Some(mp) = &ctx.services.mod_platform {
                let _ = mp
                    .configure(
                        effective_cf,
                        config.watched_dirs.clone(),
                        config.interceptor_enabled,
                    )
                    .await;
            }
            ctx.sink
                .emit(CoreEvent::GlobalConfigLoaded { config })
                .await;
            Ok(())
        }
        CoreCommand::FetchVersions { force_refresh } => {
            let meta = MetaClient::new(ctx.http.clone(), ctx.paths.meta_dir());
            let manifest = meta.fetch_manifest(force_refresh).await?;
            ctx.sink
                .emit(CoreEvent::VersionsListed {
                    versions: manifest.versions,
                    latest_release: manifest.latest.release,
                    latest_snapshot: manifest.latest.snapshot,
                })
                .await;
            Ok(())
        }
        CoreCommand::FetchLoaderVersions {
            loader,
            minecraft_version,
        } => {
            let versions =
                crate::loaders::list_loader_versions(&ctx.http, loader, &minecraft_version).await?;
            ctx.sink
                .emit(CoreEvent::LoaderVersionsListed {
                    loader,
                    minecraft_version,
                    versions,
                })
                .await;
            Ok(())
        }
        CoreCommand::RefreshInstances => emit_instances(&ctx).await,
        CoreCommand::GetInstanceDetail { id } => emit_instance_detail(&ctx, id).await,
        CoreCommand::CreateInstance { request } => {
            let mgr = InstanceManager::new(ctx.paths.instances_dir());
            let cfg = mgr.create(request).await?;
            emit_instances(&ctx).await?;
            Box::pin(prepare_instance_full(&ctx, cfg.id))
                .await
                .map(|_| ())
        }
        CoreCommand::DetectJava => {
            let global = load_global_config(&ctx.paths.config_file())
                .await
                .unwrap_or_default();
            let installations = crate::java::discover_installations_with_custom(
                &ctx.paths.java_dir(),
                &global.custom_java_paths,
            )
            .await?;
            ctx.sink.emit(CoreEvent::JavaListed { installations }).await;
            Ok(())
        }
        CoreCommand::FetchAvailableJavaReleases => {
            let releases = crate::java::fetch_available_releases(&ctx.http)
                .await
                .unwrap_or_default();
            ctx.sink
                .emit(CoreEvent::AvailableJavaReleasesLoaded { releases })
                .await;
            Ok(())
        }
        CoreCommand::RemoveJava { path } => {
            let mut global = load_global_config(&ctx.paths.config_file())
                .await
                .unwrap_or_default();
            let canon_target = tokio::fs::canonicalize(&path)
                .await
                .unwrap_or_else(|_| path.clone());
            let managed_root = tokio::fs::canonicalize(&ctx.paths.java_dir())
                .await
                .unwrap_or_else(|_| ctx.paths.java_dir());

            if canon_target.starts_with(&managed_root) {
                crate::java::remove_managed_java(&ctx.paths.java_dir(), &canon_target).await?;
            } else {
                let before = global.custom_java_paths.len();
                global.custom_java_paths.retain(|p| {
                    let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                    c != canon_target && p != &path
                });
                if global.custom_java_paths.len() == before {
                    return Err(CoreError::InvalidConfig(
                        "системні версії Java не можна видалити через лаунчер".into(),
                    ));
                }
                save_global_config(&ctx.paths.config_file(), &global).await?;
                ctx.sink
                    .emit(CoreEvent::GlobalConfigLoaded {
                        config: Box::new(global.clone()),
                    })
                    .await;
            }

            let installations = crate::java::discover_installations_with_custom(
                &ctx.paths.java_dir(),
                &global.custom_java_paths,
            )
            .await?;
            ctx.sink.emit(CoreEvent::JavaListed { installations }).await;
            Ok(())
        }
        CoreCommand::AddCustomJava { path } => {
            let canon = tokio::fs::canonicalize(&path)
                .await
                .map_err(|e| CoreError::io(&path, e))?;
            let _probed = crate::java::probe_java(&canon).await?;

            let mut global = load_global_config(&ctx.paths.config_file())
                .await
                .unwrap_or_default();
            if !global.custom_java_paths.iter().any(|p| p == &canon) {
                global.custom_java_paths.push(canon);
                save_global_config(&ctx.paths.config_file(), &global).await?;
                ctx.sink
                    .emit(CoreEvent::GlobalConfigLoaded {
                        config: Box::new(global.clone()),
                    })
                    .await;
            }

            let installations = crate::java::discover_installations_with_custom(
                &ctx.paths.java_dir(),
                &global.custom_java_paths,
            )
            .await?;
            ctx.sink.emit(CoreEvent::JavaListed { installations }).await;
            Ok(())
        }
        CoreCommand::ProvisionJava { major_version } => {
            // Захист від дублювання: не запускаємо повторне паралельне скачування тієї ж версії.
            {
                let mut active = ctx.provisioning_java.lock().await;
                if !active.insert(major_version) {
                    return Ok(());
                }
            }

            let task_id = TaskId::new();
            let cancel = ctx.tasks.register(task_id);
            ctx.sink
                .emit(CoreEvent::TaskStarted {
                    task_id,
                    title: format!("Встановлення Java {major_version} (Adoptium Temurin)"),
                    instance_id: None,
                })
                .await;

            let res = Box::pin(crate::java::provision_java(
                &ctx.http,
                major_version,
                &ctx.paths.java_dir(),
                task_id,
                Some(&ctx.sink),
                cancel,
            ))
            .await;

            ctx.tasks.unregister(task_id);
            ctx.provisioning_java.lock().await.remove(&major_version);

            match res {
                Ok(_) => {
                    ctx.sink
                        .emit(CoreEvent::TaskFinished {
                            task_id,
                            outcome: TaskOutcome::Succeeded,
                        })
                        .await;
                    let global = load_global_config(&ctx.paths.config_file())
                        .await
                        .unwrap_or_default();
                    let installations = crate::java::discover_installations_with_custom(
                        &ctx.paths.java_dir(),
                        &global.custom_java_paths,
                    )
                    .await?;
                    ctx.sink.emit(CoreEvent::JavaListed { installations }).await;
                    Ok(())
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
                    Err(err)
                }
            }
        }
        CoreCommand::PrepareInstance { id } => {
            Box::pin(prepare_instance_full(&ctx, id)).await.map(|_| ())
        }
        CoreCommand::UpdateInstanceConfig { config } => {
            let id = config.id;
            let mgr = InstanceManager::new(ctx.paths.instances_dir());
            mgr.save(&config).await?;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, id).await
        }
        CoreCommand::UpdateInstanceComponents { id, components } => {
            let mgr = InstanceManager::new(ctx.paths.instances_dir());
            mgr.save_components(id, &components).await?;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, id).await
        }
        CoreCommand::DeleteInstance { id } => {
            for tid in ctx.tasks.cancel_for_instance(id) {
                ctx.sink
                    .emit(CoreEvent::TaskFinished {
                        task_id: tid,
                        outcome: TaskOutcome::Cancelled,
                    })
                    .await;
            }
            let _ = ctx.launcher.kill(id).await;
            let mgr = InstanceManager::new(ctx.paths.instances_dir());
            mgr.delete(id).await?;
            emit_instances(&ctx).await
        }
        CoreCommand::ImportPrismInstance { source_dir } => {
            let _ =
                crate::import::import_prism_instance(&source_dir, &ctx.paths.instances_dir())
                    .await?;
            emit_instances(&ctx).await
        }
        CoreCommand::LaunchInstance {
            id,
            account_id,
            quick_play,
        } => Box::pin(launch_instance(&ctx, id, account_id, quick_play)).await,
        CoreCommand::KillInstance { id } => ctx.launcher.kill(id).await,
        CoreCommand::UploadLogs {
            instance_id,
            content,
        } => {
            let url = crate::logs_upload::upload_to_mclogs(&ctx.http, &content).await?;
            ctx.sink
                .emit(CoreEvent::LogsUploaded { instance_id, url })
                .await;
            Ok(())
        }
        CoreCommand::RefreshAccounts => emit_accounts(&ctx).await,
        CoreCommand::AddOfflineAccount { username } => {
            ctx.auth.add_offline(username).await?;
            emit_accounts(&ctx).await
        }
        CoreCommand::BeginMicrosoftLogin => Err(CoreError::AuthFailed(
            "Вхід через Microsoft вимкнено. Використайте офлайн-профіль або Ely.by.".into(),
        )),
        CoreCommand::AddAuthlibAccount {
            server_url,
            username,
            password,
        } => {
            ctx.auth
                .add_authlib(&ctx.http, server_url, username, password)
                .await?;
            emit_accounts(&ctx).await
        }
        CoreCommand::RemoveAccount { id } => {
            ctx.auth.remove_account(id).await?;
            emit_accounts(&ctx).await
        }
        CoreCommand::SetDefaultAccount { id } => {
            ctx.auth.set_default(id).await?;
            emit_accounts(&ctx).await
        }
        CoreCommand::CancelTask { task_id } => {
            let _ = ctx.tasks.cancel(task_id);
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Cancelled,
                })
                .await;
            Ok(())
        }
        CoreCommand::SearchContent { query } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let (hits, total) = port.search_content(query).await?;
            ctx.sink
                .emit(CoreEvent::ContentSearchResults { hits, total })
                .await;
            Ok(())
        }
        CoreCommand::InstallContent {
            instance_id,
            platform,
            project_id,
            version_id,
        } => {
            Box::pin(run_install_content(
                &ctx,
                instance_id,
                platform,
                project_id,
                version_id,
            ))
            .await
        }
        CoreCommand::ToggleInstanceMod {
            instance_id,
            file_name,
            enabled,
        } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.toggle_instance_mod(instance_id, file_name, enabled)
                .await?;
            emit_instance_detail(&ctx, instance_id).await
        }
        CoreCommand::RemoveInstanceMod {
            instance_id,
            file_name,
        } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.remove_instance_mod(instance_id, file_name).await?;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, instance_id).await
        }
        CoreCommand::InstallStoredModToInstance {
            sha256,
            instance_id,
        } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.install_stored_mod(sha256, instance_id).await?;
            emit_instances(&ctx).await?;
            let _ = emit_instance_detail(&ctx, instance_id).await;
            let mods = port.refresh_mod_library().await?;
            ctx.sink.emit(CoreEvent::ModLibraryListed { mods }).await;
            Ok(())
        }
        CoreCommand::RefreshModLibrary => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let mods = port.refresh_mod_library().await?;
            ctx.sink.emit(CoreEvent::ModLibraryListed { mods }).await;
            Ok(())
        }
        CoreCommand::ImportModpack { path } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let _ = port.import_modpack(path).await?;
            emit_instances(&ctx).await
        }
        CoreCommand::ExportModpack {
            instance_id,
            dest,
            platform,
        } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.export_modpack(instance_id, dest, platform).await
        }
        CoreCommand::ResolveDownloadArtifact { path } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let (artifact, suggested_instances) = port.resolve_download_artifact(path).await?;
            ctx.sink
                .emit(CoreEvent::ArtifactIntercepted {
                    artifact: Box::new(artifact),
                    suggested_instances,
                })
                .await;
            Ok(())
        }
        CoreCommand::ApplyInterceptedArtifact {
            artifact_id,
            destination,
            delete_source,
        } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.apply_intercepted_artifact(artifact_id, destination.clone(), delete_source)
                .await?;
            ctx.sink
                .emit(CoreEvent::ArtifactApplied {
                    artifact_id,
                    destination: destination.clone(),
                })
                .await;
            emit_instances(&ctx).await?;
            if let ArtifactDestination::Instance { instance_id } = destination {
                let _ = emit_instance_detail(&ctx, instance_id).await;
            }
            if let Ok(mods) = port.refresh_mod_library().await {
                ctx.sink.emit(CoreEvent::ModLibraryListed { mods }).await;
            }
            Ok(())
        }
        CoreCommand::DismissInterceptedArtifact {
            artifact_id,
            remember,
        } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.dismiss_intercepted_artifact(artifact_id, remember)
                .await
        }
        CoreCommand::SetInterceptorEnabled { enabled } => {
            let mut global = load_global_config(&ctx.paths.config_file())
                .await
                .unwrap_or_default();
            global.interceptor_enabled = enabled;
            let _ = save_global_config(&ctx.paths.config_file(), &global).await;
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.set_interceptor_enabled(enabled).await?;
            ctx.sink
                .emit(CoreEvent::GlobalConfigLoaded {
                    config: Box::new(global),
                })
                .await;
            Ok(())
        }
        CoreCommand::ComputeModSyncDiff {
            instance_id,
            host,
            manifest,
        } => {
            let port = ctx
                .services
                .mod_sync
                .ok_or(CoreError::ServiceUnavailable("mod_sync"))?;
            let plan = port
                .compute_diff(instance_id, host, manifest.map(|m| *m))
                .await?;
            ctx.sink
                .emit(CoreEvent::SyncPlanReady {
                    plan: Box::new(plan),
                })
                .await;
            Ok(())
        }
        CoreCommand::ExecuteModSync { plan_id } => {
            let port = ctx
                .services
                .mod_sync
                .ok_or(CoreError::ServiceUnavailable("mod_sync"))?;
            let instance_id = port.execute_sync(plan_id).await?;
            ctx.sink
                .emit(CoreEvent::SyncCompleted { instance_id })
                .await;
            Ok(())
        }
        CoreCommand::RollbackModSync { instance_id } => {
            let port = ctx
                .services
                .mod_sync
                .ok_or(CoreError::ServiceUnavailable("mod_sync"))?;
            port.rollback_sync(instance_id).await
        }
        CoreCommand::AddFriend { code } => {
            let port = ctx
                .services
                .social_net
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            port.add_friend(code).await
        }
        CoreCommand::AcceptFriendRequest { node_id } => {
            let port = ctx
                .services
                .social_net
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            port.accept_friend_request(node_id).await
        }
        CoreCommand::RejectFriendRequest { node_id } => {
            let port = ctx
                .services
                .social_net
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            port.reject_friend_request(node_id).await
        }
        CoreCommand::RemoveFriend { node_id } => {
            let port = ctx
                .services
                .social_net
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            port.remove_friend(node_id).await
        }
        CoreCommand::HostWorld {
            instance_id,
            lan_port,
            access,
        } => {
            let port = ctx
                .services
                .social_net
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            let world = port.host_world(instance_id, lan_port, access).await?;
            ctx.sink
                .emit(CoreEvent::WorldHosted {
                    world: Box::new(world),
                })
                .await;
            Ok(())
        }
        CoreCommand::StopHosting { session_id } => {
            let port = ctx
                .services
                .social_net
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            port.stop_hosting(session_id).await?;
            ctx.sink
                .emit(CoreEvent::WorldHostingStopped { session_id })
                .await;
            Ok(())
        }
        CoreCommand::JoinFriendWorld {
            friend,
            session_id,
            instance_id,
        } => {
            Box::pin(run_join_friend_world(&ctx, friend, session_id, instance_id)).await
        }
        CoreCommand::CreateServerFromInstance { instance_id, name } => {
            let port = ctx
                .services
                .servers
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("servers"))?;
            let _ = port.create_server_from_instance(instance_id, name).await?;
            let servers = port.list_servers().await?;
            ctx.sink.emit(CoreEvent::ServersListed { servers }).await;
            Ok(())
        }
        CoreCommand::RefreshServers => {
            let port = ctx
                .services
                .servers
                .ok_or(CoreError::ServiceUnavailable("servers"))?;
            let servers = port.list_servers().await?;
            ctx.sink.emit(CoreEvent::ServersListed { servers }).await;
            Ok(())
        }
        CoreCommand::RefreshSocial => {
            let port = ctx
                .services
                .social_net
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            let (friend_code, friends) = port.get_identity_and_friends().await?;
            ctx.sink
                .emit(CoreEvent::LocalIdentityLoaded { friend_code })
                .await;
            ctx.sink
                .emit(CoreEvent::FriendsPresenceUpdated { friends })
                .await;
            Ok(())
        }
        CoreCommand::JoinByInviteCode {
            invite_code,
            instance_id,
        } => {
            let port = ctx
                .services
                .social_net
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("social_net"))?;
            let (local_port, host_name) = port.join_by_invite_code(invite_code).await?;
            ctx.sink
                .emit(CoreEvent::TunnelReady {
                    local_port,
                    host_name,
                })
                .await;
            if let Some(inst_id) = instance_id {
                Box::pin(launch_instance(
                    &ctx,
                    inst_id,
                    None,
                    Some(crate::contract::QuickPlay::Multiplayer {
                        host: "127.0.0.1".into(),
                        port: local_port,
                    }),
                ))
                .await?;
            }
            Ok(())
        }
        CoreCommand::GenerateSyncManifest { instance_id } => {
            let port = ctx
                .services
                .mod_sync
                .ok_or(CoreError::ServiceUnavailable("mod_sync"))?;
            let (manifest, sha256) = port.generate_manifest(instance_id).await?;
            ctx.sink
                .emit(CoreEvent::SyncManifestGenerated {
                    instance_id,
                    mod_count: manifest.mods.len(),
                    sha256,
                })
                .await;
            Ok(())
        }
        CoreCommand::StartServer { server_id } => {
            let port = ctx
                .services
                .servers
                .ok_or(CoreError::ServiceUnavailable("servers"))?;
            port.start_server(server_id).await
        }
        CoreCommand::StopServer { server_id } => {
            let port = ctx
                .services
                .servers
                .ok_or(CoreError::ServiceUnavailable("servers"))?;
            port.stop_server(server_id).await
        }
        CoreCommand::SendServerCommand { server_id, line } => {
            let port = ctx
                .services
                .servers
                .ok_or(CoreError::ServiceUnavailable("servers"))?;
            port.send_server_command(server_id, line).await
        }
        CoreCommand::CheckModUpdates { instance_id } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let (updates, has_rollback_snapshot) = port.check_mod_updates(instance_id).await?;
            ctx.sink
                .emit(CoreEvent::ModUpdatesChecked {
                    instance_id,
                    updates,
                    has_rollback_snapshot,
                })
                .await;
            Ok(())
        }
        CoreCommand::UpdateInstanceMods {
            instance_id,
            updates,
        } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let _ = port.update_instance_mods(instance_id, updates).await?;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, instance_id).await?;
            let (remaining, has_rollback) = port
                .check_mod_updates(instance_id)
                .await
                .unwrap_or((Vec::new(), true));
            ctx.sink
                .emit(CoreEvent::ModUpdatesChecked {
                    instance_id,
                    updates: remaining,
                    has_rollback_snapshot: has_rollback,
                })
                .await;
            Ok(())
        }
        CoreCommand::RollbackModsSnapshot { instance_id } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let _ = port.rollback_mods_snapshot(instance_id).await?;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, instance_id).await?;
            let (remaining, has_rollback) = port
                .check_mod_updates(instance_id)
                .await
                .unwrap_or((Vec::new(), false));
            ctx.sink
                .emit(CoreEvent::ModUpdatesChecked {
                    instance_id,
                    updates: remaining,
                    has_rollback_snapshot: has_rollback,
                })
                .await;
            Ok(())
        }
        CoreCommand::DuplicateInstance {
            id,
            new_name,
            copy_saves,
        } => {
            let mgr = InstanceManager::new(ctx.paths.instances_dir());
            let cloned = mgr.duplicate(id, new_name, copy_saves).await?;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, cloned.id).await
        }
        CoreCommand::ImportPackwizUrl { url, name } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let new_id = port.import_packwiz_url(url, name).await?;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, new_id).await
        }
        CoreCommand::WatchActiveInstance { instance_id } => {
            if let Some(port) = &ctx.services.mod_platform {
                let _ = port.watch_active_instance(instance_id).await;
            }
            Ok(())
        }
        CoreCommand::RemoveStoredMod { sha256 } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            port.remove_stored_mod(sha256).await?;
            let mods = port.refresh_mod_library().await?;
            ctx.sink.emit(CoreEvent::ModLibraryListed { mods }).await;
            Ok(())
        }
        CoreCommand::PruneUnusedStoredMods => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let _ = port.prune_unused_stored_mods().await?;
            let mods = port.refresh_mod_library().await?;
            ctx.sink.emit(CoreEvent::ModLibraryListed { mods }).await;
            Ok(())
        }
        CoreCommand::RefreshWardrobe => {
            let mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
            if let Ok(Some((skin_id, cape_id))) = mgr.ensure_signature_hd_wardrobe().await {
                let wardrobe_now = mgr.load().await.unwrap_or_default();
                let accounts = ctx.auth.list_accounts().await.unwrap_or_default();
                if let Some(target) = accounts
                    .iter()
                    .find(|a| a.is_default)
                    .or_else(|| accounts.first())
                {
                    let has_v1_preset = target.skin_id.as_deref().is_some_and(|sid| {
                        wardrobe_now
                            .skins
                            .iter()
                            .any(|s| s.id == sid && s.source_label == "EXM Studio HD")
                    });
                    if target.skin_id.is_none() || has_v1_preset {
                        let _ = Box::pin(apply_account_skin(
                            &ctx,
                            target.id,
                            Some(skin_id),
                            Some(crate::model::SkinModel::Classic),
                        ))
                        .await;
                        let _ = ctx
                            .auth
                            .update_account_cosmetics(target.id, None, None, Some(Some(cape_id)), None)
                            .await;
                        let _ = emit_accounts(&ctx).await;
                    }
                }
            }
            let wardrobe = mgr.load().await?;
            ctx.sink.emit(CoreEvent::WardrobeLoaded { wardrobe }).await;
            Ok(())
        }
        CoreCommand::ImportSkinFile { path, model } => {
            let mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
            let _ = mgr.import_skin_file(&path, model).await?;
            let wardrobe = mgr.load().await?;
            ctx.sink.emit(CoreEvent::WardrobeLoaded { wardrobe }).await;
            Ok(())
        }
        CoreCommand::ImportCapeFile { path } => {
            let mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
            let _ = mgr.import_cape_file(&path).await?;
            let wardrobe = mgr.load().await?;
            ctx.sink.emit(CoreEvent::WardrobeLoaded { wardrobe }).await;
            Ok(())
        }
        CoreCommand::ApplyAccountSkin {
            account_id,
            skin_id,
            model,
        } => {
            Box::pin(apply_account_skin(&ctx, account_id, skin_id, model)).await
        }
        CoreCommand::ApplyAccountCape {
            account_id,
            cape_id,
        } => {
            let _ = ctx
                .auth
                .update_account_cosmetics(account_id, None, None, Some(cape_id), None)
                .await?;
            emit_accounts(&ctx).await
        }
        CoreCommand::RemoveSkin { skin_id } => {
            let mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
            mgr.remove_skin(&skin_id).await?;
            let accounts = ctx.auth.list_accounts().await.unwrap_or_default();
            for acc in accounts {
                if acc.skin_id.as_deref() == Some(skin_id.as_str()) {
                    let _ = ctx
                        .auth
                        .update_account_cosmetics(acc.id, Some(None), None, None, Some(None))
                        .await;
                }
            }
            let wardrobe = mgr.load().await?;
            ctx.sink.emit(CoreEvent::WardrobeLoaded { wardrobe }).await;
            emit_accounts(&ctx).await
        }
        CoreCommand::RemoveCape { cape_id } => {
            let mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
            mgr.remove_cape(&cape_id).await?;
            let accounts = ctx.auth.list_accounts().await.unwrap_or_default();
            for acc in accounts {
                if acc.cape_id.as_deref() == Some(cape_id.as_str()) {
                    let _ = ctx
                        .auth
                        .update_account_cosmetics(acc.id, None, None, Some(None), None)
                        .await;
                }
            }
            let wardrobe = mgr.load().await?;
            ctx.sink.emit(CoreEvent::WardrobeLoaded { wardrobe }).await;
            emit_accounts(&ctx).await
        }
        CoreCommand::SearchOnlineSkins { query, hd_only } => {
            let hits = Box::pin(crate::skins::search_online_skins(
                &ctx.http,
                &query,
                hd_only,
                &ctx.paths.cache_dir(),
            ))
            .await?;
            ctx.sink.emit(CoreEvent::OnlineSkinsFound { hits }).await;
            Ok(())
        }
        CoreCommand::DownloadAndApplyOnlineSkin { hit, account_id } => {
            Box::pin(download_and_apply_online_skin(&ctx, hit, account_id)).await
        }
        CoreCommand::DetectSystemTools => {
            let status = crate::tools::detect_system_tools(&ctx.paths.tools_dir()).await;
            ctx.sink
                .emit(CoreEvent::SystemToolsDetected { status })
                .await;
            Ok(())
        }
        CoreCommand::InstallMangoHud => Box::pin(run_install_mangohud(&ctx)).await,
        CoreCommand::InstallGameMode => Box::pin(run_install_gamemode(&ctx)).await,
        CoreCommand::InstallOptimizationPack { instance_id } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let (installed, already_present, unavailable) =
                Box::pin(port.install_optimization_pack(instance_id)).await?;
            ctx.sink
                .emit(CoreEvent::OptimizationPackInstalled {
                    instance_id,
                    installed,
                    already_present,
                    unavailable,
                })
                .await;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, instance_id).await
        }
        CoreCommand::CheckForUpdates { manual } => Box::pin(run_check_updates(&ctx, manual)).await,
        CoreCommand::InstallAppUpdate { info } => Box::pin(run_install_update(&ctx, *info)).await,
        CoreCommand::InstallOnlineModpack {
            platform,
            project_id,
            version_id,
            title,
        } => {
            Box::pin(run_install_online_modpack(
                &ctx, platform, project_id, version_id, title,
            ))
            .await
        }
        CoreCommand::FetchCatalogIcons { urls } => Box::pin(run_fetch_catalog_icons(&ctx, urls)).await,
        CoreCommand::Shutdown => Ok(()),
    }
}

struct PreparedInstance {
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
async fn prepare_instance_full(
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
    cfg: &crate::model::InstanceConfig,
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
    cfg: &crate::model::InstanceConfig,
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

async fn ensure_skin_server(ctx: &RuntimeContext) -> CoreResult<crate::skins::LocalSkinServer> {
    let mut guard = ctx.skin_server.lock().await;
    if let Some(existing) = guard.as_ref() {
        return Ok(existing.clone());
    }
    let srv = crate::skins::LocalSkinServer::start(ctx.paths.clone(), ctx.http.clone()).await?;
    *guard = Some(srv.clone());
    Ok(srv)
}

async fn apply_account_skin(
    ctx: &RuntimeContext,
    account_id: crate::model::AccountId,
    skin_id: Option<String>,
    model: Option<crate::model::SkinModel>,
) -> CoreResult<()> {
    let mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
    let wardrobe = mgr.load().await?;
    let (resolved_model, avatar_path) = if let Some(ref sid) = skin_id {
        if let Some(item) = wardrobe.skins.iter().find(|s| &s.id == sid) {
            let m = model.unwrap_or(item.model);
            if model.is_some() && model != Some(item.model) {
                let _ = mgr.update_skin_model(sid, m).await;
            }
            (Some(m), Some(Some(item.avatar_path.clone())))
        } else {
            (model, Some(None))
        }
    } else {
        (model, Some(None))
    };

    let _ = ctx
        .auth
        .update_account_cosmetics(account_id, Some(skin_id), resolved_model, None, avatar_path)
        .await?;
    let updated_wardrobe = mgr.load().await?;
    ctx.sink
        .emit(CoreEvent::WardrobeLoaded {
            wardrobe: updated_wardrobe,
        })
        .await;
    emit_accounts(ctx).await
}

async fn download_and_apply_online_skin(
    ctx: &RuntimeContext,
    hit: crate::model::OnlineSkinHit,
    account_id: Option<crate::model::AccountId>,
) -> CoreResult<()> {
    let bytes = if let Some(ref cached) = hit.cached_texture_path
        && let Ok(local) = tokio::fs::read(cached).await
    {
        local
    } else {
        ctx.http
            .get(&hit.texture_url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?
            .to_vec()
    };
    let mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
    let item = mgr
        .import_skin_bytes(hit.name, bytes, Some(hit.model), hit.source)
        .await?;
    let wardrobe = mgr.load().await?;
    ctx.sink.emit(CoreEvent::WardrobeLoaded { wardrobe }).await;

    if let Some(acc_id) = account_id {
        let _ = ctx
            .auth
            .update_account_cosmetics(
                acc_id,
                Some(Some(item.id)),
                Some(item.model),
                None,
                Some(Some(item.avatar_path)),
            )
            .await?;
        emit_accounts(ctx).await?;
    }
    Ok(())
}

async fn emit_accounts(ctx: &RuntimeContext) -> CoreResult<()> {
    let accounts = ctx.auth.list_accounts().await?;
    if let Some(srv) = ctx.skin_server.lock().await.as_ref() {
        srv.sync_accounts(&accounts).await;
    }
    if let Some(social) = &ctx.services.social_net
        && let Some(active) = accounts.iter().find(|a| a.is_default).or(accounts.first())
    {
        let _ = social.set_display_name(active.username.clone()).await;
    }
    ctx.sink.emit(CoreEvent::AccountsUpdated { accounts }).await;
    Ok(())
}

async fn run_join_friend_world(
    ctx: &RuntimeContext,
    friend: crate::model::NodeId,
    session_id: crate::model::WorldSessionId,
    instance_id: Option<InstanceId>,
) -> CoreResult<()> {
    let port = ctx
        .services
        .social_net
        .as_ref()
        .ok_or(CoreError::ServiceUnavailable("social_net"))?;

    // Pre-Join Mod Sync Gate (#17): не пускаємо у світ друга без перевірки збігу модів!
    if let Some(inst_id) = instance_id
        && let Some(world) = port.get_friend_world(friend.clone(), session_id).await
        && let Some(ref host_sha) = world.sync_manifest_sha256
        && let Some(mod_sync) = ctx.services.mod_sync.as_ref()
    {
        let local_sha = mod_sync
            .generate_manifest(inst_id)
            .await
            .map(|(_, sha)| sha)
            .ok();
        if local_sha.as_deref() != Some(host_sha.as_str()) {
            let plan = mod_sync
                .compute_diff(inst_id, friend.clone(), None)
                .await?;
            if !plan.entries.is_empty() {
                ctx.sink
                    .emit(CoreEvent::SyncPlanReady {
                        plan: Box::new(plan),
                    })
                    .await;
                return Ok(());
            }
        }
    }

    let (local_port, host_name) = port.join_friend_world_tunnel(friend, session_id).await?;
    ctx.sink
        .emit(CoreEvent::TunnelReady {
            local_port,
            host_name,
        })
        .await;
    if let Some(inst_id) = instance_id {
        Box::pin(launch_instance(
            ctx,
            inst_id,
            None,
            Some(crate::contract::QuickPlay::Multiplayer {
                host: "127.0.0.1".into(),
                port: local_port,
            }),
        ))
        .await?;
    }
    Ok(())
}

/// Повний цикл запуску: сесія → підготовка (MC + лоадер + Java + natives) → командний рядок → процес.
async fn launch_instance(
    ctx: &RuntimeContext,
    id: InstanceId,
    account_id: Option<crate::model::AccountId>,
    quick_play: Option<crate::contract::QuickPlay>,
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
            crate::model::MemorySettings {
                min_mib: rec.min_mib,
                max_mib: rec.max_mib,
            },
            Some(rec.summary),
        )
    } else {
        (global.default_memory, None)
    };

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
            crate::model::LogLevel::Info,
            format!("[EXMLauncher] {note}"),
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
            crate::model::LogLevel::Info,
            format!("[EXMLauncher] Сервер скінів активний ({url} · режим: {mode_label})"),
        )
        .await;
    }

    crate::launch::log(
        &ctx.sink,
        id,
        crate::model::LogLevel::Info,
        format!(
            "[EXMLauncher] Запуск «{}» ({}, {}, Java {}) від імені {}",
            cfg.name, prepared.details.id, loader_label, prepared.java_major, session.username
        ),
    )
    .await;
    crate::launch::log(
        &ctx.sink,
        id,
        crate::model::LogLevel::Info,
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
            crate::model::LogLevel::Warn,
            format!(
                "[EXMLauncher] Увага: інстанс налаштовано як Vanilla, тому {active_mods} мод(ів) у mods/ не будуть завантажені. Оберіть Fabric/NeoForge/Forge у вкладці «Версія»."
            ),
        )
        .await;
    }
    crate::launch::log(
        &ctx.sink,
        id,
        crate::model::LogLevel::Debug,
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

async fn run_install_mangohud(ctx: &RuntimeContext) -> CoreResult<()> {
    let task_id = TaskId::new();
    let cancel = ctx.tasks.register(task_id);
    ctx.sink
        .emit(CoreEvent::TaskStarted {
            task_id,
            title: "Завантаження MangoHud".into(),
            instance_id: None,
        })
        .await;

    let res = crate::tools::install_mangohud_portable(
        &ctx.http,
        &ctx.paths.tools_dir(),
        task_id,
        Some(&ctx.sink),
        cancel,
    )
    .await;
    ctx.tasks.unregister(task_id);

    match res {
        Ok(status) => {
            ctx.sink
                .emit(CoreEvent::SystemToolsDetected { status })
                .await;
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Succeeded,
                })
                .await;
            Ok(())
        }
        Err(CoreError::Cancelled) => {
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Cancelled,
                })
                .await;
            Err(CoreError::Cancelled)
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
            Err(err)
        }
    }
}

async fn run_install_gamemode(ctx: &RuntimeContext) -> CoreResult<()> {
    let task_id = TaskId::new();
    ctx.sink
        .emit(CoreEvent::TaskStarted {
            task_id,
            title: "Встановлення GameMode".into(),
            instance_id: None,
        })
        .await;

    let res =
        crate::tools::install_gamemode_native(&ctx.paths.tools_dir(), task_id, Some(&ctx.sink))
            .await;

    match res {
        Ok(status) => {
            ctx.sink
                .emit(CoreEvent::SystemToolsDetected { status })
                .await;
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Succeeded,
                })
                .await;
            Ok(())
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
            Err(err)
        }
    }
}

async fn run_check_updates(ctx: &RuntimeContext, manual: bool) -> CoreResult<()> {
    crate::updater::cleanup_old_update_artifacts();
    match crate::updater::check_for_updates(&ctx.http, crate::CORE_VERSION).await {
        Ok(Some(info)) => {
            ctx.sink
                .emit(CoreEvent::UpdateAvailable {
                    info: Box::new(info),
                })
                .await;
            Ok(())
        }
        Ok(None) => {
            if manual {
                ctx.sink
                    .emit(CoreEvent::UpdateUpToDate {
                        current_version: crate::CORE_VERSION.to_owned(),
                    })
                    .await;
            }
            Ok(())
        }
        Err(err) => {
            if manual {
                Err(err)
            } else {
                Ok(())
            }
        }
    }
}

async fn run_install_update(
    ctx: &RuntimeContext,
    info: crate::updater::AppUpdateInfo,
) -> CoreResult<()> {
    let task_id = TaskId::new();
    let cancel = ctx.tasks.register(task_id);
    let target_ver = info.latest_version.clone();
    ctx.sink
        .emit(CoreEvent::TaskStarted {
            task_id,
            title: format!("Оновлення EXMLauncher до v{target_ver}"),
            instance_id: None,
        })
        .await;

    let updates_dir = ctx.paths.cache_dir().join("updates");
    let res = crate::updater::download_and_apply_update(
        &ctx.http,
        &info,
        &updates_dir,
        task_id,
        Some(&ctx.sink),
        cancel,
    )
    .await;
    ctx.tasks.unregister(task_id);

    match res {
        Ok(outcome) => {
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Succeeded,
                })
                .await;
            ctx.sink
                .emit(CoreEvent::UpdateInstalled {
                    outcome,
                    version: target_ver,
                })
                .await;
            Ok(())
        }
        Err(CoreError::Cancelled) => {
            ctx.sink
                .emit(CoreEvent::TaskFinished {
                    task_id,
                    outcome: TaskOutcome::Cancelled,
                })
                .await;
            Err(CoreError::Cancelled)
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
            Err(err)
        }
    }
}

async fn run_install_content(
    ctx: &RuntimeContext,
    instance_id: InstanceId,
    platform: crate::model::ContentPlatform,
    project_id: String,
    version_id: Option<String>,
) -> CoreResult<()> {
    let port = ctx
        .services
        .mod_platform
        .as_ref()
        .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
    let res = port
        .install_content(instance_id, platform, project_id.clone(), version_id)
        .await;
    match res {
        Ok(()) => {
            ctx.sink
                .emit(CoreEvent::ContentInstallFinished {
                    instance_id: Some(instance_id),
                    platform,
                    project_id,
                    success: true,
                    message: None,
                })
                .await;
            emit_instances(ctx).await?;
            emit_instance_detail(ctx, instance_id).await
        }
        Err(err) => {
            let msg = match &err {
                CoreError::Cancelled => "Встановлення скасовано".to_owned(),
                _ => err.to_string(),
            };
            ctx.sink
                .emit(CoreEvent::ContentInstallFinished {
                    instance_id: Some(instance_id),
                    platform,
                    project_id,
                    success: false,
                    message: Some(msg),
                })
                .await;
            Err(err)
        }
    }
}

async fn run_install_online_modpack(
    ctx: &RuntimeContext,
    platform: crate::model::ContentPlatform,
    project_id: String,
    version_id: Option<String>,
    title: Option<String>,
) -> CoreResult<()> {
    let port = ctx
        .services
        .mod_platform
        .as_ref()
        .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
    let res = port
        .install_online_modpack(platform, project_id.clone(), version_id, title)
        .await;
    match res {
        Ok(new_id) => {
            ctx.sink
                .emit(CoreEvent::ContentInstallFinished {
                    instance_id: Some(new_id),
                    platform,
                    project_id,
                    success: true,
                    message: Some("Модпак встановлено як нову збірку!".to_owned()),
                })
                .await;
            emit_instances(ctx).await?;
            let _ = emit_instance_detail(ctx, new_id).await;
            Ok(())
        }
        Err(err) => {
            let msg = match &err {
                CoreError::Cancelled => "Встановлення модпаку скасовано".to_owned(),
                _ => err.to_string(),
            };
            ctx.sink
                .emit(CoreEvent::ContentInstallFinished {
                    instance_id: None,
                    platform,
                    project_id,
                    success: false,
                    message: Some(msg),
                })
                .await;
            Err(err)
        }
    }
}

async fn run_fetch_catalog_icons(ctx: &RuntimeContext, urls: Vec<String>) -> CoreResult<()> {
    use futures::stream::{self, StreamExt};
    use sha2::{Digest, Sha256};

    let icons_dir = ctx.paths.cache_dir().join("icons");
    let _ = tokio::fs::create_dir_all(&icons_dir).await;

    let mut unique = Vec::new();
    let mut seen = HashSet::new();
    for u in urls {
        let trimmed = u.trim();
        if (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
            && seen.insert(trimmed.to_owned())
        {
            unique.push(trimmed.to_owned());
        }
    }

    let http = ctx.http.clone();
    let sink = ctx.sink.clone();

    stream::iter(unique)
        .for_each_concurrent(6, move |url| {
            let icons_dir = icons_dir.clone();
            let http = http.clone();
            let sink = sink.clone();
            async move {
                let hash = hex::encode(Sha256::digest(url.as_bytes()));
                let key = &hash[..24];
                let cached = icons_dir.join(format!("{key}.png"));
                if cached.is_file() {
                    sink.emit(CoreEvent::CatalogIconReady { url, path: cached })
                        .await;
                    return;
                }
                let Ok(resp) = http
                    .get(&url)
                    .timeout(Duration::from_secs(10))
                    .send()
                    .await
                else {
                    return;
                };
                if !resp.status().is_success() {
                    return;
                }
                let Ok(bytes) = resp.bytes().await else {
                    return;
                };
                if bytes.is_empty() || bytes.len() > 6 * 1024 * 1024 {
                    return;
                }
                let target = cached.clone();
                let saved = tokio::task::spawn_blocking(move || -> Option<PathBuf> {
                    let img = image::load_from_memory(&bytes).ok()?;
                    let thumb = if img.width() > 96 || img.height() > 96 {
                        img.thumbnail(96, 96)
                    } else {
                        img
                    };
                    let tmp = target.with_extension("png.tmp");
                    thumb.save_with_format(&tmp, image::ImageFormat::Png).ok()?;
                    let _ = std::fs::rename(&tmp, &target);
                    Some(target)
                })
                .await
                .ok()
                .flatten();

                if let Some(path) = saved {
                    sink.emit(CoreEvent::CatalogIconReady { url, path }).await;
                }
            }
        })
        .await;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bootstrap_and_dispatch_stay_well_within_stack_limit() {
        let dir = std::env::temp_dir().join(format!("exm_rt_test_{}", Uuid::new_v4()));
        let (handle, mut rx) = CoreBootstrap::start(Some(dir.clone()), CoreServices::default())
            .expect("bootstrap");

        // Перевіряємо, що розмір future dispatch_command малий (не роздуває стек tokio-rt-worker).
        let paths = AppPaths::from_root(dir.clone());
        let dummy_ctx = RuntimeContext {
            services: CoreServices::default(),
            sink: EventSink::new(mpsc::channel(1).0),
            auth: AuthService::new(
                paths.accounts_file(),
                paths.secrets_fallback_file(),
                paths.authlib_injector_jar(),
            ),
            launcher: LaunchService::new(),
            provisioning_java: Arc::new(Mutex::new(HashSet::new())),
            skin_server: Arc::new(Mutex::new(None)),
            paths,
            http: build_http_client(Duration::from_secs(5)).unwrap(),
            tasks: TaskRegistry::new(),
        };
        let fut = dispatch_command(CoreCommand::RefreshInstances, dummy_ctx.clone());
        let fut_size = std::mem::size_of_val(&fut);
        assert!(
            fut_size < 16 * 1024,
            "dispatch_command future занадто великий для стеку: {fut_size} байт"
        );
        drop(fut);

        let prep_fut = prepare_instance_full(&dummy_ctx, InstanceId::new());
        let prep_size = std::mem::size_of_val(&prep_fut);
        assert!(
            prep_size < 16 * 1024,
            "prepare_instance_full future занадто великий для стеку: {prep_size} байт"
        );
        drop(prep_fut);

        handle.send(CoreCommand::RefreshInstances).unwrap();
        handle.send(CoreCommand::RefreshAccounts).unwrap();
        handle.send(CoreCommand::GetGlobalConfig).unwrap();

        let mut got_ready = false;
        let mut got_instances = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline && !(got_ready && got_instances) {
            if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
                match ev {
                    CoreEvent::CoreReady { .. } => got_ready = true,
                    CoreEvent::InstancesListed { .. } => got_instances = true,
                    _ => {}
                }
            }
        }
        assert!(got_ready);
        assert!(got_instances);

        let _ = handle.send(CoreCommand::Shutdown);
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
