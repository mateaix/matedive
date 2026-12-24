use crate::AppState;
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tauri_plugin_updater::UpdaterExt;

const MAX_RELEASE_NOTES_CHARS: usize = 4_000;
const PROGRESS_EMIT_STEP_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct DesktopUpdateInfo {
    pub current_version: String,
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub release_date: Option<String>,
    pub release_notes: Option<String>,
    pub checked_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesktopUpdateProgress {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesktopUpdateInstallResult {
    pub installed: bool,
    pub version: Option<String>,
    pub message: String,
}

/// RAII guard preventing concurrent update downloads or installations.
struct UpdaterBusyGuard {
    flag: Arc<AtomicBool>,
}

impl UpdaterBusyGuard {
    fn try_acquire(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self { flag: flag.clone() })
    }
}

impl Drop for UpdaterBusyGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

fn current_epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Strips control characters (keeping `\n`/`\t`), invisible/bidi code points,
/// trims whitespace, and caps length in O(n) for safe UI display.
pub fn sanitize_release_notes(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len().min(MAX_RELEASE_NOTES_CHARS));
    let mut count = 0usize;
    for ch in raw.chars() {
        if dive_safety::is_invisible_char(ch) {
            continue;
        }
        if ch.is_control() && ch != '\n' && ch != '\t' {
            continue;
        }
        if count >= MAX_RELEASE_NOTES_CHARS {
            break;
        }
        out.push(ch);
        count += 1;
    }
    let trimmed = out.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
}

