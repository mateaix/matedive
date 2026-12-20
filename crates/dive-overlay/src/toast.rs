use serde::{Deserialize, Serialize};

pub const DEFAULT_CHORD_TOAST_TTL_S: f64 = 1.6;
pub const CHORD_TOAST_FADE_S: f64 = 0.35;
pub const MAX_CHORD_TOAST_CHARS: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChordToastSnapshot {
    pub label: String,
    pub remaining_s: f64,
    pub total_s: f64,
    pub opacity: f64,
}

/// Ephemeral Skydive-style key-chord HUD pill (`⌘K`, `Ctrl+Shift+P`) with silent TTL hold
/// and smooth fade-out so 60 Hz IPC events are emitted only on show/clear/fade/expiry transitions.
#[derive(Debug, Default)]
pub struct ChordToast {
    label: Option<String>,
    remaining_s: f64,
    total_s: f64,
    last_opacity: f64,
    dirty: bool,
}

impl ChordToast {
    pub fn show(&mut self, raw: &str, ttl_s: f64) {
        let clean: String = raw
            .chars()
            .filter(|c| !c.is_control() && !is_bidi_or_zw(*c))
            .take(MAX_CHORD_TOAST_CHARS)
            .collect();
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            return;
        }
        let ttl = if ttl_s.is_finite() { ttl_s.clamp(0.4, 5.0) } else { DEFAULT_CHORD_TOAST_TTL_S };
        self.label = Some(trimmed.to_string());
        self.remaining_s = ttl;
        self.total_s = ttl;
        self.last_opacity = 1.0;
        self.dirty = true;
    }

    pub fn clear(&mut self) {
        if self.label.take().is_some() {
            self.dirty = true;
        }
        self.remaining_s = 0.0;
        self.total_s = 0.0;
        self.last_opacity = 0.0;
    }

    pub fn snapshot(&self) -> Option<ChordToastSnapshot> {
        let label = self.label.as_ref()?;
        let opacity = compute_opacity(self.remaining_s);
        Some(ChordToastSnapshot {
            label: label.clone(),
            remaining_s: self.remaining_s.max(0.0),
            total_s: self.total_s,
            opacity,
        })
    }

    /// Advances the toast timer. Returns `(keep_ticking, dirty)` so callers avoid
    /// redundant IPC emits while the toast holds at full opacity.
    pub fn step(&mut self, dt: f64) -> (bool, bool) {
        let forced_dirty = std::mem::take(&mut self.dirty);
        if self.label.is_none() {
            return (false, forced_dirty);
        }
        let safe_dt = if dt.is_finite() && dt > 0.0 { dt.min(1.0) } else { 0.0 };
        self.remaining_s -= safe_dt;
        if self.remaining_s <= 0.0 {
            self.clear();
            self.dirty = false;
            return (false, true);
        }
        let opacity = compute_opacity(self.remaining_s);
        let fade_dirty = (opacity - self.last_opacity).abs() > 0.01;
        if fade_dirty {
            self.last_opacity = opacity;
        }
        (true, forced_dirty || fade_dirty)
    }
}

