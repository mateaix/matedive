//! Bounded, secret-redacted run history persisted atomically (`0o600`, non-symlink `O_NOFOLLOW`)
//! for quick recall and 1-click re-run in the desktop HUD.

use chrono::Utc;
use dive_protocol::Mode;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const MAX_HISTORY_ENTRIES: usize = 32;
pub const MAX_HISTORY_PROMPT_CHARS: usize = 240;
pub const MAX_HISTORY_SUMMARY_CHARS: usize = 180;
pub const MAX_HISTORY_FILE_BYTES: u64 = 128 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunHistoryEntry {
    pub id: String,
    pub prompt: String,
    pub status: String,
    pub summary: String,
    pub mode: Mode,
    pub turns: u32,
    pub used_instant_channel: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedHistory {
    #[serde(default)]
    entries: VecDeque<RunHistoryEntry>,
}

fn sanitize_field(raw: &str, max_chars: usize) -> String {
    let redacted = dive_safety::error_text(raw.trim(), &[]);
    let cleaned: String = redacted
        .chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'..='\u{2064}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
            )
        })
        .map(|c| if c.is_control() || matches!(c, '<' | '>') { ' ' } else { c })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max_chars).collect()
}

fn sanitize_id(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    if cleaned.is_empty() { Uuid::new_v4().to_string() } else { cleaned }
}

fn normalize_loaded(raw: PersistedHistory) -> PersistedHistory {
    let mut entries = VecDeque::new();
    for e in raw.entries {
        let prompt = sanitize_field(&e.prompt, MAX_HISTORY_PROMPT_CHARS);
        if prompt.is_empty() {
            continue;
        }
        let summary = sanitize_field(&e.summary, MAX_HISTORY_SUMMARY_CHARS);
        let status = sanitize_field(&e.status, 32);
        let created_at = sanitize_field(&e.created_at, 40);
        entries.push_back(RunHistoryEntry {
            id: sanitize_id(&e.id),
            prompt,
            status: if status.is_empty() { "unknown".into() } else { status },
            summary,
            mode: e.mode,
            turns: e.turns,
            used_instant_channel: e.used_instant_channel,
            created_at,
        });
    }
    while entries.len() > MAX_HISTORY_ENTRIES {
        entries.pop_back();
    }
    PersistedHistory { entries }
}

fn load_history_file(path: &Path) -> PersistedHistory {
    let Ok(Some(bytes)) =
        dive_safety::private_fs::read_bounded_private(path, MAX_HISTORY_FILE_BYTES as usize)
    else {
        return PersistedHistory::default();
    };
    serde_json::from_slice::<PersistedHistory>(&bytes).map(normalize_loaded).unwrap_or_default()
}

fn save_history_file(path: &Path, data: &PersistedHistory) -> Result<(), String> {
    let payload = serde_json::to_vec(data).map_err(|e| format!("history encode: {e}"))?;
    dive_safety::private_fs::write_atomic_private(path, &payload, MAX_HISTORY_FILE_BYTES as usize)
}

struct HistoryInner {
    path: Option<PathBuf>,
    data: PersistedHistory,
}

/// Thread-safe, bounded, secret-redacted store of recent agent runs (newest first).
pub struct RunHistoryStore {
    inner: Mutex<HistoryInner>,
}

impl Default for RunHistoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl RunHistoryStore {
    pub fn new() -> Self {
        Self { inner: Mutex::new(HistoryInner { path: None, data: PersistedHistory::default() }) }
    }

    pub fn attach_file(&self, path: PathBuf) {
        let loaded = load_history_file(&path);
        let mut inner = self.inner.lock();
        inner.path = Some(path);
        inner.data = loaded;
    }

    pub fn record(
        &self,
        prompt: &str,
        mode: Mode,
        status: &str,
        summary: &str,
        turns: u32,
        used_instant_channel: bool,
    ) -> Result<RunHistoryEntry, String> {
        let clean_prompt = sanitize_field(prompt, MAX_HISTORY_PROMPT_CHARS);
        if clean_prompt.is_empty() {
            return Err("run history prompt is empty".to_string());
        }
        let clean_status = sanitize_field(status, 32);
        let entry = RunHistoryEntry {
            id: Uuid::new_v4().to_string(),
            prompt: clean_prompt,
            status: if clean_status.is_empty() { "unknown".into() } else { clean_status },
            summary: sanitize_field(summary, MAX_HISTORY_SUMMARY_CHARS),
            mode,
            turns,
            used_instant_channel,
            created_at: Utc::now().to_rfc3339(),
        };
        let mut inner = self.inner.lock();
        let prev = inner.data.clone();
        inner.data.entries.push_front(entry.clone());
        while inner.data.entries.len() > MAX_HISTORY_ENTRIES {
            inner.data.entries.pop_back();
        }
        if let Some(path) = inner.path.clone()
            && let Err(err) = save_history_file(&path, &inner.data)
        {
            inner.data = prev;
            return Err(err);
        }
        Ok(entry)
    }

