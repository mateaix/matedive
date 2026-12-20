use dive_voice::{
    DEFAULT_CAPTURE_RATE, MAX_UTTERANCE_BYTES, MicCapture, NativeTts, OpenAISttConfig,
    OpenAISttProvider, SttProvider, SttSecret, clean_transcript, has_default_mic, heard_speech,
    is_stop, trim_silence_with_vad,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Serialize)]
pub struct VoiceStatus {
    pub mic_available: bool,
    pub listening: bool,
    pub speaking: bool,
    pub stt_configured: bool,
    pub stt_model: Option<String>,
    pub stt_base_url: Option<String>,
    pub has_api_key: bool,
}

#[derive(Debug, Deserialize)]
pub struct SttConfigInput {
    pub model: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TranscriptResult {
    pub transcript: String,
    pub stopped: bool,
    pub silence: bool,
    pub cancelled: bool,
    pub raw_ms: u32,
    pub sent_ms: u32,
    pub vad_end_reason: Option<String>,
}

struct SttHolder {
    cfg: OpenAISttConfig,
    provider: Arc<dyn SttProvider>,
}

/// Manages real microphone capture, bounded PCM buffering, instant-interruptible
/// native TTS playback (barge-in & kill-switch), and OpenAI-compatible STT.
/// Uses an atomic generation counter so concurrent `stop_all()` / kill-switch events
/// always supersede in-flight capture open or STT requests cleanly.
pub struct VoiceController {
    generation: AtomicU64,
    mic: Mutex<Option<MicCapture>>,
    drain_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pcm_buf: Arc<Mutex<Vec<u8>>>,
    tts: NativeTts,
    stt: Mutex<Option<SttHolder>>,
}

impl Default for VoiceController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for VoiceController {
    fn drop(&mut self) {
        self.stop_all();
    }
}

impl VoiceController {
    pub fn new() -> Self {
        let init_stt = OpenAISttConfig::from_env().and_then(|cfg| {
            let p = OpenAISttProvider::new(cfg.clone()).ok()?;
            Some(SttHolder { cfg, provider: Arc::new(p) })
        });
        Self {
            generation: AtomicU64::new(0),
            mic: Mutex::new(None),
            drain_task: Mutex::new(None),
            pcm_buf: Arc::new(Mutex::new(Vec::new())),
            tts: NativeTts::new(),
            stt: Mutex::new(init_stt),
        }
    }

    pub fn status(&self) -> VoiceStatus {
        let stt_guard = self.stt.lock();
        let (stt_configured, stt_model, stt_base_url, has_api_key) = match stt_guard.as_ref() {
            Some(h) => (
                true,
                Some(h.cfg.model.clone()),
                Some(h.cfg.effective_base_url().to_string()),
                h.cfg.api_key.as_ref().is_some_and(|k| !k.is_empty()),
            ),
            None => (false, None, None, false),
        };
        VoiceStatus {
            mic_available: has_default_mic(),
            listening: self.mic.lock().is_some(),
            speaking: self.tts.is_speaking(),
            stt_configured,
            stt_model,
            stt_base_url,
            has_api_key,
        }
    }

    /// Hydrates saved STT configuration into memory without rewriting macOS Keychain.
    pub fn hydrate_stt_config(&self, input: SttConfigInput) -> Result<VoiceStatus, String> {
        self.apply_stt_config(input, false)
    }

    /// Saves STT configuration while preserving any prior API key strictly when
    /// `effective_base_url` matches (prevents cross-host credential reuse).
    pub fn set_stt_config(&self, input: SttConfigInput) -> Result<VoiceStatus, String> {
        self.apply_stt_config(input, true)
    }

    fn apply_stt_config(
        &self,
        input: SttConfigInput,
        persist_secret: bool,
    ) -> Result<VoiceStatus, String> {
        let model = input.model.trim().to_string();
        if model.is_empty() || model.len() > 128 {
            return Err("STT model name must be 1..=128 characters".to_string());
        }
        let new_base_opt = input.base_url.filter(|s| !s.trim().is_empty());
        let new_effective_base = new_base_opt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.openai.com/v1")
            .to_string();

        let mut stt_guard = self.stt.lock();
        let existing_key = stt_guard.as_ref().and_then(|prev| {
            if prev.cfg.effective_base_url() == new_effective_base.as_str() {
                prev.cfg.api_key.clone()
            } else {
                None
            }
        });
        let api_key = match input.api_key {
            Some(k) if !k.trim().is_empty() => Some(SttSecret::new(k.trim().to_string())),
            _ => existing_key,
        };
        let cfg = OpenAISttConfig {
            base_url: new_base_opt,
            model,
            api_key,
            language: None,
            timeout_secs: 60,
        };
        let provider = OpenAISttProvider::new(cfg.clone()).map_err(|e| e.to_string())?;
        if persist_secret {
            let host_changed = stt_guard
                .as_ref()
                .is_some_and(|prev| prev.cfg.effective_base_url() != new_effective_base);
            if let Some(k) = cfg.api_key.as_ref().filter(|k| !k.is_empty()) {
                let _ = crate::storage::set_secret(crate::storage::SecretSlot::Stt, k.expose());
            } else if host_changed {
                crate::storage::delete_secret(crate::storage::SecretSlot::Stt);
            }
        }
        *stt_guard = Some(SttHolder { cfg, provider: Arc::new(provider) });
        drop(stt_guard);
        Ok(self.status())
    }

