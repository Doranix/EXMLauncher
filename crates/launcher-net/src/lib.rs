//! # launcher-net
//!
//! Мережевий шар EXMLauncher: синхронізація модів (Фаза 3),
//! ідентичність/друзі/Presence/тунелі (Фаза 4) та виділені сервери (Фаза 5).

pub mod identity;
pub mod mod_sync;
pub mod p2p;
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
    AccessMode, FriendCode, FriendNode, FriendshipState, InstanceId, NodeId, OpenWorld,
    PresenceStatus, ServerConfig, ServerId, SyncManifest, SyncPlan, SyncPlanId, WorldSessionId,
};
use launcher_core::net_job::build_http_client;
use launcher_core::paths::AppPaths;
use launcher_core::ports::{ModSyncPort, ServerPort, SocialNetPort};
use launcher_core::runtime::EventSink;

use crate::identity::{
    InviteToken, LocalIdentity, friend_from_code, load_friends, load_or_create_identity,
    save_friends, save_identity,
};
use crate::mod_sync::{
    compute_sync_diff, execute_sync_plan, fetch_manifest_from_host, generate_sync_manifest,
    rollback_sync,
};
use crate::p2p::{GlobalP2pNode, SocialPacket};
use crate::server_mgr::{RunningServer, create_server_from_instance, list_servers, start_server};
use crate::social::{HostedSession, spawn_lan_discovery, start_host_tunnel, start_local_tunnel_forward};

/// Спільний мережевий контекст для Mod Sync та Social Net (глобальний `iroh` P2P + LAN фолбек).
#[derive(Clone)]
pub struct NetHub {
    pub paths: AppPaths,
    pub http: reqwest::Client,
    /// Глобальний P2P/Relay вузол `iroh` (спільний для друзів, тунелів і Mod Sync, #18/#20).
    pub p2p: Arc<RwLock<Option<GlobalP2pNode>>>,
    /// Реєстр 32-байтних Ed25519 ключів відомих вузлів (`NodeId -> PublicKey`) для глобального P2P.
    pub peer_pubkeys: Arc<RwLock<HashMap<NodeId, [u8; 32]>>>,
    /// Додаткові LAN-адреси як локальний фолбек.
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
            p2p: Arc::new(RwLock::new(None)),
            peer_pubkeys: Arc::new(RwLock::new(HashMap::new())),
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
                // 1. Первинно — глобальна P2P/Relay мережа `iroh` (#18, #20)!
                let p2p_opt = self.hub.p2p.read().await.clone();
                let mut pub_opt = self.hub.peer_pubkeys.read().await.get(&host).copied();
                if pub_opt.is_none()
                    && let Ok(friends) = load_friends(&self.hub.paths.data_dir.join("friends.json")).await
                    && let Some(f) = friends.into_iter().find(|f| f.node_id == host)
                {
                    self.hub
                        .peer_pubkeys
                        .write()
                        .await
                        .insert(host.clone(), f.public_key);
                    pub_opt = Some(f.public_key);
                }

                let mut p2p_err: Option<CoreError> = None;
                let fetched_p2p = if let (Some(p2p), Some(pk)) = (p2p_opt, pub_opt) {
                    match p2p.fetch_manifest_from_peer(&pk).await {
                        Ok(m) => Some(m),
                        Err(e) => {
                            p2p_err = Some(e);
                            None
                        }
                    }
                } else {
                    None
                };

                if let Some(m) = fetched_p2p {
                    m
                } else if let Some(endpoint) =
                    self.hub.peer_endpoints.read().await.get(&host).cloned()
                {
                    // 2. Додатковий локальний LAN-фолбек
                    fetch_manifest_from_host(&endpoint).await?
                } else if let Some(err) = p2p_err {
                    return Err(err);
                } else {
                    return Err(CoreError::SyncConflict(
                        "Хост недоступний для отримання списку модів — переконайтеся, що друг онлайн і відкрив світ у вкладці «Друзі»."
                            .into(),
                    ));
                }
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
        let p2p_opt = self.hub.p2p.read().await.clone();
        let pub_opt = self.hub.peer_pubkeys.read().await.get(&plan.host).copied();
        let endpoint = self.hub.peer_endpoints.read().await.get(&plan.host).cloned();
        let sink = self.hub.sink.read().await.clone();
        let p2p_ref = match (p2p_opt.as_ref(), pub_opt) {
            (Some(p2p), Some(pk)) => Some((p2p, pk)),
            _ => None,
        };

