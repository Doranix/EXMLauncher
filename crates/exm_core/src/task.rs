//! Реєстр активних фонових задач та їх скасування через `CancellationToken`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::contract::CoreEvent;
use crate::model::{InstanceId, TaskId};

/// Канал публікації подій із ядра/сервісів у UI.
#[derive(Debug, Clone)]
pub struct EventSink {
    tx: mpsc::Sender<CoreEvent>,
}

impl EventSink {
    pub fn new(tx: mpsc::Sender<CoreEvent>) -> Self {
        Self { tx }
    }

    pub async fn emit(&self, event: CoreEvent) {
        let _ = self.tx.send(event).await;
    }

    pub fn try_emit(&self, event: CoreEvent) {
        let _ = self.tx.try_send(event);
    }
}

type TaskEntry = (CancellationToken, Option<InstanceId>);

/// Потокобезпечний реєстр токенів скасування для активних фонових задач ядра.
#[derive(Debug, Default, Clone)]
pub struct TaskRegistry {
    tokens: Arc<Mutex<HashMap<TaskId, TaskEntry>>>,
}

impl TaskRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Реєструє нову глобальну задачу та повертає її токен скасування.
    pub fn register(&self, task_id: TaskId) -> CancellationToken {
        self.register_for_instance(task_id, None)
    }

    /// Реєструє задачу з прив'язкою до інстансу (щоб очистити при `DeleteInstance`).
    pub fn register_for_instance(
        &self,
        task_id: TaskId,
        instance_id: Option<InstanceId>,
    ) -> CancellationToken {
        let token = CancellationToken::new();
        if let Ok(mut guard) = self.tokens.lock() {
            guard.insert(task_id, (token.clone(), instance_id));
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
            && let Some((token, _)) = guard.remove(&task_id)
        {
            token.cancel();
            return true;
        }
        false
    }

    /// Скасовує всі задачі, прив'язані до конкретного інстансу, повертає їхні `TaskId`.
    pub fn cancel_for_instance(&self, instance_id: InstanceId) -> Vec<TaskId> {
        let mut cancelled = Vec::new();
        if let Ok(mut guard) = self.tokens.lock() {
            let ids: Vec<TaskId> = guard
                .iter()
                .filter_map(|(id, (_, inst))| (*inst == Some(instance_id)).then_some(*id))
                .collect();
            for id in ids {
                if let Some((token, _)) = guard.remove(&id) {
                    token.cancel();
                    cancelled.push(id);
                }
            }
        }
        cancelled
    }

    /// Скасовує всі активні задачі (наприклад, при `Shutdown`).
    pub fn cancel_all(&self) {
        if let Ok(mut guard) = self.tokens.lock() {
            for (_, (token, _)) in guard.drain() {
                token.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancels_only_tasks_for_deleted_instance() {
        let reg = TaskRegistry::new();
        let inst_a = InstanceId::new();
        let inst_b = InstanceId::new();

        let t_a1 = TaskId::new();
        let t_a2 = TaskId::new();
        let t_b = TaskId::new();
        let t_global = TaskId::new();

        let tok_a1 = reg.register_for_instance(t_a1, Some(inst_a));
        let tok_a2 = reg.register_for_instance(t_a2, Some(inst_a));
        let tok_b = reg.register_for_instance(t_b, Some(inst_b));
        let tok_g = reg.register(t_global);

        let cancelled = reg.cancel_for_instance(inst_a);
        assert_eq!(cancelled.len(), 2);
        assert!(tok_a1.is_cancelled());
        assert!(tok_a2.is_cancelled());
        assert!(!tok_b.is_cancelled());
        assert!(!tok_g.is_cancelled());
    }
}
