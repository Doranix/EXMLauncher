//! # exm_catalog
//!
//! Каталоги контенту (Modrinth API v2, CurseForge API v1, FTB, Packwiz), локальна мод-база
//! (`store/mods/` + `.index/*.pw.toml`), імпорт/експорт `.mrpack`/CurseForge `.zip`,
//! `download-interceptor`, оптимізатор FPS та `Mod Sync`.

pub mod content_store;
pub mod curseforge;
pub mod install;
pub mod instance_watcher;
pub mod interceptor;
pub mod mod_sync;
pub mod modpack;
pub mod modrinth;
pub mod opt_pack;
pub mod providers;
pub mod service;
pub mod synergy;
pub mod verify;

pub use mod_sync::ModSyncService;
pub use service::ModPlatformService;
