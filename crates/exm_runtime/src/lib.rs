//! # exm_runtime
//!
//! Виконавчий рантайм EXMLauncher: актор [`CoreBootstrap`], запуск Minecraft (`launch`),
//! менеджер Java (`java`), лоадери (`loaders`), Mojang Meta (`meta`), автентифікація (`auth`),
//! локальний сервер скінів і Гардероб (`skins`), системні інтеграції (`tools`, `discord_rpc`),
//! кеш бібліотек/асетів (`store`) та виділені сервери (`server_mgr`).

pub mod auth;
pub mod discord_rpc;
pub mod java;
pub mod launch;
pub mod loaders;
pub mod meta;
pub mod runtime;
pub mod server_mgr;
pub mod skins;
pub mod skins_preset;
pub mod store;
pub mod tools;

pub use exm_core::{CONTRACT_VERSION, CORE_VERSION, CoreCommand, CoreError, CoreEvent, CoreResult, ErrorCode, EventSink};
pub use runtime::{CoreBootstrap, CoreHandle, CoreServices};
pub use server_mgr::ServerManagerService;

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Composition Root: збирає всі підсистеми (`exm_net`, `exm_catalog`, `exm_runtime`)
/// і запускає актор лаунчера. UI викликає лише цю функцію, не знаючи про `exm_net` чи `exm_catalog`.
pub fn start_default(
    data_dir: Option<PathBuf>,
) -> CoreResult<(CoreHandle, mpsc::Receiver<CoreEvent>)> {
    let paths = match &data_dir {
        Some(dir) => exm_core::paths::AppPaths::from_root(dir.clone()),
        None => exm_core::paths::AppPaths::discover()?,
    };
    let net_hub = exm_net::NetHub::new(paths.clone());
    let services = CoreServices {
        mod_platform: Some(Arc::new(exm_catalog::ModPlatformService::with_paths(
            paths.clone(),
        ))),
        mod_sync: Some(Arc::new(exm_catalog::ModSyncService::with_hub(
            net_hub.clone(),
        ))),
        social_net: Some(Arc::new(exm_net::SocialNetService::with_hub(net_hub))),
        servers: Some(Arc::new(ServerManagerService::with_paths(paths))),
    };
    CoreBootstrap::start(data_dir, services)
}
