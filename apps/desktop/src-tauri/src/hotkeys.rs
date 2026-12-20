use crate::{AppState, overlay::reset_click_through, tray::toggle_assistant};
use dive_overlay::BuddyVisualState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HotkeyStatus {
    pub toggle_assistant: String,
    pub hold_to_talk: String,
    pub emergency_stop: String,
    pub warnings: Vec<String>,
}

pub fn register_hotkeys(app: &AppHandle) -> HotkeyStatus {
    let (toggle_combo, toggle_label) = if cfg!(target_os = "macos") {
        (Shortcut::new(Some(Modifiers::SHIFT | Modifiers::SUPER), Code::Space), "Shift+Cmd+Space")
    } else {
        (
            Shortcut::new(Some(Modifiers::SHIFT | Modifiers::CONTROL), Code::Space),
            "Shift+Ctrl+Space",
        )
    };
    // Distinct chord on ALL platforms (no collision with toggle on Windows/Linux).
    let talk_combo = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyM);
    let stop_combo = Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::Escape);

    let mut status = HotkeyStatus {
        toggle_assistant: toggle_label.to_string(),
        hold_to_talk: "Ctrl+Shift+M".to_string(),
        emergency_stop: "Alt+Shift+Esc".to_string(),
        warnings: Vec::new(),
    };

    let gs = app.global_shortcut();

    if let Err(err) = gs.on_shortcut(toggle_combo, |app, _sc, ev| {
        if ev.state == ShortcutState::Pressed {
            toggle_assistant(app);
        }
    }) {
        status.warnings.push(format!("toggle hotkey unavailable: {err}"));
    }

    if let Err(err) = gs.on_shortcut(talk_combo, |app, _sc, ev| {
        let state = app.state::<AppState>();
        match ev.state {
            ShortcutState::Pressed => {
                state.overlay.set_state(BuddyVisualState::Listening, None);
            }
            ShortcutState::Released => {
                state.overlay.end_listening();
            }
        }
    }) {
        status.warnings.push(format!("talk hotkey unavailable: {err}"));
    }

    if let Err(err) = gs.on_shortcut(stop_combo, |app, _sc, ev| {
        if ev.state == ShortcutState::Pressed {
            let state = app.state::<AppState>();
            state.session.kill_switch.trigger("global emergency stop hotkey");
            state.voice.stop_all();
            state.overlay.cancel_confirm("Emergency stop");
            state.overlay.clear_annotations();
            state.overlay.set_state(BuddyVisualState::Error, Some("Emergency stop".into()));
            reset_click_through(app);
        }
    }) {
        status.warnings.push(format!("emergency stop hotkey unavailable: {err}"));
    }

    status
}
