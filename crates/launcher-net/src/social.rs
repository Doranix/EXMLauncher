//! Друзі, Presence, локальне виявлення LAN (UDP broadcast) та P2P/прямий TCP-тунель
//! із мультиплексуванням ігрового трафіку (`0x01`), `sync-manifest.json` (`0x02`) та передачі файлів (`0x03`).

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::fs::safe_join;
use launcher_core::instance::InstanceManager;
use launcher_core::model::{
    AccessMode, FriendCode, FriendNode, FriendshipState, InstanceId, NodeId, OpenWorld,
    OpenWorldKind, PresenceStatus, WorldSessionId,
};
use launcher_core::runtime::EventSink;

use crate::identity::{InviteToken, LocalIdentity};
use crate::mod_sync::{SYNC_MANIFEST_FILE, generate_sync_manifest};

const LAN_DISCOVERY_PORT: u16 = 38445;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LanBeacon {
    node_id: NodeId,
    display_name: String,
    friend_code: FriendCode,
    public_key: [u8; 32],
    tunnel_port: Option<u16>,
    open_world: Option<OpenWorld>,
}

/// Активна хост-сесія відкритого світу.
pub struct HostedSession {
    pub instance_id: InstanceId,
    pub world: OpenWorld,
    pub invite_code: String,
    pub tunnel_port: u16,
    /// Реальний локальний порт Minecraft (оновлюється атомарно при виявленні «Open to LAN», #16).
    pub lan_port: Arc<AtomicU16>,
    pub manifest_path: PathBuf,
    pub game_dir: PathBuf,
    pub cancel: CancellationToken,
}

/// Підключення до локального порту Minecraft із підтримкою dual-stack loopback (`127.0.0.1` + `::1`, #16/#19).
pub async fn connect_local_game(lan_port: u16) -> CoreResult<TcpStream> {
    if let Ok(s) = TcpStream::connect(("127.0.0.1", lan_port)).await {
        return Ok(s);
    }
    TcpStream::connect(("::1", lan_port))
        .await
        .map_err(|e| CoreError::TunnelFailed(format!("локальний порт гри {lan_port}: {e}")))
}

/// Запускає мультиплексор тунелю хоста:
/// - `0x01` → проброс TCP-трафіку на `127.0.0.1:<lan_port>` (гра);
/// - `0x02` → віддача `sync-manifest.json`;
/// - `0x03` → безпечна віддача файлу моду/конфігу з `game_dir`.
pub async fn start_host_tunnel(
    instances_dir: &Path,
    instance_id: InstanceId,
    lan_port: u16,
    access: AccessMode,
    identity: &LocalIdentity,
) -> CoreResult<HostedSession> {
    let mgr = InstanceManager::new(instances_dir.to_path_buf());
    let cfg = mgr.load(instance_id).await?;
    let comps = mgr.load_components(instance_id).await?;
    let mc_version = comps.minecraft_version().unwrap_or("1.21.4").to_owned();
    let loader = comps.loader().map(|(k, _)| k);

    let (_manifest, manifest_sha) = generate_sync_manifest(instances_dir, instance_id).await?;
    let inst_dir = mgr.instance_dir(instance_id);
    let game_dir = inst_dir.join(&cfg.game_dir_name);
    let manifest_path = inst_dir.join(SYNC_MANIFEST_FILE);

    let listener = TcpListener::bind("0.0.0.0:0")
        .await
        .map_err(|e| CoreError::TunnelFailed(format!("не вдалося відкрити порт тунелю: {e}")))?;
    let tunnel_port = listener
        .local_addr()
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?
        .port();

    let session_id = WorldSessionId::new();
    let world = OpenWorld {
        session_id,
        kind: OpenWorldKind::Lan,
        world_name: cfg.name.clone(),
        instance_name: cfg.name.clone(),
        minecraft_version: mc_version.clone(),
        loader,
        access,
        players: 1,
        max_players: Some(8),
        sync_manifest_sha256: Some(manifest_sha.clone()),
    };

    let local_ip = detect_local_ip().unwrap_or_else(|| "127.0.0.1".to_owned());
    let endpoint = format!("{local_ip}:{tunnel_port}");
    let invite_code = InviteToken {
        node_id: identity.node_id.clone(),
        host_name: identity.display_name.clone(),
        endpoint,
        iroh_public_key: Some(URL_SAFE_NO_PAD.encode(identity.public_key)),
        session_id,
        world_name: cfg.name,
        minecraft_version: mc_version,
        sync_manifest_sha256: Some(manifest_sha),
    }
    .encode()?;

    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    let manifest_bg = manifest_path.clone();
    let game_dir_bg = game_dir.clone();
    let lan_port_arc = Arc::new(AtomicU16::new(lan_port));
    let lan_port_bg = Arc::clone(&lan_port_arc);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel_bg.cancelled() => break,
                res = listener.accept() => {
                    let Ok((stream, _addr)) = res else { break; };
                    let mp = manifest_bg.clone();
                    let gd = game_dir_bg.clone();
                    let lp = lan_port_bg.load(Ordering::Relaxed);
                    tokio::spawn(async move {
                        let _ = handle_tunnel_peer(stream, lp, &mp, &gd).await;
                    });
                }
            }
        }
    });

    Ok(HostedSession {
        instance_id,
        world,
        invite_code,
        tunnel_port,
        lan_port: lan_port_arc,
        manifest_path,
        game_dir,
        cancel,
    })
}

