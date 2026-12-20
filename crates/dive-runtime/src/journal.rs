//! Crash-safe persistent journal of held keyboard modifiers and mouse drag origin.
//!
//! Before emitting any OS `Hold` down-edge, `Session` writes its `(pid, start_time_us,
//! held_keys, mouse_pressed_at)` record via `dive_safety::private_fs` (`0o700` dir, `0o600` file).
//! If the process crashes while holding a key or mouse button, the next startup sweeps stale
//! entries whose `(pid, start_time_us)` is no longer alive and produces safe release events
//! (`Move` + `MouseUp` back to drag origin, then reverse-order `KeyUp`).

use dive_action::{HeldState, PlannedEvent, ProcessProbe};
use dive_protocol::MouseButton;
use dive_safety::private_fs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Hard size cap for one per-process journal record (`16 KiB`).
pub const MAX_JOURNAL_BYTES: usize = 16 * 1024;
const MAX_HELD_KEYS: usize = 32;
const MAX_KEY_NAME_LEN: usize = 64;
const MAX_SWEEP_FILES: usize = 128;
const MAX_TOTAL_DIR_SCAN: usize = 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct JournalRecord {
    pid: u32,
    start_time_us: i64,
    #[serde(default)]
    held_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mouse_origin: Option<(f64, f64)>,
}

/// Persistent per-process held-input journal backed by `dive_safety::private_fs`.
#[derive(Debug, Clone)]
pub struct HeldJournal {
    dir: PathBuf,
    pid: u32,
    start_time_us: i64,
}

impl HeldJournal {
    /// Creates a journal anchored at `dir` for `(pid, start_time_us)`.
    pub fn new(dir: PathBuf, pid: u32, start_time_us: i64) -> Self {
        Self { dir, pid, start_time_us }
    }

    /// Creates a journal for the current process using `probe.start_time_us(pid)`.
    pub fn for_current_process(dir: PathBuf, probe: &dyn ProcessProbe) -> Option<Self> {
        let pid = std::process::id();
        let start_time_us = probe.start_time_us(pid)?;
        Some(Self::new(dir, pid, start_time_us))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn own_path(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.pid))
    }

    /// Persists `held` atomically before OS down-edges are emitted.
    /// Removes the journal file when neither mouse nor keys are held.
    pub fn record(&self, held: &HeldState) -> Result<(), String> {
        if held.mouse_pressed_at.is_none() && held.held_keys.is_empty() {
            return private_fs::remove_private_file_if_exists(&self.own_path());
        }
        if held.held_keys.len() > MAX_HELD_KEYS {
            return Err("held journal key limit exceeded".to_string());
        }
        let clean_keys: Vec<String> = held
            .held_keys
            .iter()
            .filter(|k| {
                !k.is_empty() && k.len() <= MAX_KEY_NAME_LEN && k.chars().all(|c| !c.is_control())
            })
            .cloned()
            .collect();
        let mouse_origin = held
            .mouse_pressed_at
            .filter(|p| p.x.is_finite() && p.y.is_finite())
            .map(|p| (p.x, p.y));
        if mouse_origin.is_none() && clean_keys.is_empty() {
            return private_fs::remove_private_file_if_exists(&self.own_path());
        }
        let rec = JournalRecord {
            pid: self.pid,
            start_time_us: self.start_time_us,
            held_keys: clean_keys,
            mouse_origin,
        };
        let payload = serde_json::to_vec(&rec).map_err(|e| format!("journal encode: {e}"))?;
        private_fs::write_atomic_private(&self.own_path(), &payload, MAX_JOURNAL_BYTES)
    }

    /// Safely removes this process's own journal file if present.
    pub fn clear(&self) {
        let _ = private_fs::remove_private_file_if_exists(&self.own_path());
    }

    /// Scans `self.dir` for stale `*.json` entries from crashed processes, quarantines
    /// unreadable/corrupt files as `*.unreadable`, skips live matching `(pid, start_time_us)`
    /// peers and `self.pid`, and returns safe release events for dead or PID-reused entries.
    pub fn sweep_stale_entries(
        &self,
        probe: &dyn ProcessProbe,
        is_pid_alive: impl Fn(u32) -> bool,
    ) -> Vec<PlannedEvent> {
        let mut events = Vec::new();
        if !self.dir.exists() || private_fs::ensure_private_dir(&self.dir).is_err() {
            return events;
        }
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return events;
        };
        let mut json_seen = 0usize;
        for entry in entries.take(MAX_TOTAL_DIR_SCAN).flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            json_seen += 1;
            if json_seen > MAX_SWEEP_FILES {
                break;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                continue;
            }
            let raw = match private_fs::read_bounded_private(&path, MAX_JOURNAL_BYTES) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(_) => {
                    quarantine_file(&path);
                    continue;
                }
            };
            let Ok(rec) = serde_json::from_slice::<JournalRecord>(&raw) else {
                quarantine_file(&path);
                continue;
            };
            let stem_matches =
                path.file_stem().and_then(|s| s.to_str()) == Some(rec.pid.to_string().as_str());
            if rec.pid == 0 || rec.held_keys.len() > MAX_HELD_KEYS || !stem_matches {
                quarantine_file(&path);
                continue;
            }
            // Never touch our own live instance (same PID AND same start_time_us).
            if rec.pid == self.pid && rec.start_time_us == self.start_time_us {
                continue;
            }
            if is_pid_alive(rec.pid) {
                // Skip live peers when start_time_us matches OR when probe transiently returns None.
                match probe.start_time_us(rec.pid) {
                    None => continue,
                    Some(actual) if actual == rec.start_time_us => continue,
                    Some(_) => {}
                }
            }
            if let Some((x, y)) = rec.mouse_origin
                && x.is_finite()
                && y.is_finite()
            {
                events.push(PlannedEvent::Move { x, y });
                events.push(PlannedEvent::MouseUp { x, y, button: MouseButton::Left });
            }
            for key in rec.held_keys.into_iter().rev() {
                if !key.is_empty()
                    && key.len() <= MAX_KEY_NAME_LEN
                    && key.chars().all(|c| !c.is_control())
                {
                    events.push(PlannedEvent::KeyUp { key });
                }
            }
            let _ = private_fs::remove_private_file_if_exists(&path);
        }
        events
    }
}

