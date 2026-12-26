//! Multi-provider Model Hub IPC commands, shared-key role routing (`brain`, `live`, `stt`,
//! `decider`), cross-host secret non-reuse guards, and `keep_local` / `allowed_providers`
//! governance enforcement.

use crate::live::{LiveConfigInput, LiveUiStatus};
use crate::storage::{self, PersistedLive, PersistedProvider, PersistedSettings, PersistedStt};
use crate::voice::{SttConfigInput, VoiceStatus};
use crate::{AppState, ProviderStatus, require_window};
use dive_live::{LiveConfig, LiveKind, LiveSecret};
use dive_model::{
    CliToolDiscovery, EnvPresetHint, LocalEngineDiscovery, ModelRoutes, PROVIDER_PRESETS,
    ProbeResult, ProviderConfig, ProviderKind, ProviderPreset, ProviderProfile, RedactedSecret,
    RoleRoute, SecretSource, TuningProfile, build_provider, detect_env_presets,
    discover_local_clis, discover_local_engines, find_preset, is_loopback_base_url,
    matches_trusted_origin, probe_provider, validate_env_var_name, validate_profile_id,
};
use dive_protocol::CoordinateSpace;
use dive_voice::{OpenAISttConfig, OpenAISttProvider, SttSecret};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{State, WebviewWindow};

