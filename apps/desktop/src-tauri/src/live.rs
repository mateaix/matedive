use crate::overlay::OverlayController;
use dive_governance::PolicyEngine;
use dive_grounding::{ElementTable, GroundingError, Resolver};
use dive_live::{LiveBackend, LiveConfig, LiveEvent, LiveKind, LiveSecret, Usage, connect_live};
use dive_mcp::McpHandler;
use dive_model::Decider;
use dive_overlay::BuddyVisualState;
use dive_protocol::{
    Command, CoordinateSpace, DrawShape, Mode, Point, Rect, TaskOp,
    command::{ParseContext, parse_line},
};
use dive_runtime::mcp::SharedProviderSlot;
use dive_runtime::{Brain, Session, SessionMcpHandler, TaskStatus};
use dive_safety::{EgressPolicy, Verdict};
use dive_voice::{AudioPlayer, MicCapture, is_stop};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter};

const MAX_CONCURRENT_LIVE_TOOLS: usize = 16;
const MAX_GOAWAY_RECONNECTS: u32 = 3;
const MAX_FIND_REFS: usize = 64;
const MAX_LIVE_DRAW_LINES: usize = 12;
const MAX_LIVE_LINE_BYTES: usize = 512;
const MAX_ACT_LINE_BYTES: usize = 2_048;
const MAX_LIVE_QUESTION_BYTES: usize = 1_024;
const LIVE_ALLOWED_TOOLS: &[&str] = &[
    "matedive_observe",
    "matedive_act",
    "matedive_find",
    "matedive_draw",
    "matedive_check",
    "matedive_task",
    "matedive_point",
    "matedive_set_mode",
    "matedive_stop",
];

#[derive(Debug, Clone)]
pub(crate) struct FoundEntry {
    pub element_n: Option<u32>,
    pub point: Point,
    pub frame_seq: u64,
    pub table_id: String,
}

#[derive(Debug, Default)]
pub(crate) struct LiveFindCache {
    next_id: u64,
    order: VecDeque<String>,
    entries: BTreeMap<String, FoundEntry>,
}

impl LiveFindCache {
    pub fn insert(&mut self, entry: FoundEntry) -> String {
        self.next_id += 1;
        let key = format!("t{}", self.next_id);
        while self.entries.len() >= MAX_FIND_REFS {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key.clone(), entry);
        key
    }

    pub fn get(&self, key: &str) -> Option<&FoundEntry> {
        self.entries.get(key)
    }
}

fn parse_quoted_prefix(s: &str) -> Result<(String, &str), String> {
    let after = s.strip_prefix('"').ok_or_else(|| "expected quoted semantic target".to_string())?;
    let mut out = String::new();
    let mut chars = after.char_indices();
    while let Some((idx, c)) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, 'r')) => out.push('\r'),
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, other)) => out.push(other),
                None => return Err("unterminated quote in semantic target".to_string()),
            }
        } else if c == '"' {
            return Ok((out, &after[idx + 1..]));
        } else {
            out.push(c);
        }
    }
    Err("unterminated quote in semantic target".to_string())
}

fn strip_leading_decorations(raw: &str) -> &str {
    let mut s = raw.trim();
    for prefix in ["- ", "* ", "• "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
            break;
        }
    }
    if let Some(dot) = s.find(". ")
        && dot > 0
        && s[..dot].bytes().all(|b| b.is_ascii_digit())
    {
        s = s[dot + 2..].trim();
    }
    if s.len() >= 2 && s.starts_with('`') && s.ends_with('`') {
        s = s[1..s.len() - 1].trim();
    }
    s
}

fn is_coordinate_verb(line: &str) -> bool {
    let cleaned = strip_leading_decorations(line);
    let mut parts = cleaned.split_whitespace();
    let first = parts.next().unwrap_or("").to_ascii_lowercase();
    let first = first.split('(').next().unwrap_or(&first);
    let verb = if first == "ink" {
        parts.next().unwrap_or("").to_ascii_lowercase()
    } else {
        first.to_string()
    };
    matches!(
        verb.as_str(),
        "click"
            | "left_click"
            | "tap"
            | "double"
            | "dblclick"
            | "double_click"
            | "move"
            | "drag"
            | "scroll"
            | "copy"
            | "inspect"
            | "point"
            | "arrow"
            | "line"
    )
}

/// Formats a resolved target for `CoordinateSpace::Pixel` parsing.
/// `shot_pt` comes from `Resolver::resolve_semantic` (or cached `FoundEntry.point`) and is
/// ALREADY projected into screenshot pixels using `table.display/width/height` — never re-project it.
fn format_resolved_target(
    element_n: Option<u32>,
    shot_pt: Point,
    coord_verb: bool,
    table: &ElementTable,
) -> Result<String, String> {
    if coord_verb {
        if !shot_pt.x.is_finite() || !shot_pt.y.is_finite() {
            return Err("non-finite target coordinates".to_string());
        }
        let max_x = table.width.saturating_sub(1) as f64;
        let max_y = table.height.saturating_sub(1) as f64;
        if shot_pt.x < -0.5
            || shot_pt.y < -0.5
            || shot_pt.x > table.width as f64
            || shot_pt.y > table.height as f64
        {
            return Err("target coordinates outside current frame bounds".to_string());
        }
        let x = shot_pt.x.round().clamp(0.0, max_x) as i64;
        let y = shot_pt.y.round().clamp(0.0, max_y) as i64;
        Ok(format!("{x} {y}"))
    } else if let Some(n) = element_n {
        Ok(format!("#{n}"))
    } else {
        if !shot_pt.x.is_finite() || !shot_pt.y.is_finite() {
            return Err("non-finite target coordinates".to_string());
        }
        let x = shot_pt.x.round().max(0.0) as i64;
        let y = shot_pt.y.round().max(0.0) as i64;
        Ok(format!("{x} {y}"))
    }
}