fn quarantine_file(path: &Path) {
    let Ok(src_meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if src_meta.file_type().is_symlink() || !src_meta.file_type().is_file() {
        return;
    }
    let mut bad = path.to_path_buf();
    bad.set_extension("unreadable");
    if std::fs::symlink_metadata(&bad).is_ok() {
        return;
    }
    let _ = std::fs::rename(path, bad);
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::Point;
    use std::collections::HashMap;

    struct MockProbe(HashMap<u32, i64>);

    impl ProcessProbe for MockProbe {
        fn start_time_us(&self, pid: u32) -> Option<i64> {
            self.0.get(&pid).copied()
        }
    }

    #[test]
    fn records_clears_sweeps_stale_and_quarantines_corrupt_entries() {
        let dir = std::env::temp_dir().join(format!("matedive-journal-{}", uuid::Uuid::new_v4()));
        let own = HeldJournal::new(dir.clone(), 100, 1_000);

        // Record held mouse + keys, verify file exists, then clear when empty.
        let mut held = HeldState {
            mouse_pressed_at: Some(Point::new(12.0, 34.0)),
            held_keys: vec!["command".into(), "shift".into()],
        };
        own.record(&held).unwrap();
        assert!(own.own_path().exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(own.own_path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Peer 200 is DEAD -> must sweep and emit Move + MouseUp + reverse KeyUps.
        let dead_peer = HeldJournal::new(dir.clone(), 200, 2_000);
        dead_peer.record(&held).unwrap();

        // Peer 300 is ALIVE with matching start_time_us -> must be preserved.
        let live_peer = HeldJournal::new(dir.clone(), 300, 3_000);
        live_peer.record(&held).unwrap();

        // Peer 400 has same PID alive but DIFFERENT start_time_us (PID reuse!) -> must sweep.
        let reused_peer = HeldJournal::new(dir.clone(), 400, 4_000);
        reused_peer
            .record(&HeldState { mouse_pressed_at: None, held_keys: vec!["control".into()] })
            .unwrap();

        // Peer 500 is ALIVE but probe transiently returns None -> must NOT be swept.
        let unknown_live = HeldJournal::new(dir.clone(), 500, 5_000);
        unknown_live
            .record(&HeldState { mouse_pressed_at: None, held_keys: vec!["option".into()] })
            .unwrap();

        // Corrupt JSON file -> must be quarantined as `.unreadable`.
        let corrupt = dir.join("999.json");
        std::fs::write(&corrupt, b"{not json").unwrap();

        let mut map = HashMap::new();
        map.insert(100, 1_000);
        map.insert(300, 3_000);
        map.insert(400, 9_999); // different start time -> PID reused
        let probe = MockProbe(map);

        let evs = own.sweep_stale_entries(&probe, |pid| matches!(pid, 100 | 300 | 400 | 500));
        assert!(!dead_peer.own_path().exists());
        assert!(!reused_peer.own_path().exists());
        assert!(own.own_path().exists());
        assert!(live_peer.own_path().exists());
        assert!(unknown_live.own_path().exists());
        assert!(!corrupt.exists());
        assert!(dir.join("999.unreadable").exists());

        // Same PID with DIFFERENT start_time_us (crashed earlier instance reused our PID) MUST sweep.
        let mut restarted_map = HashMap::new();
        restarted_map.insert(100, 88_888);
        let restarted_probe = MockProbe(restarted_map);
        let restarted = HeldJournal::new(dir.clone(), 100, 88_888);
        let self_reuse_evs = restarted.sweep_stale_entries(&restarted_probe, |pid| pid == 100);
        assert!(self_reuse_evs.contains(&PlannedEvent::KeyUp { key: "command".into() }));
        assert!(!own.own_path().exists());

        // Verify dead peer emits drag-origin release and reverse key release order.
        assert!(evs.contains(&PlannedEvent::Move { x: 12.0, y: 34.0 }));
        assert!(evs.contains(&PlannedEvent::MouseUp {
            x: 12.0,
            y: 34.0,
            button: MouseButton::Left
        }));
        assert!(evs.contains(&PlannedEvent::KeyUp { key: "control".into() }));
        let shift_idx = evs.iter().position(|e| e == &PlannedEvent::KeyUp { key: "shift".into() });
        let cmd_idx = evs.iter().position(|e| e == &PlannedEvent::KeyUp { key: "command".into() });
        assert!(shift_idx.unwrap() < cmd_idx.unwrap());

        // Empty state removes own file cleanly.
        held.mouse_pressed_at = None;
        held.held_keys.clear();
        own.record(&held).unwrap();
        assert!(!own.own_path().exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