/// Serializes mutating Model Hub commands so interleaved `upsert`/`delete`/`set_model_routes`
/// calls cannot lose updates or desync `settings.json` from active runtime slots.
static HUB_MUTATION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Serializes local CLI/engine discovery sweeps so concurrent calls reuse fresh cache.
static DISCOVERY_SCAN_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Serialize)]
pub struct ProviderProfileView {
    pub id: String,
    pub name: String,
    pub preset_id: Option<String>,
    pub kind: ProviderKind,
    pub base_url: Option<String>,
    pub effective_base_url: String,
    pub default_model: String,
    pub models: Vec<String>,
    pub credential_name: Option<String>,
    pub api_key_env: Option<String>,
    pub is_local: bool,
    pub coordinate_space: CoordinateSpace,
    pub tuning: TuningProfile,
    pub vision_max_edge: Option<u32>,
    pub prompt_caching: bool,
    pub timeout_secs: Option<u64>,
    pub secret_source: SecretSource,
    pub has_secret: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetStatus {
    pub limit_micro_usd: Option<u64>,
    pub spent_micro_usd: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelHubState {
    pub presets: &'static [ProviderPreset],
    pub providers: Vec<ProviderProfileView>,
    pub routes: ModelRoutes,
    pub detected_env_presets: Vec<EnvPresetHint>,
    pub keep_local: bool,
    pub allowed_providers: Option<Vec<String>>,
    pub budget: BudgetStatus,
    pub scan_interval_mins: u32,
    pub last_discovery: Option<DiscoveryReport>,
}

const MIN_BUDGET_MICRO_USD: u64 = 10_000; // $0.01
const MAX_BUDGET_MICRO_USD: u64 = 1_000_000_000; // $1,000
const MAX_IMPORT_JSON_BYTES: usize = 256 * 1024;
const MAX_IMPORT_PROFILES: usize = 64;

fn validate_budget_limit(limit: Option<u64>) -> Result<Option<u64>, String> {
    if let Some(v) = limit
        && !(MIN_BUDGET_MICRO_USD..=MAX_BUDGET_MICRO_USD).contains(&v)
    {
        return Err(
            "budget limit must be empty (unlimited) or between $0.01 and $1,000".to_string()
        );
    }
    Ok(limit)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportedProviderProfile {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    pub kind: ProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub default_model: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate_space: Option<CoordinateSpace>,
    #[serde(default)]
    pub tuning: TuningProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision_max_edge: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_caching: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

/// Secret-free portable configuration bundle. Intentionally omits `api_key` and `credential_name`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelHubExportBundle {
    pub version: u32,
    #[serde(default)]
    pub providers: Vec<ExportedProviderProfile>,
    #[serde(default)]
    pub routes: ModelRoutes,
    #[serde(default)]
    pub max_budget_micro_usd: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpsertProviderInput {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub preset_id: Option<String>,
    pub kind: ProviderKind,
    #[serde(default)]
    pub base_url: Option<String>,
    pub default_model: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default)]
    pub coordinate_space: Option<CoordinateSpace>,
    #[serde(default)]
    pub tuning: TuningProfile,
    #[serde(default)]
    pub vision_max_edge: Option<u32>,
    #[serde(default)]
    pub prompt_caching: Option<bool>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub auto_wire_roles: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeProfileInput {
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub preset_id: Option<String>,
    pub kind: ProviderKind,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api_key_env: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyRoutesResult {
    pub hub: ModelHubState,
    pub provider: Option<ProviderStatus>,
    pub voice: VoiceStatus,
    pub live: LiveUiStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscoveryReport {
    #[serde(default)]
    pub local_engines: Vec<LocalEngineDiscovery>,
    #[serde(default)]
    pub cli_tools: Vec<CliToolDiscovery>,
    #[serde(default)]
    pub env_presets: Vec<EnvPresetHint>,
    #[serde(default)]
    pub scanned_at_ms: u64,
}

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn is_discovery_cache_fresh(
    cached: Option<&DiscoveryReport>,
    interval_mins: u32,
    now_ms: u64,
) -> bool {
    let Some(report) = cached else {
        return false;
    };
    if interval_mins == 0 {
        // Manual-only mode always reuses whatever cache exists on disk/memory until force=true.
        return true;
    }
    if report.scanned_at_ms == 0 {
        return false;
    }
    let ttl_ms = u64::from(interval_mins).saturating_mul(60_000);
    now_ms.saturating_sub(report.scanned_at_ms) < ttl_ms
}

pub struct StartupRoutes {
    pub brain_cfg: Option<ProviderConfig>,
    pub brain_provider: Option<Arc<dyn dive_model::Provider>>,
    pub live: Option<LiveConfigInput>,
    pub stt: Option<SttConfigInput>,
}

fn clean_opt(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn fresh_credential_name(profile_id: &str) -> String {
    let suffix = &uuid::Uuid::new_v4().simple().to_string()[..12];
    let prefix_max = 64 - 2 - 1 - suffix.len(); // "p-" + "-" + 12 hex
    let trimmed: String = profile_id.chars().take(prefix_max).collect();
    format!("p-{trimmed}-{suffix}")
}

pub fn derive_live_kind(profile: &ProviderProfile) -> Option<LiveKind> {
    match profile.preset_id.as_deref() {
        Some("gemini") => return Some(LiveKind::GeminiLive),
        Some("openai") => return Some(LiveKind::OpenaiRealtime),
        _ => {}
    }
    match profile.kind {
        ProviderKind::Gemini => Some(LiveKind::GeminiLive),
        ProviderKind::Openai => Some(LiveKind::OpenaiRealtime),
        ProviderKind::OpenaiCompat => {
            let url_lower = profile.effective_base_url().to_ascii_lowercase();
            let model_lower = profile.default_model.to_ascii_lowercase();
            let name_lower = profile.name.to_ascii_lowercase();
            if (url_lower.starts_with("wss://") || url_lower.starts_with("ws://"))
                && (name_lower.contains("gemini") || model_lower.contains("gemini"))
            {
                Some(LiveKind::GeminiLive)
            } else if (url_lower.starts_with("wss://") || url_lower.starts_with("ws://"))
                && (name_lower.contains("realtime") || model_lower.contains("realtime"))
            {
                Some(LiveKind::OpenaiRealtime)
            } else {
                None
            }
        }
        ProviderKind::Anthropic | ProviderKind::Cli => None,
    }
}

fn extract_url_port(base_url: &str) -> Option<u16> {
    let trimmed = base_url.trim();
    let after_scheme = trimmed.split_once("://").map(|(_, rest)| rest).unwrap_or(trimmed);
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map(|(_, hp)| hp).unwrap_or(authority);
    let port_str = if let Some(rest) = host_port.strip_prefix('[') {
        let (_, tail) = rest.split_once(']')?;
        tail.strip_prefix(':')?
    } else {
        host_port.rsplit_once(':')?.1
    };
    port_str.parse::<u16>().ok()
}

fn is_non_stt_local_llm_url(base_url: &str) -> bool {
    is_loopback_base_url(base_url) && matches!(extract_url_port(base_url), Some(11434 | 1234))
}

/// Returns `false` for providers that do not implement OpenAI-compatible
/// `/v1/audio/transcriptions` (Anthropic, Gemini, CLI wrappers, Ollama, and LM Studio).
pub fn profile_supports_stt(prof: &ProviderProfile) -> bool {
    if matches!(prof.kind, ProviderKind::Anthropic | ProviderKind::Gemini | ProviderKind::Cli) {
        return false;
    }
    if prof
        .preset_id
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case("ollama") || p.eq_ignore_ascii_case("lmstudio"))
    {
        return false;
    }
    !is_non_stt_local_llm_url(prof.effective_base_url())
}

/// Self-heals persisted settings whose STT route points to a non-STT provider (such as
/// Ollama/LM Studio) by falling back to `RoleRoute::Local` so built-in macOS Speech and
/// auto-discovered local STT servers take effect instead of hitting HTTP 404.
pub fn sanitize_incompatible_stt_route(settings: &mut PersistedSettings) -> bool {
    let mut changed = false;
    if let RoleRoute::Profile { provider_id, .. } = &settings.routes.stt {
        let ok = settings
            .providers
            .iter()
            .find(|p| &p.id == provider_id)
            .is_some_and(profile_supports_stt);
        if !ok {
            settings.routes.stt = RoleRoute::Local;
            settings.stt = None;
            changed = true;
        }
    }
    if settings.providers.is_empty()
        && settings
            .stt
            .as_ref()
            .and_then(|s| s.base_url.as_deref())
            .is_some_and(is_non_stt_local_llm_url)
    {
        settings.stt = None;
        changed = true;
    }
    changed
}

/// Strictly resolves the WebSocket URL for a Live route.
/// Security invariant: NEVER silently fall back to the public OpenAI/Google cloud WS endpoint
/// when the profile points at a custom non-default HTTP(S) proxy or loopback host.
fn live_ws_url_for_profile(
    profile: &ProviderProfile,
    live_kind: LiveKind,
) -> Result<Option<String>, String> {
    let base = profile.effective_base_url();
    let lower = base.to_ascii_lowercase();
    if lower.starts_with("wss://") || lower.starts_with("ws://") {
        return Ok(Some(base.to_string()));
    }
    let trusted_http = match live_kind {
        LiveKind::OpenaiRealtime => "https://api.openai.com/v1",
        LiveKind::GeminiLive => "https://generativelanguage.googleapis.com",
    };
    if matches_trusted_origin(base, trusted_http) {
        Ok(None)
    } else {
        Err(format!(
            "custom base URL for '{}' cannot fall back to official cloud Live WebSocket; configure a wss:// endpoint",
            profile.id
        ))
    }
}

/// Checks `keep_local` and `allowed_providers` using ONLY canonical runtime identities
/// (never trusting user-chosen `profile.id`, and trusting `preset_id` only on matching origin).
fn check_policy_allowed(
    preset_id: Option<&str>,
    kind: ProviderKind,
    live_kind: Option<LiveKind>,
    model: &str,
    effective_base_url: &str,
    keep_local: bool,
    allowed_providers: Option<&[String]>,
) -> Result<(), String> {
    if keep_local && !is_loopback_base_url(effective_base_url) {
        return Err(
            "blocked by keep_local: only loopback (local) endpoints are permitted".to_string()
        );
    }
    if let Some(allowed) = allowed_providers {
        let qualified = format!("{}:{model}", kind.as_str());
        let live_id = live_kind.map(|lk| match lk {
            LiveKind::GeminiLive => "gemini-live",
            LiveKind::OpenaiRealtime => "openai-realtime",
        });
        let trusted_preset = preset_id
            .and_then(find_preset)
            .filter(|p| {
                matches_trusted_origin(effective_base_url, p.default_base_url)
                    || live_kind.is_some_and(|lk| {
                        p.live_kind == live_id
                            && matches_trusted_origin(effective_base_url, lk.default_ws_url())
                    })
            })
            .map(|p| p.id);
        let ok = allowed.iter().any(|entry| {
            let e = entry.trim();
            e.eq_ignore_ascii_case(kind.as_str())
                || e.eq_ignore_ascii_case(&qualified)
                || live_id.is_some_and(|l| e.eq_ignore_ascii_case(l))
                || trusted_preset.is_some_and(|p| e.eq_ignore_ascii_case(p))
        });
        if !ok {
            return Err("provider is disallowed by governance allowed_providers policy".to_string());
        }
    }
    Ok(())
}

/// Computes atomic 1-click route assignments for a newly added/updated profile when
/// `auto_wire_roles` is requested. Never overwrites existing non-disabled role assignments
/// (except Brain when `is_first_provider` is true), never mutates `live` while a live session
/// is active, and only auto-wires Live/STT for presets on their trusted origin.
fn compute_auto_wired_routes(
    current: &ModelRoutes,
    profile: &ProviderProfile,
    is_first_provider: bool,
    keep_local: bool,
    allowed_providers: Option<&[String]>,
    live_is_active: bool,
) -> ModelRoutes {
    if live_is_active {
        return current.clone();
    }
    let mut next = current.clone();
    let eff_base = profile.effective_base_url();

    if (next.brain == RoleRoute::Disabled || is_first_provider)
        && check_policy_allowed(
            profile.preset_id.as_deref(),
            profile.kind,
            None,
            &profile.default_model,
            eff_base,
            keep_local,
            allowed_providers,
        )
        .is_ok()
    {
        next.brain = RoleRoute::Profile { provider_id: profile.id.clone(), model: None };
    }

    let trusted_preset = profile
        .preset_id
        .as_deref()
        .and_then(find_preset)
        .filter(|p| matches_trusted_origin(eff_base, p.default_base_url));

    if let Some(preset) = trusted_preset {
        if !live_is_active
            && next.live == RoleRoute::Disabled
            && let (Some(live_kind), Some(live_model)) =
                (derive_live_kind(profile), preset.live_model)
            && live_ws_url_for_profile(profile, live_kind).is_ok()
            && check_policy_allowed(
                profile.preset_id.as_deref(),
                profile.kind,
                Some(live_kind),
                live_model,
                live_kind.default_ws_url(),
                keep_local,
                allowed_providers,
            )
            .is_ok()
        {
            next.live = RoleRoute::Profile {
                provider_id: profile.id.clone(),
                model: Some(live_model.to_string()),
            };
        }

        if next.stt == RoleRoute::Disabled {
            if let Some(stt_model) = preset.stt_model {
                if profile.kind != ProviderKind::Anthropic
                    && profile.kind != ProviderKind::Gemini
                    && profile.kind != ProviderKind::Cli
                    && check_policy_allowed(
                        profile.preset_id.as_deref(),
                        profile.kind,
                        None,
                        stt_model,
                        eff_base,
                        keep_local,
                        allowed_providers,
                    )
                    .is_ok()
                {
                    next.stt = RoleRoute::Profile {
                        provider_id: profile.id.clone(),
                        model: Some(stt_model.to_string()),
                    };
                }
            } else if preset.id == "gemini"
                && matches!(&next.live, RoleRoute::Profile { provider_id, .. } if provider_id == &profile.id)
            {
                next.stt = RoleRoute::Passthrough;
            }
        }
    }

    next
}

fn profile_to_view(profile: &ProviderProfile) -> ProviderProfileView {
    let (secret, source) = storage::resolve_profile_secret(profile);
    ProviderProfileView {
        id: profile.id.clone(),
        name: profile.name.clone(),
        preset_id: profile.preset_id.clone(),
        kind: profile.kind,
        base_url: profile.base_url.clone(),
        effective_base_url: profile.effective_base_url().to_string(),
        default_model: profile.default_model.clone(),
        models: profile.models.clone(),
        credential_name: profile.credential_name.clone(),
        api_key_env: profile.api_key_env.clone(),
        is_local: profile.is_loopback(),
        coordinate_space: profile.effective_coordinate_space(),
        tuning: profile.tuning,
        vision_max_edge: profile.vision_max_edge,
        prompt_caching: profile.effective_prompt_caching(),
        timeout_secs: profile.timeout_secs,
        secret_source: source,
        has_secret: secret.is_some(),
    }
}

fn current_budget_status(state: &AppState) -> BudgetStatus {
    BudgetStatus {
        limit_micro_usd: state.session.budget.limit_micro_usd(),
        spent_micro_usd: state.session.budget.spent_micro_usd(),
    }
}

async fn current_hub_state(state: &AppState) -> ModelHubState {
    let keep_local = state.session.keep_local();
    let policy = dive_governance::PolicyEngine::effective_policy(&*state.session.governance).await;
    let (providers, routes, scan_interval_mins) = {
        let s = state.settings.lock();
        (s.providers.clone(), s.routes.clone(), s.model_scan_interval_mins)
    };
    let last_discovery = state.discovery_cache.lock().clone();
    ModelHubState {
        presets: PROVIDER_PRESETS,
        providers: providers.iter().map(profile_to_view).collect(),
        routes,
        detected_env_presets: detect_env_presets(),
        keep_local,
        allowed_providers: policy.allowed_providers,
        budget: current_budget_status(state),
        scan_interval_mins,
        last_discovery,
    }
}

fn current_provider_status(state: &AppState) -> Option<ProviderStatus> {
    state.provider_cfg.lock().as_ref().map(|cfg| ProviderStatus {
        kind: cfg.kind,
        model: cfg.model.clone(),
        base_url: cfg.effective_base_url().to_string(),
        has_api_key: cfg.api_key.as_ref().is_some_and(|k| !k.is_empty()),
        coordinate_space: cfg.effective_coordinate_space(),
    })
}

fn find_profile<'a>(
    profiles: &'a [ProviderProfile],
    id: &str,
) -> Result<&'a ProviderProfile, String> {
    profiles.iter().find(|p| p.id == id).ok_or_else(|| format!("unknown provider profile '{id}'"))
}

fn effective_model_for_route(profile: &ProviderProfile, model_override: &Option<String>) -> String {
    model_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&profile.default_model)
        .to_string()
}

fn is_credential_shared(profiles: &[ProviderProfile], cred: &str, exclude_id: &str) -> bool {
    profiles.iter().any(|p| p.id != exclude_id && p.credential_name.as_deref() == Some(cred))
}

fn secret_for_profile(
    prof: &ProviderProfile,
    secret_override: Option<(&str, &Option<String>)>,
) -> Option<String> {
    if let Some((override_id, override_val)) = secret_override
        && override_id == prof.id
    {
        return override_val.clone();
    }
    storage::resolve_profile_secret(prof).0
}

struct PreparedRoutes {
    brain: Option<(ProviderConfig, Arc<dyn dive_model::Provider>)>,
    live: Option<LiveConfigInput>,
    stt: Option<SttConfigInput>,
}

/// Validates and builds runtime objects for ALL active roles BEFORE mutating Keychain or any
/// `AppState` slot, guaranteeing atomic all-or-nothing route activation and shared-key reuse.
fn prepare_routes(
    routes: &ModelRoutes,
    profiles: &[ProviderProfile],
    keep_local: bool,
    allowed_providers: Option<&[String]>,
    live_is_active: bool,
    secret_override: Option<(&str, &Option<String>)>,
    model_speed: storage::ModelSpeedPreset,
) -> Result<PreparedRoutes, String> {
    if live_is_active {
        return Err("stop the active live session before changing model routes".to_string());
    }

    // 1. Brain
    let brain = match &routes.brain {
        RoleRoute::Disabled | RoleRoute::Local | RoleRoute::Passthrough => None,
        RoleRoute::Profile { provider_id, model } => {
            let prof = find_profile(profiles, provider_id)?;
            let eff_model = effective_model_for_route(prof, model);
            check_policy_allowed(
                prof.preset_id.as_deref(),
                prof.kind,
                None,
                &eff_model,
                prof.effective_base_url(),
                keep_local,
                allowed_providers,
            )?;
            let secret = secret_for_profile(prof, secret_override);
            let mut cfg = ProviderConfig {
                kind: prof.kind,
                model: eff_model,
                base_url: Some(prof.effective_base_url().to_string()),
                api_key: secret.map(RedactedSecret::new),
                timeout_secs: prof.effective_timeout_secs(),
                coordinate_space: Some(prof.effective_coordinate_space()),
                tuning: prof.tuning,
                vision_max_edge: prof.vision_max_edge,
                prompt_caching: prof.effective_prompt_caching(),
            };
            apply_model_speed_override(
                &mut cfg,
                prof.tuning,
                prof.vision_max_edge,
                prof.timeout_secs,
                model_speed,
            );
            let provider = build_provider(cfg.clone()).map_err(|e| e.to_string())?;
            Some((cfg, provider))
        }
    };

    // 2. Live
    let live = match &routes.live {
        RoleRoute::Disabled | RoleRoute::Local | RoleRoute::Passthrough => None,
        RoleRoute::Profile { provider_id, model } => {
            let prof = find_profile(profiles, provider_id)?;
            let live_kind = derive_live_kind(prof).ok_or_else(|| {
                format!("provider '{}' does not support a live realtime protocol", prof.id)
            })?;
            let eff_model = effective_model_for_route(prof, model);
            let ws_url = live_ws_url_for_profile(prof, live_kind)?;
            let eff_url = ws_url.as_deref().unwrap_or_else(|| live_kind.default_ws_url());
            check_policy_allowed(
                prof.preset_id.as_deref(),
                prof.kind,
                Some(live_kind),
                &eff_model,
                eff_url,
                keep_local,
                allowed_providers,
            )?;
            let secret = secret_for_profile(prof, secret_override);
            let live_check = LiveConfig {
                kind: live_kind,
                model: eff_model.clone(),
                url: ws_url.clone(),
                api_key: secret.clone().map(LiveSecret::new),
                voice: None,
                system_instruction: None,
                resumption_handle: None,
            };
            live_check.validate_model_name().map_err(|e| e.to_string())?;
            live_check.validate_ws_url().map_err(|e| e.to_string())?;
            Some(LiveConfigInput {
                kind: live_kind,
                model: eff_model,
                url: ws_url,
                api_key: secret,
                voice: None,
            })
        }
    };

    // 3. STT
    let stt = match &routes.stt {
        RoleRoute::Disabled | RoleRoute::Local | RoleRoute::Passthrough => None,
        RoleRoute::Profile { provider_id, model } => {
            let prof = find_profile(profiles, provider_id)?;
            let eff_model = effective_model_for_route(prof, model);
            if eff_model.is_empty() || eff_model.len() > 128 {
                return Err("STT model name must be 1..=128 characters".to_string());
            }
            if !profile_supports_stt(prof) {
                return Err(format!(
                    "provider '{}' does not support OpenAI-compatible /v1/audio/transcriptions STT; select Local built-in speech or a dedicated STT endpoint",
                    prof.id
                ));
            }
            check_policy_allowed(
                prof.preset_id.as_deref(),
                prof.kind,
                None,
                &eff_model,
                prof.effective_base_url(),
                keep_local,
                allowed_providers,
            )?;
            let secret = secret_for_profile(prof, secret_override);
            // Pre-validate STT URL & provider construction before committing any slot.
            let stt_check = OpenAISttConfig {
                base_url: Some(prof.effective_base_url().to_string()),
                model: eff_model.clone(),
                api_key: secret.clone().map(SttSecret::new),
                language: None,
                timeout_secs: 60,
            };
            let _ = OpenAISttProvider::new(stt_check).map_err(|e| e.to_string())?;
            Some(SttConfigInput {
                model: eff_model,
                base_url: Some(prof.effective_base_url().to_string()),
                api_key: secret,
            })
        }
    };

    // 4. Decider (validated eagerly; LocalDecider remains active unless explicitly wired)
    if let RoleRoute::Profile { provider_id, model } = &routes.decider {
        let prof = find_profile(profiles, provider_id)?;
        let eff_model = effective_model_for_route(prof, model);
        check_policy_allowed(
            prof.preset_id.as_deref(),
            prof.kind,
            None,
            &eff_model,
            prof.effective_base_url(),
            keep_local,
            allowed_providers,
        )?;
        let cfg = ProviderConfig {
            kind: prof.kind,
            model: eff_model,
            base_url: Some(prof.effective_base_url().to_string()),
            api_key: None,
            timeout_secs: 30,
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: true,
        };
        cfg.validate_url().map_err(|e| e.to_string())?;
    }

    Ok(PreparedRoutes { brain, live, stt })
}

pub fn apply_model_speed_override(
    cfg: &mut ProviderConfig,
    base_tuning: TuningProfile,
    base_vision_max_edge: Option<u32>,
    base_timeout_secs: Option<u64>,
    model_speed: storage::ModelSpeedPreset,
) {
    let clamped_timeout = base_timeout_secs.map(|v| v.clamp(15, 300));
    match model_speed.tuning_override() {
        Some(t) => {
            cfg.tuning = t;
            cfg.vision_max_edge = None;
            cfg.timeout_secs = clamped_timeout.unwrap_or_else(|| t.default_timeout_secs());
        }
        None => {
            cfg.tuning = base_tuning;
            cfg.vision_max_edge = base_vision_max_edge;
            cfg.timeout_secs =
                clamped_timeout.unwrap_or_else(|| base_tuning.default_timeout_secs());
        }
    }
}

pub type PreparedBrain = (ProviderConfig, Arc<dyn dive_model::Provider>);

/// Validates and constructs the rebuilt Brain provider for a global Model Speed change
/// BEFORE persisting settings or mutating live state — zero split-brain on error.
pub fn prepare_brain_for_model_speed(
    state: &AppState,
    model_speed: storage::ModelSpeedPreset,
) -> Result<Option<PreparedBrain>, String> {
    let (mut cfg, base_tuning, base_edge, base_timeout) = {
        let Some(cur) = state.provider_cfg.lock().clone() else {
            return Ok(None);
        };
        let s = state.settings.lock();
        let active_prof = match &s.routes.brain {
            RoleRoute::Profile { provider_id, .. } => {
                s.providers.iter().find(|p| &p.id == provider_id)
            }
            _ => None,
        };
        let base_tuning = active_prof.map(|p| p.tuning).unwrap_or(TuningProfile::Balanced);
        let base_edge = active_prof.and_then(|p| p.vision_max_edge);
        let base_timeout = active_prof.and_then(|p| p.timeout_secs);
        (cur, base_tuning, base_edge, base_timeout)
    };
    apply_model_speed_override(&mut cfg, base_tuning, base_edge, base_timeout, model_speed);
    let provider = build_provider(cfg.clone()).map_err(|e| e.to_string())?;
    Ok(Some((cfg, provider)))
}

fn commit_prepared_routes(state: &AppState, prepared: PreparedRoutes) -> Result<(), String> {
    if let Some(live_in) = prepared.live {
        state.live.replace_config(live_in)?;
    } else {
        state.live.clear_config()?;
    }
    if let Some(stt_in) = prepared.stt {
        state.voice.replace_stt_config(stt_in)?;
    } else {
        state.voice.clear_stt_config();
    }
    match prepared.brain {
        Some((cfg, provider)) => {
            let warm_prov = provider.clone();
            *state.provider_cfg.lock() = Some(cfg);
            *state.provider.lock() = Some(provider);
            crate::maybe_warm_provider(&state.session, warm_prov);
        }
        None => {
            *state.provider_cfg.lock() = None;
            *state.provider.lock() = None;
        }
    }
    Ok(())
}

fn sync_legacy_mirrors(s: &mut PersistedSettings) {
    s.provider = match &s.routes.brain {
        RoleRoute::Profile { provider_id, model } => {
            s.providers.iter().find(|p| &p.id == provider_id).map(|p| PersistedProvider {
                kind: p.kind,
                model: effective_model_for_route(p, model),
                base_url: Some(p.effective_base_url().to_string()),
            })
        }
        _ => None,
    };
    s.stt = match &s.routes.stt {
        RoleRoute::Profile { provider_id, model } => {
            s.providers.iter().find(|p| &p.id == provider_id).map(|p| PersistedStt {
                model: effective_model_for_route(p, model),
                base_url: Some(p.effective_base_url().to_string()),
            })
        }
        _ => None,
    };
    s.live = match &s.routes.live {
        RoleRoute::Profile { provider_id, model } => {
            s.providers.iter().find(|p| &p.id == provider_id).and_then(|p| {
                let kind = derive_live_kind(p)?;
                let url = live_ws_url_for_profile(p, kind).ok()?;
                Some(PersistedLive {
                    kind,
                    model: effective_model_for_route(p, model),
                    url,
                    voice: None,
                })
            })
        }
        _ => None,
    };
}

/// Applies persisted `routes` on desktop startup (best-effort per route so one broken profile
/// never blocks the app from booting).
pub fn hydrate_routes_on_startup(settings: &PersistedSettings, keep_local: bool) -> StartupRoutes {
    let brain = match &settings.routes.brain {
        RoleRoute::Profile { provider_id, model } => {
            settings.providers.iter().find(|p| &p.id == provider_id).and_then(|prof| {
                let eff_model = effective_model_for_route(prof, model);
                if keep_local && !is_loopback_base_url(prof.effective_base_url()) {
                    return None;
                }
                let (secret, _) = storage::resolve_profile_secret(prof);
                let mut cfg = ProviderConfig {
                    kind: prof.kind,
                    model: eff_model,
                    base_url: Some(prof.effective_base_url().to_string()),
                    api_key: secret.map(RedactedSecret::new),
                    timeout_secs: prof.effective_timeout_secs(),
                    coordinate_space: Some(prof.effective_coordinate_space()),
                    tuning: prof.tuning,
                    vision_max_edge: prof.vision_max_edge,
                    prompt_caching: prof.effective_prompt_caching(),
                };
                apply_model_speed_override(
                    &mut cfg,
                    prof.tuning,
                    prof.vision_max_edge,
                    prof.timeout_secs,
                    settings.model_speed,
                );
                let prov = build_provider(cfg.clone()).ok()?;
                Some((cfg, prov))
            })
        }
        _ => None,
    };
    let live = match &settings.routes.live {
        RoleRoute::Profile { provider_id, model } => {
            settings.providers.iter().find(|p| &p.id == provider_id).and_then(|prof| {
                let live_kind = derive_live_kind(prof)?;
                let ws_url = live_ws_url_for_profile(prof, live_kind).ok()?;
                let eff_url = ws_url.as_deref().unwrap_or_else(|| live_kind.default_ws_url());
                if keep_local && !is_loopback_base_url(eff_url) {
                    return None;
                }
                let (secret, _) = storage::resolve_profile_secret(prof);
                Some(LiveConfigInput {
                    kind: live_kind,
                    model: effective_model_for_route(prof, model),
                    url: ws_url,
                    api_key: secret,
                    voice: None,
                })
            })
        }
        _ => None,
    };
    let stt = match &settings.routes.stt {
        RoleRoute::Profile { provider_id, model } => {
            settings.providers.iter().find(|p| &p.id == provider_id).and_then(|prof| {
                if !profile_supports_stt(prof) {
                    return None;
                }
                if keep_local && !is_loopback_base_url(prof.effective_base_url()) {
                    return None;
                }
                let (secret, _) = storage::resolve_profile_secret(prof);
                Some(SttConfigInput {
                    model: effective_model_for_route(prof, model),
                    base_url: Some(prof.effective_base_url().to_string()),
                    api_key: secret,
                })
            })
        }
        _ => None,
    };
    match brain {
        Some((cfg, prov)) => {
            StartupRoutes { brain_cfg: Some(cfg), brain_provider: Some(prov), live, stt }
        }
        None => StartupRoutes { brain_cfg: None, brain_provider: None, live, stt },
    }
}

#[tauri::command]
pub async fn get_model_hub_state(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<ModelHubState, String> {
    require_window(&window, "main")?;
    Ok(current_hub_state(&state).await)
}

#[tauri::command]
pub async fn discover_local_models(
    window: WebviewWindow,
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<DiscoveryReport, String> {
    require_window(&window, "main")?;
    let force_scan = force.unwrap_or(false);
    let interval_mins = state.settings.lock().model_scan_interval_mins;
    let cached = state.discovery_cache.lock().clone();
    if !force_scan {
        if let Some(ref rep) = cached
            && is_discovery_cache_fresh(Some(rep), interval_mins, now_unix_ms())
        {
            return Ok(rep.clone());
        }
        if interval_mins == 0 {
            return Ok(cached.unwrap_or_default());
        }
    }
    let _scan_guard = DISCOVERY_SCAN_LOCK.lock().await;
    if !force_scan {
        let interval_mins = state.settings.lock().model_scan_interval_mins;
        let cached = state.discovery_cache.lock().clone();
        if let Some(ref rep) = cached
            && is_discovery_cache_fresh(Some(rep), interval_mins, now_unix_ms())
        {
            return Ok(rep.clone());
        }
        if interval_mins == 0 {
            return Ok(cached.unwrap_or_default());
        }
    }
    let (local_engines, cli_tools, ()) = tokio::join!(
        discover_local_engines(),
        discover_local_clis(),
        state.voice.refresh_auto_local_stt()
    );
    let env_presets = detect_env_presets();
    let report =
        DiscoveryReport { local_engines, cli_tools, env_presets, scanned_at_ms: now_unix_ms() };
    *state.discovery_cache.lock() = Some(report.clone());
    let report_to_save = report.clone();
    let save_res =
        tokio::task::spawn_blocking(move || storage::save_discovery_cache(&report_to_save)).await;
    match save_res {
        Ok(Ok(())) => {}
        Ok(Err(err)) => eprintln!("matedive: failed to save discovery cache: {err}"),
        Err(err) => eprintln!("matedive: discovery cache save task failed: {err}"),
    }
    Ok(report)
}

#[tauri::command]
pub async fn set_model_scan_interval(
    window: WebviewWindow,
    state: State<'_, AppState>,
    interval_mins: u32,
) -> Result<ModelHubState, String> {
    require_window(&window, "main")?;
    let validated = storage::validate_model_scan_interval(interval_mins)?;
    let _hub_guard = HUB_MUTATION_LOCK.lock().await;
    let mut next = state.settings.lock().clone();
    next.model_scan_interval_mins = validated;
    storage::save_settings(&next)?;
    *state.settings.lock() = next;
    Ok(current_hub_state(&state).await)
}

#[tauri::command]
pub async fn upsert_provider_profile(
    window: WebviewWindow,
    state: State<'_, AppState>,
    input: UpsertProviderInput,
) -> Result<ApplyRoutesResult, String> {
    require_window(&window, "main")?;
    let _hub_guard = HUB_MUTATION_LOCK.lock().await;

    let id = input.id.trim().to_string();
    validate_profile_id(&id)?;
    let name = input.name.trim().to_string();
    if name.is_empty() || name.len() > 64 {
        return Err("provider name must be 1-64 characters".to_string());
    }
    let default_model = input.default_model.trim().to_string();
    if default_model.is_empty() || default_model.len() > 128 {
        return Err("default model must be 1-128 characters".to_string());
    }
    let preset_id = clean_opt(input.preset_id);
    if let Some(pid) = preset_id.as_deref()
        && find_preset(pid).is_none()
    {
        return Err(format!("unknown preset '{pid}'"));
    }
    let api_key_env =
        if input.kind == ProviderKind::Cli { None } else { clean_opt(input.api_key_env) };
    if let Some(env_name) = api_key_env.as_deref() {
        validate_env_var_name(env_name)?;
    }
    let base_url = clean_opt(input.base_url);
    let mut models: Vec<String> = input
        .models
        .into_iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty() && m.len() <= 128)
        .take(100)
        .collect();
    if !models.contains(&default_model) {
        models.insert(0, default_model.clone());
    }
    if input.kind == ProviderKind::Cli {
        for m in &models {
            dive_model::cli::validate_cli_model_name(m).map_err(|e| e.to_string())?;
        }
    }
    let new_secret = if input.kind == ProviderKind::Cli { None } else { clean_opt(input.api_key) };

    let (prev_opt, existing_profiles, routes) = {
        let s = state.settings.lock();
        (s.providers.iter().find(|p| p.id == id).cloned(), s.providers.clone(), s.routes.clone())
    };

    let candidate_base = base_url
        .as_deref()
        .or_else(|| preset_id.as_deref().and_then(find_preset).map(|p| p.default_base_url))
        .unwrap_or_else(|| input.kind.default_base_url());
    let is_local = input.is_local || is_loopback_base_url(candidate_base);

    let candidate_base_lower = candidate_base.to_ascii_lowercase();
    if input.kind == ProviderKind::Cli {
        let check_cfg = ProviderConfig {
            kind: input.kind,
            model: default_model.clone(),
            base_url: Some(candidate_base.to_string()),
            api_key: None,
            timeout_secs: 30,
            coordinate_space: input.coordinate_space,
            tuning: input.tuning,
            vision_max_edge: input.vision_max_edge,
            prompt_caching: input.prompt_caching.unwrap_or(true),
        };
        check_cfg.validate_url().map_err(|e| e.to_string())?;
        dive_model::cli::validate_cli_model_name(&default_model).map_err(|e| e.to_string())?;
    } else if candidate_base_lower.starts_with("http://")
        || candidate_base_lower.starts_with("https://")
    {
        let check_cfg = ProviderConfig {
            kind: input.kind,
            model: default_model.clone(),
            base_url: Some(candidate_base.to_string()),
            api_key: None,
            timeout_secs: 30,
            coordinate_space: input.coordinate_space,
            tuning: input.tuning,
            vision_max_edge: input.vision_max_edge,
            prompt_caching: input.prompt_caching.unwrap_or(true),
        };
        check_cfg.validate_url().map_err(|e| e.to_string())?;
    } else if candidate_base_lower.starts_with("wss://")
        || candidate_base_lower.starts_with("ws://")
    {
        let check_live = LiveConfig {
            kind: match input.kind {
                ProviderKind::Gemini => LiveKind::GeminiLive,
                _ => LiveKind::OpenaiRealtime,
            },
            model: "validate".to_string(),
            url: Some(candidate_base.to_string()),
            api_key: None,
            voice: None,
            system_instruction: None,
            resumption_handle: None,
        };
        check_live.validate_ws_url().map_err(|e| e.to_string())?;
    } else {
        return Err("base URL must use https://, wss://, or loopback http://".to_string());
    }

    // Strict cross-host credential non-reuse invariant:
    // keep the old credential_name ONLY if kind and exact origin are unchanged.
    // On origin change, always mint a fresh unique credential name so the newly written
    // secret can never be deleted as `old_cred` or clobber another sharing profile.
    let same_origin = prev_opt.as_ref().is_some_and(|prev| {
        prev.kind == input.kind && matches_trusted_origin(prev.effective_base_url(), candidate_base)
    });

    let mut secret_to_write: Option<(String, String)> = None;
    let mut old_cred_to_delete: Option<String> = None;
    let credential_name = if let Some(secret_val) = new_secret.clone() {
        let cred = if same_origin {
            prev_opt
                .as_ref()
                .and_then(|p| p.credential_name.clone())
                .unwrap_or_else(|| fresh_credential_name(&id))
        } else {
            if let Some(prev_cred) = prev_opt.as_ref().and_then(|p| p.credential_name.clone())
                && !is_credential_shared(&existing_profiles, &prev_cred, &id)
            {
                old_cred_to_delete = Some(prev_cred);
            }
            fresh_credential_name(&id)
        };
        secret_to_write = Some((cred.clone(), secret_val));
        Some(cred)
    } else if same_origin {
        prev_opt.as_ref().and_then(|p| p.credential_name.clone())
    } else {
        if let Some(prev_cred) = prev_opt.as_ref().and_then(|p| p.credential_name.clone())
            && !is_credential_shared(&existing_profiles, &prev_cred, &id)
        {
            old_cred_to_delete = Some(prev_cred);
        }
        None
    };

    let is_local_profile =
        input.kind != ProviderKind::Cli && is_local && is_loopback_base_url(candidate_base);
    let profile = ProviderProfile {
        id: id.clone(),
        name,
        preset_id,
        kind: input.kind,
        base_url,
        default_model,
        models,
        credential_name: credential_name.clone(),
        api_key_env,
        is_local: is_local_profile,
        coordinate_space: input.coordinate_space,
        tuning: input.tuning,
        vision_max_edge: input.vision_max_edge.map(|v| v.clamp(512, 2048)),
        prompt_caching: input.prompt_caching,
        timeout_secs: input.timeout_secs.map(|v| v.clamp(15, 300)),
    };

    let is_first_provider = existing_profiles.is_empty();
    let keep_local = state.session.keep_local();
    let policy = dive_governance::PolicyEngine::effective_policy(&*state.session.governance).await;
    let next_routes = if input.auto_wire_roles {
        compute_auto_wired_routes(
            &routes,
            &profile,
            is_first_provider,
            keep_local,
            policy.allowed_providers.as_deref(),
            state.live.is_active(),
        )
    } else {
        routes.clone()
    };
    let routes_changed = next_routes != routes;

    let mut next_profiles = existing_profiles;
    if let Some(slot) = next_profiles.iter_mut().find(|p| p.id == id) {
        *slot = profile;
    } else {
        next_profiles.push(profile);
    }

    // Validate active routes with the in-memory secret override BEFORE touching Keychain!
    let referenced = routes_changed
        || matches!(&next_routes.brain, RoleRoute::Profile { provider_id, .. } if provider_id == &id)
        || matches!(&next_routes.live, RoleRoute::Profile { provider_id, .. } if provider_id == &id)
        || matches!(&next_routes.stt, RoleRoute::Profile { provider_id, .. } if provider_id == &id)
        || matches!(&next_routes.decider, RoleRoute::Profile { provider_id, .. } if provider_id == &id);
    let model_speed = state.settings.lock().model_speed;
    let prepared_opt = if referenced {
        let override_arg = new_secret.as_ref().map(|_| (id.as_str(), &new_secret));
        let override_or_cleared = if new_secret.is_some() {
            override_arg
        } else if !same_origin {
            Some((id.as_str(), &new_secret))
        } else {
            None
        };
        Some(prepare_routes(
            &next_routes,
            &next_profiles,
            keep_local,
            policy.allowed_providers.as_deref(),
            state.live.is_active(),
            override_or_cleared,
            model_speed,
        )?)
    } else {
        None
    };

    // Persist secret AFTER all validation passes, and before committing settings/runtime.
    if let Some((ref cred, ref secret_val)) = secret_to_write {
        storage::set_named_secret(cred, secret_val)?;
    }

    // Persist settings.json cleanly before deleting old credentials.
    let save_res = {
        let mut s = state.settings.lock();
        s.providers = next_profiles;
        if routes_changed {
            s.routes = next_routes;
        }
        sync_legacy_mirrors(&mut s);
        storage::save_settings(&s)
    };
    if let Err(err) = save_res {
        if let Some((ref cred, _)) = secret_to_write
            && prev_opt.as_ref().and_then(|p| p.credential_name.as_deref()) != Some(cred.as_str())
        {
            storage::delete_named_secret(cred);
        }
        return Err(err);
    }

    if let Some(prepared) = prepared_opt {
        commit_prepared_routes(&state, prepared)?;
    }

    if let Some(old) = old_cred_to_delete
        && credential_name.as_deref() != Some(old.as_str())
    {
        storage::delete_named_secret(&old);
    }

    Ok(ApplyRoutesResult {
        hub: current_hub_state(&state).await,
        provider: current_provider_status(&state),
        voice: state.voice.status(),
        live: state.live.status(),
    })
}

#[tauri::command]
pub async fn delete_provider_profile(
    window: WebviewWindow,
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<ApplyRoutesResult, String> {
    require_window(&window, "main")?;
    let _hub_guard = HUB_MUTATION_LOCK.lock().await;

    let id = provider_id.trim();
    let (removed_cred, next_profiles, next_routes, model_speed) = {
        let s = state.settings.lock();
        let Some(pos) = s.providers.iter().position(|p| p.id == id) else {
            return Err(format!("unknown provider profile '{id}'"));
        };
        let mut profiles = s.providers.clone();
        let removed = profiles.remove(pos);
        let mut routes = s.routes.clone();
        if matches!(&routes.brain, RoleRoute::Profile { provider_id: p, .. } if p == id) {
            routes.brain = RoleRoute::Disabled;
        }
        if matches!(&routes.live, RoleRoute::Profile { provider_id: p, .. } if p == id) {
            routes.live = RoleRoute::Disabled;
        }
        if matches!(&routes.stt, RoleRoute::Profile { provider_id: p, .. } if p == id) {
            routes.stt = RoleRoute::Disabled;
        }
        if matches!(&routes.decider, RoleRoute::Profile { provider_id: p, .. } if p == id) {
            routes.decider = RoleRoute::Local;
        }
        let cred_to_del =
            removed.credential_name.filter(|c| !is_credential_shared(&profiles, c, id));
        (cred_to_del, profiles, routes, s.model_speed)
    };

    let keep_local = state.session.keep_local();
    let policy = dive_governance::PolicyEngine::effective_policy(&*state.session.governance).await;
    let prepared = prepare_routes(
        &next_routes,
        &next_profiles,
        keep_local,
        policy.allowed_providers.as_deref(),
        state.live.is_active(),
        None,
        model_speed,
    )?;

    {
        let mut s = state.settings.lock();
        s.providers = next_profiles;
        s.routes = next_routes;
        sync_legacy_mirrors(&mut s);
        storage::save_settings(&s)?;
    }

    commit_prepared_routes(&state, prepared)?;

    if let Some(cred) = removed_cred {
        storage::delete_named_secret(&cred);
    }

    Ok(ApplyRoutesResult {
        hub: current_hub_state(&state).await,
        provider: current_provider_status(&state),
        voice: state.voice.status(),
        live: state.live.status(),
    })
}

#[tauri::command]
pub async fn set_model_routes(
    window: WebviewWindow,
    state: State<'_, AppState>,
    routes: ModelRoutes,
) -> Result<ApplyRoutesResult, String> {
    require_window(&window, "main")?;
    let _hub_guard = HUB_MUTATION_LOCK.lock().await;

    let (profiles, model_speed) = {
        let s = state.settings.lock();
        (s.providers.clone(), s.model_speed)
    };
    let keep_local = state.session.keep_local();
    let policy = dive_governance::PolicyEngine::effective_policy(&*state.session.governance).await;
    let prepared = prepare_routes(
        &routes,
        &profiles,
        keep_local,
        policy.allowed_providers.as_deref(),
        state.live.is_active(),
        None,
        model_speed,
    )?;
    {
        let mut s = state.settings.lock();
        s.routes = routes;
        sync_legacy_mirrors(&mut s);
        storage::save_settings(&s)?;
    }
    commit_prepared_routes(&state, prepared)?;
    Ok(ApplyRoutesResult {
        hub: current_hub_state(&state).await,
        provider: current_provider_status(&state),
        voice: state.voice.status(),
        live: state.live.status(),
    })
}

#[tauri::command]
pub async fn probe_provider_profile(
    window: WebviewWindow,
    state: State<'_, AppState>,
    input: ProbeProfileInput,
) -> Result<ProbeResult, String> {
    require_window(&window, "main")?;
    let existing = input.provider_id.as_deref().and_then(|pid| {
        state.settings.lock().providers.iter().find(|p| p.id == pid.trim()).cloned()
    });
    let preset_id = clean_opt(input.preset_id);
    let base_url = clean_opt(input.base_url);
    let effective_base = base_url
        .as_deref()
        .or_else(|| preset_id.as_deref().and_then(find_preset).map(|p| p.default_base_url))
        .unwrap_or_else(|| input.kind.default_base_url())
        .to_string();

    let keep_local = state.session.keep_local();
    let policy = dive_governance::PolicyEngine::effective_policy(&*state.session.governance).await;
    let model = clean_opt(input.model).unwrap_or_else(|| "probe".to_string());
    // Never trust caller-supplied `provider_id` for governance checks.
    check_policy_allowed(
        preset_id.as_deref(),
        input.kind,
        None,
        &model,
        &effective_base,
        keep_local,
        policy.allowed_providers.as_deref(),
    )?;

    // Resolve secret strictly:
    // 1. Inline API key supplied by user
    // 2. Existing SAME-ORIGIN saved profile credential (respecting its saved api_key_env)
    // 3. Origin-guarded preset default env var (NEVER arbitrary caller-supplied api_key_env)
    let matched_existing = existing.as_ref().filter(|p| {
        p.kind == input.kind && matches_trusted_origin(p.effective_base_url(), &effective_base)
    });
    let api_key = if let Some(k) = clean_opt(input.api_key) {
        Some(RedactedSecret::new(k))
    } else if let Some(prev) = matched_existing {
        let mut temp = prev.clone();
        if let Some(req_env) = clean_opt(input.api_key_env)
            && validate_env_var_name(&req_env).is_ok()
            && prev.api_key_env.as_deref() == Some(req_env.as_str())
        {
            temp.api_key_env = Some(req_env);
        }
        storage::resolve_profile_secret(&temp).0.map(RedactedSecret::new)
    } else {
        let temp_profile = ProviderProfile {
            id: "probe".to_string(),
            name: "probe".to_string(),
            preset_id,
            kind: input.kind,
            base_url: Some(effective_base.clone()),
            default_model: model.clone(),
            models: vec![],
            credential_name: None,
            api_key_env: None,
            is_local: is_loopback_base_url(&effective_base),
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
        };
        dive_model::default_env_var_for_profile(&temp_profile)
            .and_then(|k| std::env::var(k).ok())
            .filter(|v| !v.trim().is_empty())
            .map(|s| RedactedSecret::new(s.trim().to_string()))
    };

    let cfg = ProviderConfig {
        kind: input.kind,
        model,
        base_url: Some(effective_base),
        api_key,
        timeout_secs: 10,
        coordinate_space: None,
        tuning: TuningProfile::default(),
        vision_max_edge: None,
        prompt_caching: true,
    };
    Ok(probe_provider(&cfg).await)
}

#[tauri::command]
pub async fn probe_live_route(
    window: WebviewWindow,
    state: State<'_, AppState>,
    provider_id: String,
    model: Option<String>,
) -> Result<dive_live::LiveProbeResult, String> {
    require_window(&window, "main")?;
    let prof = {
        let s = state.settings.lock();
        find_profile(&s.providers, provider_id.trim())?.clone()
    };
    let live_kind = derive_live_kind(&prof).ok_or_else(|| {
        format!("provider '{}' does not support a live realtime protocol", prof.id)
    })?;
    let ws_url = live_ws_url_for_profile(&prof, live_kind)?;
    let eff_url = ws_url.as_deref().unwrap_or_else(|| live_kind.default_ws_url());
    let eff_model = effective_model_for_route(&prof, &model);

    let keep_local = state.session.keep_local();
    let policy = dive_governance::PolicyEngine::effective_policy(&*state.session.governance).await;
    check_policy_allowed(
        prof.preset_id.as_deref(),
        prof.kind,
        Some(live_kind),
        &eff_model,
        eff_url,
        keep_local,
        policy.allowed_providers.as_deref(),
    )?;

    let secret = storage::resolve_profile_secret(&prof).0;
    let cfg = LiveConfig {
        kind: live_kind,
        model: eff_model,
        url: ws_url,
        api_key: secret.map(LiveSecret::new),
        voice: None,
        system_instruction: None,
        resumption_handle: None,
    };
    Ok(dive_live::probe_live_ws(cfg).await)
}

fn build_export_bundle(settings: &PersistedSettings) -> ModelHubExportBundle {
    ModelHubExportBundle {
        version: 1,
        providers: settings
            .providers
            .iter()
            .map(|p| ExportedProviderProfile {
                id: p.id.clone(),
                name: p.name.clone(),
                preset_id: p.preset_id.clone(),
                kind: p.kind,
                base_url: p.base_url.clone(),
                default_model: p.default_model.clone(),
                models: p.models.clone(),
                api_key_env: p.api_key_env.clone(),
                is_local: p.is_local,
                coordinate_space: p.coordinate_space,
                tuning: p.tuning,
                vision_max_edge: p.vision_max_edge,
                prompt_caching: p.prompt_caching,
                timeout_secs: p.timeout_secs,
            })
            .collect(),
        routes: settings.routes.clone(),
        max_budget_micro_usd: settings.max_budget_micro_usd,
    }
}

fn parse_and_validate_import(
    raw_json: &str,
    existing: &[ProviderProfile],
) -> Result<(Vec<ProviderProfile>, ModelRoutes, Option<u64>), String> {
    if raw_json.len() > MAX_IMPORT_JSON_BYTES {
        return Err("import JSON exceeds 256 KiB limit".to_string());
    }
    let bundle: ModelHubExportBundle =
        serde_json::from_str(raw_json).map_err(|e| format!("invalid import JSON: {e}"))?;
    if bundle.version != 1 {
        return Err(format!("unsupported config bundle version: {}", bundle.version));
    }
    if bundle.providers.len() > MAX_IMPORT_PROFILES {
        return Err("too many provider profiles in import bundle (max 64)".to_string());
    }
    let validated_budget = validate_budget_limit(bundle.max_budget_micro_usd)?;
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut next_profiles = Vec::with_capacity(bundle.providers.len());

    for ep in bundle.providers {
        let id = ep.id.trim().to_string();
        validate_profile_id(&id)?;
        if !seen_ids.insert(id.clone()) {
            return Err(format!("duplicate provider id '{id}' in import bundle"));
        }
        let name = ep.name.trim().to_string();
        if name.is_empty() || name.len() > 64 {
            return Err(format!("provider name for '{id}' must be 1-64 characters"));
        }
        let default_model = ep.default_model.trim().to_string();
        if default_model.is_empty() || default_model.len() > 128 {
            return Err(format!("default model for '{id}' must be 1-128 characters"));
        }
        let preset_id = clean_opt(ep.preset_id);
        if let Some(pid) = preset_id.as_deref()
            && find_preset(pid).is_none()
        {
            return Err(format!("unknown preset '{pid}' in import bundle"));
        }
        let api_key_env =
            if ep.kind == ProviderKind::Cli { None } else { clean_opt(ep.api_key_env) };
        if let Some(env_name) = api_key_env.as_deref() {
            validate_env_var_name(env_name)?;
        }
        let base_url = clean_opt(ep.base_url);
        let candidate_base = base_url
            .as_deref()
            .or_else(|| preset_id.as_deref().and_then(find_preset).map(|p| p.default_base_url))
            .unwrap_or_else(|| ep.kind.default_base_url());
        let base_lower = candidate_base.to_ascii_lowercase();
        if ep.kind == ProviderKind::Cli {
            let check_cfg = ProviderConfig {
                kind: ep.kind,
                model: default_model.clone(),
                base_url: Some(candidate_base.to_string()),
                api_key: None,
                timeout_secs: 30,
                coordinate_space: ep.coordinate_space,
                tuning: ep.tuning,
                vision_max_edge: ep.vision_max_edge,
                prompt_caching: ep.prompt_caching.unwrap_or(true),
            };
            check_cfg.validate_url().map_err(|e| e.to_string())?;
            dive_model::cli::validate_cli_model_name(&default_model).map_err(|e| e.to_string())?;
        } else if base_lower.starts_with("http://") || base_lower.starts_with("https://") {
            let check_cfg = ProviderConfig {
                kind: ep.kind,
                model: default_model.clone(),
                base_url: Some(candidate_base.to_string()),
                api_key: None,
                timeout_secs: 30,
                coordinate_space: ep.coordinate_space,
                tuning: ep.tuning,
                vision_max_edge: ep.vision_max_edge,
                prompt_caching: ep.prompt_caching.unwrap_or(true),
            };
            check_cfg.validate_url().map_err(|e| e.to_string())?;
        } else if base_lower.starts_with("wss://") || base_lower.starts_with("ws://") {
            let check_live = LiveConfig {
                kind: match ep.kind {
                    ProviderKind::Gemini => LiveKind::GeminiLive,
                    _ => LiveKind::OpenaiRealtime,
                },
                model: "validate".to_string(),
                url: Some(candidate_base.to_string()),
                api_key: None,
                voice: None,
                system_instruction: None,
                resumption_handle: None,
            };
            check_live.validate_ws_url().map_err(|e| e.to_string())?;
        } else {
            return Err(format!("unsupported URL scheme for '{id}'"));
        }

        // Cross-origin secret non-reuse: retain local credential_name ONLY if kind & exact origin match.
        let credential_name = if ep.kind == ProviderKind::Cli {
            None
        } else {
            existing
                .iter()
                .find(|old| {
                    old.id == id
                        && old.kind == ep.kind
                        && matches_trusted_origin(old.effective_base_url(), candidate_base)
                })
                .and_then(|old| old.credential_name.clone())
        };

        let mut models: Vec<String> = ep
            .models
            .into_iter()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty() && m.len() <= 128)
            .take(100)
            .collect();
        if !models.contains(&default_model) {
            models.insert(0, default_model.clone());
        }
        if ep.kind == ProviderKind::Cli {
            for m in &models {
                dive_model::cli::validate_cli_model_name(m).map_err(|e| e.to_string())?;
            }
        }

        let is_local_profile =
            ep.kind != ProviderKind::Cli && ep.is_local && is_loopback_base_url(candidate_base);
        next_profiles.push(ProviderProfile {
            id,
            name,
            preset_id,
            kind: ep.kind,
            base_url,
            default_model,
            models,
            credential_name,
            api_key_env,
            is_local: is_local_profile,
            coordinate_space: ep.coordinate_space,
            tuning: ep.tuning,
            vision_max_edge: ep.vision_max_edge.map(|v| v.clamp(512, 2048)),
            prompt_caching: ep.prompt_caching,
            timeout_secs: ep.timeout_secs.map(|v| v.clamp(15, 300)),
        });
    }

    Ok((next_profiles, bundle.routes, validated_budget))
}

#[tauri::command]
pub async fn set_budget_limit(
    window: WebviewWindow,
    state: State<'_, AppState>,
    limit_micro_usd: Option<u64>,
) -> Result<BudgetStatus, String> {
    require_window(&window, "main")?;
    let _hub_guard = HUB_MUTATION_LOCK.lock().await;
    let validated = validate_budget_limit(limit_micro_usd)?;
    {
        let mut s = state.settings.lock();
        let mut next = s.clone();
        next.max_budget_micro_usd = validated;
        storage::save_settings(&next)?;
        *s = next;
    }
    state.session.set_budget_limit_micro_usd(validated);
    Ok(current_budget_status(&state))
}

#[tauri::command]
pub async fn reset_session_spend(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<BudgetStatus, String> {
    require_window(&window, "main")?;
    state.session.budget.reset_spent();
    Ok(current_budget_status(&state))
}

#[tauri::command]
pub async fn export_model_hub_config(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<String, String> {
    require_window(&window, "main")?;
    let bundle = {
        let s = state.settings.lock();
        build_export_bundle(&s)
    };
    serde_json::to_string_pretty(&bundle).map_err(|e| format!("failed to export config: {e}"))
}

#[tauri::command]
pub async fn import_model_hub_config(
    window: WebviewWindow,
    state: State<'_, AppState>,
    json: String,
) -> Result<ApplyRoutesResult, String> {
    require_window(&window, "main")?;
    let _hub_guard = HUB_MUTATION_LOCK.lock().await;

    let (existing, model_speed) = {
        let s = state.settings.lock();
        (s.providers.clone(), s.model_speed)
    };
    let (next_profiles, next_routes, next_budget) = parse_and_validate_import(&json, &existing)?;

    let keep_local = state.session.keep_local();
    let policy = dive_governance::PolicyEngine::effective_policy(&*state.session.governance).await;
    let prepared = prepare_routes(
        &next_routes,
        &next_profiles,
        keep_local,
        policy.allowed_providers.as_deref(),
        state.live.is_active(),
        None,
        model_speed,
    )?;

    let obsolete_creds: Vec<String> = existing
        .iter()
        .filter_map(|p| p.credential_name.clone())
        .filter(|cred| !next_profiles.iter().any(|np| np.credential_name.as_deref() == Some(cred)))
        .collect();

    {
        let mut s = state.settings.lock();
        let mut next = s.clone();
        next.providers = next_profiles;
        next.routes = next_routes;
        next.max_budget_micro_usd = next_budget;
        sync_legacy_mirrors(&mut next);
        storage::save_settings(&next)?;
        *s = next;
    }
    state.session.set_budget_limit_micro_usd(next_budget);
    commit_prepared_routes(&state, prepared)?;
    for cred in obsolete_creds {
        storage::delete_named_secret(&cred);
    }

    Ok(ApplyRoutesResult {
        hub: current_hub_state(&state).await,
        provider: current_provider_status(&state),
        voice: state.voice.status(),
        live: state.live.status(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_openai() -> ProviderProfile {
        ProviderProfile {
            id: "oa".into(),
            name: "OpenAI".into(),
            preset_id: Some("openai".into()),
            kind: ProviderKind::Openai,
            base_url: Some("https://api.openai.com/v1".into()),
            default_model: "gpt-4o".into(),
            models: vec!["gpt-4o".into(), "gpt-4o-mini-transcribe".into()],
            credential_name: None,
            api_key_env: None,
            is_local: false,
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
        }
    }

    #[test]
    fn shared_provider_routes_brain_live_and_stt_and_enforces_policy() {
        let oa = sample_openai();
        let mut ollama = ProviderProfile {
            id: "local".into(),
            name: "Ollama".into(),
            preset_id: Some("ollama".into()),
            kind: ProviderKind::OpenaiCompat,
            base_url: Some("http://127.0.0.1:11434/v1".into()),
            default_model: "qwen2.5vl:7b".into(),
            models: vec!["qwen2.5vl:7b".into()],
            credential_name: None,
            api_key_env: None,
            is_local: true,
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
        };
        let routes = ModelRoutes {
            brain: RoleRoute::Profile { provider_id: "oa".into(), model: None },
            live: RoleRoute::Profile {
                provider_id: "oa".into(),
                model: Some("gpt-4o-realtime-preview".into()),
            },
            stt: RoleRoute::Profile {
                provider_id: "oa".into(),
                model: Some("gpt-4o-mini-transcribe".into()),
            },
            decider: RoleRoute::Local,
        };

        // Shared single OpenAI profile cleanly prepares all 3 roles.
        let prepared = prepare_routes(
            &routes,
            &[oa.clone(), ollama.clone()],
            false,
            None,
            false,
            None,
            storage::ModelSpeedPreset::Default,
        )
        .unwrap();
        assert!(prepared.brain.is_some());
        assert_eq!(prepared.live.unwrap().kind, LiveKind::OpenaiRealtime);
        assert_eq!(prepared.stt.unwrap().model, "gpt-4o-mini-transcribe");

        // Active live session blocks route changes.
        assert!(
            prepare_routes(
                &routes,
                &[oa.clone(), ollama.clone()],
                false,
                None,
                true,
                None,
                storage::ModelSpeedPreset::Default,
            )
            .is_err()
        );

        // Custom HTTP base URL MUST NEVER fall back to public cloud Live WS (P0 #1).
        let mut proxy_oa = oa.clone();
        proxy_oa.base_url = Some("https://proxy.example.com/v1".into());
        assert!(live_ws_url_for_profile(&proxy_oa, LiveKind::OpenaiRealtime).is_err());

        // keep_local blocks cloud routes while allowing loopback Ollama.
        assert!(
            prepare_routes(
                &routes,
                &[oa.clone(), ollama.clone()],
                true,
                None,
                false,
                None,
                storage::ModelSpeedPreset::Default,
            )
            .is_err()
        );
        let local_routes = ModelRoutes {
            brain: RoleRoute::Profile { provider_id: "local".into(), model: None },
            live: RoleRoute::Disabled,
            stt: RoleRoute::Disabled,
            decider: RoleRoute::Local,
        };
        assert!(
            prepare_routes(
                &local_routes,
                &[oa.clone(), ollama.clone()],
                true,
                None,
                false,
                None,
                storage::ModelSpeedPreset::Fast,
            )
            .is_ok()
        );

        // allowed_providers uses canonical runtime identity (spoofed profile_id="ollama" blocked!).
        let mut spoofed = oa.clone();
        spoofed.id = "ollama".into();
        let spoof_routes = ModelRoutes {
            brain: RoleRoute::Profile { provider_id: "ollama".into(), model: None },
            live: RoleRoute::Disabled,
            stt: RoleRoute::Disabled,
            decider: RoleRoute::Local,
        };
        let allow = vec!["ollama".to_string()];
        assert!(
            prepare_routes(
                &spoof_routes,
                &[spoofed],
                false,
                Some(&allow),
                false,
                None,
                storage::ModelSpeedPreset::Default,
            )
            .is_err()
        );
        assert!(
            prepare_routes(
                &local_routes,
                &[oa, ollama.clone()],
                false,
                Some(&allow),
                false,
                None,
                storage::ModelSpeedPreset::Default,
            )
            .is_ok()
        );

        // Fresh credential names are unique and <= 64 chars.
        let c1 = fresh_credential_name("my-provider");
        let c2 = fresh_credential_name("my-provider");
        assert_ne!(c1, c2);
        assert!(c1.len() <= 64);

        // Shared credential detection protects remaining profiles on delete.
        ollama.credential_name = Some("shared-key".into());
        let mut copy = ollama.clone();
        copy.id = "local-2".into();
        assert!(is_credential_shared(&[ollama, copy], "shared-key", "local"));
    }

    #[test]
    fn case_insensitive_ws_policy_and_auto_wire_roles() {
        let mut ws_oa = sample_openai();
        ws_oa.base_url = Some("WSS://api.openai.com/v1/realtime".into());
        assert_eq!(
            live_ws_url_for_profile(&ws_oa, LiveKind::OpenaiRealtime).unwrap().as_deref(),
            Some("WSS://api.openai.com/v1/realtime")
        );
        let allow_openai = vec!["openai".to_string()];
        assert!(
            check_policy_allowed(
                ws_oa.preset_id.as_deref(),
                ws_oa.kind,
                Some(LiveKind::OpenaiRealtime),
                "gpt-4o-realtime-preview",
                "wss://api.openai.com/v1/realtime",
                false,
                Some(&allow_openai),
            )
            .is_ok()
        );
        // Spoofed preset_id with malicious wss:// host must NOT match trusted_preset.
        assert!(
            check_policy_allowed(
                Some("openai"),
                ProviderKind::OpenaiCompat,
                Some(LiveKind::OpenaiRealtime),
                "gpt-4o-realtime-preview",
                "wss://evil.example.com/v1/realtime",
                false,
                Some(&allow_openai),
            )
            .is_err()
        );

        // Auto-wire OpenAI -> Brain + Live + STT
        let oa = sample_openai();
        let wired_oa =
            compute_auto_wired_routes(&ModelRoutes::default(), &oa, true, false, None, false);
        assert_eq!(wired_oa.brain, RoleRoute::Profile { provider_id: "oa".into(), model: None });
        assert_eq!(
            wired_oa.live,
            RoleRoute::Profile {
                provider_id: "oa".into(),
                model: Some("gpt-4o-realtime-preview".into())
            }
        );
        assert_eq!(
            wired_oa.stt,
            RoleRoute::Profile {
                provider_id: "oa".into(),
                model: Some("gpt-4o-mini-transcribe".into())
            }
        );

        // Auto-wire Gemini -> Brain + Live + Passthrough STT
        let gem = ProviderProfile {
            id: "gem".into(),
            name: "Google Gemini".into(),
            preset_id: Some("gemini".into()),
            kind: ProviderKind::Gemini,
            base_url: Some("https://generativelanguage.googleapis.com".into()),
            default_model: "gemini-2.5-flash".into(),
            models: vec!["gemini-2.5-flash".into()],
            credential_name: None,
            api_key_env: None,
            is_local: false,
            coordinate_space: Some(CoordinateSpace::Norm1000),
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
        };
        let wired_gem =
            compute_auto_wired_routes(&ModelRoutes::default(), &gem, true, false, None, false);
        assert_eq!(wired_gem.stt, RoleRoute::Passthrough);
        assert!(
            matches!(wired_gem.live, RoleRoute::Profile { provider_id, .. } if provider_id == "gem")
        );

        // Auto-wire while live is active leaves ALL routes untouched (prevents partial mutation error).
        let wired_busy =
            compute_auto_wired_routes(&ModelRoutes::default(), &gem, true, false, None, true);
        assert_eq!(wired_busy, ModelRoutes::default());
        let wired_busy_oa =
            compute_auto_wired_routes(&ModelRoutes::default(), &oa, true, false, None, true);
        assert_eq!(wired_busy_oa, ModelRoutes::default());

        // Auto-wire Anthropic -> Brain only
        let anth = ProviderProfile {
            id: "claude".into(),
            name: "Anthropic".into(),
            preset_id: Some("anthropic".into()),
            kind: ProviderKind::Anthropic,
            base_url: Some("https://api.anthropic.com".into()),
            default_model: "claude-sonnet-4-5".into(),
            models: vec!["claude-sonnet-4-5".into()],
            credential_name: None,
            api_key_env: None,
            is_local: false,
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
        };
        let wired_anth =
            compute_auto_wired_routes(&ModelRoutes::default(), &anth, true, false, None, false);
        assert!(
            matches!(wired_anth.brain, RoleRoute::Profile { provider_id, .. } if provider_id == "claude")
        );
        assert_eq!(wired_anth.live, RoleRoute::Disabled);
        assert_eq!(wired_anth.stt, RoleRoute::Disabled);
    }

    #[test]
    fn export_is_secret_free_and_import_validates_and_isolates_origins() {
        let mut oa = sample_openai();
        oa.credential_name = Some("p-oa-secret-ref".into());
        oa.tuning = TuningProfile::Fast;
        oa.timeout_secs = Some(45);
        let settings = PersistedSettings {
            providers: vec![oa.clone()],
            routes: ModelRoutes {
                brain: RoleRoute::Profile { provider_id: "oa".into(), model: None },
                live: RoleRoute::Disabled,
                stt: RoleRoute::Disabled,
                decider: RoleRoute::Local,
            },
            max_budget_micro_usd: Some(1_000_000),
            ..PersistedSettings::default()
        };
        let exported = serde_json::to_string_pretty(&build_export_bundle(&settings)).unwrap();
        assert!(!exported.contains("credential_name"));
        assert!(!exported.contains("p-oa-secret-ref"));
        assert!(!exported.contains("api_key\""));

        // Same-origin import retains existing local credential_name.
        let (reimported, _, budget) = parse_and_validate_import(&exported, &[oa.clone()]).unwrap();
        assert_eq!(reimported[0].credential_name.as_deref(), Some("p-oa-secret-ref"));
        assert_eq!(reimported[0].tuning, TuningProfile::Fast);
        assert_eq!(budget, Some(1_000_000));

        // Cross-origin import with same id drops credential_name!
        let evil_json =
            exported.replace("https://api.openai.com/v1", "https://evil.example.com/v1");
        let (cross, _, _) = parse_and_validate_import(&evil_json, &[oa.clone()]).unwrap();
        assert_eq!(cross[0].credential_name, None);

        // Rejects bad version, unknown fields, >256KiB, SSRF URL, and $0 budget.
        let bad_ver = exported.replace("\"version\": 1", "\"version\": 99");
        assert!(parse_and_validate_import(&bad_ver, &[]).is_err());
        let with_secret =
            exported.replace("\"id\": \"oa\",", "\"id\": \"oa\", \"api_key\": \"sk-injected\",");
        assert!(parse_and_validate_import(&with_secret, &[]).is_err());
        assert!(parse_and_validate_import(&"x".repeat(MAX_IMPORT_JSON_BYTES + 1), &[]).is_err());
        let ssrf_json = exported.replace("https://api.openai.com/v1", "http://169.254.169.254/v1");
        assert!(parse_and_validate_import(&ssrf_json, &[]).is_err());
        assert!(validate_budget_limit(Some(0)).is_err());
        assert!(validate_budget_limit(Some(100)).is_err());
        assert!(validate_budget_limit(Some(250_000)).is_ok());
        assert!(validate_budget_limit(None).is_ok());
    }

    #[test]
    fn cli_profile_enforces_keep_local_policy_and_keyless_secret_source() {
        let codex = ProviderProfile {
            id: "codex-cli".into(),
            name: "Codex CLI".into(),
            preset_id: Some("codex-cli".into()),
            kind: ProviderKind::Cli,
            base_url: Some("cli://codex".into()),
            default_model: "default".into(),
            models: vec!["default".into()],
            credential_name: None,
            api_key_env: None,
            is_local: false,
            coordinate_space: Some(CoordinateSpace::Pixel),
            tuning: TuningProfile::Balanced,
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
        };
        assert_eq!(storage::resolve_profile_secret(&codex), (None, SecretSource::Keyless));
        assert!(derive_live_kind(&codex).is_none());
        assert!(
            check_policy_allowed(
                codex.preset_id.as_deref(),
                codex.kind,
                None,
                &codex.default_model,
                codex.effective_base_url(),
                true,
                None,
            )
            .is_err()
        );
        let allow_codex = vec!["codex-cli".to_string()];
        assert!(
            check_policy_allowed(
                codex.preset_id.as_deref(),
                codex.kind,
                None,
                &codex.default_model,
                codex.effective_base_url(),
                false,
                Some(&allow_codex),
            )
            .is_ok()
        );
        assert!(
            check_policy_allowed(
                Some("claude-cli"),
                ProviderKind::Cli,
                None,
                "default",
                "cli://claude",
                false,
                Some(&allow_codex),
            )
            .is_err()
        );
        let bad_cli_json = serde_json::json!({
            "version": 1,
            "providers": [{
                "id": "bad",
                "name": "Bad CLI",
                "kind": "cli",
                "base_url": "cli://bash",
                "default_model": "default"
            }]
        })
        .to_string();
        assert!(parse_and_validate_import(&bad_cli_json, &[]).is_err());
        let bad_model_json = serde_json::json!({
            "version": 1,
            "providers": [{
                "id": "badm",
                "name": "Bad Model",
                "kind": "cli",
                "base_url": "cli://codex",
                "default_model": "-danger"
            }]
        })
        .to_string();
        assert!(parse_and_validate_import(&bad_model_json, &[]).is_err());

        let bad_list_model_json = serde_json::json!({
            "version": 1,
            "providers": [{
                "id": "badlist",
                "name": "Bad List Model",
                "kind": "cli",
                "base_url": "cli://codex",
                "default_model": "default",
                "models": ["default", "--exec"]
            }]
        })
        .to_string();
        assert!(parse_and_validate_import(&bad_list_model_json, &[]).is_err());

        let strip_env_cli_json = serde_json::json!({
            "version": 1,
            "providers": [{
                "id": "codex-clean",
                "name": "Codex",
                "kind": "cli",
                "base_url": "cli://codex",
                "default_model": "default",
                "api_key_env": "OPENAI_API_KEY",
                "is_local": true
            }]
        })
        .to_string();
        let (parsed, _, _) = parse_and_validate_import(&strip_env_cli_json, &[]).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].api_key_env, None);
        assert_eq!(parsed[0].credential_name, None);
        assert!(!parsed[0].is_local);
    }

    #[test]
    fn discovery_cache_freshness_and_scan_interval_validation() {
        assert_eq!(storage::validate_model_scan_interval(0).unwrap(), 0);
        assert_eq!(storage::validate_model_scan_interval(30).unwrap(), 30);
        assert_eq!(storage::validate_model_scan_interval(60).unwrap(), 60);
        assert_eq!(storage::validate_model_scan_interval(360).unwrap(), 360);
        assert_eq!(storage::validate_model_scan_interval(1440).unwrap(), 1440);
        assert!(storage::validate_model_scan_interval(1).is_err());
        assert!(storage::validate_model_scan_interval(999).is_err());

        let rep = DiscoveryReport { scanned_at_ms: 1_000_000, ..DiscoveryReport::default() };
        assert!(!is_discovery_cache_fresh(None, 60, 1_000_000));
        assert!(is_discovery_cache_fresh(Some(&rep), 60, 1_000_000 + 59 * 60_000));
        assert!(!is_discovery_cache_fresh(Some(&rep), 60, 1_000_000 + 60 * 60_000));
        // Manual-only (0) reuses cached report indefinitely until force=true.
        assert!(is_discovery_cache_fresh(Some(&rep), 0, 1_000_000 + 999 * 60_000));
        // Zero timestamp never counts as fresh for timed modes.
        let un_stamped = DiscoveryReport { scanned_at_ms: 0, ..DiscoveryReport::default() };
        assert!(!is_discovery_cache_fresh(Some(&un_stamped), 60, 1_000_000));

        // 0o600 discovery cache round-trip inside a private temp subdirectory
        let dir =
            std::env::temp_dir().join(format!("matedive-disc-cache-{}", uuid::Uuid::new_v4()));
        let tmp = dir.join("discovery-cache.json");
        storage::save_discovery_cache_to(&tmp, &rep).unwrap();
        let loaded: DiscoveryReport = storage::load_discovery_cache_from(&tmp).unwrap();
        assert_eq!(loaded.scanned_at_ms, 1_000_000);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&tmp).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_ollama_and_lmstudio_for_stt_and_self_heals_settings() {
        let ollama = ProviderProfile {
            id: "ollama".into(),
            name: "Ollama".into(),
            preset_id: Some("ollama".into()),
            kind: ProviderKind::OpenaiCompat,
            base_url: Some("http://127.0.0.1:11434/v1".into()),
            default_model: "gemma4:latest".into(),
            models: vec!["gemma4:latest".into()],
            credential_name: None,
            api_key_env: None,
            is_local: true,
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
        };
        let lmstudio = ProviderProfile {
            id: "lm".into(),
            preset_id: Some("lmstudio".into()),
            base_url: Some("http://localhost:1234/v1".into()),
            ..ollama.clone()
        };
        let custom_ollama_port = ProviderProfile {
            id: "custom-11434".into(),
            preset_id: None,
            base_url: Some("http://127.0.0.1:11434/v1".into()),
            ..ollama.clone()
        };
        let whisper_local = ProviderProfile {
            id: "whisper".into(),
            preset_id: None,
            base_url: Some("http://127.0.0.1:8178/v1".into()),
            default_model: "whisper-1".into(),
            models: vec!["whisper-1".into()],
            ..ollama.clone()
        };
        assert!(!profile_supports_stt(&ollama));
        assert!(!profile_supports_stt(&lmstudio));
        assert!(!profile_supports_stt(&custom_ollama_port));
        assert!(profile_supports_stt(&whisper_local));
        assert!(profile_supports_stt(&sample_openai()));

        let routes = ModelRoutes {
            brain: RoleRoute::Disabled,
            live: RoleRoute::Disabled,
            stt: RoleRoute::Profile {
                provider_id: "ollama".into(),
                model: Some("gemma4:latest".into()),
            },
            decider: RoleRoute::Local,
        };
        assert!(
            prepare_routes(
                &routes,
                std::slice::from_ref(&ollama),
                false,
                None,
                false,
                None,
                storage::ModelSpeedPreset::Default,
            )
            .is_err()
        );

        let mut settings = PersistedSettings {
            providers: vec![ollama],
            routes,
            stt: Some(PersistedStt {
                model: "gemma4:latest".into(),
                base_url: Some("http://127.0.0.1:11434/v1".into()),
            }),
            ..PersistedSettings::default()
        };
        assert!(sanitize_incompatible_stt_route(&mut settings));
        assert_eq!(settings.routes.stt, RoleRoute::Local);
        assert!(settings.stt.is_none());
        assert!(!sanitize_incompatible_stt_route(&mut settings));
        assert!(hydrate_routes_on_startup(&settings, false).stt.is_none());
    }
}
