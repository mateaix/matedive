use crate::AppState;
use dive_overlay::BuddyVisualState;
use dive_protocol::Mode;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

pub fn toggle_assistant(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show =
        MenuItem::with_id(app, "toggle_assistant", "Show / Hide Assistant", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let mode_dry = MenuItem::with_id(app, "mode_dry", "Mode: Dry-run", true, None::<&str>)?;
    let mode_guide = MenuItem::with_id(app, "mode_guide", "Mode: Guide", true, None::<&str>)?;
    let mode_bg = MenuItem::with_id(app, "mode_bg", "Mode: Background", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let toggle_overlay =
        MenuItem::with_id(app, "toggle_overlay", "Toggle AI Cursor Overlay", true, None::<&str>)?;
    let clear_ann =
        MenuItem::with_id(app, "clear_annotations", "Clear Annotations", true, None::<&str>)?;
    let kill =
        MenuItem::with_id(app, "kill_switch", "Emergency Stop (Esc ×2)", true, None::<&str>)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit MateDive", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show,
            &sep1,
            &mode_dry,
            &mode_guide,
            &mode_bg,
            &sep2,
            &toggle_overlay,
            &clear_ann,
            &kill,
            &sep3,
            &quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("matedive-tray")
        .tooltip("MateDive")
        .menu(&menu)
        .show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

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
                "mode_dry" | "mode_guide" | "mode_bg" => {
                    let target = match event.id.as_ref() {
                        "mode_dry" => Mode::DryRun,
                        "mode_guide" => Mode::Guide,
                        _ => Mode::Background,
                    };
                    let session = state.session.clone();
                    let overlay = state.overlay.clone();
                    tauri::async_runtime::spawn(async move {
                        if session.set_mode(target).await.is_ok() {
                            overlay.set_state(
                                BuddyVisualState::Idle,
                                Some(format!("Mode: {}", target.as_str())),
                            );
                        }
                    });
                }
                "toggle_overlay" => {
                    let visible = state.overlay.toggle_visible();
                    if let Some(win) = app.get_webview_window("overlay") {
                        if visible {
                            let _ = win.show();
                        } else {
                            let _ = win.hide();
                        }
                    }
                }
                "clear_annotations" => {
                    state.overlay.clear_annotations();
                    crate::overlay::reset_click_through(app);
                }
                "kill_switch" => {
                    state.session.kill_switch.trigger("tray emergency stop");
                    state.voice.stop_all();
                    state.overlay.cancel_confirm("Emergency stop");
                    state.overlay.clear_annotations();
                    state.overlay.set_state(BuddyVisualState::Error, Some("Emergency stop".into()));
                    crate::overlay::reset_click_through(app);
                }
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .build(app)?;
    Ok(())
}
