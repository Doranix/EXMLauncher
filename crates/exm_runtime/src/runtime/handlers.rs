//! Допоміжні асинхронні сценарії рантайму (скіни, спільна гра, оновлення, контент, інструменти OS).

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::model::{InstanceId, TaskId, TaskOutcome};

use super::launch_flow::launch_instance;
use super::{RuntimeContext, emit_instance_detail, emit_instances};

pub(super) async fn ensure_skin_server(ctx: &RuntimeContext) -> CoreResult<crate::skins::LocalSkinServer> {
    let mut guard = ctx.skin_server.lock().await;
    if let Some(existing) = guard.as_ref() {
        return Ok(existing.clone());
    }
    let srv = crate::skins::LocalSkinServer::start(ctx.paths.clone(), ctx.http.clone()).await?;
    *guard = Some(srv.clone());
    Ok(srv)
}

pub(super) async fn apply_account_skin(
    ctx: &RuntimeContext,
    account_id: exm_core::model::AccountId,
    skin_id: Option<String>,
    model: Option<exm_core::model::SkinModel>,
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

pub(super) async fn download_and_apply_online_skin(
    ctx: &RuntimeContext,
    hit: exm_core::model::OnlineSkinHit,
    account_id: Option<exm_core::model::AccountId>,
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

pub(super) async fn emit_accounts(ctx: &RuntimeContext) -> CoreResult<()> {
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

pub(super) async fn run_join_friend_world(
    ctx: &RuntimeContext,
    friend: exm_core::model::NodeId,
    session_id: exm_core::model::WorldSessionId,
    instance_id: Option<InstanceId>,
) -> CoreResult<()> {
    let port = ctx
        .services
        .social_net
        .as_ref()
        .ok_or(CoreError::ServiceUnavailable("social_net"))?;

    // Pre-Join Mod Sync Gate (#17, #24): завжди звіряємо актуальний живий sync-manifest хоста перед запуском гри!
    if let Some(inst_id) = instance_id
        && let Some(mod_sync) = ctx.services.mod_sync.as_ref()
    {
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
            Some(exm_core::contract::QuickPlay::Multiplayer {
                host: "127.0.0.1".into(),
                port: local_port,
            }),
        ))
        .await?;
    }
    Ok(())
}

pub(super) async fn run_join_by_invite(
    ctx: &RuntimeContext,
    invite_code: String,
    instance_id: Option<InstanceId>,
) -> CoreResult<()> {
    let port = ctx
        .services
        .social_net
        .as_ref()
        .ok_or(CoreError::ServiceUnavailable("social_net"))?;

    // Pre-Join Mod Sync Gate для входу за кодом запрошення (#24).
    if let Some(inst_id) = instance_id
        && let Some(host_node) = port.register_invite_host(&invite_code).await
        && let Some(mod_sync) = ctx.services.mod_sync.as_ref()
    {
        let plan = mod_sync.compute_diff(inst_id, host_node, None).await?;
        if !plan.entries.is_empty() {
            ctx.sink
                .emit(CoreEvent::SyncPlanReady {
                    plan: Box::new(plan),
                })
                .await;
            return Ok(());
        }
    }

    let (local_port, host_name) = port.join_by_invite_code(invite_code).await?;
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
            Some(exm_core::contract::QuickPlay::Multiplayer {
                host: "127.0.0.1".into(),
                port: local_port,
            }),
        ))
        .await?;
    }
    Ok(())
}

pub(super) async fn run_install_mangohud(ctx: &RuntimeContext) -> CoreResult<()> {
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

pub(super) async fn run_install_gamemode(ctx: &RuntimeContext) -> CoreResult<()> {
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

pub(super) async fn run_check_updates(ctx: &RuntimeContext, manual: bool) -> CoreResult<()> {
    exm_net::updater::cleanup_old_update_artifacts();
    match exm_net::updater::check_for_updates(&ctx.http, exm_core::CORE_VERSION).await {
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
                        current_version: exm_core::CORE_VERSION.to_owned(),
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

pub(super) async fn run_install_update(
    ctx: &RuntimeContext,
    info: exm_net::updater::AppUpdateInfo,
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
    let res = exm_net::updater::download_and_apply_update(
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

pub(super) async fn run_install_content(
    ctx: &RuntimeContext,
    instance_id: InstanceId,
    platform: exm_core::model::ContentPlatform,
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

pub(super) async fn run_install_online_modpack(
    ctx: &RuntimeContext,
    platform: exm_core::model::ContentPlatform,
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

pub(super) async fn run_fetch_catalog_icons(ctx: &RuntimeContext, urls: Vec<String>) -> CoreResult<()> {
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

