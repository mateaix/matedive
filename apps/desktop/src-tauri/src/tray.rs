use crate::{AppState, TALK_UI, branding};
use dive_overlay::BuddyVisualState;
use dive_protocol::Mode;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

pub fn show_assistant(app: &AppHandle) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window("main") {
        crate::configure_assistant_window(app);
        #[cfg(target_os = "macos")]
        let _ = win.set_focusable(true);
        win.unminimize()?;
        win.show()?;
        win.set_focus()?;
        crate::sync_hud_window_state(app);
        branding::sync(app);
        crate::maybe_warm_current_provider(app);
    }
    Ok(())
}

/// Shows the assistant HUD without activating MateDive or stealing keyboard focus
/// from the user's current app (used on startup so passive pill buttons work non-activatingly).
pub fn show_assistant_passive(app: &AppHandle) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window("main") {
        crate::configure_assistant_window(app);
        win.unminimize()?;
        #[cfg(target_os = "macos")]
        {
            let _ = win.set_focusable(false);
            let win_clone = win.clone();
            let _ = app.run_on_main_thread(move || {
                if let Ok(ptr) = win_clone.ns_window() {
                    let _ =
                        unsafe { dive_macos::window::show_assistant_nswindow_nonactivating(ptr) };
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            win.show()?;
        }
        crate::sync_hud_window_state(app);
        branding::sync(app);
        crate::maybe_warm_current_provider(app);
    }
    Ok(())
}

/// Cancel only temporary UI-owned PTT. Hotkey capture and Live retain their own
/// ownership; a stale UI cleanup must never stop a newly acquired microphone.
pub fn cancel_ui_talk(app: &AppHandle, invalidate_pending: bool) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let original = state.talk.current_token(TALK_UI);
    let generation = state.voice.capture_generation();
    let cancellation = original.and_then(|token| state.talk.begin_cancel_token(TALK_UI, token));
    // Snapshot before releasing the reservation; a late notification must not
    // invalidate a new gesture that acquired the microphone after this cleanup.
    let through_epoch = cancellation.map(|token| token >> 2).unwrap_or_else(|| state.talk.epoch());
    if cancellation.is_some() || invalidate_pending {
        state.voice.stop_speaking();
    }
    if let Some(token) = cancellation {
        if state.voice.stop_all_if_generation(generation) {
            state.overlay.end_listening();
        }
        state.talk.finish_cancel(token);
    }
    if cancellation.is_some() || invalidate_pending {
        let _ = app.emit_to("main", "voice://ui-cancelled", through_epoch.to_string());
    }
}

pub fn hide_assistant(app: &AppHandle) -> tauri::Result<()> {
    cancel_ui_talk(app, true);
    if let Some(state) = app.try_state::<AppState>() {
        state.input_arbiter.set_hud_bounds(None);
        state.input_arbiter.set_hud_focused(false);
        if state.overlay.is_user_ink_mode() {
            state.overlay.set_user_ink_mode(false);
            crate::overlay::reset_click_through(app);
            let _ =
                app.emit_to("main", "overlay://ink-mode", serde_json::json!({ "active": false }));
        }
        if !state.session.agent_busy.load(std::sync::atomic::Ordering::SeqCst) {
            state.overlay.dismiss_idle_cursor();
        }
    }
    if let Some(win) = app.get_webview_window("main") {
        win.hide()?;
        branding::sync(app);
    }
    Ok(())
}

pub fn toggle_assistant(app: &AppHandle) {
    let result = if let Some(win) = app.get_webview_window("main") {
        match (win.is_visible(), win.is_minimized()) {
            (Ok(true), Ok(false)) => hide_assistant(app),
            (Ok(_), Ok(_)) => show_assistant(app),
            (Err(err), _) | (_, Err(err)) => Err(err),
        }
    } else {
        Ok(())
    };
    if let Err(err) = result {
        eprintln!("MateDive assistant visibility warning: {err}");
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show =
        MenuItem::with_id(app, "toggle_assistant", "Show / Hide Assistant", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let mode_dry = MenuItem::with_id(app, "mode_dry", "Mode: Dry-run", true, None::<&str>)?;
    let mode_guide = MenuItem::with_id(app, "mode_guide", "Mode: Guide", true, None::<&str>)?;
    let mode_bg = MenuItem::with_id(app, "mode_bg", "Mode: Background", true, None::<&str>)?;
    let mode_drive = MenuItem::with_id(app, "mode_drive", "Mode: Drive", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let toggle_overlay =
        MenuItem::with_id(app, "toggle_overlay", "Toggle AI Cursor Overlay", true, None::<&str>)?;
    let clear_ann =
        MenuItem::with_id(app, "clear_annotations", "Clear Annotations", true, None::<&str>)?;
    let kill =
        MenuItem::with_id(app, "kill_switch", "Emergency Stop (Esc ×2)", true, None::<&str>)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let check_updates =
        MenuItem::with_id(app, "check_updates", "Check for Updates...", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit MateDive", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show,
            &sep1,
            &mode_dry,
            &mode_guide,
            &mode_bg,
            &mode_drive,
            &sep2,
            &toggle_overlay,
            &clear_ann,
            &kill,
            &sep3,
            &check_updates,
            &quit,
        ],
    )?;

    let builder = TrayIconBuilder::with_id("matedive-tray")
        .tooltip("MateDive")
        .icon_templated(branding::tray_icon())
        .menu(&menu)
        .show_menu_on_left_click(false);

    builder
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_assistant(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| {
            let state = app.state::<AppState>();
            match event.id.as_ref() {
                "toggle_assistant" => toggle_assistant(app),
                "mode_dry" | "mode_guide" | "mode_bg" | "mode_drive" => {
                    let target = match event.id.as_ref() {
                        "mode_dry" => Mode::DryRun,
                        "mode_guide" => Mode::Guide,
                        "mode_bg" => Mode::Background,
                        _ => Mode::Drive,
                    };
                    let session = state.session.clone();
                    let overlay = state.overlay.clone();
                    let app_clone = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if session.set_mode(target).await.is_ok() {
                            overlay.set_state(BuddyVisualState::Idle, None);
                            let _ = app_clone.emit_to("main", "session://mode-changed", true);
                        }
                    });
                }
                "toggle_overlay" => {
                    let visible = state.overlay.toggle_visible();
                    let want_window = visible && state.overlay.snapshot().has_visual_content();
                    crate::overlay::sync_overlay_window_visibility(
                        app,
                        &state.overlay,
                        want_window,
                    );
                }
                "clear_annotations" => {
                    state.overlay.clear_annotations();
                    crate::overlay::reset_click_through(app);
                }
                "kill_switch" => {
                    crate::emergency_stop(app, "tray emergency stop");
                }
                "check_updates" => {
                    if let Err(err) = show_assistant(app) {
                        eprintln!("MateDive show warning: {err}");
                    }
                    let _ = app.emit_to("main", "updater://check-requested", true);
                }
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .build(app)?;
    Ok(())
}
