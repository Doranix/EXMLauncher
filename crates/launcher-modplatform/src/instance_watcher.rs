//! Живий FS-watcher активного інстансу (`notify`, Ідея #13):
//! стежить за змінами в `mods/`, `saves/`, `resourcepacks/`, `shaderpacks/`, `screenshots/`
//! та `servers.dat` з debounce 350 мс і автоматично надсилає `CoreEvent::InstanceDetailLoaded`.

use std::path::PathBuf;
use std::time::Duration;

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use launcher_core::contract::CoreEvent;
use launcher_core::error::{CoreError, CoreResult};
use launcher_core::instance::InstanceManager;
use launcher_core::model::InstanceId;
use launcher_core::paths::AppPaths;
use launcher_core::runtime::EventSink;

pub struct ActiveInstanceWatcherHandle {
    _watcher: RecommendedWatcher,
    stop_tx: mpsc::Sender<()>,
}

impl Drop for ActiveInstanceWatcherHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.try_send(());
    }
}

pub fn start_instance_watcher(
    paths: AppPaths,
    instance_id: InstanceId,
    game_dir: PathBuf,
    sink: EventSink,
) -> CoreResult<ActiveInstanceWatcherHandle> {
    let (ev_tx, mut ev_rx) = mpsc::channel::<()>(16);
    let (stop_tx, mut stop_rx) = mpsc::channel::<()>(1);

    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(event) = res {
            // Ігноруємо суто Read/Access події, реагуємо на створення/видалення/модифікацію.
            if !matches!(event.kind, notify::EventKind::Access(_)) {
                let _ = ev_tx.try_send(());
            }
        }
    })
    .map_err(|e| CoreError::Internal(format!("notify watcher: {e}")))?;

    for sub in ["mods", "saves", "resourcepacks", "shaderpacks", "screenshots"] {
        let dir = game_dir.join(sub);
        if dir.is_dir() {
            let _ = watcher.watch(&dir, RecursiveMode::NonRecursive);
        }
    }
    if game_dir.is_dir() {
        let _ = watcher.watch(&game_dir, RecursiveMode::NonRecursive);
    }

    tokio::spawn(async move {
        let mgr = InstanceManager::new(paths.instances_dir());
        loop {
            tokio::select! {
                _ = stop_rx.recv() => break,
                msg = ev_rx.recv() => {
                    if msg.is_none() {
                        break;
                    }
                    // Debounce 350 мс: злипаємо серію FS-подій в один рефреш.
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    while ev_rx.try_recv().is_ok() {}

                    if let (Ok(cfg), Ok(components)) = (
                        mgr.load(instance_id).await,
                        mgr.load_components(instance_id).await,
                    ) {
                        let mods = mgr
                            .list_mods_with_cache(instance_id, Some(&paths.cache_dir()))
                            .await
                            .unwrap_or_default();
                        let assets = mgr.list_assets(instance_id).await.unwrap_or_default();
                        sink.emit(CoreEvent::InstanceDetailLoaded {
                            config: Box::new(cfg),
                            components,
                            mods,
                            assets,
                        })
                        .await;
                    }
                }
            }
        }
    });

    Ok(ActiveInstanceWatcherHandle {
        _watcher: watcher,
        stop_tx,
    })
}
