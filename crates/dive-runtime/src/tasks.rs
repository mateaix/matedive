use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use tokio::sync::Notify;
use tokio::sync::futures::Notified;
use tokio::task::AbortHandle;
use uuid::Uuid;

pub const MAX_STEER_QUEUE: usize = 16;
pub const MAX_STEER_BYTES: usize = 2_048;
pub const MAX_TRACKED_TASKS: usize = 64;
pub const MAX_TASK_TEXT_BYTES: usize = 1_024;
const MAX_TASK_SUMMARY_CHARS: usize = 240;

/// Bounded, lost-wakeup-free queue for mid-flight user steering messages.
/// Pushing a message immediately wakes any in-flight `Brain` stream or settle sleep.
pub struct SteeringQueue {
    queue: Mutex<VecDeque<String>>,
    notify: Notify,
}

impl Default for SteeringQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl SteeringQueue {
    pub fn new() -> Self {
        Self { queue: Mutex::new(VecDeque::new()), notify: Notify::new() }
    }

    /// Validates and enqueues a steering directive, waking waiting listeners.
    /// Rejects empty, oversized, or overflowed queues so user input is never silently dropped.
    pub fn push(&self, text: &str) -> Result<usize, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("steering message must not be empty".to_string());
        }
        if trimmed.len() > MAX_STEER_BYTES {
            return Err(format!("steering message exceeds {MAX_STEER_BYTES} bytes"));
        }
        let len = {
            let mut q = self.queue.lock();
            if q.len() >= MAX_STEER_QUEUE {
                return Err("steering queue is full".to_string());
            }
            q.push_back(trimmed.to_string());
            q.len()
        };
        self.notify.notify_waiters();
        Ok(len)
    }

    pub fn drain_all(&self) -> Vec<String> {
        self.queue.lock().drain(..).collect()
    }

    pub fn has_pending(&self) -> bool {
        !self.queue.lock().is_empty()
    }

    pub fn len(&self) -> usize {
        self.queue.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.lock().is_empty()
    }

    pub fn clear(&self) {
        self.queue.lock().clear();
    }

    /// Returns a future woken when a new steering message is pushed.
    /// Callers MUST call `notified.as_mut().enable()` BEFORE checking `has_pending()`
    /// to avoid lost wakeups with `notify_waiters()`.
    pub fn notified(&self) -> Notified<'_> {
        self.notify.notified()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Pending,
    Running,
    Completed,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSummary {
    pub id: String,
    pub summary: String,
    pub status: TaskStatus,
    pub delegated: bool,
    pub created_at: String,
}

struct TaskStore {
    order: VecDeque<String>,
    items: BTreeMap<String, TaskSummary>,
    handles: BTreeMap<String, AbortHandle>,
}

/// Bounded registry of tracked and delegated session tasks.
/// All stored summaries are privacy-redacted and truncated before persisting in memory.
pub struct TaskManager {
    store: Mutex<TaskStore>,
}

impl Default for TaskManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskManager {
    pub fn new() -> Self {
        Self {
            store: Mutex::new(TaskStore {
                order: VecDeque::new(),
                items: BTreeMap::new(),
                handles: BTreeMap::new(),
            }),
        }
    }

    pub fn add(&self, text: &str, delegated: bool) -> Result<TaskSummary, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("task text must not be empty".to_string());
        }
        if trimmed.len() > MAX_TASK_TEXT_BYTES {
            return Err(format!("task text exceeds {MAX_TASK_TEXT_BYTES} bytes"));
        }
        let redacted = dive_safety::redact(trimmed, &[]);
        let sanitized: String = redacted
            .chars()
            .map(|c| if c.is_control() || matches!(c, '\r' | '\n' | '<' | '>') { ' ' } else { c })
            .collect();
        let summary: String = sanitized.trim().chars().take(MAX_TASK_SUMMARY_CHARS).collect();
        let item = TaskSummary {
            id: Uuid::new_v4().to_string(),
            summary,
            status: TaskStatus::Pending,
            delegated,
            created_at: Utc::now().to_rfc3339(),
        };
        let mut store = self.store.lock();
        while store.items.len() >= MAX_TRACKED_TASKS {
            // Prefer evicting the oldest terminal task before aborting an active one.
            let evict_pos = store
                .order
                .iter()
                .position(|id| {
                    store.items.get(id).is_some_and(|t| {
                        matches!(
                            t.status,
                            TaskStatus::Completed | TaskStatus::Stopped | TaskStatus::Failed
                        )
                    })
                })
                .unwrap_or(0);
            if let Some(oldest) = store.order.remove(evict_pos) {
                store.items.remove(&oldest);
                if let Some(handle) = store.handles.remove(&oldest) {
                    handle.abort();
                }
            } else {
                break;
            }
        }
        store.order.push_back(item.id.clone());
        store.items.insert(item.id.clone(), item.clone());
        Ok(item)
    }

    /// Attaches an async `AbortHandle` to a delegated task and transitions it to `Running`.
    /// Returns `true` if attached, or `false` if already stopped/evicted (and aborts the handle).
    pub fn attach_handle(&self, id: &str, handle: AbortHandle) -> bool {
        let mut store = self.store.lock();
        match store.items.get_mut(id) {
            Some(item) if matches!(item.status, TaskStatus::Pending | TaskStatus::Running) => {
                item.status = TaskStatus::Running;
                if let Some(prev) = store.handles.insert(id.to_string(), handle) {
                    prev.abort();
                }
                true
            }
            _ => {
                drop(store);
                handle.abort();
                false
            }
        }
    }

    pub fn set_status(&self, id: &str, status: TaskStatus) {
        let mut store = self.store.lock();
        if let Some(item) = store.items.get_mut(id) {
            item.status = status;
        }
        if matches!(status, TaskStatus::Completed | TaskStatus::Stopped | TaskStatus::Failed) {
            store.handles.remove(id);
        }
    }

    pub fn list(&self) -> Vec<TaskSummary> {
        let store = self.store.lock();
        store.order.iter().filter_map(|id| store.items.get(id).cloned()).collect()
    }

    pub fn active_count(&self) -> usize {
        self.store
            .lock()
            .items
            .values()
            .filter(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::Running))
            .count()
    }

    /// Produces a concise, redacted summary of up to 8 recent tasks for model feedback.
    pub fn status_report(&self) -> String {
        let store = self.store.lock();
        if store.order.is_empty() {
            return "Tasks: none".to_string();
        }
        let recent: Vec<String> = store
            .order
            .iter()
            .rev()
            .take(8)
            .filter_map(|id| store.items.get(id))
            .map(|t| {
                let tag = if t.delegated { "delegated" } else { "note" };
                let short_id: String = t.id.chars().take(8).collect();
                format!("[{short_id}] {tag} {:?}: {}", t.status, t.summary)
            })
            .collect();
        format!("Tasks ({} total):\n{}", store.items.len(), recent.join("\n"))
    }

    /// Aborts all active delegated task handles and marks all pending/running tasks `Stopped`.
    pub fn stop_all(&self) -> usize {
        let mut handles = Vec::new();
        let mut stopped = 0usize;
        {
            let mut store = self.store.lock();
            handles.extend(std::mem::take(&mut store.handles).into_values());
            for item in store.items.values_mut() {
                if matches!(item.status, TaskStatus::Pending | TaskStatus::Running) {
                    item.status = TaskStatus::Stopped;
                    stopped += 1;
                }
            }
        }
        for handle in handles {
            handle.abort();
        }
        stopped
    }
}
