mod hotkeys;
mod overlay;
mod tray;

use dive_action::fake_backends;
use dive_governance::{AuditEvent, AuditSink, LocalGovernance};
use dive_overlay::{BuddyVisualState, ConfirmSnapshot};
use dive_protocol::{DrawCommand, DrawShape, Locale, Mode, Point, Rect};
use dive_runtime::{RuntimeStatus, Session, match_instant};
use hotkeys::HotkeyStatus;
use overlay::{OverlayController, OverlaySnapshot, reset_click_through};
use parking_lot::Mutex;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State, WebviewWindow};

pub struct AppState {
    pub session: Arc<Session>,
    pub overlay: Arc<OverlayController>,
    pub hotkeys: Mutex<HotkeyStatus>,
}

fn require_window(win: &WebviewWindow, expected: &str) -> Result<(), String> {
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
fn set_locale(
    window: WebviewWindow,
    state: State<'_, AppState>,
    locale: String,
) -> Result<Locale, String> {
    require_window(&window, "main")?;
    let parsed =
        Locale::normalize(&locale).ok_or_else(|| format!("unsupported locale: {locale}"))?;
    state.session.set_locale(parsed);
    Ok(parsed)
}

#[tauri::command]
async fn set_mode(
    window: WebviewWindow,
    state: State<'_, AppState>,
    mode: Mode,
) -> Result<Mode, String> {
    require_window(&window, "main")?;
    let next = state.session.set_mode(mode).await?;
    state.overlay.set_state(BuddyVisualState::Idle, Some(format!("Mode: {}", next.as_str())));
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
        state.overlay.cancel_confirm("Drive consent revoked");
        state.overlay.set_state(BuddyVisualState::Idle, Some("Drive consent revoked".into()));
        reset_click_through(&app);
    }
    Ok(())
}

#[tauri::command]
fn trigger_kill_switch(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    require_window(&window, "main")?;
    state.session.kill_switch.trigger("user emergency stop");
    state.overlay.cancel_confirm("Emergency stop");
    state.overlay.clear_annotations();
    state.overlay.set_state(BuddyVisualState::Error, Some("Emergency stop".into()));
    reset_click_through(&app);
    Ok(())
}

#[tauri::command]
fn reset_kill_switch(window: WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    require_window(&window, "main")?;
    state.session.kill_switch.reset();
    state.overlay.set_state(BuddyVisualState::Idle, Some("Ready".into()));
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
async fn run_instant_command(
    window: WebviewWindow,
    state: State<'_, AppState>,
    text: String,
) -> Result<String, String> {
    require_window(&window, "main")?;
    let cmd = match_instant(&text, state.session.platform, 640.0, 400.0).ok_or_else(|| {
        "not a recognized local instant command (LLM planner wires in R4)".to_string()
    })?;
    if let Some(pt) = cmd.target_point() {
        state.overlay.fly_to(pt, false);
    } else {
        state.overlay.set_state(BuddyVisualState::Working, None);
    }
    let rec = state.session.dispatch(cmd, Some("desktop-instant".to_string())).await;
    match &rec.verdict {
        dive_safety::Verdict::Allow => {
            state.overlay.set_state(BuddyVisualState::Done, Some(text));
        }
        dive_safety::Verdict::Confirm { reason } => {
            let _ = state.overlay.request_confirm(reason.clone(), 60);
        }
        dive_safety::Verdict::Deny { reason } => {
            state.overlay.set_state(BuddyVisualState::Error, Some(reason.clone()));
        }
    }
    Ok(format!("verdict={:?} executed={} via={:?}", rec.verdict, rec.executed, rec.via))
}

#[tauri::command]
fn get_overlay_snapshot(state: State<'_, AppState>) -> OverlaySnapshot {
    state.overlay.snapshot()
}

#[tauri::command]
fn overlay_set_reduced_motion(state: State<'_, AppState>, enabled: bool) {
    state.overlay.set_reduced_motion(enabled);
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

    let cap = if input.shape == DrawShape::Card { 512 } else { 280 };
    let text = input.text.map(|t| t.chars().take(cap).collect());
    let cmd = DrawCommand {
        shape: input.shape,
        target_rect,
        from,
        to,
        element: None,
        text,
        color: validate_color(input.color),
        keep: input.keep.unwrap_or(false),
    };
    state.overlay.add_annotation(cmd).map_err(|e| format!("{e:?}"))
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
    reset_click_through(&app);
    Ok(())
}

#[tauri::command]
fn overlay_set_click_through(
    window: WebviewWindow,
    app: AppHandle,
    ignore: bool,
) -> Result<(), String> {
    require_window(&window, "overlay")?;
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.set_ignore_cursor_events(ignore);
    }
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
fn overlay_reply_confirm(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    confirm_id: String,
    approved: bool,
) -> Result<bool, String> {
    // Only the overlay confirmation pill may reply; R3 will add OS trusted-event verification.
    require_window(&window, "overlay")?;
    let res = state.overlay.reply_confirm(&confirm_id, approved, false);
    reset_click_through(&app);
    res
}

#[tauri::command]
fn toggle_assistant_window(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    require_window(&window, "main")?;
    tray::toggle_assistant(&app);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let governance = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), governance));
    let overlay = Arc::new(OverlayController::new());

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState {
            session,
            overlay: overlay.clone(),
            hotkeys: Mutex::new(HotkeyStatus::default()),
        })
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let handle = app.handle().clone();
            overlay::configure_overlay_window(&handle);
            overlay::spawn_overlay_loop(handle.clone(), overlay.clone());
            if let Err(err) = tray::setup_tray(&handle) {
                eprintln!("MateDive tray setup warning: {err}");
            }
            let hk = hotkeys::register_hotkeys(&handle);
            *app.state::<AppState>().hotkeys.lock() = hk;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_status,
            get_hotkey_status,
            set_locale,
            set_mode,
            set_drive_consent,
            trigger_kill_switch,
            reset_kill_switch,
            get_recent_audits,
            run_instant_command,
            get_overlay_snapshot,
            overlay_set_reduced_motion,
            overlay_fly_to,
            overlay_set_state,
            overlay_add_annotation,
            overlay_dismiss_annotation,
            overlay_clear_annotations,
            overlay_set_click_through,
            overlay_request_confirm,
            overlay_set_confirm_hovered,
            overlay_reply_confirm,
            toggle_assistant_window
        ])
        .run(tauri::generate_context!())
        .expect("error while running MateDive desktop");
}
