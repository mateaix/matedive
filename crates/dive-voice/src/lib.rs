//! Voice pipeline primitives: real `cpal` mic capture (channel 0 discrete mono) &
//! interruptible playback, sample-counted `EnergyVAD` with steady-fan noise-escape
//! and pre-roll, OpenAI-compatible STT/TTS adapters, native instant-stop TTS,
//! 12-language whole-utterance `is_stop`, and `VoiceSession`.

pub mod audio;
pub mod early;
pub mod local_stt;
pub mod pipeline;
pub mod stt;
pub mod tts;
pub mod vad;

pub use audio::{
    AudioDeviceInfo, AudioPlayer, DEFAULT_CAPTURE_RATE, MicCapture, StreamingResampler,
    encode_wav_pcm16, has_default_mic, list_input_devices, resample_pcm16_mono,
};
pub use early::{EarlyTranscriber, normalized_mic_level};
pub use local_stt::{
    LOCAL_STT_CANDIDATES, LocalSttCandidate, discover_from_candidates, discover_local_stt,
};
pub use pipeline::{MAX_UTTERANCE_BYTES, VoiceEvent, VoiceSession};
pub use stt::{MAX_STT_SECS, OpenAISttConfig, OpenAISttProvider, SttSecret};
pub use tts::{NativeTts, OpenAITtsProvider, TtsError, TtsProvider, sanitize_tts_text};
pub use vad::SpeechGateVad;

use async_trait::async_trait;
use std::collections::VecDeque;
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;

pub const SILENCE_DBFS: f64 = -55.0;

#[derive(Debug, Error)]
pub enum SttError {
    #[error("audio too long ({0:.1}s)")]
    AudioTooLong(f64),
    #[error("transcription error: {0}")]
    Failed(String),
}

#[async_trait]
pub trait SttProvider: Send + Sync {
    fn name(&self) -> &str;
    fn is_local(&self) -> bool;
    async fn transcribe(&self, pcm16_le: &[u8], sample_rate: u32) -> Result<String, SttError>;
    async fn transcribe_with_language(
        &self,
        pcm16_le: &[u8],
        sample_rate: u32,
        language: Option<&str>,
    ) -> Result<String, SttError> {
        let _ = language;
        self.transcribe(pcm16_le, sample_rate).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VadEvent {
    Start,
    End { reason: &'static str },
}

pub fn rms_dbfs(pcm16_le: &[u8]) -> f64 {
    let samples = pcm16_le.len() / 2;
    if samples == 0 {
        return -100.0;
    }
    let mut sum_sq = 0.0f64;
    for &chunk in pcm16_le.as_chunks::<2>().0 {
        let s = i16::from_le_bytes(chunk) as f64 / 32768.0;
        sum_sq += s * s;
    }
    let rms = (sum_sq / samples as f64).sqrt();
    if rms <= 1e-6 { -100.0 } else { 20.0 * rms.log10() }
}

pub fn heard_speech(pcm16_le: &[u8], sample_rate: u32) -> bool {
    let bytes_per_30ms = ((sample_rate as usize * 30) / 1000) * 2;
    if bytes_per_30ms == 0 {
        return false;
    }
    pcm16_le.chunks(bytes_per_30ms).any(|c| rms_dbfs(c) > SILENCE_DBFS)
}

/// Adaptive energy VAD with steady-noise escape (solves fan/hum 20s hangs).
pub struct EnergyVad {
    sample_rate: u32,
    pub noise_db: f64,
    active: bool,
    voiced_samples: usize,
    silence_samples: usize,
    utterance_samples: usize,
    peak_db: f64,
    steady_samples: usize,
    steady_lo: f64,
    steady_hi: f64,
    pre_roll: VecDeque<Vec<u8>>,
}

impl EnergyVad {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8000),
            noise_db: -60.0,
            active: false,
            voiced_samples: 0,
            silence_samples: 0,
            utterance_samples: 0,
            peak_db: -100.0,
            steady_samples: 0,
            steady_lo: 0.0,
            steady_hi: 0.0,
            pre_roll: VecDeque::with_capacity(10),
        }
    }

    fn samples_for_ms(&self, ms: usize) -> usize {
        (self.sample_rate as usize * ms) / 1000
    }