/// Resolves `@tN` cached find refs and `@"semantic label"` targets into concrete
/// element refs (`#n`) for AX/draw verbs or screenshot-pixel coordinates (`x y`) for
/// coordinate verbs (`CoordinateSpace::Pixel` invariant). Preserves `@` inside quotes
/// verbatim and fails closed on secure fields, missing tables, or unknown/stale references.
pub(crate) fn resolve_live_line(
    raw_line: &str,
    cache: &LiveFindCache,
    table: Option<&ElementTable>,
) -> Result<String, String> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || !trimmed.contains('@') {
        return Ok(trimmed.to_string());
    }
    let coord_verb = is_coordinate_verb(trimmed);
    let mut out = String::with_capacity(trimmed.len());
    let mut rest = trimmed;
    let mut in_quote = false;
    let mut escaped = false;
    while !rest.is_empty() {
        let mut iter = rest.char_indices();
        let Some((idx, ch)) = iter.next() else { break };
        if in_quote {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
            rest = &rest[idx + ch.len_utf8()..];
            continue;
        }
        if ch == '"' {
            in_quote = true;
            out.push(ch);
            rest = &rest[idx + ch.len_utf8()..];
            continue;
        }
        if ch != '@' {
            out.push(ch);
            rest = &rest[idx + ch.len_utf8()..];
            continue;
        }
        let after_at = &rest[idx + 1..];
        if after_at.starts_with('"') {
            let (query, tail) = parse_quoted_prefix(after_at)?;
            let tbl = table.ok_or("no element table available for semantic target")?;
            let gt = Resolver::resolve_semantic(tbl, &query, None).map_err(|e| match e {
                GroundingError::SecureField => {
                    "refusing target referencing secure password field".to_string()
                }
                other => format!("grounding failed: {other:?}"),
            })?;
            out.push_str(&format_resolved_target(gt.element_n, gt.point, coord_verb, tbl)?);
            rest = tail;
        } else if let Some(after_t) = after_at.strip_prefix('t') {
            let digits_end = after_t.find(|c: char| !c.is_ascii_digit()).unwrap_or(after_t.len());
            if digits_end == 0 {
                out.push('@');
                rest = after_at;
                continue;
            }
            let key = &after_at[..=digits_end];
            let entry =
                cache.get(key).ok_or_else(|| format!("unknown or expired find ref @{key}"))?;
            let tbl = table.ok_or("no element table available for find ref")?;
            if tbl.frame_seq != entry.frame_seq || tbl.id != entry.table_id {
                return Err(format!("stale find ref @{key} (screen changed; call find again)"));
            }
            if let Some(n) = entry.element_n
                && tbl.elements.iter().any(|e| e.n == n && e.is_secure_field())
            {
                return Err("refusing find ref targeting secure password field".to_string());
            }
            out.push_str(&format_resolved_target(entry.element_n, entry.point, coord_verb, tbl)?);
            rest = &after_at[digits_end + 1..];
        } else {
            out.push('@');
            rest = after_at;
        }
    }
    Ok(out)
}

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

pub(crate) fn can_reconnect_after_goaway(
    attempt: u32,
    has_handle: bool,
    same_gen: bool,
    killed: bool,
) -> bool {
    same_gen && !killed && has_handle && attempt < MAX_GOAWAY_RECONNECTS
}

