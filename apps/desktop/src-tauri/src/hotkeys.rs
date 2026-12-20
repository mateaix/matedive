use crate::{AppState, TALK_HOTKEY, emergency_stop, tray::toggle_assistant};
use dive_overlay::BuddyVisualState;
use serde::{Deserialize, Serialize};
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
                let Some(token) = state.talk.try_acquire(TALK_HOTKEY) else {
                    return;
                };
                let app_handle = app.clone();
                let voice = state.voice.clone();
                let session = state.session.clone();
                let overlay = state.overlay.clone();
                let talk = state.talk.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if !talk.is_current(token) || session.kill_switch.is_killed() {
                        return;
                    }
                    match voice.start_listening_with_hooks(session, overlay.clone()) {
                        Ok(()) => {
                            let killed =
                                app_handle.state::<AppState>().session.kill_switch.is_killed();
                            if !talk.is_current(token) || killed {
                                // Never stop a newer UI mic session that started after release.
                                if talk.is_idle() || killed {
                                    voice.stop_all();
                                    overlay.end_listening();
                                }
                                return;
                            }
                            overlay.set_state(
                                BuddyVisualState::Listening,
                                Some("Listening...".into()),
                            );
                        }
                        Err(err) => {
                            if talk.is_current(token) {
                                talk.release(TALK_HOTKEY);
                            }
                            overlay.set_state(BuddyVisualState::Error, Some("Mic error".into()));
                            let _ = app_handle.emit_to("main", "voice://error", err);
                        }
                    }
                });
            }
            ShortcutState::Released => {
                let Some(token) = state.talk.release(TALK_HOTKEY) else {
                    return;
                };
                let expected_epoch = token >> 2;
                state.overlay.end_listening();
                let app_handle = app.clone();
                let voice = state.voice.clone();
                let overlay = state.overlay.clone();
                let talk = state.talk.clone();
                let session = state.session.clone();
                tauri::async_runtime::spawn(async move {
                    let res = voice.stop_and_transcribe(&session).await;
                    if talk.epoch() != expected_epoch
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
