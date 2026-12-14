//! Глобальна P2P/Relay мережа EXMLauncher поверх `iroh` (QUIC + NAT hole-punching + DERP-релеї):
//! - Взаємні криптографічно автентифіковані запити у друзі (`FriendRequest` / `Accept` / `Reject` / `Remove`);
//! - Живий глобальний Presence (`Online` / `Hosting` + `OpenWorld`) і автодоставка відкладених запитів;
//! - Глобальний тунель Minecraft (`0x01`), віддача `sync-manifest.json` (`0x02`) та файлів Mod Sync (`0x03`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::Utc;
use iroh::endpoint::presets;
use iroh::{Endpoint, PublicKey};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::safe_join;
use launcher_core::model::{
    AccessMode, FriendCode, FriendNode, FriendshipState, NodeId, OpenWorld, PresenceStatus,
    SyncManifest, WorldSessionId,
};
use launcher_core::runtime::EventSink;

use crate::identity::{LocalIdentity, derive_friend_code, save_friends};
use crate::social::{HostedSession, connect_local_game};

/// ALPN-ідентифікатор глобального протоколу друзів і тунелю EXMLauncher.
pub const SOCIAL_ALPN: &[u8] = b"exmlauncher/social/1";

const TAG_GAME_TUNNEL: u8 = 0x01;
const TAG_SYNC_MANIFEST: u8 = 0x02;
const TAG_SYNC_FILE: u8 = 0x03;
const TAG_CONTROL_RPC: u8 = 0x10;

const MAX_CONTROL_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SocialPacket {
    FriendRequest {
        display_name: String,
        friend_code: FriendCode,
    },
    FriendAccept {
        display_name: String,
        friend_code: FriendCode,
    },
    FriendReject,
    FriendRemove,
    PresencePing {
        display_name: String,
        open_world: Option<OpenWorld>,
    },
    PresencePong {
        display_name: String,
        open_world: Option<OpenWorld>,
    },
    /// Перевірка готовності хоста і відкритого локального порту гри перед стартом Minecraft (#16).
    TunnelProbe {
        session_id: Option<WorldSessionId>,
    },
    TunnelProbeResp {
        ok: bool,
        reason: Option<String>,
    },
    AckPending,
}

/// Активний глобальний P2P-вузол (`iroh::Endpoint`).
#[derive(Clone)]
pub struct GlobalP2pNode {
    endpoint: Endpoint,
}

