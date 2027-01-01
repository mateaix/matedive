mod branding;
mod hotkeys;
mod live;
mod model_hub;
mod overlay;
mod servers;
mod storage;
mod tray;
mod updater;
mod voice;

use dive_capture::{CaptureScope, TargetBinding};
use dive_governance::{AuditEvent, AuditSink, LocalGovernance};
use dive_model::{Provider, ProviderConfig, ProviderKind, RedactedSecret, build_provider};
use dive_overlay::{BuddyVisualState, ConfirmSnapshot};
use dive_protocol::{CoordinateSpace, DrawCommand, DrawShape, Locale, Mode, Point, Rect};
use dive_runtime::{
    Brain, HarnessEvent, RunStatus, RuntimeStatus, Session, match_instant, safe_command_summary,
};
use hotkeys::HotkeyStatus;
use live::{LiveConfigInput, LiveController, LiveUiStatus};
use overlay::{OverlayController, OverlaySnapshot, reset_click_through};
use parking_lot::Mutex;
use serde::Serialize;
use servers::{ControlPlaneManager, ControlPlaneStatus, GovStartInfo, McpStartInfo};
use std::sync::Arc;
use storage::{PersistedLive, PersistedProvider, PersistedSettings, PersistedStt, SecretSlot};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
#[cfg(target_os = "macos")]
use tauri_plugin_opener::OpenerExt;
use voice::{SttConfigInput, TranscriptResult, VoiceController, VoiceStatus};

#[derive(Debug, Clone, Serialize)]
pub struct ObserveSummary {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub changed: bool,
    pub element_count: usize,
    pub secure_field_count: usize,
}

#[cfg(target_os = "macos")]
type NativePermissions = dive_macos::MacPermissions;
#[cfg(not(target_os = "macos"))]
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct NativePermissions {
    pub screen_recording: bool,
    pub accessibility: bool,
    pub listen_events: bool,
    pub post_events: bool,
}

