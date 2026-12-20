use crate::overlay::OverlayController;
use dive_governance::PolicyEngine;
use dive_live::{LiveBackend, LiveConfig, LiveEvent, LiveKind, LiveSecret, Usage, connect_live};
use dive_mcp::McpHandler;
use dive_model::Decider;
use dive_overlay::BuddyVisualState;
use dive_runtime::{Session, SessionMcpHandler};
use dive_safety::EgressPolicy;
use dive_voice::{AudioPlayer, MicCapture, is_stop};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter};

const MAX_CONCURRENT_LIVE_TOOLS: usize = 16;
const LIVE_ALLOWED_TOOLS: &[&str] =
    &["matedive_observe", "matedive_act", "matedive_point", "matedive_set_mode", "matedive_stop"];

#[derive(Debug, Clone, Deserialize)]
pub struct LiveConfigInput {
    pub kind: LiveKind,
    pub model: String,
    pub url: Option<String>,
    pub api_key: Option<String>,
    pub voice: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveStreamStats {
    pub frames_sent: u64,
    pub frames_skipped: u64,
    pub crops_sent: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LiveFrameAction {
    Skip,
    SendFull,
    SendDelta(dive_protocol::Rect),
}

pub(crate) fn decide_live_frame(
    frame_changed: bool,
    changed_rect: Option<dive_protocol::Rect>,
    frame_w: u32,
    frame_h: u32,
    frames_sent: u64,
    supports_delta: bool,
) -> LiveFrameAction {
    if !frame_changed && frames_sent > 0 {
        return LiveFrameAction::Skip;
    }
    // Send full frame on #1, #9, #17, ... (1 full + 7 localized deltas when delta metadata is supported).
    if !supports_delta || frames_sent == 0 || frames_sent.is_multiple_of(8) {
        return LiveFrameAction::SendFull;
    }
    if let Some(rect) = changed_rect
        && dive_vision::should_send_delta_crop(rect, frame_w, frame_h)
    {
        return LiveFrameAction::SendDelta(rect);
    }
    LiveFrameAction::SendFull
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveUiStatus {
    pub connected: bool,
    pub kind: LiveKind,
    pub model: String,
    pub url: String,
    pub has_api_key: bool,
    pub mic_streaming: bool,
    pub video_streaming: bool,
    pub usage: Usage,
    pub stats: LiveStreamStats,
    pub last_error: Option<String>,
}

impl Default for LiveUiStatus {
    fn default() -> Self {
        Self {
            connected: false,
            kind: LiveKind::GeminiLive,
            model: "gemini-2.5-flash".to_string(),
            url: LiveKind::GeminiLive.default_ws_url().to_string(),
            has_api_key: false,
            mic_streaming: false,
            video_streaming: false,
            usage: Usage::default(),
            stats: LiveStreamStats::default(),
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveTranscriptEvent {
    pub role: &'static str,
    pub text: String,
    pub is_final: bool,
}

struct ActiveLive {
    generation: u64,
    provider_name: String,
    endpoint_url: String,
    secret_plain: Option<String>,
    backend: Arc<dyn LiveBackend>,
    mic: Option<MicCapture>,
    player: Option<Arc<AudioPlayer>>,
    tasks: Vec<JoinHandle<()>>,
    in_flight_tools: Arc<Mutex<BTreeMap<String, JoinHandle<()>>>>,
}

fn redact_with_secret(text: &str, secret: Option<&str>) -> String {
    let extras: Vec<String> =
        secret.into_iter().filter(|s| s.len() >= 4).map(ToString::to_string).collect();
    dive_safety::redact(text, &extras)
}

async fn check_live_policy(
    session: &Session,
    provider_name: &str,
    endpoint_url: &str,
) -> Result<(), String> {
    if session.kill_switch.is_killed() {
        return Err("kill switch active".to_string());
    }
    if let Err(reason) = session.check_egress_with_offline(provider_name, Some(endpoint_url), false)
    {
        session.record_egress_blocked(provider_name, &reason).await;
        return Err(reason);
    }
    let policy = session.governance.effective_policy().await;
    if let Some(allowed) = &policy.allowed_providers
        && !allowed.iter().any(|p| EgressPolicy::provider_matches(p, provider_name))
    {
        session.record_egress_blocked(provider_name, "disallowed by allowed_providers").await;
        return Err("live provider disallowed by governance policy".to_string());
    }
    Ok(())
}

/// Manages the Channel 2 full-duplex live multimodal WebSocket session
/// (OpenAI Realtime or Gemini Live) with strict per-turn/per-chunk egress & policy
/// enforcement, instant barge-in audio clearing, safety-gated MCP tool execution,
/// and immediate generation-guarded teardown on emergency stop.
pub struct LiveController {
    generation: Arc<AtomicU64>,
    cfg: Mutex<Option<LiveConfig>>,
    active: Mutex<Option<ActiveLive>>,
    status: Mutex<LiveUiStatus>,
}

impl Default for LiveController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LiveController {
    fn drop(&mut self) {
        self.stop_sync();
    }
}

impl LiveController {
    pub fn new() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(0)),
            cfg: Mutex::new(None),
            active: Mutex::new(None),
            status: Mutex::new(LiveUiStatus::default()),
        }
    }

    pub fn status(&self) -> LiveUiStatus {
        self.status.lock().clone()
    }

    /// Hydrates saved Live configuration into memory without rewriting macOS Keychain.
    pub fn hydrate_config(&self, input: LiveConfigInput) -> Result<LiveUiStatus, String> {
        self.apply_config(input, false)
    }

    pub fn set_config(&self, input: LiveConfigInput) -> Result<LiveUiStatus, String> {
        self.apply_config(input, true)
    }

    fn apply_config(
        &self,
        input: LiveConfigInput,
        persist_secret: bool,
    ) -> Result<LiveUiStatus, String> {
        if self.active.lock().is_some() {
            return Err("stop the active live session before changing configuration".to_string());
        }
        let new_url_opt = input.url.filter(|s| !s.trim().is_empty());
        let effective_url = new_url_opt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| input.kind.default_ws_url())
            .to_string();

        let mut cfg_guard = self.cfg.lock();
        // Preserve prior API key strictly when BOTH kind AND effective WS URL match.
        let existing_key = cfg_guard.as_ref().and_then(|prev| {
            let prev_url = prev
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| prev.kind.default_ws_url());
            if prev.kind == input.kind && prev_url == effective_url.as_str() {
                prev.api_key.clone()
            } else {
                None
            }
        });
        let api_key = match input.api_key {
            Some(k) if !k.trim().is_empty() => Some(LiveSecret::new(k.trim().to_string())),
            _ => existing_key,
        };
        let cfg = LiveConfig {
            kind: input.kind,
            model: input.model.trim().to_string(),
            url: new_url_opt,
            api_key,
            voice: input.voice.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
            system_instruction: None,
        };
        let valid_model = cfg.validate_model_name().map_err(|e| e.to_string())?;
        let valid_url = cfg.validate_ws_url().map_err(|e| e.to_string())?;
        let has_key = cfg.api_key.as_ref().is_some_and(|k| !k.is_empty());
        if persist_secret {
            let host_changed = cfg_guard.as_ref().is_some_and(|prev| {
                let prev_url = prev
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| prev.kind.default_ws_url());
                prev.kind != input.kind || prev_url != effective_url
            });
            if let Some(k) = cfg.api_key.as_ref().filter(|k| !k.is_empty()) {
                let _ = crate::storage::set_secret(crate::storage::SecretSlot::Live, k.expose());
            } else if host_changed {
                crate::storage::delete_secret(crate::storage::SecretSlot::Live);
            }
        }
        *cfg_guard = Some(cfg);
        drop(cfg_guard);

        let mut st = self.status.lock();
        st.kind = input.kind;
        st.model = valid_model;
        st.url = valid_url.as_str().to_string();
        st.has_api_key = has_key;
        st.last_error = None;
        Ok(st.clone())
    }

