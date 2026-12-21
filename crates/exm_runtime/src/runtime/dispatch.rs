//! Маршрутизація команд [`CoreCommand`] у відповідні сервіси та асинхронні обробники.

use exm_core::config::{load_global_config, save_global_config};
use exm_core::contract::{CoreCommand, CoreEvent};
use exm_core::error::{CoreError, CoreResult};
use exm_core::instance::InstanceManager;
use exm_core::model::{ArtifactDestination, TaskId, TaskOutcome};

use crate::meta::MetaClient;

use super::handlers::{
    apply_account_skin, download_and_apply_online_skin, emit_accounts, run_check_updates,
    run_fetch_catalog_icons, run_install_content, run_install_gamemode, run_install_mangohud,
    run_install_online_modpack, run_install_update, run_join_by_invite, run_join_friend_world,
};
use super::launch_flow::{launch_instance, prepare_instance_full};
use super::{RuntimeContext, emit_instance_detail, emit_instances};

pub(super) async fn dispatch_command(cmd: CoreCommand, ctx: RuntimeContext) -> CoreResult<()> {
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
                exm_core::import::import_prism_instance(&source_dir, &ctx.paths.instances_dir())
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
            let url = exm_net::logs_upload::upload_to_mclogs(&ctx.http, &content).await?;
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
            Box::pin(run_resolve_download_artifact(&ctx, path)).await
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
            Box::pin(run_join_by_invite(&ctx, invite_code, instance_id)).await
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
        CoreCommand::GetFeedbackStatus => {
            let status = ctx.feedback.lock().await.status();
            let (active, detail) = match status {
                exm_net::feedback::FeedbackServiceStatus::Inactive => (false, None),
                exm_net::feedback::FeedbackServiceStatus::Configured { endpoint_url } => {
                    (true, Some(endpoint_url))
                }
            };
            ctx.sink
                .emit(CoreEvent::FeedbackStatus { active, detail })
                .await;
            Ok(())
        }
        CoreCommand::SubmitFeedback { topic, message } => {
            Box::pin(run_submit_feedback(&ctx, topic, message)).await
        }
        CoreCommand::PlanBatchInstall {
            instance_id,
            requests,
        } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let plan = Box::pin(port.plan_batch_install(instance_id, requests)).await?;
            ctx.sink
                .emit(CoreEvent::BatchInstallPlanReady {
                    plan: Box::new(plan),
                })
                .await;
            Ok(())
        }
        CoreCommand::ExecuteBatchInstall { plan } => {
            let instance_id = plan.instance_id;
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let installed_count = Box::pin(port.execute_batch_install(*plan)).await?;
            ctx.sink
                .emit(CoreEvent::BatchInstallCompleted {
                    instance_id,
                    installed_count,
                })
                .await;
            emit_instances(&ctx).await?;
            emit_instance_detail(&ctx, instance_id).await
        }
        CoreCommand::PreviewOptimizationPlan {
            instance_id,
            profile,
        } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let plan = Box::pin(port.preview_optimization_plan(instance_id, profile)).await?;
            ctx.sink
                .emit(CoreEvent::OptimizationPlanReady {
                    instance_id,
                    plan: Box::new(plan),
                })
                .await;
            Ok(())
        }
        CoreCommand::ApplyOptimizationPlan {
            instance_id,
            plan,
            apply_config_patches,
        } => {
            let port = ctx
                .services
                .mod_platform
                .as_ref()
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let (installed, already_present, unavailable) =
                Box::pin(port.apply_optimization_plan(instance_id, *plan, apply_config_patches))
                    .await?;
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
        CoreCommand::RestoreOptimizationBackup { instance_id } => {
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let restored_files = port.restore_optimization_backup(instance_id).await?;
            ctx.sink
                .emit(CoreEvent::OptimizationBackupRestored {
                    instance_id,
                    restored_files,
                })
                .await;
            Ok(())
        }
        CoreCommand::FindModSynergies { query } => {
            let platform = query.platform;
            let project_id = query.project_id.clone();
            let port = ctx
                .services
                .mod_platform
                .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
            let suggestions = Box::pin(port.find_mod_synergies(query)).await?;
            ctx.sink
                .emit(CoreEvent::ModSynergiesFound {
                    platform,
                    project_id,
                    suggestions,
                })
                .await;
            Ok(())
        }
        CoreCommand::ScanInstanceKeybinds { instance_id } => {
            let mgr = InstanceManager::new(ctx.paths.instances_dir());
            let cfg = mgr.load(instance_id).await?;
            let game_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name);
            let report =
                tokio::task::spawn_blocking(move || exm_core::keybinds::scan_game_dir(&game_dir))
                    .await
                    .unwrap_or_default();
            ctx.sink
                .emit(CoreEvent::InstanceKeybindsScanned {
                    instance_id,
                    report,
                })
                .await;
            Ok(())
        }
        CoreCommand::ListWorldSnapshots {
            instance_id,
            world_name,
        } => {
            let backup_root = ctx.paths.data_dir.join("backups").join(instance_id.to_string());
            let snapshots =
                exm_core::backup::list_snapshots(&backup_root, world_name.as_deref()).await?;
            ctx.sink
                .emit(CoreEvent::WorldSnapshotsListed {
                    instance_id,
                    snapshots,
                })
                .await;
            Ok(())
        }
        CoreCommand::CreateWorldSnapshot {
            instance_id,
            world_name,
            label,
        } => {
            Box::pin(run_create_world_snapshot(&ctx, instance_id, world_name, label)).await
        }
        CoreCommand::RestoreWorldSnapshot {
            instance_id,
            world_name,
            snapshot_id,
        } => {
            Box::pin(run_restore_world_snapshot(&ctx, instance_id, world_name, snapshot_id)).await
        }
        CoreCommand::ExportPassport { dest, options } => {
            let manifest =
                Box::pin(exm_core::passport::export_passport(&ctx.paths, &dest, &options)).await?;
            ctx.sink
                .emit(CoreEvent::PassportExported { dest, manifest })
                .await;
            Ok(())
        }
        CoreCommand::InspectPassport { path } => {
            let manifest = exm_core::passport::inspect_passport(&path).await?;
            ctx.sink
                .emit(CoreEvent::PassportInspected { path, manifest })
                .await;
            Ok(())
        }
        CoreCommand::ImportPassport { path, options } => {
            Box::pin(run_import_passport(&ctx, path, options)).await
        }
        CoreCommand::Shutdown => Ok(()),
        other => Err(CoreError::NotImplemented(other.name())),
    }
}