    /// Immediately stops TTS (barge-in) and starts real channel-0 microphone capture.
    /// Rejects storing the opened stream if `stop_all()` ran concurrently while opening audio.
    pub fn start_listening(&self) -> Result<(), String> {
        self.stop_all();
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.pcm_buf.lock().clear();
        let (mut cap, mut rx) = MicCapture::start(DEFAULT_CAPTURE_RATE)?;
        if self.generation.load(Ordering::SeqCst) != my_gen {
            cap.stop();
            return Err("listening cancelled".to_string());
        }
        let buf = self.pcm_buf.clone();
        let task = tokio::spawn(async move {
            while let Some(chunk) = rx.recv().await {
                let mut g = buf.lock();
                let remain = MAX_UTTERANCE_BYTES.saturating_sub(g.len());
                if remain == 0 {
                    break;
                }
                let take = chunk.len().min(remain) & !1;
                g.extend_from_slice(&chunk[..take]);
            }
        });
        let mut mic_slot = self.mic.lock();
        if self.generation.load(Ordering::SeqCst) != my_gen {
            task.abort();
            cap.stop();
            return Err("listening cancelled".to_string());
        }
        *mic_slot = Some(cap);
        *self.drain_task.lock() = Some(task);
        Ok(())
    }

    /// Stops capture, checks speech energy, enforces `keep_local` & governance
    /// `allowed_providers` (auditing `egress.blocked` on denial), transcribes via configured STT,
    /// and checks 12-language whole-utterance `is_stop`. Returns `cancelled: true` if superseded.
    pub async fn stop_and_transcribe(
        &self,
        session: &dive_runtime::Session,
    ) -> Result<TranscriptResult, String> {
        let my_gen = self.generation.load(Ordering::SeqCst);
        if let Some(mut cap) = self.mic.lock().take() {
            cap.stop();
        }
        if let Some(task) = self.drain_task.lock().take() {
            task.abort();
        }
        let audio = std::mem::take(&mut *self.pcm_buf.lock());
        let raw_ms = ((audio.len() / 2) as u64 * 1000 / DEFAULT_CAPTURE_RATE as u64) as u32;
        if !heard_speech(&audio, DEFAULT_CAPTURE_RATE) {
            return Ok(TranscriptResult {
                transcript: String::new(),
                stopped: false,
                silence: true,
                cancelled: false,
                raw_ms,
                sent_ms: 0,
                vad_end_reason: None,
            });
        }
        let (trimmed_audio, vad_end_reason) = trim_silence_with_vad(&audio, DEFAULT_CAPTURE_RATE);
        let sent_ms =
            ((trimmed_audio.len() / 2) as u64 * 1000 / DEFAULT_CAPTURE_RATE as u64) as u32;
        let (provider, provider_name, endpoint) = self
            .stt
            .lock()
            .as_ref()
            .map(|h| {
                (
                    h.provider.clone(),
                    format!("openai-stt:{}", h.cfg.model),
                    h.cfg.effective_base_url().to_string(),
                )
            })
            .ok_or_else(|| {
                "STT provider not configured (configure it in Voice panel)".to_string()
            })?;
        if let Err(reason) =
            session.check_egress_with_offline(&provider_name, Some(&endpoint), provider.is_local())
        {
            session.record_egress_blocked(&provider_name, &reason).await;
            return Err(format!("STT blocked by privacy policy: {reason}"));
        }
        let policy = dive_governance::PolicyEngine::effective_policy(&*session.governance).await;
        if let Some(allowed) = &policy.allowed_providers
            && !allowed
                .iter()
                .any(|p| dive_safety::EgressPolicy::provider_matches(p, &provider_name))
        {
            session.record_egress_blocked(&provider_name, "disallowed by allowed_providers").await;
            return Err("STT provider disallowed by governance policy".to_string());
        }
        let raw = provider
            .transcribe(&trimmed_audio, DEFAULT_CAPTURE_RATE)
            .await
            .map_err(|e| e.to_string())?;
        if self.generation.load(Ordering::SeqCst) != my_gen {
            return Ok(TranscriptResult {
                transcript: String::new(),
                stopped: false,
                silence: false,
                cancelled: true,
                raw_ms,
                sent_ms,
                vad_end_reason: vad_end_reason.map(str::to_string),
            });
        }
        let cleaned = clean_transcript(&raw);
        if cleaned.is_empty() {
            return Ok(TranscriptResult {
                transcript: String::new(),
                stopped: false,
                silence: true,
                cancelled: false,
                raw_ms,
                sent_ms,
                vad_end_reason: vad_end_reason.map(str::to_string),
            });
        }
        let stopped = is_stop(&cleaned);
        Ok(TranscriptResult {
            transcript: cleaned,
            stopped,
            silence: false,
            cancelled: false,
            raw_ms,
            sent_ms,
            vad_end_reason: vad_end_reason.map(str::to_string),
        })
    }

    pub fn speak(&self, text: &str) -> Result<(), String> {
        self.tts.speak(text).map_err(|e| e.to_string())
    }

    pub fn stop_speaking(&self) {
        self.tts.stop();
    }

    /// Immediately stops active mic capture, clears buffered PCM, supersedes in-flight
    /// audio open/STT operations, and kills TTS playback.
    pub fn stop_all(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(mut cap) = self.mic.lock().take() {
            cap.stop();
        }
        if let Some(task) = self.drain_task.lock().take() {
            task.abort();
        }
        self.pcm_buf.lock().clear();
        self.tts.stop();
    }
}
