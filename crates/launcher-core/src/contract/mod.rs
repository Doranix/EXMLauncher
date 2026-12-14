//! # Публічний асинхронний контракт `launcher-core` ↔ `launcher-ui`
//!
//! UI **ніколи** не викликає підсистеми ядра напряму. Уся взаємодія — це:
//! * **UI → Core:** [`CoreCommand`] через [`CoreHandle::send`](crate::CoreHandle::send)
//!   (необмежений `mpsc`, відправка не блокує UI-потік);
//! * **Core → UI:** потік [`CoreEvent`] (обмежений `mpsc`, у UI —
//!   підписка Iced `Subscription`).
//!
//! ## Правила еволюції контракту
//! 1. Обидва enum позначені `#[non_exhaustive]`: **додавати** варіанти можна.
//! 2. **Видаляти/перейменовувати** варіанти й поля — лише з підняттям
//!    [`CONTRACT_VERSION`] і синхронним оновленням UI.
//! 3. Великі payload-и пакуються в `Box`, щоб розмір enum лишався малим.
//! 4. Команди не повертають результат напряму: результат приходить подією
//!    (`TaskStarted`/`TaskProgress`/`TaskFinished`, доменна подія або
//!    `ErrorOccurred`).

mod command;
mod event;

pub use command::{CoreCommand, CreateInstanceRequest, QuickPlay};
pub use event::CoreEvent;

/// Версія контракту. Піднімати при будь-якій несумісній зміні
/// [`CoreCommand`] / [`CoreEvent`].
pub const CONTRACT_VERSION: u32 = 1;
