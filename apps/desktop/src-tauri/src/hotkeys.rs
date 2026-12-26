use crate::{
    AppState, TALK_HOTKEY, emergency_stop, storage::PersistedHotkeys, tray::toggle_assistant,
};
use dive_overlay::BuddyVisualState;
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HotkeyStatus {
    pub toggle_assistant: String,
    pub hold_to_talk: String,
    pub emergency_stop: String,
    pub warnings: Vec<String>,
}

pub fn default_hotkeys() -> PersistedHotkeys {
    PersistedHotkeys {
        toggle_assistant: if cfg!(target_os = "macos") {
            "Shift+Cmd+Space".to_string()
        } else {
            "Shift+Ctrl+Space".to_string()
        },
        hold_to_talk: "Ctrl+Shift+M".to_string(),
        emergency_stop: "Alt+Shift+Esc".to_string(),
    }
}

fn normalize_shortcut_input(raw: &str) -> Result<String, String> {
    if raw.len() > 64 {
        return Err("shortcut must be 1..=64 characters".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("shortcut must be 1..=64 characters".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("shortcut must not contain control characters".to_string());
    }
    let parts: Vec<&str> = trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return Err("shortcut must include at least one modifier and a key".to_string());
    }
    let mut normalized = Vec::with_capacity(parts.len());
    let mut seen_mods = std::collections::HashSet::new();
    for part in parts {
        let lower = part.to_ascii_lowercase();
        let (mapped, is_mod) = match lower.as_str() {
            "cmd" | "command" | "super" | "meta" | "win" => ("Super", true),
            "cmdorctrl" | "commandorcontrol" => {
                if cfg!(target_os = "macos") {
                    ("Super", true)
                } else {
                    ("Control", true)
                }
            }
            "ctrl" | "control" => ("Control", true),
            "alt" | "opt" | "option" => ("Alt", true),
            "shift" => ("Shift", true),
            "esc" | "escape" => ("Escape", false),
            "space" => ("Space", false),
            "enter" | "return" => ("Enter", false),
            "tab" => ("Tab", false),
            "backspace" => ("Backspace", false),
            "delete" => ("Delete", false),
            _ => (part, false),
        };
        if is_mod && !seen_mods.insert(mapped) {
            continue;
        }
        normalized.push(mapped.to_string());
    }
    if normalized.len() < 2 {
        return Err("shortcut must include at least one modifier and a key".to_string());
    }
    Ok(normalized.join("+"))
}

fn format_display_shortcut(raw: &str) -> String {
    let mut seen_mods = std::collections::HashSet::new();
    let mut out = Vec::new();
    for part in raw.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = part.to_ascii_lowercase();
        let (label, is_mod) = match lower.as_str() {
            "super" | "cmd" | "command" | "meta" | "win" => {
                (if cfg!(target_os = "macos") { "Cmd" } else { "Super" }.to_string(), true)
            }
            "cmdorctrl" | "commandorcontrol" => {
                (if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }.to_string(), true)
            }
            "control" | "ctrl" => ("Ctrl".to_string(), true),
            "alt" | "opt" | "option" => ("Alt".to_string(), true),
            "shift" => ("Shift".to_string(), true),
            "escape" | "esc" => ("Esc".to_string(), false),
            "space" => ("Space".to_string(), false),
            _ => {
                if let Some(rest) = lower.strip_prefix("key")
                    && rest.len() == 1
                    && rest.bytes().all(|b| b.is_ascii_alphabetic())
                {
                    (rest.to_ascii_uppercase(), false)
                } else if let Some(rest) = lower.strip_prefix("digit")
                    && rest.len() == 1
                    && rest.bytes().all(|b| b.is_ascii_digit())
                {
                    (rest.to_string(), false)
                } else if (lower.len() == 1 && lower.bytes().all(|b| b.is_ascii_alphanumeric()))
                    || (lower.starts_with('f')
                        && lower.len() <= 3
                        && lower[1..].bytes().all(|b| b.is_ascii_digit()))
                {
                    (lower.to_ascii_uppercase(), false)
                } else {
                    (part.to_string(), false)
                }
            }
        };
        if is_mod && !seen_mods.insert(label.clone()) {
            continue;
        }
        out.push(label);
    }
    out.join("+")
}

/// Parses and validates a single global shortcut string.
/// Fails closed on empty, bare, Shift-only, control-char, or unparseable shortcuts.
pub fn parse_and_validate_shortcut(raw: &str) -> Result<(Shortcut, String), String> {
    let norm = normalize_shortcut_input(raw)?;
    let sc = Shortcut::from_str(&norm).map_err(|_| format!("invalid shortcut: {}", raw.trim()))?;
    if sc.mods.is_empty() {
        return Err("shortcut must include at least one modifier key".to_string());
    }
    if sc.mods == Modifiers::SHIFT {
        return Err(
            "Shift-only shortcuts would hijack normal typing; include Cmd/Ctrl/Alt".to_string()
        );
    }
    Ok((sc, format_display_shortcut(&norm)))
}