    pub fn feed(&mut self, pcm16_le: &[u8]) -> Option<VadEvent> {
        let samples = pcm16_le.len() / 2;
        if samples == 0 {
            return None;
        }
        let db = rms_dbfs(pcm16_le);
        let threshold = (-45.0f64).max(self.noise_db + 12.0);
        let voiced = db > threshold;

        if !self.active {
            if !voiced {
                self.noise_db = 0.95 * self.noise_db + 0.05 * db;
                self.voiced_samples = 0;
                if self.pre_roll.len() >= 10 {
                    self.pre_roll.pop_front();
                }
                self.pre_roll.push_back(pcm16_le.to_vec());
                return None;
            }
            self.voiced_samples += samples;
            if self.voiced_samples >= self.samples_for_ms(90) {
                self.active = true;
                self.silence_samples = 0;
                self.utterance_samples = self.voiced_samples;
                self.peak_db = db;
                self.steady_samples = 0;
                return Some(VadEvent::Start);
            }
            return None;
        }

        self.utterance_samples += samples;
        if db > self.peak_db {
            self.peak_db = db;
        }

        if voiced {
            self.silence_samples = 0;
            // Noise-escape: steady sound >= 10dB below peak within a 6dB band for 750ms
            if db <= self.peak_db - 10.0 {
                if self.steady_samples == 0 {
                    self.steady_lo = db;
                    self.steady_hi = db;
                    self.steady_samples = samples;
                } else {
                    let lo = self.steady_lo.min(db);
                    let hi = self.steady_hi.max(db);
                    if hi - lo <= 6.0 {
                        self.steady_lo = lo;
                        self.steady_hi = hi;
                        self.steady_samples += samples;
                    } else {
                        self.steady_lo = db;
                        self.steady_hi = db;
                        self.steady_samples = samples;
                    }
                }
                if self.steady_samples >= self.samples_for_ms(750) {
                    self.noise_db = self.noise_db.max(self.steady_hi);
                    self.reset_active();
                    return Some(VadEvent::End { reason: "noise_escape" });
                }
            } else {
                self.steady_samples = 0;
            }
        } else {
            self.steady_samples = 0;
            self.silence_samples += samples;
            if self.silence_samples >= self.samples_for_ms(500) {
                self.reset_active();
                return Some(VadEvent::End { reason: "hangover" });
            }
        }

        if self.utterance_samples >= self.samples_for_ms(20_000) {
            self.reset_active();
            return Some(VadEvent::End { reason: "max_length" });
        }
        None
    }

    pub fn take_pre_roll(&mut self) -> Vec<u8> {
        let total: usize = self.pre_roll.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(total);
        while let Some(chunk) = self.pre_roll.pop_front() {
            out.extend_from_slice(&chunk);
        }
        out
    }

    fn reset_active(&mut self) {
        self.active = false;
        self.voiced_samples = 0;
        self.silence_samples = 0;
        self.utterance_samples = 0;
        self.peak_db = -100.0;
        self.steady_samples = 0;
    }
}

/// Trims leading and trailing silence/steady-fan air using `SpeechGateVad` (Goertzel
/// 300–3400 Hz speech band + ZCR + adaptive noise floor) while keeping the ~300ms pre-roll
/// + onset frames before the first `VadEvent::Start` and preserving ALL speech across
///   mid-sentence pauses (>450ms).
///
/// Falls back cleanly to the original PCM if speech was too brief to trip `SpeechGateVad`.
pub fn trim_silence_with_vad(pcm16_le: &[u8], sample_rate: u32) -> (Vec<u8>, Option<&'static str>) {
    let rate = sample_rate.max(8000);
    let chunk_bytes = ((rate as usize * 30) / 1000) * 2;
    let preroll_bytes = ((rate as usize * 420) / 1000) * 2; // 300ms pre-roll + 90ms onset + 30ms margin
    if chunk_bytes == 0 || pcm16_le.len() < chunk_bytes {
        return (pcm16_le.to_vec(), None);
    }
    let mut vad = SpeechGateVad::new(rate);
    let mut first_start: Option<usize> = None;
    let mut last_end: Option<usize> = None;
    let mut last_reason: Option<&'static str> = None;
    let mut active = false;
    let mut offset = 0usize;
    for chunk in pcm16_le.chunks(chunk_bytes) {
        let even = chunk.len() & !1;
        if even == 0 {
            break;
        }
        let slice = &chunk[..even];
        match vad.feed(slice) {
            Some(VadEvent::Start) => {
                active = true;
                if first_start.is_none() {
                    first_start = Some(offset.saturating_sub(preroll_bytes) & !1);
                }
            }
            Some(VadEvent::End { reason }) => {
                active = false;
                last_end = Some((offset + even).min(pcm16_le.len()));
                last_reason = Some(reason);
            }
            None => {}
        }
        offset += even;
    }
    let Some(start) = first_start else {
        return (pcm16_le.to_vec(), None);
    };
    let end = if active { pcm16_le.len() & !1 } else { last_end.unwrap_or(pcm16_le.len() & !1) };
    let end = end.max(start);
    let reason = if end < (pcm16_le.len() & !1) { last_reason } else { None };
    (pcm16_le[start..end].to_vec(), reason)
}