impl GlobalP2pNode {
    /// Піднімає глобальний `iroh::Endpoint` із ключем Ed25519 з `LocalIdentity` та `presets::N0`
    /// (автоматичне DNS/Pkarr-виявлення, NAT hole-punching та публічні DERP-релеї).
    pub async fn bind(identity: &LocalIdentity) -> CoreResult<Self> {
        let secret_key = identity.iroh_secret_key()?;
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .alpns(vec![SOCIAL_ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| {
                CoreError::TunnelFailed(format!("не вдалося ініціалізувати P2P-вузол iroh: {e}"))
            })?;
        // Даємо вузлу до 4 с підключитися до найближчого DERP-релею та опублікувати маршрут (#16).
        let _ = tokio::time::timeout(Duration::from_secs(4), endpoint.online()).await;
        tracing::info!(endpoint_id = %endpoint.id(), "launcher-net: глобальний P2P/Relay вузол запущено");
        Ok(Self { endpoint })
    }

    /// Завантажує `sync-manifest.json` віддаленого хоста поверх глобального `iroh` QUIC (#18).
    pub async fn fetch_manifest_from_peer(&self, target_pub: &[u8; 32]) -> CoreResult<SyncManifest> {
        let pk = PublicKey::from_bytes(target_pub)
            .map_err(|e| CoreError::InvalidConfig(format!("некоректний ключ хоста: {e}")))?;
        let ep = self.endpoint.clone();
        tokio::time::timeout(Duration::from_secs(15), async move {
            let conn = ep
                .connect(pk, SOCIAL_ALPN)
                .await
                .map_err(|e| CoreError::TunnelFailed(format!("не вдалося з'єднатися з хостом: {e}")))?;
            let (mut send, mut recv) = conn
                .open_bi()
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            send.write_all(&[TAG_SYNC_MANIFEST])
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            let _ = send.finish();

            let mut len_buf = [0u8; 4];
            recv.read_exact(&mut len_buf)
                .await
                .map_err(|_| {
                    CoreError::SyncConflict(
                        "хост не повернув sync-manifest (переконайтеся, що світ відкрито у вкладці «Друзі»)"
                            .into(),
                    )
                })?;
            let len = u32::from_be_bytes(len_buf) as usize;
            if len == 0 || len > 16 * 1024 * 1024 {
                return Err(CoreError::InvalidManifest(
                    "некоректний розмір sync-manifest від хоста".into(),
                ));
            }
            let mut buf = vec![0u8; len];
            recv.read_exact(&mut buf)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            Ok(serde_json::from_slice(&buf)?)
        })
        .await
        .map_err(|_| {
            CoreError::Timeout("таймаут отримання списку модів від хоста через P2P".into())
        })?
    }

    /// Завантажує файл моду/конфігу напряму з хоста через глобальний `iroh` QUIC (#18).
    pub async fn fetch_file_from_peer(
        &self,
        target_pub: &[u8; 32],
        rel_path: &str,
    ) -> CoreResult<Vec<u8>> {
        let pk = PublicKey::from_bytes(target_pub)
            .map_err(|e| CoreError::InvalidConfig(format!("некоректний ключ хоста: {e}")))?;
        let path_bytes = rel_path.as_bytes().to_vec();
        let path_len = u16::try_from(path_bytes.len())
            .map_err(|_| CoreError::InvalidConfig("занадто довгий шлях".into()))?;
        let ep = self.endpoint.clone();

        tokio::time::timeout(Duration::from_secs(45), async move {
            let conn = ep
                .connect(pk, SOCIAL_ALPN)
                .await
                .map_err(|e| CoreError::TunnelFailed(format!("P2P-файл від хоста: {e}")))?;
            let (mut send, mut recv) = conn
                .open_bi()
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            send.write_all(&[TAG_SYNC_FILE])
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            send.write_all(&path_len.to_be_bytes())
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            send.write_all(&path_bytes)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            let _ = send.finish();

            let mut status = [0u8; 1];
            recv.read_exact(&mut status)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            if status[0] != 0 {
                return Err(CoreError::NotFound(format!(
                    "хост не зміг віддати файл {rel_path}"
                )));
            }
            let mut size_buf = [0u8; 8];
            recv.read_exact(&mut size_buf)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            let size = u64::from_be_bytes(size_buf) as usize;
            if size > 128 * 1024 * 1024 {
                return Err(CoreError::InvalidManifest("файл від хоста занадто великий".into()));
            }
            let mut data = vec![0u8; size];
            recv.read_exact(&mut data)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            Ok(data)
        })
        .await
        .map_err(|_| CoreError::Timeout(format!("таймаут завантаження {rel_path} із хоста")))?
    }

    /// Надсилає контрольний RPC-пакет віддаленому вузлу (таймаут 8 с) і повертає відповідь.
    pub async fn send_control(
        &self,
        target_pub: &[u8; 32],
        packet: &SocialPacket,
    ) -> CoreResult<Option<SocialPacket>> {
        let pk = PublicKey::from_bytes(target_pub)
            .map_err(|e| CoreError::InvalidConfig(format!("некоректний Ed25519 ключ: {e}")))?;
        let ep = self.endpoint.clone();
        let pkt = packet.clone();

        tokio::time::timeout(Duration::from_secs(8), async move {
            let conn = ep
                .connect(pk, SOCIAL_ALPN)
                .await
                .map_err(|e| CoreError::TunnelFailed(format!("P2P з'єднання: {e}")))?;
            let (mut send, mut recv) = conn
                .open_bi()
                .await
                .map_err(|e| CoreError::TunnelFailed(format!("P2P потік: {e}")))?;

            send.write_all(&[TAG_CONTROL_RPC])
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            write_control_frame(&mut send, &pkt).await?;
            let _ = send.finish();

            let resp = read_control_frame(&mut recv).await.ok();
            Ok(resp)
        })
        .await
        .map_err(|_| CoreError::Timeout("друг зараз офлайн або не відповідає".into()))?
    }

    /// Підіймає локальний TCP-порт `127.0.0.1:<local_port>`, який прокидає Minecraft-трафік
    /// через глобальний `iroh` P2P/Relay тунель до відкритого світу друга.
    pub async fn start_local_forward_to_peer(
        &self,
        target_pub: [u8; 32],
        session_id: Option<WorldSessionId>,
    ) -> CoreResult<u16> {
        let pk = PublicKey::from_bytes(&target_pub)
            .map_err(|e| CoreError::InvalidConfig(format!("некоректний ключ хоста: {e}")))?;

        // 1. Попередньо перевіряємо через TunnelProbe, чи справді відкритий світ і чи слухає порт Minecraft (#16).
        if let Ok(Some(SocialPacket::TunnelProbeResp { ok: false, reason })) = self
            .send_control(&target_pub, &SocialPacket::TunnelProbe { session_id })
            .await
        {
            return Err(CoreError::TunnelFailed(reason.unwrap_or_else(|| {
                "Світ хоста недоступний — переконайтеся, що хост натиснув «Відкрити для мережі» (Open to LAN) у Minecraft.".into()
            })));
        }

        // 2. Встановлюємо первинне QUIC-з'єднання до хоста.
        let initial_conn = tokio::time::timeout(
            Duration::from_secs(12),
            self.endpoint.connect(pk, SOCIAL_ALPN),
        )
        .await
        .map_err(|_| {
            CoreError::TunnelFailed(
                "Не вдалося підключитися до світу друга (таймаут P2P/Relay — перевірте, чи відкритий світ)."
                    .into(),
            )
        })?
        .map_err(|e| CoreError::TunnelFailed(format!("не вдалося підключитися до хоста: {e}")))?;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| CoreError::TunnelFailed(format!("локальний форвард: {e}")))?;
        let local_port = listener
            .local_addr()
            .map_err(|e| CoreError::TunnelFailed(e.to_string()))?
            .port();

        let ep = self.endpoint.clone();
        let shared_conn = Arc::new(RwLock::new(Some(initial_conn)));
        let sid_bytes: [u8; 16] = session_id
            .map(|s| *s.0.as_bytes())
            .unwrap_or([0u8; 16]);

        tokio::spawn(async move {
            while let Ok((mut client_tcp, _)) = listener.accept().await {
                let ep_c = ep.clone();
                let shared_c = Arc::clone(&shared_conn);
                tokio::spawn(async move {
                    let conn = {
                        let existing = shared_c.read().await.clone();
                        match existing {
                            Some(c) if c.close_reason().is_none() => c,
                            _ => match ep_c.connect(pk, SOCIAL_ALPN).await {
                                Ok(new_c) => {
                                    *shared_c.write().await = Some(new_c.clone());
                                    new_c
                                }
                                Err(_) => return,
                            },
                        }
                    };

                    let Ok((mut q_send, mut q_recv)) = conn.open_bi().await else {
                        // Спроба перепідключення при розриві QUIC-сесії
                        let Ok(new_c) = ep_c.connect(pk, SOCIAL_ALPN).await else {
                            return;
                        };
                        *shared_c.write().await = Some(new_c.clone());
                        let Ok((mut q_send, mut q_recv)) = new_c.open_bi().await else {
                            return;
                        };
                        if q_send.write_all(&[TAG_GAME_TUNNEL]).await.is_err()
                            || q_send.write_all(&sid_bytes).await.is_err()
                        {
                            return;
                        }
                        bridge_tcp_and_quic(&mut client_tcp, &mut q_send, &mut q_recv).await;
                        return;
                    };

                    if q_send.write_all(&[TAG_GAME_TUNNEL]).await.is_err()
                        || q_send.write_all(&sid_bytes).await.is_err()
                    {
                        return;
                    }
                    bridge_tcp_and_quic(&mut client_tcp, &mut q_send, &mut q_recv).await;
                });
            }
        });

        Ok(local_port)
    }

