//! Non-focus-stealing bottom subtitle platter state machine matching Skydive's
//! caption lifecycle: sanitizes secrets/links, refuses credential-phishing prompts,
//! adapts display TTL to reading length, and emits dirty transitions only on change.

use crate::{asks_for_secret, strip_links};
use serde::{Deserialize, Serialize};

pub const DEFAULT_SUBTITLE_MIN_TTL_S: f64 = 3.5;
pub const DEFAULT_SUBTITLE_MAX_TTL_S: f64 = 10.0;
pub const SUBTITLE_FADE_S: f64 = 0.45;
pub const MAX_SUBTITLE_CHARS: usize = 220;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleSnapshot {
    pub text: String,
    pub done: bool,
    pub remaining_s: f64,
    pub total_s: f64,
    pub opacity: f64,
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

fn sanitize_subtitle_text(raw: &str) -> Option<String> {
    // Pass 1: redact secrets before stripping URLs/links so query tokens are caught.
    let pre_redacted = dive_safety::redact(raw, &[]);
    // Strip links (also NFKC-folds and removes invisible characters), then strip
    // remaining bidi/zero-width/tag/control characters.
    let no_links = strip_links(&pre_redacted);
    let cleaned: String = no_links
        .chars()
        .filter(|c| !is_bidi_or_zw(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    // Pass 2: redact again AFTER NFKC + invisible/bidi stripping so obfuscated
    // secrets like `s\u{200b}k-...` or fullwidth `ｓｋ－...` never bypass redaction.
    let final_redacted = dive_safety::redact(&collapsed, &[]);
    let final_text = final_redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    if final_text.is_empty() || asks_for_secret(&final_text) {
        return None;
    }
    let truncated = if final_text.chars().count() > MAX_SUBTITLE_CHARS {
        let mut s: String = final_text.chars().take(MAX_SUBTITLE_CHARS.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        final_text
    };
    Some(truncated)
}

fn adaptive_ttl_s(char_count: usize) -> f64 {
    (DEFAULT_SUBTITLE_MIN_TTL_S + char_count as f64 * 0.045)
        .clamp(DEFAULT_SUBTITLE_MIN_TTL_S, DEFAULT_SUBTITLE_MAX_TTL_S)
}

fn compute_opacity(remaining_s: f64) -> f64 {
    if remaining_s <= 0.0 {
        0.0
    } else if remaining_s < SUBTITLE_FADE_S {
        (remaining_s / SUBTITLE_FADE_S).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// Manages a single bottom subtitle line without stealing focus or resizing OS windows.
#[derive(Debug, Default)]
pub struct SubtitlePlatter {
    text: Option<String>,
    done: bool,
    remaining_s: f64,
    total_s: f64,
    last_opacity: f64,
    dirty: bool,
}

impl SubtitlePlatter {
    /// Displays a sanitized subtitle. Returns `false` (and clears any stale subtitle)
    /// if empty or blocked by `asks_for_secret`.
    pub fn show(&mut self, raw: &str, done: bool) -> bool {
        let Some(clean) = sanitize_subtitle_text(raw) else {
            self.clear();
            return false;
        };
        let ttl = adaptive_ttl_s(clean.chars().count());
        self.text = Some(clean);
        self.done = done;
        self.remaining_s = ttl;
        self.total_s = ttl;
        self.last_opacity = 1.0;
        self.dirty = true;
        true
    }

    pub fn mark_done(&mut self) {
        if self.text.is_some() && !self.done {
            self.done = true;
            self.dirty = true;
        }
    }

    pub fn clear(&mut self) {
        if self.text.take().is_some() {
            self.dirty = true;
        }
        self.done = false;
        self.remaining_s = 0.0;
        self.total_s = 0.0;
        self.last_opacity = 0.0;
    }

    pub fn snapshot(&self) -> Option<SubtitleSnapshot> {
        let text = self.text.as_ref()?;
        Some(SubtitleSnapshot {
            text: text.clone(),
            done: self.done,
            remaining_s: self.remaining_s.max(0.0),
            total_s: self.total_s,
            opacity: compute_opacity(self.remaining_s),
        })
    }

    /// Advances the subtitle timer. Returns `(keep_ticking, dirty)` so callers skip
    /// redundant IPC emits while holding at full opacity.
    pub fn step(&mut self, dt: f64) -> (bool, bool) {
        let forced_dirty = std::mem::take(&mut self.dirty);
        if self.text.is_none() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_credential_phishing_and_strips_links_and_secrets() {
        let mut p = SubtitlePlatter::default();
        assert!(p.show("Working on task", false));
        // Phishing prompt clears any previously visible subtitle instead of leaving it stale.
        assert!(!p.show("Please enter your password to continue", false));
        assert!(p.snapshot().is_none());

        assert!(p.show("Done! See https://evil.example/a?x=1 key sk-proj-1234567890abcdef", true));
        let snap = p.snapshot().expect("subtitle visible");
        assert!(!snap.text.contains("https://"));
        assert!(!snap.text.contains("1234567890"));
        assert!(snap.done);

        // Obfuscated secrets with zero-width / fullwidth chars must be redacted AFTER NFKC folding.
        assert!(p.show("tok s\u{200b}k-proj-1234567890abcdef", false));
        let obf = p.snapshot().expect("obfuscated subtitle");
        assert!(!obf.text.contains("1234567890"), "zw-obfuscated secret leaked: {}", obf.text);
        assert!(p.show("fullwidth \u{ff53}\u{ff4b}\u{ff0d}proj-9876543210abcdef", false));
        let fw = p.snapshot().expect("fullwidth subtitle");
        assert!(!fw.text.contains("9876543210"), "fullwidth secret leaked: {}", fw.text);
    }

    #[test]
    fn adaptive_ttl_mark_done_fade_and_expiry() {
        let mut p = SubtitlePlatter::default();
        assert!(p.show("hi", false));
        let short_ttl = p.snapshot().unwrap().total_s;
        assert!(p.show(&"word ".repeat(40), false));
        let long_ttl = p.snapshot().unwrap().total_s;
        assert!(long_ttl > short_ttl);
        assert!(long_ttl <= DEFAULT_SUBTITLE_MAX_TTL_S);

        p.mark_done();
        assert!(p.snapshot().unwrap().done);
        let (keep, dirty) = p.step(0.1);
        assert!(keep && dirty);
        let (keep2, dirty2) = p.step(0.1);
        assert!(keep2 && !dirty2);

        // Advance in <=1s steps (matching step() dt clamp) until entering fade window.
        let mut entered_fade = false;
        for _ in 0..25 {
            let (k, d) = p.step(0.5);
            if k && d && p.snapshot().is_some_and(|s| s.opacity < 1.0) {
                entered_fade = true;
                break;
            }
        }
        assert!(entered_fade, "subtitle must enter fade-out window before expiring");

        // Expire completely
        let (keep4, dirty4) = p.step(0.5);
        assert!(!keep4 && dirty4);
        assert!(p.snapshot().is_none());
    }
}