fn strip_angle_pipe_tags(raw: &str) -> String {
    // Strips SenseVoice / ASR metadata tags like `<|zh|>`, `<|NEUTRAL|>`, `<|Speech|>` in O(n).
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<|") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("|>") {
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

pub fn clean_transcript(raw: &str) -> String {
    let mut s = strip_angle_pipe_tags(raw.trim());
    for tag in [
        "[BLANK_AUDIO]",
        "[MUSIC]",
        "[APPLAUSE]",
        "(silence)",
        "(music)",
        "(applause)",
        "(coughing)",
        "*laughs*",
        "♪",
        "♫",
    ] {
        s = s.replace(tag, "");
    }
    let cleaned = s.trim().to_string();
    if cleaned.chars().any(char::is_alphanumeric) { cleaned } else { String::new() }
}

const VOICE_FILLERS: &[&str] = &[
    "嗯", "啊", "呃", "哦", "唉", "喂", "嗯嗯", "啊啊", "ん", "あ", "えー", "음", "어", "아", "uh",
    "um", "hm", "hmm", "ah", "oh", "er", "mm",
];

fn is_target_script_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || ('\u{00C0}'..='\u{024F}').contains(&c) // Latin extended (Spanish accents, etc.)
        || ('\u{3400}'..='\u{4DBF}').contains(&c) // CJK Ext A
        || ('\u{4E00}'..='\u{9FFF}').contains(&c) // CJK Unified
        || ('\u{3040}'..='\u{30FF}').contains(&c) // Hiragana / Katakana
        || ('\u{1100}'..='\u{11FF}').contains(&c) // Hangul Jamo
        || ('\u{3130}'..='\u{318F}').contains(&c) // Hangul Compatibility Jamo
        || ('\u{AC00}'..='\u{D7AF}').contains(&c) // Hangul Syllables
        || ('\u{FF10}'..='\u{FF19}').contains(&c) // Fullwidth digits
        || ('\u{FF21}'..='\u{FF5A}').contains(&c) // Fullwidth Latin
}

/// Returns `true` for hesitation-only fillers or short non-target-script ASR hallucinations
/// induced by background music/noise. Preserves valid short commands (`ok`, `yes`, `停`, `はい`, `네`).
pub fn is_voice_filler_or_hallucination(text: &str) -> bool {
    let trimmed = text.trim().trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '。' | '，' | '！' | '？' | ',' | '.' | '!' | '?' | '…' | '~' | '～' | '、' | '·'
            )
    });
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();
    if VOICE_FILLERS.contains(&lower.as_str()) {
        return true;
    }
    trimmed.chars().count() <= 18 && !trimmed.chars().any(is_target_script_char)
}

/// Cleans ASR tags and discards pure fillers / background-music hallucinations.
pub fn clean_and_filter_transcript(raw: &str) -> String {
    let cleaned = clean_transcript(raw);
    if cleaned.is_empty() || is_voice_filler_or_hallucination(&cleaned) {
        String::new()
    } else {
        cleaned
    }
}

const STOP_WORDS: &[&str] = &[
    "stop",
    "cancel",
    "abort",
    "halt",
    "quit",
    "nevermind",
    "never mind",
    "停",
    "停止",
    "取消",
    "算了",
    "別做了",
    "别做了",
    "ストップ",
    "停止して",
    "やめて",
    "キャンセル",
    "멈춰",
    "중지",
    "취소",
    "detente",
    "para",
    "alto",
    "cancelar",
    "arrete",
    "stoppe",
    "annuler",
    "stopp",
    "abbrechen",
    "pare",
    "parem",
    "стоп",
    "хватит",
    "отмена",
    "توقف",
    "إلغاء",
    "रुको",
    "बंद",
];

