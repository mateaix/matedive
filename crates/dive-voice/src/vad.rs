//! Pure-Rust, zero-FFI dual-feature voice activity detector combining adaptive
//! noise-floor RMS dBFS, zero-crossing rate (ZCR), and Goertzel speech-band
//! (300–3400 Hz) energy ratio to suppress keyboard clicks, desk thumps, fan hum,
//! and quiet residual speaker echo after AEC.

use crate::{VadEvent, rms_dbfs};

const SPEECH_PROBES_HZ: &[f64] = &[450.0, 900.0, 1600.0, 2600.0];
const NOISE_PROBES_HZ: &[f64] = &[100.0, 5200.0];
const MIN_NEAR_FIELD_DBFS: f64 = -50.0;
const MIN_ZCR: f64 = 0.015;
const MAX_ZCR: f64 = 0.36;
const MIN_SPEECH_SCORE: f64 = 0.48;

fn pcm16_to_f32(pcm16_le: &[u8]) -> Vec<f32> {
    pcm16_le.as_chunks::<2>().0.iter().map(|&b| i16::from_le_bytes(b) as f32 / 32768.0).collect()
}

fn zero_crossing_rate(samples: &[f32]) -> f64 {
    if samples.len() < 2 {
        return 0.0;
    }
    let mut crossings = 0usize;
    for w in samples.windows(2) {
        if (w[0] >= 0.0) != (w[1] >= 0.0) {
            crossings += 1;
        }
    }
    crossings as f64 / (samples.len() - 1) as f64
}

fn goertzel_power(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    if samples.is_empty() || sample_rate <= 0.0 || freq_hz <= 0.0 || freq_hz >= sample_rate * 0.5 {
        return 0.0;
    }
    let omega = std::f64::consts::TAU * freq_hz / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut q1 = 0.0_f64;
    let mut q2 = 0.0_f64;
    for &x in samples {
        let q0 = coeff * q1 - q2 + x as f64;
        q2 = q1;
        q1 = q0;
    }
    let power = q1 * q1 + q2 * q2 - coeff * q1 * q2;
    (power.max(0.0)) / (samples.len() as f64).max(1.0)
}

/// Adaptive speech-gate VAD combining RMS energy, ZCR, and Goertzel band ratio.
pub struct SpeechGateVad {
    sample_rate: u32,
    hangover_ms: usize,
    pub noise_db: f64,
    active: bool,
    voiced_samples: usize,
    silence_samples: usize,
    utterance_samples: usize,
    peak_db: f64,
    steady_samples: usize,
    steady_lo: f64,
    steady_hi: f64,
}

impl SpeechGateVad {
    pub fn new(sample_rate: u32) -> Self {
        Self::with_hangover_ms(sample_rate, 450)
    }

