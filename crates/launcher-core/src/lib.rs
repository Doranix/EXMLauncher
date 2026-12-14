//! # launcher-core
//!
//! Ядро EXMLauncher без жодної залежності від GUI.
//!
//! ## Що тут живе
//! * [`contract`] — **публічний асинхронний контракт** між ядром і UI
//!   ([`CoreCommand`] / [`CoreEvent`]). Це межа, яку не можна ламати без потреби.
//! * [`model`] — базові структури даних (інстанси, компоненти, акаунти,
//!   перехоплені артефакти, маніфест синхронізації, друзі, сервери).
//! * [`runtime`] — актор ядра: приймає команди, емітить події, ізолює паніки
//!   заглушок, щоб одна нереалізована гілка не валила весь рантайм.
//! * [`ports`] — трейти-«порти», через які ядро викликає підсистеми з
//!   `launcher-modplatform` і `launcher-net` (інверсія залежностей: ці крейти
//!   залежать від ядра, а не навпаки).
//! * Підсистеми Фази 1: [`net_job`], [`meta`], [`store`], [`java`], [`auth`],
//!   [`launch`], [`instance`], [`import`], а також [`fs`], [`paths`], [`config`].
//!
//! ## Архітектурні інваріанти (див. `rust_minecraft_launcher.md`, розділ 1)
//! 1. Жодного блокуючого I/O в UI-потоці — усе тут асинхронне (`tokio`).
//! 2. Plain-text first: TOML/JSON, сумісність із Prism (`instance.cfg`, `mmc-pack.json`).
//! 3. Атомарний запис конфігів, захист від Path Traversal, валідація хешів.

// SCAFFOLD: каркас містить заглушки `todo!()` з невикористаними параметрами.
// Прибрати цей allow, коли всі заглушки крейта будуть реалізовані.
#![allow(unused_variables, dead_code)]

pub mod auth;
pub mod config;
pub mod contract;
pub mod crash;
pub mod discord_rpc;
pub mod error;
pub mod fs;
pub mod import;
pub mod instance;
pub mod java;
pub mod launch;
pub mod loaders;
pub mod logs_upload;
pub mod meta;
pub mod mod_meta;
pub mod model;
pub mod nbt;
pub mod net_job;
pub mod paths;
pub mod ports;
pub mod runtime;
pub mod skins;
pub mod skins_preset;
pub mod store;
pub mod task;
pub mod tools;
pub mod updater;

pub use contract::{CONTRACT_VERSION, CoreCommand, CoreEvent};
pub use error::{CoreError, CoreResult, ErrorCode};
pub use runtime::{CoreBootstrap, CoreHandle, CoreServices, EventSink};

/// Версія ядра (для `CoreEvent::CoreReady` та діагностики).
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