    pub fn list(&self) -> Vec<RunHistoryEntry> {
        self.inner.lock().data.entries.iter().cloned().collect()
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut inner = self.inner.lock();
        let prev = inner.data.clone();
        inner.data.entries.clear();
        if let Some(path) = inner.path.clone()
            && let Err(err) = save_history_file(&path, &inner.data)
        {
            inner.data = prev;
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_sanitizes_evicts_and_persists_0600_without_symlink() {
        let dir = std::env::temp_dir().join(format!("matedive-hist-test-{}", Uuid::new_v4()));
        let path = dir.join("run_history.json");
        let store = RunHistoryStore::new();
        store.attach_file(path.clone());

        let e = store
            .record(
                "open https://example.com/a?token=secret99#fragsecret password=hunter2",
                Mode::Guide,
                "",
                "done\nBearer opaque_tok_987654 <tag>\u{202e}",
                1,
                false,
            )
            .unwrap();
        assert!(!e.prompt.contains("secret99"));
        assert!(!e.prompt.contains("fragsecret"));
        assert!(!e.prompt.contains("hunter2"));
        assert_eq!(e.status, "unknown");
        assert!(!e.summary.contains("opaque_tok_987654"));
        assert!(!e.summary.contains('\n'));
        assert!(!e.summary.contains('<'));
        assert!(!e.summary.contains('\u{202e}'));
        assert!(store.record("  \n\t ", Mode::Guide, "ok", "ok", 0, false).is_err());

        for i in 0..=MAX_HISTORY_ENTRIES {
            store.record(&format!("task-{i}"), Mode::DryRun, "Completed", "ok", 1, true).unwrap();
        }
        let items = store.list();
        assert_eq!(items.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(items[0].prompt, format!("task-{MAX_HISTORY_ENTRIES}"));
        assert!(items.iter().all(|it| it.prompt != "task-0"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dmeta = std::fs::symlink_metadata(&dir).unwrap();
            assert_eq!(dmeta.permissions().mode() & 0o777, 0o700);
            let meta = std::fs::symlink_metadata(&path).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }

        // Tampered on-disk JSON is sanitized & bounded on reload.
        let tampered = serde_json::json!({
            "entries": [{
                "id": "bad id!<script>\n".repeat(10),
                "prompt": "safe prompt",
                "status": "ok",
                "summary": "Bearer another_raw_token_555",
                "mode": "dry-run",
                "turns": 1,
                "used_instant_channel": false,
                "created_at": "2026-01-01<x>\u{202e}".repeat(10)
            }]
        });
        std::fs::write(&path, serde_json::to_vec(&tampered).unwrap()).unwrap();
        let reloaded = RunHistoryStore::new();
        reloaded.attach_file(path.clone());
        let ritems = reloaded.list();
        assert_eq!(ritems.len(), 1);
        assert!(ritems[0].id.len() <= 64 && !ritems[0].id.contains('<'));
        assert!(ritems[0].created_at.len() <= 40 && !ritems[0].created_at.contains('\u{202e}'));
        assert!(!ritems[0].summary.contains("another_raw_token_555"));

        // Oversized file fails closed to empty.
        std::fs::write(&path, vec![b' '; (MAX_HISTORY_FILE_BYTES + 16) as usize]).unwrap();
        let over = RunHistoryStore::new();
        over.attach_file(path.clone());
        assert!(over.list().is_empty());

        // Symlink rollback: replacing target with symlink refuses both record() and clear().
        #[cfg(unix)]
        {
            let target = dir.join("outside.txt");
            std::fs::write(&target, b"keep").unwrap();
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();
            assert!(reloaded.record("blocked", Mode::Guide, "ok", "ok", 1, false).is_err());
            assert!(reloaded.clear().is_err());
            assert_eq!(reloaded.list().len(), 1);
            assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