/// Redacts secrets/URLs and strips control/bidi/invisible characters from updater errors.
pub fn sanitize_error_text(raw: &str) -> String {
    let redacted = dive_safety::error_text(raw, &[]);
    let mut out = String::with_capacity(redacted.len());
    for ch in redacted.chars() {
        if dive_safety::is_invisible_char(ch) || ch.is_control() {
            continue;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

pub fn compute_progress_percent(downloaded: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|&t| t > 0)?;
    let pct = (u128::from(downloaded).saturating_mul(100)) / u128::from(total);
    Some(pct.min(100) as u8)
}

fn emit_progress(
    app: &AppHandle,
    stage: &str,
    downloaded: u64,
    total: Option<u64>,
    pct: Option<u8>,
) {
    let _ = app.emit_to(
        "main",
        "updater://progress",
        DesktopUpdateProgress {
            stage: stage.to_string(),
            downloaded_bytes: downloaded,
            total_bytes: total,
            percent: pct,
        },
    );
}

#[tauri::command]
pub async fn check_desktop_update(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<DesktopUpdateInfo, String> {
    crate::require_window(&window, "main")?;
    let current_version = app.package_info().version.to_string();
    let updater = app.updater().map_err(|e| {
        format!("Failed to initialize updater: {}", sanitize_error_text(&e.to_string()))
    })?;
    let update = updater.check().await.map_err(|e| {
        format!("Failed to check for updates: {}", sanitize_error_text(&e.to_string()))
    })?;
    let checked_at_ms = current_epoch_ms();

    if let Some(u) = update {
        let release_notes = u.body.as_deref().and_then(sanitize_release_notes);
        Ok(DesktopUpdateInfo {
            current_version,
            update_available: true,
            latest_version: Some(u.version),
            release_date: u.date.map(|d| d.to_string()),
            release_notes,
            checked_at_ms,
        })
    } else {
        Ok(DesktopUpdateInfo {
            current_version,
            update_available: false,
            latest_version: None,
            release_date: None,
            release_notes: None,
            checked_at_ms,
        })
    }
}

#[tauri::command]
pub async fn install_desktop_update(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DesktopUpdateInstallResult, String> {
    crate::require_window(&window, "main")?;
    if state.session.agent_busy.load(Ordering::SeqCst) {
        return Err(
            "Cannot install an update while a task is running. Stop the active task first."
                .to_string(),
        );
    }
    let Some(busy_guard) = UpdaterBusyGuard::try_acquire(&state.updater_busy) else {
        return Err("An update is already downloading or installing.".to_string());
    };

    let updater = app.updater().map_err(|e| {
        format!("Failed to initialize updater: {}", sanitize_error_text(&e.to_string()))
    })?;
    let Some(update) = updater.check().await.map_err(|e| {
        format!("Failed to check for updates: {}", sanitize_error_text(&e.to_string()))
    })?
    else {
        return Ok(DesktopUpdateInstallResult {
            installed: false,
            version: None,
            message: "Already on the latest version.".to_string(),
        });
    };

    let target_version = update.version.clone();
    let app_for_chunk = app.clone();
    let mut downloaded: u64 = 0;
    let mut last_emitted_bytes: u64 = 0;
    let mut last_percent: Option<u8> = None;

    emit_progress(&app, "downloading", 0, None, Some(0));

    // Download and verify Ed25519 signature + signed version BEFORE tearing down
    // active voice, live, overlay, or local server sessions.
    let bytes = update
        .download(
            move |chunk_length, content_length| {
                downloaded = downloaded.saturating_add(chunk_length as u64);
                let pct = compute_progress_percent(downloaded, content_length);
                let advanced_bytes =
                    downloaded.saturating_sub(last_emitted_bytes) >= PROGRESS_EMIT_STEP_BYTES;
                if advanced_bytes || pct != last_percent {
                    last_emitted_bytes = downloaded;
                    last_percent = pct;
                    emit_progress(&app_for_chunk, "downloading", downloaded, content_length, pct);
                }
            },
            || {},
        )
        .await
        .map_err(|err| {
            format!(
                "Failed to download update {target_version}: {}",
                sanitize_error_text(&err.to_string())
            )
        })?;

    // Atomically lock `agent_busy` right before teardown + install so no task,
    // Live delegation, or remote ingress job can race with replacing the binary.
    let agent_guard = dive_runtime::BusyGuard::try_acquire(state.session.agent_busy.clone())
        .map_err(|_| {
            "Cannot install an update while a task is running. Stop the active task first."
                .to_string()
        })?;

    state.talk.force_clear();
    state.voice.stop_all();
    state.live.stop_sync();
    state.overlay.cancel_confirm("Installing update");
    state.servers.stop_mcp();
    state.servers.stop_governance();

    emit_progress(&app, "installing", bytes.len() as u64, Some(bytes.len() as u64), Some(100));

    if let Err(err) = update.install(bytes) {
        drop(agent_guard);
        return Err(format!(
            "Failed to install update {target_version}: {}",
            sanitize_error_text(&err.to_string())
        ));
    }

    // Note: On Windows, `update.install` invokes `std::process::exit(0)` internally
    // after launching the passive installer, so teardown above already ran.
    emit_progress(&app, "restarting", 0, None, Some(100));
    drop(agent_guard);
    drop(busy_guard);
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_release_notes_strips_controls_and_invisible_chars_and_caps_length() {
        assert_eq!(sanitize_release_notes("   \n\t\u{200B}\u{202E}  "), None);
        let cleaned =
            sanitize_release_notes("Line 1\u{202E}\x07\x1b\n\tLine 2\u{200B} ok").unwrap();
        assert_eq!(cleaned, "Line 1\n\tLine 2 ok");

        let huge = "a".repeat(MAX_RELEASE_NOTES_CHARS + 500);
        let capped = sanitize_release_notes(&huge).unwrap();
        assert_eq!(capped.chars().count(), MAX_RELEASE_NOTES_CHARS);
    }

    #[test]
    fn sanitize_error_text_strips_controls_and_bidi_chars() {
        let cleaned = sanitize_error_text("network\x1b[31m fail\u{202E}\u{200B}\n");
        assert!(!cleaned.contains('\x1b'));
        assert!(!cleaned.contains('\u{202E}'));
        assert!(!cleaned.contains('\u{200B}'));
        assert!(!cleaned.contains('\n'));
        assert!(cleaned.contains("network"));
    }

    #[test]
    fn compute_progress_percent_handles_bounds_and_unknown_total() {
        assert_eq!(compute_progress_percent(50, None), None);
        assert_eq!(compute_progress_percent(50, Some(0)), None);
        assert_eq!(compute_progress_percent(0, Some(100)), Some(0));
        assert_eq!(compute_progress_percent(50, Some(200)), Some(25));
        assert_eq!(compute_progress_percent(250, Some(200)), Some(100));
        assert_eq!(compute_progress_percent(u64::MAX, Some(u64::MAX)), Some(100));
    }

    #[test]
    fn updater_busy_guard_prevents_overlap_and_releases_on_drop() {
        let flag = Arc::new(AtomicBool::new(false));
        let g1 = UpdaterBusyGuard::try_acquire(&flag);
        assert!(g1.is_some());
        assert!(flag.load(Ordering::SeqCst));
        assert!(UpdaterBusyGuard::try_acquire(&flag).is_none());
        drop(g1);
        assert!(!flag.load(Ordering::SeqCst));
        assert!(UpdaterBusyGuard::try_acquire(&flag).is_some());
    }
}
