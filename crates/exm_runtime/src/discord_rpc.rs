//! Легкий асинхронний клієнт Discord Rich Presence (IPC) без зовнішніх залежностей.
//! Підключається до локального Unix-сокета Discord (`discord-ipc-0..9`, включно з Flatpak/Snap),
//! показує статус активної збірки Minecraft і чисто прибирає його при завершенні гри.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio_util::sync::CancellationToken;

/// Публічний Application ID для Minecraft Rich Presence (з іконкою Minecraft).
const DISCORD_MINECRAFT_CLIENT_ID: &str = "450485984333660181";

/// Дані про активну сесію гри для відображення у статусі Discord.
#[derive(Debug, Clone)]
pub struct DiscordPresenceInfo {
    pub instance_name: String,
    pub mc_version: String,
    pub loader_label: String,
}

/// Запускає фонову задачу Discord RPC, яка тримає статус до скасування `cancel`.
/// Якщо Discord не запущено — тихо завершується без помилок.
pub fn spawn_presence_task(info: DiscordPresenceInfo, cancel: CancellationToken) {
    #[cfg(unix)]
    tokio::spawn(async move {
        let _ = run_unix_ipc(info, cancel).await;
    });
    #[cfg(not(unix))]
    {
        let _ = (info, cancel);
    }
}

#[cfg(unix)]
async fn run_unix_ipc(info: DiscordPresenceInfo, cancel: CancellationToken) -> std::io::Result<()> {
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
        && !xdg.is_empty()
    {
        let base = PathBuf::from(&xdg);
        for i in 0..10 {
            candidates.push(base.join(format!("discord-ipc-{i}")));
            candidates.push(base.join(format!("app/com.discordapp.Discord/discord-ipc-{i}")));
            candidates.push(base.join(format!("snap.discord/discord-ipc-{i}")));
        }
    }
    for i in 0..4 {
        candidates.push(PathBuf::from(format!("/tmp/discord-ipc-{i}")));
    }

    let mut stream = None;
    for path in candidates {
        if let Ok(Ok(s)) =
            tokio::time::timeout(Duration::from_millis(250), UnixStream::connect(&path)).await
        {
            stream = Some(s);
            break;
        }
    }
    let Some(mut stream) = stream else {
        return Ok(());
    };

    // 1. Handshake (opcode = 0)
    let handshake = serde_json::json!({
        "v": 1,
        "client_id": DISCORD_MINECRAFT_CLIENT_ID
    })
    .to_string();
    write_ipc_frame(&mut stream, 0, &handshake).await?;
    let _ = tokio::time::timeout(Duration::from_secs(2), read_ipc_frame(&mut stream)).await;

    // 2. SET_ACTIVITY (opcode = 1)
    let start_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let details = format!("Грає у «{}»", info.instance_name);
    let state = format!("Minecraft {} · {}", info.mc_version, info.loader_label);
    let activity = serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": {
                "details": details,
                "state": state,
                "timestamps": {
                    "start": start_ts
                },
                "assets": {
                    "large_image": "grass",
                    "large_text": "EXMLauncher"
                }
            }
        },
        "nonce": format!("exm-{start_ts}")
    })
    .to_string();
    write_ipc_frame(&mut stream, 1, &activity).await?;
    let _ = tokio::time::timeout(Duration::from_secs(2), read_ipc_frame(&mut stream)).await;

    // 3. Чекаємо завершення гри (або закриття сокета Discord)
    let mut drain = [0u8; 64];
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            res = stream.read(&mut drain) => {
                match res {
                    Ok(0) | Err(_) => return Ok(()),
                    Ok(_) => {}
                }
            }
        }
    }

    // 4. Очищаємо активність при виході з гри
    let clear = serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id()
        },
        "nonce": format!("exm-clear-{start_ts}")
    })
    .to_string();
    let _ = write_ipc_frame(&mut stream, 1, &clear).await;
    let _ = stream.shutdown().await;
    Ok(())
}

#[cfg(unix)]
async fn write_ipc_frame(
    stream: &mut tokio::net::UnixStream,
    opcode: u32,
    json: &str,
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let payload = json.as_bytes();
    let len = payload.len() as u32;
    let mut buf = Vec::with_capacity(8 + payload.len());
    buf.extend_from_slice(&opcode.to_le_bytes());
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(payload);
    stream.write_all(&buf).await?;
    stream.flush().await
}

#[cfg(unix)]
async fn read_ipc_frame(stream: &mut tokio::net::UnixStream) -> std::io::Result<(u32, String)> {
    use tokio::io::AsyncReadExt;
    let mut header = [0u8; 8];
    stream.read_exact(&mut header).await?;
    let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "IPC frame too large",
        ));
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).await?;
    Ok((opcode, String::from_utf8_lossy(&body).into_owned()))
}