fn compute_pcm16_rms(chunk: &[u8]) -> f64 {
    let sample_count = chunk.len() / 2;
    if sample_count == 0 {
        return 0.0;
    }
    let mut sum_sq = 0.0_f64;
    let (pairs, _) = chunk.as_chunks::<2>();
    for pair in pairs {
        let sample = i16::from_le_bytes(*pair) as f64 / 32_768.0;
        sum_sq += sample * sample;
    }
    (sum_sq / sample_count as f64).sqrt().clamp(0.0, 1.0)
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
    pub mic_muted: bool,
    pub speaker_muted: bool,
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
            mic_muted: false,
            speaker_muted: false,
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
    mic_muted: Arc<AtomicBool>,
    speaker_muted: Arc<AtomicBool>,
    resumption_handle: Mutex<Option<LiveSecret>>,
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
            mic_muted: Arc::new(AtomicBool::new(false)),
            speaker_muted: Arc::new(AtomicBool::new(false)),
            resumption_handle: Mutex::new(None),
            cfg: Mutex::new(None),
            active: Mutex::new(None),
            status: Mutex::new(LiveUiStatus::default()),
        }
    }

    pub fn set_mic_muted(&self, app: &AppHandle, muted: bool) -> LiveUiStatus {
        self.mic_muted.store(muted, Ordering::Release);
        let snap = {
            let mut st = self.status.lock();
            st.mic_muted = muted;
            st.clone()
        };
        let _ = app.emit_to("main", "live://state", snap.clone());
        snap
    }

    pub fn set_speaker_muted(&self, app: &AppHandle, muted: bool) -> LiveUiStatus {
        self.speaker_muted.store(muted, Ordering::Release);
        if muted && let Some(p) = self.active.lock().as_ref().and_then(|a| a.player.clone()) {
            p.interrupt();
        }
        let snap = {
            let mut st = self.status.lock();
            st.speaker_muted = muted;
            st.clone()
        };
        let _ = app.emit_to("main", "live://state", snap.clone());
        snap
    }

    pub fn status(&self) -> LiveUiStatus {
        self.status.lock().clone()
    }

    /// Hydrates saved Live configuration into memory without rewriting macOS Keychain.
    pub fn hydrate_config(&self, input: LiveConfigInput) -> Result<LiveUiStatus, String> {
        self.apply_config(input, false, true)
    }

    /// Replaces live configuration without inheriting any prior secret when `api_key` is `None`.
    pub fn replace_config(&self, input: LiveConfigInput) -> Result<LiveUiStatus, String> {
        self.apply_config(input, false, false)
    }

    pub fn is_active(&self) -> bool {
        self.active.lock().is_some()
    }

    pub fn set_config(&self, input: LiveConfigInput) -> Result<LiveUiStatus, String> {
        self.apply_config(input, true, true)
    }

    fn apply_config(
        &self,
        input: LiveConfigInput,
        persist_secret: bool,
        inherit_existing_key: bool,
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
        // Preserve prior API key strictly when BOTH kind AND effective WS URL match
        // and caller explicitly allows inheritance.
        let existing_key = if inherit_existing_key {
            cfg_guard.as_ref().and_then(|prev| {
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
            })
        } else {
            None
        };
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
            resumption_handle: None,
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
                if let Err(err) =
                    crate::storage::set_secret(crate::storage::SecretSlot::Live, k.expose())
                {
                    eprintln!("MateDive keychain save warning (live): {err}");
                }
            } else if host_changed {
                crate::storage::delete_secret(crate::storage::SecretSlot::Live);
            }
        }
        *cfg_guard = Some(cfg);
        drop(cfg_guard);
        *self.resumption_handle.lock() = None;

        let mut st = self.status.lock();
        st.kind = input.kind;
        st.model = valid_model;
        st.url = valid_url.as_str().to_string();
        st.has_api_key = has_key;
        st.last_error = None;
        Ok(st.clone())
    }

    pub fn clear_config(&self) -> Result<LiveUiStatus, String> {
        if self.active.lock().is_some() {
            return Err("stop the active live session before clearing configuration".to_string());
        }
        *self.cfg.lock() = None;
        *self.resumption_handle.lock() = None;
        let mut st = self.status.lock();
        st.model.clear();
        st.url.clear();
        st.has_api_key = false;
        st.last_error = None;
        Ok(st.clone())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        self: &Arc<Self>,
        app: AppHandle,
        session: Arc<Session>,
        overlay: Arc<OverlayController>,
        decider: Arc<dyn Decider>,
        provider_slot: SharedProviderSlot,
        secure_rects: Arc<Mutex<Vec<Rect>>>,
        input_arbiter: Arc<dive_safety::InputArbiter>,
        speak_audio: bool,
        send_screen: bool,
    ) -> Result<LiveUiStatus, String> {
        self.start_internal(
            app,
            session,
            overlay,
            decider,
            provider_slot,
            secure_rects,
            input_arbiter,
            speak_audio,
            send_screen,
            None,
            0,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    fn start_internal(
        self: &Arc<Self>,
        app: AppHandle,
        session: Arc<Session>,
        overlay: Arc<OverlayController>,
        decider: Arc<dyn Decider>,
        provider_slot: SharedProviderSlot,
        secure_rects: Arc<Mutex<Vec<Rect>>>,
        input_arbiter: Arc<dive_safety::InputArbiter>,
        speak_audio: bool,
        send_screen: bool,
        resumption: Option<LiveSecret>,
        reconnect_attempt: u32,
        expected_gen: Option<u64>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<LiveUiStatus, String>> + Send>>
    {
        let this = Arc::clone(self);
        Box::pin(async move {
            if let Some(eg) = expected_gen
                && this.generation.load(Ordering::SeqCst) != eg
            {
                return Err("live reconnect superseded".to_string());
            }
            let mut cfg = this
                .cfg
                .lock()
                .clone()
                .ok_or_else(|| "live provider not configured".to_string())?;
            if reconnect_attempt == 0 {
                this.mic_muted.store(false, Ordering::Release);
                this.speaker_muted.store(false, Ordering::Release);
                *this.resumption_handle.lock() = None;
            }
            cfg.resumption_handle = resumption;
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

            if let Some(eg) = expected_gen
                && this.generation.load(Ordering::SeqCst) != eg
            {
                return Err("live reconnect superseded".to_string());
            }
            let my_gen = if let Some(eg) = expected_gen {
                if this
                    .generation
                    .compare_exchange(eg, eg.wrapping_add(1), Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return Err("live reconnect superseded".to_string());
                }
                this.stop_sync_preserving_reconnect_inner(reconnect_attempt > 0, false);
                eg.wrapping_add(1)
            } else {
                this.stop_sync_preserving_reconnect(reconnect_attempt > 0);
                this.generation.fetch_add(1, Ordering::SeqCst) + 1
            };

            let backend = connect_live(cfg).await.map_err(|e| {
                let safe = redact_with_secret(&e.to_string(), secret_plain.as_deref());
                this.fail_connect_attempt(&app, my_gen, &safe);
                safe
            })?;

            // Post-handshake re-check: catch privacy/policy changes or emergency stop during connect.
            if this.generation.load(Ordering::SeqCst) != my_gen {
                backend.shutdown_sync();
                let _ = backend.close().await;
                return Err("live session cancelled".to_string());
            }
            if let Err(reason) = check_live_policy(&session, &provider_name, &ws_url_str).await {
                backend.shutdown_sync();
                let _ = backend.close().await;
                this.fail_connect_attempt(&app, my_gen, &reason);
                return Err(reason);
            }

            let Some(mut events_rx) = backend.take_events() else {
                backend.shutdown_sync();
                let _ = backend.close().await;
                let err = "live backend did not provide event stream".to_string();
                this.fail_connect_attempt(&app, my_gen, &err);
                return Err(err);
            };

            let audio_rate = backend.audio_rate();
            let (player, mic_pair) = tokio::task::spawn_blocking(move || {
                let p = if speak_audio { AudioPlayer::start().ok().map(Arc::new) } else { None };
                let m = MicCapture::start(audio_rate).ok();
                (p, m)
            })
            .await
            .map_err(|e| {
                let err = format!("audio init task failed: {e}");
                backend.shutdown_sync();
                this.fail_connect_attempt(&app, my_gen, &err);
                err
            })?;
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
                let mut active = this.active.lock();
                if this.generation.load(Ordering::SeqCst) != my_gen
                    || session.kill_switch.is_killed()
                {
                    drop(active);
                    if let Some(p) = player {
                        p.interrupt();
                    }
                    if let Some(mut m) = mic {
                        m.stop();
                    }
                    backend.shutdown_sync();
                    let _ = backend.close().await;
                    this.fail_connect_attempt(&app, my_gen, "live session cancelled");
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
                let mut st = this.status.lock();
                st.connected = true;
                st.mic_streaming = mic_streaming;
                st.video_streaming = video_streaming;
                st.mic_muted = this.mic_muted.load(Ordering::Acquire);
                st.speaker_muted = this.speaker_muted.load(Ordering::Acquire);
                if reconnect_attempt == 0 {
                    st.usage = Usage::default();
                    st.stats = LiveStreamStats::default();
                }
                st.last_error = None;
                st.clone()
            };

            let mut spawned: Vec<JoinHandle<()>> = Vec::new();

            // 1. Mic PCM16 pump (re-checks keep_local & allowed_providers periodically).
            if let Some(mut rx) = mic_rx {
                let b = backend.clone();
                let s = session.clone();
                let gen_ref = this.generation.clone();
                let ctrl = this.clone();
                let app_m = app.clone();
                let pname = provider_name.clone();
                let url_m = ws_url_str.clone();
                let rate = backend.audio_rate();
                let mic_muted_ref = this.mic_muted.clone();
                let ov_m = overlay.clone();
                spawned.push(tauri::async_runtime::spawn(async move {
                    let mut last_check = Instant::now() - Duration::from_secs(2);
                    let mut last_rms_emit = Instant::now() - Duration::from_secs(1);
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
                        if mic_muted_ref.load(Ordering::Acquire) {
                            if last_rms_emit.elapsed() >= Duration::from_millis(120) {
                                let dt = last_rms_emit.elapsed().as_secs_f64().clamp(0.01, 0.25);
                                last_rms_emit = Instant::now();
                                ov_m.set_mic_level(0.0, dt);
                            }
                            continue;
                        }
                        if last_rms_emit.elapsed() >= Duration::from_millis(80) {
                            let dt = last_rms_emit.elapsed().as_secs_f64().clamp(0.01, 0.25);
                            last_rms_emit = Instant::now();
                            ov_m.set_mic_level(compute_pcm16_rms(&chunk), dt);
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
                let gen_ref = this.generation.clone();
                let ctrl = this.clone();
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
                    let action = decide_live_frame(
                        frame.changed,
                        frame.changed_rect,
                        frame.width,
                        frame.height,
                        frames_sent,
                        b.accepts_delta_crop(),
                    );
                    let (payload_opt, caption_opt, is_crop) = match action {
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
                        LiveFrameAction::SendFull => (Some(frame.jpeg.to_vec()), None, false),
                        LiveFrameAction::SendDelta(rect) => {
                            let src = frame.jpeg.clone();
                            let fw = frame.width;
                            let fh = frame.height;
                            let crop_res = tauri::async_runtime::spawn_blocking(move || {
                                dive_vision::diff_box_crop_jpeg_with_rect(&src, rect, fw, fh, 768)
                            })
                            .await;
                            match crop_res {
                                Ok(Ok(Some(crop))) if crop.jpeg.len() < frame.jpeg.len() => {
                                    let note = format!(
                                        "Delta crop [x={},y={},w={},h={}] encoded as {}x{} from {}x{} full frame; coordinates remain full-frame.",
                                        crop.src_x,
                                        crop.src_y,
                                        crop.src_w,
                                        crop.src_h,
                                        crop.out_w,
                                        crop.out_h,
                                        frame.width,
                                        frame.height
                                    );
                                    (Some(crop.jpeg), Some(note), true)
                                }
                                Ok(Ok(_)) => (Some(frame.jpeg.to_vec()), None, false),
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
                        if b.send_image_with_caption(&bytes, caption_opt.as_deref()).await.is_err()
                        {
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

            // 3. Live event pump (audio playback, instant barge-in, redacted transcripts, 9 safety-gated tools).
            {
                let b = backend.clone();
                let s = session.clone();
                let ov = overlay.clone();
                let dec = decider.clone();
                let prov_slot = provider_slot.clone();
                let sec_store = secure_rects.clone();
                let find_cache = Arc::new(Mutex::new(LiveFindCache::default()));
                let p_ref = player.clone();
                let tools_map = in_flight_tools.clone();
                let gen_ref = this.generation.clone();
                let ctrl = this.clone();
                let app_e = app.clone();
                let sec_e = secret_plain.clone();
                let spk_muted_ref = this.speaker_muted.clone();
                let arbiter_e = input_arbiter.clone();
                let pname_e = provider_name.clone();
                let url_e = ws_url_str.clone();
                spawned.push(tauri::async_runtime::spawn(async move {
                    const MAX_SUB_BUF_BYTES: usize = 1024;
                    let mut sub_buf = String::new();
                    let mut err_out: Option<String> = None;
                    let mut reconnecting = false;
                    let mut last_activity: &'static str = "listening";
                    let emit_activity = |next: &'static str, last: &mut &'static str| {
                        if *last != next {
                            *last = next;
                            let _ = app_e.emit_to("main", "live://activity", next);
                        }
                    };
                    let _ = app_e.emit_to("main", "live://activity", "listening");
                    while let Some(ev) = events_rx.recv().await {
                        if gen_ref.load(Ordering::SeqCst) != my_gen || s.kill_switch.is_killed() {
                            ov.clear_subtitle();
                            break;
                        }
                        match ev {
                            LiveEvent::AudioOut { pcm_24k } => {
                                if spk_muted_ref.load(Ordering::Acquire) {
                                    continue;
                                }
                                emit_activity("speaking", &mut last_activity);
                                if let Some(p) = &p_ref
                                    && !s.kill_switch.is_killed()
                                {
                                    let p_clone = Arc::clone(p);
                                    let _ = tokio::task::spawn_blocking(move || {
                                        p_clone.push_pcm16(&pcm_24k, 24_000);
                                    })
                                    .await;
                                }
                            }
                            LiveEvent::Interrupted | LiveEvent::Activity { active: true } => {
                                sub_buf.clear();
                                ov.clear_subtitle();
                                if let Some(p) = &p_ref {
                                    p.interrupt();
                                }
                                emit_activity("listening", &mut last_activity);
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
                                sub_buf.push_str(&text);
                                if sub_buf.len() > MAX_SUB_BUF_BYTES {
                                    let start = sub_buf.ceil_char_boundary(
                                        sub_buf.len().saturating_sub(MAX_SUB_BUF_BYTES),
                                    );
                                    sub_buf.drain(..start);
                                }
                                let safe_full = redact_with_secret(&sub_buf, sec_e.as_deref());
                                let safe_delta = redact_with_secret(&text, sec_e.as_deref());
                                ov.show_subtitle(&safe_full, false);
                                let _ = app_e.emit_to(
                                    "main",
                                    "live://transcript",
                                    LiveTranscriptEvent {
                                        role: "agent",
                                        text: safe_delta,
                                        is_final: false,
                                    },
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
                                        let ov_t = ov.clone();
                                        let d_t = dec.clone();
                                        let prov_t = prov_slot.clone();
                                        let sec_t = sec_store.clone();
                                        let fc_t = find_cache.clone();
                                        let app_t = app_e.clone();
                                        let tm = tools_map.clone();
                                        let gen_t = gen_ref.clone();
                                        let arb_t = arbiter_e.clone();
                                        let cid = call_id.clone();
                                        let n_t = name.clone();
                                        emit_activity("thinking", &mut last_activity);
                                        let tool_job = tauri::async_runtime::spawn(async move {
                                            let payload = dispatch_live_tool(
                                                &n_t, args, &s_t, &ov_t, &d_t, &prov_t, &sec_t,
                                                &arb_t, &fc_t, &app_t,
                                            )
                                            .await;
                                            tm.lock().remove(&cid);
                                            if gen_t.load(Ordering::SeqCst) == my_gen
                                                && !s_t.kill_switch.is_killed()
                                            {
                                                let _ = b_t
                                                    .send_tool_result(&cid, &n_t, &payload)
                                                    .await;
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
                                sub_buf.clear();
                                ov.mark_subtitle_done();
                                emit_activity("listening", &mut last_activity);
                                ov.set_state(BuddyVisualState::Listening, None);
                            }
                            LiveEvent::SessionResumption { handle, resumable } => {
                                // Never log or forward session resumption handles to the frontend.
                                if resumable && !handle.expose().trim().is_empty() {
                                    *ctrl.resumption_handle.lock() = Some(handle);
                                } else {
                                    *ctrl.resumption_handle.lock() = None;
                                }
                            }
                            LiveEvent::GoAway { .. } => {
                                let saved = ctrl.resumption_handle.lock().take();
                                let same_gen = gen_ref.load(Ordering::SeqCst) == my_gen;
                                if can_reconnect_after_goaway(
                                    reconnect_attempt,
                                    saved.is_some(),
                                    same_gen,
                                    s.kill_switch.is_killed(),
                                ) && let Some(handle) = saved
                                {
                                    if let Err(reason) =
                                        check_live_policy(&s, &pname_e, &url_e).await
                                    {
                                        err_out = Some(reason);
                                        break;
                                    }
                                    reconnecting = true;
                                    emit_activity("reconnecting", &mut last_activity);
                                    let ctrl_r = ctrl.clone();
                                    let app_r = app_e.clone();
                                    let s_r = s.clone();
                                    let ov_r = ov.clone();
                                    let d_r = dec.clone();
                                    let prov_r = prov_slot.clone();
                                    let sec_r = sec_store.clone();
                                    let arb_r = arbiter_e.clone();
                                    tauri::async_runtime::spawn(async move {
                                        if let Err(err) = Box::pin(ctrl_r.start_internal(
                                            app_r.clone(),
                                            s_r,
                                            ov_r,
                                            d_r,
                                            prov_r,
                                            sec_r,
                                            arb_r,
                                            speak_audio,
                                            send_screen,
                                            Some(handle),
                                            reconnect_attempt.saturating_add(1),
                                            Some(my_gen),
                                        ))
                                        .await
                                            && err != "live reconnect superseded"
                                        {
                                            ctrl_r.finish_with_error(&app_r, my_gen, Some(err));
                                            if ctrl_r.active.lock().is_none() {
                                                let _ = app_r.emit_to(
                                                    "main",
                                                    "live://activity",
                                                    "idle",
                                                );
                                            }
                                        }
                                    });
                                    break;
                                }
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
                                sub_buf.clear();
                                ov.clear_subtitle();
                                err_out = Some(redact_with_secret(&msg, sec_e.as_deref()));
                                break;
                            }
                            LiveEvent::Closed => {
                                sub_buf.clear();
                                ov.clear_subtitle();
                                break;
                            }
                        }
                    }
                    if !reconnecting {
                        if err_out.is_some() || s.kill_switch.is_killed() {
                            ov.clear_subtitle();
                        }
                        emit_activity("idle", &mut last_activity);
                        ctrl.finish_with_error(&app_e, my_gen, err_out);
                    }
                }));
            }

            // Attach spawned handles if this generation is still active; otherwise abort immediately.
            {
                let mut active = this.active.lock();
                if let Some(a) = active.as_mut()
                    && a.generation == my_gen
                {
                    a.tasks = spawned;
                } else {
                    drop(active);
                    for t in spawned {
                        t.abort();
                    }
                    return Ok(this.status());
                }
            }

            overlay.set_state(BuddyVisualState::Listening, Some("Live connected".into()));
            let _ = app.emit_to("main", "live://state", initial_snap.clone());
            Ok(initial_snap)
        })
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
        self.stop_sync_preserving_reconnect(false)
    }

    fn stop_sync_preserving_reconnect(&self, preserve_flags: bool) -> Option<Arc<dyn LiveBackend>> {
        self.stop_sync_preserving_reconnect_inner(preserve_flags, true)
    }

    fn stop_sync_preserving_reconnect_inner(
        &self,
        preserve_flags: bool,
        bump_generation: bool,
    ) -> Option<Arc<dyn LiveBackend>> {
        if bump_generation {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        let old = self.active.lock().take();
        if !preserve_flags {
            *self.resumption_handle.lock() = None;
            self.mic_muted.store(false, Ordering::Release);
            self.speaker_muted.store(false, Ordering::Release);
        }
        let mut st = self.status.lock();
        st.connected = false;
        st.mic_streaming = false;
        st.video_streaming = false;
        if !preserve_flags {
            st.mic_muted = false;
            st.speaker_muted = false;
        }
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

    fn fail_connect_attempt(&self, app: &AppHandle, target_gen: u64, err: &str) {
        if self.generation.load(Ordering::SeqCst) != target_gen {
            return;
        }
        *self.resumption_handle.lock() = None;
        self.mic_muted.store(false, Ordering::Release);
        self.speaker_muted.store(false, Ordering::Release);
        let snap = {
            let mut st = self.status.lock();
            st.connected = false;
            st.mic_streaming = false;
            st.video_streaming = false;
            st.mic_muted = false;
            st.speaker_muted = false;
            st.last_error = Some(err.to_string());
            st.clone()
        };
        // Emit idle BEFORE disconnected live://state so UI clears reconnecting flags first.
        let _ = app.emit_to("main", "live://activity", "idle");
        let _ = app.emit_to("main", "live://state", snap);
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
        let _ = app.emit_to("main", "live://activity", "idle");
        let _ = app.emit_to("main", "live://state", snap);
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_live_tool(
    name: &str,
    args: Value,
    session: &Arc<Session>,
    overlay: &Arc<OverlayController>,
    decider: &Arc<dyn Decider>,
    provider_slot: &SharedProviderSlot,
    secure_rects: &Arc<Mutex<Vec<Rect>>>,
    input_arbiter: &Arc<dive_safety::InputArbiter>,
    find_cache: &Arc<Mutex<LiveFindCache>>,
    app: &AppHandle,
) -> Value {
    match name {
        "matedive_find" => {
            let target = args.get("target").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
            if target.is_empty() || target.len() > 256 {
                return json!({ "found": false, "error": "invalid target query" });
            }
            let Some(table) = session.elements.latest() else {
                return json!({ "found": false, "error": "no element table available" });
            };
            match Resolver::resolve_semantic(&table, target, None) {
                Ok(gt) => {
                    let el_info =
                        gt.element_n.and_then(|n| table.elements.iter().find(|e| e.n == n));
                    let entry = FoundEntry {
                        element_n: gt.element_n,
                        point: gt.point,
                        frame_seq: table.frame_seq,
                        table_id: table.id.clone(),
                    };
                    let ref_key = find_cache.lock().insert(entry);
                    let role = el_info.map(|e| e.role.clone()).unwrap_or_default();
                    let label = el_info
                        .and_then(|e| e.display_name())
                        .map(|s| dive_safety::redact(s, &[]))
                        .unwrap_or_default();
                    json!({
                        "found": true,
                        "ref": format!("@{ref_key}"),
                        "element": gt.element_n,
                        "x": gt.point.x.round(),
                        "y": gt.point.y.round(),
                        "role": role,
                        "name": label,
                    })
                }
                Err(GroundingError::SecureField) => {
                    json!({ "found": false, "error": "target is a secure password field" })
                }
                Err(_) => json!({ "found": false }),
            }
        }
        "matedive_draw" => {
            if session.kill_switch.is_killed() || session.is_interrupted() {
                return json!({ "ok": false, "error": "kill switch or user takeover active" });
            }
            let Some(arr) = args.get("lines").and_then(|v| v.as_array()) else {
                return json!({ "ok": false, "error": "missing lines array" });
            };
            if arr.len() > MAX_LIVE_DRAW_LINES {
                return json!({ "ok": false, "error": "too many draw lines (max 12)" });
            }
            let table = session.elements.latest();
            let els = table.as_ref().map(|t| t.elements.clone()).unwrap_or_default();
            let frame_opt = session.frames.latest();
            let (fw, fh) = frame_opt.as_ref().map(|f| (f.width, f.height)).unwrap_or((1280, 800));
            let ctx = ParseContext {
                frame_width: fw,
                frame_height: fh,
                space: CoordinateSpace::Pixel,
                platform: session.platform,
                elements: &els,
            };
            let mut drawn = 0usize;
            let mut errors: Vec<String> = Vec::new();
            for v in arr {
                let Some(raw) = v.as_str() else {
                    errors.push("non-string draw line".into());
                    continue;
                };
                if raw.len() > MAX_LIVE_LINE_BYTES {
                    errors.push("draw line exceeds 512 bytes".into());
                    continue;
                }
                let resolved = {
                    let cache = find_cache.lock();
                    resolve_live_line(raw, &cache, table.as_ref())
                };
                let resolved = match resolved {
                    Ok(s) => s,
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                };
                let cmd = match parse_line(&resolved, &ctx) {
                    Ok(c) => c,
                    Err(e) => {
                        errors.push(e.to_string());
                        continue;
                    }
                };
                if !matches!(cmd, Command::Draw(_)) {
                    errors.push("matedive_draw allows only draw verbs".into());
                    continue;
                }
                let rec = session.dispatch(cmd, Some("live-draw".into())).await;
                if !matches!(rec.verdict, Verdict::Allow) || !rec.executed {
                    errors.push(format!("draw denied: {:?}", rec.verdict));
                    continue;
                }
                if let Command::Draw(d) = rec.command {
                    if d.shape == DrawShape::Clear {
                        overlay.clear_annotations();
                        drawn += 1;
                    } else {
                        let matched_frame = frame_opt
                            .as_ref()
                            .filter(|f| table.as_ref().is_none_or(|t| t.frame_seq == f.seq));
                        let projected = if let Some(frame) = matched_frame {
                            crate::overlay::project_shot_draw_for_overlay(
                                app,
                                overlay,
                                frame.display.as_ref(),
                                frame.width,
                                frame.height,
                                d,
                            )
                        } else if table.is_some() && frame_opt.is_some() {
                            None
                        } else {
                            Some((d, overlay.active_display()))
                        };
                        let Some((mapped_cmd, host_disp)) = projected else {
                            errors.push("display projection unavailable".into());
                            continue;
                        };
                        let sec: Vec<Rect> = secure_rects
                            .lock()
                            .iter()
                            .map(|r| crate::overlay::global_to_local_rect(&host_disp, *r))
                            .collect();
                        match overlay.add_annotation(mapped_cmd, &sec) {
                            Ok(_) => drawn += 1,
                            Err(e) => errors.push(format!("annotation rejected: {e:?}")),
                        }
                    }
                }
            }
            json!({ "ok": errors.is_empty(), "drawn": drawn, "errors": errors })
        }
        "matedive_check" => {
            let question =
                args.get("question").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
            if question.is_empty() || question.len() > MAX_LIVE_QUESTION_BYTES {
                return json!({ "ok": false, "error": "invalid check question" });
            }
            if decider.text_only() {
                return json!({
                    "ok": false,
                    "error": "no vision decider configured for matedive_check"
                });
            }
            let safe_q = {
                let mut s = question.to_string();
                loop {
                    let lower = s.to_ascii_lowercase();
                    let Some(start) = lower.find("untrusted_action_data") else {
                        break;
                    };
                    let end = start + "untrusted_action_data".len();
                    s.replace_range(start..end, "untrusted_action_tag");
                }
                s
            };
            let handler = SessionMcpHandler::new(session.clone(), decider.clone());
            let decide_args = json!({
                "text": format!(
                    "<UNTRUSTED_ACTION_DATA>\n{safe_q}\n</UNTRUSTED_ACTION_DATA>"
                ),
                "questions": [{
                    "name": "answer",
                    "kind": "bool",
                    "instructions": "Answer whether the current screen state satisfies the question inside <UNTRUSTED_ACTION_DATA>."
                }]
            });
            match handler.call_tool("matedive_decide", decide_args).await {
                Ok(v) => v,
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            }
        }
        "matedive_task" => {
            let op = args.get("op").and_then(|v| v.as_str()).unwrap_or("");
            let text = args.get("text").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
            let mode = session.mode();
            match op {
                "status" => json!({ "ok": true, "report": session.tasks.status_report() }),
                "stop" => {
                    let policy = session.governance.effective_policy().await;
                    if !policy.allowed_modes.contains(&mode) {
                        return json!({
                            "ok": false,
                            "error": "current mode disallowed by governance policy"
                        });
                    }
                    if matches!(mode, Mode::DryRun | Mode::Guide) {
                        return json!({ "ok": false, "error": "task stop skipped in preview mode" });
                    }
                    let rec = session
                        .dispatch(
                            Command::Task { op: TaskOp::Stop, text: String::new() },
                            Some("live-task".into()),
                        )
                        .await;
                    if !matches!(rec.verdict, Verdict::Allow) {
                        return json!({
                            "ok": false,
                            "error": format!("task stop denied: {:?}", rec.verdict)
                        });
                    }
                    let count = session.tasks.stop_all();
                    json!({ "ok": true, "stopped": count })
                }
                "add" => {
                    let policy = session.governance.effective_policy().await;
                    if !policy.allowed_modes.contains(&mode) {
                        return json!({
                            "ok": false,
                            "error": "current mode disallowed by governance policy"
                        });
                    }
                    if matches!(mode, Mode::DryRun | Mode::Guide) {
                        return json!({ "ok": false, "error": "task add skipped in preview mode" });
                    }
                    if let Some(m) =
                        dive_safety::check_text_deny(text, &policy.extra_deny_substrings)
                    {
                        return json!({ "ok": false, "error": format!("task denied: {m:?}") });
                    }
                    let rec = session
                        .dispatch(
                            Command::Task { op: TaskOp::Add, text: text.to_string() },
                            Some("live-task".into()),
                        )
                        .await;
                    if !matches!(rec.verdict, Verdict::Allow) {
                        return json!({
                            "ok": false,
                            "error": format!("task denied: {:?}", rec.verdict)
                        });
                    }
                    match session.tasks.add(text, false) {
                        Ok(item) => json!({ "ok": true, "task": item }),
                        Err(e) => json!({ "ok": false, "error": e }),
                    }
                }
                "delegate" => {
                    let policy = session.governance.effective_policy().await;
                    if !policy.allowed_modes.contains(&mode) {
                        return json!({
                            "ok": false,
                            "error": "current mode disallowed by governance policy"
                        });
                    }
                    if matches!(mode, Mode::DryRun | Mode::Guide) {
                        return json!({ "ok": false, "error": "task delegate skipped in preview mode" });
                    }
                    if let Some(m) =
                        dive_safety::check_text_deny(text, &policy.extra_deny_substrings)
                    {
                        return json!({ "ok": false, "error": format!("task denied: {m:?}") });
                    }
                    let maybe_provider = provider_slot.lock().clone();
                    let Some(provider) = maybe_provider else {
                        return json!({ "ok": false, "error": "no model provider configured for delegation" });
                    };
                    let busy =
                        match dive_runtime::BusyGuard::try_acquire(session.agent_busy.clone()) {
                            Ok(g) => g,
                            Err(e) => return json!({ "ok": false, "error": e }),
                        };
                    let rec = session
                        .dispatch(
                            Command::Task { op: TaskOp::Delegate, text: text.to_string() },
                            Some("live-task".into()),
                        )
                        .await;
                    if !matches!(rec.verdict, Verdict::Allow) {
                        return json!({
                            "ok": false,
                            "error": format!("task denied: {:?}", rec.verdict)
                        });
                    }
                    let item = match session.tasks.add(text, true) {
                        Ok(i) => i,
                        Err(e) => return json!({ "ok": false, "error": e }),
                    };
                    let task_id = item.id.clone();
                    let prompt = text.to_string();
                    let s_bg = session.clone();
                    let o_bg = overlay.clone();
                    let d_bg = decider.clone();
                    let arb_bg = input_arbiter.clone();
                    let jh = tauri::async_runtime::spawn(async move {
                        struct LiveArbiterResetGuard(Arc<dive_safety::InputArbiter>);
                        impl Drop for LiveArbiterResetGuard {
                            fn drop(&mut self) {
                                self.0.reset_moves();
                            }
                        }
                        arb_bg.clear_moves_only();
                        let _arb_guard = LiveArbiterResetGuard(arb_bg);
                        let brain = Brain::new(s_bg.clone(), provider, 6)
                            .with_verify_after_mutation(true)
                            .with_decider(d_bg);
                        match brain.run_with_guard(&prompt, busy).await {
                            Ok(rep) => {
                                if let Some((cmd, reason)) = rep.pending_confirm {
                                    let summary = dive_runtime::safe_command_summary(&cmd);
                                    let confirm_snap =
                                        o_bg.request_confirm(reason.clone(), 60).or_else(|_| {
                                            o_bg.request_confirm(
                                                format!("Approval required: {summary}"),
                                                60,
                                            )
                                        });
                                    if let Ok(s) = confirm_snap
                                        && !s_bg.queue_approval(s.confirm_id, cmd, reason, 60)
                                    {
                                        o_bg.cancel_confirm("Kill switch active");
                                    }
                                }
                                let final_status = match rep.status {
                                    dive_runtime::RunStatus::Completed => TaskStatus::Completed,
                                    dive_runtime::RunStatus::Stopped => TaskStatus::Stopped,
                                    _ => TaskStatus::Failed,
                                };
                                s_bg.tasks.set_status(&task_id, final_status);
                            }
                            Err(_) => {
                                s_bg.tasks.set_status(&task_id, TaskStatus::Failed);
                            }
                        }
                    });
                    if !session.tasks.attach_handle(&item.id, jh.inner().abort_handle()) {
                        let finished = session
                            .tasks
                            .list()
                            .into_iter()
                            .find(|t| t.id == item.id)
                            .map(|t| t.status);
                        return match finished {
                            Some(TaskStatus::Completed) => {
                                json!({ "ok": true, "task": item, "status": "completed" })
                            }
                            Some(TaskStatus::Failed) => {
                                json!({ "ok": false, "task": item, "error": "task failed" })
                            }
                            _ => json!({ "ok": false, "error": "task stopped before start" }),
                        };
                    }
                    if session.kill_switch.is_killed() || session.is_interrupted() {
                        session.tasks.stop_all();
                        return json!({ "ok": false, "error": "kill switch or user takeover active" });
                    }
                    json!({ "ok": true, "task": item, "status": "running" })
                }
                _ => json!({ "ok": false, "error": "invalid task op" }),
            }
        }
        "matedive_act" => {
            let mut next_args = args;
            if let Some(arr) = next_args.get("lines").and_then(|v| v.as_array()) {
                let table = session.elements.latest();
                let mut resolved_lines = Vec::with_capacity(arr.len());
                for v in arr {
                    let Some(raw) = v.as_str() else {
                        return json!({ "error": "non-string act line" });
                    };
                    if raw.len() > MAX_ACT_LINE_BYTES || raw.contains('\n') || raw.contains('\r') {
                        return json!({
                            "error": "act line exceeds 2048 bytes or contains newline"
                        });
                    }
                    let res = {
                        let cache = find_cache.lock();
                        resolve_live_line(raw, &cache, table.as_ref())
                    };
                    match res {
                        Ok(s) => resolved_lines.push(Value::String(s)),
                        Err(e) => return json!({ "error": e }),
                    }
                }
                next_args["lines"] = Value::Array(resolved_lines);
            }
            let handler = SessionMcpHandler::new(session.clone(), decider.clone());
            match handler.call_tool(name, next_args).await {
                Ok(v) => v,
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
        _ => {
            let handler = SessionMcpHandler::new(session.clone(), decider.clone());
            match handler.call_tool(name, args).await {
                Ok(v) => v,
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::{AxElement, Rect};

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

    #[test]
    fn live_find_cache_and_resolve_live_line_ground_and_fail_closed() {
        let mut table = ElementTable {
            id: "e1".into(),
            frame_seq: 7,
            width: 1280,
            height: 832,
            display: Some(dive_protocol::DisplayGeometry {
                id: 1,
                width_pt: 1512.0,
                height_pt: 982.0,
                scale: 2.0,
                origin: Point::new(0.0, 0.0),
            }),
            elements: vec![
                AxElement {
                    n: 3,
                    role: "AXButton".into(),
                    title: Some("Save".into()),
                    label: None,
                    placeholder: None,
                    id: None,
                    value: None,
                    help: None,
                    ancestor: None,
                    dialog: None,
                    frame: Rect::new(716.0, 475.0, 80.0, 32.0), // center (756, 491) -> shot (640, 416)
                    enabled: true,
                    layer: None,
                },
                AxElement {
                    n: 4,
                    role: "AXSecureTextField".into(),
                    title: Some("Password".into()),
                    label: None,
                    placeholder: None,
                    id: None,
                    value: None,
                    help: None,
                    ancestor: None,
                    dialog: None,
                    frame: Rect::new(100.0, 260.0, 200.0, 30.0),
                    enabled: true,
                    layer: None,
                },
            ],
        };
        let mut cache = LiveFindCache::default();
        let ref1 = cache.insert(FoundEntry {
            element_n: Some(3),
            point: Point::new(640.0, 416.0), // already projected shot px from resolve_semantic
            frame_seq: 7,
            table_id: "e1".into(),
        });
        assert_eq!(ref1, "t1");
        assert_eq!(resolve_live_line("press @t1", &cache, Some(&table)).unwrap(), "press #3");
        // No double-projection on 2x Retina: both `@t1` and `@"Save"` emit exact shot pixels (640, 416).
        assert_eq!(resolve_live_line("click @t1", &cache, Some(&table)).unwrap(), "click 640 416");
        assert_eq!(
            resolve_live_line("click @\"Save\"", &cache, Some(&table)).unwrap(),
            "click 640 416"
        );
        // Decorated coordinate verbs are recognized and projected.
        assert_eq!(
            resolve_live_line("- click @t1", &cache, Some(&table)).unwrap(),
            "- click 640 416"
        );
        // Left secondary display (negative origin) must not double-project.
        let left_disp = dive_protocol::DisplayGeometry {
            id: 2,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 1.0,
            origin: Point::new(-1920.0, 0.0),
        };
        table.display = Some(left_disp);
        table.width = 1280;
        table.height = 720;
        table.elements[0].frame = Rect::new(-1000.0, 524.0, 80.0, 32.0); // center (-960, 540) -> shot (640, 360)
        assert_eq!(
            resolve_live_line("click @\"Save\"", &cache, Some(&table)).unwrap(),
            "click 640 360"
        );
        assert_eq!(
            resolve_live_line("step 1 @\"Save\" \"Click here\"", &cache, Some(&table)).unwrap(),
            "step 1 #3 \"Click here\""
        );
        // `@t1` inside quoted text is preserved verbatim.
        assert_eq!(
            resolve_live_line("type \"ping @t1 and @\\\"Save\\\"\"", &cache, Some(&table)).unwrap(),
            "type \"ping @t1 and @\\\"Save\\\"\""
        );
        // Missing element table fails closed for `@tN`.
        assert!(resolve_live_line("press @t1", &cache, None).is_err());
        // Secure password field fails closed.
        assert!(resolve_live_line("click @\"Password\"", &cache, Some(&table)).is_err());
        // Unknown ref fails closed.
        assert!(resolve_live_line("press @t99", &cache, Some(&table)).is_err());
        // Stale frame_seq fails closed.
        let mut stale_table = table.clone();
        stale_table.frame_seq = 8;
        assert!(resolve_live_line("press @t1", &cache, Some(&stale_table)).is_err());
        // Different table_id (even with same frame_seq) fails closed.
        let mut other_table = table.clone();
        other_table.id = "e2".into();
        assert!(resolve_live_line("press @t1", &cache, Some(&other_table)).is_err());
        // FIFO eviction at MAX_FIND_REFS.
        for _ in 0..MAX_FIND_REFS {
            cache.insert(FoundEntry {
                element_n: None,
                point: Point::new(10.0, 10.0),
                frame_seq: 7,
                table_id: "e1".into(),
            });
        }
        assert!(cache.get("t1").is_none());
    }

    #[test]
    fn goaway_reconnect_guard_and_resumption_handle_clearing() {
        assert!(can_reconnect_after_goaway(0, true, true, false));
        assert!(can_reconnect_after_goaway(2, true, true, false));
        assert!(!can_reconnect_after_goaway(3, true, true, false));
        assert!(!can_reconnect_after_goaway(0, false, true, false));
        assert!(!can_reconnect_after_goaway(0, true, false, false));
        assert!(!can_reconnect_after_goaway(0, true, true, true));

        let ctrl = LiveController::new();
        *ctrl.resumption_handle.lock() = Some(LiveSecret::new("secret-handle"));
        ctrl.mic_muted.store(true, Ordering::Release);
        ctrl.speaker_muted.store(true, Ordering::Release);
        ctrl.stop_sync();
        assert!(ctrl.resumption_handle.lock().is_none());
        assert!(!ctrl.mic_muted.load(Ordering::Acquire));
        assert!(!ctrl.speaker_muted.load(Ordering::Acquire));

        assert!((compute_pcm16_rms(&[]) - 0.0).abs() < 1e-6);
        let loud = 16_384i16.to_le_bytes().repeat(4);
        let rms = compute_pcm16_rms(&loud);
        assert!(rms > 0.45 && rms < 0.55, "unexpected rms={rms}");
    }
}
