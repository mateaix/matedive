//! Voice pipeline primitives: sample-counted `EnergyVAD` with steady-fan
//! noise-escape endpointing, `heard_speech`, `clean_transcript`, 12-language
//! whole-utterance `is_stop`, and `SttProvider` trait.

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
    for chunk in pcm16_le.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f64 / 32768.0;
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

    fn reset_active(&mut self) {
        self.active = false;
        self.voiced_samples = 0;
        self.silence_samples = 0;
        self.utterance_samples = 0;
        self.peak_db = -100.0;
        self.steady_samples = 0;
    }
}

pub fn clean_transcript(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for tag in ["[BLANK_AUDIO]", "(silence)", "(coughing)", "*laughs*", "♪", "♫"] {
        s = s.replace(tag, "");
    }
    let cleaned = s.trim().to_string();
    if cleaned.chars().any(char::is_alphanumeric) { cleaned } else { String::new() }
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
    fn whole_utterance_stop_detection() {
        assert!(is_stop("Hey MateDive, stop!"));
        assert!(is_stop("stop stop"));
        assert!(is_stop("停止"));
        assert!(is_stop("やめて"));
        assert!(is_stop("멈춰"));
        assert!(is_stop("취소"));
        assert!(!is_stop("stop the timer in 5 minutes"));
        assert_eq!(clean_transcript("[BLANK_AUDIO]  "), "");
    }
}
