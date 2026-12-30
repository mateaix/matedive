use dive_voice::{
    DEFAULT_CAPTURE_RATE, EarlyTranscriber, MAX_UTTERANCE_BYTES, MicCapture, NativeTts,
    OpenAISttConfig, OpenAISttProvider, SpeechGateVad, SttProvider, SttSecret, VadEvent,
    clean_and_filter_transcript, discover_local_stt, has_default_mic, heard_speech, is_stop,
    normalized_mic_level, trim_silence_with_vad,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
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
    pub stt_source: Option<String>,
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

fn locale_stt_language(locale: dive_protocol::Locale) -> &'static str {
    match locale {
        dive_protocol::Locale::En => "en",
        dive_protocol::Locale::ZhCn => "zh",
        dive_protocol::Locale::Ja => "ja",
        dive_protocol::Locale::Es => "es",
        dive_protocol::Locale::Ko => "ko",
    }
}

/// Strips control/bidi chars, collapses whitespace, and caps length for live HUD partials.
pub fn sanitize_partial_transcript(raw: &str) -> String {
    let filtered = clean_and_filter_transcript(raw);
    if filtered.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(filtered.len().min(200));
    let mut last_space = false;
    let mut count = 0usize;
    for ch in filtered.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '\u{061c}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
            )
        {
            continue;
        }
        if ch.is_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
                count += 1;
                last_space = true;
            }
        } else {
            out.push(ch);
            count += 1;
            last_space = false;
        }
        if count >= 200 {
            break;
        }
    }
    out.trim().to_string()
}

const CONVERSATION_HANGOVER_MS: usize = 1150;
const CONVERSATION_PRE_ROLL_BYTES: usize = (DEFAULT_CAPTURE_RATE as usize * 2) / 2;
const SILENT_MIC_BYTES: usize = (DEFAULT_CAPTURE_RATE as usize * 2 * 25) / 10;

/// Returns `true` when any PCM16-LE mono sample exceeds the ~1e-4 silence floor.
fn chunk_has_nonzero_pcm(pcm16_le: &[u8]) -> bool {
    pcm16_le.as_chunks::<2>().0.iter().any(|&b| i16::from_le_bytes(b).unsigned_abs() > 3)
}

pub type VadEventCallback = Arc<dyn Fn(&'static str, Option<&'static str>) + Send + Sync>;

#[cfg(target_os = "macos")]
type NativeSpeechFactory =
    Arc<dyn Fn() -> Result<Arc<dive_macos::MacSpeechSession>, String> + Send + Sync>;

pub(crate) struct TtsPendingGuard(Arc<AtomicUsize>);

