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

/// Strips control chars, Unicode bidi/zero-width chars, and macOS `say(1)` inline
/// `[[...]]` speech directives, collapsing whitespace before capping length.
pub fn sanitize_tts_text(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '\u{200b}'..='\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2060}'..='\u{2069}'
                        | '\u{feff}'
                )
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    let no_directives = cleaned.replace("[[", " ").replace("]]", " ");
    no_directives
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_TTS_CHARS)
        .collect()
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
            let _ = prev.wait();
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
            let _ = child.wait();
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
