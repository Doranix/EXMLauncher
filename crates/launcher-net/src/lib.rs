//! # launcher-net
//!
//! Мережевий шар EXMLauncher: синхронізація модів (Фаза 3),
//! ідентичність/друзі/Presence/тунелі (Фаза 4) та виділені сервери (Фаза 5).

pub mod identity;
pub mod mod_sync;
pub mod server_mgr;
pub mod social;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, RwLock};

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::model::{
    AccessMode, FriendCode, FriendNode, InstanceId, NodeId, OpenWorld, ServerConfig, ServerId,
    SyncManifest, SyncPlan, SyncPlanId, WorldSessionId,
};
use launcher_core::net_job::build_http_client;
use launcher_core::paths::AppPaths;
use launcher_core::ports::{ModSyncPort, ServerPort, SocialNetPort};
use launcher_core::runtime::EventSink;

use crate::identity::{
    InviteToken, LocalIdentity, friend_from_code, load_friends, load_or_create_identity,
    save_friends,
};
use crate::mod_sync::{
    compute_sync_diff, execute_sync_plan, fetch_manifest_from_host, generate_sync_manifest,
    rollback_sync,
};
use crate::server_mgr::{RunningServer, create_server_from_instance, list_servers, start_server};
use crate::social::{HostedSession, spawn_lan_discovery, start_host_tunnel, start_local_tunnel_forward};

/// Спільний мережевий контекст для Mod Sync та Social Net (обмін peer endpoints).
#[derive(Clone)]
pub struct NetHub {
    pub paths: AppPaths,
    pub http: reqwest::Client,
    pub peer_endpoints: Arc<RwLock<HashMap<NodeId, String>>>,
    pub sink: Arc<RwLock<Option<EventSink>>>,
}

impl NetHub {
    pub fn new(paths: AppPaths) -> Self {
        let http = build_http_client(Duration::from_secs(15))
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            paths,
            http,
            peer_endpoints: Arc::new(RwLock::new(HashMap::new())),
            sink: Arc::new(RwLock::new(None)),
        }
    }
}

/// Повна реалізація [`ModSyncPort`] (Фаза 3).
pub struct ModSyncService {
    hub: NetHub,
    plans: Arc<RwLock<HashMap<SyncPlanId, SyncPlan>>>,
}

impl Default for ModSyncService {
    fn default() -> Self {
        Self::new()
    }
}

impl ModSyncService {
    pub fn new() -> Self {
        let paths = AppPaths::discover().unwrap_or_else(|_| AppPaths::from_root(PathBuf::from(".")));
        Self::with_hub(NetHub::new(paths))
    }

    pub fn with_hub(hub: NetHub) -> Self {
        Self {
            hub,
            plans: Arc::new(RwLock::new(HashMap::new())),
        }
    }
}

#[async_trait]
impl ModSyncPort for ModSyncService {
    async fn compute_diff(
        &self,
        instance_id: InstanceId,
        host: NodeId,
        manifest: Option<SyncManifest>,
    ) -> CoreResult<SyncPlan> {
        let remote_manifest = match manifest {
            Some(m) => m,
            None => {
                let endpoint = self
                    .hub
                    .peer_endpoints
                    .read()
                    .await
                    .get(&host)
                    .cloned()
                    .ok_or_else(|| {
                        CoreError::SyncConflict("невідома адреса хоста для отримання sync-manifest".into())
                    })?;
                fetch_manifest_from_host(&endpoint).await?
            }
        };

        let plan = compute_sync_diff(
            &self.hub.paths.instances_dir(),
            instance_id,
            host,
            &remote_manifest,
        )
        .await?;
        self.plans.write().await.insert(plan.id, plan.clone());
        Ok(plan)
    }

    async fn execute_sync(&self, plan_id: SyncPlanId) -> CoreResult<InstanceId> {
        let plan = self
            .plans
            .write()
            .await
            .remove(&plan_id)
            .ok_or_else(|| CoreError::NotFound("план синхронізації не знайдено".into()))?;
        let endpoint = self.hub.peer_endpoints.read().await.get(&plan.host).cloned();
        let sink = self.hub.sink.read().await.clone();

        execute_sync_plan(
            &self.hub.paths.instances_dir(),
            &self.hub.paths.mod_store_dir(),
            &self.hub.http,
            &plan,
            endpoint.as_deref(),
            sink.as_ref(),
        )
        .await
    }

    async fn rollback_sync(&self, instance_id: InstanceId) -> CoreResult<()> {
        rollback_sync(&self.hub.paths.instances_dir(), instance_id).await
    }

    async fn generate_manifest(&self, instance_id: InstanceId) -> CoreResult<(SyncManifest, String)> {
        generate_sync_manifest(&self.hub.paths.instances_dir(), instance_id).await
    }

    async fn attach_sink(&self, sink: EventSink) -> CoreResult<()> {
        *self.hub.sink.write().await = Some(sink);
        Ok(())
    }
}