impl Drop for TtsPendingGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Manages real microphone capture, bounded PCM buffering, instant-interruptible
/// native TTS playback (barge-in & kill-switch), OpenAI-compatible STT, auto-discovered
/// loopback STT servers, and native macOS on-device-first `SFSpeechRecognizer` fallback.
/// Uses an atomic generation counter so concurrent `stop_all()` / kill-switch events
/// always supersede in-flight capture open or STT requests cleanly.
pub struct VoiceController {
    generation: Arc<AtomicU64>,
    capture_gen: Arc<AtomicU64>,
    tts_epoch: Arc<AtomicU64>,
    tts_muted: Arc<AtomicBool>,
    tts_pending: Arc<AtomicUsize>,
    cancel_notify: Mutex<Arc<tokio::sync::Notify>>,
    #[cfg(test)]
    drained_bytes: Arc<AtomicUsize>,
    mic: Arc<Mutex<Option<MicCapture>>>,
    capture_started_at: Mutex<Option<Instant>>,
    drain_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    spec_task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    early: Arc<Mutex<EarlyTranscriber>>,
    pcm_buf: Arc<Mutex<Vec<u8>>>,
    tts: NativeTts,
    stt: Arc<Mutex<Option<SttHolder>>>,
    auto_local_stt: Arc<Mutex<Option<SttHolder>>>,
    #[cfg(target_os = "macos")]
    native_speech: Arc<Mutex<Option<Arc<dive_macos::MacSpeechSession>>>>,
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
            capture_gen: Arc::new(AtomicU64::new(0)),
            tts_epoch: Arc::new(AtomicU64::new(0)),
            tts_muted: Arc::new(AtomicBool::new(false)),
            tts_pending: Arc::new(AtomicUsize::new(0)),
            cancel_notify: Mutex::new(Arc::new(tokio::sync::Notify::new())),
            #[cfg(test)]
            drained_bytes: Arc::new(AtomicUsize::new(0)),
            mic: Arc::new(Mutex::new(None)),
            capture_started_at: Mutex::new(None),
            drain_task: Mutex::new(None),
            spec_task: Arc::new(Mutex::new(None)),
            early: Arc::new(Mutex::new(EarlyTranscriber::new(DEFAULT_CAPTURE_RATE))),
            pcm_buf: Arc::new(Mutex::new(Vec::new())),
            tts: NativeTts::new(),
            stt: Arc::new(Mutex::new(init_stt)),
            auto_local_stt: Arc::new(Mutex::new(None)),
            #[cfg(target_os = "macos")]
            native_speech: Arc::new(Mutex::new(None)),
        }
    }

    /// Probes loopback STT servers (`whisper.cpp`, `Faster-Whisper`, `SenseVoice`) without
    /// touching any explicitly configured STT slot.
    pub async fn refresh_auto_local_stt(&self) {
        let next = discover_local_stt().await.and_then(|cfg| {
            let p = OpenAISttProvider::new(cfg.clone()).ok()?;
            Some(SttHolder { cfg, provider: Arc::new(p) })
        });
        *self.auto_local_stt.lock() = next;
    }

    fn effective_http_stt(&self) -> Option<(Arc<dyn SttProvider>, String, String)> {
        if let Some(h) = self.stt.lock().as_ref() {
            return Some((
                h.provider.clone(),
                format!("openai-stt:{}", h.cfg.model),
                h.cfg.effective_base_url().to_string(),
            ));
        }
        self.auto_local_stt.lock().as_ref().map(|h| {
            (
                h.provider.clone(),
                format!("openai-stt:{}", h.cfg.model),
                h.cfg.effective_base_url().to_string(),
            )
        })
    }

    pub fn status(&self) -> VoiceStatus {
        let explicit = self.stt.lock().as_ref().map(|h| {
            (
                h.cfg.model.clone(),
                h.cfg.effective_base_url().to_string(),
                h.cfg.api_key.as_ref().is_some_and(|k| !k.is_empty()),
            )
        });
        let (stt_configured, stt_model, stt_base_url, has_api_key, stt_source) =
            if let Some((m, u, k)) = explicit {
                (true, Some(m), Some(u), k, Some("configured".to_string()))
            } else if let Some(h) = self.auto_local_stt.lock().as_ref() {
                (
                    true,
                    Some(h.cfg.model.clone()),
                    Some(h.cfg.effective_base_url().to_string()),
                    false,
                    Some("local-auto".to_string()),
                )
            } else {
                #[cfg(target_os = "macos")]
                {
                    let auth = dive_macos::speech_auth_status();
                    if !matches!(
                        auth,
                        dive_macos::SpeechAuthStatus::Denied
                            | dive_macos::SpeechAuthStatus::Restricted
                    ) {
                        (
                            true,
                            Some("macOS Speech".to_string()),
                            None,
                            false,
                            Some("macos-speech".to_string()),
                        )
                    } else {
                        (false, None, None, false, None)
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    (false, None, None, false, None)
                }
            };
        VoiceStatus {
            mic_available: has_default_mic(),
            listening: self.mic.lock().is_some(),
            speaking: self.tts.is_speaking() || self.tts_pending.load(Ordering::SeqCst) > 0,
            stt_configured,
            stt_model,
            stt_base_url,
            has_api_key,
            stt_source,
        }
    }

    /// Hydrates saved STT configuration into memory without rewriting macOS Keychain.
    pub fn hydrate_stt_config(&self, input: SttConfigInput) -> Result<VoiceStatus, String> {
        self.apply_stt_config(input, false, true)
    }

    /// Replaces STT configuration without inheriting any prior secret when `api_key` is `None`.
    pub fn replace_stt_config(&self, input: SttConfigInput) -> Result<VoiceStatus, String> {
        self.apply_stt_config(input, false, false)
    }

    /// Saves STT configuration while preserving any prior API key strictly when
    /// `effective_base_url` matches (prevents cross-host credential reuse).
    pub fn set_stt_config(&self, input: SttConfigInput) -> Result<VoiceStatus, String> {
        self.apply_stt_config(input, true, true)
    }

    fn apply_stt_config(
        &self,
        input: SttConfigInput,
        persist_secret: bool,
        inherit_existing_key: bool,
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
        let existing_key = if inherit_existing_key {
            stt_guard.as_ref().and_then(|prev| {
                if prev.cfg.effective_base_url() == new_effective_base.as_str() {
                    prev.cfg.api_key.clone()
                } else {
                    None
                }
            })
        } else {
            None
        };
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
                if let Err(err) =
                    crate::storage::set_secret(crate::storage::SecretSlot::Stt, k.expose())
                {
                    eprintln!("MateDive keychain save warning (stt): {err}");
                }
            } else if host_changed {
                crate::storage::delete_secret(crate::storage::SecretSlot::Stt);
            }
        }
        *stt_guard = Some(SttHolder { cfg, provider: Arc::new(provider) });
        drop(stt_guard);
        Ok(self.status())
    }

    pub fn clear_stt_config(&self) -> VoiceStatus {
        if let Some(task) = self.spec_task.lock().take() {
            task.abort();
        }
        self.early.lock().reset();
        *self.stt.lock() = None;
        self.status()
    }

    /// Immediately stops TTS (barge-in) and starts real channel-0/active-channel microphone capture
    /// with throttled (~15 Hz) RMS mic-level metering, speculative pause pre-transcription,
    /// and native macOS `SFSpeechRecognizer` streaming fallback when no HTTP STT is active.
    pub fn start_listening_with_hooks(
        &self,
        session: Arc<dive_runtime::Session>,
        overlay: Arc<crate::overlay::OverlayController>,
        expected_generation: u64,
    ) -> Result<u64, String> {
        self.start_listening_with_callbacks(session, overlay, expected_generation, Arc::new(|_| {}))
    }

    pub fn start_listening_with_callbacks(
        &self,
        session: Arc<dive_runtime::Session>,
        overlay: Arc<crate::overlay::OverlayController>,
        expected_generation: u64,
        on_partial: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<u64, String> {
        self.start_listening_with_options(
            session,
            overlay,
            expected_generation,
            false,
            on_partial,
            Arc::new(|_, _| {}),
        )
    }

    pub fn start_listening_with_options(
        &self,
        session: Arc<dive_runtime::Session>,
        overlay: Arc<crate::overlay::OverlayController>,
        expected_generation: u64,
        auto_endpoint: bool,
        on_partial: Arc<dyn Fn(String) + Send + Sync>,
        on_vad_event: VadEventCallback,
    ) -> Result<u64, String> {
        #[cfg(target_os = "macos")]
        {
            let auth = dive_macos::microphone_auth_status();
            if matches!(
                auth,
                dive_macos::MicAuthStatus::Denied | dive_macos::MicAuthStatus::Restricted
            ) {
                return Err(
                    "microphone permission denied — enable MateDive in System Settings → Privacy & Security → Microphone"
                        .to_string(),
                );
            }
        }
        let (my_gen, my_cap_gen, cancel) = self.prepare_capture(expected_generation)?;
        let has_http_stt = self.effective_http_stt().is_some();
        #[cfg(target_os = "macos")]
        let (speech_opt, lazy_speech_factory): (
            Option<Arc<dive_macos::MacSpeechSession>>,
            Option<NativeSpeechFactory>,
        ) = if !has_http_stt {
            // Check governance allowlist & egress STRICTLY BEFORE starting SFSpeechRecognizer
            // so blocked audio never streams to Apple servers or triggers an unwanted TCC prompt.
            let speech_auth = dive_macos::speech_auth_status();
            if matches!(
                speech_auth,
                dive_macos::SpeechAuthStatus::Denied | dive_macos::SpeechAuthStatus::Restricted
            ) {
                self.stop_all_if_generation(my_gen);
                return Err(
                    "speech recognition permission denied — enable MateDive in System Settings → Privacy & Security → Speech Recognition"
                        .to_string(),
                );
            }
            let rt_handle = tauri::async_runtime::handle().inner().clone();
            let policy = rt_handle
                .block_on(dive_governance::PolicyEngine::effective_policy(&*session.governance));
            let allowed_by_policy = policy.allowed_providers.as_ref().is_none_or(|allowed| {
                allowed
                    .iter()
                    .any(|p| dive_safety::EgressPolicy::provider_matches(p, "macos-speech"))
            });
            if !allowed_by_policy {
                rt_handle.block_on(
                    session
                        .record_egress_blocked("macos-speech", "disallowed by allowed_providers"),
                );
                self.stop_all_if_generation(my_gen);
                return Err("STT provider disallowed by governance policy".to_string());
            }
            let gen_cb = self.generation.clone();
            let cap_gen_cb = self.capture_gen.clone();
            let partial_cb = on_partial.clone();
            let last_sent = Arc::new(Mutex::new(String::new()));
            let last_cb = last_sent.clone();
            let wrapped: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |raw| {
                if gen_cb.load(Ordering::SeqCst) != my_gen
                    || cap_gen_cb.load(Ordering::SeqCst) != my_cap_gen
                {
                    return;
                }
                let safe = sanitize_partial_transcript(&raw);
                if safe.is_empty() {
                    return;
                }
                let mut prev = last_cb.lock();
                if *prev != safe {
                    *prev = safe.clone();
                    drop(prev);
                    partial_cb(safe);
                }
            });
            let sess_for_factory = session.clone();
            let rt_for_factory = rt_handle.clone();
            let factory: NativeSpeechFactory = Arc::new(move || {
                let policy_now = rt_for_factory.block_on(
                    dive_governance::PolicyEngine::effective_policy(&*sess_for_factory.governance),
                );
                let allowed_now = policy_now.allowed_providers.as_ref().is_none_or(|allowed| {
                    allowed
                        .iter()
                        .any(|p| dive_safety::EgressPolicy::provider_matches(p, "macos-speech"))
                });
                if !allowed_now {
                    rt_for_factory.block_on(
                        sess_for_factory.record_egress_blocked(
                            "macos-speech",
                            "disallowed by allowed_providers",
                        ),
                    );
                    return Err("STT provider disallowed by governance policy".to_string());
                }
                let sess_egress = sess_for_factory.clone();
                let egress_rt = rt_for_factory.clone();
                let check_egress = move |on_device: bool| -> Result<(), String> {
                    let endpoint = (!on_device).then_some("https://speech.apple.com");
                    if let Err(reason) =
                        sess_egress.check_egress_with_offline("macos-speech", endpoint, on_device)
                    {
                        egress_rt
                            .block_on(sess_egress.record_egress_blocked("macos-speech", &reason));
                        return Err(format!("STT blocked by privacy policy: {reason}"));
                    }
                    Ok(())
                };
                dive_macos::MacSpeechSession::start(
                    sess_for_factory.locale(),
                    DEFAULT_CAPTURE_RATE,
                    sess_for_factory.keep_local(),
                    allowed_now,
                    check_egress,
                    wrapped.clone(),
                )
                .map(Arc::new)
            });
            if auto_endpoint {
                // Defer creating SFSpeechRecognitionTask until VadEvent::Start so idle
                // listening never hits Apple's no-speech timeout or wastes recognition tasks.
                (None, Some(factory))
            } else {
                match factory() {
                    Ok(s) => (Some(s), None),
                    Err(err) => {
                        self.stop_all_if_generation(my_gen);
                        return Err(err);
                    }
                }
            }
        } else {
            (None, None)
        };
        #[cfg(not(target_os = "macos"))]
        let _ = has_http_stt;

        if self.generation.load(Ordering::SeqCst) != my_gen {
            #[cfg(target_os = "macos")]
            if let Some(s) = speech_opt {
                s.cancel();
            }
            return Err("listening cancelled".to_string());
        }
        let (mut cap, rx) = match MicCapture::start(DEFAULT_CAPTURE_RATE) {
            Ok(pair) => pair,
            Err(err) => {
                #[cfg(target_os = "macos")]
                if let Some(s) = speech_opt {
                    s.cancel();
                }
                self.stop_all_if_generation(my_gen);
                return Err(err);
            }
        };
        if self.generation.load(Ordering::SeqCst) != my_gen {
            cap.stop();
            #[cfg(target_os = "macos")]
            if let Some(s) = speech_opt {
                s.cancel();
            }
            return Err("listening cancelled".to_string());
        }
        #[cfg(target_os = "macos")]
        let speech_for_drain = speech_opt.clone();
        let task = self.spawn_pcm_drain(
            my_gen,
            my_cap_gen,
            cancel,
            rx,
            session,
            move |lvl, dt| {
                overlay.set_mic_level(lvl, dt);
            },
            on_partial,
            auto_endpoint,
            on_vad_event,
            #[cfg(target_os = "macos")]
            speech_for_drain,
            #[cfg(target_os = "macos")]
            lazy_speech_factory,
        );
        let mut mic_slot = self.mic.lock();
        if self.generation.load(Ordering::SeqCst) != my_gen {
            task.abort();
            cap.stop();
            #[cfg(target_os = "macos")]
            if let Some(s) = speech_opt {
                s.cancel();
            }
            return Err("listening cancelled".to_string());
        }
        #[cfg(target_os = "macos")]
        {
            *self.native_speech.lock() = speech_opt;
        }
        *mic_slot = Some(cap);
        *self.capture_started_at.lock() = Some(Instant::now());
        *self.drain_task.lock() = Some(task);
        Ok(my_gen)
    }

    #[cfg(test)]
    fn start_with_test_rx(
        &self,
        session: Arc<dive_runtime::Session>,
        rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    ) {
        self.start_with_test_rx_options(session, rx, false, Arc::new(|_, _| {}));
    }

    #[cfg(test)]
    fn start_with_test_rx_options(
        &self,
        session: Arc<dive_runtime::Session>,
        rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
        auto_endpoint: bool,
        on_vad_event: VadEventCallback,
    ) {
        let (my_gen, my_cap_gen, cancel) = self.prepare_capture(self.capture_generation()).unwrap();
        self.drained_bytes.store(0, Ordering::SeqCst);
        let task = self.spawn_pcm_drain(
            my_gen,
            my_cap_gen,
            cancel,
            rx,
            session,
            |_, _| {},
            Arc::new(|_| {}),
            auto_endpoint,
            on_vad_event,
            #[cfg(target_os = "macos")]
            None,
            #[cfg(target_os = "macos")]
            None,
        );
        if self.generation.load(Ordering::SeqCst) != my_gen {
            task.abort();
            return;
        }
        *self.drain_task.lock() = Some(task);
    }

    #[cfg(test)]
    fn set_test_stt_provider(&self, model: &str, base_url: &str, provider: Arc<dyn SttProvider>) {
        let cfg = OpenAISttConfig {
            base_url: Some(base_url.to_string()),
            model: model.to_string(),
            api_key: None,
            language: None,
            timeout_secs: 30,
        };
        *self.stt.lock() = Some(SttHolder { cfg, provider });
    }

    #[cfg(test)]
    async fn wait_for_drained_bytes(&self, expected: usize) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.drained_bytes.load(Ordering::SeqCst) < expected && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            self.drained_bytes.load(Ordering::SeqCst) >= expected,
            "timed out waiting for drained_bytes >= {expected} (got {})",
            self.drained_bytes.load(Ordering::SeqCst)
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_pcm_drain<F>(
        &self,
        my_gen: u64,
        my_cap_gen: u64,
        cancel: Arc<tokio::sync::Notify>,
        mut rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
        session: Arc<dive_runtime::Session>,
        on_meter: F,
        on_partial: Arc<dyn Fn(String) + Send + Sync>,
        auto_endpoint: bool,
        on_vad_event: VadEventCallback,
        #[cfg(target_os = "macos")] mut native_speech: Option<Arc<dive_macos::MacSpeechSession>>,
        #[cfg(target_os = "macos")] lazy_speech_factory: Option<NativeSpeechFactory>,
    ) -> tokio::task::JoinHandle<()>
    where
        F: Fn(f64, f64) + Send + 'static,
    {
        let buf = self.pcm_buf.clone();
        let early = self.early.clone();
        let stt_ref = self.stt.clone();
        let auto_stt_ref = self.auto_local_stt.clone();
        let spec_slot = self.spec_task.clone();
        let gen_ref = self.generation.clone();
        let cap_gen_ref = self.capture_gen.clone();
        #[cfg(target_os = "macos")]
        let mic_ref = self.mic.clone();
        #[cfg(target_os = "macos")]
        let native_speech_slot = self.native_speech.clone();
        #[cfg(test)]
        let drained_ref = self.drained_bytes.clone();
        // Native/UI callbacks need not have a thread-local Tokio context.
        // Use Tauri's owned handle instead of panicking across the WebKit FFI boundary.
        tauri::async_runtime::handle().inner().spawn(async move {
            let mut last_meter = Instant::now();
            let mut turn_vad = auto_endpoint
                .then(|| SpeechGateVad::with_hangover_ms(DEFAULT_CAPTURE_RATE, CONVERSATION_HANGOVER_MS));
            let mut speech_started = !auto_endpoint;
            let mut end_emitted = false;
            let mut saw_nonzero_pcm = false;
            let mut consecutive_zero_bytes = 0usize;
            let mut mic_silent_emitted = false;
            while let Some(chunk) = rx.recv().await {
                if gen_ref.load(Ordering::SeqCst) != my_gen
                    || cap_gen_ref.load(Ordering::SeqCst) != my_cap_gen
                {
                    break;
                }
                let mut vad_to_emit: Option<(&'static str, Option<&'static str>)> = None;
                let mut hit_max_bytes = false;
                let (take_len, should_spec, forward_chunk, flush_preroll) = {
                    let mut g = buf.lock();
                    if cap_gen_ref.load(Ordering::SeqCst) != my_cap_gen {
                        break;
                    }
                    let take = if !speech_started {
                        let t = chunk.len().min(MAX_UTTERANCE_BYTES) & !1;
                        if t == 0 {
                            continue;
                        }
                        g.extend_from_slice(&chunk[..t]);
                        if g.len() > CONVERSATION_PRE_ROLL_BYTES {
                            let excess = (g.len() - CONVERSATION_PRE_ROLL_BYTES + 1) & !1;
                            let drop_n = excess.min(g.len());
                            g.drain(..drop_n);
                        }
                        t
                    } else {
                        let remain = MAX_UTTERANCE_BYTES.saturating_sub(g.len());
                        if remain == 0 {
                            hit_max_bytes = true;
                            0
                        } else {
                            let t = chunk.len().min(remain) & !1;
                            if t == 0 {
                                continue;
                            }
                            g.extend_from_slice(&chunk[..t]);
                            t
                        }
                    };
                    if hit_max_bytes {
                        (0, false, None, false)
                    } else {
                        let slice = &chunk[..take];
                        let mut fwd: Option<Vec<u8>> = None;
                        let mut is_preroll = false;
                        if let Some(vad) = turn_vad.as_mut() {
                            if !speech_started {
                                if vad.feed(slice) == Some(VadEvent::Start) {
                                    speech_started = true;
                                    vad_to_emit = Some(("speech_start", None));
                                    is_preroll = true;
                                    #[cfg(target_os = "macos")]
                                    if native_speech.is_some() || lazy_speech_factory.is_some() {
                                        fwd = Some(g.clone());
                                    }
                                }
                            } else {
                                #[cfg(target_os = "macos")]
                                if native_speech.is_some() {
                                    fwd = Some(slice.to_vec());
                                }
                                if !end_emitted
                                    && let Some(VadEvent::End { reason }) = vad.feed(slice)
                                {
                                    end_emitted = true;
                                    vad_to_emit = Some(("speech_end", Some(reason)));
                                }
                            }
                        } else {
                            #[cfg(target_os = "macos")]
                            if native_speech.is_some() {
                                fwd = Some(slice.to_vec());
                            }
                        }
                        let fire = if !speech_started {
                            false
                        } else {
                            #[cfg(target_os = "macos")]
                            let f = if native_speech.is_some() || lazy_speech_factory.is_some() {
                                false
                            } else {
                                early.lock().feed(slice)
                            };
                            #[cfg(not(target_os = "macos"))]
                            let f = early.lock().feed(slice);
                            f
                        };
                        (take, fire, fwd, is_preroll)
                    }
                };
                if hit_max_bytes {
                    if auto_endpoint
                        && !end_emitted
                        && gen_ref.load(Ordering::SeqCst) == my_gen
                        && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                    {
                        on_vad_event("speech_end", Some("max_duration"));
                    }
                    break;
                }
                if let Some((state, reason)) = vad_to_emit
                    && gen_ref.load(Ordering::SeqCst) == my_gen
                    && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                {
                    on_vad_event(state, reason);
                }
                if chunk_has_nonzero_pcm(&chunk[..take_len]) {
                    saw_nonzero_pcm = true;
                    consecutive_zero_bytes = 0;
                    if mic_silent_emitted {
                        mic_silent_emitted = false;
                        if gen_ref.load(Ordering::SeqCst) == my_gen
                            && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                        {
                            on_vad_event("mic_active", None);
                        }
                    }
                } else if !saw_nonzero_pcm {
                    consecutive_zero_bytes = consecutive_zero_bytes.saturating_add(take_len);
                    if !mic_silent_emitted && consecutive_zero_bytes >= SILENT_MIC_BYTES {
                        mic_silent_emitted = true;
                        if gen_ref.load(Ordering::SeqCst) == my_gen
                            && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                        {
                            on_vad_event("mic_silent", Some("zero_silence"));
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                if flush_preroll
                    && native_speech.is_none()
                    && let Some(factory) = lazy_speech_factory.as_ref()
                    && gen_ref.load(Ordering::SeqCst) == my_gen
                    && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                {
                    let f = factory.clone();
                    if let Ok(Ok(created)) = tokio::task::spawn_blocking(move || f()).await {
                        let mic_slot = mic_ref.lock();
                        if gen_ref.load(Ordering::SeqCst) == my_gen
                            && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                        {
                            *native_speech_slot.lock() = Some(created.clone());
                            native_speech = Some(created);
                        } else {
                            drop(mic_slot);
                            created.cancel();
                        }
                    }
                }
                #[cfg(not(target_os = "macos"))]
                let _ = flush_preroll;
                #[cfg(target_os = "macos")]
                if let (Some(speech), Some(pcm)) = (native_speech.as_ref(), forward_chunk) {
                    let speech_clone = speech.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        speech_clone.append_pcm16(&pcm);
                    })
                    .await;
                }
                #[cfg(not(target_os = "macos"))]
                let _ = forward_chunk;
                #[cfg(test)]
                drained_ref.fetch_add(take_len, Ordering::SeqCst);
                let now = Instant::now();
                if now.saturating_duration_since(last_meter) >= Duration::from_millis(66) {
                    let dt = now.saturating_duration_since(last_meter).as_secs_f64();
                    last_meter = now;
                    if gen_ref.load(Ordering::SeqCst) == my_gen
                        && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                    {
                        on_meter(normalized_mic_level(&chunk[..take_len]), dt);
                    }
                }
                if should_spec {
                    if gen_ref.load(Ordering::SeqCst) != my_gen
                        || cap_gen_ref.load(Ordering::SeqCst) != my_cap_gen
                        || session.kill_switch.is_killed()
                        || session.is_interrupted()
                    {
                        continue;
                    }
                    let stt_info = stt_ref
                        .lock()
                        .as_ref()
                        .map(|h| {
                            (
                                h.provider.clone(),
                                format!("openai-stt:{}", h.cfg.model),
                                h.cfg.effective_base_url().to_string(),
                            )
                        })
                        .or_else(|| {
                            auto_stt_ref.lock().as_ref().map(|h| {
                                (
                                    h.provider.clone(),
                                    format!("openai-stt:{}", h.cfg.model),
                                    h.cfg.effective_base_url().to_string(),
                                )
                            })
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
                        if gen_ref.load(Ordering::SeqCst) != my_gen
                            || cap_gen_ref.load(Ordering::SeqCst) != my_cap_gen
                        {
                            break;
                        }
                        if g.is_empty() {
                            continue;
                        }
                        let id = early.lock().mark_speculated();
                        (id, g.clone())
                    };
                    let s_clone = session.clone();
                    let e_clone = early.clone();
                    let g_clone = gen_ref.clone();
                    let cg_clone = cap_gen_ref.clone();
                    let c_clone = cancel.clone();
                    let partial_clone = on_partial.clone();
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
                        let lang_hint = locale_stt_language(s_clone.locale());
                        let res = tokio::select! {
                            biased;
                            _ = c_clone.notified() => {
                                if g_clone.load(Ordering::SeqCst) == my_gen {
                                    e_clone.lock().clear_speculation(spec_id);
                                }
                                return;
                            }
                            r = provider.transcribe_with_language(&trimmed, DEFAULT_CAPTURE_RATE, Some(lang_hint)) => r,
                        };
                        match res {
                            Ok(raw) if g_clone.load(Ordering::SeqCst) == my_gen => {
                                let cleaned = clean_and_filter_transcript(&raw);
                                let stored = e_clone.lock().store_result(spec_id, cleaned.clone());
                                if stored && cg_clone.load(Ordering::SeqCst) == my_cap_gen {
                                    let safe = sanitize_partial_transcript(&cleaned);
                                    if !safe.is_empty() {
                                        partial_clone(safe);
                                    }
                                }
                            }
                            _ => {
                                if g_clone.load(Ordering::SeqCst) == my_gen {
                                    e_clone.lock().clear_speculation(spec_id);
                                }
                            }
                        }
                    });
                    let mut slot = spec_slot.lock();
                    if gen_ref.load(Ordering::SeqCst) == my_gen
                        && cap_gen_ref.load(Ordering::SeqCst) == my_cap_gen
                    {
                        if let Some(prev) = slot.replace(jh) {
                            prev.abort();
                        }
                    } else {
                        jh.abort();
                        break;
                    }
                }
            }
        })
    }

    /// Stops capture, checks speech energy, enforces `keep_local` & governance
    /// `allowed_providers` (auditing `egress.blocked` on denial), transcribes via configured STT,
    /// and checks 12-language whole-utterance `is_stop`. Returns `cancelled: true` if superseded.
    #[cfg(test)]
    pub async fn stop_and_transcribe(
        &self,
        session: &dive_runtime::Session,
    ) -> Result<TranscriptResult, String> {
        self.stop_and_transcribe_for_generation(session, self.capture_generation()).await
    }

    pub async fn stop_and_transcribe_for_generation(
        &self,
        session: &dive_runtime::Session,
        my_gen: u64,
    ) -> Result<TranscriptResult, String> {
        let cancel = self.cancel_notify.lock().clone();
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
        let (cap_opt, drain_opt, started_at) = {
            let mut mic_slot = self.mic.lock();
            if self.generation.load(Ordering::SeqCst) != my_gen {
                return cancelled(0, 0, None);
            }
            (mic_slot.take(), self.drain_task.lock().take(), self.capture_started_at.lock().take())
        };
        let (had_real_mic, cap_err, frames, zero_silence, audio, native_speech_opt) =
            if let Some(mut cap) = cap_opt {
                cap.stop();
                let err = cap.take_error();
                let frames = cap.received_frames();
                let zero_sil = cap.is_delivering_zero_silence();
                if let Some(mut task) = drain_opt {
                    let abort = task.abort_handle();
                    let notified = cancel.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if self.generation.load(Ordering::SeqCst) != my_gen {
                        abort.abort();
                        return cancelled(0, 0, None);
                    }
                    tokio::select! {
                        biased;
                        _ = &mut notified => {
                            abort.abort();
                            return cancelled(0, 0, None);
                        }
                        res = tokio::time::timeout(Duration::from_millis(150), &mut task) => {
                            if res.is_err() {
                                abort.abort();
                            }
                        }
                    }
                }
                let mic_slot = self.mic.lock();
                if self.generation.load(Ordering::SeqCst) != my_gen {
                    drop(mic_slot);
                    return cancelled(0, 0, None);
                }
                // Bump capture_gen after draining buffered CoreAudio chunks so late polls
                // cannot mutate early/on_meter/spec_task. Take native_speech under mic lock
                // so a newly started session's handle can never be stolen.
                self.capture_gen.fetch_add(1, Ordering::SeqCst);
                let buf = std::mem::take(&mut *self.pcm_buf.lock());
                #[cfg(target_os = "macos")]
                let speech = self.native_speech.lock().take();
                #[cfg(not(target_os = "macos"))]
                let speech: Option<()> = None;
                drop(mic_slot);
                (true, err, frames, zero_sil, buf, speech)
            } else {
                let mic_slot = self.mic.lock();
                if self.generation.load(Ordering::SeqCst) != my_gen {
                    if let Some(task) = drain_opt {
                        task.abort();
                    }
                    return cancelled(0, 0, None);
                }
                self.capture_gen.fetch_add(1, Ordering::SeqCst);
                if let Some(task) = drain_opt {
                    task.abort();
                }
                let buf = std::mem::take(&mut *self.pcm_buf.lock());
                #[cfg(target_os = "macos")]
                let speech = self.native_speech.lock().take();
                #[cfg(not(target_os = "macos"))]
                let speech: Option<()> = None;
                drop(mic_slot);
                (false, None, 0, false, buf, speech)
            };
        #[cfg(not(target_os = "macos"))]
        let _ = native_speech_opt;
        let raw_ms = ((audio.len() / 2) as u64 * 1000 / DEFAULT_CAPTURE_RATE as u64) as u32;
        if !heard_speech(&audio, DEFAULT_CAPTURE_RATE) {
            #[cfg(target_os = "macos")]
            if let Some(s) = native_speech_opt {
                s.cancel();
            }
            if self.generation.load(Ordering::SeqCst) == my_gen {
                if let Some(st) = self.spec_task.lock().take() {
                    st.abort();
                }
                self.early.lock().reset();
            }
            if let Some(err) = cap_err {
                return Err(format!("microphone stream interrupted: {err}"));
            }
            if had_real_mic && zero_silence {
                return Err(
                    "microphone delivered only silence — check mute switch or input device in System Settings → Sound → Input"
                        .to_string(),
                );
            }
            let open_elapsed = started_at.map(|t| t.elapsed()).unwrap_or(Duration::ZERO);
            if had_real_mic
                && frames == 0
                && raw_ms == 0
                && open_elapsed >= Duration::from_millis(300)
            {
                #[cfg(target_os = "macos")]
                if matches!(
                    dive_macos::microphone_auth_status(),
                    dive_macos::MicAuthStatus::Denied | dive_macos::MicAuthStatus::Restricted
                ) {
                    return Err(
                        "microphone permission denied — enable MateDive in System Settings → Privacy & Security → Microphone"
                            .to_string(),
                    );
                }
                return Err("microphone delivered no audio frames (check selected input device)"
                    .to_string());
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
        let (trimmed_audio, vad_end_reason) = tokio::task::spawn_blocking(move || {
            trim_silence_with_vad(&audio, DEFAULT_CAPTURE_RATE)
        })
        .await
        .map_err(|e| format!("VAD trim task failed: {e}"))?;
        let sent_ms =
            ((trimmed_audio.len() / 2) as u64 * 1000 / DEFAULT_CAPTURE_RATE as u64) as u32;
        let stt_opt = self.effective_http_stt();
        #[cfg(target_os = "macos")]
        if stt_opt.is_none()
            && let Some(speech) = native_speech_opt
        {
            let on_device = speech.is_on_device();
            let provider_name = "macos-speech";
            let endpoint = (!on_device).then_some("https://speech.apple.com");
            if let Err(reason) =
                session.check_egress_with_offline(provider_name, endpoint, on_device)
            {
                speech.cancel();
                session.record_egress_blocked(provider_name, &reason).await;
                return Err(format!("STT blocked by privacy policy: {reason}"));
            }
            let policy =
                dive_governance::PolicyEngine::effective_policy(&*session.governance).await;
            if self.generation.load(Ordering::SeqCst) != my_gen {
                speech.cancel();
                return cancelled(raw_ms, sent_ms, vad_end_reason);
            }
            if let Some(allowed) = &policy.allowed_providers
                && !allowed
                    .iter()
                    .any(|p| dive_safety::EgressPolicy::provider_matches(p, provider_name))
            {
                speech.cancel();
                session
                    .record_egress_blocked(provider_name, "disallowed by allowed_providers")
                    .await;
                return Err("STT provider disallowed by governance policy".to_string());
            }
            let speech_fin = speech.clone();
            let mut fin_task =
                tokio::task::spawn_blocking(move || speech_fin.finish(Duration::from_millis(2500)));
            let raw = tokio::select! {
                biased;
                _ = cancel.notified() => {
                    speech.cancel();
                    return cancelled(raw_ms, sent_ms, vad_end_reason);
                }
                res = &mut fin_task => match res {
                    Ok(Ok(txt)) => txt,
                    Ok(Err(err)) => return Err(err),
                    Err(e) => return Err(format!("macOS speech task failed: {e}")),
                }
            };
            if self.generation.load(Ordering::SeqCst) != my_gen {
                return cancelled(raw_ms, sent_ms, vad_end_reason);
            }
            let cleaned = clean_and_filter_transcript(&raw);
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
            return Ok(TranscriptResult {
                transcript: cleaned,
                stopped,
                silence: false,
                cancelled: false,
                raw_ms,
                sent_ms,
                vad_end_reason: vad_end_reason.map(str::to_string),
                speculative_hit: false,
            });
        }
        #[cfg(target_os = "macos")]
        if let Some(s) = native_speech_opt {
            s.cancel();
        }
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
        // Check for a valid speculative pre-transcription hit (brief join: 1500ms local / 400ms remote; abort on timeout).
        let pending_spec = {
            if self.generation.load(Ordering::SeqCst) != my_gen {
                return cancelled(raw_ms, sent_ms, vad_end_reason);
            }
            self.spec_task.lock().take()
        };
        let spec_wait = if provider.is_local() {
            Duration::from_millis(1500)
        } else {
            Duration::from_millis(400)
        };
        let cached = if self.early.lock().has_active_speculation() {
            if let Some(jh) = pending_spec {
                let abort = jh.abort_handle();
                let notified = cancel.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.generation.load(Ordering::SeqCst) != my_gen {
                    abort.abort();
                    return cancelled(raw_ms, sent_ms, vad_end_reason);
                }
                tokio::select! {
                    biased;
                    _ = &mut notified => {
                        abort.abort();
                        return cancelled(raw_ms, sent_ms, vad_end_reason);
                    }
                    res = tokio::time::timeout(spec_wait, jh) => {
                        if res.is_err() {
                            abort.abort();
                        }
                    }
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
        let lang_hint = locale_stt_language(session.locale());
        let raw = tokio::select! {
            biased;
            _ = cancel.notified() => {
                return cancelled(raw_ms, sent_ms, vad_end_reason);
            }
            res = provider.transcribe_with_language(&trimmed_audio, DEFAULT_CAPTURE_RATE, Some(lang_hint)) => {
                res.map_err(|e| e.to_string())?
            }
        };
        if self.generation.load(Ordering::SeqCst) != my_gen {
            return cancelled(raw_ms, sent_ms, vad_end_reason);
        }
        let cleaned = clean_and_filter_transcript(&raw);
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

    pub fn tts_epoch(&self) -> u64 {
        self.tts_epoch.load(Ordering::SeqCst)
    }

    pub(crate) fn reserve_tts_pending(&self) -> TtsPendingGuard {
        self.tts_pending.fetch_add(1, Ordering::SeqCst);
        TtsPendingGuard(self.tts_pending.clone())
    }

    pub fn is_tts_muted(&self) -> bool {
        self.tts_muted.load(Ordering::SeqCst)
    }

    pub fn set_tts_muted(&self, muted: bool) {
        self.tts_muted.store(muted, Ordering::SeqCst);
        if muted {
            self.stop_speaking();
        }
    }

    pub fn speak_with_locale(
        &self,
        text: &str,
        locale: Option<dive_protocol::Locale>,
    ) -> Result<(), String> {
        if self.is_tts_muted() {
            return Ok(());
        }
        let _guard = {
            self.tts_pending.fetch_add(1, Ordering::SeqCst);
            TtsPendingGuard(self.tts_pending.clone())
        };
        if self.is_tts_muted() {
            return Ok(());
        }
        self.tts.speak_with_locale(text, locale).map_err(|e| e.to_string())
    }

    pub fn speak_with_locale_if_current(
        &self,
        text: &str,
        locale: Option<dive_protocol::Locale>,
        expected_epoch: u64,
    ) -> Result<bool, String> {
        if self.tts_epoch.load(Ordering::SeqCst) != expected_epoch || self.is_tts_muted() {
            return Ok(false);
        }
        let _guard = {
            self.tts_pending.fetch_add(1, Ordering::SeqCst);
            TtsPendingGuard(self.tts_pending.clone())
        };
        if self.tts_epoch.load(Ordering::SeqCst) != expected_epoch || self.is_tts_muted() {
            return Ok(false);
        }
        self.tts.speak_with_locale(text, locale).map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn stop_speaking(&self) {
        self.tts_epoch.fetch_add(1, Ordering::SeqCst);
        self.tts.stop();
    }

    pub fn capture_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    #[cfg(target_os = "macos")]
    fn clear_capture_locked(
        &self,
        mic_slot: &mut Option<MicCapture>,
    ) -> Option<Arc<dive_macos::MacSpeechSession>> {
        if let Some(mut cap) = mic_slot.take() {
            cap.stop();
        }
        let speech = self.native_speech.lock().take();
        *self.capture_started_at.lock() = None;
        if let Some(task) = self.drain_task.lock().take() {
            task.abort();
        }
        if let Some(st) = self.spec_task.lock().take() {
            st.abort();
        }
        self.early.lock().reset();
        self.pcm_buf.lock().clear();
        self.tts.stop();
        speech
    }

    #[cfg(not(target_os = "macos"))]
    fn clear_capture_locked(&self, mic_slot: &mut Option<MicCapture>) -> Option<()> {
        if let Some(mut cap) = mic_slot.take() {
            cap.stop();
        }
        *self.capture_started_at.lock() = None;
        if let Some(task) = self.drain_task.lock().take() {
            task.abort();
        }
        if let Some(st) = self.spec_task.lock().take() {
            st.abort();
        }
        self.early.lock().reset();
        self.pcm_buf.lock().clear();
        self.tts.stop();
        None
    }

    /// Prepare under the same lock used by conditional stop. Never hold it while
    /// opening hardware or making network requests. CAS keeps emergency invalidation
    /// effective even if it happens while preparation is holding the mic lock.
    fn prepare_capture(
        &self,
        expected: u64,
    ) -> Result<(u64, u64, Arc<tokio::sync::Notify>), String> {
        let (generation, capture_gen, cancel, old_speech) = {
            let mut mic = self.mic.lock();
            let generation = expected.checked_add(1).ok_or("capture generation exhausted")?;
            self.generation
                .compare_exchange(expected, generation, Ordering::SeqCst, Ordering::SeqCst)
                .map_err(|_| "listening cancelled".to_string())?;
            let capture_gen = self.capture_gen.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
            self.cancel_notify.lock().notify_waiters();
            let old_speech = self.clear_capture_locked(&mut mic);
            let cancel = Arc::new(tokio::sync::Notify::new());
            *self.cancel_notify.lock() = cancel.clone();
            (generation, capture_gen, cancel, old_speech)
        };
        #[cfg(target_os = "macos")]
        if let Some(s) = old_speech {
            s.cancel();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = old_speech;
        Ok((generation, capture_gen, cancel))
    }

    /// Conditional UI/hotkey cleanup can never close a later generation's stream.
    pub fn stop_all_if_generation(&self, expected: u64) -> bool {
        let old_speech = {
            let mut mic = self.mic.lock();
            let Some(next) = expected.checked_add(1) else { return false };
            if self
                .generation
                .compare_exchange(expected, next, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return false;
            }
            self.capture_gen.fetch_add(1, Ordering::SeqCst);
            self.cancel_notify.lock().notify_waiters();
            self.clear_capture_locked(&mut mic)
        };
        #[cfg(target_os = "macos")]
        if let Some(s) = old_speech {
            s.cancel();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = old_speech;
        true
    }

    /// Emergency stop invalidates in-flight opens immediately, before taking any
    /// locks; capture preparation cannot overwrite that invalidation.
    pub fn stop_all(&self) {
        self.tts_epoch.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.capture_gen.fetch_add(1, Ordering::SeqCst);
        self.cancel_notify.lock().notify_waiters();
        let old_speech = {
            let mut mic = self.mic.lock();
            self.clear_capture_locked(&mut mic)
        };
        #[cfg(target_os = "macos")]
        if let Some(s) = old_speech {
            s.cancel();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = old_speech;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Json;
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::HeaderMap;
    use axum::routing::post;
    use dive_governance::{AuditSink, LocalGovernance, PolicyBundle, PolicyEngine};
    use dive_protocol::Mode;
    use std::collections::VecDeque;

    struct MockSttState {
        hits: AtomicU64,
        finished: AtomicU64,
        started_notify: tokio::sync::Notify,
        finished_notify: tokio::sync::Notify,
        responses: Mutex<VecDeque<String>>,
        delay_ms: Mutex<u64>,
        seen_auth: Mutex<Vec<Option<String>>>,
        seen_multipart_ok: Mutex<Vec<bool>>,
        seen_bodies: Mutex<Vec<String>>,
    }

    async fn mock_transcribe(
        State(st): State<Arc<MockSttState>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Json<serde_json::Value> {
        st.hits.fetch_add(1, Ordering::SeqCst);
        st.seen_auth
            .lock()
            .push(headers.get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string));
        let body_lossy = String::from_utf8_lossy(&body).into_owned();
        let has_file = body_lossy.contains("name=\"file\"");
        let has_model = body_lossy.contains("name=\"model\"");
        st.seen_multipart_ok.lock().push(has_file && has_model);
        st.seen_bodies.lock().push(body_lossy);
        st.started_notify.notify_waiters();
        let delay = *st.delay_ms.lock();
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let text = st.responses.lock().pop_front().unwrap_or_else(|| "fallback text".to_string());
        st.finished.fetch_add(1, Ordering::SeqCst);
        st.finished_notify.notify_waiters();
        Json(serde_json::json!({ "text": text }))
    }

    async fn spawn_mock_stt(
        responses: Vec<&str>,
        delay_ms: u64,
    ) -> (String, Arc<MockSttState>, tokio::task::JoinHandle<()>) {
        let state = Arc::new(MockSttState {
            hits: AtomicU64::new(0),
            finished: AtomicU64::new(0),
            started_notify: tokio::sync::Notify::new(),
            finished_notify: tokio::sync::Notify::new(),
            responses: Mutex::new(responses.into_iter().map(str::to_string).collect()),
            delay_ms: Mutex::new(delay_ms),
            seen_auth: Mutex::new(Vec::new()),
            seen_multipart_ok: Mutex::new(Vec::new()),
            seen_bodies: Mutex::new(Vec::new()),
        });
        let app = axum::Router::new()
            .route("/v1/audio/transcriptions", post(mock_transcribe))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}/v1"), state, handle)
    }

    fn tone_pcm(amp: f32, ms: usize) -> Vec<u8> {
        let rate = DEFAULT_CAPTURE_RATE as usize;
        let count = (rate * ms) / 1000;
        let mut out = Vec::with_capacity(count * 2);
        for i in 0..count {
            let v = ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * amp * 32767.0)
                as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn silence_pcm(ms: usize) -> Vec<u8> {
        let rate = DEFAULT_CAPTURE_RATE as usize;
        vec![0u8; ((rate * ms) / 1000) * 2]
    }

    async fn wait_for_hits(state: &MockSttState, expected: u64) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while state.hits.load(Ordering::SeqCst) < expected && Instant::now() < deadline {
            tokio::select! {
                _ = state.started_notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        }
        assert_eq!(
            state.hits.load(Ordering::SeqCst),
            expected,
            "timed out waiting for {expected} STT HTTP hit(s)"
        );
    }

    async fn wait_for_finished(state: &MockSttState, expected: u64) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while state.finished.load(Ordering::SeqCst) < expected && Instant::now() < deadline {
            tokio::select! {
                _ = state.finished_notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        }
        assert_eq!(
            state.finished.load(Ordering::SeqCst),
            expected,
            "timed out waiting for {expected} STT HTTP completion(s)"
        );
    }

    async fn wait_for_spec_cached(voice: &VoiceController) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(jh) = voice.spec_task.lock().as_ref()
                && jh.is_finished()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("timed out waiting for speculative task to finish");
    }

    struct CountingRemoteStt {
        calls: AtomicU64,
    }

    #[async_trait::async_trait]
    impl SttProvider for CountingRemoteStt {
        fn name(&self) -> &str {
            "counting-remote"
        }
        fn is_local(&self) -> bool {
            false
        }
        async fn transcribe(
            &self,
            _pcm16_le: &[u8],
            _sample_rate: u32,
        ) -> Result<String, dive_voice::SttError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok("should never execute".into())
        }
    }

    fn make_session() -> (Arc<dive_runtime::Session>, Arc<LocalGovernance>) {
        let gov = Arc::new(LocalGovernance::default());
        let session =
            Arc::new(dive_runtime::Session::new(dive_action::fake_backends(), gov.clone()));
        (session, gov)
    }

    #[tokio::test]
    async fn delayed_stop_cannot_close_or_transcribe_a_newer_capture() {
        let (session, _gov) = make_session();
        let voice = Arc::new(VoiceController::new());
        let (_old_tx, old_rx) = tokio::sync::mpsc::channel(2);
        voice.start_with_test_rx(session.clone(), old_rx);
        let old_generation = voice.capture_generation();
        let ready = Arc::new(std::sync::Barrier::new(2));
        let go = Arc::new(std::sync::Barrier::new(2));
        let worker = {
            let voice = voice.clone();
            let session = session.clone();
            let ready = ready.clone();
            let go = go.clone();
            std::thread::spawn(move || {
                ready.wait();
                go.wait();
                tauri::async_runtime::block_on(
                    voice.stop_and_transcribe_for_generation(&session, old_generation),
                )
            })
        };
        ready.wait();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        voice.start_with_test_rx(session, rx);
        let new_generation = voice.capture_generation();
        go.wait();
        let result = worker.join().unwrap().unwrap();
        assert!(result.cancelled);
        assert_eq!(voice.capture_generation(), new_generation);
        tx.send(vec![0; 64]).await.unwrap();
        voice.wait_for_drained_bytes(64).await;
        voice.stop_all();
    }

    #[test]
    fn delayed_cancel_cannot_stop_a_capture_started_after_force_clear() {
        let (session, _gov) = make_session();
        let voice = Arc::new(VoiceController::new());
        let (_old_tx, old_rx) = tokio::sync::mpsc::channel(2);
        voice.start_with_test_rx(session.clone(), old_rx);
        let expected = voice.capture_generation();
        let ready = Arc::new(std::sync::Barrier::new(2));
        let go = Arc::new(std::sync::Barrier::new(2));
        let worker = {
            let voice = voice.clone();
            let ready = ready.clone();
            let go = go.clone();
            std::thread::spawn(move || {
                ready.wait();
                go.wait();
                voice.stop_all_if_generation(expected)
            })
        };
        ready.wait();
        voice.stop_all();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        voice.start_with_test_rx(session, rx);
        let newer = voice.capture_generation();
        go.wait();
        assert!(!worker.join().unwrap());
        assert_eq!(voice.capture_generation(), newer);
        assert!(voice.prepare_capture(expected).is_err(), "stale open must also be refused");
        tx.try_send(vec![0; 64]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while voice.drained_bytes.load(Ordering::SeqCst) < 64 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(voice.drained_bytes.load(Ordering::SeqCst), 64);
        voice.stop_all();
    }

    #[test]
    fn pcm_drain_starts_from_native_callback_without_tokio_context() {
        assert!(tokio::runtime::Handle::try_current().is_err());
        let (session, _gov) = make_session();
        let voice = VoiceController::new();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        voice.start_with_test_rx(session, rx);
        tx.try_send(vec![0; 64]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while voice.drained_bytes.load(Ordering::SeqCst) < 64 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(voice.drained_bytes.load(Ordering::SeqCst), 64);
        let abort = voice.drain_task.lock().as_ref().unwrap().abort_handle();
        voice.stop_all();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !abort.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(abort.is_finished(), "stop must cancel the native-started drain");
    }

    #[tokio::test]
    async fn speculative_early_stt_hits_and_detects_stop_phrase() {
        let (base_url, state, srv) = spawn_mock_stt(vec!["  open settings  ", "unused"], 0).await;
        let (session, _gov) = make_session();
        let voice = VoiceController::new();
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "whisper-local".into(),
                base_url: Some(base_url),
                api_key: Some("test-stt-token-123".into()),
            })
            .unwrap();

        let (tx, rx) = tokio::sync::mpsc::channel(16);
        voice.start_with_test_rx(session.clone(), rx);
        tx.send(tone_pcm(0.5, 450)).await.unwrap();
        tx.send(silence_pcm(700)).await.unwrap();
        wait_for_finished(&state, 1).await;
        wait_for_spec_cached(&voice).await;

        let res = voice.stop_and_transcribe(&session).await.unwrap();
        assert!(res.speculative_hit);
        assert!(!res.cancelled);
        assert!(!res.silence);
        assert!(!res.stopped);
        assert_eq!(res.transcript, "open settings");
        assert_eq!(state.hits.load(Ordering::SeqCst), 1, "must not fire duplicate fallback call");
        assert_eq!(state.seen_auth.lock()[0].as_deref(), Some("Bearer test-stt-token-123"));
        assert!(state.seen_multipart_ok.lock()[0]);
        srv.abort();

        // Verify stop phrase ("stop") sets stopped=true and host change drops previous API key.
        let (stop_url, stop_state, stop_srv) = spawn_mock_stt(vec!["stop."], 0).await;
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "whisper-local".into(),
                base_url: Some(stop_url),
                api_key: None,
            })
            .unwrap();
        let (tx2, rx2) = tokio::sync::mpsc::channel(16);
        voice.start_with_test_rx(session.clone(), rx2);
        tx2.send(tone_pcm(0.5, 450)).await.unwrap();
        tx2.send(silence_pcm(700)).await.unwrap();
        wait_for_finished(&stop_state, 1).await;
        wait_for_spec_cached(&voice).await;
        let stop_res = voice.stop_and_transcribe(&session).await.unwrap();
        assert!(stop_res.speculative_hit);
        assert!(stop_res.stopped);
        assert!(
            stop_state.seen_auth.lock()[0].is_none(),
            "API key must not be reused across different base URLs"
        );
        stop_srv.abort();
    }

    #[tokio::test]
    async fn voiced_burst_invalidates_speculative_cache_and_falls_back() {
        let (base_url, state, srv) =
            spawn_mock_stt(vec!["first draft", "final complete command"], 0).await;
        let (session, _gov) = make_session();
        let voice = VoiceController::new();
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "whisper-local".into(),
                base_url: Some(base_url),
                api_key: None,
            })
            .unwrap();

        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let speech = tone_pcm(0.5, 450);
        let silence = silence_pcm(700);
        let burst = tone_pcm(0.5, 120);
        let total = speech.len() + silence.len() + burst.len();
        voice.start_with_test_rx(session.clone(), rx);
        tx.send(speech).await.unwrap();
        tx.send(silence).await.unwrap();
        wait_for_finished(&state, 1).await;
        wait_for_spec_cached(&voice).await;

        // Trailing voiced burst invalidates cached speculative result deterministically.
        tx.send(burst).await.unwrap();
        voice.wait_for_drained_bytes(total).await;

        let res = voice.stop_and_transcribe(&session).await.unwrap();
        assert!(!res.speculative_hit);
        assert_eq!(res.transcript, "final complete command");
        assert_eq!(state.hits.load(Ordering::SeqCst), 2);
        srv.abort();
    }

    #[tokio::test]
    async fn mid_utterance_policy_and_keep_local_block_and_audit_egress() {
        // Case A: Mid-utterance governance allowed_providers revokes STT after speculative caching.
        let (base_url, state, srv) = spawn_mock_stt(vec!["draft"], 0).await;
        let (session, gov) = make_session();
        let voice = VoiceController::new();
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "whisper-local".into(),
                base_url: Some(base_url),
                api_key: None,
            })
            .unwrap();

        let (tx, rx) = tokio::sync::mpsc::channel(16);
        voice.start_with_test_rx(session.clone(), rx);
        tx.send(tone_pcm(0.5, 450)).await.unwrap();
        tx.send(silence_pcm(700)).await.unwrap();
        wait_for_finished(&state, 1).await;
        wait_for_spec_cached(&voice).await;

        gov.apply_remote_policy(PolicyBundle {
            policy_id: "deny-stt".into(),
            version: 2,
            allowed_modes: vec![Mode::DryRun, Mode::Guide, Mode::Background, Mode::Drive],
            allowed_providers: Some(vec!["ollama".into()]),
            extra_deny_substrings: vec![],
            require_confirm_for_all_mutations: false,
            allow_drive_mode: true,
            max_actions_per_minute: 60,
        })
        .await
        .unwrap();

        let err = voice.stop_and_transcribe(&session).await.unwrap_err();
        assert!(err.contains("governance policy"), "unexpected err: {err}");
        assert_eq!(state.hits.load(Ordering::SeqCst), 1, "must not run fallback call");
        let audits = gov.recent(10).await;
        assert!(audits.iter().any(|e| e.event_type == "egress.blocked"));
        srv.abort();

        // Case A2: Policy already revoked BEFORE pause -> zero speculative or fallback HTTP calls.
        let (pre_url, pre_state, pre_srv) = spawn_mock_stt(vec!["never"], 0).await;
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "whisper-local".into(),
                base_url: Some(pre_url),
                api_key: None,
            })
            .unwrap();
        let (tx_pre, rx_pre) = tokio::sync::mpsc::channel(16);
        let speech = tone_pcm(0.5, 450);
        let silence = silence_pcm(700);
        let total = speech.len() + silence.len();
        voice.start_with_test_rx(session.clone(), rx_pre);
        tx_pre.send(speech).await.unwrap();
        tx_pre.send(silence).await.unwrap();
        voice.wait_for_drained_bytes(total).await;
        let err_pre = voice.stop_and_transcribe(&session).await.unwrap_err();
        assert!(err_pre.contains("governance policy"));
        assert_eq!(pre_state.hits.load(Ordering::SeqCst), 0);
        pre_srv.abort();

        // Case B: keep_local blocks BOTH speculative pause and final remote STT with zero calls.
        let (session_b, gov_b) = make_session();
        session_b.set_keep_local(true);
        let remote_mock = Arc::new(CountingRemoteStt { calls: AtomicU64::new(0) });
        let voice_b = VoiceController::new();
        voice_b.set_test_stt_provider(
            "whisper-1",
            "https://api.openai.com/v1",
            remote_mock.clone(),
        );
        let (tx_b, rx_b) = tokio::sync::mpsc::channel(16);
        let speech_b = tone_pcm(0.5, 450);
        let silence_b = silence_pcm(700);
        let total_b = speech_b.len() + silence_b.len();
        voice_b.start_with_test_rx(session_b.clone(), rx_b);
        tx_b.send(speech_b).await.unwrap();
        tx_b.send(silence_b).await.unwrap();
        voice_b.wait_for_drained_bytes(total_b).await;
        let err_b = voice_b.stop_and_transcribe(&session_b).await.unwrap_err();
        assert!(err_b.contains("privacy policy"), "unexpected err: {err_b}");
        assert_eq!(remote_mock.calls.load(Ordering::SeqCst), 0);
        let audits_b = gov_b.recent(10).await;
        assert!(audits_b.iter().any(|e| e.event_type == "egress.blocked"));
    }

    #[tokio::test]
    async fn stop_all_mid_flight_supersedes_stop_and_transcribe() {
        let (base_url, state, srv) = spawn_mock_stt(vec!["late reply"], 400).await;
        let (session, _gov) = make_session();
        let voice = Arc::new(VoiceController::new());
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "whisper-local".into(),
                base_url: Some(base_url),
                api_key: None,
            })
            .unwrap();

        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let speech = tone_pcm(0.5, 450);
        let total = speech.len();
        voice.start_with_test_rx(session.clone(), rx);
        tx.send(speech).await.unwrap();
        voice.wait_for_drained_bytes(total).await;

        let v_stop = voice.clone();
        let st_wait = state.clone();
        let t0 = Arc::new(Mutex::new(None));
        let t0_stop = t0.clone();
        let cancel_task = tokio::spawn(async move {
            wait_for_hits(&st_wait, 1).await;
            *t0_stop.lock() = Some(Instant::now());
            v_stop.stop_all();
        });
        let res = voice.stop_and_transcribe(&session).await.unwrap();
        cancel_task.await.unwrap();
        let elapsed = t0.lock().expect("cancel fired after HTTP hit").elapsed();
        assert!(res.cancelled, "expected cancelled=true after mid-flight stop_all");
        assert!(res.transcript.is_empty());
        assert!(
            elapsed < Duration::from_millis(250),
            "stop_all must cancel in-flight STT promptly (took {elapsed:?})"
        );
        srv.abort();
    }

    #[tokio::test]
    async fn stt_multipart_includes_session_locale_language_hint() {
        let (base_url, state, srv) = spawn_mock_stt(vec!["你好"], 0).await;
        let (session, _gov) = make_session();
        session.set_locale(dive_protocol::Locale::ZhCn);
        let voice = VoiceController::new();
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "gemma4:latest".into(),
                base_url: Some(base_url),
                api_key: None,
            })
            .unwrap();

        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let speech = tone_pcm(0.5, 450);
        let total = speech.len();
        voice.start_with_test_rx(session.clone(), rx);
        tx.send(speech).await.unwrap();
        voice.wait_for_drained_bytes(total).await;

        let res = voice.stop_and_transcribe(&session).await.unwrap();
        assert_eq!(res.transcript, "你好");
        let bodies = state.seen_bodies.lock();
        assert_eq!(bodies.len(), 1);
        assert!(
            bodies[0].contains("name=\"language\"") && bodies[0].contains("\r\n\r\nzh\r\n"),
            "expected multipart language=zh, got: {}",
            &bodies[0][..bodies[0].len().min(400)]
        );
        srv.abort();
    }

    #[tokio::test]
    async fn auto_local_stt_fallback_and_filler_filtering() {
        let (local_url, _st_l, srv_l) = spawn_mock_stt(vec!["嗯。"], 0).await;
        let (explicit_url, _st_e, srv_e) = spawn_mock_stt(vec!["explicit wins"], 0).await;
        let (session, _gov) = make_session();
        let voice = VoiceController::new();

        // Populate auto_local_stt directly: filler transcript must become silence=true.
        let local_cfg = OpenAISttConfig {
            base_url: Some(local_url),
            model: "local-whisper".into(),
            api_key: None,
            language: None,
            timeout_secs: 15,
        };
        let local_p = OpenAISttProvider::new(local_cfg.clone()).unwrap();
        *voice.auto_local_stt.lock() =
            Some(SttHolder { cfg: local_cfg, provider: Arc::new(local_p) });
        assert_eq!(voice.status().stt_source.as_deref(), Some("local-auto"));

        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let speech = tone_pcm(0.5, 450);
        let total = speech.len();
        voice.start_with_test_rx(session.clone(), rx);
        tx.send(speech).await.unwrap();
        voice.wait_for_drained_bytes(total).await;
        let res = voice.stop_and_transcribe(&session).await.unwrap();
        assert!(res.silence);
        assert!(res.transcript.is_empty());

        // Explicit configured STT takes priority over auto_local_stt.
        voice
            .hydrate_stt_config(SttConfigInput {
                model: "explicit-whisper".into(),
                base_url: Some(explicit_url),
                api_key: None,
            })
            .unwrap();
        assert_eq!(voice.status().stt_source.as_deref(), Some("configured"));
        let (tx2, rx2) = tokio::sync::mpsc::channel(16);
        let speech2 = tone_pcm(0.5, 450);
        let total2 = speech2.len();
        voice.start_with_test_rx(session.clone(), rx2);
        tx2.send(speech2).await.unwrap();
        voice.wait_for_drained_bytes(total2).await;
        let res2 = voice.stop_and_transcribe(&session).await.unwrap();
        assert_eq!(res2.transcript, "explicit wins");
        assert!(!res2.silence);

        srv_l.abort();
        srv_e.abort();
    }

    #[tokio::test]
    async fn auto_endpoint_bounds_pre_roll_and_emits_start_and_end() {
        let (session, _gov) = make_session();
        let voice = VoiceController::new();
        type VadLog = Arc<Mutex<Vec<(&'static str, Option<&'static str>)>>>;
        let events: VadLog = Arc::new(Mutex::new(Vec::new()));
        let ev_cb = events.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        voice.start_with_test_rx_options(
            session,
            rx,
            true,
            Arc::new(move |state, reason| {
                ev_cb.lock().push((state, reason));
            }),
        );

        // Send 2 seconds of silence in 30ms chunks — pre-roll must stay bounded <= 500ms.
        let silence_30ms = vec![0u8; DEFAULT_CAPTURE_RATE as usize * 2 * 30 / 1000];
        let mut sent = 0usize;
        for _ in 0..66 {
            sent += silence_30ms.len();
            tx.send(silence_30ms.clone()).await.unwrap();
        }
        voice.wait_for_drained_bytes(sent).await;
        assert!(
            voice.pcm_buf.lock().len() <= CONVERSATION_PRE_ROLL_BYTES,
            "pre-roll buffer must remain bounded during silence"
        );
        assert!(events.lock().is_empty(), "silence must not trigger speech_start");

        // Send 180ms of speech-band audio (900 Hz).
        let count = DEFAULT_CAPTURE_RATE as usize * 30 / 1000;
        let mut speech_30ms = Vec::with_capacity(count * 2);
        for i in 0..count {
            let v = ((i as f32 * 900.0 * std::f32::consts::TAU / DEFAULT_CAPTURE_RATE as f32).sin()
                * 0.25
                * 32767.0) as i16;
            speech_30ms.extend_from_slice(&v.to_le_bytes());
        }
        for _ in 0..6 {
            sent += speech_30ms.len();
            tx.send(speech_30ms.clone()).await.unwrap();
        }
        voice.wait_for_drained_bytes(sent).await;
        assert_eq!(
            events.lock().first().copied(),
            Some(("speech_start", None)),
            "expected speech_start after voiced onset"
        );

        // Send 1260ms of trailing silence (42 * 30ms) — must emit speech_end("hangover").
        for _ in 0..42 {
            sent += silence_30ms.len();
            tx.send(silence_30ms.clone()).await.unwrap();
        }
        voice.wait_for_drained_bytes(sent).await;
        let got = events.lock().clone();
        assert_eq!(got.len(), 2, "expected exactly speech_start + speech_end, got {got:?}");
        assert_eq!(got[1], ("speech_end", Some("hangover")));
        voice.stop_all();
    }

    #[tokio::test]
    async fn live_zero_silence_emits_mic_silent_and_recovers_on_audio() {
        let (session, _gov) = make_session();
        let voice = VoiceController::new();
        type VadLog = Arc<Mutex<Vec<(&'static str, Option<&'static str>)>>>;

        let silence_100ms = vec![0u8; DEFAULT_CAPTURE_RATE as usize * 2 / 10];
        let nonzero_50ms = tone_pcm(0.25, 50);

        for auto_endpoint in [true, false] {
            let events: VadLog = Arc::new(Mutex::new(Vec::new()));
            let ev_cb = events.clone();
            let (tx, rx) = tokio::sync::mpsc::channel(64);
            voice.start_with_test_rx_options(
                session.clone(),
                rx,
                auto_endpoint,
                Arc::new(move |state, reason| {
                    ev_cb.lock().push((state, reason));
                }),
            );

            // Feed 2.6s of zero PCM — must emit mic_silent exactly once.
            let mut sent = 0usize;
            for _ in 0..26 {
                sent += silence_100ms.len();
                tx.send(silence_100ms.clone()).await.unwrap();
            }
            voice.wait_for_drained_bytes(sent).await;
            assert_eq!(
                events.lock().clone(),
                vec![("mic_silent", Some("zero_silence"))],
                "auto_endpoint={auto_endpoint}: expected single mic_silent event"
            );

            // Feeding non-zero PCM must clear with mic_active.
            sent += nonzero_50ms.len();
            tx.send(nonzero_50ms.clone()).await.unwrap();
            voice.wait_for_drained_bytes(sent).await;
            assert_eq!(
                events.lock().clone(),
                vec![("mic_silent", Some("zero_silence")), ("mic_active", None)],
                "auto_endpoint={auto_endpoint}: expected mic_active recovery"
            );

            // Subsequent long silence after real audio must NOT re-emit mic_silent.
            for _ in 0..26 {
                sent += silence_100ms.len();
                tx.send(silence_100ms.clone()).await.unwrap();
            }
            voice.wait_for_drained_bytes(sent).await;
            assert_eq!(
                events.lock().iter().filter(|(s, _)| *s == "mic_silent").count(),
                1,
                "auto_endpoint={auto_endpoint}: mic_silent must not re-fire after real audio"
            );
            voice.stop_all();
        }
    }
}