async fn run_submit_feedback(
    ctx: &RuntimeContext,
    topic: String,
    message: String,
) -> CoreResult<()> {
    let mut client = ctx.feedback.lock().await;
    if !client.is_active() {
        ctx.sink
            .emit(CoreEvent::FeedbackFailed {
                reason: "Сервіс фідбеку тимчасово не активний.".into(),
            })
            .await;
        return Ok(());
    }

    let identity = match exm_net::identity::load_or_create_identity(
        &ctx.paths.data_dir.join("identity.json"),
    )
    .await
    {
        Ok(id) => id,
        Err(err) => {
            ctx.sink
                .emit(CoreEvent::FeedbackFailed {
                    reason: err.to_string(),
                })
                .await;
            return Ok(());
        }
    };

    match client
        .send(&ctx.http, &identity, exm_core::CORE_VERSION, &topic, &message)
        .await
    {
        Ok(receipt) => {
            ctx.sink
                .emit(CoreEvent::FeedbackSubmitted { id: receipt.id })
                .await;
        }
        Err(err) => {
            ctx.sink
                .emit(CoreEvent::FeedbackFailed {
                    reason: err.to_string(),
                })
                .await;
        }
    }
    Ok(())
}

/// Розпізнає перехоплений артефакт і виконує криптографічну верифікацію `.jar` (#9)
/// із записом результату в `store/mods/verification.json` без блокування імпорту для `Unknown`.
async fn run_resolve_download_artifact(
    ctx: &RuntimeContext,
    path: std::path::PathBuf,
) -> CoreResult<()> {
    let port = ctx
        .services
        .mod_platform
        .as_ref()
        .ok_or(CoreError::ServiceUnavailable("mod_platform"))?;
    let (artifact, suggested_instances) = port.resolve_download_artifact(path.clone()).await?;

    let is_jar = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jar"));
    if is_jar && path.is_file() {
        let cf_key = load_global_config(&ctx.paths.config_file())
            .await
            .ok()
            .and_then(|c| c.effective_curseforge_api_key());
        if let Ok(report) =
            exm_catalog::verify::verify_jar_file(&path, &ctx.http, cf_key.as_deref()).await
        {
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown.jar")
                .to_owned();
            if let Some(ref sha256) = report.hashes.sha256 {
                let store_mods = ctx.paths.data_dir.join("store").join("mods");
                let _ = exm_catalog::verify::record_verification(
                    &store_mods,
                    sha256,
                    &file_name,
                    report.status.clone(),
                )
                .await;
            }
            let ver_info = match &report.status {
                exm_catalog::verify::VerificationStatus::Verified {
                    platform,
                    algorithm,
                    ..
                } => {
                    tracing::info!(
                        file = %file_name,
                        ?platform,
                        algorithm,
                        "Верифікація .jar: підтверджено"
                    );
                    exm_core::model::ArtifactVerificationInfo {
                        artifact_id: artifact.id,
                        status: exm_core::model::ArtifactVerificationState::Verified,
                        platform: Some(format!("{platform:?}")),
                        algorithm: Some(algorithm.clone()),
                        detail: None,
                    }
                }
                exm_catalog::verify::VerificationStatus::Unknown { reason } => {
                    tracing::warn!(
                        file = %file_name,
                        reason,
                        "Верифікація .jar: невідомий файл (імпорт дозволено)"
                    );
                    exm_core::model::ArtifactVerificationInfo {
                        artifact_id: artifact.id,
                        status: exm_core::model::ArtifactVerificationState::Unknown,
                        platform: None,
                        algorithm: None,
                        detail: Some(reason.clone()),
                    }
                }
                exm_catalog::verify::VerificationStatus::Mismatch {
                    platform,
                    algorithm,
                    expected,
                    actual,
                } => {
                    tracing::warn!(
                        file = %file_name,
                        ?platform,
                        algorithm,
                        expected,
                        actual,
                        "УВАГА: невідповідність хешу .jar!"
                    );
                    exm_core::model::ArtifactVerificationInfo {
                        artifact_id: artifact.id,
                        status: exm_core::model::ArtifactVerificationState::Mismatch,
                        platform: Some(format!("{platform:?}")),
                        algorithm: Some(algorithm.clone()),
                        detail: Some(format!("очікувалось {expected}, отримано {actual}")),
                    }
                }
            };
            ctx.sink
                .emit(CoreEvent::ArtifactVerificationReady { info: ver_info })
                .await;
        }
    }

    ctx.sink
        .emit(CoreEvent::ArtifactIntercepted {
            artifact: Box::new(artifact),
            suggested_instances,
        })
        .await;
    Ok(())
}