/// Повна реалізація [`SocialNetPort`] (Фаза 4).
pub struct SocialNetService {
    hub: NetHub,
    identity: Arc<RwLock<Option<LocalIdentity>>>,
    friends: Arc<RwLock<Vec<FriendNode>>>,
    hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
    discovery_started: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for SocialNetService {
    fn default() -> Self {
        Self::new()
    }
}

impl SocialNetService {
    pub fn new() -> Self {
        let paths = AppPaths::discover().unwrap_or_else(|_| AppPaths::from_root(PathBuf::from(".")));
        Self::with_hub(NetHub::new(paths))
    }

    pub fn with_hub(hub: NetHub) -> Self {
        Self {
            hub,
            identity: Arc::new(RwLock::new(None)),
            friends: Arc::new(RwLock::new(Vec::new())),
            hosted: Arc::new(RwLock::new(HashMap::new())),
            discovery_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    async fn ensure_loaded(&self) -> CoreResult<LocalIdentity> {
        if let Some(id) = self.identity.read().await.clone() {
            return Ok(id);
        }
        let id = load_or_create_identity(&self.hub.paths.data_dir.join("identity.json")).await?;
        let loaded_friends = load_friends(&self.hub.paths.data_dir.join("friends.json")).await?;
        *self.identity.write().await = Some(id.clone());
        *self.friends.write().await = loaded_friends;
        Ok(id)
    }

    async fn emit_friends(&self) {
        if let Some(sink) = self.hub.sink.read().await.clone() {
            let friends = self.friends.read().await.clone();
            sink.emit(CoreEvent::FriendsPresenceUpdated { friends }).await;
        }
    }
}

#[async_trait]
impl SocialNetPort for SocialNetService {
    async fn add_friend(&self, code: FriendCode) -> CoreResult<()> {
        let _ = self.ensure_loaded().await?;
        let node = friend_from_code(code)?;
        let mut list = self.friends.write().await;
        if !list.iter().any(|f| f.friend_code == node.friend_code) {
            list.push(node);
            save_friends(&self.hub.paths.data_dir.join("friends.json"), &list).await?;
        }
        drop(list);
        self.emit_friends().await;
        Ok(())
    }

    async fn remove_friend(&self, node_id: NodeId) -> CoreResult<()> {
        let _ = self.ensure_loaded().await?;
        let mut list = self.friends.write().await;
        list.retain(|f| f.node_id != node_id);
        save_friends(&self.hub.paths.data_dir.join("friends.json"), &list).await?;
        drop(list);
        self.emit_friends().await;
        Ok(())
    }

    async fn host_world(
        &self,
        instance_id: InstanceId,
        lan_port: u16,
        access: AccessMode,
    ) -> CoreResult<OpenWorld> {
        let ident = self.ensure_loaded().await?;
        let session = start_host_tunnel(
            &self.hub.paths.instances_dir(),
            instance_id,
            lan_port,
            access,
            &ident,
        )
        .await?;
        let world = session.world.clone();
        let invite_code = session.invite_code.clone();
        let session_id = world.session_id;
        self.hosted.write().await.insert(session_id, session);

        if let Some(sink) = self.hub.sink.read().await.clone() {
            sink.emit(CoreEvent::HostInviteReady {
                session_id,
                invite_code,
            })
            .await;
        }
        Ok(world)
    }

    async fn stop_hosting(&self, session_id: WorldSessionId) -> CoreResult<()> {
        if let Some(session) = self.hosted.write().await.remove(&session_id) {
            session.cancel.cancel();
        }
        Ok(())
    }

    async fn join_friend_world(
        &self,
        friend: NodeId,
        _session_id: WorldSessionId,
        _instance_id: Option<InstanceId>,
    ) -> CoreResult<()> {
        let endpoint = self
            .hub
            .peer_endpoints
            .read()
            .await
            .get(&friend)
            .cloned()
            .ok_or_else(|| {
                CoreError::TunnelFailed(
                    "невідома мережева адреса друга — попросіть код запрошення EXM-JOIN-…".into(),
                )
            })?;
        let local_port = start_local_tunnel_forward(endpoint).await?;
        if let Some(sink) = self.hub.sink.read().await.clone() {
            sink.emit(CoreEvent::TunnelReady {
                local_port,
                host_name: "Світ друга".into(),
            })
            .await;
        }
        Ok(())
    }

    async fn get_identity_and_friends(&self) -> CoreResult<(FriendCode, Vec<FriendNode>)> {
        let id = self.ensure_loaded().await?;
        let friends = self.friends.read().await.clone();
        Ok((id.friend_code, friends))
    }

    async fn join_by_invite_code(&self, invite_code: String) -> CoreResult<(u16, String)> {
        let token = InviteToken::decode(&invite_code)?;
        self.hub
            .peer_endpoints
            .write()
            .await
            .insert(token.node_id, token.endpoint.clone());
        let local_port = start_local_tunnel_forward(token.endpoint).await?;
        Ok((local_port, token.world_name))
    }

    async fn attach_sink(&self, sink: EventSink) -> CoreResult<()> {
        *self.hub.sink.write().await = Some(sink.clone());
        let _ = self.ensure_loaded().await;
        if !self
            .discovery_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            spawn_lan_discovery(
                Arc::clone(&self.identity),
                Arc::clone(&self.hosted),
                Arc::clone(&self.friends),
                Arc::clone(&self.hub.peer_endpoints),
                sink,
            );
        }
        Ok(())
    }
}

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