async fn handle_tunnel_peer(
    mut peer: TcpStream,
    lan_port: u16,
    manifest_path: &Path,
    game_dir: &Path,
) -> CoreResult<()> {
    let mut tag = [0u8; 1];
    peer.read_exact(&mut tag)
        .await
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;

    match tag[0] {
        // 0x01: Ігровий тунель → локальний порт гри (IPv4 + IPv6 loopback)
        0x01 => {
            let mut local = connect_local_game(lan_port).await?;
            let _ = tokio::io::copy_bidirectional(&mut peer, &mut local).await;
            Ok(())
        }
        // 0x02: Віддача sync-manifest.json
        0x02 => {
            let bytes = tokio::fs::read(manifest_path)
                .await
                .map_err(|e| CoreError::io(manifest_path, e))?;
            let len = u32::try_from(bytes.len()).unwrap_or(0);
            peer.write_all(&len.to_be_bytes())
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            peer.write_all(&bytes)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            Ok(())
        }
        // 0x03: Безпечна віддача моду/конфігу за відносним шляхом
        0x03 => {
            let mut plen_buf = [0u8; 2];
            peer.read_exact(&mut plen_buf)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            let plen = u16::from_be_bytes(plen_buf) as usize;
            let mut pbuf = vec![0u8; plen];
            peer.read_exact(&mut pbuf)
                .await
                .map_err(|e| CoreError::TunnelFailed(e.to_string()))?;
            let rel_str = String::from_utf8_lossy(&pbuf);

            // Дозволяємо віддавати файли лише з mods/, config/, kubejs/, defaultconfigs/.
            let allowed = rel_str.starts_with("mods/")
                || rel_str.starts_with("config/")
                || rel_str.starts_with("kubejs/")
                || rel_str.starts_with("defaultconfigs/");

            if !allowed {
                let _ = peer.write_all(&[1u8]).await;
                return Ok(());
            }

            match safe_join(game_dir, Path::new(rel_str.as_ref())) {
                Ok(path) if path.is_file() => {
                    if let Ok(bytes) = tokio::fs::read(&path).await {
                        let _ = peer.write_all(&[0u8]).await;
                        let _ = peer.write_all(&(bytes.len() as u64).to_be_bytes()).await;
                        let _ = peer.write_all(&bytes).await;
                    } else {
                        let _ = peer.write_all(&[1u8]).await;
                    }
                }
                _ => {
                    let _ = peer.write_all(&[1u8]).await;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Підіймає локальний TCP-форвард `127.0.0.1:<local_port>` до віддаленого тунелю хоста.
/// Повертає локальний порт, який передається у Minecraft через `--quickPlayMultiplayer 127.0.0.1:<port>`.
pub async fn start_local_tunnel_forward(remote_endpoint: String) -> CoreResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| CoreError::TunnelFailed(format!("локальний форвард: {e}")))?;
    let local_port = listener
        .local_addr()
        .map_err(|e| CoreError::TunnelFailed(e.to_string()))?
        .port();

    tokio::spawn(async move {
        while let Ok((mut client_stream, _)) = listener.accept().await {
            let remote = remote_endpoint.clone();
            tokio::spawn(async move {
                if let Ok(mut upstream) = TcpStream::connect(&remote).await
                    && upstream.write_all(&[0x01]).await.is_ok()
                {
                    let _ = tokio::io::copy_bidirectional(&mut client_stream, &mut upstream).await;
                }
            });
        }
    });

    Ok(local_port)
}

/// Запускає фоновий LAN-маяк (UDP broadcast/listen на порту 38445) для автоматичного виявлення
/// друзів і відкритих світів у локальній мережі без інтернету.
pub fn spawn_lan_discovery(
    identity: Arc<RwLock<Option<LocalIdentity>>>,
    hosted: Arc<RwLock<HashMap<WorldSessionId, HostedSession>>>,
    friends: Arc<RwLock<Vec<FriendNode>>>,
    peer_endpoints: Arc<RwLock<HashMap<NodeId, String>>>,
    sink: EventSink,
) {
    // 1. Відправник LAN-маяків раз на 4 секунди.
    let id_tx = Arc::clone(&identity);
    let hosted_tx = Arc::clone(&hosted);
    tokio::spawn(async move {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
            return;
        };
        let _ = sock.set_broadcast(true);
        let broadcast_addr: SocketAddr = format!("255.255.255.255:{LAN_DISCOVERY_PORT}")
            .parse()
            .unwrap();

        loop {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let Some(ident) = id_tx.read().await.clone() else {
                continue;
            };
            let (tunnel_port, open_world) = {
                let h = hosted_tx.read().await;
                h.values()
                    .next()
                    .map(|s| (Some(s.tunnel_port), Some(s.world.clone())))
                    .unwrap_or((None, None))
            };
            let beacon = LanBeacon {
                node_id: ident.node_id,
                display_name: ident.display_name,
                friend_code: ident.friend_code,
                public_key: ident.public_key,
                tunnel_port,
                open_world,
            };
            if let Ok(payload) = serde_json::to_vec(&beacon) {
                let _ = sock.send_to(&payload, broadcast_addr).await;
            }
        }
    });

    // 2. Приймач LAN-маяків.
    tokio::spawn(async move {
        let Ok(sock) = UdpSocket::bind(("0.0.0.0", LAN_DISCOVERY_PORT)).await else {
            return;
        };
        let mut buf = vec![0u8; 4096];
        loop {
            let Ok((n, src)) = sock.recv_from(&mut buf).await else {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            };
            let Ok(beacon) = serde_json::from_slice::<LanBeacon>(&buf[..n]) else {
                continue;
            };
            if let Some(local) = identity.read().await.as_ref()
                && local.node_id == beacon.node_id
            {
                continue;
            }

            if let Some(port) = beacon.tunnel_port {
                let ep = format!("{}:{port}", src.ip());
                peer_endpoints.write().await.insert(beacon.node_id.clone(), ep);
            }

            let mut list = friends.write().await;
            let presence = if beacon.open_world.is_some() {
                PresenceStatus::Hosting
            } else {
                PresenceStatus::Online
            };

            if let Some(existing) = list
                .iter_mut()
                .find(|f| f.node_id == beacon.node_id || f.friend_code == beacon.friend_code)
            {
                existing.node_id = beacon.node_id;
                existing.display_name = beacon.display_name;
                existing.presence = presence;
                existing.open_world = beacon.open_world;
                existing.last_seen = Some(Utc::now());
            } else if beacon.open_world.is_some() {
                // Автоматично показуємо відкритий LAN-світ поруч!
                list.push(FriendNode {
                    node_id: beacon.node_id,
                    display_name: format!("{} (LAN)", beacon.display_name),
                    friend_code: beacon.friend_code,
                    public_key: beacon.public_key,
                    relation: FriendshipState::Accepted,
                    added_at: Utc::now(),
                    presence,
                    open_world: beacon.open_world,
                    last_seen: Some(Utc::now()),
                });
            }

            sink.emit(CoreEvent::FriendsPresenceUpdated {
                friends: list.clone(),
            })
            .await;
        }
    });
}

fn detect_local_ip() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip.to_string()),
        IpAddr::V6(ip) => Some(format!("[{ip}]")),
    }
}