        execute_sync_plan(
            &self.hub.paths.instances_dir(),
            &self.hub.paths.mod_store_dir(),
            &self.hub.http,
            &plan,
            p2p_ref,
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

/// Повна реалізація [`SocialNetPort`] (Фаза 4 + Глобальний P2P/Relay `iroh`).
pub struct SocialNetService {
    hub: NetHub,
    identity: Arc<RwLock<Option<LocalIdentity>>>,
    friends: Arc<RwLock<Vec<FriendNode>>>,
    hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
    detected_lan_ports: Arc<RwLock<HashMap<InstanceId, u16>>>,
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
            detected_lan_ports: Arc::new(RwLock::new(HashMap::new())),
            discovery_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    async fn ensure_loaded(&self) -> CoreResult<LocalIdentity> {
        if let Some(id) = self.identity.read().await.clone() {
            return Ok(id);
        }
        let id = load_or_create_identity(&self.hub.paths.data_dir.join("identity.json")).await?;
        let loaded_friends = load_friends(&self.hub.paths.data_dir.join("friends.json")).await?;
        {
            let mut pk_map = self.hub.peer_pubkeys.write().await;
            for f in &loaded_friends {
                pk_map.insert(f.node_id.clone(), f.public_key);
            }
        }
        *self.identity.write().await = Some(id.clone());
        *self.friends.write().await = loaded_friends;
        Ok(id)
    }

    async fn ensure_p2p(&self) -> Option<GlobalP2pNode> {
        if let Some(node) = self.hub.p2p.read().await.clone() {
            return Some(node);
        }
        let ident = self.ensure_loaded().await.ok()?;
        match GlobalP2pNode::bind(&ident).await {
            Ok(node) => {
                *self.hub.p2p.write().await = Some(node.clone());
                if let Some(sink) = self.hub.sink.read().await.clone() {
                    let ff = self.hub.paths.data_dir.join("friends.json");
                    node.spawn_accept_loop(
                        Arc::clone(&self.identity),
                        Arc::clone(&self.friends),
                        Arc::clone(&self.hosted),
                        ff.clone(),
                        sink.clone(),
                    );
                    node.spawn_sync_loop(
                        Arc::clone(&self.identity),
                        Arc::clone(&self.friends),
                        Arc::clone(&self.hosted),
                        ff,
                        sink,
                    );
                }
                Some(node)
            }
            Err(err) => {
                tracing::warn!(%err, "launcher-net: глобальний P2P недоступний, залишаємось у LAN-режимі");
                None
            }
        }
    }

    async fn emit_friends(&self) {
        let friends = self.friends.read().await.clone();
        {
            let mut pk_map = self.hub.peer_pubkeys.write().await;
            for f in &friends {
                pk_map.insert(f.node_id.clone(), f.public_key);
            }
        }
        if let Some(sink) = self.hub.sink.read().await.clone() {
            sink.emit(CoreEvent::FriendsPresenceUpdated { friends }).await;
        }
    }
}

#[async_trait]
impl SocialNetPort for SocialNetService {
    async fn add_friend(&self, code: FriendCode) -> CoreResult<()> {
        let local = self.ensure_loaded().await?;
        let mut node = friend_from_code(code)?;
        if node.public_key == local.public_key {
            return Err(CoreError::InvalidConfig(
                "Не можна додати власний Friend Code у друзі.".into(),
            ));
        }

        let target_pub = node.public_key;
        let target_id = node.node_id.clone();
        let target_name = node.display_name.clone();
        let mut auto_accept = false;

        {
            let mut list = self.friends.write().await;
            if let Some(existing) = list
                .iter_mut()
                .find(|f| f.node_id == target_id || f.public_key == target_pub)
            {
                match existing.relation {
                    FriendshipState::Accepted => {
                        return Err(CoreError::InvalidConfig(
                            "Цей гравець уже у вашому списку друзів.".into(),
                        ));
                    }
                    FriendshipState::IncomingPending => {
                        existing.relation = FriendshipState::Accepted;
                        existing.presence = PresenceStatus::Online;
                        auto_accept = true;
                    }
                    FriendshipState::OutgoingPending => {}
                }
            } else {
                node.relation = FriendshipState::OutgoingPending;
                list.push(node);
            }
            save_friends(&self.hub.paths.data_dir.join("friends.json"), &list).await?;
        }
        self.emit_friends().await;

        // Надсилаємо реальний криптографічно підписаний запит (або підтвердження) через глобальну P2P-мережу iroh!
        let mut delivered_online = false;
        if let Some(p2p) = self.ensure_p2p().await {
            let pkt = if auto_accept {
                SocialPacket::FriendAccept {
                    display_name: local.display_name.clone(),
                    friend_code: local.friend_code.clone(),
                }
            } else {
                SocialPacket::FriendRequest {
                    display_name: local.display_name.clone(),
                    friend_code: local.friend_code.clone(),
                }
            };
            if let Ok(resp) = p2p.send_control(&target_pub, &pkt).await {
                delivered_online = true;
                if let Some(SocialPacket::FriendAccept {
                    display_name,
                    friend_code,
                }) = resp
                {
                    let mut list = self.friends.write().await;
                    if let Some(f) = list.iter_mut().find(|f| f.node_id == target_id) {
                        f.relation = FriendshipState::Accepted;
                        if !display_name.trim().is_empty() {
                            f.display_name = display_name;
                        }
                        f.friend_code = friend_code;
                        f.presence = PresenceStatus::Online;
                        f.last_seen = Some(chrono::Utc::now());
                    }
                    let _ = save_friends(&self.hub.paths.data_dir.join("friends.json"), &list).await;
                    drop(list);
                    self.emit_friends().await;
                }
            }
        }

        if let Some(sink) = self.hub.sink.read().await.clone() {
            sink.emit(CoreEvent::FriendRequestSent {
                display_name: target_name,
                delivered_online,
            })
            .await;
        }
        Ok(())
    }

    async fn accept_friend_request(&self, node_id: NodeId) -> CoreResult<()> {
        let local = self.ensure_loaded().await?;
        let target_pub = {
            let mut list = self.friends.write().await;
            let Some(f) = list.iter_mut().find(|f| f.node_id == node_id) else {
                return Err(CoreError::NotFound("Запит у друзі не знайдено".into()));
            };
            f.relation = FriendshipState::Accepted;
            f.presence = PresenceStatus::Online;
            f.last_seen = Some(chrono::Utc::now());
            let pk = f.public_key;
            save_friends(&self.hub.paths.data_dir.join("friends.json"), &list).await?;
            pk
        };
        self.emit_friends().await;

        if let Some(p2p) = self.ensure_p2p().await {
            let pkt = SocialPacket::FriendAccept {
                display_name: local.display_name,
                friend_code: local.friend_code,
            };
            tokio::spawn(async move {
                let _ = p2p.send_control(&target_pub, &pkt).await;
            });
        }
        Ok(())
    }

    async fn reject_friend_request(&self, node_id: NodeId) -> CoreResult<()> {
        let _ = self.ensure_loaded().await?;
        let target_pub = {
            let mut list = self.friends.write().await;
            let pk = list
                .iter()
                .find(|f| f.node_id == node_id)
                .map(|f| f.public_key);
            list.retain(|f| f.node_id != node_id);
            save_friends(&self.hub.paths.data_dir.join("friends.json"), &list).await?;
            pk
        };
        self.emit_friends().await;

        if let Some(pk) = target_pub
            && let Some(p2p) = self.ensure_p2p().await
        {
            tokio::spawn(async move {
                let _ = p2p.send_control(&pk, &SocialPacket::FriendReject).await;
            });
        }
        Ok(())
    }

    async fn set_display_name(&self, name: String) -> CoreResult<()> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let mut ident = self.ensure_loaded().await?;
        if ident.display_name != trimmed {
            ident.display_name = trimmed.to_owned();
            *self.identity.write().await = Some(ident.clone());
            let _ = save_identity(&self.hub.paths.data_dir.join("identity.json"), &ident).await;
        }
        Ok(())
    }

    async fn remove_friend(&self, node_id: NodeId) -> CoreResult<()> {
        let _ = self.ensure_loaded().await?;
        let target_pub = {
            let mut list = self.friends.write().await;
            let pk = list
                .iter()
                .find(|f| f.node_id == node_id)
                .map(|f| f.public_key);
            list.retain(|f| f.node_id != node_id);
            save_friends(&self.hub.paths.data_dir.join("friends.json"), &list).await?;
            pk
        };
        self.emit_friends().await;

        if let Some(pk) = target_pub
            && let Some(p2p) = self.ensure_p2p().await
        {
            tokio::spawn(async move {
                let _ = p2p.send_control(&pk, &SocialPacket::FriendRemove).await;
            });
        }
        Ok(())
    }

    async fn host_world(
        &self,
        instance_id: InstanceId,
        lan_port: u16,
        access: AccessMode,
    ) -> CoreResult<OpenWorld> {
        let ident = self.ensure_loaded().await?;
        let _ = self.ensure_p2p().await;
        // Якщо Minecraft уже відкрив LAN до натискання «Опублікувати світ» — підхоплюємо кешований порт (#27).
        let effective_port = self
            .detected_lan_ports
            .read()
            .await
            .get(&instance_id)
            .copied()
            .unwrap_or(lan_port);
        let session = start_host_tunnel(
            &self.hub.paths.instances_dir(),
            instance_id,
            effective_port,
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
        session_id: WorldSessionId,
        _instance_id: Option<InstanceId>,
    ) -> CoreResult<()> {
        let (local_port, host_name) = self.join_friend_world_tunnel(friend, session_id).await?;
        if let Some(sink) = self.hub.sink.read().await.clone() {
            sink.emit(CoreEvent::TunnelReady {
                local_port,
                host_name,
            })
            .await;
        }
        Ok(())
    }

    async fn join_friend_world_tunnel(
        &self,
        friend: NodeId,
        session_id: WorldSessionId,
    ) -> CoreResult<(u16, String)> {
        let friend_entry = self
            .friends
            .read()
            .await
            .iter()
            .find(|f| f.node_id == friend)
            .cloned();
        let host_name = friend_entry
            .as_ref()
            .map(|f| {
                f.open_world
                    .as_ref()
                    .map(|w| format!("{} ({})", w.world_name, f.display_name))
                    .unwrap_or_else(|| f.display_name.clone())
            })
            .unwrap_or_else(|| "Світ друга".into());

        // 1. Глобальний P2P/Relay тунель через `iroh` (працює через інтернет і NAT!)
        let mut p2p_error: Option<CoreError> = None;
        if let Some(ref f) = friend_entry
            && let Some(p2p) = self.ensure_p2p().await
        {
            match p2p
                .start_local_forward_to_peer(f.public_key, Some(session_id))
                .await
            {
                Ok(local_port) => return Ok((local_port, host_name)),
                Err(err) => p2p_error = Some(err),
            }
        }

        // 2. Фолбек: локальна LAN TCP-адреса (лише якщо вона відома)
        if let Some(endpoint) = self.hub.peer_endpoints.read().await.get(&friend).cloned()
            && let Ok(local_port) = start_local_tunnel_forward(endpoint).await
        {
            return Ok((local_port, host_name));
        }

        Err(p2p_error.unwrap_or_else(|| {
            CoreError::TunnelFailed(
                "Не вдалося підключитися до світу друга. Перевірте, чи друг онлайн і чи натиснув у Minecraft «Відкрити для мережі» (Open to LAN)."
                    .into(),
            )
        }))
    }

    async fn get_friend_world(
        &self,
        friend: NodeId,
        session_id: WorldSessionId,
    ) -> Option<OpenWorld> {
        let list = self.friends.read().await;
        list.iter()
            .find(|f| f.node_id == friend)
            .and_then(|f| f.open_world.clone())
            .filter(|w| w.session_id == session_id || session_id.0.is_nil())
    }

    async fn update_host_lan_port(&self, instance_id: InstanceId, port: u16) -> CoreResult<()> {
        self.detected_lan_ports.write().await.insert(instance_id, port);
        let sessions = self.hosted.read().await;
        for session in sessions.values() {
            if session.instance_id == instance_id || sessions.len() == 1 {
                session
                    .lan_port
                    .store(port, std::sync::atomic::Ordering::Relaxed);
                tracing::info!(
                    %instance_id,
                    port,
                    "launcher-net: автоматично оновлено локальний порт хост-тунелю з логів Minecraft"
                );
            }
        }
        Ok(())
    }

    async fn register_invite_host(&self, invite_code: &str) -> Option<NodeId> {
        let token = InviteToken::decode(invite_code).ok()?;
        if let Some(pk) = token.iroh_key_bytes() {
            self.hub
                .peer_pubkeys
                .write()
                .await
                .insert(token.node_id.clone(), pk);
        }
        self.hub
            .peer_endpoints
            .write()
            .await
            .insert(token.node_id.clone(), token.endpoint);
        Some(token.node_id)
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
            .insert(token.node_id.clone(), token.endpoint.clone());
        if let Some(pub_key) = token.iroh_key_bytes() {
            self.hub
                .peer_pubkeys
                .write()
                .await
                .insert(token.node_id.clone(), pub_key);
        }

        // 1. Спочатку пробуємо глобальний `iroh` P2P/Relay тунель!
        let mut p2p_err: Option<CoreError> = None;
        if let Some(pub_key) = token.iroh_key_bytes()
            && let Some(p2p) = self.ensure_p2p().await
        {
            match p2p
                .start_local_forward_to_peer(pub_key, Some(token.session_id))
                .await
            {
                Ok(local_port) => return Ok((local_port, token.world_name)),
                Err(err) => p2p_err = Some(err),
            }
        }

        // 2. Фолбек на прямий LAN TCP
        match start_local_tunnel_forward(token.endpoint).await {
            Ok(local_port) => Ok((local_port, token.world_name)),
            Err(lan_err) => Err(p2p_err.unwrap_or(lan_err)),
        }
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
                sink.clone(),
            );
            // Підіймаємо глобальний `iroh` P2P/Relay вузол у фоні (спільний у `NetHub` для Social + ModSync!)
            let ident_arc = Arc::clone(&self.identity);
            let friends_arc = Arc::clone(&self.friends);
            let hosted_arc = Arc::clone(&self.hosted);
            let p2p_arc = Arc::clone(&self.hub.p2p);
            let ff = self.hub.paths.data_dir.join("friends.json");
            tokio::spawn(async move {
                let Some(ident) = ident_arc.read().await.clone() else {
                    return;
                };
                match GlobalP2pNode::bind(&ident).await {
                    Ok(node) => {
                        *p2p_arc.write().await = Some(node.clone());
                        node.spawn_accept_loop(
                            Arc::clone(&ident_arc),
                            Arc::clone(&friends_arc),
                            Arc::clone(&hosted_arc),
                            ff.clone(),
                            sink.clone(),
                        );
                        node.spawn_sync_loop(ident_arc, friends_arc, hosted_arc, ff, sink);
                    }
                    Err(err) => {
                        tracing::warn!(%err, "launcher-net: фоновий запуск iroh P2P не вдався");
                    }
                }
            });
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