/// Parses all three global shortcuts and rejects any duplicate `(modifiers, key)` chord.
pub fn validate_hotkey_bundle(
    bundle: &PersistedHotkeys,
) -> Result<[(Shortcut, String); 3], String> {
    let toggle = parse_and_validate_shortcut(&bundle.toggle_assistant)
        .map_err(|e| format!("toggle shortcut: {e}"))?;
    let talk = parse_and_validate_shortcut(&bundle.hold_to_talk)
        .map_err(|e| format!("talk shortcut: {e}"))?;
    let stop = parse_and_validate_shortcut(&bundle.emergency_stop)
        .map_err(|e| format!("emergency stop shortcut: {e}"))?;

    if toggle.0 == talk.0 || toggle.0 == stop.0 || talk.0 == stop.0 {
        return Err("global shortcuts must be distinct (duplicate chord detected)".to_string());
    }
    Ok([toggle, talk, stop])
}

fn register_parsed_bundle(
    app: &AppHandle,
    parsed: [(Shortcut, String); 3],
) -> (HotkeyStatus, bool) {
    let [(toggle_combo, toggle_label), (talk_combo, talk_label), (stop_combo, stop_label)] = parsed;
    let mut status = HotkeyStatus {
        toggle_assistant: toggle_label,
        hold_to_talk: talk_label,
        emergency_stop: stop_label,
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
                    let expected_generation = voice.capture_generation();
                    if !talk.is_current(token) || session.kill_switch.is_killed() {
                        return;
                    }
                    let app_partial = app_handle.clone();
                    let talk_partial = talk.clone();
                    let on_partial: std::sync::Arc<dyn Fn(String) + Send + Sync> =
                        std::sync::Arc::new(move |text| {
                            if !talk_partial.is_current(token) {
                                return;
                            }
                            let safe = crate::voice::sanitize_partial_transcript(&text);
                            if !safe.is_empty() {
                                let _ = app_partial.emit_to(
                                    "main",
                                    "voice://partial",
                                    serde_json::json!({ "source": "hotkey", "token": token.to_string(), "text": safe }),
                                );
                            }
                        });
                    match voice.start_listening_with_callbacks(
                        session,
                        overlay.clone(),
                        expected_generation,
                        on_partial,
                    ) {
                        Ok(generation) => {
                            let killed =
                                app_handle.state::<AppState>().session.kill_switch.is_killed();
                            if !talk.is_current(token) || killed {
                                // Never stop a newer UI mic session that started after release.
                                if voice.stop_all_if_generation(generation) {
                                    overlay.end_listening();
                                }
                                return;
                            }
                            overlay.set_state(BuddyVisualState::Listening, None);
                        }
                        Err(err) => {
                            if talk.release_token(TALK_HOTKEY, token).is_none() {
                                return;
                            }
                            overlay.set_state(BuddyVisualState::Error, Some("Mic error".into()));
                            let _ = app_handle.emit_to("main", "voice://error", err);
                        }
                    }
                });
            }
            ShortcutState::Released => {
                let Some(token) = state.talk.current_token(TALK_HOTKEY) else { return };
                let generation = state.voice.capture_generation();
                let Some(token) = state.talk.release_token(TALK_HOTKEY, token) else {
                    return;
                };
                let expected_epoch = token >> 2;
                let _ = app.emit_to(
                    "main",
                    "voice://partial",
                    serde_json::json!({ "source": "clear", "token": "", "text": "" }),
                );
                state.overlay.end_listening();
                let app_handle = app.clone();
                let voice = state.voice.clone();
                let overlay = state.overlay.clone();
                let talk = state.talk.clone();
                let session = state.session.clone();
                tauri::async_runtime::spawn(async move {
                    let res = voice.stop_and_transcribe_for_generation(&session, generation).await;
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

    let mut stop_ok = true;
    if let Err(err) = gs.on_shortcut(stop_combo, |app, _sc, ev| {
        if ev.state == ShortcutState::Pressed {
            emergency_stop(app, "global emergency stop hotkey");
        }
    }) {
        stop_ok = false;
        status.warnings.push(format!("emergency stop hotkey unavailable: {err}"));
    }

    (status, stop_ok)
}

/// Registers validated hotkeys (falling back to defaults if saved config is invalid).
/// Returns `(status, effective_bundle)` so callers always record the actually active bundle.
pub fn register_hotkeys_with(
    app: &AppHandle,
    bundle: &PersistedHotkeys,
) -> (HotkeyStatus, PersistedHotkeys) {
    match validate_hotkey_bundle(bundle) {
        Ok(parsed) => (register_parsed_bundle(app, parsed).0, bundle.clone()),
        Err(err) => {
            let defaults = default_hotkeys();
            let parsed = validate_hotkey_bundle(&defaults).expect("default hotkeys valid");
            let mut status = register_parsed_bundle(app, parsed).0;
            status.warnings.push(format!("invalid saved hotkeys ({err}); restored defaults"));
            (status, defaults)
        }
    }
}

/// Validates and atomically replaces active global shortcuts, rolling back to `prev`
/// if registering the new `emergency_stop` chord fails. Returns the actual rollback
/// `HotkeyStatus` inside `Err((msg, fallback_status))` when rollback runs so callers
/// never report stale status.
pub fn apply_hotkeys(
    app: &AppHandle,
    next: &PersistedHotkeys,
    prev: &PersistedHotkeys,
) -> Result<HotkeyStatus, (String, Option<HotkeyStatus>)> {
    let parsed = validate_hotkey_bundle(next).map_err(|e| (e, None))?;
    let gs = app.global_shortcut();
    gs.unregister_all().map_err(|e| (format!("failed to clear existing shortcuts: {e}"), None))?;
    let (status, stop_ok) = register_parsed_bundle(app, parsed);
    if !stop_ok {
        let mut rollback_status = None;
        let rollback_ok = if gs.unregister_all().is_ok()
            && let Ok(prev_parsed) = validate_hotkey_bundle(prev)
        {
            let (rb_status, rb_stop_ok) = register_parsed_bundle(app, prev_parsed);
            rollback_status = Some(rb_status);
            rb_stop_ok
        } else {
            false
        };
        let msg = if rollback_ok {
            "could not register new emergency stop shortcut; reverted to previous".to_string()
        } else {
            "could not register new emergency stop shortcut AND rollback failed; shortcuts may be inactive"
                .to_string()
        };
        return Err((msg, rollback_status));
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_custom_hotkeys_and_rejects_bare_or_duplicate_chords() {
        let defaults = default_hotkeys();
        let parsed = validate_hotkey_bundle(&defaults).unwrap();
        assert_eq!(parsed[1].1, "Ctrl+Shift+M");
        assert_eq!(parsed[2].1, "Alt+Shift+Esc");

        // Alias normalization (Opt/Option/Command/Esc/KeyM/Digit1/duplicate modifiers)
        let (_, disp) = parse_and_validate_shortcut("Opt+Shift+KeyK").unwrap();
        assert_eq!(disp, "Alt+Shift+K");
        let (_, d_dup) = parse_and_validate_shortcut("Ctrl+Ctrl+Digit1").unwrap();
        assert_eq!(d_dup, "Ctrl+1");
        let (_, d_fn) = parse_and_validate_shortcut("Ctrl+f5").unwrap();
        assert_eq!(d_fn, "Ctrl+F5");

        // Bare printable keys, Shift-only chords, modifier-only, oversized & control strings fail closed.
        assert!(parse_and_validate_shortcut("k").is_err());
        assert!(parse_and_validate_shortcut("Space").is_err());
        assert!(parse_and_validate_shortcut("Escape").is_err());
        assert!(parse_and_validate_shortcut("Shift+A").is_err());
        assert!(parse_and_validate_shortcut("Ctrl+Shift").is_err());
        assert!(parse_and_validate_shortcut("").is_err());
        assert!(parse_and_validate_shortcut(&" ".repeat(65)).is_err());
        assert!(parse_and_validate_shortcut("Ctrl+\n+K").is_err());
        assert!(parse_and_validate_shortcut("Shift+Cmd+").is_err());

        // Alias-equivalent duplicates must be rejected!
        for dup in [
            PersistedHotkeys {
                toggle_assistant: "Cmd+Shift+K".into(),
                hold_to_talk: "Super+Shift+K".into(),
                emergency_stop: "Alt+Shift+Esc".into(),
            },
            PersistedHotkeys {
                toggle_assistant: "Shift+Cmd+Space".into(),
                hold_to_talk: "Option+Shift+Escape".into(),
                emergency_stop: "Alt+Shift+Esc".into(),
            },
            PersistedHotkeys {
                toggle_assistant: "Ctrl+KeyM".into(),
                hold_to_talk: "Ctrl+M".into(),
                emergency_stop: "Alt+Shift+Esc".into(),
            },
            PersistedHotkeys {
                toggle_assistant: "Ctrl+Digit1".into(),
                hold_to_talk: "Ctrl+1".into(),
                emergency_stop: "Alt+Shift+Esc".into(),
            },
        ] {
            assert!(validate_hotkey_bundle(&dup).is_err(), "expected duplicate reject: {dup:?}");
        }
    }
}
