use crate::{AppState, emergency_stop, tray::toggle_assistant};
use dive_overlay::BuddyVisualState;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager};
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
                if state.session.kill_switch.is_killed() {
                    return;
                }
                if state
                    .hotkey_talking
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return;
                }
                let app_handle = app.clone();
                let voice = state.voice.clone();
                let overlay = state.overlay.clone();
                let talking = state.hotkey_talking.clone();
                tauri::async_runtime::spawn_blocking(move || match voice.start_listening() {
                    Ok(()) => {
                        if !talking.load(Ordering::SeqCst)
                            || app_handle.state::<AppState>().session.kill_switch.is_killed()
                        {
                            voice.stop_all();
                            overlay.end_listening();
                            return;
                        }
                        overlay.set_state(BuddyVisualState::Listening, Some("Listening...".into()));
                    }
                    Err(err) => {
                        talking.store(false, Ordering::SeqCst);
                        overlay.set_state(BuddyVisualState::Error, Some("Mic error".into()));
                        let _ = app_handle.emit_to("main", "voice://error", err);
                    }
                });
            }
            ShortcutState::Released => {
                if !state.hotkey_talking.swap(false, Ordering::SeqCst) {
                    return;
                }
                state.overlay.end_listening();
                let app_handle = app.clone();
                let voice = state.voice.clone();
                let overlay = state.overlay.clone();
                let talking = state.hotkey_talking.clone();
                let keep_local = state.session.keep_local();
                tauri::async_runtime::spawn(async move {
                    let res = voice.stop_and_transcribe(keep_local).await;
                    if talking.load(Ordering::SeqCst)
                        || app_handle.state::<AppState>().session.kill_switch.is_killed()
                    {
                        return;
                    }
                    match res {
                        Ok(tr) if tr.cancelled || tr.silence => {
                            overlay.set_state(BuddyVisualState::Idle, None);
                        }
                        Ok(tr) if tr.stopped => {
                            emergency_stop(&app_handle, "voice hotkey stop word");
                        }
                        Ok(tr) => {
                            overlay.set_state(
                                BuddyVisualState::Thinking,
                                Some("Voice command".into()),
                            );
                            let _ = app_handle.emit_to("main", "voice://transcript", &tr);
                        }
                        Err(err) => {
                            overlay.set_state(BuddyVisualState::Error, Some("Voice error".into()));
                            let _ = app_handle.emit_to("main", "voice://error", err);
                        }
                    }
                });
            }
        }
    }) {
        status.warnings.push(format!("talk hotkey unavailable: {err}"));
    }

    if let Err(err) = gs.on_shortcut(stop_combo, |app, _sc, ev| {
        if ev.state == ShortcutState::Pressed {
            emergency_stop(app, "global emergency stop hotkey");
        }
    }) {
        status.warnings.push(format!("emergency stop hotkey unavailable: {err}"));
    }

    status
}