async fn run_create_world_snapshot(
    ctx: &RuntimeContext,
    instance_id: exm_core::model::InstanceId,
    world_name: String,
    label: Option<String>,
) -> CoreResult<()> {
    let mgr = InstanceManager::new(ctx.paths.instances_dir());
    let cfg = mgr.load(instance_id).await?;
    let saves_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name).join("saves");
    let world_dir = exm_core::fs::safe_join(&saves_dir, std::path::Path::new(&world_name))?;
    let backup_root = ctx.paths.data_dir.join("backups").join(instance_id.to_string());
    let snapshot =
        exm_core::backup::create_snapshot(&backup_root, &world_dir, &world_name, label).await?;
    ctx.sink
        .emit(CoreEvent::WorldSnapshotCreated {
            instance_id,
            snapshot,
        })
        .await;
    if let Ok(snapshots) = exm_core::backup::list_snapshots(&backup_root, Some(&world_name)).await {
        ctx.sink
            .emit(CoreEvent::WorldSnapshotsListed {
                instance_id,
                snapshots,
            })
            .await;
    }
    Ok(())
}

async fn run_restore_world_snapshot(
    ctx: &RuntimeContext,
    instance_id: exm_core::model::InstanceId,
    world_name: String,
    snapshot_id: String,
) -> CoreResult<()> {
    let mgr = InstanceManager::new(ctx.paths.instances_dir());
    let cfg = mgr.load(instance_id).await?;
    let saves_dir = mgr.instance_dir(instance_id).join(&cfg.game_dir_name).join("saves");
    let dest_world_dir = exm_core::fs::safe_join(&saves_dir, std::path::Path::new(&world_name))?;
    let backup_root = ctx.paths.data_dir.join("backups").join(instance_id.to_string());
    let snapshot =
        exm_core::backup::restore_snapshot(&backup_root, &snapshot_id, &dest_world_dir).await?;
    ctx.sink
        .emit(CoreEvent::WorldSnapshotRestored {
            instance_id,
            snapshot,
        })
        .await;
    Ok(())
}

/// Імпортує `.exmpass` (#11) і перезавантажує всі залежні підсистеми
/// (глобальний конфіг, Гардероб, інстанси та соціальний профіль).
async fn run_import_passport(
    ctx: &RuntimeContext,
    path: std::path::PathBuf,
    options: exm_core::passport::PassportImportOptions,
) -> CoreResult<()> {
    let report = exm_core::passport::import_passport(&ctx.paths, &path, &options).await?;

    if report.manifest.includes_config
        && !report.skipped_existing_config
        && let Ok(cfg) = load_global_config(&ctx.paths.config_file()).await
    {
        if let Some(mp) = &ctx.services.mod_platform {
            let _ = mp
                .configure(
                    cfg.effective_curseforge_api_key(),
                    cfg.watched_dirs.clone(),
                    cfg.interceptor_enabled,
                )
                .await;
        }
        ctx.sink
            .emit(CoreEvent::GlobalConfigLoaded {
                config: Box::new(cfg),
            })
            .await;
    }

    if report.manifest.skin_count > 0 || report.manifest.cape_count > 0 {
        let wardrobe_mgr = crate::skins::WardrobeManager::new(ctx.paths.clone());
        if let Ok(wardrobe) = wardrobe_mgr.load().await {
            ctx.sink.emit(CoreEvent::WardrobeLoaded { wardrobe }).await;
        }
    }

    if !report.instance_ids.is_empty() {
        let _ = emit_instances(ctx).await;
    }

    if (report.identity_restored || report.manifest.includes_friends)
        && let Some(sn) = &ctx.services.social_net
        && let Ok((friend_code, friends)) = sn.get_identity_and_friends().await
    {
        ctx.sink
            .emit(CoreEvent::LocalIdentityLoaded { friend_code })
            .await;
        ctx.sink
            .emit(CoreEvent::FriendsPresenceUpdated { friends })
            .await;
    }

    ctx.sink
        .emit(CoreEvent::PassportImported { report })
        .await;
    Ok(())
}

