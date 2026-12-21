//! # exm_core
//!
//! Фундаментальний крейт EXMLauncher: чисті доменні моделі, публічний контракт
//! [`CoreCommand`] / [`CoreEvent`], порти інверсії залежностей (`ports`),
//! конфігурація, атомарна ФС, менеджер інстансів, хеш-сховища, NBT, метадані модів та Crash Analyzer.

pub mod backup;
pub mod config;
pub mod contract;
pub mod crash;
pub mod error;
pub mod fs;
pub mod import;
pub mod instance;
pub mod keybinds;
pub mod mod_meta;
pub mod model;
pub mod nbt;
pub mod passport;
pub mod paths;
pub mod ports;
pub mod store;
pub mod task;

pub use contract::{CONTRACT_VERSION, CoreCommand, CoreEvent};
pub use error::{CoreError, CoreResult, ErrorCode};
pub use task::{EventSink, TaskRegistry};

/// Версія ядра (для `CoreEvent::CoreReady` та діагностики).
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
