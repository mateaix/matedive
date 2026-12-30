use crate::stt::{
    SttSecret, build_audio_client, read_bounded, read_error_snippet, scrub_secret,
    validate_http_url,
};
use async_trait::async_trait;
use dive_protocol::Locale;
use parking_lot::Mutex;
use serde_json::json;
use std::process::Child;
use thiserror::Error;
use url::Url;

const MAX_TTS_CHARS: usize = 500;
const MAX_TTS_PCM_BYTES: usize = 8 * 1024 * 1024;

/// Detects the primary script of `text` so macOS TTS picks a matching native voice
/// instead of reading CJK/Japanese/Korean text with an English synthesizer.
pub fn detect_speech_locale(text: &str, fallback: Option<Locale>) -> Locale {
    let mut has_hangul = false;
    let mut has_kana = false;
    let mut has_cjk = false;
    for ch in text.chars() {
        match ch {
            '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' => has_hangul = true,
            '\u{3040}'..='\u{30FF}' => has_kana = true,
            '\u{4E00}'..='\u{9FFF}' => has_cjk = true,
            _ => {}
        }
    }
    if has_hangul {
        Locale::Ko
    } else if has_kana {
        Locale::Ja
    } else if has_cjk {
        if fallback == Some(Locale::Ja) { Locale::Ja } else { Locale::ZhCn }
    } else {
        fallback.unwrap_or(Locale::En)
    }
}

fn is_safe_voice_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '(' | ')' | '_' | '-' | '.'))
}

fn is_novelty_voice(name: &str) -> bool {
    const NOVELTY: &[&str] = &[
        "Eddy",
        "Flo",
        "Grandma",
        "Grandpa",
        "Reed",
        "Rocko",
        "Sandy",
        "Shelley",
        "Albert",
        "Bad News",
        "Bahh",
        "Bells",
        "Boing",
        "Bubbles",
        "Cellos",
        "Good News",
        "Jester",
        "Organ",
        "Superstar",
        "Trinoids",
        "Whisper",
        "Wobble",
        "Zarvox",
    ];
    NOVELTY.iter().any(|p| name == *p || name.starts_with(&format!("{p} ")))
}