    pub fn with_hangover_ms(sample_rate: u32, hangover_ms: usize) -> Self {
        Self {
            sample_rate: sample_rate.clamp(8_000, 192_000),
            hangover_ms: hangover_ms.clamp(250, 4_000),
            noise_db: -60.0,
            active: false,
            voiced_samples: 0,
            silence_samples: 0,
            utterance_samples: 0,
            peak_db: -100.0,
            steady_samples: 0,
            steady_lo: 0.0,
            steady_hi: 0.0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.voiced_samples = 0;
        self.silence_samples = 0;
        self.utterance_samples = 0;
        self.peak_db = -100.0;
        self.steady_samples = 0;
    }

    fn samples_for_ms(&self, ms: usize) -> usize {
        (self.sample_rate as usize * ms) / 1000
    }

    /// Computes a `[0.0, 1.0]` speech likelihood score for one PCM16-LE mono chunk.
    pub fn speech_score(&self, pcm16_le: &[u8]) -> f64 {
        let samples = pcm16_to_f32(pcm16_le);
        if samples.len() < 16 {
            return 0.0;
        }
        let db = rms_dbfs(pcm16_le);
        if db < MIN_NEAR_FIELD_DBFS {
            return 0.0;
        }
        let snr = db - self.noise_db;
        let energy_score = ((snr - 6.0) / 14.0).clamp(0.0, 1.0);

        let zcr = zero_crossing_rate(&samples);
        let zcr_score = if (MIN_ZCR..=MAX_ZCR).contains(&zcr) { 1.0 } else { 0.1 };

        let sr = self.sample_rate as f64;
        let speech_pow: f64 =
            SPEECH_PROBES_HZ.iter().map(|&f| goertzel_power(&samples, f, sr)).sum();
        let noise_pow: f64 = NOISE_PROBES_HZ.iter().map(|&f| goertzel_power(&samples, f, sr)).sum();
        let total_pow = speech_pow + noise_pow + 1e-12;
        let band_ratio = (speech_pow / total_pow).clamp(0.0, 1.0);

        (0.45 * energy_score + 0.30 * band_ratio + 0.25 * zcr_score).clamp(0.0, 1.0)
    }

    /// Returns `true` when the chunk meets the same energy + speech-band criteria as onset.
    pub fn is_voiced_chunk(&self, pcm16_le: &[u8]) -> bool {
        let db = rms_dbfs(pcm16_le);
        let threshold_db = MIN_NEAR_FIELD_DBFS.max(self.noise_db + 10.0);
        db >= threshold_db && self.speech_score(pcm16_le) >= MIN_SPEECH_SCORE
    }

    /// Feeds PCM16-LE mono audio into the speech gate state machine and returns
    /// `(chunk_voiced, event)` in a single DSP pass.
    pub fn feed_with_voiced(&mut self, pcm16_le: &[u8]) -> (bool, Option<VadEvent>) {
        let samples = pcm16_le.len() / 2;
        if samples == 0 {
            return (false, None);
        }
        let db = rms_dbfs(pcm16_le);
        let score = self.speech_score(pcm16_le);
        let threshold_db = MIN_NEAR_FIELD_DBFS.max(self.noise_db + 10.0);
        let voiced = db >= threshold_db && score >= MIN_SPEECH_SCORE;
        let ev = self.advance_state(samples, db, threshold_db, voiced);
        (voiced, ev)
    }

    /// Feeds PCM16-LE mono audio into the speech gate state machine.
    pub fn feed(&mut self, pcm16_le: &[u8]) -> Option<VadEvent> {
        self.feed_with_voiced(pcm16_le).1
    }

    fn advance_state(
        &mut self,
        samples: usize,
        db: f64,
        threshold_db: f64,
        voiced: bool,
    ) -> Option<VadEvent> {
        if !self.active {
            if !voiced {
                // Track ambient floor slowly so brief pauses don't pull noise floor up.
                if db < threshold_db + 3.0 {
                    self.noise_db = 0.96 * self.noise_db + 0.04 * db;
                }
                self.voiced_samples = 0;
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
            // Steady-noise escape (fan / AC hum >= 10 dB below peak for 750ms).
            if db <= self.peak_db - 10.0 {
                if self.steady_samples == 0 {
                    self.steady_lo = db;
                    self.steady_hi = db;
                    self.steady_samples = samples;
                } else {
                    self.steady_lo = self.steady_lo.min(db);
                    self.steady_hi = self.steady_hi.max(db);
                    if self.steady_hi - self.steady_lo <= 6.0 {
                        self.steady_samples += samples;
                        if self.steady_samples >= self.samples_for_ms(750) {
                            let new_floor = self.steady_hi.max(self.noise_db);
                            self.reset();
                            self.noise_db = new_floor;
                            return Some(VadEvent::End { reason: "steady_noise" });
                        }
                    } else {
                        self.steady_lo = db;
                        self.steady_hi = db;
                        self.steady_samples = samples;
                    }
                }
            } else {
                self.steady_samples = 0;
            }
        } else {
            self.steady_samples = 0;
            self.silence_samples += samples;
            if self.silence_samples >= self.samples_for_ms(self.hangover_ms) {
                self.reset();
                return Some(VadEvent::End { reason: "hangover" });
            }
        }
        if self.utterance_samples >= self.samples_for_ms(55_000) {
            self.reset();
            return Some(VadEvent::End { reason: "max_duration" });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_pcm(freq_hz: f32, amp: f32, ms: usize, rate: u32) -> Vec<u8> {
        let count = (rate as usize * ms) / 1000;
        let mut out = Vec::with_capacity(count * 2);
        for i in 0..count {
            let v = ((i as f32 * freq_hz * std::f32::consts::TAU / rate as f32).sin()
                * amp
                * 32767.0) as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    #[test]
    fn detects_speech_band_tone_and_ends_on_hangover() {
        let mut vad = SpeechGateVad::new(16_000);
        let speech_chunk = sine_pcm(900.0, 0.25, 30, 16_000);
        assert!(vad.speech_score(&speech_chunk) >= MIN_SPEECH_SCORE);

        let mut started = false;
        for _ in 0..5 {
            if vad.feed(&speech_chunk) == Some(VadEvent::Start) {
                started = true;
            }
        }
        assert!(started && vad.is_active());

        let silence = vec![0u8; 960];
        let mut ended = None;
        for _ in 0..20 {
            if let Some(ev) = vad.feed(&silence) {
                ended = Some(ev);
                break;
            }
        }
        assert_eq!(ended, Some(VadEvent::End { reason: "hangover" }));
        assert!(!vad.is_active());
    }

    #[test]
    fn custom_hangover_tolerates_mid_sentence_pause_then_ends() {
        let mut vad = SpeechGateVad::with_hangover_ms(16_000, 1150);
        let speech_chunk = sine_pcm(900.0, 0.25, 30, 16_000);
        let silence_chunk = vec![0u8; 16_000 * 2 * 30 / 1000];

        let mut started = false;
        for _ in 0..5 {
            if vad.feed(&speech_chunk) == Some(VadEvent::Start) {
                started = true;
            }
        }
        assert!(started && vad.is_active());

        // 600ms mid-sentence pause (20 * 30ms) must NOT end a 1150ms conversational VAD.
        for i in 0..20 {
            assert_eq!(
                vad.feed(&silence_chunk),
                None,
                "unexpected end at {}ms pause",
                (i + 1) * 30
            );
        }
        // Resume speaking — resets silence hangover cleanly.
        assert_eq!(vad.feed(&speech_chunk), None);

        // 1200ms silence (40 * 30ms) must emit End("hangover").
        let mut ended = None;
        for _ in 0..40 {
            if let Some(ev) = vad.feed(&silence_chunk) {
                ended = Some(ev);
                break;
            }
        }
        assert_eq!(ended, Some(VadEvent::End { reason: "hangover" }));
        assert!(!vad.is_active());
    }

    #[test]
    fn rejects_low_rumble_high_hiss_and_quiet_echo() {
        let mut vad = SpeechGateVad::new(16_000);
        let rumble = sine_pcm(100.0, 0.25, 30, 16_000);
        let hiss = sine_pcm(5200.0, 0.25, 30, 16_000);
        let quiet_echo = sine_pcm(900.0, 0.001, 30, 16_000);

        assert!(vad.speech_score(&rumble) < MIN_SPEECH_SCORE);
        assert!(vad.speech_score(&hiss) < MIN_SPEECH_SCORE);
        assert_eq!(vad.speech_score(&quiet_echo), 0.0);

        for chunk in [&rumble, &hiss, &quiet_echo] {
            for _ in 0..6 {
                assert_ne!(vad.feed(chunk), Some(VadEvent::Start));
            }
            vad.reset();
        }
    }
}
