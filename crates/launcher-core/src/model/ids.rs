//! Строго типізовані ідентифікатори (newtype), щоб не плутати `Uuid` різних сутностей.
//!
//! **Публічний контракт:** серіалізуються прозоро (`#[serde(transparent)]`)
//! як рядок UUID / hex.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! uuid_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Новий випадковий ідентифікатор (UUID v4).
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

uuid_id!(
    /// Ідентифікатор інстансу (= ім'я директорії `instances/<id>/`).
    InstanceId
);
uuid_id!(
    /// Ідентифікатор збереженого акаунта (не плутати з UUID гравця).
    AccountId
);
uuid_id!(
    /// Ідентифікатор фонової задачі (завантаження, імпорт, синхронізація…).
    TaskId
);
uuid_id!(
    /// Ідентифікатор перехопленого артефакту `download-interceptor`.
    ArtifactId
);
uuid_id!(
    /// Ідентифікатор виділеного сервера (`servers/<id>/`).
    ServerId
);
uuid_id!(
    /// Ідентифікатор опублікованої сесії відкритого світу.
    WorldSessionId
);
uuid_id!(
    /// Ідентифікатор обчисленого плану синхронізації мод-бази.
    SyncPlanId
);

/// Ідентифікатор вузла мережі друзів — hex-представлення публічного ключа Ed25519.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub String);

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