/// Whole-utterance stop-word detector (so "stop the timer" stays a task, while "hey stop" stops).
pub fn is_stop(raw: &str) -> bool {
    let folded: String = raw
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .nfc()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect::<String>()
        .to_lowercase();
    let mut words: Vec<&str> = folded.split_whitespace().collect();
    while let Some(&first) = words.first() {
        if matches!(first, "hey" | "ok" | "okay" | "please" | "matedive" | "freefall") {
            words.remove(0);
        } else {
            break;
        }
    }
    if words.is_empty() {
        return false;
    }
    let joined = words.join(" ");
    if STOP_WORDS.contains(&joined.as_str()) {
        return true;
    }
    // Accept 2-3x repetitions like "stop stop"
    words.len() <= 3 && words.iter().all(|w| STOP_WORDS.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_pcm(amp: f32, ms: usize, rate: u32) -> Vec<u8> {
        let count = (rate as usize * ms) / 1000;
        let mut out = Vec::with_capacity(count * 2);
        for i in 0..count {
            let v = ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * amp * 32767.0)
                as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    #[test]
    fn vad_noise_escape_ends_steady_fan() {
        let mut vad = EnergyVad::new(16_000);
        let speech = tone_pcm(0.5, 120, 16_000);
        assert_eq!(vad.feed(&speech), Some(VadEvent::Start));
        let fan = tone_pcm(0.08, 200, 16_000);
        let mut ended = None;
        for _ in 0..6 {
            if let Some(ev) = vad.feed(&fan) {
                ended = Some(ev);
                break;
            }
        }
        assert_eq!(ended, Some(VadEvent::End { reason: "noise_escape" }));
    }

    #[test]
    fn trim_silence_with_vad_keeps_preroll_and_cuts_trailing_air() {
        let rate = 16_000;
        let mut pcm = Vec::new();
        // 1.5s leading silence + 300ms speech + 1.5s trailing silence
        pcm.extend_from_slice(&vec![0u8; (rate * 3 / 2) * 2]);
        pcm.extend_from_slice(&tone_pcm(0.5, 300, rate as u32));
        pcm.extend_from_slice(&vec![0u8; (rate * 3 / 2) * 2]);
        let (trimmed, reason) = trim_silence_with_vad(&pcm, rate as u32);
        assert_eq!(reason, Some("hangover"));
        assert!(trimmed.len() < pcm.len() / 2);
        assert!(heard_speech(&trimmed, rate as u32));

        // Mid-sentence 700ms pause must preserve BOTH clauses while trimming outer silence.
        let mut two_clause = Vec::new();
        two_clause.extend_from_slice(&vec![0u8; rate * 2]); // 1.0s leading silence
        two_clause.extend_from_slice(&tone_pcm(0.5, 240, rate as u32));
        two_clause.extend_from_slice(&vec![0u8; (rate * 7 / 10) * 2]); // 700ms pause
        two_clause.extend_from_slice(&tone_pcm(0.5, 240, rate as u32));
        two_clause.extend_from_slice(&vec![0u8; (rate * 3 / 2) * 2]); // 1.5s trailing silence
        let (kept, r2) = trim_silence_with_vad(&two_clause, rate as u32);
        assert_eq!(r2, Some("hangover"));
        // Must still contain > 1.18s (240 + 700 + 240 ms) so clause 2 was NOT dropped.
        assert!(kept.len() >= ((rate * 115 / 100) * 2));
        assert!(kept.len() < two_clause.len());
    }

    #[test]
    fn whole_utterance_stop_detection() {
        assert!(is_stop("Hey MateDive, stop!"));
        assert!(is_stop("stop stop"));
        assert!(is_stop("停止"));
        assert!(is_stop("やめて"));
        assert!(is_stop("멈춰"));
        assert!(is_stop("취소"));
        assert!(!is_stop("stop the timer in 5 minutes"));
        assert_eq!(clean_transcript("[BLANK_AUDIO]  "), "");
        assert_eq!(clean_transcript("<|zh|><|NEUTRAL|>打开设置<|EMO_UNKNOWN|>"), "打开设置");
        assert_eq!(clean_transcript("[MUSIC] hello (applause)"), "hello");
        assert_eq!(clean_and_filter_transcript("嗯。"), "");
        assert_eq!(clean_and_filter_transcript("uh..."), "");
        assert_eq!(clean_and_filter_transcript("नमस्ते"), "");
        assert_eq!(clean_and_filter_transcript("ok"), "ok");
        assert_eq!(clean_and_filter_transcript("yes"), "yes");
        assert_eq!(clean_and_filter_transcript("停"), "停");
        assert_eq!(clean_and_filter_transcript("sí"), "sí");
        assert_eq!(clean_and_filter_transcript("はい"), "はい");
        assert_eq!(clean_and_filter_transcript("うん"), "うん");
        assert_eq!(clean_and_filter_transcript("네"), "네");
    }

    struct MockStt(String);

    #[async_trait]
    impl SttProvider for MockStt {
        fn name(&self) -> &str {
            "mock"
        }
        fn is_local(&self) -> bool {
            true
        }
        async fn transcribe(
            &self,
            _pcm16_le: &[u8],
            _sample_rate: u32,
        ) -> Result<String, SttError> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn wav_header_and_preroll_work() {
        let pcm = vec![1u8, 0, 2, 0, 3]; // odd byte dropped cleanly
        let wav = encode_wav_pcm16(&pcm, 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + 4);

        let mut vad = EnergyVad::new(16_000);
        let quiet = vec![0u8; 320];
        assert_eq!(vad.feed(&quiet), None);
        let pre = vad.take_pre_roll();
        assert_eq!(pre.len(), 320);
        assert!(vad.take_pre_roll().is_empty());
    }

    #[tokio::test]
    async fn voice_session_ptt_stop_and_max_cap() {
        let mut sess = VoiceSession::new(16_000, std::sync::Arc::new(MockStt("停止".into())));
        sess.begin_ptt();
        let speech = tone_pcm(0.4, 150, 16_000);
        sess.push_ptt_pcm(&speech);
        assert_eq!(sess.finish_ptt().await, VoiceEvent::StopDetected { transcript: "停止".into() });

        // Silent buffer never calls STT
        sess.begin_ptt();
        sess.push_ptt_pcm(&vec![0u8; 3200]);
        assert_eq!(sess.finish_ptt().await, VoiceEvent::Silence);

        // Sanitizer strips control chars, bidi overrides, and macOS say(1) inline directives
        assert_eq!(
            sanitize_tts_text("hello\n\x07\u{202e}[[slnc 900]]world"),
            "hello slnc 900 world"
        );
        // UTF-8 multibyte whitespace after auth prefix must never panic in scrub_secret
        let s = stt::scrub_secret("Bearer \u{00a0}Authorization: Bearer tok-xyz", None);
        assert!(!s.contains("tok-xyz"));
    }

    #[tokio::test]
    async fn openai_stt_and_tts_loopback_and_ssrf_guards() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // Remote plaintext http:// must be rejected
        let bad_cfg = OpenAISttConfig {
            base_url: Some("http://evil.example.com/v1".into()),
            model: "whisper-1".into(),
            api_key: None,
            language: None,
            timeout_secs: 10,
        };
        assert!(OpenAISttProvider::new(bad_cfg).is_err());

        // Loopback multipart STT server
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            let mut need = 0usize;
            let mut hend = None;
            loop {
                let n = sock.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                if hend.is_none()
                    && let Some(p) = req.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    hend = Some(p + 4);
                    let hdr = String::from_utf8_lossy(&req[..p]);
                    for l in hdr.lines() {
                        if let Some(v) = l
                            .to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|s| s.trim().parse::<usize>().ok())
                        {
                            need = v;
                        }
                    }
                }
                if let Some(h) = hend
                    && req.len() >= h + need
                {
                    break;
                }
            }
            let body = "{\"text\":\"open safari [BLANK_AUDIO]\"}";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&req).to_string()
        });

        let stt = OpenAISttProvider::new(OpenAISttConfig {
            base_url: Some(format!("http://{addr}/v1")),
            model: "whisper-1".into(),
            api_key: Some(SttSecret::new("sk-stt-test-1234")),
            language: Some("en".into()),
            timeout_secs: 15,
        })
        .unwrap();
        let text = stt.transcribe(&tone_pcm(0.3, 100, 16_000), 16_000).await.unwrap();
        assert_eq!(text, "open safari");
        let raw_req = srv.await.unwrap();
        assert!(raw_req.starts_with("POST /v1/audio/transcriptions HTTP/1.1"));
        assert!(raw_req.to_ascii_lowercase().contains("multipart/form-data"));
        assert!(raw_req.to_ascii_lowercase().contains("authorization: bearer sk-stt-test-1234"));

        // TTS redirect block + secret scrubbing
        let l2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a2 = l2.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = l2.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 307 Temporary Redirect\r\nLocation: http://169.254.169.254/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        });
        let tts = OpenAITtsProvider::new(
            Some(&format!("http://{a2}/v1")),
            "tts-1",
            "alloy",
            Some(SttSecret::new("sk-tts-secret")),
            10,
        )
        .unwrap();
        let err = tts.synthesize("hi", dive_protocol::Locale::En).await.unwrap_err();
        assert!(err.to_string().contains("redirect blocked"));
    }
}
