use dive_voice::{
    DEFAULT_CAPTURE_RATE, EarlyTranscriber, MAX_UTTERANCE_BYTES, MicCapture, NativeTts,
    OpenAISttConfig, OpenAISttProvider, SttProvider, SttSecret, clean_transcript, has_default_mic,
    heard_speech, is_stop, normalized_mic_level, trim_silence_with_vad,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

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
    pub speculative_hit: bool,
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
    generation: Arc<AtomicU64>,
    mic: Mutex<Option<MicCapture>>,
    drain_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    spec_task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    early: Arc<Mutex<EarlyTranscriber>>,
    pcm_buf: Arc<Mutex<Vec<u8>>>,
    tts: NativeTts,
    stt: Arc<Mutex<Option<SttHolder>>>,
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
            generation: Arc::new(AtomicU64::new(0)),
            mic: Mutex::new(None),
            drain_task: Mutex::new(None),
            spec_task: Arc::new(Mutex::new(None)),
            early: Arc::new(Mutex::new(EarlyTranscriber::new(DEFAULT_CAPTURE_RATE))),
            pcm_buf: Arc::new(Mutex::new(Vec::new())),
            tts: NativeTts::new(),
            stt: Arc::new(Mutex::new(init_stt)),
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

    /// Immediately stops TTS (barge-in) and starts real channel-0 microphone capture
    /// with throttled (~15 Hz) RMS mic-level metering and speculative pause pre-transcription.
    pub fn start_listening_with_hooks(
        &self,
        session: Arc<dive_runtime::Session>,
        overlay: Arc<crate::overlay::OverlayController>,
    ) -> Result<(), String> {
        self.stop_all();
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.pcm_buf.lock().clear();
        self.early.lock().reset();
        let (mut cap, mut rx) = MicCapture::start(DEFAULT_CAPTURE_RATE)?;
        if self.generation.load(Ordering::SeqCst) != my_gen {
            cap.stop();
            return Err("listening cancelled".to_string());
        }
        let buf = self.pcm_buf.clone();
        let early = self.early.clone();
        let stt_ref = self.stt.clone();
        let spec_slot = self.spec_task.clone();
        let gen_ref = self.generation.clone();
        let task = tokio::spawn(async move {
            let mut last_meter = Instant::now();
            while let Some(chunk) = rx.recv().await {
                if gen_ref.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let (take_len, should_spec) = {
                    let mut g = buf.lock();
                    let remain = MAX_UTTERANCE_BYTES.saturating_sub(g.len());
                    if remain == 0 {
                        break;
                    }
                    let take = chunk.len().min(remain) & !1;
                    if take == 0 {
                        continue;
                    }
                    let slice = &chunk[..take];
                    g.extend_from_slice(slice);
                    let fire = early.lock().feed(slice);
                    (take, fire)
                };
                let now = Instant::now();
                if now.saturating_duration_since(last_meter) >= Duration::from_millis(66) {
                    let dt = now.saturating_duration_since(last_meter).as_secs_f64();
                    last_meter = now;
                    if gen_ref.load(Ordering::SeqCst) == my_gen {
                        overlay.set_mic_level(normalized_mic_level(&chunk[..take_len]), dt);
                    }
                }
                if should_spec {
                    if gen_ref.load(Ordering::SeqCst) != my_gen
                        || session.kill_switch.is_killed()
                        || session.is_interrupted()
                    {
                        continue;
                    }
                    let stt_info = stt_ref.lock().as_ref().map(|h| {
                        (
                            h.provider.clone(),
                            format!("openai-stt:{}", h.cfg.model),
                            h.cfg.effective_base_url().to_string(),
                        )
                    });
                    let Some((provider, provider_name, endpoint)) = stt_info else {
                        continue;
                    };
                    if session
                        .check_egress_with_offline(
                            &provider_name,
                            Some(&endpoint),
                            provider.is_local(),
                        )
                        .is_err()
                    {
                        continue;
                    }
                    let (spec_id, snap_audio) = {
                        let g = buf.lock();
                        if gen_ref.load(Ordering::SeqCst) != my_gen {
                            break;
                        }
                        let id = early.lock().mark_speculated();
                        (id, g.clone())
                    };
                    let s_clone = session.clone();
                    let e_clone = early.clone();
                    let g_clone = gen_ref.clone();
                    let jh = tokio::spawn(async move {
                        let policy =
                            dive_governance::PolicyEngine::effective_policy(&*s_clone.governance)
                                .await;
                        if let Some(allowed) = &policy.allowed_providers
                            && !allowed.iter().any(|p| {
                                dive_safety::EgressPolicy::provider_matches(p, &provider_name)
                            })
                        {
                            if g_clone.load(Ordering::SeqCst) == my_gen {
                                e_clone.lock().clear_speculation(spec_id);
                            }
                            return;
                        }
                        // Re-check egress & safety immediately before firing speculative HTTP request.
                        if g_clone.load(Ordering::SeqCst) != my_gen
                            || s_clone.kill_switch.is_killed()
                            || s_clone.is_interrupted()
                            || s_clone
                                .check_egress_with_offline(
                                    &provider_name,
                                    Some(&endpoint),
                                    provider.is_local(),
                                )
                                .is_err()
                        {
                            if g_clone.load(Ordering::SeqCst) == my_gen {
                                e_clone.lock().clear_speculation(spec_id);
                            }
                            return;
                        }
                        let (trimmed, _) = trim_silence_with_vad(&snap_audio, DEFAULT_CAPTURE_RATE);
                        match provider.transcribe(&trimmed, DEFAULT_CAPTURE_RATE).await {
                            Ok(raw) if g_clone.load(Ordering::SeqCst) == my_gen => {
                                e_clone.lock().store_result(spec_id, clean_transcript(&raw));
                            }
                            _ => {
                                if g_clone.load(Ordering::SeqCst) == my_gen {
                                    e_clone.lock().clear_speculation(spec_id);
                                }
                            }
                        }
                    });
                    if gen_ref.load(Ordering::SeqCst) == my_gen {
                        if let Some(prev) = spec_slot.lock().replace(jh) {
                            prev.abort();
                        }
                    } else {
                        jh.abort();
                        break;
                    }
                }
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
        let cancelled = |raw_ms: u32, sent_ms: u32, vad_end_reason: Option<&'static str>| {
            Ok(TranscriptResult {
                transcript: String::new(),
                stopped: false,
                silence: false,
                cancelled: true,
                raw_ms,
                sent_ms,
                vad_end_reason: vad_end_reason.map(str::to_string),
                speculative_hit: false,
            })
        };
        let audio = {
            let mut mic_slot = self.mic.lock();
            if self.generation.load(Ordering::SeqCst) != my_gen {
                return cancelled(0, 0, None);
            }
            if let Some(mut cap) = mic_slot.take() {
                cap.stop();
            }
            if let Some(task) = self.drain_task.lock().take() {
                task.abort();
            }
            std::mem::take(&mut *self.pcm_buf.lock())
        };
        let raw_ms = ((audio.len() / 2) as u64 * 1000 / DEFAULT_CAPTURE_RATE as u64) as u32;
        if !heard_speech(&audio, DEFAULT_CAPTURE_RATE) {
            if self.generation.load(Ordering::SeqCst) == my_gen {
                if let Some(st) = self.spec_task.lock().take() {
                    st.abort();
                }
                self.early.lock().reset();
            }
            return Ok(TranscriptResult {
                transcript: String::new(),
                stopped: false,
                silence: true,
                cancelled: false,
                raw_ms,
                sent_ms: 0,
                vad_end_reason: None,
                speculative_hit: false,
            });
        }
        let (trimmed_audio, vad_end_reason) = trim_silence_with_vad(&audio, DEFAULT_CAPTURE_RATE);
        let sent_ms =
            ((trimmed_audio.len() / 2) as u64 * 1000 / DEFAULT_CAPTURE_RATE as u64) as u32;
        let stt_opt = self.stt.lock().as_ref().map(|h| {
            (
                h.provider.clone(),
                format!("openai-stt:{}", h.cfg.model),
                h.cfg.effective_base_url().to_string(),
            )
        });
        let Some((provider, provider_name, endpoint)) = stt_opt else {
            if self.generation.load(Ordering::SeqCst) == my_gen {
                if let Some(st) = self.spec_task.lock().take() {
                    st.abort();
                }
                self.early.lock().reset();
            }
            return Err("STT provider not configured (configure it in Voice panel)".to_string());
        };
        if let Err(reason) =
            session.check_egress_with_offline(&provider_name, Some(&endpoint), provider.is_local())
        {
            if self.generation.load(Ordering::SeqCst) == my_gen {
                if let Some(st) = self.spec_task.lock().take() {
                    st.abort();
                }
                self.early.lock().reset();
            }
            session.record_egress_blocked(&provider_name, &reason).await;
            return Err(format!("STT blocked by privacy policy: {reason}"));
        }
        let policy = dive_governance::PolicyEngine::effective_policy(&*session.governance).await;
        if self.generation.load(Ordering::SeqCst) != my_gen {
            return cancelled(raw_ms, sent_ms, vad_end_reason);
        }
        if let Some(allowed) = &policy.allowed_providers
            && !allowed
                .iter()
                .any(|p| dive_safety::EgressPolicy::provider_matches(p, &provider_name))
        {
            if self.generation.load(Ordering::SeqCst) == my_gen {
                if let Some(st) = self.spec_task.lock().take() {
                    st.abort();
                }
                self.early.lock().reset();
            }
            session.record_egress_blocked(&provider_name, "disallowed by allowed_providers").await;
            return Err("STT provider disallowed by governance policy".to_string());
        }
        // Check for a valid speculative pre-transcription hit (brief 250ms join; abort on timeout).
        let pending_spec = {
            if self.generation.load(Ordering::SeqCst) != my_gen {
                return cancelled(raw_ms, sent_ms, vad_end_reason);
            }
            self.spec_task.lock().take()
        };
        let cached = if self.early.lock().has_active_speculation() {
            if let Some(jh) = pending_spec {
                let abort = jh.abort_handle();
                if tokio::time::timeout(Duration::from_millis(250), jh).await.is_err() {
                    abort.abort();
                }
            }
            if self.generation.load(Ordering::SeqCst) != my_gen {
                return cancelled(raw_ms, sent_ms, vad_end_reason);
            }
            self.early.lock().take_valid_result()
        } else {
            if let Some(jh) = pending_spec {
                jh.abort();
            }
            None
        };
        if self.generation.load(Ordering::SeqCst) != my_gen {
            return cancelled(raw_ms, sent_ms, vad_end_reason);
        }
        if let Some(cleaned) = cached {
            if self.generation.load(Ordering::SeqCst) == my_gen {
                self.early.lock().reset();
            }
            if cleaned.is_empty() {
                return Ok(TranscriptResult {
                    transcript: String::new(),
                    stopped: false,
                    silence: true,
                    cancelled: false,
                    raw_ms,
                    sent_ms,
                    vad_end_reason: vad_end_reason.map(str::to_string),
                    speculative_hit: true,
                });
            }
            let stopped = is_stop(&cleaned);
            return Ok(TranscriptResult {
                transcript: cleaned,
                stopped,
                silence: false,
                cancelled: false,
                raw_ms,
                sent_ms,
                vad_end_reason: vad_end_reason.map(str::to_string),
                speculative_hit: true,
            });
        }
        if self.generation.load(Ordering::SeqCst) == my_gen {
            self.early.lock().reset();
        } else {
            return cancelled(raw_ms, sent_ms, vad_end_reason);
        }
        // Re-check egress & governance allowlist immediately before fallback full transcription.
        if let Err(reason) =
            session.check_egress_with_offline(&provider_name, Some(&endpoint), provider.is_local())
        {
            session.record_egress_blocked(&provider_name, &reason).await;
            return Err(format!("STT blocked by privacy policy: {reason}"));
        }
        let policy_fb = dive_governance::PolicyEngine::effective_policy(&*session.governance).await;
        if let Some(allowed) = &policy_fb.allowed_providers
            && !allowed
                .iter()
                .any(|p| dive_safety::EgressPolicy::provider_matches(p, &provider_name))
        {
            session.record_egress_blocked(&provider_name, "disallowed by allowed_providers").await;
            return Err("STT provider disallowed by governance policy".to_string());
        }
        if self.generation.load(Ordering::SeqCst) != my_gen {
            return cancelled(raw_ms, sent_ms, vad_end_reason);
        }
        let raw = provider
            .transcribe(&trimmed_audio, DEFAULT_CAPTURE_RATE)
            .await
            .map_err(|e| e.to_string())?;
        if self.generation.load(Ordering::SeqCst) != my_gen {
            return cancelled(raw_ms, sent_ms, vad_end_reason);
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
                speculative_hit: false,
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
            speculative_hit: false,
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
        if let Some(st) = self.spec_task.lock().take() {
            st.abort();
        }
        self.early.lock().reset();
        self.pcm_buf.lock().clear();
        self.tts.stop();
    }
}
