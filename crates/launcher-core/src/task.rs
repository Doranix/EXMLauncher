//! Реєстр активних фонових задач та їх скасування через `CancellationToken`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use crate::model::TaskId;

/// Потокобезпечний реєстр токенів скасування для активних фонових задач ядра.
#[derive(Debug, Default, Clone)]
pub struct TaskRegistry {
    tokens: Arc<Mutex<HashMap<TaskId, CancellationToken>>>,
}

impl TaskRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Реєструє нову задачу та повертає її токен скасування.
    pub fn register(&self, task_id: TaskId) -> CancellationToken {
        let token = CancellationToken::new();
        if let Ok(mut guard) = self.tokens.lock() {
            guard.insert(task_id, token.clone());
        }
        token
    }

    /// Прибирає завершену задачу з реєстру.
    pub fn unregister(&self, task_id: TaskId) {
        if let Ok(mut guard) = self.tokens.lock() {
            guard.remove(&task_id);
        }
    }

    /// Скасовує активну задачу. Повертає `true`, якщо задачу знайдено.
    pub fn cancel(&self, task_id: TaskId) -> bool {
        if let Ok(mut guard) = self.tokens.lock()
            && let Some(token) = guard.remove(&task_id)
        {
            token.cancel();
            return true;
        }
        false
    }

    /// Скасовує всі активні задачі (наприклад, при `Shutdown`).
    pub fn cancel_all(&self) {
        if let Ok(mut guard) = self.tokens.lock() {
            for (_, token) in guard.drain() {
                token.cancel();
            }
        }
    }
}