#[cfg(target_os = "macos")]
type NativeWindowInfo = dive_macos::WindowInfo;
#[cfg(not(target_os = "macos"))]
#[derive(Debug, Clone, Serialize)]
pub struct NativeWindowInfo {
    pub window_id: u32,
    pub pid: u32,
    pub owner_name: String,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderStatus {
    pub kind: ProviderKind,
    pub model: String,
    pub base_url: String,
    pub has_api_key: bool,
    pub coordinate_space: CoordinateSpace,
}

#[derive(Debug, serde::Deserialize)]
struct ProviderConfigInput {
    kind: ProviderKind,
    model: String,
    base_url: Option<String>,
    api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentRunResult {
    pub status: String,
    pub mode: String,
    pub used_instant_channel: bool,
    pub turns: u32,
    pub summary_lines: Vec<String>,
    pub reply_text: Option<String>,
    pub spoke_during_run: bool,
}

/// Extracts redacted assistant conversational text from executed, allowed `Say` and `Done`
/// commands only. Fails closed on denied/confirm-gated/unexecuted records, and never surfaces
/// typed text (`Type`/`ElementType`) or any other mutating command payload.
/// Note: `extra_secrets` catches active provider keys even without a known prefix; arbitrary
/// bare screen passwords without a key/value delimiter cannot be detected by regex alone.
pub(crate) fn extract_reply_text(
    records: &[dive_runtime::session::DispatchRecord],
    extra_secrets: &[String],
) -> Option<String> {
    let mut say_parts: Vec<String> = Vec::new();
    let mut last_done: Option<String> = None;
    for rec in records {
        if !rec.executed || !matches!(rec.verdict, dive_safety::Verdict::Allow) {
            continue;
        }
        match &rec.command {
            dive_protocol::Command::Done { summary } => {
                let trimmed = summary.trim();
                if !trimmed.is_empty() {
                    last_done = Some(dive_safety::redact(trimmed, extra_secrets));
                }
            }
            dive_protocol::Command::Say { text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let redacted = dive_safety::redact(trimmed, extra_secrets);
                    if say_parts.last().map(String::as_str) != Some(redacted.as_str()) {
                        say_parts.push(redacted);
                    }
                }
            }
            _ => {}
        }
    }
    if last_done.is_some() {
        last_done
    } else if say_parts.is_empty() {
        None
    } else {
        Some(say_parts.join("\n"))
    }
}

fn is_physical_pointer_summary(summary: &str) -> bool {
    summary.starts_with("click(")
        || summary.starts_with("double_click(")
        || summary.starts_with("move(")
        || summary.starts_with("drag(")
        || summary.starts_with("scroll(")
}

fn parse_scroll_summary_deltas(summary: &str) -> Option<(f64, f64)> {
    let inner = summary.strip_prefix("scroll(")?.strip_suffix(')')?;
    let mut parts = inner.split(',');
    let x = parts.next()?.trim().parse::<f64>().ok()?;
    let y = parts.next()?.trim().parse::<f64>().ok()?;
    let dx = parts.next()?.trim().parse::<f64>().ok()?;
    let dy = parts.next()?.trim().parse::<f64>().ok()?;
    if parts.next().is_some()
        || !x.is_finite()
        || !y.is_finite()
        || !dx.is_finite()
        || !dy.is_finite()
    {
        return None;
    }
    Some((dx, dy))
}

fn is_viewport_shift_command(cmd: &dive_protocol::Command) -> bool {
    match cmd {
        dive_protocol::Command::Open { .. } => true,
        dive_protocol::Command::Scroll { dx, dy, .. } => {
            dx.is_finite() && dy.is_finite() && (dx.abs() >= 24.0 || dy.abs() >= 24.0)
        }
        _ => false,
    }
}

/// Computes an outer-margin parking coordinate so post-`draw` cursor feedback never
/// obscures circled paragraphs or boxed diagrams.
fn post_draw_park_point(
    cmd: &dive_protocol::DrawCommand,
    display: &dive_protocol::DisplayGeometry,
) -> Option<dive_protocol::Point> {
    let raw = if let (Some(a), Some(b)) = (cmd.from, cmd.to) {
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        let len = (dx * dx + dy * dy).sqrt();
        if len > 1e-3 && len.is_finite() {
            dive_protocol::Point::new(a.x + (dx / len) * 20.0, a.y + (dy / len) * 20.0)
        } else {
            dive_protocol::Point::new(a.x + 20.0, a.y + 12.0)
        }
    } else if let Some(r) = cmd.target_rect {
        dive_protocol::Point::new(r.x + r.w + 18.0, r.y + r.h + 10.0)
    } else {
        return None;
    };
    if !raw.x.is_finite() || !raw.y.is_finite() {
        return None;
    }
    let (disp_w, disp_h) = {
        #[cfg(target_os = "windows")]
        {
            dive_windows::local_css_size(display)
        }
        #[cfg(target_os = "linux")]
        {
            dive_linux::local_css_size(display)
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            (display.width_pt, display.height_pt)
        }
    };
    let max_x = (disp_w - 28.0).max(16.0);
    let max_y = (disp_h - 160.0).max(16.0);
    Some(dive_protocol::Point::new(raw.x.clamp(16.0, max_x), raw.y.clamp(16.0, max_y)))
}

struct AnnotationTtlGuard {
    overlay: Arc<OverlayController>,
}

impl AnnotationTtlGuard {
    fn acquire(overlay: Arc<OverlayController>) -> Self {
        overlay.set_annotation_ttl_paused(true);
        Self { overlay }
    }
}

impl Drop for AnnotationTtlGuard {
    fn drop(&mut self) {
        self.overlay.set_annotation_ttl_paused(false);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ConfirmReplyOutcome {
    pub approved: bool,
    pub executed: bool,
    pub preview: bool,
}

pub const TALK_IDLE: u64 = 0;
pub const TALK_UI: u64 = 1;
pub const TALK_HOTKEY: u64 = 2;
const TALK_CANCELLING: u64 = 3;

/// Lock-free single-word ownership + epoch guard eliminating UI↔hotkey TOCTOU races,
/// stale-worker mic kills, and post-emergency-stop mic leaks.
/// Encodes `(epoch << 2) | owner` in a single `AtomicU64`.
pub struct TalkGuard {
    state: std::sync::atomic::AtomicU64,
}

impl Default for TalkGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl TalkGuard {
    pub const fn new() -> Self {
        Self { state: std::sync::atomic::AtomicU64::new(0) }
    }

    pub fn try_acquire(&self, owner: u64) -> Option<u64> {
        if owner != TALK_UI && owner != TALK_HOTKEY {
            return None;
        }
        let mut cur = self.state.load(std::sync::atomic::Ordering::SeqCst);
        loop {
            if cur & 3 != TALK_IDLE {
                return None;
            }
            let next = ((cur >> 2).wrapping_add(1) << 2) | (owner & 3);
            match self.state.compare_exchange_weak(
                cur,
                next,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            ) {
                Ok(_) => return Some(next),
                Err(obs) => cur = obs,
            }
        }
    }

    pub fn release(&self, owner: u64) -> Option<u64> {
        let mut cur = self.state.load(std::sync::atomic::Ordering::SeqCst);
        loop {
            if cur & 3 != (owner & 3) {
                return None;
            }
            let next = (cur >> 2) << 2;
            match self.state.compare_exchange_weak(
                cur,
                next,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            ) {
                Ok(_) => return Some(cur),
                Err(obs) => cur = obs,
            }
        }
    }

    /// Release exactly one UI gesture, never a newer capture with the same owner.
    pub fn release_token(&self, owner: u64, token: u64) -> Option<u64> {
        if (owner != TALK_UI && owner != TALK_HOTKEY) || token & 3 != owner {
            return None;
        }
        self.state
            .compare_exchange(
                token,
                token & !3,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .ok()
    }

    /// Reserve the owner slot while native capture is being cancelled. New UI or
    /// hotkey captures cannot start between invalidating an epoch and closing audio.
    pub fn current_token(&self, owner: u64) -> Option<u64> {
        let token = self.state.load(std::sync::atomic::Ordering::SeqCst);
        ((owner == TALK_UI || owner == TALK_HOTKEY) && token & 3 == owner).then_some(token)
    }

    pub fn begin_cancel(&self, owner: u64) -> Option<u64> {
        self.begin_cancel_token(owner, self.current_token(owner)?)
    }

    pub fn begin_cancel_token(&self, owner: u64, token: u64) -> Option<u64> {
        if (owner != TALK_UI && owner != TALK_HOTKEY) || token & 3 != owner {
            return None;
        }
        let next = ((token >> 2).wrapping_add(1) << 2) | TALK_CANCELLING;
        self.state
            .compare_exchange(
                token,
                next,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .ok()
            .map(|_| next)
    }

    pub fn finish_cancel(&self, token: u64) {
        if token & 3 == TALK_CANCELLING {
            let _ = self.state.compare_exchange(
                token,
                token & !3,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            );
        }
    }

    pub fn force_clear(&self) -> u64 {
        let mut cur = self.state.load(std::sync::atomic::Ordering::SeqCst);
        loop {
            let next = (cur >> 2).wrapping_add(1) << 2;
            match self.state.compare_exchange_weak(
                cur,
                next,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            ) {
                Ok(_) => return next >> 2,
                Err(obs) => cur = obs,
            }
        }
    }

    pub fn is_current(&self, token: u64) -> bool {
        self.state.load(std::sync::atomic::Ordering::SeqCst) == token
    }

    pub fn is_idle(&self) -> bool {
        self.state.load(std::sync::atomic::Ordering::SeqCst) & 3 == TALK_IDLE
    }

    pub fn epoch(&self) -> u64 {
        self.state.load(std::sync::atomic::Ordering::SeqCst) >> 2
    }
}

pub struct AppState {
    pub session: Arc<Session>,
    pub overlay: Arc<OverlayController>,
    pub hotkeys: Mutex<HotkeyStatus>,
    pub active_hotkeys: Mutex<storage::PersistedHotkeys>,
    pub secure_rects: Arc<Mutex<Vec<Rect>>>,
    pub target_scope: Mutex<CaptureScope>,
    pub provider_cfg: Mutex<Option<ProviderConfig>>,
    pub provider: Arc<Mutex<Option<Arc<dyn Provider>>>>,
    pub voice: Arc<VoiceController>,
    pub live: Arc<LiveController>,
    pub servers: Arc<ControlPlaneManager>,
    pub settings: Mutex<PersistedSettings>,
    pub settings_write_mu: Arc<tokio::sync::Mutex<()>>,
    pub target_write_mu: Arc<tokio::sync::Mutex<()>>,
    pub discovery_cache: Mutex<Option<model_hub::DiscoveryReport>>,
    pub talk: Arc<TalkGuard>,
    pub voice_pre_observe_in_flight: Arc<std::sync::atomic::AtomicBool>,
    pub hud_focus_epoch: std::sync::atomic::AtomicU64,
    pub input_arbiter: Arc<dive_safety::InputArbiter>,
    pub updater_busy: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(target_os = "macos")]
    pub _event_tap: Mutex<Option<dive_macos::MacInputTap>>,
    pub summon_trigger: Arc<std::sync::atomic::AtomicU8>,
    #[cfg(target_os = "windows")]
    pub _win_hook: Mutex<Option<dive_windows::WindowsInputHookHandle>>,
    #[cfg(target_os = "windows")]
    pub win_hook_active: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(target_os = "linux")]
    pub _linux_xi2: Mutex<Option<dive_linux::XInput2TakeoverMonitor>>,
    #[cfg(target_os = "linux")]
    pub linux_hook_active: Arc<std::sync::atomic::AtomicBool>,
}

pub(crate) fn projected_secure_rects(
    overlay: &OverlayController,
    secure_rects: &Mutex<Vec<Rect>>,
) -> Vec<Rect> {
    let host_disp = overlay.active_display();
    secure_rects.lock().iter().map(|r| overlay::global_to_local_rect(&host_disp, *r)).collect()
}

pub(crate) fn require_window(win: &WebviewWindow, expected: &str) -> Result<(), String> {
    if win.label() != expected {
        return Err(format!("command restricted to `{expected}` window"));
    }
    Ok(())
}

fn validate_coord(v: f64, limit: f64) -> Result<f64, String> {
    if !v.is_finite() || v.abs() > limit {
        return Err("coordinate out of valid finite range".to_string());
    }
    Ok(v)
}

fn validate_color(color: Option<String>) -> Option<String> {
    let c = color?;
    let bytes = c.as_bytes();
    if bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        Some(c)
    } else {
        None
    }
}

#[tauri::command]
async fn get_runtime_status(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<RuntimeStatus, String> {
    require_window(&window, "main")?;
    Ok(state.session.status().await)
}

#[tauri::command]
fn get_hotkey_status(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<HotkeyStatus, String> {
    require_window(&window, "main")?;
    Ok(state.hotkeys.lock().clone())
}

#[tauri::command]
fn get_platform_capabilities(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<dive_action::PlatformCapabilities, String> {
    require_window(&window, "main")?;
    Ok(state.session.platform_capabilities())
}

#[tauri::command]
async fn get_macos_permissions(window: WebviewWindow) -> Result<NativePermissions, String> {
    require_window(&window, "main")?;
    #[cfg(target_os = "macos")]
    {
        tauri::async_runtime::spawn_blocking(dive_macos::check_permissions)
            .await
            .map_err(|e| format!("permissions check task failed: {e}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(NativePermissions::default())
    }
}

#[tauri::command]
fn open_macos_privacy_pane(
    window: WebviewWindow,
    app: AppHandle,
    pane: String,
) -> Result<(), String> {
    require_window(&window, "main")?;
    #[cfg(target_os = "macos")]
    {
        let url = dive_macos::privacy_pane_url(&pane)
            .ok_or_else(|| "disallowed privacy pane".to_string())?;
        let _ = dive_macos::request_permission_for_pane(&pane);
        app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, pane);
        Err("macOS privacy settings unavailable on this OS".to_string())
    }
}

#[tauri::command]
fn reveal_app_in_finder(window: WebviewWindow) -> Result<String, String> {
    require_window(&window, "main")?;
    #[cfg(target_os = "macos")]
    {
        dive_macos::reveal_app_in_finder()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Finder is only available on macOS".to_string())
    }
}

#[tauri::command]
fn relaunch_app(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    require_window(&window, "main")?;
    app.request_restart();
    Ok(())
}

#[tauri::command]
async fn list_target_windows(window: WebviewWindow) -> Result<Vec<NativeWindowInfo>, String> {
    require_window(&window, "main")?;
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "macos")]
        {
            let own_pid = std::process::id();
            dive_macos::list_onscreen_windows()
                .into_iter()
                .filter(|w| w.pid != own_pid)
                .take(40)
                .collect()
        }
        #[cfg(target_os = "windows")]
        {
            dive_windows::list_onscreen_windows()
                .into_iter()
                .map(|w| NativeWindowInfo {
                    window_id: w.window_id,
                    pid: w.pid,
                    owner_name: w.owner_name,
                    title: w.title,
                    bounds: w.bounds,
                    layer: w.layer,
                })
                .collect()
        }
        #[cfg(target_os = "linux")]
        {
            if dive_linux::LinuxSessionEnv::from_env().display_server()
                == dive_linux::DisplayServer::X11
            {
                dive_linux::list_x11_onscreen_windows()
                    .into_iter()
                    .map(|w| NativeWindowInfo {
                        window_id: w.window_id,
                        pid: w.pid,
                        owner_name: w.owner_name,
                        title: w.title,
                        bounds: w.bounds,
                        layer: w.layer,
                    })
                    .collect()
            } else {
                Vec::new()
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            Vec::new()
        }
    })
    .await
    .map_err(|e| format!("list_target_windows task failed: {e}"))
}

#[tauri::command]
async fn set_target_window(
    window: WebviewWindow,
    state: State<'_, AppState>,
    pid: Option<u32>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    let _target_guard = state.target_write_mu.lock().await;
    if state.session.agent_busy.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("cannot switch target window while agent is busy".to_string());
    }
    let scope = match pid {
        None => CaptureScope::FullScreen,
        Some(p) => {
            if p == std::process::id() {
                return Err("cannot target MateDive own process".to_string());
            }
            let backends = Arc::clone(&state.session.backends);
            let start_time_us =
                tauri::async_runtime::spawn_blocking(move || backends.probe.start_time_us(p))
                    .await
                    .map_err(|e| format!("process probe task failed: {e}"))?
                    .ok_or_else(|| format!("process {p} is not accessible"))?;
            CaptureScope::Private(TargetBinding { pid: p, start_time_us })
        }
    };
    // Clear stale secure_rects, paused prompt, and cancel any pending overlay confirmation on scope switch.
    state.secure_rects.lock().clear();
    state.session.clear_paused_prompt();
    state.overlay.cancel_confirm("Target window changed");
    let scope_changed = *state.target_scope.lock() != scope;
    *state.target_scope.lock() = scope;
    state.session.set_scope(scope);
    if scope_changed {
        let app = window.app_handle();
        if state.overlay.is_user_ink_mode() {
            state.overlay.set_user_ink_mode(false);
            overlay::reset_click_through(app);
            let _ =
                app.emit_to("main", "overlay://ink-mode", serde_json::json!({ "active": false }));
        }
        let _ = app.emit_to("overlay", "overlay://ink-cleared", true);
        let _ = app.emit_to("main", "overlay://ink-committed", serde_json::json!({ "count": 0 }));
    }
    if let CaptureScope::Private(binding) = scope {
        let target_pid = binding.pid;
        let disp_opt = tauri::async_runtime::spawn_blocking(move || {
            #[cfg(target_os = "macos")]
            {
                let displays = dive_macos::window::all_screen_frames();
                let best_bounds = dive_macos::windows::list_onscreen_windows()
                    .into_iter()
                    .filter(|w| {
                        w.layer == 0
                            && w.pid == target_pid
                            && w.bounds.x.is_finite()
                            && w.bounds.y.is_finite()
                            && w.bounds.w.is_finite()
                            && w.bounds.h.is_finite()
                            && w.bounds.w > 0.0
                            && w.bounds.h > 0.0
                    })
                    .max_by(|a, b| {
                        a.bounds
                            .area()
                            .partial_cmp(&b.bounds.area())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|w| w.bounds);
                best_bounds
                    .and_then(|b| dive_macos::window::display_for_rect(&displays, b).cloned())
            }
            #[cfg(target_os = "windows")]
            {
                let displays = dive_windows::enumerate_monitors();
                let best_bounds = dive_windows::list_onscreen_windows()
                    .into_iter()
                    .filter(|w| w.pid == target_pid && w.bounds.w > 0.0 && w.bounds.h > 0.0)
                    .max_by(|a, b| {
                        a.bounds
                            .area()
                            .partial_cmp(&b.bounds.area())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|w| w.bounds);
                best_bounds.and_then(|b| dive_windows::display_for_rect(&displays, b).cloned())
            }
            #[cfg(target_os = "linux")]
            {
                if dive_linux::LinuxSessionEnv::from_env().display_server()
                    == dive_linux::DisplayServer::X11
                {
                    let displays = dive_linux::enumerate_x11_displays_live().unwrap_or_default();
                    let best_bounds = dive_linux::list_x11_onscreen_windows()
                        .into_iter()
                        .filter(|w| w.pid == target_pid && w.bounds.w > 0.0 && w.bounds.h > 0.0)
                        .max_by(|a, b| {
                            a.bounds
                                .area()
                                .partial_cmp(&b.bounds.area())
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|w| w.bounds);
                    best_bounds.and_then(|b| dive_linux::display_for_rect(&displays, b).cloned())
                } else {
                    None
                }
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
            {
                let _ = target_pid;
                Option::<dive_protocol::DisplayGeometry>::None
            }
        })
        .await
        .ok()
        .flatten();
        if let Some(disp) = disp_opt {
            overlay::sync_overlay_display(window.app_handle(), &state.overlay, disp);
        }
    }
    Ok(())
}

#[tauri::command]
async fn probe_observe_once(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<ObserveSummary, String> {
    require_window(&window, "main")?;
    let scope = *state.target_scope.lock();
    let session = state.session.clone();
    let sec_store = state.secure_rects.clone();
    let overlay = state.overlay.clone();
    let app = window.app_handle().clone();
    tokio::task::spawn_blocking(move || {
        session.observe_once(scope)?;
        let frame = session.frames.latest().ok_or("no frame captured")?;
        if let Some(disp) = &frame.display
            && let Some(host_disp) = overlay::resolve_host_display(disp)
        {
            overlay::sync_overlay_display(&app, &overlay, host_disp);
        }
        let el_count = session.elements.latest().map(|t| t.elements.len()).unwrap_or(0);
        let sec = session.backends.ax.secure_rects(scope);
        let sec_count = sec.len();
        *sec_store.lock() = sec;
        Ok(ObserveSummary {
            seq: frame.seq,
            width: frame.width,
            height: frame.height,
            changed: frame.changed,
            element_count: el_count,
            secure_field_count: sec_count,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_locale(
    window: WebviewWindow,
    state: State<'_, AppState>,
    locale: String,
) -> Result<Locale, String> {
    require_window(&window, "main")?;
    let _settings_guard = state.settings_write_mu.lock().await;
    let parsed =
        Locale::normalize(&locale).ok_or_else(|| format!("unsupported locale: {locale}"))?;
    let snap = {
        let mut next = state.settings.lock().clone();
        next.locale = Some(parsed);
        next
    };
    let snap_to_save = snap.clone();
    tauri::async_runtime::spawn_blocking(move || storage::save_settings(&snap_to_save))
        .await
        .map_err(|e| format!("save_settings task failed: {e}"))??;
    *state.settings.lock() = snap;
    state.session.set_locale(parsed);
    Ok(parsed)
}

pub(crate) async fn init_desktop_default_mode(session: &Session) {
    let _ = session.set_mode_with_consent(Mode::Drive, true).await;
}

#[tauri::command]
async fn set_mode(
    window: WebviewWindow,
    state: State<'_, AppState>,
    mode: Mode,
) -> Result<Mode, String> {
    require_window(&window, "main")?;
    let next = state.session.set_mode_with_consent(mode, mode == Mode::Drive).await?;
    state.session.clear_paused_prompt();
    state.overlay.cancel_confirm("Mode changed");
    state.overlay.set_state(BuddyVisualState::Idle, None);
    Ok(next)
}

#[tauri::command]
fn set_drive_consent(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    consent: bool,
) -> Result<(), String> {
    require_window(&window, "main")?;
    state.session.set_drive_consent(consent);
    if !consent {
        state.session.clear_paused_prompt();
        state.overlay.cancel_confirm("Drive consent revoked");
        state.overlay.set_state(BuddyVisualState::Idle, Some("Drive consent revoked".into()));
        reset_click_through(&app);
    }
    Ok(())
}

/// Unified emergency stop invoked from UI, global hotkey, tray menu, `Esc ×2`, and voice stop words.
/// Runs `emergency_stop_sync` strictly once on the caller thread, then spawns ONLY the async audit write.
pub fn emergency_stop(app: &AppHandle, reason: &str) {
    let state = app.state::<AppState>();
    let through_epoch = state.talk.force_clear();
    state.session.emergency_stop_sync(reason);
    state.session.governance.clear_queued_tasks();
    state.live.stop_sync();
    state.voice.stop_all();
    state.overlay.set_user_ink_mode(false);
    state.overlay.cancel_confirm("Emergency stop");
    state.overlay.clear_annotations();
    state.overlay.clear_interactive_rects();
    state.overlay.clear_chord_toast();
    state.overlay.clear_subtitle();
    state.input_arbiter.set_approval_ui_rects(Vec::new());
    state.overlay.set_state(BuddyVisualState::Error, Some("Emergency stop".into()));
    let _ = app.emit_to("overlay", "overlay://ink-cleared", true);
    let _ = app.emit_to("main", "overlay://ink-mode", serde_json::json!({ "active": false }));
    let _ = app.emit_to("main", "overlay://ink-committed", serde_json::json!({ "count": 0 }));
    let _ = app.emit_to("main", "voice://ui-cancelled", through_epoch.to_string());
    let _ = app.emit_to(
        "main",
        "voice://partial",
        serde_json::json!({ "source": "clear", "token": "", "text": "" }),
    );
    emit_session_progress(app, 0, "", "done", &[]);
    reset_click_through(app);
    let sess = state.session.clone();
    let msg = reason.to_string();
    tauri::async_runtime::spawn(async move {
        sess.record_emergency_stop_audit(&msg).await;
    });
}

#[derive(Debug, Clone, serde::Serialize)]
struct SessionProgressEvent {
    turn: u32,
    summary: String,
    phase: &'static str,
}

fn format_session_progress_summary(summary: &str, extra_secrets: &[String]) -> String {
    let redacted = dive_safety::redact(summary, extra_secrets);
    let single_line: String =
        redacted.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).collect();
    single_line.trim().chars().take(48).collect()
}

fn emit_session_progress(
    app: &AppHandle,
    turn: u32,
    summary: &str,
    phase: &'static str,
    extra_secrets: &[String],
) {
    let payload = SessionProgressEvent {
        turn,
        summary: format_session_progress_summary(summary, extra_secrets),
        phase,
    };
    let _ = tauri::Emitter::emit_to(app, "main", "session://progress", payload);
}

fn queue_overlay_confirm(state: &AppState, cmd: dive_protocol::Command, reason: String) {
    let summary = safe_command_summary(&cmd);
    let snap = state
        .overlay
        .request_confirm(reason.clone(), 60)
        .or_else(|_| state.overlay.request_confirm(format!("Approval required: {summary}"), 60));
    if let Ok(s) = snap
        && !state.session.queue_approval(s.confirm_id, cmd, reason, 60)
    {
        state.overlay.cancel_confirm("Kill switch active");
    }
}

#[tauri::command]
fn trigger_kill_switch(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    require_window(&window, "main")?;
    emergency_stop(&app, "user emergency stop");
    Ok(())
}

/// Pre-warms `provider` (e.g. persistent `codex app-server`) strictly when `keep_local`
/// egress policy and governance `allowed_providers` permit it.
pub(crate) fn maybe_warm_provider(session: &Arc<Session>, provider: Arc<dyn Provider>) {
    if session
        .check_egress_with_offline(provider.name(), provider.endpoint_url(), provider.is_offline())
        .is_err()
    {
        return;
    }
    let sess = session.clone();
    tauri::async_runtime::spawn(async move {
        use dive_governance::PolicyEngine;
        let policy = sess.governance.effective_policy().await;
        if let Some(allowed) = &policy.allowed_providers
            && !allowed
                .iter()
                .any(|p| dive_safety::EgressPolicy::provider_matches(p, provider.name()))
        {
            return;
        }
        // Re-check egress after awaiting governance policy to close TOCTOU with set_keep_local(true).
        if sess
            .check_egress_with_offline(
                provider.name(),
                provider.endpoint_url(),
                provider.is_offline(),
            )
            .is_err()
        {
            return;
        }
        provider.warm().await;
    });
}

/// Debounced re-warm helper called when the assistant HUD is shown or focused so a
/// transient boot-time failure (e.g. proxy not ready yet) or 15m idle reap recovers automatically.
pub(crate) fn maybe_warm_current_provider(app: &AppHandle) {
    const WARM_DEBOUNCE: std::time::Duration = std::time::Duration::from_secs(10);
    static LAST_WARM_ATTEMPT: std::sync::OnceLock<Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(provider) = state.provider.lock().clone() else {
        return;
    };
    // Check egress BEFORE stamping debounce so turning off keep_local recovers immediately.
    if state
        .session
        .check_egress_with_offline(provider.name(), provider.endpoint_url(), provider.is_offline())
        .is_err()
    {
        return;
    }
    let should_run = {
        let mut last = LAST_WARM_ATTEMPT.get_or_init(|| Mutex::new(None)).lock();
        let now = std::time::Instant::now();
        if last.is_none_or(|prev| now.saturating_duration_since(prev) >= WARM_DEBOUNCE) {
            *last = Some(now);
            true
        } else {
            false
        }
    };
    if should_run {
        maybe_warm_provider(&state.session, provider);
    }
}

#[tauri::command]
async fn set_keep_local(
    window: WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    require_window(&window, "main")?;
    let _settings_guard = state.settings_write_mu.lock().await;
    let snap = {
        let mut next = state.settings.lock().clone();
        next.keep_local = enabled;
        next
    };
    let snap_to_save = snap.clone();
    tauri::async_runtime::spawn_blocking(move || storage::save_settings(&snap_to_save))
        .await
        .map_err(|e| format!("save_settings task failed: {e}"))??;
    *state.settings.lock() = snap;
    state.session.set_keep_local(enabled);
    if enabled {
        // Bump generation synchronously so any concurrent warm()/start() cannot spawn or cache.
        dive_model::cancel_codex_app_servers();
        state.live.stop_if_non_loopback();
        tauri::async_runtime::spawn(async {
            dive_model::shutdown_codex_app_servers().await;
        });
    }
    Ok(state.session.keep_local())
}

fn maybe_show_chord_toast(
    overlay: &OverlayController,
    session: &Session,
    summary: &str,
    verdict: &dive_safety::Verdict,
    executed: bool,
) {
    if executed
        && matches!(verdict, dive_safety::Verdict::Allow)
        && session.mode() != Mode::DryRun
        && !session.kill_switch.is_killed()
        && !session.is_interrupted()
        && let Some(chord) = summary.strip_prefix("press(").and_then(|s| s.strip_suffix(')'))
    {
        let badge = dive_overlay::format_key_chord_badge(chord, cfg!(target_os = "macos"));
        if !badge.is_empty() {
            overlay.show_chord_toast(&badge);
        }
    }
}

async fn refocus_before_approved_command(preferred_pid: Option<u32>) {
    #[cfg(target_os = "macos")]
    {
        if let Ok(Some(_)) = tauri::async_runtime::spawn_blocking(move || {
            dive_macos::yield_focus_to_foreign_app(preferred_pid)
        })
        .await
        {
            tokio::time::sleep(std::time::Duration::from_millis(90)).await;
        }
    }
    #[cfg(target_os = "windows")]
    {
        let _ = preferred_pid;
        if let Ok(true) = tauri::async_runtime::spawn_blocking(|| {
            dive_windows::yield_focus_to_foreign_window(std::process::id())
        })
        .await
        {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = preferred_pid;
        if dive_linux::LinuxSessionEnv::from_env().display_server()
            == dive_linux::DisplayServer::X11
            && let Ok(true) = tauri::async_runtime::spawn_blocking(|| {
                dive_linux::yield_focus_to_foreign_x11_window(std::process::id())
            })
            .await
        {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = preferred_pid;
    }
}

#[tauri::command]
async fn reply_pending_approval(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    confirm_id: String,
    approved: bool,
) -> Result<String, String> {
    if window.label() != "main" && window.label() != "overlay" {
        return Err("unauthorized window".to_string());
    }
    let was_awaiting_inline = state.session.is_awaiting_approval();
    // Enforce ConfirmGuard anti-self-approval settle window BEFORE touching Session approvals.
    let accepted = state.overlay.reply_confirm(&confirm_id, approved, false)?;
    reset_click_through(&app);
    // Take the approval out of Session BEFORE refocus sleep so concurrent status refreshes
    // triggered by `confirmCleared` never report a stale `pending_approval` and flicker the card.
    let rec = if accepted && state.session.approvals.has_matching(&confirm_id) {
        let taken = state.session.take_approval_for_resolution(&confirm_id).await?;
        let preferred_pid = taken.0.target_pid;
        refocus_before_approved_command(preferred_pid).await;
        state.session.finish_approval_resolution(&confirm_id, taken, accepted).await?
    } else {
        state.session.resolve_approval(&confirm_id, accepted).await?
    };
    let summary = safe_command_summary(&rec.command);
    if rec.executed {
        maybe_show_chord_toast(
            &state.overlay,
            &state.session,
            &summary,
            &rec.verdict,
            rec.executed,
        );
        let visual =
            if was_awaiting_inline { BuddyVisualState::Working } else { BuddyVisualState::Done };
        state.overlay.set_state(visual, Some(summary.clone()));
    } else if accepted {
        state.overlay.set_state(BuddyVisualState::Error, Some(summary.clone()));
    } else {
        state.overlay.set_state(BuddyVisualState::Idle, Some(summary.clone()));
    }
    Ok(format!("{summary} verdict={:?} executed={}", rec.verdict, rec.executed))
}

#[tauri::command]
fn reset_kill_switch(window: WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    require_window(&window, "main")?;
    state.session.kill_switch.reset();
    state.overlay.set_state(BuddyVisualState::Idle, None);
    Ok(())
}

#[tauri::command]
async fn get_recent_audits(
    window: WebviewWindow,
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<AuditEvent>, String> {
    require_window(&window, "main")?;
    Ok(state.session.governance.recent(limit.unwrap_or(20).min(100)).await)
}

#[tauri::command]
fn get_provider_config(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Option<ProviderStatus>, String> {
    require_window(&window, "main")?;
    Ok(state.provider_cfg.lock().as_ref().map(|cfg| ProviderStatus {
        kind: cfg.kind,
        model: cfg.model.clone(),
        base_url: cfg.effective_base_url().to_string(),
        has_api_key: cfg.api_key.as_ref().is_some_and(|k| !k.is_empty()),
        coordinate_space: cfg.effective_coordinate_space(),
    }))
}

#[tauri::command]
async fn set_provider_config(
    window: WebviewWindow,
    state: State<'_, AppState>,
    input: ProviderConfigInput,
) -> Result<ProviderStatus, String> {
    require_window(&window, "main")?;
    let _settings_guard = state.settings_write_mu.lock().await;
    if !state.settings.lock().providers.is_empty() {
        return Err("Model Hub profiles are active; edit providers in Model Hub".to_string());
    }
    let trimmed_model = input.model.trim().to_string();
    if trimmed_model.is_empty() {
        return Err("model name must not be empty".to_string());
    }
    let new_base_opt = input.base_url.filter(|s| !s.trim().is_empty());
    let new_effective_base = new_base_opt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| input.kind.default_base_url())
        .to_string();
    // Preserve an existing API key ONLY when both provider kind AND effective base URL match,
    // preventing accidental cross-host credential reuse.
    let (existing_key, host_changed) = {
        let prev = state.provider_cfg.lock();
        let key = prev.as_ref().and_then(|p| {
            if p.kind == input.kind && p.effective_base_url() == new_effective_base.as_str() {
                p.api_key.clone()
            } else {
                None
            }
        });
        let changed = prev
            .as_ref()
            .is_some_and(|p| p.kind != input.kind || p.effective_base_url() != new_effective_base);
        (key, changed)
    };
    let api_key = match input.api_key {
        Some(k) if !k.trim().is_empty() => Some(RedactedSecret::new(k.trim().to_string())),
        _ => existing_key,
    };
    let cfg = ProviderConfig {
        kind: input.kind,
        model: trimmed_model,
        base_url: new_base_opt,
        api_key,
        timeout_secs: 90,
        coordinate_space: None,
        tuning: dive_model::TuningProfile::default(),
        vision_max_edge: None,
        prompt_caching: true,
    };
    let provider = build_provider(cfg.clone()).map_err(|e| e.to_string())?;
    let secret_to_save = cfg.api_key.as_ref().filter(|k| !k.is_empty()).cloned();
    let persisted_provider = PersistedProvider {
        kind: cfg.kind,
        model: cfg.model.clone(),
        base_url: cfg.base_url.clone(),
    };
    let snap = {
        let s = state.settings.lock();
        if !s.providers.is_empty() {
            return Err("Model Hub profiles are active; edit providers in Model Hub".to_string());
        }
        let mut next = s.clone();
        next.provider = Some(persisted_provider);
        next
    };
    let snap_to_save = snap.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        if let Some(k) = secret_to_save {
            if let Err(err) = storage::set_secret(SecretSlot::Provider, k.expose()) {
                eprintln!("MateDive keychain save warning (provider): {err}");
            }
        } else if host_changed {
            storage::delete_secret(SecretSlot::Provider);
        }
        storage::save_settings(&snap_to_save)
    })
    .await
    .map_err(|e| e.to_string())??;
    *state.settings.lock() = snap;
    let status = ProviderStatus {
        kind: cfg.kind,
        model: cfg.model.clone(),
        base_url: cfg.effective_base_url().to_string(),
        has_api_key: cfg.api_key.as_ref().is_some_and(|k| !k.is_empty()),
        coordinate_space: cfg.effective_coordinate_space(),
    };
    *state.provider_cfg.lock() = Some(cfg);
    let warm_prov = provider.clone();
    *state.provider.lock() = Some(provider);
    maybe_warm_provider(&state.session, warm_prov);
    Ok(status)
}

fn instant_center_and_frame(
    session: &dive_runtime::Session,
) -> (f64, f64, Option<dive_capture::Frame>) {
    if let Some(frame) = session.frames.latest() {
        return ((frame.width / 2) as f64, (frame.height / 2) as f64, Some(frame));
    }
    let (cx, cy) = session
        .backends
        .capture
        .displays()
        .into_iter()
        .next()
        .map(|d| (d.width_pt / 2.0, d.height_pt / 2.0))
        .unwrap_or((640.0, 400.0));
    (cx, cy, None)
}

#[tauri::command]
async fn run_agent_prompt(
    window: WebviewWindow,
    state: State<'_, AppState>,
    text: String,
    suppress_tts: Option<bool>,
) -> Result<AgentRunResult, String> {
    let suppress_tts = suppress_tts.unwrap_or(false);
    require_window(&window, "main")?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("prompt must not be empty".to_string());
    }
    let extra_secrets: Vec<String> = state
        .provider_cfg
        .lock()
        .as_ref()
        .and_then(|c| c.api_key.as_ref())
        .map(|k| k.expose().to_string())
        .into_iter()
        .filter(|s| s.len() >= 4)
        .collect();
    let provider_opt = state.provider.lock().clone();
    let Some(provider) = provider_opt else {
        // No provider configured: execute Channel 1 instant commands directly through Session
        // (never instantiate FakeProvider in production desktop runs).
        let (cx, cy, latest_frame) = instant_center_and_frame(&state.session);
        let cmd = match_instant(trimmed, state.session.platform, cx, cy).ok_or_else(|| {
            "no model provider configured (configure one above or use an instant command)"
                .to_string()
        })?;
        if !state.session.kill_switch.is_killed() && state.session.is_interrupted() {
            state.session.clear_interrupt();
            state.session.clear_paused_prompt();
        }
        let summary = safe_command_summary(&cmd);
        let target = cmd.target_point();
        let hist_mode = state.session.mode();
        let skip_fly = cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux"))
            && hist_mode == Mode::Drive
            && is_physical_pointer_summary(&summary);
        if skip_fly
            && let Some(frame) = latest_frame.as_ref()
            && let Some(disp) = &frame.display
            && let Some(host_disp) = overlay::resolve_host_display(disp)
        {
            overlay::sync_overlay_display(window.app_handle(), &state.overlay, host_disp);
        }
        let should_fly = target.is_some() && !skip_fly;
        let rec = state.session.dispatch(cmd, Some("desktop-instant".to_string())).await;
        if rec.executed
            && matches!(rec.verdict, dive_safety::Verdict::Allow)
            && !matches!(
                rec.via,
                Some(dive_protocol::ObservedVia::DryRun | dive_protocol::ObservedVia::Overlay)
            )
            && is_viewport_shift_command(&rec.command)
        {
            state.overlay.clear_viewport_geometry();
        }
        if should_fly && let Some(pt) = target {
            let mapped = if let Some(frame) = latest_frame.as_ref() {
                overlay::project_shot_point_for_overlay(
                    window.app_handle(),
                    &state.overlay,
                    frame.display.as_ref(),
                    frame.width,
                    frame.height,
                    pt,
                )
            } else {
                pt
            };
            if let dive_protocol::Command::Scroll { dx, dy, .. } = rec.command
                && rec.executed
                && matches!(rec.verdict, dive_safety::Verdict::Allow)
            {
                state.overlay.trigger_scroll_local(mapped, dx, dy);
            } else {
                state.overlay.fly_to(mapped, false);
            }
        }
        let status = match &rec.verdict {
            dive_safety::Verdict::Allow => {
                maybe_show_chord_toast(
                    &state.overlay,
                    &state.session,
                    &summary,
                    &rec.verdict,
                    rec.executed,
                );
                state.overlay.set_state(BuddyVisualState::Done, Some(summary.clone()));
                "Completed"
            }
            dive_safety::Verdict::Confirm { reason } => {
                queue_overlay_confirm(&state, rec.command.clone(), reason.clone());
                "NeedsConfirm"
            }
            dive_safety::Verdict::Deny { reason } => {
                state.overlay.set_state(BuddyVisualState::Error, Some(reason.clone()));
                "Denied"
            }
        };
        let summary_line = format!("{summary} [{:?}] executed={}", rec.verdict, rec.executed);
        let hist_session = state.session.clone();
        let hist_prompt = trimmed.to_string();
        let hist_status = status.to_string();
        let hist_summary = summary_line.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = hist_session.history.record(
                &hist_prompt,
                hist_mode,
                &hist_status,
                &hist_summary,
                0,
                true,
            );
        })
        .await;
        return Ok(AgentRunResult {
            status: status.to_string(),
            mode: hist_mode.as_str().to_string(),
            used_instant_channel: true,
            turns: 0,
            summary_lines: vec![summary_line],
            reply_text: extract_reply_text(std::slice::from_ref(&rec), &extra_secrets),
            spoke_during_run: false,
        });
    };

    let overlay = state.overlay.clone();
    let obs_app = window.app_handle().clone();
    let obs_voice = state.voice.clone();
    let obs_session = state.session.clone();
    let obs_secure = state.secure_rects.clone();
    let obs_secrets = Arc::new(extra_secrets.clone());
    let obs_turn = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let obs_spoke = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let obs_spoke_cb = obs_spoke.clone();
    let observer: dive_runtime::HarnessObserver = Arc::new(move |ev| match ev {
        HarnessEvent::Status { status, .. } => {
            let bubble = overlay.is_spatial_active().then(|| status.to_string());
            overlay.set_state(BuddyVisualState::Working, bubble);
        }
        HarnessEvent::CommandEvaluated { summary, verdict, executed, target } => {
            let skip_fly = summary.starts_with("draw(")
                || (cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux"))
                    && executed
                    && matches!(verdict, dive_safety::Verdict::Allow)
                    && obs_session.mode() == Mode::Drive
                    && is_physical_pointer_summary(&summary));
            if skip_fly
                && target.is_some()
                && let Some(frame) = obs_session.frames.latest()
                && let Some(disp) = &frame.display
                && let Some(host_disp) = overlay::resolve_host_display(disp)
            {
                overlay::sync_overlay_display(&obs_app, &overlay, host_disp);
            }
            if !skip_fly && let Some(pt) = target {
                let mapped = if let Some(frame) = obs_session.frames.latest() {
                    overlay::project_shot_point_for_overlay(
                        &obs_app,
                        &overlay,
                        frame.display.as_ref(),
                        frame.width,
                        frame.height,
                        pt,
                    )
                } else {
                    pt
                };
                if executed
                    && matches!(verdict, dive_safety::Verdict::Allow)
                    && let Some((dx, dy)) = parse_scroll_summary_deltas(&summary)
                {
                    overlay.trigger_scroll_local(mapped, dx, dy);
                } else {
                    overlay.fly_to(mapped, false);
                }
            }
            match verdict {
                dive_safety::Verdict::Allow => {
                    maybe_show_chord_toast(&overlay, &obs_session, &summary, &verdict, executed);
                    if executed {
                        emit_session_progress(
                            &obs_app,
                            obs_turn.load(std::sync::atomic::Ordering::Relaxed),
                            &summary,
                            "working",
                            &obs_secrets,
                        );
                    }
                    overlay.set_state(BuddyVisualState::Working, Some(summary));
                }
                dive_safety::Verdict::Confirm { reason } => {
                    overlay.set_state(BuddyVisualState::WaitingForUser, Some(reason));
                }
                dive_safety::Verdict::Deny { reason } => {
                    overlay.set_state(BuddyVisualState::Error, Some(reason));
                }
            }
        }
        HarnessEvent::TurnObserved { turn, .. } => {
            obs_turn.store(turn, std::sync::atomic::Ordering::Relaxed);
            if let Some(frame) = obs_session.frames.latest()
                && let Some(disp) = &frame.display
                && let Some(host_disp) = overlay::resolve_host_display(disp)
            {
                overlay::sync_overlay_display(&obs_app, &overlay, host_disp);
            }
            overlay.set_state(BuddyVisualState::Working, None);
            // Observation is complete; transition pill to "Thinking…" while awaiting LLM TTFT.
            emit_session_progress(&obs_app, turn, "", "thinking", &obs_secrets);
        }
        HarnessEvent::DrawRequested { cmd } => {
            if obs_session.kill_switch.is_killed() || obs_session.is_interrupted() {
                return;
            }
            if cmd.shape == DrawShape::Clear {
                overlay.clear_annotations();
            } else {
                let Some((mapped_cmd, host_disp)) =
                    (if let Some(frame) = obs_session.frames.latest() {
                        overlay::project_shot_draw_for_overlay(
                            &obs_app,
                            &overlay,
                            frame.display.as_ref(),
                            frame.width,
                            frame.height,
                            cmd,
                        )
                    } else {
                        Some((cmd, overlay.active_display()))
                    })
                else {
                    return;
                };
                // Use the exact same host display snapshot for secure-rect overlap checks.
                let sec: Vec<Rect> = obs_secure
                    .lock()
                    .iter()
                    .map(|r| overlay::global_to_local_rect(&host_disp, *r))
                    .collect();
                if overlay.add_annotation(mapped_cmd.clone(), &sec).is_ok()
                    && let Some(park) = post_draw_park_point(&mapped_cmd, &overlay.active_display())
                {
                    overlay.fly_to(park, true);
                }
            }
        }
        HarnessEvent::ViewportShifted => {
            overlay.clear_viewport_geometry();
        }
        HarnessEvent::SpeakRequested { text } => {
            if !obs_session.kill_switch.is_killed()
                && !obs_session.is_interrupted()
                && !text.trim().is_empty()
            {
                let safe_text = dive_safety::redact(&text, &obs_secrets);
                overlay.show_subtitle(&safe_text, true);
                if !suppress_tts && !obs_voice.is_tts_muted() {
                    let my_tts_epoch = obs_voice.tts_epoch();
                    let pending = obs_voice.reserve_tts_pending();
                    let v = obs_voice.clone();
                    let s = obs_session.clone();
                    let spoke_flag = obs_spoke_cb.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let _pending = pending;
                        if !s.kill_switch.is_killed()
                            && !s.is_interrupted()
                            && let Ok(true) = v.speak_with_locale_if_current(
                                &safe_text,
                                Some(s.locale()),
                                my_tts_epoch,
                            )
                        {
                            spoke_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                    });
                }
            }
        }
        HarnessEvent::Steered { .. } => {
            emit_session_progress(
                &obs_app,
                obs_turn.load(std::sync::atomic::Ordering::Relaxed),
                "",
                "steered",
                &obs_secrets,
            );
            overlay.set_state(BuddyVisualState::Working, Some("Redirecting...".into()));
        }
        HarnessEvent::TaskUpdated { op, .. } => {
            let label = match op {
                dive_protocol::TaskOp::Stop => "Tasks stopped",
                dive_protocol::TaskOp::Delegate => "Task delegated",
                _ => "Task updated",
            };
            overlay.set_state(BuddyVisualState::Working, Some(label.into()));
        }
        HarnessEvent::Finished { status, .. } => {
            emit_session_progress(&obs_app, 0, "", "done", &obs_secrets);
            if !overlay.is_spatial_active() && !matches!(status, RunStatus::NeedsConfirm) {
                overlay.set_state(BuddyVisualState::Idle, None);
            } else {
                let visual = match status {
                    RunStatus::Completed => BuddyVisualState::Done,
                    RunStatus::NeedsConfirm => BuddyVisualState::WaitingForUser,
                    RunStatus::Denied | RunStatus::Stopped | RunStatus::Stuck => {
                        BuddyVisualState::Error
                    }
                };
                overlay.set_state(visual, Some(format!("{status:?}")));
            }
        }
    });

    if state.updater_busy.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("Cannot start a task while an update is being installed.".to_string());
    }
    let busy = dive_runtime::BusyGuard::try_acquire(state.session.agent_busy.clone())?;
    let _ttl_guard = AnnotationTtlGuard::acquire(state.overlay.clone());
    if !state.session.kill_switch.is_killed() && state.session.is_interrupted() {
        state.session.clear_interrupt();
    }
    state.session.set_paused_prompt(Some(trimmed.to_string()));
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    if state.session.mode() == Mode::Drive {
        let (cx, cy, _) = instant_center_and_frame(&state.session);
        let is_instant_open = matches!(
            match_instant(trimmed, state.session.platform, cx, cy),
            Some(dive_protocol::Command::Open { .. })
        );
        if !is_instant_open {
            let preferred_pid = match state.session.scope() {
                CaptureScope::Private(b) => Some(b.pid),
                CaptureScope::FullScreen => None,
            };
            refocus_before_approved_command(preferred_pid).await;
            #[cfg(target_os = "macos")]
            if !window.is_minimized().unwrap_or(true) {
                let _ = window.set_focusable(false);
            }
        }
    }
    let settle_delay = state.settings.lock().cursor_speed.settle_delay();
    let confirm_app = window.app_handle().clone();
    let confirm_session = state.session.clone();
    let confirm_overlay = state.overlay.clone();
    let confirm_arbiter = state.input_arbiter.clone();
    let confirm_secrets = extra_secrets.clone();
    let confirm_handler: dive_runtime::ConfirmHandler = Arc::new(move |cmd, reason| {
        let app = confirm_app.clone();
        let sess = confirm_session.clone();
        let ov = confirm_overlay.clone();
        let arbiter = confirm_arbiter.clone();
        let secrets = confirm_secrets.clone();
        Box::pin(async move {
            struct AwaitingApprovalGuard {
                session: Arc<Session>,
                overlay: Arc<OverlayController>,
                arbiter: Arc<dive_safety::InputArbiter>,
                completed: Arc<std::sync::atomic::AtomicBool>,
            }
            impl Drop for AwaitingApprovalGuard {
                fn drop(&mut self) {
                    self.arbiter.set_awaiting_approval(false);
                    self.arbiter.reset_moves();
                    self.session.set_awaiting_approval(false);
                    if !self.completed.load(std::sync::atomic::Ordering::SeqCst) {
                        self.overlay.cancel_confirm("Cancelled");
                        self.session.approvals.cancel();
                    }
                }
            }

            #[cfg(target_os = "macos")]
            let prev_front_pid = tauri::async_runtime::spawn_blocking(|| {
                let own_pid = std::process::id();
                dive_macos::frontmost_app().and_then(|a| (a.pid != own_pid).then_some(a.pid))
            })
            .await
            .ok()
            .flatten();
            #[cfg(not(target_os = "macos"))]
            let prev_front_pid: Option<u32> = None;

            if sess.kill_switch.is_killed() || sess.is_interrupted() {
                return Err("interrupted or kill switch active".to_string());
            }

            let completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            arbiter.set_awaiting_approval(true);
            sess.set_awaiting_approval(true);
            let _await_guard = AwaitingApprovalGuard {
                session: sess.clone(),
                overlay: ov.clone(),
                arbiter,
                completed: completed.clone(),
            };

            let cancel_fut = sess.cancel_notified();
            tokio::pin!(cancel_fut);

            let summary = safe_command_summary(&cmd);
            let snap = ov
                .request_confirm(reason.clone(), 60)
                .or_else(|_| ov.request_confirm(format!("Approval required: {summary}"), 60))?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            if !sess.queue_approval_with_waiter(
                snap.confirm_id,
                cmd,
                reason.clone(),
                60,
                prev_front_pid,
                Some(tx),
            ) {
                ov.cancel_confirm("Cancelled");
                return Err("interrupted or kill switch active".to_string());
            }
            if sess.kill_switch.is_killed() || sess.is_interrupted() {
                ov.cancel_confirm("Cancelled");
                sess.approvals.cancel();
                return Err("interrupted or kill switch active".to_string());
            }
            emit_session_progress(&app, 0, &reason, "confirm", &secrets);

            let outcome = tokio::select! {
                res = rx => res.unwrap_or_else(|_| Err("approval cancelled".to_string())),
                _ = &mut cancel_fut => {
                    ov.cancel_confirm("Cancelled");
                    sess.approvals.cancel();
                    Err("interrupted or kill switch active".to_string())
                }
                _ = tokio::time::sleep(std::time::Duration::from_secs(62)) => {
                    ov.cancel_confirm("Confirmation timed out");
                    sess.approvals.cancel();
                    Err("pending approval expired".to_string())
                }
            };
            completed.store(true, std::sync::atomic::Ordering::SeqCst);
            if let Ok(ref rec) = outcome
                && rec.executed
            {
                emit_session_progress(&app, 0, "", "working", &secrets);
            }
            outcome
        })
    });
    let brain = Brain::unbounded(state.session.clone(), provider)
        .with_verify_after_mutation(true)
        .with_fresh_observation_reuse(std::time::Duration::from_millis(900))
        .with_extra_secrets(extra_secrets.clone())
        .with_settle_delay(settle_delay)
        .with_decider(Arc::new(dive_model::LocalDecider))
        .with_confirm_handler(confirm_handler)
        .with_observer(observer);
    struct ArbiterResetGuard<'a>(&'a dive_safety::InputArbiter);
    impl Drop for ArbiterResetGuard<'_> {
        fn drop(&mut self) {
            self.0.reset_moves();
        }
    }
    state.input_arbiter.clear_moves_only();
    let _arbiter_reset = ArbiterResetGuard(&state.input_arbiter);
    let rep = match brain.run_with_guard(trimmed, busy).await {
        Ok(r) => r,
        Err(e) => {
            emit_session_progress(window.app_handle(), 0, "", "done", &extra_secrets);
            let interrupted = state.session.is_interrupted();
            if !interrupted {
                state.session.clear_paused_prompt();
            }
            let hist_session = state.session.clone();
            let hist_prompt = trimmed.to_string();
            let hist_mode = state.session.mode();
            let hist_status = if interrupted { "Stopped" } else { "Error" };
            let safe_err = dive_safety::redact(&e, &extra_secrets);
            let safe_err_hist = safe_err.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let _ = hist_session.history.record(
                    &hist_prompt,
                    hist_mode,
                    hist_status,
                    &safe_err_hist,
                    0,
                    false,
                );
            })
            .await;
            return Err(safe_err);
        }
    };
    if !matches!(rep.status, RunStatus::Stopped) || !state.session.is_interrupted() {
        state.session.clear_paused_prompt();
    }
    if state.session.peek_user_ink().is_none() {
        let _ = window.app_handle().emit_to("overlay", "overlay://ink-cleared", true);
        let _ = window.app_handle().emit_to(
            "main",
            "overlay://ink-committed",
            serde_json::json!({ "count": 0 }),
        );
    }
    if let Some((cmd, reason)) = rep.pending_confirm {
        queue_overlay_confirm(&state, cmd, reason);
    }
    let summary_lines: Vec<String> = rep
        .records
        .iter()
        .map(|r| {
            format!(
                "{} [{:?}] executed={}",
                safe_command_summary(&r.command),
                r.verdict,
                r.executed
            )
        })
        .collect();
    let summary_str = summary_lines.join(" | ");
    let status_str = format!("{:?}", rep.status);
    let hist_session = state.session.clone();
    let hist_prompt = trimmed.to_string();
    let hist_mode = state.session.mode();
    let hist_turns = rep.turns;
    let hist_instant = rep.used_instant_channel;
    let hist_status = status_str.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let _ = hist_session.history.record(
            &hist_prompt,
            hist_mode,
            &hist_status,
            &summary_str,
            hist_turns,
            hist_instant,
        );
    })
    .await;
    let reply_text = extract_reply_text(&rep.records, &extra_secrets);
    if matches!(rep.status, RunStatus::Completed)
        && !state.session.kill_switch.is_killed()
        && !state.session.is_interrupted()
    {
        state
            .overlay
            .refresh_ephemeral_annotation_ttls(dive_overlay::POST_COMPLETION_ANNOTATION_TTL_S);
    }
    drop(_ttl_guard);
    if matches!(rep.status, RunStatus::Completed)
        && !state.session.kill_switch.is_killed()
        && !state.session.is_interrupted()
        && !state.live.is_active()
        && let Some(done_text) = rep.records.iter().rev().find_map(|r| {
            if r.executed
                && matches!(r.verdict, dive_safety::Verdict::Allow)
                && let dive_protocol::Command::Done { ref summary } = r.command
            {
                let safe = dive_safety::redact(summary, &extra_secrets);
                should_mirror_done_to_subtitle(&safe).then_some(safe)
            } else {
                None
            }
        })
    {
        state.overlay.show_subtitle(&done_text, true);
    }
    Ok(AgentRunResult {
        status: status_str,
        mode: hist_mode.as_str().to_string(),
        used_instant_channel: rep.used_instant_channel,
        turns: rep.turns,
        summary_lines,
        reply_text,
        spoke_during_run: obs_spoke.load(std::sync::atomic::Ordering::SeqCst),
    })
}

#[tauri::command]
fn steer_agent_task(
    window: WebviewWindow,
    state: State<'_, AppState>,
    text: String,
) -> Result<usize, String> {
    require_window(&window, "main")?;
    let depth = state.session.steer(&text)?;
    let should_yield = state.settings.lock().type_while_working.is_automatic()
        && state.session.agent_busy.load(std::sync::atomic::Ordering::SeqCst)
        && state.session.mode() == Mode::Drive;
    if should_yield {
        let preferred_pid = match *state.target_scope.lock() {
            CaptureScope::Private(binding) => Some(binding.pid),
            CaptureScope::FullScreen => None,
        };
        #[cfg(target_os = "macos")]
        tauri::async_runtime::spawn_blocking(move || {
            let _ = dive_macos::yield_focus_to_foreign_app(preferred_pid);
        });
        #[cfg(target_os = "windows")]
        {
            let _ = preferred_pid;
            tauri::async_runtime::spawn_blocking(|| {
                let _ = dive_windows::yield_focus_to_foreign_window(std::process::id());
            });
        }
        #[cfg(target_os = "linux")]
        {
            let _ = preferred_pid;
            if dive_linux::LinuxSessionEnv::from_env().display_server()
                == dive_linux::DisplayServer::X11
            {
                tauri::async_runtime::spawn_blocking(|| {
                    let _ = dive_linux::yield_focus_to_foreign_x11_window(std::process::id());
                });
            }
        }
    }
    Ok(depth)
}

#[tauri::command]
fn get_session_tasks(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Vec<dive_runtime::TaskSummary>, String> {
    require_window(&window, "main")?;
    Ok(state.session.tasks.list())
}

#[tauri::command]
async fn get_app_notes(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<std::collections::BTreeMap<String, Vec<dive_runtime::AppNote>>, String> {
    require_window(&window, "main")?;
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || session.notes.list_all())
        .await
        .map_err(|e| format!("list notes task failed: {e}"))
}

#[tauri::command]
async fn run_diagnostics(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<dive_runtime::DiagnosticReport, String> {
    require_window(&window, "main")?;
    let mode = state.session.mode();
    let keep_local = state.session.keep_local();
    let killed = state.session.kill_switch.is_killed();
    let live_connected = state.live.status().connected;
    let provider_configured = state.provider.lock().is_some();
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut extra = Vec::new();
        #[cfg(target_os = "macos")]
        {
            let perms = dive_macos::permissions::check_permissions();
            let all_ok = perms.screen_recording
                && perms.accessibility
                && perms.listen_events
                && perms.post_events;
            extra.push(dive_runtime::DiagnosticCheck {
                name: "macos_permissions".into(),
                status: if all_ok {
                    dive_runtime::DiagnosticStatus::Pass
                } else {
                    dive_runtime::DiagnosticStatus::Warn
                },
                detail: format!(
                    "screen_recording={} accessibility={} listen_events={} post_events={}",
                    perms.screen_recording,
                    perms.accessibility,
                    perms.listen_events,
                    perms.post_events
                ),
            });
            let locked = dive_macos::window::is_screen_locked();
            extra.push(dive_runtime::DiagnosticCheck {
                name: "screen_lock".into(),
                status: if locked {
                    dive_runtime::DiagnosticStatus::Warn
                } else {
                    dive_runtime::DiagnosticStatus::Pass
                },
                detail: if locked { "locked" } else { "unlocked" }.into(),
            });
        }
        let dir_check = match storage::settings_path()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        {
            Some(dir) => match std::fs::symlink_metadata(&dir) {
                Ok(meta) if meta.file_type().is_symlink() => dive_runtime::DiagnosticCheck {
                    name: "storage_dir".into(),
                    status: dive_runtime::DiagnosticStatus::Fail,
                    detail: "config directory is a symlink".into(),
                },
                Ok(meta) if !meta.is_dir() => dive_runtime::DiagnosticCheck {
                    name: "storage_dir".into(),
                    status: dive_runtime::DiagnosticStatus::Fail,
                    detail: "config path is not a directory".into(),
                },
                Ok(meta) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let mode_bits = meta.permissions().mode() & 0o777;
                        let status = if mode_bits & 0o077 != 0 {
                            dive_runtime::DiagnosticStatus::Warn
                        } else {
                            dive_runtime::DiagnosticStatus::Pass
                        };
                        dive_runtime::DiagnosticCheck {
                            name: "storage_dir".into(),
                            status,
                            detail: format!("present mode=0o{mode_bits:03o}"),
                        }
                    }
                    #[cfg(not(unix))]
                    {
                        let _ = meta;
                        dive_runtime::DiagnosticCheck {
                            name: "storage_dir".into(),
                            status: dive_runtime::DiagnosticStatus::Pass,
                            detail: "present".into(),
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    dive_runtime::DiagnosticCheck {
                        name: "storage_dir".into(),
                        status: dive_runtime::DiagnosticStatus::Pass,
                        detail: "not yet created".into(),
                    }
                }
                Err(_) => dive_runtime::DiagnosticCheck {
                    name: "storage_dir".into(),
                    status: dive_runtime::DiagnosticStatus::Warn,
                    detail: "unable to inspect config directory".into(),
                },
            },
            None => dive_runtime::DiagnosticCheck {
                name: "storage_dir".into(),
                status: dive_runtime::DiagnosticStatus::Warn,
                detail: "config directory unavailable".into(),
            },
        };
        extra.push(dir_check);

        let notes_apps = session.notes.list_all().len();
        extra.push(dive_runtime::DiagnosticCheck {
            name: "runtime_state".into(),
            status: dive_runtime::DiagnosticStatus::Pass,
            detail: format!(
                "mode={mode:?} keep_local={keep_local} kill_switch={killed} provider_configured={provider_configured} live_connected={live_connected} notes_apps={notes_apps}"
            ),
        });

        dive_runtime::run_core_diagnostics(extra)
    })
    .await
    .map_err(|e| format!("diagnostics task failed: {e}"))
}

#[tauri::command]
fn update_hotkeys(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
    toggle_assistant: String,
    hold_to_talk: String,
    emergency_stop: String,
) -> Result<HotkeyStatus, String> {
    require_window(&window, "main")?;
    let next = storage::PersistedHotkeys { toggle_assistant, hold_to_talk, emergency_stop };
    // Hold active_hotkeys across the entire validate -> register -> save -> commit transaction
    // so concurrent updates cannot interleave or overwrite each other's rollback state.
    let mut active = state.active_hotkeys.lock();
    if !state.talk.is_idle() {
        return Err("release voice hotkey before changing shortcuts".to_string());
    }
    let prev = active.clone();
    let status = match hotkeys::apply_hotkeys(&app, &next, &prev) {
        Ok(st) => st,
        Err((msg, maybe_rb_status)) => {
            if let Some(rb_st) = maybe_rb_status {
                *state.hotkeys.lock() = rb_st;
            }
            return Err(msg);
        }
    };
    let mut snap = state.settings.lock().clone();
    snap.hotkeys = Some(next.clone());
    if let Err(save_err) = storage::save_settings(&snap) {
        // Roll back OS registration so live shortcuts never diverge from persisted settings.
        let rb_err = match hotkeys::apply_hotkeys(&app, &prev, &next) {
            Ok(rb_st) => {
                *state.hotkeys.lock() = rb_st;
                None
            }
            Err((e, maybe_st)) => {
                if let Some(rb_st) = maybe_st {
                    *state.hotkeys.lock() = rb_st;
                }
                Some(e)
            }
        };
        return Err(match rb_err {
            None => format!("failed to save hotkeys ({save_err}); reverted"),
            Some(re) => format!("failed to save hotkeys ({save_err}); rollback issue: {re}"),
        });
    }
    state.settings.lock().hotkeys = Some(next.clone());
    *active = next;
    *state.hotkeys.lock() = status.clone();
    Ok(status)
}

#[tauri::command]
async fn get_run_history(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Vec<dive_runtime::RunHistoryEntry>, String> {
    require_window(&window, "main")?;
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || session.history.list())
        .await
        .map_err(|e| format!("list history task failed: {e}"))
}

#[tauri::command]
async fn clear_run_history(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || session.history.clear())
        .await
        .map_err(|e| format!("clear history task failed: {e}"))?
}

