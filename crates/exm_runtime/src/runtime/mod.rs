//! Актор ядра: приймає [`CoreCommand`], емітить [`CoreEvent`], керує підготовкою,
//! лоадерами, Java, акаунтами, `download-interceptor` та ізолює паніки заглушок.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, mpsc};

use exm_core::CORE_VERSION;
use crate::auth::AuthService;
use exm_core::config::load_global_config;
use exm_core::contract::{CONTRACT_VERSION, CoreCommand, CoreEvent};
use exm_core::error::{CoreError, CoreResult, ErrorCode};
use exm_core::instance::InstanceManager;
use crate::launch::LaunchService;
use exm_core::model::{InstanceId, InstanceState, TaskOutcome};
use exm_net::net_job::build_http_client;
use exm_core::paths::AppPaths;
use exm_core::ports::{ModPlatformPort, ModSyncPort, ServerPort, SocialNetPort};
use exm_core::task::TaskRegistry;

mod dispatch;
mod handlers;
mod launch_flow;

pub use exm_core::task::EventSink;
use dispatch::dispatch_command;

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
pub(super) struct RuntimeContext {
    pub(super) paths: AppPaths,
    pub(super) services: CoreServices,
    pub(super) sink: EventSink,
    pub(super) http: reqwest::Client,
    pub(super) tasks: TaskRegistry,
    pub(super) auth: AuthService,
    pub(super) launcher: LaunchService,
    pub(super) provisioning_java: Arc<Mutex<HashSet<u32>>>,
    pub(super) skin_server: Arc<Mutex<Option<crate::skins::LocalSkinServer>>>,
    pub(super) feedback: Arc<Mutex<exm_net::feedback::FeedbackClient>>,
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
            feedback: Arc::new(Mutex::new(exm_net::feedback::FeedbackClient::from_env())),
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

pub(super) async fn emit_instances(ctx: &RuntimeContext) -> CoreResult<()> {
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

pub(super) async fn emit_instance_detail(ctx: &RuntimeContext, id: InstanceId) -> CoreResult<()> {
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


#[cfg(test)]
mod tests {
    use super::*;
    use super::launch_flow::prepare_instance_full;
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
            feedback: Arc::new(Mutex::new(exm_net::feedback::FeedbackClient::from_env())),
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

    #[tokio::test]
    async fn feedback_commands_report_inactive_without_network() {
        let dir = std::env::temp_dir().join(format!("exm_rt_fb_{}", Uuid::new_v4()));
        let paths = AppPaths::from_root(dir.clone());
        let (tx, mut rx) = mpsc::channel(8);
        let ctx = RuntimeContext {
            services: CoreServices::default(),
            sink: EventSink::new(tx),
            auth: AuthService::new(
                paths.accounts_file(),
                paths.secrets_fallback_file(),
                paths.authlib_injector_jar(),
            ),
            launcher: LaunchService::new(),
            provisioning_java: Arc::new(Mutex::new(HashSet::new())),
            skin_server: Arc::new(Mutex::new(None)),
            feedback: Arc::new(Mutex::new(exm_net::feedback::FeedbackClient::new(None, None))),
            paths,
            http: build_http_client(Duration::from_secs(5)).unwrap(),
            tasks: TaskRegistry::new(),
        };

        dispatch_command(CoreCommand::GetFeedbackStatus, ctx.clone())
            .await
            .expect("GetFeedbackStatus");
        match rx.recv().await {
            Some(CoreEvent::FeedbackStatus { active, detail }) => {
                assert!(!active);
                assert!(detail.is_none());
            }
            other => panic!("unexpected event: {other:?}"),
        }

        dispatch_command(
            CoreCommand::SubmitFeedback {
                topic: "test".into(),
                message: "hello".into(),
            },
            ctx,
        )
        .await
        .expect("SubmitFeedback");
        match rx.recv().await {
            Some(CoreEvent::FeedbackFailed { reason }) => {
                assert!(!reason.is_empty());
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