/// Parses `say -v '?'` output and selects the best installed voice for `locale`.
/// Returns `None` for English (deferring to the user's system default voice) or when
/// no safe matching voice is installed.
pub fn pick_installed_macos_voice(locale: Locale, voice_list_output: &str) -> Option<String> {
    let (preferred, prefixes): (&[&str], &[&str]) = match locale {
        Locale::ZhCn => (&["Tingting", "Meijia", "Sinji"], &["zh_CN", "zh_"]),
        Locale::Ja => (&["Kyoko"], &["ja_JP", "ja_"]),
        Locale::Ko => (&["Yuna"], &["ko_KR", "ko_"]),
        Locale::Es => (&["Paulina", "Monica"], &["es_"]),
        Locale::En => return None,
    };

    let mut entries: Vec<(String, String)> = Vec::new();
    for line in voice_list_output.lines() {
        let before_sample = line.split('#').next().unwrap_or("").trim();
        if before_sample.is_empty() {
            continue;
        }
        let mut parts = before_sample.rsplitn(2, char::is_whitespace);
        let Some(tag) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(name) = parts.next().map(str::trim).filter(|s| is_safe_voice_name(s)) else {
            continue;
        };
        entries.push((name.to_string(), tag.to_string()));
    }

    for pref in preferred {
        if let Some((name, _)) = entries.iter().find(|(n, _)| n == pref) {
            return Some(name.clone());
        }
    }
    for prefix in prefixes {
        if let Some((name, _)) =
            entries.iter().find(|(n, tag)| tag.starts_with(prefix) && !is_novelty_voice(n))
        {
            return Some(name.clone());
        }
        if let Some((name, _)) = entries.iter().find(|(_, tag)| tag.starts_with(prefix)) {
            return Some(name.clone());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn cached_macos_voice_list() -> &'static str {
    static VOICES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VOICES.get_or_init(|| {
        std::process::Command::new("/usr/bin/say")
            .args(["-v", "?"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default()
    })
}

#[derive(Debug, Error)]
pub enum TtsError {
    #[error("TTS error: {0}")]
    Failed(String),
}

#[async_trait]
pub trait TtsProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn synthesize(&self, text: &str, locale: Locale) -> Result<Vec<u8>, TtsError>;
}

fn is_word_boundary_before(b: &[u8], idx: usize) -> bool {
    idx == 0 || !b[idx - 1].is_ascii_alphanumeric()
}

fn match_ci(b: &[u8], idx: usize, kw: &[u8]) -> bool {
    b.len() >= idx + kw.len() && b[idx..idx + kw.len()].eq_ignore_ascii_case(kw)
}

fn take_while(b: &[u8], start: usize, pred: fn(u8) -> bool) -> usize {
    let mut j = start;
    while j < b.len() && pred(b[j]) {
        j += 1;
    }
    j
}

fn is_tok_alnum_ud(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn is_tok_alnum_dash(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-'
}

fn is_tok_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

fn is_tok_alnum_u(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn is_tok_upper_num(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}

fn match_secret_prefix_end(b: &[u8], idx: usize) -> Option<usize> {
    if !is_word_boundary_before(b, idx) {
        return None;
    }
    let rest = &b[idx..];
    // JWT: eyJ...{8,}.eyJ...{8,}....{8,}
    if rest.starts_with(b"eyJ") {
        let p1 = take_while(b, idx + 3, is_tok_alnum_ud);
        if p1 - (idx + 3) >= 8 && b.get(p1) == Some(&b'.') && b[p1 + 1..].starts_with(b"eyJ") {
            let p2 = take_while(b, p1 + 4, is_tok_alnum_ud);
            if p2 - (p1 + 4) >= 8 && b.get(p2) == Some(&b'.') {
                let p3 = take_while(b, p2 + 1, is_tok_alnum_ud);
                if p3 - (p2 + 1) >= 8 {
                    return Some(p3);
                }
            }
        }
    }
    type PrefixSpec = (&'static [u8], usize, fn(u8) -> bool);
    let specs: &[PrefixSpec] = &[
        (b"github_pat_", 20, is_tok_alnum_u),
        (b"sk-", 12, is_tok_alnum_ud),
        (b"AIza", 20, is_tok_alnum_ud),
        (b"AKIA", 16, is_tok_upper_num),
        (b"xoxb-", 10, is_tok_alnum_dash),
        (b"xoxp-", 10, is_tok_alnum_dash),
        (b"xoxa-", 10, is_tok_alnum_dash),
        (b"xoxr-", 10, is_tok_alnum_dash),
        (b"xoxs-", 10, is_tok_alnum_dash),
        (b"vck_", 12, is_tok_alnum_ud),
        (b"ghp_", 20, is_tok_alnum),
        (b"gho_", 20, is_tok_alnum),
        (b"ghu_", 20, is_tok_alnum),
        (b"ghs_", 20, is_tok_alnum),
        (b"ghr_", 20, is_tok_alnum),
    ];
    for &(prefix, min_tail, pred) in specs {
        if rest.starts_with(prefix) {
            let end = take_while(b, idx + prefix.len(), pred);
            if end - (idx + prefix.len()) >= min_tail {
                return Some(end);
            }
        }
    }
    None
}

fn consume_secret_value(b: &[u8], start: usize) -> (usize, Option<char>) {
    if start >= b.len() {
        return (start, None);
    }
    let first = b[start];
    if first == b'"' || first == b'\'' {
        let mut j = start + 1;
        while j < b.len() {
            if b[j] == b'\\' && j + 1 < b.len() {
                j += 2;
                continue;
            }
            if b[j] == first {
                return (j + 1, Some(first as char));
            }
            j += 1;
        }
        return (j, None);
    }
    let mut j = start;
    while j < b.len()
        && !b[j].is_ascii_whitespace()
        && !matches!(b[j], b',' | b';' | b'&' | b'}' | b']' | b'"' | b'\'')
    {
        j += 1;
    }
    (j, None)
}

fn match_kv_secret_prefix_end(b: &[u8], idx: usize) -> Option<usize> {
    if !is_word_boundary_before(b, idx) {
        return None;
    }
    const KEYS: &[&[u8]] = &[
        b"refresh_token",
        b"session_token",
        b"access_token",
        b"bearer_token",
        b"client_secret",
        b"private_key",
        b"passphrase",
        b"api_secret",
        b"auth_token",
        b"password",
        b"api_key",
        b"api-key",
        b"passwd",
        b"apikey",
        b"secret",
        b"token",
        b"pwd",
    ];
    for &kw in KEYS {
        if !match_ci(b, idx, kw) {
            continue;
        }
        let mut j = idx + kw.len();
        if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
            j += 1;
        }
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        if j < b.len() && (b[j] == b':' || b[j] == b'=') {
            j += 1;
            while j < b.len() && b[j] == b' ' {
                j += 1;
            }
            if j < b.len() {
                return Some(j);
            }
        }
    }
    None
}

fn redact_tts_secrets(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        // 1. URL userinfo (scheme://user:pass@host)
        if b[i..].starts_with(b"://") {
            out.push_str("://");
            i += 3;
            let mut j = i;
            let mut last_at = None;
            while j < b.len()
                && !b[j].is_ascii_whitespace()
                && !matches!(b[j], b'/' | b'?' | b'#' | b'"' | b'\'')
            {
                if b[j] == b'@' {
                    last_at = Some(j);
                }
                j += 1;
            }
            if let Some(at_pos) = last_at
                && b[i..at_pos].contains(&b':')
            {
                out.push_str("[redacted]@");
                i = at_pos + 1;
                continue;
            }
            continue;
        }
        // 2. Key-value secret (password=..., api_key:..., JSON "secret":"...")
        if let Some(val_start) = match_kv_secret_prefix_end(b, i) {
            out.push_str(&text[i..val_start]);
            let (val_end, quote) = consume_secret_value(b, val_start);
            if val_end > val_start {
                if let Some(q) = quote {
                    out.push(q);
                    out.push_str("[redacted]");
                    out.push(q);
                } else {
                    out.push_str("[redacted]");
                }
                i = val_end;
                continue;
            }
        }
        // 3. Bearer / Bearer: / Authorization:Bearer (handles repeated "Bearer Bearer <tok>")
        if is_word_boundary_before(b, i) && match_ci(b, i, b"bearer") {
            let mut sep = i + 6;
            while sep < b.len() && (b[sep] == b' ' || b[sep] == b':') {
                sep += 1;
            }
            if sep > i + 6 && sep < b.len() {
                while match_ci(b, sep, b"bearer") {
                    let next_after = sep + 6;
                    let mut next_sep = next_after;
                    while next_sep < b.len() && (b[next_sep] == b' ' || b[next_sep] == b':') {
                        next_sep += 1;
                    }
                    if next_sep > next_after && next_sep < b.len() {
                        sep = next_sep;
                    } else {
                        break;
                    }
                }
                out.push_str(&text[i..sep]);
                let (val_end, quote) = consume_secret_value(b, sep);
                if val_end > sep {
                    if let Some(q) = quote {
                        out.push(q);
                        out.push_str("[redacted]");
                        out.push(q);
                    } else {
                        out.push_str("[redacted]");
                    }
                    i = val_end;
                    continue;
                }
            }
        }
        // 4. Prefixed API keys, cloud keys, and JWTs anywhere in the text
        if let Some(end) = match_secret_prefix_end(b, i) {
            out.push_str("[redacted]");
            i = end;
            continue;
        }
        // 5. Copy next UTF-8 character safely
        let ch = text[i..].chars().next().expect("valid UTF-8 char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Strips control chars, removes zero-width/bidi chars before redaction (preventing
/// split-token bypasses), strips macOS `say(1)` inline `[[...]]` speech directives,
/// redacts common secret/token shapes in linear time, and collapses whitespace.
pub fn sanitize_tts_text(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for c in raw.chars() {
        if matches!(
            c,
            '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'
        ) {
            continue;
        }
        if c.is_control() {
            cleaned.push(' ');
        } else {
            cleaned.push(c);
        }
    }
    let no_directives = cleaned.replace("[[", " ").replace("]]", " ");
    let collapsed = no_directives.split_whitespace().collect::<Vec<_>>().join(" ");
    redact_tts_secrets(&collapsed).chars().take(MAX_TTS_CHARS).collect()
}

/// Instant-interruptible local OS speech synthesizer.
/// On macOS uses `/usr/bin/say -- <text>` (preventing flag injection) and kills any
/// active child immediately on `stop()` or `Drop` (barge-in / kill-switch).
#[derive(Default)]
pub struct NativeTts {
    child: Mutex<Option<Child>>,
}

impl NativeTts {
    pub fn new() -> Self {
        #[cfg(target_os = "macos")]
        {
            // Warm the macOS voice list asynchronously so first speech never blocks the UI thread.
            let _ = std::thread::Builder::new().name("matedive-tts-warm".to_string()).spawn(|| {
                let _ = cached_macos_voice_list();
            });
        }
        Self::default()
    }

    pub fn is_speaking(&self) -> bool {
        let mut slot = self.child.lock();
        if let Some(ch) = slot.as_mut() {
            match ch.try_wait() {
                Ok(None) => return true,
                _ => {
                    *slot = None;
                }
            }
        }
        false
    }

    pub fn speak(&self, raw: &str) -> Result<(), TtsError> {
        self.speak_with_locale(raw, None)
    }

    pub fn speak_with_locale(&self, raw: &str, locale: Option<Locale>) -> Result<(), TtsError> {
        let text = sanitize_tts_text(raw);
        // Resolve macOS voice BEFORE locking `self.child` so `stop()` / `emergency_stop()`
        // can never block behind a slow `say -v '?'` lookup.
        #[cfg(target_os = "macos")]
        let voice = if text.is_empty() {
            None
        } else {
            let target_locale = detect_speech_locale(&text, locale);
            pick_installed_macos_voice(target_locale, cached_macos_voice_list())
        };
        let mut slot = self.child.lock();
        if let Some(mut prev) = slot.take() {
            let _ = prev.kill();
            let _ = std::thread::Builder::new().name("matedive-tts-reap".to_string()).spawn(
                move || {
                    let _ = prev.wait();
                },
            );
        }
        if text.is_empty() {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("/usr/bin/say");
            if let Some(v) = voice {
                cmd.arg("-v").arg(v);
            }
            let child = cmd
                .arg("--")
                .arg(&text)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| TtsError::Failed(format!("failed to invoke /usr/bin/say: {e}")))?;
            *slot = Some(child);
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (text, locale);
            Err(TtsError::Failed("native TTS unavailable on this platform".to_string()))
        }
    }

    pub fn stop(&self) {
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.kill();
            let _ = std::thread::Builder::new().name("matedive-tts-reap".to_string()).spawn(
                move || {
                    let _ = child.wait();
                },
            );
        }
    }
}

impl Drop for NativeTts {
    fn drop(&mut self) {
        self.stop();
    }
}

/// OpenAI-compatible streaming/binary TTS adapter returning 24kHz PCM16 LE mono bytes.
pub struct OpenAITtsProvider {
    name: String,
    model: String,
    voice: String,
    endpoint: Url,
    api_key: Option<String>,
    client: reqwest::Client,
}

impl OpenAITtsProvider {
    pub fn new(
        base_url: Option<&str>,
        model: impl Into<String>,
        voice: impl Into<String>,
        api_key: Option<SttSecret>,
        timeout_secs: u64,
    ) -> Result<Self, TtsError> {
        let model = model.into().trim().to_string();
        if model.is_empty() {
            return Err(TtsError::Failed("TTS model name must not be empty".to_string()));
        }
        let base_raw = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.openai.com/v1");
        let base = validate_http_url(base_raw).map_err(TtsError::Failed)?;
        let endpoint = Url::parse(&format!("{}/audio/speech", base.as_str().trim_end_matches('/')))
            .map_err(|_| TtsError::Failed("invalid TTS endpoint URL".to_string()))?;
        let client = build_audio_client(&endpoint, timeout_secs).map_err(TtsError::Failed)?;
        let api_key = api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
        Ok(Self {
            name: format!("openai-tts:{model}"),
            model,
            voice: voice.into().trim().to_string(),
            endpoint,
            api_key,
            client,
        })
    }
}

#[async_trait]
impl TtsProvider for OpenAITtsProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn synthesize(&self, text: &str, _locale: Locale) -> Result<Vec<u8>, TtsError> {
        let clean = sanitize_tts_text(text);
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        let body = json!({
            "model": self.model,
            "input": clean,
            "voice": if self.voice.is_empty() { "alloy" } else { &self.voice },
            "response_format": "pcm"
        });
        let mut req = self.client.post(self.endpoint.clone()).json(&body);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| TtsError::Failed(scrub_secret(&e.to_string(), self.api_key.as_deref())))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(TtsError::Failed(format!("HTTP {} redirect blocked", status.as_u16())));
        }
        if !status.is_success() {
            let err = read_error_snippet(resp).await;
            let scrubbed: String =
                scrub_secret(&err, self.api_key.as_deref()).chars().take(240).collect();
            return Err(TtsError::Failed(format!("HTTP {}: {scrubbed}", status.as_u16())));
        }
        read_bounded(resp, MAX_TTS_PCM_BYTES)
            .await
            .map_err(|e| TtsError::Failed(scrub_secret(&e, self.api_key.as_deref())))
    }
}

#[cfg(test)]
mod voice_selection_tests {
    use super::*;

    const SAMPLE_VOICES: &str = "\
Alex                en_US    # Most people recognize me by my voice.
Eddy (Chinese (China mainland)) zh_CN    # 你好！我叫Eddy。
Tingting            zh_CN    # 你好！我叫婷婷。
Meijia              zh_TW    # 你好，我叫美佳。
Kyoko               ja_JP    # こんにちは!
Yuna                ko_KR    # 안녕하세요.
Paulina             es_MX    # ¡Hola!
";

    #[test]
    fn detect_speech_locale_uses_script_then_fallback() {
        assert_eq!(detect_speech_locale("我是 MateDive", Some(Locale::En)), Locale::ZhCn);
        assert_eq!(detect_speech_locale("こんにちは世界", Some(Locale::En)), Locale::Ja);
        assert_eq!(detect_speech_locale("設定", Some(Locale::Ja)), Locale::Ja);
        assert_eq!(detect_speech_locale("안녕하세요", Some(Locale::En)), Locale::Ko);
        assert_eq!(detect_speech_locale("Hola amigo", Some(Locale::Es)), Locale::Es);
        assert_eq!(detect_speech_locale("Hello world", None), Locale::En);
    }

    #[test]
    fn pick_installed_macos_voice_prefers_standard_native_voices() {
        assert_eq!(
            pick_installed_macos_voice(Locale::ZhCn, SAMPLE_VOICES).as_deref(),
            Some("Tingting")
        );
        assert_eq!(pick_installed_macos_voice(Locale::Ja, SAMPLE_VOICES).as_deref(), Some("Kyoko"));
        assert_eq!(pick_installed_macos_voice(Locale::Ko, SAMPLE_VOICES).as_deref(), Some("Yuna"));
        assert_eq!(
            pick_installed_macos_voice(Locale::Es, SAMPLE_VOICES).as_deref(),
            Some("Paulina")
        );
        assert_eq!(pick_installed_macos_voice(Locale::En, SAMPLE_VOICES), None);
        assert_eq!(pick_installed_macos_voice(Locale::ZhCn, "-BadFlag zh_CN # nope\n"), None);
    }
}