#[tauri::command]
async fn clear_app_notes(
    window: WebviewWindow,
    state: State<'_, AppState>,
    app_key: Option<String>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || {
        match app_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(key) => session.notes.clear_app(key),
            None => session.notes.clear_all(),
        }
    })
    .await
    .map_err(|e| format!("clear notes task failed: {e}"))?
}

#[tauri::command]
async fn clear_task_memory(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || {
        session.history.clear()?;
        session.notes.clear_all()?;
        session.session_memory.clear();
        if !session.agent_busy.load(std::sync::atomic::Ordering::SeqCst) {
            session.clear_paused_prompt();
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("clear task memory task failed: {e}"))?
}

#[tauri::command]
async fn resume_agent_task(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<AgentRunResult, String> {
    require_window(&window, "main")?;
    if state.session.kill_switch.is_killed() {
        return Err("kill switch is active".to_string());
    }
    if state.session.agent_busy.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("another agent run is already active".to_string());
    }
    let prompt =
        state.session.take_paused_prompt().ok_or_else(|| "no paused task to resume".to_string())?;
    state.session.clear_interrupt();
    // Brief MouseMove-only grace window so post-click hand inertia after shrinking the alert
    // card doesn't immediately re-trigger takeover; Escape/clicks/keys/scroll still stop instantly.
    state.input_arbiter.arm_resume_pointer_grace(std::time::Duration::from_millis(350));
    match run_agent_prompt(window, state.clone(), prompt.clone(), None).await {
        Ok(res) => Ok(res),
        Err(e) => {
            state.input_arbiter.arm_resume_pointer_grace(std::time::Duration::ZERO);
            if !state.session.kill_switch.is_killed()
                && !state.session.agent_busy.load(std::sync::atomic::Ordering::SeqCst)
                && !e.contains("already active")
            {
                state.session.set_paused_prompt(Some(prompt));
            }
            Err(e)
        }
    }
}

#[tauri::command]
fn dismiss_takeover(window: WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    require_window(&window, "main")?;
    state.session.clear_interrupt();
    state.session.clear_paused_prompt();
    if !state.session.kill_switch.is_killed() {
        state.overlay.set_state(BuddyVisualState::Idle, None);
    }
    Ok(())
}

#[tauri::command]
async fn run_instant_command(
    window: WebviewWindow,
    state: State<'_, AppState>,
    text: String,
) -> Result<String, String> {
    require_window(&window, "main")?;
    let (cx, cy, latest_frame) = instant_center_and_frame(&state.session);
    let cmd = match_instant(&text, state.session.platform, cx, cy).ok_or_else(|| {
        "not a recognized local instant command; configure a model provider to plan complex tasks"
            .to_string()
    })?;
    let summary = safe_command_summary(&cmd);
    let mode_now = state.session.mode();
    let skip_fly = cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux"))
        && mode_now == Mode::Drive
        && is_physical_pointer_summary(&summary);
    if skip_fly
        && let Some(frame) = latest_frame.as_ref()
        && let Some(disp) = &frame.display
        && let Some(host_disp) = overlay::resolve_host_display(disp)
    {
        overlay::sync_overlay_display(window.app_handle(), &state.overlay, host_disp);
    }
    if !skip_fly && let Some(pt) = cmd.target_point() {
        let mapped = if let Some(frame) = latest_frame.as_ref() {
            overlay::project_shot_point_for_overlay(
                window.app_handle(),
                &state.overlay,
                frame.display.as_ref(),
                frame.width,
                frame.height,
                pt,
            )
        } else {
            pt
        };
        state.overlay.fly_to(mapped, false);
    } else if !skip_fly {
        state.overlay.set_state(BuddyVisualState::Working, None);
    }
    let rec = state.session.dispatch(cmd, Some("desktop-instant".to_string())).await;
    if rec.executed
        && matches!(rec.verdict, dive_safety::Verdict::Allow)
        && !matches!(
            rec.via,
            Some(dive_protocol::ObservedVia::DryRun | dive_protocol::ObservedVia::Overlay)
        )
        && is_viewport_shift_command(&rec.command)
    {
        state.overlay.clear_viewport_geometry();
    }
    match &rec.verdict {
        dive_safety::Verdict::Allow => {
            state.overlay.set_state(BuddyVisualState::Done, Some(summary));
        }
        dive_safety::Verdict::Confirm { reason } => {
            queue_overlay_confirm(&state, rec.command.clone(), reason.clone());
        }
        dive_safety::Verdict::Deny { reason } => {
            state.overlay.set_state(BuddyVisualState::Error, Some(reason.clone()));
        }
    }
    Ok(format!("verdict={:?} executed={} via={:?}", rec.verdict, rec.executed, rec.via))
}

#[tauri::command]
fn get_overlay_snapshot(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<OverlaySnapshot, String> {
    if window.label() != "main" && window.label() != "overlay" {
        return Err("unauthorized window".to_string());
    }
    Ok(state.overlay.snapshot())
}

#[tauri::command]
fn overlay_set_reduced_motion(
    window: WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    if window.label() != "main" && window.label() != "overlay" {
        return Err("unauthorized window".to_string());
    }
    state.overlay.set_reduced_motion(enabled);
    Ok(())
}

#[tauri::command]
fn overlay_fly_to(
    window: WebviewWindow,
    state: State<'_, AppState>,
    x: f64,
    y: f64,
    preview: bool,
) -> Result<OverlaySnapshot, String> {
    require_window(&window, "main")?;
    let vx = validate_coord(x, 16_384.0)?;
    let vy = validate_coord(y, 16_384.0)?;
    Ok(state.overlay.fly_to(Point::new(vx, vy), preview))
}

#[tauri::command]
fn overlay_set_state(
    window: WebviewWindow,
    state: State<'_, AppState>,
    visual_state: BuddyVisualState,
    bubble: Option<String>,
) -> Result<OverlaySnapshot, String> {
    require_window(&window, "main")?;
    let clipped = bubble.map(|b| b.chars().take(280).collect());
    Ok(state.overlay.set_state(visual_state, clipped))
}

#[derive(serde::Deserialize)]
struct AnnotationInput {
    shape: DrawShape,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    step_number: Option<u32>,
    text: Option<String>,
    color: Option<String>,
    keep: Option<bool>,
}

#[tauri::command]
fn overlay_add_annotation(
    window: WebviewWindow,
    state: State<'_, AppState>,
    input: AnnotationInput,
) -> Result<String, String> {
    require_window(&window, "main")?;
    let x = validate_coord(input.x, 16_384.0)?;
    let y = validate_coord(input.y, 16_384.0)?;
    let w = validate_coord(input.w, 16_384.0)?;
    let h = validate_coord(input.h, 16_384.0)?;

    let (from, to, target_rect) = if matches!(input.shape, DrawShape::Arrow | DrawShape::Line) {
        let p0 = Point::new(x, y);
        let p1 = Point::new(x + w, y + h);
        let rx = p0.x.min(p1.x);
        let ry = p0.y.min(p1.y);
        (Some(p0), Some(p1), Some(Rect::new(rx, ry, (p0.x - p1.x).abs(), (p0.y - p1.y).abs())))
    } else {
        (None, None, Some(Rect::new(x, y, w.max(0.0), h.max(0.0))))
    };

    let cap = if matches!(input.shape, DrawShape::Card | DrawShape::Answer) { 512 } else { 280 };
    let text = input.text.map(|t| t.chars().take(cap).collect());
    let cmd = DrawCommand {
        shape: input.shape,
        target_rect,
        from,
        to,
        element: None,
        step_number: input.step_number,
        text,
        color: validate_color(input.color),
        keep: input.keep.unwrap_or(false),
    };
    let secure_rects = projected_secure_rects(&state.overlay, &state.secure_rects);
    state.overlay.add_annotation(cmd, &secure_rects).map_err(|e| format!("{e:?}"))
}

#[tauri::command]
fn overlay_dismiss_annotation(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> Result<bool, String> {
    if window.label() != "main" && window.label() != "overlay" {
        return Err("unauthorized window".to_string());
    }
    Ok(state.overlay.dismiss_annotation(&id))
}

#[tauri::command]
fn overlay_clear_annotations(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    state.overlay.clear_annotations();
    state.overlay.clear_interactive_rects();
    reset_click_through(&app);
    Ok(())
}

#[tauri::command]
fn overlay_set_click_through(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    ignore: bool,
) -> Result<(), String> {
    require_window(&window, "overlay")?;
    // On macOS, Windows, and Linux X11, `spawn_overlay_loop` is the single writer using
    // native hit-testing against `interactive_rects` so delayed WebView events cannot trap clicks.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let _ = (app, state, ignore);
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        if dive_linux::LinuxSessionEnv::from_env().display_server()
            == dive_linux::DisplayServer::X11
        {
            let _ = (app, state, ignore);
            Ok(())
        } else {
            if state.overlay.set_ignore_cursor_state(ignore)
                && let Some(win) = app.get_webview_window("overlay")
            {
                let _ = win.set_ignore_cursor_events(ignore);
            }
            Ok(())
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        if state.overlay.set_ignore_cursor_state(ignore)
            && let Some(win) = app.get_webview_window("overlay")
        {
            let _ = win.set_ignore_cursor_events(ignore);
        }
        Ok(())
    }
}

#[tauri::command]
fn overlay_set_interactive_rects(
    window: WebviewWindow,
    state: State<'_, AppState>,
    rects: Vec<Rect>,
) -> Result<(), String> {
    require_window(&window, "overlay")?;
    let active_display = state.overlay.active_display();
    #[cfg(target_os = "windows")]
    let global_rects: Vec<Rect> = rects
        .iter()
        .map(|r| dive_windows::local_css_to_physical_rect(&active_display, *r))
        .collect();
    #[cfg(target_os = "linux")]
    let global_rects: Vec<Rect> =
        rects.iter().map(|r| dive_linux::local_css_to_physical_rect(&active_display, *r)).collect();
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let global_rects: Vec<Rect> = {
        let origin = active_display.origin;
        rects.iter().map(|r| Rect::new(r.x + origin.x, r.y + origin.y, r.w, r.h)).collect()
    };
    state.input_arbiter.set_approval_ui_rects(global_rects);
    state.overlay.set_interactive_rects(rects);
    Ok(())
}

#[tauri::command]
fn overlay_request_confirm(
    window: WebviewWindow,
    state: State<'_, AppState>,
    summary: String,
    countdown_s: u32,
) -> Result<ConfirmSnapshot, String> {
    require_window(&window, "main")?;
    if state.session.approvals.peek_view(std::time::Instant::now()).is_some() {
        return Err("cannot start preview confirmation while a real approval is pending".into());
    }
    state.overlay.request_confirm(summary, countdown_s)
}

#[tauri::command]
fn overlay_set_confirm_hovered(
    window: WebviewWindow,
    state: State<'_, AppState>,
    hovered: bool,
) -> Result<(), String> {
    require_window(&window, "overlay")?;
    state.overlay.set_confirm_hovered(hovered);
    Ok(())
}

#[tauri::command]
async fn overlay_reply_confirm(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    confirm_id: String,
    approved: bool,
) -> Result<ConfirmReplyOutcome, String> {
    if window.label() != "overlay" && window.label() != "main" {
        return Err("unauthorized window".to_string());
    }
    let was_awaiting_inline = state.session.is_awaiting_approval();
    let res = state.overlay.reply_confirm(&confirm_id, approved, false)?;
    reset_click_through(&app);
    // Take the approval out of Session BEFORE refocus sleep so concurrent status refreshes
    // never read a stale `pending_approval` and flicker the confirmation card.
    let had_matching = res && state.session.approvals.has_matching(&confirm_id);
    let resolve_res = if had_matching {
        match state.session.take_approval_for_resolution(&confirm_id).await {
            Ok(taken) => {
                let preferred_pid = taken.0.target_pid;
                refocus_before_approved_command(preferred_pid).await;
                state.session.finish_approval_resolution(&confirm_id, taken, res).await
            }
            Err(e) => Err(e),
        }
    } else {
        state.session.resolve_approval(&confirm_id, res).await
    };
    // Execute/deny pending command if one is queued under this confirm_id (ignore sample previews).
    match resolve_res {
        Ok(rec) => {
            let summary = safe_command_summary(&rec.command);
            let visual = if rec.executed {
                maybe_show_chord_toast(
                    &state.overlay,
                    &state.session,
                    &summary,
                    &rec.verdict,
                    rec.executed,
                );
                if was_awaiting_inline { BuddyVisualState::Working } else { BuddyVisualState::Done }
            } else if res {
                BuddyVisualState::Error
            } else {
                BuddyVisualState::Idle
            };
            state.overlay.set_state(visual, Some(summary));
            Ok(ConfirmReplyOutcome { approved: res, executed: rec.executed, preview: false })
        }
        Err(err) if err == "no pending approval" && !had_matching => {
            state.overlay.set_state(
                if res { BuddyVisualState::Done } else { BuddyVisualState::Idle },
                Some(if res { "Preview approved".into() } else { "Cancelled".into() }),
            );
            Ok(ConfirmReplyOutcome { approved: res, executed: false, preview: true })
        }
        Err(err) => {
            state.overlay.set_state(BuddyVisualState::Error, Some(err.clone()));
            Err(err)
        }
    }
}

#[tauri::command]
fn get_voice_status(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<VoiceStatus, String> {
    require_window(&window, "main")?;
    Ok(state.voice.status())
}

#[tauri::command]
async fn set_stt_config(
    window: WebviewWindow,
    state: State<'_, AppState>,
    input: SttConfigInput,
) -> Result<VoiceStatus, String> {
    require_window(&window, "main")?;
    let _settings_guard = state.settings_write_mu.lock().await;
    if !state.settings.lock().providers.is_empty() {
        return Err("Model Hub profiles are active; edit STT route in Model Hub".to_string());
    }
    let persisted = PersistedStt {
        model: input.model.trim().to_string(),
        base_url: input.base_url.clone().filter(|s| !s.trim().is_empty()),
    };
    let voice = state.voice.clone();
    let status = tokio::task::spawn_blocking(move || voice.set_stt_config(input))
        .await
        .map_err(|e| e.to_string())??;
    let snap = {
        let s = state.settings.lock();
        if !s.providers.is_empty() {
            return Err("Model Hub profiles are active; edit STT route in Model Hub".to_string());
        }
        let mut next = s.clone();
        next.stt = Some(persisted);
        next
    };
    let snap_to_save = snap.clone();
    tokio::task::spawn_blocking(move || storage::save_settings(&snap_to_save))
        .await
        .map_err(|e| format!("save_settings task failed: {e}"))??;
    *state.settings.lock() = snap;
    Ok(status)
}

fn spawn_voice_pre_observe(session: Arc<Session>, in_flight: Arc<std::sync::atomic::AtomicBool>) {
    if session.kill_switch.is_killed()
        || session.agent_busy.load(std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    #[cfg(target_os = "macos")]
    if !dive_macos::permissions::check_permissions().screen_recording {
        return;
    }
    if in_flight
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    tauri::async_runtime::spawn(async move {
        struct ResetGuard(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                self.0.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let _guard = ResetGuard(in_flight);
        if session.kill_switch.is_killed()
            || session.agent_busy.load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let scope = session.scope();
        let epoch = session.observe_epoch();
        let _ = session.observe_once_if_current_async(scope, epoch, true).await;
    });
}

#[tauri::command]
async fn voice_start_listening(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    auto_endpoint: Option<bool>,
) -> Result<String, String> {
    let auto_endpoint = auto_endpoint.unwrap_or(false);
    require_window(&window, "main")?;
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(true) {
        return Err("assistant is hidden".to_string());
    }
    if state.session.kill_switch.is_killed() {
        return Err("kill switch active".to_string());
    }
    let expected_generation = state.voice.capture_generation();
    let Some(token) = state.talk.try_acquire(TALK_UI) else {
        return Err("microphone is already active".to_string());
    };
    let voice = state.voice.clone();
    let session = state.session.clone();
    let overlay = state.overlay.clone();
    let app_partial = app.clone();
    let talk_partial = state.talk.clone();
    let on_partial: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |text| {
        if !talk_partial.is_current(token) {
            return;
        }
        let safe = voice::sanitize_partial_transcript(&text);
        if !safe.is_empty() {
            let _ = app_partial.emit_to(
                "main",
                "voice://partial",
                serde_json::json!({ "source": "ui", "token": token.to_string(), "text": safe }),
            );
        }
    });
    let app_vad = app.clone();
    let talk_vad = state.talk.clone();
    let session_vad = state.session.clone();
    let pre_obs_vad = state.voice_pre_observe_in_flight.clone();
    let on_vad: voice::VadEventCallback = Arc::new(move |ev_state, reason| {
        if (!auto_endpoint && !matches!(ev_state, "mic_silent" | "mic_active"))
            || !talk_vad.is_current(token)
        {
            return;
        }
        if ev_state == "speech_start" {
            spawn_voice_pre_observe(session_vad.clone(), pre_obs_vad.clone());
        }
        let _ = app_vad.emit_to(
            "main",
            "voice://vad",
            serde_json::json!({
                "token": token.to_string(),
                "state": ev_state,
                "reason": reason,
            }),
        );
    });
    let open_res = tauri::async_runtime::spawn_blocking(move || {
        voice.start_listening_with_options(
            session,
            overlay,
            expected_generation,
            auto_endpoint,
            on_partial,
            on_vad,
        )
    })
    .await;
    let generation = match open_res {
        Ok(Ok(generation)) => generation,
        Ok(Err(err)) => {
            state.talk.release_token(TALK_UI, token);
            return Err(err);
        }
        Err(join_err) => {
            state.talk.release_token(TALK_UI, token);
            return Err(format!("microphone open task failed: {join_err}"));
        }
    };
    if !state.talk.is_current(token)
        || state.session.kill_switch.is_killed()
        || !window.is_visible().unwrap_or(false)
        || window.is_minimized().unwrap_or(true)
    {
        if state.voice.stop_all_if_generation(generation) {
            state.overlay.end_listening();
        }
        state.talk.release_token(TALK_UI, token);
        return Err("listening cancelled".to_string());
    }
    state.overlay.set_state(BuddyVisualState::Listening, None);
    Ok(token.to_string())
}

#[tauri::command]
async fn voice_stop_and_transcribe(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    token: String,
) -> Result<TranscriptResult, String> {
    require_window(&window, "main")?;
    let token = token.parse::<u64>().map_err(|_| "invalid voice capture token".to_string())?;
    let expected_generation = state.voice.capture_generation();
    let Some(token) = state.talk.release_token(TALK_UI, token) else {
        return Ok(TranscriptResult {
            transcript: String::new(),
            stopped: false,
            silence: true,
            cancelled: true,
            raw_ms: 0,
            sent_ms: 0,
            vad_end_reason: None,
            speculative_hit: false,
        });
    };
    let expected_epoch = token >> 2;
    let _ = app.emit_to(
        "main",
        "voice://partial",
        serde_json::json!({ "source": "clear", "token": "", "text": "" }),
    );
    // Capture/AX in parallel with STT finalization so Brain can reuse the fresh observation.
    spawn_voice_pre_observe(state.session.clone(), state.voice_pre_observe_in_flight.clone());
    let mut res =
        state.voice.stop_and_transcribe_for_generation(&state.session, expected_generation).await?;
    if res.cancelled
        || !window.is_visible().unwrap_or(false)
        || window.is_minimized().unwrap_or(true)
        || state.session.kill_switch.is_killed()
        || state.talk.epoch() != expected_epoch
    {
        res.cancelled = true;
        res.transcript.clear();
        return Ok(res);
    }
    if res.stopped {
        emergency_stop(&app, "voice stop word");
    } else if res.silence {
        state.overlay.set_state(BuddyVisualState::Idle, None);
    } else {
        state.overlay.set_state(BuddyVisualState::Working, None);
    }
    Ok(res)
}

#[tauri::command]
fn voice_cancel_listening(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    token: String,
) -> Result<(), String> {
    require_window(&window, "main")?;
    let token = token.parse::<u64>().map_err(|_| "invalid voice capture token".to_string())?;
    let expected_generation = state.voice.capture_generation();
    if state.talk.release_token(TALK_UI, token).is_none() {
        return Ok(());
    }
    let _ = app.emit_to(
        "main",
        "voice://partial",
        serde_json::json!({ "source": "clear", "token": "", "text": "" }),
    );
    if state.voice.stop_all_if_generation(expected_generation) {
        state.overlay.end_listening();
    }
    Ok(())
}

#[tauri::command]
fn cancel_active_task(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    state.session.cancel_active_run();
    let through_epoch = state.talk.force_clear();
    state.voice.stop_all();
    state.live.stop_sync();
    let _ = app.emit_to("main", "voice://ui-cancelled", through_epoch.to_string());
    let _ = app.emit_to(
        "main",
        "voice://partial",
        serde_json::json!({ "source": "clear", "token": "", "text": "" }),
    );
    state.overlay.cancel_confirm("Cancelled");
    state.overlay.clear_annotations();
    state.overlay.clear_interactive_rects();
    state.overlay.clear_chord_toast();
    state.overlay.clear_subtitle();
    if !state.session.kill_switch.is_killed() {
        state.overlay.set_state(BuddyVisualState::Idle, None);
    }
    emit_session_progress(&app, 0, "", "done", &[]);
    reset_click_through(&app);
    Ok(())
}

#[tauri::command]
async fn voice_speak(
    window: WebviewWindow,
    state: State<'_, AppState>,
    text: String,
) -> Result<(), String> {
    require_window(&window, "main")?;
    if state.session.kill_switch.is_killed() {
        return Err("kill switch active".to_string());
    }
    let my_tts_epoch = state.voice.tts_epoch();
    let locale = state.session.locale();
    let voice = state.voice.clone();
    tauri::async_runtime::spawn_blocking(move || {
        voice.speak_with_locale_if_current(&text, Some(locale), my_tts_epoch)
    })
    .await
    .map_err(|e| format!("voice_speak task failed: {e}"))??;
    Ok(())
}

#[tauri::command]
fn voice_set_tts_muted(
    window: WebviewWindow,
    state: State<'_, AppState>,
    muted: bool,
) -> Result<(), String> {
    require_window(&window, "main")?;
    state.voice.set_tts_muted(muted);
    Ok(())
}

#[tauri::command]
fn voice_stop_speaking(window: WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    require_window(&window, "main")?;
    state.voice.stop_speaking();
    Ok(())
}

#[tauri::command]
fn get_live_status(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<LiveUiStatus, String> {
    require_window(&window, "main")?;
    Ok(state.live.status())
}

#[tauri::command]
async fn set_live_config(
    window: WebviewWindow,
    state: State<'_, AppState>,
    input: LiveConfigInput,
) -> Result<LiveUiStatus, String> {
    require_window(&window, "main")?;
    let _settings_guard = state.settings_write_mu.lock().await;
    if !state.settings.lock().providers.is_empty() {
        return Err("Model Hub profiles are active; edit Live route in Model Hub".to_string());
    }
    let persisted = PersistedLive {
        kind: input.kind,
        model: input.model.trim().to_string(),
        url: input.url.clone().filter(|s| !s.trim().is_empty()),
        voice: input.voice.clone().filter(|s| !s.trim().is_empty()),
    };
    let live = state.live.clone();
    let status = tokio::task::spawn_blocking(move || live.set_config(input))
        .await
        .map_err(|e| e.to_string())??;
    let snap = {
        let s = state.settings.lock();
        if !s.providers.is_empty() {
            return Err("Model Hub profiles are active; edit Live route in Model Hub".to_string());
        }
        let mut next = s.clone();
        next.live = Some(persisted);
        next
    };
    let snap_to_save = snap.clone();
    tokio::task::spawn_blocking(move || storage::save_settings(&snap_to_save))
        .await
        .map_err(|e| format!("save_settings task failed: {e}"))??;
    *state.settings.lock() = snap;
    Ok(status)
}

#[tauri::command]
async fn live_start(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    speak_audio: bool,
    send_screen: bool,
) -> Result<LiveUiStatus, String> {
    require_window(&window, "main")?;
    state
        .live
        .start(
            app,
            state.session.clone(),
            state.overlay.clone(),
            Arc::new(dive_model::LocalDecider),
            state.provider.clone(),
            state.secure_rects.clone(),
            state.input_arbiter.clone(),
            speak_audio,
            send_screen,
        )
        .await
}

#[tauri::command]
fn live_set_mic_muted(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    muted: bool,
) -> Result<LiveUiStatus, String> {
    require_window(&window, "main")?;
    Ok(state.live.set_mic_muted(&app, muted))
}

#[tauri::command]
fn live_set_speaker_muted(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    muted: bool,
) -> Result<LiveUiStatus, String> {
    require_window(&window, "main")?;
    Ok(state.live.set_speaker_muted(&app, muted))
}

fn require_main_or_overlay(win: &WebviewWindow) -> Result<(), String> {
    if !matches!(win.label(), "main" | "overlay") {
        return Err("command restricted to `main` or `overlay` window".to_string());
    }
    Ok(())
}

#[tauri::command]
fn set_user_ink_mode(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    require_main_or_overlay(&window)?;
    if enabled && state.session.kill_switch.is_killed() {
        return Err("kill switch active".to_string());
    }
    if enabled {
        let disp = state.overlay.active_display();
        overlay::sync_overlay_display(&app, &state.overlay, disp);
    }
    state.overlay.set_user_ink_mode(enabled);
    state.overlay.set_ignore_cursor_state(!enabled);
    if enabled {
        overlay::sync_overlay_window_visibility(&app, &state.overlay, true);
    }
    let app_clone = app.clone();
    let ctrl = state.overlay.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(ov_win) = app_clone.get_webview_window("overlay") {
            let ignore = ctrl.is_ignoring_cursor();
            let _ = ov_win.set_ignore_cursor_events(ignore);
            if !ignore && ctrl.is_user_ink_mode() {
                let _ = ov_win.set_focus();
            }
        }
    });
    let _ = app.emit_to("main", "overlay://ink-mode", serde_json::json!({ "active": enabled }));
    Ok(enabled)
}

#[tauri::command]
fn commit_user_ink(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    strokes: Vec<dive_runtime::UserInkStroke>,
) -> Result<usize, String> {
    require_main_or_overlay(&window)?;
    if state.session.kill_switch.is_killed() {
        state.overlay.set_user_ink_mode(false);
        reset_click_through(&app);
        let _ = app.emit_to("main", "overlay://ink-mode", serde_json::json!({ "active": false }));
        return Err("kill switch active".to_string());
    }
    let display = state.overlay.active_display();
    let min_gx = display.origin.x;
    let max_gx = display.origin.x + display.width_pt.max(0.0);
    let min_gy = display.origin.y;
    let max_gy = display.origin.y + display.height_pt.max(0.0);
    let mut global_strokes = Vec::with_capacity(strokes.len().min(dive_capture::MAX_USER_STROKES));
    let mut bounds = Vec::new();
    for s in strokes.into_iter().take(dive_capture::MAX_USER_STROKES) {
        let mut pts = Vec::with_capacity(s.points.len().min(dive_capture::MAX_POINTS_PER_STROKE));
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for p in s.points.into_iter().take(dive_capture::MAX_POINTS_PER_STROKE) {
            if !p.x.is_finite() || !p.y.is_finite() {
                continue;
            }
            let raw_gp = overlay::local_pt_to_global(&display, p);
            let gp = Point::new(raw_gp.x.clamp(min_gx, max_gx), raw_gp.y.clamp(min_gy, max_gy));
            min_x = min_x.min(gp.x);
            min_y = min_y.min(gp.y);
            max_x = max_x.max(gp.x);
            max_y = max_y.max(gp.y);
            pts.push(gp);
        }
        if pts.is_empty() {
            continue;
        }
        let raw_w = (max_x - min_x).max(0.0);
        let raw_h = (max_y - min_y).max(0.0);
        let w = raw_w.max(24.0);
        let h = raw_h.max(24.0);
        let bx = if raw_w < 24.0 { min_x - (24.0 - raw_w) / 2.0 } else { min_x };
        let by = if raw_h < 24.0 { min_y - (24.0 - raw_h) / 2.0 } else { min_y };
        bounds.push(Rect::new(bx, by, w, h));
        global_strokes
            .push(dive_runtime::UserInkStroke { points: pts, color: validate_color(s.color) });
    }
    let count = state.session.set_user_ink(if global_strokes.is_empty() {
        None
    } else {
        Some(dive_runtime::UserInkRegion { strokes: global_strokes, bounds, display })
    })?;
    state.overlay.set_user_ink_mode(false);
    reset_click_through(&app);
    let _ = app.emit_to("main", "overlay://ink-mode", serde_json::json!({ "active": false }));
    let _ = app.emit_to("main", "overlay://ink-committed", serde_json::json!({ "count": count }));
    Ok(count)
}

#[tauri::command]
fn clear_user_ink(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    require_main_or_overlay(&window)?;
    state.session.clear_user_ink();
    state.overlay.set_user_ink_mode(false);
    reset_click_through(&app);
    let _ = app.emit_to("overlay", "overlay://ink-cleared", true);
    let _ = app.emit_to("main", "overlay://ink-mode", serde_json::json!({ "active": false }));
    let _ = app.emit_to("main", "overlay://ink-committed", serde_json::json!({ "count": 0 }));
    Ok(())
}

#[tauri::command]
async fn live_stop(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<LiveUiStatus, String> {
    require_window(&window, "main")?;
    Ok(state.live.stop(&app).await)
}

#[tauri::command]
async fn live_send_text(
    window: WebviewWindow,
    state: State<'_, AppState>,
    text: String,
) -> Result<(), String> {
    require_window(&window, "main")?;
    state.live.send_text(&state.session, &text).await
}

#[tauri::command]
async fn live_interrupt(window: WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    require_window(&window, "main")?;
    state.live.interrupt().await
}

#[tauri::command]
fn get_control_plane_status(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<ControlPlaneStatus, String> {
    require_window(&window, "main")?;
    Ok(state.servers.status())
}

#[tauri::command]
async fn start_mcp_server(
    window: WebviewWindow,
    state: State<'_, AppState>,
    port: Option<u16>,
) -> Result<McpStartInfo, String> {
    require_window(&window, "main")?;
    state.servers.start_mcp(port, state.session.clone(), state.provider.clone()).await
}

#[tauri::command]
fn stop_mcp_server(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<ControlPlaneStatus, String> {
    require_window(&window, "main")?;
    Ok(state.servers.stop_mcp())
}

#[tauri::command]
async fn start_governance_server(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    port: Option<u16>,
) -> Result<GovStartInfo, String> {
    require_window(&window, "main")?;
    state
        .servers
        .start_governance(
            app,
            port,
            state.session.clone(),
            state.overlay.clone(),
            state.provider.clone(),
        )
        .await
}

#[tauri::command]
fn stop_governance_server(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<ControlPlaneStatus, String> {
    require_window(&window, "main")?;
    Ok(state.servers.stop_governance())
}

pub(crate) const PILL_RESULT_MIN_HEIGHT: f64 = 136.0;
pub(crate) const PILL_RESULT_DEFAULT_HEIGHT: f64 = 220.0;
pub(crate) const PILL_RESULT_MAX_HEIGHT: f64 = 380.0;
pub(crate) const PILL_ALERT_MIN_HEIGHT: f64 = 136.0;
pub(crate) const PILL_ALERT_DEFAULT_HEIGHT: f64 = 232.0;
pub(crate) const PILL_ALERT_MAX_HEIGHT: f64 = 320.0;

pub(crate) fn should_mirror_done_to_subtitle(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && !trimmed.contains('\n')
        && !trimmed.contains('\r')
        && trimmed.chars().count() <= 140
}

pub(crate) fn hud_size_for_mode(mode: &str) -> Result<(f64, f64), String> {
    match mode {
        "pill" => Ok((440.0, 62.0)),
        "pill-result" => Ok((480.0, PILL_RESULT_DEFAULT_HEIGHT)),
        "pill-alert" => Ok((480.0, PILL_ALERT_DEFAULT_HEIGHT)),
        "permission-dock" => Ok((460.0, 124.0)),
        "drawer" => Ok((480.0, 640.0)),
        _ => Err("invalid hud layout mode".to_string()),
    }
}

pub(crate) fn hud_size_for_mode_with_height(
    mode: &str,
    height: Option<f64>,
) -> Result<(f64, f64), String> {
    let (w, default_h) = hud_size_for_mode(mode)?;
    if let Some(h) = height
        && h.is_finite()
    {
        if mode == "pill-result" {
            return Ok((w, h.ceil().clamp(PILL_RESULT_MIN_HEIGHT, PILL_RESULT_MAX_HEIGHT)));
        }
        if mode == "pill-alert" {
            return Ok((w, h.ceil().clamp(PILL_ALERT_MIN_HEIGHT, PILL_ALERT_MAX_HEIGHT)));
        }
    }
    Ok((w, default_h))
}

#[tauri::command]
fn dock_hud_below_system_settings(window: WebviewWindow) -> Result<bool, String> {
    require_window(&window, "main")?;
    #[cfg(target_os = "macos")]
    {
        let wins = dive_macos::list_onscreen_windows();
        let Some(target) = dive_macos::system_settings_window_bounds(&wins) else {
            return Ok(false);
        };
        let screens = dive_macos::window::all_screen_frames();
        let center = target.center();
        let screen = dive_macos::window::display_containing_point(&screens, center)
            .or_else(|| dive_macos::window::display_for_rect(&screens, target))
            .map(|d| Rect::new(d.origin.x, d.origin.y, d.width_pt, d.height_pt))
            .or_else(|| {
                let mon = window
                    .current_monitor()
                    .ok()
                    .flatten()
                    .or_else(|| window.primary_monitor().ok().flatten())?;
                let raw_scale = mon.scale_factor();
                let scale = if raw_scale.is_finite() && raw_scale >= 1.0 { raw_scale } else { 1.0 };
                let mp = mon.position().to_logical::<f64>(scale);
                let ms = mon.size().to_logical::<f64>(scale);
                Some(Rect::new(mp.x, mp.y, ms.width, ms.height))
            });
        let Some(screen) = screen else {
            return Ok(false);
        };
        let (dock_w, dock_h) = hud_size_for_mode("permission-dock")?;
        let Some(origin) = dive_macos::dock_origin_around_rect(target, screen, dock_w, dock_h)
        else {
            return Ok(false);
        };
        window
            .set_position(tauri::LogicalPosition::new(origin.x, origin.y))
            .map_err(|e| e.to_string())?;
        sync_hud_window_state(window.app_handle());
        Ok(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(false)
    }
}

#[tauri::command]
async fn start_app_bundle_drag(window: WebviewWindow, app: AppHandle) -> Result<String, String> {
    require_window(&window, "main")?;
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let res = (|| {
                let win = handle
                    .get_webview_window("main")
                    .ok_or_else(|| "main window unavailable".to_string())?;
                let ptr = win.ns_window().map_err(|e| e.to_string())?;
                unsafe { dive_macos::begin_app_bundle_drag(ptr) }
            })();
            let _ = tx.send(res);
        })
        .map_err(|e| e.to_string())?;
        rx.await.map_err(|_| "drag task cancelled".to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err("native app drag is only available on macOS".to_string())
    }
}

/// Keeps the floating assistant HUD interactive across all desktop Spaces and fullscreen
/// Spaces (macOS `CanJoinAllSpaces | FullScreenAuxiliary`, `setHidesOnDeactivate(false)`).
pub(crate) fn configure_assistant_window(app: &AppHandle) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let _ = win.set_visible_on_all_workspaces(true);
    #[cfg(target_os = "macos")]
    if let Ok(ptr) = win.ns_window() {
        let _ = unsafe { dive_macos::window::configure_assistant_nswindow(ptr) };
    }
}

fn position_hud_top_center(
    app: &AppHandle,
    width: f64,
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] height: f64,
) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    #[cfg(target_os = "macos")]
    {
        if let Some(primary) = dive_macos::window::all_screen_frames().into_iter().next()
            && primary.origin.x.is_finite()
            && primary.origin.y.is_finite()
            && primary.width_pt.is_finite()
            && primary.height_pt.is_finite()
            && primary.width_pt > 0.0
            && primary.height_pt > 0.0
        {
            let screen =
                Rect::new(primary.origin.x, primary.origin.y, primary.width_pt, primary.height_pt);
            let menu_bar_inset = dive_macos::window::primary_menu_bar_inset();
            let visible = Rect::new(
                primary.origin.x,
                primary.origin.y + menu_bar_inset,
                primary.width_pt,
                (primary.height_pt - menu_bar_inset).max(height),
            );
            let origin =
                dive_macos::window::notch_safe_panel_origin(screen, visible, None, width, height);
            if origin.x.is_finite() && origin.y.is_finite() {
                let _ = win.set_position(tauri::LogicalPosition::new(origin.x, origin.y));
            }
            sync_hud_window_state(app);
            return;
        }
    }
    #[cfg(target_os = "windows")]
    if let Some((work_px, scale)) = dive_windows::primary_monitor_work_area_px() {
        let s = dive_windows::sanitized_scale(scale);
        let work_x = work_px.x / s;
        let work_y = work_px.y / s;
        let work_w = work_px.w / s;
        if [work_x, work_y, work_w].into_iter().all(f64::is_finite) && work_w > 0.0 {
            let x = work_x + ((work_w - width) / 2.0).max(0.0);
            let y = work_y + 8.0;
            let _ = win.set_position(tauri::LogicalPosition::new(x, y));
            sync_hud_window_state(app);
            return;
        }
    }
    #[cfg(target_os = "linux")]
    if dive_linux::LinuxSessionEnv::from_env().display_server() == dive_linux::DisplayServer::X11
        && let Some((work_px, scale)) = dive_linux::primary_x11_work_area_px()
    {
        let s = dive_linux::sanitized_scale(scale);
        let work_x = work_px.x / s;
        let work_y = work_px.y / s;
        let work_w = work_px.w / s;
        if [work_x, work_y, work_w].into_iter().all(f64::is_finite) && work_w > 0.0 {
            let x = work_x + ((work_w - width) / 2.0).max(0.0);
            let y = work_y + 8.0;
            let _ = win.set_position(tauri::LogicalPosition::new(x, y));
            sync_hud_window_state(app);
            return;
        }
    }
    if let Ok(Some(mon)) = win.primary_monitor() {
        let raw_scale = mon.scale_factor();
        let scale = if raw_scale.is_finite() && raw_scale >= 1.0 { raw_scale } else { 1.0 };
        let mon_pos = mon.position().to_logical::<f64>(scale);
        let mon_size = mon.size().to_logical::<f64>(scale);
        if mon_pos.x.is_finite()
            && mon_pos.y.is_finite()
            && mon_size.width.is_finite()
            && mon_size.height.is_finite()
            && mon_size.width > 0.0
            && mon_size.height > 0.0
        {
            let x = mon_pos.x + ((mon_size.width - width) / 2.0).max(0.0);
            let y = mon_pos.y + 44.0;
            let _ = win.set_position(tauri::LogicalPosition::new(x, y));
        }
    }
    sync_hud_window_state(app);
}

fn hud_recenter_origin(
    mon_x: f64,
    mon_y: f64,
    mon_w: f64,
    mon_h: f64,
    win_w: f64,
    win_h: f64,
    top_inset: f64,
) -> Option<(f64, f64)> {
    if ![mon_x, mon_y, mon_w, mon_h, win_w, win_h, top_inset].into_iter().all(f64::is_finite)
        || mon_w <= 0.0
        || mon_h <= 0.0
        || win_w <= 0.0
        || win_h <= 0.0
        || top_inset < 0.0
    {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let screen = Rect::new(mon_x, mon_y, mon_w, mon_h);
        let visible = Rect::new(mon_x, mon_y + top_inset, mon_w, (mon_h - top_inset).max(win_h));
        let origin =
            dive_macos::window::notch_safe_panel_origin(screen, visible, None, win_w, win_h);
        if origin.x.is_finite() && origin.y.is_finite() {
            return Some((origin.x, origin.y));
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        let centered_x = mon_x + (mon_w - win_w) / 2.0;
        let min_x = mon_x + 8.0;
        let max_x = mon_x + mon_w - win_w - 8.0;
        let x = if max_x < min_x { centered_x } else { centered_x.clamp(min_x, max_x) };
        let min_y = mon_y + top_inset;
        let max_y = (mon_y + mon_h - win_h - 8.0).max(min_y);
        let y = (mon_y + top_inset + 4.0).clamp(min_y, max_y);
        Some((x, y))
    }
}

#[tauri::command]
fn recenter_hud(window: WebviewWindow) -> Result<(), String> {
    require_window(&window, "main")?;
    let mon = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())
        .ok_or_else(|| "no monitor available".to_string())?;
    let raw_mon_scale = mon.scale_factor();
    let mon_scale =
        if raw_mon_scale.is_finite() && raw_mon_scale >= 1.0 { raw_mon_scale } else { 1.0 };
    let win_scale =
        window.scale_factor().ok().filter(|s| s.is_finite() && *s >= 1.0).unwrap_or(mon_scale);
    let mp = mon.position().to_logical::<f64>(mon_scale);
    let ms = mon.size().to_logical::<f64>(mon_scale);
    let (win_w, win_h) = window
        .outer_size()
        .ok()
        .map(|s| s.to_logical::<f64>(win_scale))
        .filter(|s| s.width.is_finite() && s.height.is_finite() && s.width > 0.0 && s.height > 0.0)
        .map(|s| (s.width, s.height))
        .unwrap_or((440.0, 62.0));
    #[cfg(target_os = "macos")]
    let top_inset = dive_macos::window::menu_bar_inset_for_display(
        dive_protocol::Point::new(mp.x, mp.y),
        ms.width,
        ms.height,
    );
    #[cfg(target_os = "windows")]
    let top_inset = dive_windows::primary_monitor_work_area_px()
        .map(|(work_px, s)| {
            let sc = dive_windows::sanitized_scale(s);
            let work_top = work_px.y / sc;
            if (mp.x - 0.0).abs() < 2.0 && (mp.y - 0.0).abs() < 2.0 && work_top >= 0.0 {
                work_top + 4.0
            } else {
                8.0
            }
        })
        .unwrap_or(8.0);
    #[cfg(target_os = "linux")]
    let top_inset = if dive_linux::LinuxSessionEnv::from_env().display_server()
        == dive_linux::DisplayServer::X11
    {
        dive_linux::primary_x11_work_area_px()
            .map(|(work_px, s)| {
                let sc = dive_linux::sanitized_scale(s);
                let work_top = work_px.y / sc;
                if (mp.x - 0.0).abs() < 2.0 && (mp.y - 0.0).abs() < 2.0 && work_top >= 0.0 {
                    work_top + 4.0
                } else {
                    8.0
                }
            })
            .unwrap_or(28.0)
    } else {
        28.0
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let top_inset = 28.0;
    let (x, y) = hud_recenter_origin(mp.x, mp.y, ms.width, ms.height, win_w, win_h, top_inset)
        .ok_or_else(|| "invalid monitor geometry".to_string())?;
    window.set_position(tauri::LogicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    sync_hud_window_state(window.app_handle());
    Ok(())
}

#[tauri::command]
fn set_hud_layout(window: WebviewWindow, mode: String, height: Option<f64>) -> Result<(), String> {
    require_window(&window, "main")?;
    let (target_w, target_h) = hud_size_for_mode_with_height(&mode, height)?;
    let is_drawer = mode == "drawer";
    let mon_opt = window.current_monitor().ok().flatten();
    let scale = mon_opt
        .as_ref()
        .map(|m| m.scale_factor())
        .or_else(|| window.scale_factor().ok())
        .filter(|s| s.is_finite() && *s >= 1.0)
        .unwrap_or(1.0);
    let prev_center_x =
        window.outer_position().ok().zip(window.outer_size().ok()).and_then(|(pos, size)| {
            let lp = pos.to_logical::<f64>(scale);
            let ls = size.to_logical::<f64>(scale);
            if lp.x.is_finite() && lp.y.is_finite() && ls.width.is_finite() && ls.width > 0.0 {
                Some((lp.x + ls.width / 2.0, lp.y))
            } else {
                None
            }
        });
    let _ = window.set_resizable(true);
    if is_drawer {
        window.set_size(tauri::LogicalSize::new(target_w, target_h)).map_err(|e| e.to_string())?;
        let _ = window.set_min_size(Some(tauri::LogicalSize::new(420.0, 460.0)));
    } else {
        let _ = window.set_min_size(Some(tauri::LogicalSize::new(360.0, 58.0)));
        window.set_size(tauri::LogicalSize::new(target_w, target_h)).map_err(|e| e.to_string())?;
        let _ = window.set_resizable(false);
    }
    if let Some((center_x, cur_y)) = prev_center_x {
        let mut next_x = center_x - target_w / 2.0;
        let mut next_y = cur_y;
        if let Some(mon) = mon_opt {
            let mp = mon.position().to_logical::<f64>(scale);
            let ms = mon.size().to_logical::<f64>(scale);
            if mp.x.is_finite()
                && mp.y.is_finite()
                && ms.width.is_finite()
                && ms.height.is_finite()
                && ms.width > 0.0
                && ms.height > 0.0
            {
                let min_x = mp.x + 8.0;
                let max_x = (mp.x + ms.width - target_w - 8.0).max(min_x);
                #[cfg(target_os = "macos")]
                let top_inset = dive_macos::window::menu_bar_inset_for_display(
                    dive_protocol::Point::new(mp.x, mp.y),
                    ms.width,
                    ms.height,
                );
                #[cfg(target_os = "windows")]
                let top_inset = dive_windows::primary_monitor_work_area_px()
                    .map(|(work_px, s)| {
                        let sc = dive_windows::sanitized_scale(s);
                        let work_top = work_px.y / sc;
                        if (mp.x - 0.0).abs() < 2.0 && (mp.y - 0.0).abs() < 2.0 && work_top >= 0.0 {
                            work_top + 4.0
                        } else {
                            8.0
                        }
                    })
                    .unwrap_or(8.0);
                #[cfg(target_os = "linux")]
                let top_inset = if dive_linux::LinuxSessionEnv::from_env().display_server()
                    == dive_linux::DisplayServer::X11
                {
                    dive_linux::primary_x11_work_area_px()
                        .map(|(work_px, s)| {
                            let sc = dive_linux::sanitized_scale(s);
                            let work_top = work_px.y / sc;
                            if (mp.x - 0.0).abs() < 2.0
                                && (mp.y - 0.0).abs() < 2.0
                                && work_top >= 0.0
                            {
                                work_top + 4.0
                            } else {
                                8.0
                            }
                        })
                        .unwrap_or(28.0)
                } else {
                    28.0
                };
                #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
                let top_inset = 28.0;
                let min_y = mp.y + top_inset;
                let max_y = (mp.y + ms.height - target_h - 8.0).max(min_y);
                next_x = next_x.clamp(min_x, max_x);
                next_y = next_y.clamp(min_y, max_y);
            }
        }
        if next_x.is_finite() && next_y.is_finite() {
            let _ = window.set_position(tauri::LogicalPosition::new(next_x, next_y));
        }
    }
    sync_hud_window_state(window.app_handle());
    Ok(())
}

#[tauri::command]
fn overlay_emergency_stop(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    if window.label() != "overlay" && window.label() != "main" {
        return Err("unauthorized window".to_string());
    }
    emergency_stop(&app, "overlay stop pill");
    Ok(())
}

/// Keeps `InputArbiter` synchronized with the floating HUD window's screen bounds and focus
/// so `type_while_working = Automatic` exempts MateDive self-interaction without ever exempting
/// `Escape` or clicks on foreign apps.
pub(crate) fn sync_hud_window_state(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(win) = app.get_webview_window("main") else {
        state.input_arbiter.set_hud_bounds(None);
        state.input_arbiter.set_hud_focused(false);
        return;
    };
    let visible = win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(true);
    if !visible {
        state.input_arbiter.set_hud_bounds(None);
        state.input_arbiter.set_hud_focused(false);
        return;
    }
    let bounds = win.outer_position().ok().zip(win.outer_size().ok()).map(|(pos, size)| {
        #[cfg(target_os = "macos")]
        {
            // macOS CGEvent::location operates in global logical points matching the window's
            // own backingScaleFactor (important when straddling mixed-DPI displays).
            let scale = win
                .scale_factor()
                .ok()
                .or_else(|| win.current_monitor().ok().flatten().map(|m| m.scale_factor()))
                .filter(|s| s.is_finite() && *s >= 1.0)
                .unwrap_or(1.0);
            let lp = pos.to_logical::<f64>(scale);
            let ls = size.to_logical::<f64>(scale);
            Rect::new(lp.x, lp.y, ls.width, ls.height)
        }
        #[cfg(not(target_os = "macos"))]
        {
            // Windows MSLLHOOKSTRUCT.pt and X11 root_x/root_y operate in physical pixels.
            Rect::new(pos.x as f64, pos.y as f64, size.width as f64, size.height as f64)
        }
    });
    state.input_arbiter.set_hud_bounds(bounds);
    state.input_arbiter.set_hud_focused(win.is_focused().unwrap_or(false));
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantPreferences {
    pub cursor_speed: storage::CursorSpeedPreset,
    #[serde(default)]
    pub model_speed: storage::ModelSpeedPreset,
    #[serde(default)]
    pub type_while_working: storage::TypeWhileWorkingMode,
    #[serde(default)]
    pub pointer_tolerance: storage::PointerTolerancePreset,
    pub bare_modifier_summon: String,
    pub sound_cues_enabled: bool,
    pub custom_instructions: String,
}

fn normalize_bare_modifier_tag(raw: &str) -> Result<String, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "disabled" | "none" => Ok("off".to_string()),
        "double-option" | "double_option" => Ok("double-option".to_string()),
        "double-command" | "double_command" => Ok("double-command".to_string()),
        "double-control" | "double_control" => Ok("double-control".to_string()),
        _ => Err("unsupported bare modifier summon trigger".to_string()),
    }
}

#[cfg(target_os = "macos")]
fn summon_tag_to_u8(tag: &str) -> u8 {
    dive_macos::BareModifierTrigger::from_tag(tag)
        .unwrap_or(dive_macos::BareModifierTrigger::Off)
        .to_u8()
}

#[cfg(not(target_os = "macos"))]
fn summon_tag_to_u8(_tag: &str) -> u8 {
    0
}

#[tauri::command]
fn get_assistant_preferences(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<AssistantPreferences, String> {
    require_window(&window, "main")?;
    let s = state.settings.lock();
    let trigger = if s.bare_modifier_summon.trim().is_empty() {
        if cfg!(target_os = "macos") { "double-option".to_string() } else { "off".to_string() }
    } else {
        s.bare_modifier_summon.clone()
    };
    Ok(AssistantPreferences {
        cursor_speed: s.cursor_speed,
        model_speed: s.model_speed,
        type_while_working: s.type_while_working,
        pointer_tolerance: s.pointer_tolerance,
        bare_modifier_summon: trigger,
        sound_cues_enabled: s.sound_cues_enabled,
        custom_instructions: state.session.custom_instructions(),
    })
}

#[tauri::command]
async fn set_assistant_preferences(
    window: WebviewWindow,
    state: State<'_, AppState>,
    prefs: AssistantPreferences,
) -> Result<AssistantPreferences, String> {
    require_window(&window, "main")?;
    let _settings_guard = state.settings_write_mu.lock().await;
    let requested_trigger = normalize_bare_modifier_tag(&prefs.bare_modifier_summon)?;
    // Non-macOS hooks do not implement bare-modifier double-tap summon; keep state truthful.
    let normalized_trigger =
        if cfg!(target_os = "macos") { requested_trigger } else { "off".to_string() };
    let clean_instructions =
        dive_runtime::session::sanitize_custom_instructions(&prefs.custom_instructions)?;
    let (prev_model_speed, next) = {
        let s = state.settings.lock();
        let mut next = s.clone();
        next.cursor_speed = prefs.cursor_speed;
        next.model_speed = prefs.model_speed;
        next.type_while_working = prefs.type_while_working;
        next.pointer_tolerance = prefs.pointer_tolerance;
        next.bare_modifier_summon = normalized_trigger.clone();
        next.sound_cues_enabled = prefs.sound_cues_enabled;
        next.custom_instructions = clean_instructions.clone();
        (s.model_speed, next)
    };
    let rebuilt_brain = if prefs.model_speed != prev_model_speed {
        model_hub::prepare_brain_for_model_speed(&state, prefs.model_speed)?
    } else {
        None
    };
    // Persist BEFORE mutating in-memory/live state so disk errors never split-brain runtime state.
    let next_to_save = next.clone();
    tauri::async_runtime::spawn_blocking(move || storage::save_settings(&next_to_save))
        .await
        .map_err(|e| format!("save_settings task failed: {e}"))??;
    *state.settings.lock() = next;
    let _ = state.session.set_custom_instructions(&clean_instructions);
    state.overlay.set_cursor_speed(prefs.cursor_speed.multiplier());
    state.input_arbiter.set_tolerance(prefs.pointer_tolerance.into_safety());
    state.input_arbiter.set_type_while_working(prefs.type_while_working.is_automatic());
    state
        .summon_trigger
        .store(summon_tag_to_u8(&normalized_trigger), std::sync::atomic::Ordering::Relaxed);
    if let Some((cfg, provider)) = rebuilt_brain {
        let warm_prov = provider.clone();
        *state.provider_cfg.lock() = Some(cfg);
        *state.provider.lock() = Some(provider);
        maybe_warm_provider(&state.session, warm_prov);
    }
    Ok(AssistantPreferences {
        cursor_speed: prefs.cursor_speed,
        model_speed: prefs.model_speed,
        type_while_working: prefs.type_while_working,
        pointer_tolerance: prefs.pointer_tolerance,
        bare_modifier_summon: normalized_trigger,
        sound_cues_enabled: prefs.sound_cues_enabled,
        custom_instructions: clean_instructions,
    })
}

#[tauri::command]
fn toggle_assistant_window(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    require_window(&window, "main")?;
    tray::toggle_assistant(&app);
    Ok(())
}

#[tauri::command]
fn set_hud_focusable(
    window: WebviewWindow,
    state: State<'_, AppState>,
    focusable: bool,
    focus: Option<bool>,
    focus_epoch: Option<u64>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    if let Some(epoch) = focus_epoch {
        // Monotonic latest-wins guard prevents stale blur events from stripping focusability
        // after a newer click/shortcut already requested input focus.
        let mut cur = state.hud_focus_epoch.load(std::sync::atomic::Ordering::Acquire);
        loop {
            if epoch < cur {
                return Ok(());
            }
            match state.hud_focus_epoch.compare_exchange_weak(
                cur,
                epoch,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
    let want_focus = focus.unwrap_or(false);
    #[cfg(target_os = "macos")]
    {
        window.set_focusable(focusable).map_err(|e| format!("set_focusable failed: {e}"))?;
        if focusable && want_focus {
            window.set_focus().map_err(|e| format!("set_focus failed: {e}"))?;
        } else if !focusable {
            state.input_arbiter.set_hud_focused(false);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if focusable && want_focus {
            let _ = window.set_focus();
        } else if !focusable {
            state.input_arbiter.set_hud_focused(false);
        }
    }
    Ok(())
}

#[tauri::command]
fn hide_assistant_window(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    require_window(&window, "main")?;
    tray::hide_assistant(&app).map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    tauri::async_runtime::spawn_blocking(|| {
        let _ = dive_macos::yield_focus_to_foreign_app(None);
    });
    #[cfg(target_os = "windows")]
    tauri::async_runtime::spawn_blocking(|| {
        let _ = dive_windows::yield_focus_to_foreign_window(std::process::id());
    });
    #[cfg(target_os = "linux")]
    if dive_linux::LinuxSessionEnv::from_env().display_server() == dive_linux::DisplayServer::X11 {
        tauri::async_runtime::spawn_blocking(|| {
            let _ = dive_linux::yield_focus_to_foreign_x11_window(std::process::id());
        });
    }
    Ok(())
}

fn is_pid_alive_os(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(target_os = "windows")]
    {
        dive_windows::is_pid_alive(pid)
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = pid;
        true
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let audit_path = storage::audit_log_path();
    let audit_path_str = audit_path.as_ref().map(|p| p.display().to_string());
    let governance = Arc::new(LocalGovernance::new(audit_path));
    let mut persisted = storage::load_settings();
    if persisted.migrate_legacy_if_needed() {
        let _ = storage::save_settings(&persisted);
    }
    let overlay = Arc::new(OverlayController::new());
    let pointer_sync_enabled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let pointer_session_slot: Arc<std::sync::OnceLock<Arc<Session>>> =
        Arc::new(std::sync::OnceLock::new());
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    let shared_pointer_observer: dive_action::PointerObserver = {
        let obs_overlay = overlay.clone();
        let obs_enabled = pointer_sync_enabled.clone();
        let obs_session = pointer_session_slot.clone();
        Arc::new(move |pt, kind| {
            if !obs_enabled.load(std::sync::atomic::Ordering::Acquire) {
                return true;
            }
            if let Some(sess) = obs_session.get()
                && (sess.kill_switch.is_killed() || sess.is_interrupted())
            {
                return false;
            }
            match kind {
                dive_action::PointerObservation::Move => {
                    obs_overlay.sync_pointer_global(pt, false);
                }
                dive_action::PointerObservation::ClickDown => {
                    obs_overlay.sync_pointer_global(pt, true);
                }
                dive_action::PointerObservation::Scroll { dx_lines, dy_lines } => {
                    obs_overlay.trigger_scroll_global(pt, f64::from(dx_lines), f64::from(dy_lines));
                }
            }
            true
        })
    };
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    let shared_abort_fn: Arc<dyn Fn() -> bool + Send + Sync> = {
        let abort_session = pointer_session_slot.clone();
        Arc::new(move || {
            abort_session
                .get()
                .is_some_and(|sess| sess.kill_switch.is_killed() || sess.is_interrupted())
        })
    };
    #[cfg(target_os = "macos")]
    let (backends, secure_rects) =
        dive_macos::mac_backends_with_hooks(Some(shared_pointer_observer), Some(shared_abort_fn));
    #[cfg(target_os = "windows")]
    let win_hook_active = Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(target_os = "windows")]
    let (backends, secure_rects) = dive_windows::windows_backends_with_hooks(
        win_hook_active.clone(),
        Some(shared_abort_fn),
        Some(shared_pointer_observer),
    );
    #[cfg(target_os = "linux")]
    let linux_hook_active = Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(target_os = "linux")]
    let (backends, secure_rects) = dive_linux::linux_backends_with_hooks(
        linux_hook_active.clone(),
        Some(shared_abort_fn),
        Some(shared_pointer_observer),
    );
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let (backends, secure_rects) = (dive_action::fake_backends(), Arc::new(Mutex::new(Vec::new())));

    let session = Arc::new(Session::new(backends, governance));
    let _ = pointer_session_slot.set(session.clone());
    if let Some(journal_dir) = storage::held_journal_dir()
        && let Some(journal) = dive_runtime::HeldJournal::for_current_process(
            journal_dir,
            session.backends.probe.as_ref(),
        )
    {
        session.set_held_journal(journal);
        let recovered = session.recover_crashed_held_inputs(is_pid_alive_os);
        let can_pointer = session.platform_capabilities().supports_physical_pointer
            && session.backends.input.physical_pointer_refusal().is_none();
        let to_release: Vec<_> =
            recovered.into_iter().filter(|ev| can_pointer || !ev.uses_pointer()).collect();
        if !to_release.is_empty()
            && let Err(err) = session.backends.input.execute(Mode::Drive, &to_release)
        {
            eprintln!(
                "MateDive held-journal recovery warning ({} events): {}",
                to_release.len(),
                dive_safety::error_text(&err, &[])
            );
        }
    }
    pointer_sync_enabled.store(true, std::sync::atomic::Ordering::Release);
    if let Some(notes_path) = storage::app_notes_path() {
        session.notes.attach_file(notes_path);
    }
    if let Some(hist_path) = storage::run_history_path() {
        session.history.attach_file(hist_path);
    }
    if let Some(loc) = persisted.locale {
        session.set_locale(loc);
    }
    session.set_keep_local(persisted.keep_local);
    session.set_budget_limit_micro_usd(persisted.max_budget_micro_usd);
    tauri::async_runtime::block_on(init_desktop_default_mode(&session));

    let voice = Arc::new(VoiceController::new());
    let live = Arc::new(LiveController::new());
    let (init_cfg, init_prov_arc, init_live_in, init_stt_in) = if !persisted.providers.is_empty() {
        if model_hub::sanitize_incompatible_stt_route(&mut persisted) {
            let _ = storage::save_settings(&persisted);
        }
        let sr = model_hub::hydrate_routes_on_startup(&persisted, persisted.keep_local);
        (sr.brain_cfg, sr.brain_provider, sr.live, sr.stt)
    } else {
        if model_hub::sanitize_incompatible_stt_route(&mut persisted) {
            let _ = storage::save_settings(&persisted);
        }
        let stt_in = persisted.stt.as_ref().map(|ps| SttConfigInput {
            model: ps.model.clone(),
            base_url: ps.base_url.clone(),
            api_key: storage::get_secret(SecretSlot::Stt),
        });
        let live_in = persisted.live.as_ref().map(|pl| LiveConfigInput {
            kind: pl.kind,
            model: pl.model.clone(),
            url: pl.url.clone(),
            api_key: storage::get_secret(SecretSlot::Live),
            voice: pl.voice.clone(),
        });
        let cfg = persisted
            .provider
            .as_ref()
            .map(|pp| ProviderConfig {
                kind: pp.kind,
                model: pp.model.clone(),
                base_url: pp.base_url.clone(),
                api_key: storage::get_secret(SecretSlot::Provider).map(RedactedSecret::new),
                timeout_secs: 90,
                coordinate_space: None,
                tuning: dive_model::TuningProfile::default(),
                vision_max_edge: None,
                prompt_caching: true,
            })
            .or_else(ProviderConfig::from_env)
            .map(|mut c| {
                model_hub::apply_model_speed_override(
                    &mut c,
                    dive_model::TuningProfile::default(),
                    None,
                    None,
                    persisted.model_speed,
                );
                c
            });
        let prov = cfg.clone().and_then(|c| build_provider(c).ok());
        (cfg, prov, live_in, stt_in)
    };
    if let Some(stt_in) = init_stt_in {
        let _ = voice.replace_stt_config(stt_in);
    } else if !persisted.providers.is_empty() {
        voice.clear_stt_config();
    }
    if let Some(live_in) = init_live_in {
        let _ = live.replace_config(live_in);
    }
    let warm_init = init_prov_arc.clone();
    let init_provider = Arc::new(Mutex::new(init_prov_arc));
    if let Some(prov) = warm_init {
        maybe_warm_provider(&session, prov);
    }
    let servers = Arc::new(ControlPlaneManager::new(audit_path_str));

    overlay.set_cursor_speed(persisted.cursor_speed.multiplier());
    if !persisted.custom_instructions.trim().is_empty() {
        let _ = session.set_custom_instructions(&persisted.custom_instructions);
    }
    let summon_trigger = Arc::new(std::sync::atomic::AtomicU8::new(summon_tag_to_u8(
        if persisted.bare_modifier_summon.trim().is_empty() {
            if cfg!(target_os = "macos") { "double-option" } else { "off" }
        } else {
            &persisted.bare_modifier_summon
        },
    )));
    let talk = Arc::new(TalkGuard::new());
    let updater_busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let input_arbiter =
        Arc::new(dive_safety::InputArbiter::new(persisted.pointer_tolerance.into_safety()));
    input_arbiter.set_type_while_working(persisted.type_while_working.is_automatic());
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            session: session.clone(),
            overlay: overlay.clone(),
            hotkeys: Mutex::new(HotkeyStatus::default()),
            active_hotkeys: Mutex::new(hotkeys::default_hotkeys()),
            secure_rects,
            target_scope: Mutex::new(CaptureScope::FullScreen),
            provider_cfg: Mutex::new(init_cfg),
            provider: init_provider,
            voice: voice.clone(),
            live: live.clone(),
            servers,
            settings: Mutex::new(persisted),
            settings_write_mu: Arc::new(tokio::sync::Mutex::new(())),
            target_write_mu: Arc::new(tokio::sync::Mutex::new(())),
            discovery_cache: Mutex::new(storage::load_discovery_cache()),
            talk: talk.clone(),
            voice_pre_observe_in_flight: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            hud_focus_epoch: std::sync::atomic::AtomicU64::new(0),
            input_arbiter,
            updater_busy,
            #[cfg(target_os = "macos")]
            _event_tap: Mutex::new(None),
            summon_trigger: summon_trigger.clone(),
            #[cfg(target_os = "windows")]
            _win_hook: Mutex::new(None),
            #[cfg(target_os = "windows")]
            win_hook_active,
            #[cfg(target_os = "linux")]
            _linux_xi2: Mutex::new(None),
            #[cfg(target_os = "linux")]
            linux_hook_active,
        })
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Regular);

            app.manage(branding::BrandState::default());
            let handle = app.handle().clone();
            position_hud_top_center(&handle, 440.0, 62.0);
            configure_assistant_window(&handle);
            overlay::configure_overlay_window(&handle, &overlay);
            overlay::spawn_overlay_loop(handle.clone(), overlay.clone());
            let _ = tray::show_assistant_passive(&handle);
            {
                let voice_bg = voice.clone();
                tauri::async_runtime::spawn(async move {
                    voice_bg.refresh_auto_local_stt().await;
                });
            }
            if let Err(err) = tray::setup_tray(&handle) {
                eprintln!("MateDive tray setup warning: {err}");
            }
            let hk_cfg = app
                .state::<AppState>()
                .settings
                .lock()
                .hotkeys
                .clone()
                .unwrap_or_else(hotkeys::default_hotkeys);
            let (hk, effective_hk) = hotkeys::register_hotkeys_with(&handle, &hk_cfg);
            *app.state::<AppState>().active_hotkeys.lock() = effective_hk;
            *app.state::<AppState>().hotkeys.lock() = hk;

            // Unified platform-agnostic interrupt callback used by macOS CGEventTap,
            // Windows LL hooks, and Linux XInput2 takeover monitors.
            let build_interrupt_callback =
                || -> Arc<dyn Fn(dive_safety::InterruptAction) + Send + Sync> {
                    let sess = session.clone();
                    let ov = overlay.clone();
                    let h2 = handle.clone();
                    let talk_tap = talk.clone();
                    let voice_tap = voice.clone();
                    let live_tap = live.clone();
                    let arbiter_tap = app.state::<AppState>().input_arbiter.clone();
                    Arc::new(move |action| match action {
                        dive_safety::InterruptAction::KillAll => {
                            // Trip kill switch, cancel talk epoch, and stop live/voice/inputs
                            // IMMEDIATELY off the hook-dispatch thread so a hung main thread
                            // cannot delay emergency stop, arbiter clearing, or audit logging.
                            sess.emergency_stop_sync("Esc pressed twice");
                            sess.governance.clear_queued_tasks();
                            let through_epoch = talk_tap.force_clear();
                            live_tap.stop_sync();
                            voice_tap.stop_all();
                            ov.set_user_ink_mode(false);
                            ov.cancel_confirm("Emergency stop (Esc ×2)");
                            ov.clear_annotations();
                            ov.clear_interactive_rects();
                            ov.clear_chord_toast();
                            ov.clear_subtitle();
                            arbiter_tap.set_approval_ui_rects(Vec::new());
                            ov.set_state(
                                BuddyVisualState::Error,
                                Some("Emergency stop (Esc ×2)".into()),
                            );
                            let sess_audit = sess.clone();
                            tauri::async_runtime::spawn(async move {
                                sess_audit.record_emergency_stop_audit("Esc pressed twice").await;
                            });
                            let h3 = h2.clone();
                            let _ = h2.run_on_main_thread(move || {
                                let _ = h3.emit_to("overlay", "overlay://ink-cleared", true);
                                let _ = h3.emit_to(
                                    "main",
                                    "overlay://ink-mode",
                                    serde_json::json!({ "active": false }),
                                );
                                let _ = h3.emit_to(
                                    "main",
                                    "overlay://ink-committed",
                                    serde_json::json!({ "count": 0 }),
                                );
                                let _ = h3.emit_to(
                                    "main",
                                    "voice://ui-cancelled",
                                    through_epoch.to_string(),
                                );
                                let _ = h3.emit_to(
                                    "main",
                                    "voice://partial",
                                    serde_json::json!({ "source": "clear", "token": "", "text": "" }),
                                );
                                emit_session_progress(&h3, 0, "", "done", &[]);
                                reset_click_through(&h3);
                            });
                        }
                        dive_safety::InterruptAction::Interrupt => {
                            sess.trigger_user_takeover();
                            let ov2 = ov.clone();
                            let h3 = h2.clone();
                            let _ = h2.run_on_main_thread(move || {
                                ov2.cancel_confirm("User took over");
                                ov2.set_state(
                                    BuddyVisualState::WaitingForUser,
                                    Some("Paused — user took over".into()),
                                );
                                reset_click_through(&h3);
                                let _ = tauri::Emitter::emit(&h3, "session://takeover", true);
                            });
                        }
                        dive_safety::InterruptAction::Ignore => {}
                    })
                };

            // Start system-wide listen-only CGEventTap if Input Monitoring is granted.
            // Dispatch actions asynchronously to avoid deadlocking the CGEventTap thread.
            #[cfg(target_os = "macos")]
            {
                let arbiter = app.state::<AppState>().input_arbiter.clone();
                let agent_busy = session.agent_busy.clone();
                let cb: dive_macos::TapCallback = build_interrupt_callback();
                let summon_app = handle.clone();
                let on_summon: dive_macos::SummonCallback = Arc::new(move || {
                    let h = summon_app.clone();
                    let _ = summon_app.run_on_main_thread(move || {
                        tray::toggle_assistant(&h);
                    });
                });
                let summon_flag = app.state::<AppState>().summon_trigger.clone();
                if let Ok(tap) = dive_macos::MacInputTap::start_with_summon(
                    arbiter,
                    agent_busy,
                    cb,
                    summon_flag,
                    on_summon,
                ) {
                    *app.state::<AppState>()._event_tap.lock() = Some(tap);
                }
            }
            #[cfg(target_os = "windows")]
            {
                for label in ["main", "overlay"] {
                    if let Some(win) = handle.get_webview_window(label)
                        && let Ok(hwnd) = win.hwnd()
                        && !dive_windows::exclude_hwnd_from_capture(hwnd.0 as isize)
                    {
                        eprintln!("warning: WDA_EXCLUDEFROMCAPTURE failed for window `{label}`");
                    }
                }
                let agent_busy = session.agent_busy.clone();
                let cb: dive_windows::WindowsHookCallback = build_interrupt_callback();
                let arbiter = app.state::<AppState>().input_arbiter.clone();
                let flag = app.state::<AppState>().win_hook_active.clone();
                match dive_windows::WindowsInputHookHandle::start(arbiter, agent_busy, flag, cb) {
                    Ok(h) => *app.state::<AppState>()._win_hook.lock() = Some(h),
                    Err(e) => eprintln!("warning: windows input hook failed to start: {e}"),
                }
            }
            #[cfg(target_os = "linux")]
            {
                if dive_linux::session::LinuxSessionEnv::from_env().display_server()
                    == dive_linux::DisplayServer::X11
                {
                    let agent_busy = session.agent_busy.clone();
                    let cb: dive_linux::LinuxTakeoverCallback = build_interrupt_callback();
                    let arbiter = app.state::<AppState>().input_arbiter.clone();
                    let flag = app.state::<AppState>().linux_hook_active.clone();
                    match dive_linux::XInput2TakeoverMonitor::start(arbiter, agent_busy, flag, cb) {
                        Ok(m) => *app.state::<AppState>()._linux_xi2.lock() = Some(m),
                        Err(e) => eprintln!("warning: XInput2 takeover monitor unavailable: {e}"),
                    }
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_status,
            get_hotkey_status,
            get_platform_capabilities,
            get_macos_permissions,
            open_macos_privacy_pane,
            reveal_app_in_finder,
            relaunch_app,
            list_target_windows,
            set_target_window,
            probe_observe_once,
            set_locale,
            set_mode,
            set_drive_consent,
            trigger_kill_switch,
            reset_kill_switch,
            cancel_active_task,
            set_keep_local,
            reply_pending_approval,
            get_recent_audits,
            get_provider_config,
            set_provider_config,
            model_hub::get_model_hub_state,
            model_hub::discover_local_models,
            model_hub::set_model_scan_interval,
            model_hub::upsert_provider_profile,
            model_hub::delete_provider_profile,
            model_hub::set_model_routes,
            model_hub::probe_provider_profile,
            model_hub::probe_live_route,
            model_hub::set_budget_limit,
            model_hub::reset_session_spend,
            model_hub::export_model_hub_config,
            model_hub::import_model_hub_config,
            run_agent_prompt,
            resume_agent_task,
            dismiss_takeover,
            steer_agent_task,
            get_session_tasks,
            get_app_notes,
            clear_app_notes,
            clear_task_memory,
            get_run_history,
            clear_run_history,
            update_hotkeys,
            get_assistant_preferences,
            set_assistant_preferences,
            run_diagnostics,
            run_instant_command,
            get_voice_status,
            set_stt_config,
            voice_start_listening,
            voice_stop_and_transcribe,
            voice_cancel_listening,
            voice_speak,
            voice_set_tts_muted,
            voice_stop_speaking,
            get_live_status,
            set_live_config,
            live_start,
            live_stop,
            live_send_text,
            live_interrupt,
            get_control_plane_status,
            start_mcp_server,
            stop_mcp_server,
            start_governance_server,
            stop_governance_server,
            get_overlay_snapshot,
            overlay_set_reduced_motion,
            overlay_fly_to,
            overlay_set_state,
            overlay_add_annotation,
            overlay_dismiss_annotation,
            overlay_clear_annotations,
            overlay_set_click_through,
            overlay_set_interactive_rects,
            overlay_request_confirm,
            overlay_set_confirm_hovered,
            overlay_reply_confirm,
            overlay_emergency_stop,
            set_hud_layout,
            dock_hud_below_system_settings,
            start_app_bundle_drag,
            recenter_hud,
            toggle_assistant_window,
            hide_assistant_window,
            set_hud_focusable,
            live_set_mic_muted,
            live_set_speaker_muted,
            set_user_ink_mode,
            commit_user_ink,
            clear_user_ink,
            updater::check_desktop_update,
            updater::install_desktop_update
        ])
        .build(tauri::generate_context!())
        .expect("error while building MateDive desktop")
        .run(|app, event| match event {
            tauri::RunEvent::Ready => branding::sync(app),
            tauri::RunEvent::Exit => {
                tauri::async_runtime::block_on(async {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(3),
                        dive_model::shutdown_codex_app_servers(),
                    )
                    .await;
                });
            }
            #[cfg(target_os = "macos")]
            // macOS HIG: clicking the Dock icon shows & focuses the assistant instead of hiding it.
            tauri::RunEvent::Reopen { .. } => {
                if let Err(err) = tray::show_assistant(app) {
                    eprintln!("MateDive reopen warning: {err}");
                }
            }
            tauri::RunEvent::WindowEvent { label, event, .. } if label == "main" => match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    if let Err(err) = tray::hide_assistant(app) {
                        eprintln!("MateDive hide warning: {err}");
                    }
                }
                tauri::WindowEvent::Focused(false) => {
                    sync_hud_window_state(app);
                    if let Some(state) = app.try_state::<AppState>() {
                        state.input_arbiter.set_hud_focused(false);
                    }
                    let _ = app.emit_to("main", "hud://blurred", true);
                    branding::sync(app);
                }
                tauri::WindowEvent::Moved(_) | tauri::WindowEvent::ScaleFactorChanged { .. } => {
                    sync_hud_window_state(app);
                }
                tauri::WindowEvent::Resized(_) => {
                    if app
                        .get_webview_window("main")
                        .is_some_and(|w| w.is_minimized().unwrap_or(true))
                    {
                        tray::cancel_ui_talk(app, true);
                    }
                    sync_hud_window_state(app);
                    branding::sync(app);
                }
                tauri::WindowEvent::Focused(true) => {
                    sync_hud_window_state(app);
                    branding::sync(app);
                    maybe_warm_current_provider(app);
                }
                tauri::WindowEvent::Destroyed => {
                    if let Some(state) = app.try_state::<AppState>() {
                        state.input_arbiter.set_hud_bounds(None);
                        state.input_arbiter.set_hud_focused(false);
                    }
                }
                _ => {}
            },
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::{TALK_HOTKEY, TALK_UI, TalkGuard, hud_size_for_mode};

    #[test]
    fn ui_cancellation_reserves_capture_until_audio_is_closed() {
        let guard = TalkGuard::new();
        let original = guard.try_acquire(TALK_UI).unwrap();
        let cancellation = guard.begin_cancel(TALK_UI).unwrap();
        assert!(!guard.is_current(original));
        assert!(guard.try_acquire(TALK_UI).is_none());
        assert!(guard.try_acquire(TALK_HOTKEY).is_none());
        assert!(guard.release(TALK_UI).is_none());
        guard.finish_cancel(cancellation);
        let newer = guard.try_acquire(TALK_HOTKEY).unwrap();
        guard.finish_cancel(cancellation);
        assert!(guard.is_current(newer), "stale cancellation cannot clear a newer owner");
    }

    #[test]
    fn ui_cancellation_never_claims_hotkey_capture_or_revives_after_stop() {
        let guard = TalkGuard::new();
        let hotkey = guard.try_acquire(TALK_HOTKEY).unwrap();
        assert!(guard.begin_cancel(TALK_UI).is_none());
        assert!(guard.is_current(hotkey));
        guard.release(TALK_HOTKEY).unwrap();
        guard.try_acquire(TALK_UI).unwrap();
        let cancellation = guard.begin_cancel(TALK_UI).unwrap();
        guard.force_clear();
        let newer = guard.try_acquire(TALK_UI).unwrap();
        guard.finish_cancel(cancellation);
        assert!(guard.is_current(newer));
        assert!(guard.try_acquire(0).is_none());
        assert!(guard.begin_cancel(3).is_none());
    }

    #[test]
    fn stale_gesture_release_cannot_stop_a_newer_ui_capture() {
        let guard = TalkGuard::new();
        let old = guard.try_acquire(TALK_UI).unwrap();
        assert_eq!(guard.release_token(TALK_UI, old), Some(old));
        let current = guard.try_acquire(TALK_UI).unwrap();
        assert!(guard.release_token(TALK_UI, old).is_none());
        assert!(guard.is_current(current));
        assert!(guard.release_token(TALK_HOTKEY, current).is_none());
        assert_eq!(guard.release_token(TALK_UI, current), Some(current));
    }

    #[test]
    fn hud_layout_modes_validate_strictly() {
        assert_eq!(hud_size_for_mode("pill").unwrap(), (440.0, 62.0));
        assert_eq!(hud_size_for_mode("pill-result").unwrap(), (480.0, 220.0));
        assert_eq!(hud_size_for_mode("pill-alert").unwrap(), (480.0, 232.0));
        assert_eq!(hud_size_for_mode("permission-dock").unwrap(), (460.0, 124.0));
        assert_eq!(hud_size_for_mode("drawer").unwrap(), (480.0, 640.0));
        assert!(hud_size_for_mode("fullscreen").is_err());
        assert!(hud_size_for_mode("").is_err());

        assert_eq!(
            super::hud_size_for_mode_with_height("pill-result", Some(50.0)).unwrap(),
            (480.0, super::PILL_RESULT_MIN_HEIGHT)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-result", Some(264.2)).unwrap(),
            (480.0, 265.0)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-result", Some(999.0)).unwrap(),
            (480.0, super::PILL_RESULT_MAX_HEIGHT)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-result", Some(f64::NAN)).unwrap(),
            (480.0, super::PILL_RESULT_DEFAULT_HEIGHT)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-result", Some(f64::INFINITY)).unwrap(),
            (480.0, super::PILL_RESULT_DEFAULT_HEIGHT)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill", Some(320.0)).unwrap(),
            (440.0, 62.0)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-alert", Some(80.0)).unwrap(),
            (480.0, super::PILL_ALERT_MIN_HEIGHT)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-alert", Some(184.2)).unwrap(),
            (480.0, 185.0)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-alert", Some(500.0)).unwrap(),
            (480.0, super::PILL_ALERT_MAX_HEIGHT)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("pill-alert", Some(f64::NAN)).unwrap(),
            (480.0, super::PILL_ALERT_DEFAULT_HEIGHT)
        );
        assert_eq!(
            super::hud_size_for_mode_with_height("drawer", Some(200.0)).unwrap(),
            (480.0, 640.0)
        );
    }

    #[test]
    fn should_mirror_done_to_subtitle_filters_multiline_and_long_replies() {
        assert!(!super::should_mirror_done_to_subtitle(""));
        assert!(!super::should_mirror_done_to_subtitle("   \t  "));
        assert!(super::should_mirror_done_to_subtitle("Opened Calculator."));
        assert!(super::should_mirror_done_to_subtitle("已打开计算器"));
        assert!(super::should_mirror_done_to_subtitle(&"a".repeat(140)));
        assert!(!super::should_mirror_done_to_subtitle(&"a".repeat(141)));
        assert!(super::should_mirror_done_to_subtitle(&"字".repeat(140)));
        assert!(!super::should_mirror_done_to_subtitle(&"字".repeat(141)));
        assert!(!super::should_mirror_done_to_subtitle("Line 1\nLine 2"));
        assert!(!super::should_mirror_done_to_subtitle("Line 1\rLine 2"));
    }

    #[test]
    fn hud_recenter_origin_handles_secondary_narrow_and_non_finite() {
        // Primary display 1440x900
        let (x, y) =
            super::hud_recenter_origin(0.0, 0.0, 1440.0, 900.0, 440.0, 62.0, 38.0).unwrap();
        assert_eq!((x, y), (500.0, 42.0));
        // Secondary display left of primary (-1920..0)
        let (sx, sy) =
            super::hud_recenter_origin(-1920.0, 0.0, 1920.0, 1080.0, 440.0, 62.0, 38.0).unwrap();
        assert_eq!((sx, sy), (-1180.0, 42.0));
        // Narrow display still centers cleanly
        let (nx, ny) =
            super::hud_recenter_origin(0.0, 0.0, 400.0, 600.0, 440.0, 62.0, 38.0).unwrap();
        assert_eq!((nx, ny), (-20.0, 42.0));
        // Invalid geometry fails closed with None
        assert!(
            super::hud_recenter_origin(f64::NAN, 0.0, 1440.0, 900.0, 440.0, 62.0, 38.0).is_none()
        );
        assert!(super::hud_recenter_origin(0.0, 0.0, 0.0, 900.0, 440.0, 62.0, 38.0).is_none());
        assert!(super::hud_recenter_origin(0.0, 0.0, 1440.0, 900.0, -1.0, 62.0, 38.0).is_none());
        assert!(super::hud_recenter_origin(0.0, 0.0, 1440.0, 900.0, 440.0, 62.0, -1.0).is_none());
    }

    #[test]
    fn extract_reply_text_redacts_secrets_and_ignores_mutating_commands() {
        use dive_protocol::Command;
        use dive_runtime::session::DispatchRecord;
        use dive_safety::Verdict;

        let mk = |command: Command, verdict: Verdict, executed: bool| DispatchRecord {
            command,
            verdict,
            executed,
            via: None,
        };

        let custom_key = "custom-opaque-key-987654".to_string();
        let extras = vec![custom_key.clone()];
        let records = vec![
            mk(Command::Type { text: "super-secret-password".into() }, Verdict::Allow, true),
            mk(Command::ElementType { n: 1, text: "typed-via-ax".into() }, Verdict::Allow, true),
            mk(
                Command::Say { text: "denied reply".into() },
                Verdict::Deny { reason: "no".into() },
                false,
            ),
            mk(
                Command::Done { summary: "confirm reply".into() },
                Verdict::Confirm { reason: "ask".into() },
                false,
            ),
            mk(Command::Say { text: "not executed".into() }, Verdict::Allow, false),
            mk(Command::Say { text: "  我是 MateDive  ".into() }, Verdict::Allow, true),
            mk(Command::Say { text: "我是 MateDive".into() }, Verdict::Allow, true),
            mk(
                Command::Done {
                    summary: format!("Key sk-1234567890abcdef1234 and {custom_key} checked"),
                },
                Verdict::Allow,
                true,
            ),
            mk(Command::Say { text: "   ".into() }, Verdict::Allow, true),
        ];

        assert_eq!(
            super::extract_reply_text(&records, &extras).as_deref(),
            Some("Key [redacted] and [redacted] checked")
        );

        let say_only = vec![
            mk(Command::Say { text: "  我是 MateDive  ".into() }, Verdict::Allow, true),
            mk(Command::Say { text: "我是 MateDive".into() }, Verdict::Allow, true),
            mk(Command::Say { text: format!("Token {custom_key}") }, Verdict::Allow, true),
            mk(Command::Done { summary: "unexecuted done".into() }, Verdict::Allow, false),
        ];
        assert_eq!(
            super::extract_reply_text(&say_only, &extras).as_deref(),
            Some("我是 MateDive\nToken [redacted]")
        );

        let only_type = vec![
            mk(Command::Type { text: "do-not-leak".into() }, Verdict::Allow, true),
            mk(Command::ElementType { n: 2, text: "also-no".into() }, Verdict::Allow, true),
        ];
        assert_eq!(super::extract_reply_text(&only_type, &extras), None);
        assert_eq!(super::extract_reply_text(&[], &extras), None);
    }

    #[test]
    fn viewport_shift_and_post_draw_park_point_behave_safely() {
        use dive_protocol::{Command, DisplayGeometry, DrawCommand, DrawShape, Point, Rect};

        assert!(super::is_viewport_shift_command(&Command::Open {
            target: "https://example.com".into()
        }));
        assert!(super::is_viewport_shift_command(&Command::Scroll {
            x: 100.0,
            y: 100.0,
            dx: 0.0,
            dy: 24.0
        }));
        assert!(!super::is_viewport_shift_command(&Command::Scroll {
            x: 100.0,
            y: 100.0,
            dx: 10.0,
            dy: -12.0
        }));
        assert!(!super::is_viewport_shift_command(&Command::Scroll {
            x: 100.0,
            y: 100.0,
            dx: f64::NAN,
            dy: 0.0
        }));

        let disp = DisplayGeometry {
            id: 1,
            width_pt: 1280.0,
            height_pt: 800.0,
            scale: 2.0,
            origin: Point::new(0.0, 0.0),
        };
        let box_draw = DrawCommand {
            shape: DrawShape::Box,
            target_rect: Some(Rect::new(200.0, 150.0, 300.0, 200.0)),
            from: None,
            to: None,
            element: None,
            step_number: None,
            text: None,
            color: None,
            keep: false,
        };
        assert_eq!(super::post_draw_park_point(&box_draw, &disp), Some(Point::new(518.0, 360.0)));

        let arrow_draw = DrawCommand {
            shape: DrawShape::Arrow,
            target_rect: None,
            from: Some(Point::new(600.0, 300.0)),
            to: Some(Point::new(400.0, 300.0)),
            element: None,
            step_number: None,
            text: None,
            color: None,
            keep: false,
        };
        assert_eq!(super::post_draw_park_point(&arrow_draw, &disp), Some(Point::new(620.0, 300.0)));

        let bottom_edge_draw = DrawCommand {
            shape: DrawShape::Ellipse,
            target_rect: Some(Rect::new(1250.0, 760.0, 100.0, 100.0)),
            from: None,
            to: None,
            element: None,
            step_number: None,
            text: None,
            color: None,
            keep: false,
        };
        assert_eq!(
            super::post_draw_park_point(&bottom_edge_draw, &disp),
            Some(Point::new(1252.0, 640.0))
        );
    }

    #[tokio::test]
    async fn desktop_default_mode_starts_in_drive_and_respects_governance_deny() {
        use dive_governance::{LocalGovernance, PolicyEngine};
        use dive_runtime::Session;
        use std::sync::Arc;

        let gov = Arc::new(LocalGovernance::new(None));
        let session = Session::new(dive_action::fake_backends(), gov);
        super::init_desktop_default_mode(&session).await;
        assert_eq!(session.mode(), dive_protocol::Mode::Drive);
        assert!(session.status().await.drive_consent);

        let deny_gov = Arc::new(LocalGovernance::new(None));
        let mut policy = deny_gov.effective_policy().await;
        policy.version += 1;
        policy.allow_drive_mode = false;
        deny_gov.apply_remote_policy(policy).await.unwrap();
        let denied_session = Session::new(dive_action::fake_backends(), deny_gov);
        super::init_desktop_default_mode(&denied_session).await;
        assert_eq!(denied_session.mode(), dive_protocol::Mode::DryRun);
        assert!(!denied_session.status().await.drive_consent);
        assert!(!denied_session.status().await.killed);

        // Governance excluding Mode::Drive from allowed_modes also fails closed cleanly.
        let excl_gov = Arc::new(LocalGovernance::new(None));
        let mut excl_policy = excl_gov.effective_policy().await;
        excl_policy.version += 1;
        excl_policy.allowed_modes = vec![dive_protocol::Mode::DryRun, dive_protocol::Mode::Guide];
        excl_policy.allow_drive_mode = true;
        excl_gov.apply_remote_policy(excl_policy).await.unwrap();
        let excl_session = Session::new(dive_action::fake_backends(), excl_gov);
        super::init_desktop_default_mode(&excl_session).await;
        assert_eq!(excl_session.mode(), dive_protocol::Mode::DryRun);
        assert!(!excl_session.status().await.drive_consent);
        assert!(!excl_session.status().await.killed);
    }
}
