use crate::{SILENCE_DBFS, SpeechGateVad, VadEvent, rms_dbfs};

/// Maps PCM16-LE RMS energy from `[SILENCE_DBFS, -10 dBFS]` onto `[0.0, 1.0]` for UI/cursor metering.
pub fn normalized_mic_level(pcm16_le: &[u8]) -> f64 {
    let db = rms_dbfs(pcm16_le);
    if !db.is_finite() || db <= SILENCE_DBFS {
        return 0.0;
    }
    ((db - SILENCE_DBFS) / (-10.0 - SILENCE_DBFS)).clamp(0.0, 1.0)
}

/// Tracks live `SpeechGateVad` state across incoming push-to-talk PCM chunks to fire
/// a single speculative STT request on a clean hangover speech pause (>= 300ms voiced audio).
/// Uses monotonic `spec_id` keys and invalidates immediately on ANY subsequent voiced 30ms chunk.
pub struct EarlyTranscriber {
    sample_rate: u32,
    vad: SpeechGateVad,
    in_speech: bool,
    voiced_bytes: usize,
    min_speech_bytes: usize,
    next_spec_id: u64,
    active_spec_id: Option<u64>,
    speculated_text: Option<String>,
}

impl EarlyTranscriber {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.clamp(8_000, 192_000);
        // 300ms of PCM16 mono audio.
        let min_speech_bytes = ((rate as usize * 300) / 1000) * 2;
        Self {
            sample_rate: rate,
            vad: SpeechGateVad::new(rate),
            in_speech: false,
            voiced_bytes: 0,
            min_speech_bytes,
            next_spec_id: 0,
            active_spec_id: None,
            speculated_text: None,
        }
    }

    pub fn reset(&mut self) {
        self.vad = SpeechGateVad::new(self.sample_rate);
        self.in_speech = false;
        self.voiced_bytes = 0;
        self.next_spec_id = self.next_spec_id.wrapping_add(1);
        self.active_spec_id = None;
        self.speculated_text = None;
    }

    /// Feeds incoming PCM16-LE audio. Returns `true` when a clean hangover pause occurred
    /// after >= 300ms of voiced speech in that utterance and no speculation is active.
    pub fn feed(&mut self, pcm16_le: &[u8]) -> bool {
        let chunk_bytes = ((self.sample_rate as usize * 30) / 1000) * 2;
        if chunk_bytes == 0 {
            return false;
        }
        let mut should_speculate = false;
        for chunk in pcm16_le.chunks(chunk_bytes) {
            let even = chunk.len() & !1;
            if even == 0 {
                break;
            }
            let slice = &chunk[..even];
            let (chunk_voiced, vad_ev) = self.vad.feed_with_voiced(slice);
            // Invalidate immediately on ANY voiced 30ms chunk after speculation (catches <90ms words).
            if chunk_voiced && self.active_spec_id.is_some() {
                self.active_spec_id = None;
                self.speculated_text = None;
                should_speculate = false;
            }
            match vad_ev {
                Some(VadEvent::Start) => {
                    self.in_speech = true;
                    // Include the ~90ms onset window that triggered VadEvent::Start.
                    self.voiced_bytes += ((self.sample_rate as usize * 90) / 1000) * 2;
                    if self.active_spec_id.is_some() {
                        self.active_spec_id = None;
                        self.speculated_text = None;
                    }
                    should_speculate = false;
                }
                Some(VadEvent::End { reason }) => {
                    let utterance_voiced = self.voiced_bytes;
                    self.in_speech = false;
                    self.voiced_bytes = 0;
                    if reason == "hangover"
                        && utterance_voiced >= self.min_speech_bytes
                        && self.active_spec_id.is_none()
                    {
                        should_speculate = true;
                    }
                }
                None => {
                    if self.in_speech && chunk_voiced {
                        self.voiced_bytes += even;
                    }
                }
            }
        }
        should_speculate
    }

    pub fn mark_speculated(&mut self) -> u64 {
        self.next_spec_id = self.next_spec_id.wrapping_add(1);
        let id = self.next_spec_id;
        self.active_spec_id = Some(id);
        self.speculated_text = None;
        id
    }

    pub fn has_active_speculation(&self) -> bool {
        self.active_spec_id.is_some()
    }

    pub fn store_result(&mut self, spec_id: u64, text: String) -> bool {
        if self.active_spec_id == Some(spec_id) {
            self.speculated_text = Some(text);
            true
        } else {
            false
        }
    }

    pub fn clear_speculation(&mut self, spec_id: u64) {
        if self.active_spec_id == Some(spec_id) {
            self.active_spec_id = None;
            self.speculated_text = None;
        }
    }

    /// Returns the cached speculative transcript ONLY if no voiced chunk arrived since speculation.
    pub fn take_valid_result(&mut self) -> Option<String> {
        if self.active_spec_id.is_some() && !self.in_speech {
            self.active_spec_id = None;
            return self.speculated_text.take();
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

    fn tone_pcm(amp: f32, ms: usize, rate: u32) -> Vec<u8> {
        sine_pcm(440.0, amp, ms, rate)
    }

    #[test]
    fn mic_level_maps_silence_mid_and_loud_cleanly() {
        let silence = vec![0u8; 960];
        let mid = tone_pcm(0.05, 30, 16_000);
        let loud = tone_pcm(0.9, 30, 16_000);
        assert_eq!(normalized_mic_level(&silence), 0.0);
        let m = normalized_mic_level(&mid);
        assert!(m > 0.3 && m < 0.9, "unexpected mid level: {m}");
        assert_eq!(normalized_mic_level(&loud), 1.0);
    }

    #[test]
    fn early_transcriber_speculates_on_hangover_and_invalidates_on_short_burst() {
        let rate = 16_000u32;
        let mut et = EarlyTranscriber::new(rate);
        // Low-frequency rumble (100 Hz) and high-frequency hiss (5200 Hz) must NOT speculate.
        assert!(!et.feed(&sine_pcm(100.0, 0.5, 450, rate)));
        assert!(!et.feed(&vec![0u8; (rate as usize * 6 / 10) * 2]));
        assert!(!et.feed(&sine_pcm(5200.0, 0.5, 450, rate)));
        assert!(!et.feed(&vec![0u8; (rate as usize * 6 / 10) * 2]));

        // Short audio (< 300ms) followed by silence must NOT speculate.
        et.reset();
        assert!(!et.feed(&tone_pcm(0.5, 180, rate)));
        assert!(!et.feed(&vec![0u8; (rate as usize * 6 / 10) * 2]));
        // Another short click after pause must NOT accumulate across pauses.
        assert!(!et.feed(&tone_pcm(0.5, 180, rate)));
        assert!(!et.feed(&vec![0u8; (rate as usize * 6 / 10) * 2]));

        // Clean pause after 450ms speech triggers speculation once.
        et.reset();
        assert!(!et.feed(&tone_pcm(0.5, 450, rate)));
        assert!(et.feed(&vec![0u8; (rate as usize * 6 / 10) * 2]));
        let id1 = et.mark_speculated();
        et.store_result(id1, "open settings".into());
        assert_eq!(et.take_valid_result().as_deref(), Some("open settings"));

        // Brief 60ms trailing voiced burst (< 90ms Start window) STILL invalidates cached result.
        et.reset();
        let _ = et.feed(&tone_pcm(0.5, 450, rate));
        assert!(et.feed(&vec![0u8; (rate as usize * 6 / 10) * 2]));
        let id2 = et.mark_speculated();
        et.store_result(id2, "stale clause".into());
        let _ = et.feed(&tone_pcm(0.5, 60, rate));
        assert!(et.take_valid_result().is_none());

        // Stale spec_id from prior utterance cannot overwrite new utterance.
        et.reset();
        let _ = et.feed(&tone_pcm(0.5, 450, rate));
        assert!(et.feed(&vec![0u8; (rate as usize * 6 / 10) * 2]));
        let id3 = et.mark_speculated();
        assert_ne!(id3, id2);
        et.store_result(id2, "wrong".into());
        assert!(et.take_valid_result().is_none());
    }

    #[test]
    fn early_transcriber_ignores_noise_escape() {
        let rate = 16_000u32;
        let mut et = EarlyTranscriber::new(rate);
        let _ = et.feed(&tone_pcm(0.5, 400, rate));
        // Steady fan tone >= 10dB below peak for > 750ms triggers steady_noise, NOT hangover.
        assert!(!et.feed(&tone_pcm(0.08, 1_200, rate)));
    }
}