    pub async fn start(
        self: &Arc<Self>,
        app: AppHandle,
        session: Arc<Session>,
        overlay: Arc<OverlayController>,
        decider: Arc<dyn Decider>,
        speak_audio: bool,
        send_screen: bool,
    ) -> Result<LiveUiStatus, String> {
        let cfg =
            self.cfg.lock().clone().ok_or_else(|| "live provider not configured".to_string())?;
        let model = cfg.validate_model_name().map_err(|e| e.to_string())?;
        let ws_url = cfg.validate_ws_url().map_err(|e| e.to_string())?;
        let secret_plain =
            cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
        let provider_name = match cfg.kind {
            LiveKind::OpenaiRealtime => format!("openai-realtime:{model}"),
            LiveKind::GeminiLive => format!("gemini-live:{model}"),
        };
        let ws_url_str = ws_url.as_str().to_string();

        // Pre-connect egress + governance + kill-switch check.
        check_live_policy(&session, &provider_name, &ws_url_str).await?;

        self.stop_sync();
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;

        let backend = connect_live(cfg).await.map_err(|e| {
            let safe = redact_with_secret(&e.to_string(), secret_plain.as_deref());
            if self.generation.load(Ordering::SeqCst) == my_gen {
                let mut st = self.status.lock();
                st.last_error = Some(safe.clone());
                let _ = app.emit_to("main", "live://state", st.clone());
            }
            safe
        })?;

        // Post-handshake re-check: catch privacy/policy changes or emergency stop during connect.
        if self.generation.load(Ordering::SeqCst) != my_gen {
            backend.shutdown_sync();
            let _ = backend.close().await;
            return Err("live session cancelled".to_string());
        }
        if let Err(reason) = check_live_policy(&session, &provider_name, &ws_url_str).await {
            backend.shutdown_sync();
            let _ = backend.close().await;
            return Err(reason);
        }

        let Some(mut events_rx) = backend.take_events() else {
            backend.shutdown_sync();
            let _ = backend.close().await;
            return Err("live backend did not provide event stream".to_string());
        };

        let player = if speak_audio { AudioPlayer::start().ok().map(Arc::new) } else { None };
        let mic_pair = MicCapture::start(backend.audio_rate()).ok();
        let (mic, mic_rx) = match mic_pair {
            Some((m, rx)) => (Some(m), Some(rx)),
            None => (None, None),
        };
        let mic_streaming = mic.is_some();
        let video_streaming = send_screen && backend.max_fps() > 0.0;
        let in_flight_tools: Arc<Mutex<BTreeMap<String, JoinHandle<()>>>> =
            Arc::new(Mutex::new(BTreeMap::new()));

        // Publish ActiveLive BEFORE spawning pumps so an immediate Error/Closed/policy-block
        // can never be swallowed and leave a zombie connected: true session.
        let initial_snap = {
            let mut active = self.active.lock();
            if self.generation.load(Ordering::SeqCst) != my_gen || session.kill_switch.is_killed() {
                drop(active);
                if let Some(p) = player {
                    p.interrupt();
                }
                if let Some(mut m) = mic {
                    m.stop();
                }
                backend.shutdown_sync();
                let _ = backend.close().await;
                return Err("live session cancelled".to_string());
            }
            *active = Some(ActiveLive {
                generation: my_gen,
                provider_name: provider_name.clone(),
                endpoint_url: ws_url_str.clone(),
                secret_plain: secret_plain.clone(),
                backend: backend.clone(),
                mic,
                player: player.clone(),
                tasks: Vec::new(),
                in_flight_tools: in_flight_tools.clone(),
            });
            let mut st = self.status.lock();
            st.connected = true;
            st.mic_streaming = mic_streaming;
            st.video_streaming = video_streaming;
            st.usage = Usage::default();
            st.stats = LiveStreamStats::default();
            st.last_error = None;
            st.clone()
        };

        let mut spawned: Vec<JoinHandle<()>> = Vec::new();

        // 1. Mic PCM16 pump (re-checks keep_local & allowed_providers periodically).
        if let Some(mut rx) = mic_rx {
            let b = backend.clone();
            let s = session.clone();
            let gen_ref = self.generation.clone();
            let ctrl = self.clone();
            let app_m = app.clone();
            let pname = provider_name.clone();
            let url_m = ws_url_str.clone();
            let rate = backend.audio_rate();
            spawned.push(tauri::async_runtime::spawn(async move {
                let mut last_check = Instant::now() - Duration::from_secs(2);
                while let Some(chunk) = rx.recv().await {
                    if gen_ref.load(Ordering::SeqCst) != my_gen || s.kill_switch.is_killed() {
                        break;
                    }
                    if last_check.elapsed() >= Duration::from_millis(500) {
                        last_check = Instant::now();
                        if let Err(reason) = check_live_policy(&s, &pname, &url_m).await {
                            ctrl.finish_with_error(&app_m, my_gen, Some(reason));
                            break;
                        }
                    }
                    if b.send_audio(&chunk, rate).await.is_err() {
                        break;
                    }
                }
            }));
        }

        // 2. Screen frame pump (with per-tick kill_switch, keep_local, allowed_providers & scope match).
        if video_streaming {
            let b = backend.clone();
            let s = session.clone();
            let gen_ref = self.generation.clone();
            let ctrl = self.clone();
            let app_v = app.clone();
            let pname = provider_name.clone();
            let url_v = ws_url_str.clone();
            let interval_ms = (1000.0 / backend.max_fps().clamp(0.2, 2.0)).round() as u64;
            spawned.push(tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms));
                let mut frames_sent = 0u64;
                loop {
                    ticker.tick().await;
                    if gen_ref.load(Ordering::SeqCst) != my_gen || s.kill_switch.is_killed() {
                        break;
                    }
                    if let Err(reason) = check_live_policy(&s, &pname, &url_v).await {
                        ctrl.finish_with_error(&app_v, my_gen, Some(reason));
                        break;
                    }
                    let s_grab = s.clone();
                    let frame_opt = tauri::async_runtime::spawn_blocking(move || {
                        let scope = s_grab.scope();
                        s_grab.observe_once(scope).ok()?;
                        // Skip if target scope changed concurrently while grabbing.
                        if s_grab.scope() != scope {
                            return None;
                        }
                        s_grab.frames.latest()
                    })
                    .await
                    .ok()
                    .flatten();
                    let Some(frame) = frame_opt else {
                        continue;
                    };
                    if frame.jpeg.is_empty() {
                        continue;
                    }
                    // Current WS Live mediaChunks carry raw JPEG without crop-bbox metadata,
                    // so keep `supports_delta = false` until bbox-tagged frames land in R18.
                    let action = decide_live_frame(
                        frame.changed,
                        frame.changed_rect,
                        frame.width,
                        frame.height,
                        frames_sent,
                        false,
                    );
                    let (payload_opt, is_crop) = match action {
                        LiveFrameAction::Skip => {
                            if gen_ref.load(Ordering::SeqCst) != my_gen {
                                break;
                            }
                            let snap = {
                                let mut st = ctrl.status.lock();
                                st.stats.frames_skipped += 1;
                                st.clone()
                            };
                            let _ = app_v.emit_to("main", "live://state", snap);
                            continue;
                        }
                        LiveFrameAction::SendFull => (Some(frame.jpeg.to_vec()), false),
                        LiveFrameAction::SendDelta(rect) => {
                            let src = frame.jpeg.clone();
                            let fw = frame.width;
                            let fh = frame.height;
                            let crop_res = tauri::async_runtime::spawn_blocking(move || {
                                dive_vision::diff_box_crop_jpeg(&src, rect, fw, fh, 768)
                            })
                            .await;
                            match crop_res {
                                Ok(Ok(Some((bytes, _, _)))) if bytes.len() < frame.jpeg.len() => {
                                    (Some(bytes), true)
                                }
                                Ok(Ok(_)) => (Some(frame.jpeg.to_vec()), false),
                                Ok(Err(_)) | Err(_) => continue,
                            }
                        }
                    };
                    if let Some(bytes) = payload_opt {
                        if gen_ref.load(Ordering::SeqCst) != my_gen || s.kill_switch.is_killed() {
                            break;
                        }
                        if let Err(reason) = check_live_policy(&s, &pname, &url_v).await {
                            ctrl.finish_with_error(&app_v, my_gen, Some(reason));
                            break;
                        }
                        if gen_ref.load(Ordering::SeqCst) != my_gen || s.kill_switch.is_killed() {
                            break;
                        }
                        if b.send_image(&bytes).await.is_err() {
                            break;
                        }
                        if gen_ref.load(Ordering::SeqCst) != my_gen {
                            break;
                        }
                        frames_sent += 1;
                        let snap = {
                            let mut st = ctrl.status.lock();
                            st.stats.frames_sent += 1;
                            if is_crop {
                                st.stats.crops_sent += 1;
                            }
                            st.clone()
                        };
                        let _ = app_v.emit_to("main", "live://state", snap);
                    }
                }
            }));
        }

        // 3. Live event pump (audio playback, instant barge-in, redacted transcripts, safety-gated tools).
        {
            let b = backend.clone();
            let s = session.clone();
            let ov = overlay.clone();
            let dec = decider.clone();
            let p_ref = player.clone();
            let tools_map = in_flight_tools.clone();
            let gen_ref = self.generation.clone();
            let ctrl = self.clone();
            let app_e = app.clone();
            let sec_e = secret_plain.clone();
            spawned.push(tauri::async_runtime::spawn(async move {
                let mut err_out: Option<String> = None;
                while let Some(ev) = events_rx.recv().await {
                    if gen_ref.load(Ordering::SeqCst) != my_gen || s.kill_switch.is_killed() {
                        break;
                    }
                    match ev {
                        LiveEvent::AudioOut { pcm_24k } => {
                            if let Some(p) = &p_ref
                                && !s.kill_switch.is_killed()
                            {
                                p.push_pcm16(&pcm_24k, 24_000);
                            }
                        }
                        LiveEvent::Interrupted | LiveEvent::Activity { active: true } => {
                            if let Some(p) = &p_ref {
                                p.interrupt();
                            }
                            ov.set_state(BuddyVisualState::Listening, None);
                        }
                        LiveEvent::Activity { active: false } => {}
                        LiveEvent::TranscriptIn { text, is_final } => {
                            if is_final && is_stop(&text) {
                                crate::emergency_stop(&app_e, "live voice stop word");
                                break;
                            }
                            let safe = redact_with_secret(&text, sec_e.as_deref());
                            let _ = app_e.emit_to(
                                "main",
                                "live://transcript",
                                LiveTranscriptEvent { role: "user", text: safe, is_final },
                            );
                        }
                        LiveEvent::TranscriptOut { text } => {
                            let safe = redact_with_secret(&text, sec_e.as_deref());
                            let _ = app_e.emit_to(
                                "main",
                                "live://transcript",
                                LiveTranscriptEvent { role: "agent", text: safe, is_final: false },
                            );
                        }
                        LiveEvent::ToolCall { call_id, name, args } => {
                            if !LIVE_ALLOWED_TOOLS.contains(&name.as_str()) {
                                let _ = b
                                    .send_tool_result(
                                        &call_id,
                                        &name,
                                        &json!({ "error": "tool not allowlisted in live mode" }),
                                    )
                                    .await;
                                continue;
                            }
                            if name == "matedive_stop" {
                                crate::emergency_stop(&app_e, "live tool stop");
                                break;
                            }
                            let over_limit = {
                                let mut map_guard = tools_map.lock();
                                // Abort any previous task sharing the same call_id before overwriting.
                                if let Some(prev) = map_guard.remove(&call_id) {
                                    prev.abort();
                                }
                                if map_guard.len() >= MAX_CONCURRENT_LIVE_TOOLS {
                                    true
                                } else {
                                    let b_t = b.clone();
                                    let s_t = s.clone();
                                    let d_t = dec.clone();
                                    let tm = tools_map.clone();
                                    let gen_t = gen_ref.clone();
                                    let cid = call_id.clone();
                                    let n_t = name.clone();
                                    let tool_job = tauri::async_runtime::spawn(async move {
                                        let handler = SessionMcpHandler::new(s_t.clone(), d_t);
                                        let payload = match handler.call_tool(&n_t, args).await {
                                            Ok(v) => v,
                                            Err(e) => json!({ "error": e.to_string() }),
                                        };
                                        tm.lock().remove(&cid);
                                        if gen_t.load(Ordering::SeqCst) == my_gen
                                            && !s_t.kill_switch.is_killed()
                                        {
                                            let _ =
                                                b_t.send_tool_result(&cid, &n_t, &payload).await;
                                        }
                                    });
                                    map_guard.insert(call_id.clone(), tool_job);
                                    false
                                }
                            };
                            if over_limit {
                                let _ = b
                                    .send_tool_result(
                                        &call_id,
                                        &name,
                                        &json!({ "error": "too many concurrent tool calls" }),
                                    )
                                    .await;
                                continue;
                            }
                        }
                        LiveEvent::ToolCancel { ids } => {
                            let mut map_guard = tools_map.lock();
                            for id in ids {
                                if let Some(h) = map_guard.remove(&id) {
                                    h.abort();
                                }
                            }
                        }
                        LiveEvent::TurnComplete => {
                            ov.set_state(BuddyVisualState::Idle, None);
                        }
                        LiveEvent::Usage(u) => {
                            let snap = {
                                let mut st = ctrl.status.lock();
                                st.usage.in_text += u.in_text;
                                st.usage.in_audio += u.in_audio;
                                st.usage.in_image += u.in_image;
                                st.usage.out_text += u.out_text;
                                st.usage.out_audio += u.out_audio;
                                st.clone()
                            };
                            let _ = app_e.emit_to("main", "live://state", snap);
                        }
                        LiveEvent::Error(msg) => {
                            err_out = Some(redact_with_secret(&msg, sec_e.as_deref()));
                            break;
                        }
                        LiveEvent::Closed => break,
                    }
                }
                ctrl.finish_with_error(&app_e, my_gen, err_out);
            }));
        }

        // Attach spawned handles if this generation is still active; otherwise abort immediately.
        {
            let mut active = self.active.lock();
            if let Some(a) = active.as_mut()
                && a.generation == my_gen
            {
                a.tasks = spawned;
            } else {
                drop(active);
                for t in spawned {
                    t.abort();
                }
                return Ok(self.status());
            }
        }

        overlay.set_state(BuddyVisualState::Listening, Some("Live connected".into()));
        let _ = app.emit_to("main", "live://state", initial_snap.clone());
        Ok(initial_snap)
    }

    pub async fn send_text(&self, session: &Session, text: &str) -> Result<(), String> {
        let (backend, pname, url) = {
            let g = self.active.lock();
            let Some(a) = g.as_ref() else {
                return Err("live session not connected".to_string());
            };
            (a.backend.clone(), a.provider_name.clone(), a.endpoint_url.clone())
        };
        check_live_policy(session, &pname, &url).await?;
        backend.send_text(text).await.map_err(|e| e.to_string())
    }

    pub async fn interrupt(&self) -> Result<(), String> {
        let (backend, player) = {
            let g = self.active.lock();
            let Some(a) = g.as_ref() else {
                return Err("live session not connected".to_string());
            };
            (a.backend.clone(), a.player.clone())
        };
        if let Some(p) = player {
            p.interrupt();
        }
        backend.interrupt().await.map_err(|e| e.to_string())
    }

    pub async fn stop(&self, app: &AppHandle) -> LiveUiStatus {
        let backend = self.stop_sync_take_backend();
        if let Some(b) = backend {
            let _ = b.close().await;
        }
        let snap = self.status();
        let _ = app.emit_to("main", "live://state", snap.clone());
        snap
    }

    /// Stops an active live session immediately if its endpoint is non-loopback (for `keep_local`).
    pub fn stop_if_non_loopback(&self) {
        let should_stop = {
            let g = self.active.lock();
            g.as_ref().is_some_and(|a| !EgressPolicy::is_loopback_endpoint(&a.endpoint_url))
        };
        if should_stop {
            self.stop_sync();
        }
    }

    /// Immediate non-blocking teardown safe to invoke from `emergency_stop`,
    /// `CGEventTap` `KillAll`, or `Drop`.
    pub fn stop_sync(&self) {
        let _ = self.stop_sync_take_backend();
    }

    fn stop_sync_take_backend(&self) -> Option<Arc<dyn LiveBackend>> {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let old = self.active.lock().take();
        let mut st = self.status.lock();
        st.connected = false;
        st.mic_streaming = false;
        st.video_streaming = false;
        drop(st);
        if let Some(a) = old {
            for t in a.tasks {
                t.abort();
            }
            for (_, h) in std::mem::take(&mut *a.in_flight_tools.lock()) {
                h.abort();
            }
            if let Some(p) = a.player {
                p.interrupt();
            }
            if let Some(mut m) = a.mic {
                m.stop();
            }
            a.backend.shutdown_sync();
            Some(a.backend)
        } else {
            None
        }
    }

    fn finish_with_error(&self, app: &AppHandle, target_gen: u64, err: Option<String>) {
        let secret = {
            let g = self.active.lock();
            let Some(a) = g.as_ref().filter(|a| a.generation == target_gen) else {
                return;
            };
            a.secret_plain.clone()
        };
        let _ = self.stop_sync_take_backend();
        let snap = {
            let mut st = self.status.lock();
            if let Some(e) = err {
                st.last_error = Some(redact_with_secret(&e, secret.as_deref()));
            }
            st.clone()
        };
        let _ = app.emit_to("main", "live://state", snap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::Rect;

    #[test]
    fn live_frame_decision_uses_full_skip_delta_and_periodic_refresh() {
        let small = Rect::new(100.0, 100.0, 120.0, 80.0);
        let huge = Rect::new(0.0, 0.0, 1000.0, 700.0);
        assert_eq!(decide_live_frame(false, None, 1280, 800, 0, true), LiveFrameAction::SendFull);
        assert_eq!(decide_live_frame(false, None, 1280, 800, 1, true), LiveFrameAction::Skip);
        assert_eq!(
            decide_live_frame(true, Some(small), 1280, 800, 1, true),
            LiveFrameAction::SendDelta(small)
        );
        // Without bbox metadata support, stay on SendFull to preserve coordinate grounding.
        assert_eq!(
            decide_live_frame(true, Some(small), 1280, 800, 1, false),
            LiveFrameAction::SendFull
        );
        assert_eq!(
            decide_live_frame(true, Some(huge), 1280, 800, 2, true),
            LiveFrameAction::SendFull
        );
        assert_eq!(
            decide_live_frame(true, Some(small), 1280, 800, 8, true),
            LiveFrameAction::SendFull
        );
    }
}