    /// Запускає фоновий приймач вхідних P2P-з'єднань (`FriendRequest`, `Accept`, `Presence`, ігровий тунель).
    pub fn spawn_accept_loop(
        &self,
        identity: Arc<RwLock<Option<LocalIdentity>>>,
        friends: Arc<RwLock<Vec<FriendNode>>>,
        hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
        friends_file: PathBuf,
        sink: EventSink,
    ) {
        let ep = self.endpoint.clone();
        tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let id_c = Arc::clone(&identity);
                let fr_c = Arc::clone(&friends);
                let ho_c = Arc::clone(&hosted);
                let ff_c = friends_file.clone();
                let sk_c = sink.clone();

                tokio::spawn(async move {
                    let Ok(conn) = incoming.await else {
                        return;
                    };
                    let remote_pk = conn.remote_id();
                    let remote_pub: [u8; 32] = *remote_pk.as_bytes();
                    let remote_node_id = NodeId(hex::encode(&remote_pub[..16]));

                    while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                        let id_s = Arc::clone(&id_c);
                        let fr_s = Arc::clone(&fr_c);
                        let ho_s = Arc::clone(&ho_c);
                        let ff_s = ff_c.clone();
                        let sk_s = sk_c.clone();
                        let rn_s = remote_node_id.clone();

                        tokio::spawn(async move {
                            let mut tag = [0u8; 1];
                            if recv.read_exact(&mut tag).await.is_err() {
                                return;
                            }
                            match tag[0] {
                                TAG_CONTROL_RPC => {
                                    let _ = handle_control_stream(
                                        &mut send,
                                        &mut recv,
                                        remote_pub,
                                        rn_s,
                                        id_s,
                                        fr_s,
                                        ho_s,
                                        &ff_s,
                                        sk_s,
                                    )
                                    .await;
                                }
                                TAG_GAME_TUNNEL => {
                                    let _ = handle_quic_game_tunnel(
                                        &mut send,
                                        &mut recv,
                                        &rn_s,
                                        fr_s,
                                        ho_s,
                                    )
                                    .await;
                                }
                                TAG_SYNC_MANIFEST => {
                                    let _ = handle_quic_manifest(&mut send, ho_s).await;
                                }
                                TAG_SYNC_FILE => {
                                    let _ = handle_quic_file(&mut send, &mut recv, ho_s).await;
                                }
                                _ => {}
                            }
                        });
                    }
                });
            }
        });
    }

    /// Фоновий цикл (раз на 12 с):
    /// 1) Доставляє вихідні запити `OutgoingPending`, щойно друг з'явиться онлайн;
    /// 2) Опитує живий `Presence` та `OpenWorld` підтверджених друзів через глобальну мережу;
    /// 3) Переводить у `Offline` друзів, які не відповідали > 45 с.
    pub fn spawn_sync_loop(
        &self,
        identity: Arc<RwLock<Option<LocalIdentity>>>,
        friends: Arc<RwLock<Vec<FriendNode>>>,
        hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
        friends_file: PathBuf,
        sink: EventSink,
    ) {
        let p2p = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(12)).await;
                let Some(local) = identity.read().await.clone() else {
                    continue;
                };
                let my_open_world = hosted
                    .read()
                    .await
                    .values()
                    .next()
                    .map(|s| s.world.clone());
                let snapshot = friends.read().await.clone();
                let mut changed = false;

                for peer in snapshot {
                    if peer.public_key == local.public_key {
                        continue;
                    }
                    match peer.relation {
                        FriendshipState::OutgoingPending => {
                            let pkt = SocialPacket::FriendRequest {
                                display_name: local.display_name.clone(),
                                friend_code: local.friend_code.clone(),
                            };
                            if let Ok(Some(resp)) = p2p.send_control(&peer.public_key, &pkt).await {
                                match resp {
                                    SocialPacket::FriendAccept {
                                        display_name,
                                        friend_code,
                                    } => {
                                        let mut list = friends.write().await;
                                        if let Some(f) =
                                            list.iter_mut().find(|f| f.node_id == peer.node_id)
                                        {
                                            f.relation = FriendshipState::Accepted;
                                            if !display_name.trim().is_empty() {
                                                f.display_name = display_name;
                                            }
                                            f.friend_code = friend_code;
                                            f.presence = PresenceStatus::Online;
                                            f.last_seen = Some(Utc::now());
                                            changed = true;
                                        }
                                    }
                                    SocialPacket::FriendReject => {
                                        let mut list = friends.write().await;
                                        let before = list.len();
                                        list.retain(|f| f.node_id != peer.node_id);
                                        if list.len() != before {
                                            changed = true;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        FriendshipState::Accepted => {
                            let pkt = SocialPacket::PresencePing {
                                display_name: local.display_name.clone(),
                                open_world: my_open_world.clone(),
                            };
                            match p2p.send_control(&peer.public_key, &pkt).await {
                                Ok(Some(SocialPacket::PresencePong {
                                    display_name,
                                    open_world,
                                })) => {
                                    let new_presence = if open_world.is_some() {
                                        PresenceStatus::Hosting
                                    } else {
                                        PresenceStatus::Online
                                    };
                                    let mut list = friends.write().await;
                                    if let Some(f) =
                                        list.iter_mut().find(|f| f.node_id == peer.node_id)
                                    {
                                        if !display_name.trim().is_empty()
                                            && f.display_name != display_name
                                        {
                                            f.display_name = display_name;
                                            changed = true;
                                        }
                                        if f.presence != new_presence || f.open_world != open_world
                                        {
                                            f.presence = new_presence;
                                            f.open_world = open_world;
                                            changed = true;
                                        }
                                        f.last_seen = Some(Utc::now());
                                    }
                                }
                                Ok(Some(SocialPacket::FriendRemove)) => {
                                    let mut list = friends.write().await;
                                    let before = list.len();
                                    list.retain(|f| f.node_id != peer.node_id);
                                    if list.len() != before {
                                        changed = true;
                                    }
                                }
                                _ => {
                                    // Якщо друг не відповідає > 45 с — переводимо у Offline
                                    let is_stale = peer.last_seen.is_none_or(|ts| {
                                        Utc::now().signed_duration_since(ts).num_seconds() > 45
                                    });
                                    if is_stale && peer.presence != PresenceStatus::Offline {
                                        let mut list = friends.write().await;
                                        if let Some(f) =
                                            list.iter_mut().find(|f| f.node_id == peer.node_id)
                                        {
                                            f.presence = PresenceStatus::Offline;
                                            f.open_world = None;
                                            changed = true;
                                        }
                                    }
                                }
                            }
                        }
                        FriendshipState::IncomingPending => {}
                    }
                }

                if changed {
                    let list = friends.read().await.clone();
                    let _ = save_friends(&friends_file, &list).await;
                    sink.emit(CoreEvent::FriendsPresenceUpdated { friends: list })
                        .await;
                }
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_control_stream(
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    remote_pub: [u8; 32],
    remote_node_id: NodeId,
    identity: Arc<RwLock<Option<LocalIdentity>>>,
    friends: Arc<RwLock<Vec<FriendNode>>>,
    hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
    friends_file: &Path,
    sink: EventSink,
) -> CoreResult<()> {
    let pkt = read_control_frame(recv).await?;
    let Some(local) = identity.read().await.clone() else {
        return Ok(());
    };
    let remote_code = derive_friend_code(&remote_pub);

    let reply: Option<SocialPacket> = match pkt {
        SocialPacket::FriendRequest {
            display_name,
            friend_code: _,
        } => {
            let clean_name = if display_name.trim().is_empty() {
                format!("Гравець #{}", hex::encode(&remote_pub[..3]).to_ascii_uppercase())
            } else {
                display_name.trim().to_owned()
            };

            let mut list = friends.write().await;
            let (resp, notify_incoming) = if let Some(existing) = list
                .iter_mut()
                .find(|f| f.node_id == remote_node_id || f.public_key == remote_pub)
            {
                existing.display_name = clean_name.clone();
                existing.public_key = remote_pub;
                existing.friend_code = remote_code;
                existing.last_seen = Some(Utc::now());
                match existing.relation {
                    FriendshipState::Accepted => (
                        SocialPacket::FriendAccept {
                            display_name: local.display_name.clone(),
                            friend_code: local.friend_code.clone(),
                        },
                        false,
                    ),
                    // Взаємний запит — обидва додали один одного → одразу Accepted!
                    FriendshipState::OutgoingPending => {
                        existing.relation = FriendshipState::Accepted;
                        existing.presence = PresenceStatus::Online;
                        (
                            SocialPacket::FriendAccept {
                                display_name: local.display_name.clone(),
                                friend_code: local.friend_code.clone(),
                            },
                            false,
                        )
                    }
                    FriendshipState::IncomingPending => (SocialPacket::AckPending, false),
                }
            } else {
                list.push(FriendNode {
                    node_id: remote_node_id.clone(),
                    display_name: clean_name.clone(),
                    friend_code: remote_code,
                    public_key: remote_pub,
                    relation: FriendshipState::IncomingPending,
                    added_at: Utc::now(),
                    presence: PresenceStatus::Online,
                    open_world: None,
                    last_seen: Some(Utc::now()),
                });
                (SocialPacket::AckPending, true)
            };

            let snapshot = list.clone();
            drop(list);
            let _ = save_friends(friends_file, &snapshot).await;
            sink.emit(CoreEvent::FriendsPresenceUpdated { friends: snapshot })
                .await;
            if notify_incoming {
                sink.emit(CoreEvent::FriendRequestReceived {
                    node_id: remote_node_id,
                    display_name: clean_name,
                })
                .await;
            }
            Some(resp)
        }
        SocialPacket::FriendAccept {
            display_name,
            friend_code: _,
        } => {
            let mut list = friends.write().await;
            if let Some(existing) = list
                .iter_mut()
                .find(|f| f.node_id == remote_node_id || f.public_key == remote_pub)
            {
                existing.relation = FriendshipState::Accepted;
                if !display_name.trim().is_empty() {
                    existing.display_name = display_name.trim().to_owned();
                }
                existing.presence = PresenceStatus::Online;
                existing.last_seen = Some(Utc::now());
            }
            let snapshot = list.clone();
            drop(list);
            let _ = save_friends(friends_file, &snapshot).await;
            sink.emit(CoreEvent::FriendsPresenceUpdated { friends: snapshot })
                .await;
            None
        }
        SocialPacket::FriendReject | SocialPacket::FriendRemove => {
            let mut list = friends.write().await;
            let before = list.len();
            list.retain(|f| f.node_id != remote_node_id && f.public_key != remote_pub);
            if list.len() != before {
                let snapshot = list.clone();
                drop(list);
                let _ = save_friends(friends_file, &snapshot).await;
                sink.emit(CoreEvent::FriendsPresenceUpdated { friends: snapshot })
                    .await;
            }
            None
        }
        SocialPacket::PresencePing {
            display_name,
            open_world,
        } => {
            let mut list = friends.write().await;
            let is_accepted = if let Some(f) = list
                .iter_mut()
                .find(|f| f.node_id == remote_node_id || f.public_key == remote_pub)
            {
                if f.relation == FriendshipState::Accepted {
                    if !display_name.trim().is_empty() {
                        f.display_name = display_name;
                    }
                    f.presence = if open_world.is_some() {
                        PresenceStatus::Hosting
                    } else {
                        PresenceStatus::Online
                    };
                    f.open_world = open_world;
                    f.last_seen = Some(Utc::now());
                    true
                } else {
                    false
                }
            } else {
                false
            };

            if is_accepted {
                let snapshot = list.clone();
                drop(list);
                sink.emit(CoreEvent::FriendsPresenceUpdated { friends: snapshot })
                    .await;
                let my_world = hosted
                    .read()
                    .await
                    .values()
                    .next()
                    .map(|s| s.world.clone());
                Some(SocialPacket::PresencePong {
                    display_name: local.display_name,
                    open_world: my_world,
                })
            } else {
                Some(SocialPacket::FriendRemove)
            }
        }
        SocialPacket::TunnelProbe { session_id } => {
            let session_info: Option<(u16, AccessMode, String)> = {
                let h = hosted.read().await;
                let picked = session_id
                    .and_then(|sid| h.get(&sid))
                    .or_else(|| h.values().next());
                picked.map(|s| {
                    (
                        s.lan_port.load(Ordering::Relaxed),
                        s.world.access,
                        s.world.world_name.clone(),
                    )
                })
            };
            let Some((lan_port, access, world_name)) = session_info else {
                return write_reply_and_ok(
                    send,
                    SocialPacket::TunnelProbeResp {
                        ok: false,
                        reason: Some("Хост зупинив публікацію світу.".into()),
                    },
                )
                .await;
            };
            if access == AccessMode::FriendsOnly {
                let allowed = friends.read().await.iter().any(|f| {
                    f.node_id == remote_node_id && f.relation == FriendshipState::Accepted
                });
                if !allowed {
                    return write_reply_and_ok(
                        send,
                        SocialPacket::TunnelProbeResp {
                            ok: false,
                            reason: Some(
                                "Доступ до цього світу відкрито лише підтвердженим друзям.".into(),
                            ),
                        },
                    )
                    .await;
                }
            }
            match connect_local_game(lan_port).await {
                Ok(_) => Some(SocialPacket::TunnelProbeResp {
                    ok: true,
                    reason: None,
                }),
                Err(_) => {
                    let guest_name = friends
                        .read()
                        .await
                        .iter()
                        .find(|f| f.node_id == remote_node_id || f.public_key == remote_pub)
                        .map(|f| f.display_name.clone())
                        .unwrap_or_else(|| "Гравець".into());
                    sink.emit(CoreEvent::HostWorldKnock {
                        guest_name,
                        world_name,
                    })
                    .await;
                    Some(SocialPacket::TunnelProbeResp {
                        ok: false,
                        reason: Some(
                            "Світ у Minecraft хоста ще не відкритий для мережі. Хосту надіслано сповіщення — потрібно натиснути Esc → «Відкрити для мережі» (Open to LAN), після чого спробуйте ще раз."
                                .into(),
                        ),
                    })
                }
            }
        }
        SocialPacket::PresencePong { .. }
        | SocialPacket::TunnelProbeResp { .. }
        | SocialPacket::AckPending => None,
    };

    if let Some(r) = reply {
        let _ = write_control_frame(send, &r).await;
        let _ = send.finish();
    }
    Ok(())
}

async fn handle_quic_game_tunnel(
    q_send: &mut iroh::endpoint::SendStream,
    q_recv: &mut iroh::endpoint::RecvStream,
    remote_node_id: &NodeId,
    friends: Arc<RwLock<Vec<FriendNode>>>,
    hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
) -> CoreResult<()> {
    let mut sid_buf = [0u8; 16];
    q_recv
        .read_exact(&mut sid_buf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;

    let req_sid = uuid::Uuid::from_bytes(sid_buf);
    let session_info: Option<(u16, AccessMode)> = {
        let h = hosted.read().await;
        if req_sid.is_nil() {
            h.values()
                .next()
                .map(|s| (s.lan_port.load(Ordering::Relaxed), s.world.access))
        } else {
            h.get(&WorldSessionId(req_sid))
                .or_else(|| h.values().next())
                .map(|s| (s.lan_port.load(Ordering::Relaxed), s.world.access))
        }
    };

    let Some((lan_port, access)) = session_info else {
        return Ok(());
    };

    if access == AccessMode::FriendsOnly {
        let allowed = friends
            .read()
            .await
            .iter()
            .any(|f| f.node_id == *remote_node_id && f.relation == FriendshipState::Accepted);
        if !allowed {
            return Ok(());
        }
    }

    let mut local = connect_local_game(lan_port).await?;
    bridge_tcp_and_quic(&mut local, q_send, q_recv).await;
    Ok(())
}

async fn write_reply_and_ok(
    send: &mut iroh::endpoint::SendStream,
    reply: SocialPacket,
) -> CoreResult<()> {
    let _ = write_control_frame(send, &reply).await;
    let _ = send.finish();
    Ok(())
}

async fn handle_quic_manifest(
    q_send: &mut iroh::endpoint::SendStream,
    hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
) -> CoreResult<()> {
    let target = hosted
        .read()
        .await
        .values()
        .next()
        .map(|s| (s.instance_id, s.manifest_path.clone()));
    let Some((instance_id, path)) = target else {
        return Ok(());
    };
    // Завжди перегенеровуємо актуальний sync-manifest на льоту (#24), щоб не віддавати порожній/застарілий список модів.
    if let Some(instances_dir) = path.parent().and_then(|p| p.parent()) {
        let _ = crate::mod_sync::generate_sync_manifest(instances_dir, instance_id).await;
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| CoreError::io(&path, e))?;
    let len = u32::try_from(bytes.len()).unwrap_or(0);
    q_send
        .write_all(&len.to_be_bytes())
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    q_send
        .write_all(&bytes)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    let _ = q_send.finish();
    Ok(())
}

async fn handle_quic_file(
    q_send: &mut iroh::endpoint::SendStream,
    q_recv: &mut iroh::endpoint::RecvStream,
    hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
) -> CoreResult<()> {
    let game_dir = hosted
        .read()
        .await
        .values()
        .next()
        .map(|s| s.game_dir.clone());
    let Some(game_dir) = game_dir else {
        return Ok(());
    };
    let mut plen_buf = [0u8; 2];
    q_recv
        .read_exact(&mut plen_buf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    let plen = u16::from_be_bytes(plen_buf) as usize;
    let mut pbuf = vec![0u8; plen];
    q_recv
        .read_exact(&mut pbuf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    let rel_str = String::from_utf8_lossy(&pbuf);
    let allowed = rel_str.starts_with("mods/")
        || rel_str.starts_with("config/")
        || rel_str.starts_with("kubejs/")
        || rel_str.starts_with("defaultconfigs/");

    if !allowed {
        let _ = q_send.write_all(&[1u8]).await;
        let _ = q_send.finish();
        return Ok(());
    }
    match safe_join(&game_dir, Path::new(rel_str.as_ref())) {
        Ok(path) if path.is_file() => {
            if let Ok(bytes) = tokio::fs::read(&path).await {
                let _ = q_send.write_all(&[0u8]).await;
                let _ = q_send.write_all(&(bytes.len() as u64).to_be_bytes()).await;
                let _ = q_send.write_all(&bytes).await;
            } else {
                let _ = q_send.write_all(&[1u8]).await;
            }
        }
        _ => {
            let _ = q_send.write_all(&[1u8]).await;
        }
    }
    let _ = q_send.finish();
    Ok(())
}

async fn bridge_tcp_and_quic(
    tcp: &mut TcpStream,
    q_send: &mut iroh::endpoint::SendStream,
    q_recv: &mut iroh::endpoint::RecvStream,
) {
    let (mut tcp_r, mut tcp_w) = tcp.split();
    let c2s = async {
        let _ = tokio::io::copy(&mut tcp_r, q_send).await;
        let _ = q_send.finish();
    };
    let s2c = async {
        let _ = tokio::io::copy(q_recv, &mut tcp_w).await;
        let _ = tcp_w.shutdown().await;
    };
    tokio::join!(c2s, s2c);
}

async fn write_control_frame(
    send: &mut iroh::endpoint::SendStream,
    packet: &SocialPacket,
) -> CoreResult<()> {
    let bytes = serde_json::to_vec(packet)?;
    let len = u32::try_from(bytes.len())
        .map_err(|_| CoreError::TunnelFailed("пакет керування завеликий".into()))?;
    send.write_all(&len.to_be_bytes())
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    send.write_all(&bytes)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    Ok(())
}

async fn read_control_frame(recv: &mut iroh::endpoint::RecvStream) -> CoreResult<SocialPacket> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_CONTROL_BYTES {
        return Err(CoreError::TunnelFailed("некоректний розмір пакету".into()));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
    Ok(serde_json::from_slice(&buf)?)
}
