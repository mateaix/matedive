use crate::{EnergyVad, SttProvider, VadEvent, clean_transcript, heard_speech, is_stop};
use std::sync::Arc;

/// Hard utterance cap: 30 seconds of 16kHz PCM16 mono (960,000 bytes).
pub const MAX_UTTERANCE_BYTES: usize = 16_000 * 2 * 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    SpeechStarted,
    StopDetected { transcript: String },
    Utterance { transcript: String },
    Silence,
    Error(String),
}

/// Coordinates continuous VAD endpointing, push-to-talk capture, pre-roll retention,
/// speech gating, STT transcription, and 12-language barge-in stop detection.
pub struct VoiceSession {
    sample_rate: u32,
    vad: EnergyVad,
    stt: Arc<dyn SttProvider>,
    buffer: Vec<u8>,
    in_utterance: bool,
    ptt_active: bool,
}

impl VoiceSession {
    pub fn new(sample_rate: u32, stt: Arc<dyn SttProvider>) -> Self {
        let rate = sample_rate.max(8_000);
        Self {
            sample_rate: rate,
            vad: EnergyVad::new(rate),
            stt,
            buffer: Vec::new(),
            in_utterance: false,
            ptt_active: false,
        }
    }

    pub fn begin_ptt(&mut self) {
        self.ptt_active = true;
        self.in_utterance = false;
        self.buffer.clear();
    }

    pub fn push_ptt_pcm(&mut self, pcm16_le: &[u8]) {
        if !self.ptt_active {
            return;
        }
        let remain = MAX_UTTERANCE_BYTES.saturating_sub(self.buffer.len());
        if remain > 0 {
            let take = pcm16_le.len().min(remain) & !1;
            self.buffer.extend_from_slice(&pcm16_le[..take]);
        }
    }

    pub async fn finish_ptt(&mut self) -> VoiceEvent {
        self.ptt_active = false;
        let audio = std::mem::take(&mut self.buffer);
        self.finalize_audio(&audio).await
    }

    pub async fn feed_pcm(&mut self, pcm16_le: &[u8]) -> Option<VoiceEvent> {
        if self.ptt_active {
            self.push_ptt_pcm(pcm16_le);
            return None;
        }
        match self.vad.feed(pcm16_le) {
            Some(VadEvent::Start) => {
                self.in_utterance = true;
                self.buffer.clear();
                let pre = self.vad.take_pre_roll();
                let take = pre.len().min(MAX_UTTERANCE_BYTES) & !1;
                self.buffer.extend_from_slice(&pre[..take]);
                let remain = MAX_UTTERANCE_BYTES.saturating_sub(self.buffer.len());
                self.buffer.extend_from_slice(&pcm16_le[..(pcm16_le.len().min(remain) & !1)]);
                Some(VoiceEvent::SpeechStarted)
            }
            Some(VadEvent::End { .. }) => {
                self.in_utterance = false;
                let remain = MAX_UTTERANCE_BYTES.saturating_sub(self.buffer.len());
                self.buffer.extend_from_slice(&pcm16_le[..(pcm16_le.len().min(remain) & !1)]);
                let audio = std::mem::take(&mut self.buffer);
                Some(self.finalize_audio(&audio).await)
            }
            None => {
                if self.in_utterance {
                    let remain = MAX_UTTERANCE_BYTES.saturating_sub(self.buffer.len());
                    if remain > 0 {
                        self.buffer
                            .extend_from_slice(&pcm16_le[..(pcm16_le.len().min(remain) & !1)]);
                    }
                }
                None
            }
        }
    }

    async fn finalize_audio(&self, audio: &[u8]) -> VoiceEvent {
        if !heard_speech(audio, self.sample_rate) {
            return VoiceEvent::Silence;
        }
        match self.stt.transcribe(audio, self.sample_rate).await {
            Ok(raw) => {
                let cleaned = clean_transcript(&raw);
                if cleaned.is_empty() {
                    VoiceEvent::Silence
                } else if is_stop(&cleaned) {
                    VoiceEvent::StopDetected { transcript: cleaned }
                } else {
                    VoiceEvent::Utterance { transcript: cleaned }
                }
            }
            Err(e) => VoiceEvent::Error(e.to_string()),
        }
    }
}