fn compute_opacity(remaining_s: f64) -> f64 {
    if remaining_s <= 0.0 {
        0.0
    } else if remaining_s < CHORD_TOAST_FADE_S {
        (remaining_s / CHORD_TOAST_FADE_S).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn is_bidi_or_zw(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Formats a canonical key combo string (e.g. `"command+shift+k"` or `"press(command+k)"`)
/// into a crisp Skydive-style keycap badge (`"⌘⇧K"` on macOS, `"Ctrl+Shift+K"` elsewhere).
pub fn format_key_chord_badge(raw: &str, is_macos: bool) -> String {
    let trimmed = raw.trim();
    let inner = if let Some(rest) = trimmed.strip_prefix("press(") {
        rest.strip_suffix(')').unwrap_or(rest)
    } else {
        trimmed
    };
    let cleaned: String =
        inner.chars().filter(|c| !c.is_control() && !is_bidi_or_zw(*c)).take(64).collect();
    let trimmed_clean = cleaned.trim();
    if trimmed_clean.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    let tokens: Vec<&str> = if trimmed_clean == "+" {
        vec!["+"]
    } else if let Some(prefix) = trimmed_clean.strip_suffix("++") {
        let mut t: Vec<&str> = prefix.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
        t.push("+");
        t
    } else {
        trimmed_clean.split('+').map(str::trim).filter(|s| !s.is_empty()).collect()
    };
    for tok in tokens {
        let lower = tok.to_ascii_lowercase();
        let glyph = match lower.as_str() {
            "command" | "cmd" | "super" | "meta" | "cmdorctrl" if is_macos => "⌘",
            "command" | "cmd" | "super" | "meta" => "Super",
            "control" | "ctrl" if is_macos => "⌃",
            "control" | "ctrl" | "cmdorctrl" => "Ctrl",
            "option" | "opt" | "alt" if is_macos => "⌥",
            "option" | "opt" | "alt" => "Alt",
            "shift" if is_macos => "⇧",
            "shift" => "Shift",
            "return" | "enter" if is_macos => "⏎",
            "return" | "enter" => "Enter",
            "escape" | "esc" if is_macos => "⎋",
            "escape" | "esc" => "Esc",
            "tab" if is_macos => "⇥",
            "tab" => "Tab",
            "delete" | "backspace" if is_macos => "⌫",
            "delete" | "backspace" => "Backspace",
            "forwarddelete" => "Del",
            "space" if is_macos => "␣",
            "space" => "Space",
            "pageup" => "PgUp",
            "pagedown" => "PgDn",
            "home" => "Home",
            "end" => "End",
            "capslock" => "Caps",
            "insert" => "Ins",
            "help" => "Help",
            "up" | "arrowup" => "↑",
            "down" | "arrowdown" => "↓",
            "left" | "arrowleft" => "←",
            "right" | "arrowright" => "→",
            _ if lower.len() >= 2
                && lower.starts_with('f')
                && lower[1..].bytes().all(|b| b.is_ascii_digit())
                && lower[1..].parse::<u8>().is_ok_and(|n| (1..=20).contains(&n)) =>
            {
                parts.push(lower.to_ascii_uppercase());
                continue;
            }
            _ if tok.len() == 1 => {
                parts.push(tok.to_ascii_uppercase());
                continue;
            }
            _ => {
                parts.push(tok.to_string());
                continue;
            }
        };
        parts.push(glyph.to_string());
    }
    let out = if is_macos { parts.join("") } else { parts.join("+") };
    out.chars().take(MAX_CHORD_TOAST_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_macos_and_non_macos_key_chord_badges() {
        assert_eq!(format_key_chord_badge("command+shift+k", true), "⌘⇧K");
        assert_eq!(format_key_chord_badge("press(command+k)", true), "⌘K");
        assert_eq!(format_key_chord_badge("press(command+k", true), "⌘K");
        assert_eq!(format_key_chord_badge("control+option+return", true), "⌃⌥⏎");
        assert_eq!(format_key_chord_badge("escape", true), "⎋");
        assert_eq!(format_key_chord_badge("command+f5", true), "⌘F5");
        assert_eq!(format_key_chord_badge("command+pageup", true), "⌘PgUp");
        assert_eq!(format_key_chord_badge("capslock", true), "Caps");
        assert_eq!(format_key_chord_badge("+", true), "+");
        assert_eq!(format_key_chord_badge("command++", true), "⌘+");
        assert_eq!(format_key_chord_badge("control+shift+p", false), "Ctrl+Shift+P");
        assert_eq!(format_key_chord_badge("alt+return", false), "Alt+Enter");
        assert_eq!(format_key_chord_badge("   ", true), "");
        assert_eq!(format_key_chord_badge("cmd+\u{202E}\u{2060}k", true), "⌘K");
    }

    #[test]
    fn chord_toast_holds_silently_fades_and_expires_safely() {
        let mut toast = ChordToast::default();
        assert!(toast.snapshot().is_none());
        assert_eq!(toast.step(0.016), (false, false));

        toast.show("⌘K\u{200B}\n", 1.0);
        assert_eq!(toast.snapshot().unwrap().label, "⌘K");
        assert_eq!(toast.snapshot().unwrap().opacity, 1.0);

        // First step after show() emits dirty=true so active loops push the new toast immediately.
        assert_eq!(toast.step(0.05), (true, true));
        // Subsequent static hold stays silent (keep_ticking=true, dirty=false).
        assert_eq!(toast.step(0.15), (true, false));
        assert_eq!(toast.snapshot().unwrap().opacity, 1.0);

        // Re-showing during silent hold forces dirty=true immediately.
        toast.show("⌘P", 1.0);
        assert_eq!(toast.step(0.01), (true, true));
        assert_eq!(toast.snapshot().unwrap().label, "⌘P");

        // NaN / Inf / negative dt must never corrupt state.
        for bad_dt in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.5] {
            let (keep, dirty) = toast.step(bad_dt);
            assert!(keep && !dirty);
            assert!(toast.snapshot().unwrap().remaining_s.is_finite());
        }

        // Advance into fade-out window (< 0.35s remaining) and verify micro-dt doesn't suppress updates forever.
        let (keep_f, dirty_f) = toast.step(0.75);
        assert!(keep_f && dirty_f);
        let mut saw_micro_dirty = false;
        for _ in 0..10 {
            let (_, d) = toast.step(0.002);
            if d {
                saw_micro_dirty = true;
            }
        }
        assert!(saw_micro_dirty, "accumulated micro-dt fade must trigger dirty update");

        // Clearing during active toast emits dirty=true once.
        toast.clear();
        assert_eq!(toast.step(0.016), (false, true));
        assert_eq!(toast.step(0.016), (false, false));

        // Expiry emits dirty=true exactly once.
        toast.show("⌘S", 0.5);
        let _ = toast.step(0.01);
        assert_eq!(toast.step(0.6), (false, true));
        assert!(toast.snapshot().is_none());
        assert_eq!(toast.step(0.016), (false, false));
    }

    #[test]
    fn chord_toast_truncates_and_clamps_ttl() {
        let mut toast = ChordToast::default();
        toast.show("\n\u{202E}\u{200B}   ", 1.5);
        assert!(toast.snapshot().is_none());

        toast.show(&"X".repeat(80), 10.0);
        let snap = toast.snapshot().unwrap();
        assert_eq!(snap.label.chars().count(), MAX_CHORD_TOAST_CHARS);
        assert_eq!(snap.total_s, 5.0);

        toast.show("⌘A", f64::NAN);
        assert_eq!(toast.snapshot().unwrap().total_s, DEFAULT_CHORD_TOAST_TTL_S);

        toast.show("⌘B", 0.05);
        assert_eq!(toast.snapshot().unwrap().total_s, 0.4);
    }
}
