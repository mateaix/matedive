//! Curated provider presets, multi-provider profile & role-routing types,
//! host-guarded environment variable resolution, real async HTTP model probing,
//! and loopback local-engine auto-discovery.

use crate::config::{
    ProviderConfig, ProviderKind, build_http_client, is_loopback_url, read_bounded_bytes,
    read_error_snippet, scrub_secret,
};
use dive_protocol::CoordinateSpace;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use url::Url;

const MAX_PROBE_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_PROBE_MODELS: usize = 100;
const LOCAL_DISCOVERY_TIMEOUT: Duration = Duration::from_millis(1500);
const ANTHROPIC_API_VERSION: &str = "2023-06-01";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PresetRegion {
    Global,
    China,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecretSource {
    EnvVar,
    Keychain,
    PrivateFile,
    Keyless,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub region: PresetRegion,
    pub kind: ProviderKind,
    pub default_base_url: &'static str,
    pub default_model: &'static str,
    pub default_env_var: Option<&'static str>,
    pub is_local: bool,
    pub coordinate_space: CoordinateSpace,
    pub live_kind: Option<&'static str>,
    pub live_model: Option<&'static str>,
    pub stt_model: Option<&'static str>,
    pub docs_url: &'static str,
}

/// Curated lightweight preset catalog covering Global, China, and Local engines.
pub const PROVIDER_PRESETS: &[ProviderPreset] = &[
    // Global
    ProviderPreset {
        id: "openai",
        name: "OpenAI",
        region: PresetRegion::Global,
        kind: ProviderKind::Openai,
        default_base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o",
        default_env_var: Some("OPENAI_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: Some("openai-realtime"),
        live_model: Some("gpt-4o-realtime-preview"),
        stt_model: Some("gpt-4o-mini-transcribe"),
        docs_url: "https://platform.openai.com/api-keys",
    },
    ProviderPreset {
        id: "anthropic",
        name: "Anthropic",
        region: PresetRegion::Global,
        kind: ProviderKind::Anthropic,
        default_base_url: "https://api.anthropic.com",
        default_model: "claude-sonnet-4-5",
        default_env_var: Some("ANTHROPIC_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://console.anthropic.com/settings/keys",
    },
    ProviderPreset {
        id: "gemini",
        name: "Google Gemini",
        region: PresetRegion::Global,
        kind: ProviderKind::Gemini,
        default_base_url: "https://generativelanguage.googleapis.com",
        default_model: "gemini-2.5-flash",
        default_env_var: Some("GEMINI_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Norm1000,
        live_kind: Some("gemini-live"),
        live_model: Some("gemini-2.5-flash-native-audio-preview-09-2025"),
        stt_model: None,
        docs_url: "https://aistudio.google.com/apikey",
    },
    ProviderPreset {
        id: "openrouter",
        name: "OpenRouter",
        region: PresetRegion::Global,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://openrouter.ai/api/v1",
        default_model: "anthropic/claude-sonnet-4.5",
        default_env_var: Some("OPENROUTER_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://openrouter.ai/keys",
    },
    ProviderPreset {
        id: "xai",
        name: "xAI",
        region: PresetRegion::Global,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://api.x.ai/v1",
        default_model: "grok-2-vision-1212",
        default_env_var: Some("XAI_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://console.x.ai/",
    },
    // China
    ProviderPreset {
        id: "deepseek",
        name: "DeepSeek",
        region: PresetRegion::China,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
        default_env_var: Some("DEEPSEEK_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://platform.deepseek.com/api_keys",
    },
    ProviderPreset {
        id: "bailian",
        name: "Alibaba Bailian (Qwen)",
        region: PresetRegion::China,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-vl-max",
        default_env_var: Some("DASHSCOPE_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://bailian.console.aliyun.com/",
    },
    ProviderPreset {
        id: "zhipu",
        name: "Zhipu GLM",
        region: PresetRegion::China,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://open.bigmodel.cn/api/paas/v4",
        default_model: "glm-4v-plus",
        default_env_var: Some("ZHIPU_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://open.bigmodel.cn/usercenter/apikeys",
    },
    ProviderPreset {
        id: "moonshot",
        name: "Moonshot Kimi",
        region: PresetRegion::China,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://api.moonshot.cn/v1",
        default_model: "moonshot-v1-32k-vision-preview",
        default_env_var: Some("MOONSHOT_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://platform.moonshot.cn/console/api-keys",
    },
    ProviderPreset {
        id: "volcengine",
        name: "Volcengine Ark",
        region: PresetRegion::China,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://ark.cn-beijing.volces.com/api/v3",
        default_model: "doubao-1-5-vision-pro-32k-250115",
        default_env_var: Some("ARK_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://console.volcengine.com/ark",
    },
    ProviderPreset {
        id: "siliconflow",
        name: "SiliconFlow",
        region: PresetRegion::China,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "https://api.siliconflow.cn/v1",
        default_model: "Qwen/Qwen2.5-VL-72B-Instruct",
        default_env_var: Some("SILICONFLOW_API_KEY"),
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://cloud.siliconflow.cn/account/ak",
    },
    // Local
    ProviderPreset {
        id: "ollama",
        name: "Ollama",
        region: PresetRegion::Local,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "http://127.0.0.1:11434/v1",
        default_model: "qwen2.5vl:7b",
        default_env_var: None,
        is_local: true,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://ollama.com/",
    },
    ProviderPreset {
        id: "lmstudio",
        name: "LM Studio",
        region: PresetRegion::Local,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "http://127.0.0.1:1234/v1",
        default_model: "qwen2.5-vl-7b-instruct",
        default_env_var: None,
        is_local: true,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://lmstudio.ai/",
    },
    ProviderPreset {
        id: "vllm",
        name: "vLLM / llama.cpp",
        region: PresetRegion::Local,
        kind: ProviderKind::OpenaiCompat,
        default_base_url: "http://127.0.0.1:8000/v1",
        default_model: "default",
        default_env_var: None,
        is_local: true,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://docs.vllm.ai/",
    },
];

pub fn find_preset(id: &str) -> Option<&'static ProviderPreset> {
    PROVIDER_PRESETS.iter().find(|p| p.id.eq_ignore_ascii_case(id.trim()))
}

/// Named, secret-free provider profile stored in `settings.json`.
/// Plaintext API keys are NEVER represented on this struct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderProfile {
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
    pub credential_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate_space: Option<CoordinateSpace>,
}

impl ProviderProfile {
    pub fn effective_base_url(&self) -> &str {
        self.base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| self.preset_id.as_deref().and_then(find_preset).map(|p| p.default_base_url))
            .unwrap_or_else(|| self.kind.default_base_url())
    }

    pub fn effective_coordinate_space(&self) -> CoordinateSpace {
        self.coordinate_space
            .or_else(|| self.preset_id.as_deref().and_then(find_preset).map(|p| p.coordinate_space))
            .unwrap_or_else(|| self.kind.default_coordinate_space())
    }

    pub fn is_loopback(&self) -> bool {
        is_loopback_base_url(self.effective_base_url())
    }
}

/// Returns `true` iff `raw` parses as a valid URL pointing to a loopback host.
pub fn is_loopback_base_url(raw: &str) -> bool {
    Url::parse(raw.trim()).is_ok_and(|u| is_loopback_url(&u))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum RoleRoute {
    Disabled,
    Local,
    Passthrough,
    Profile {
        provider_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelRoutes {
    pub brain: RoleRoute,
    pub live: RoleRoute,
    pub stt: RoleRoute,
    pub decider: RoleRoute,
}

impl Default for ModelRoutes {
    fn default() -> Self {
        Self {
            brain: RoleRoute::Disabled,
            live: RoleRoute::Disabled,
            stt: RoleRoute::Disabled,
            decider: RoleRoute::Local,
        }
    }
}

fn looks_like_secret_token(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.starts_with("sk-")
        || value.starts_with("AIza")
        || lower.starts_with("ghp_")
        || lower.starts_with("xoxb-")
        || lower.starts_with("ant-")
        || lower.starts_with("bearer ")
        || lower.starts_with("bearer_")
}

/// Validates a provider profile ID: `1..=48` ASCII `[a-zA-Z0-9_-]`, never secret-shaped.
pub fn validate_profile_id(id: &str) -> Result<(), String> {
    if !(1..=48).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || looks_like_secret_token(id)
    {
        return Err(
            "profile id must be 1-48 ASCII letters, digits, underscores, or hyphens".to_string()
        );
    }
    Ok(())
}

/// Validates an environment variable name: `1..=64` ASCII `[A-Za-z_][A-Za-z0-9_]*`.
pub fn validate_env_var_name(name: &str) -> Result<(), String> {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return Err("environment variable name must not be empty".to_string());
    };
    if name.len() > 64
        || !(first.is_ascii_alphabetic() || first == b'_')
        || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(
            "environment variable name must be 1-64 ASCII [A-Za-z_][A-Za-z0-9_]*".to_string()
        );
    }
    Ok(())
}

/// Validates a named credential reference key stored in Keychain or private credential store.
pub fn validate_credential_name(name: &str) -> Result<(), String> {
    if !(1..=64).contains(&name.len())
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || looks_like_secret_token(name)
    {
        return Err("credential name must be 1-64 ASCII [a-zA-Z0-9_-]".to_string());
    }
    Ok(())
}

fn strict_origin(url_str: &str) -> Option<(String, String, Option<u16>)> {
    let url = Url::parse(url_str.trim()).ok()?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let raw_host = url.host_str()?;
    // Allow at most one trailing dot (FQDN root); reject empty labels like `a..b` or `host..`.
    let stripped = raw_host.strip_suffix('.').unwrap_or(raw_host);
    if stripped.is_empty() || stripped.contains("..") {
        return None;
    }
    let scheme = url.scheme().to_ascii_lowercase();
    let port = url.port_or_known_default();
    Some((scheme, stripped.to_ascii_lowercase(), port))
}

/// Returns `true` iff `candidate` shares the exact `(scheme, host, port)` origin of `trusted`
/// with no userinfo, query, fragment, or malformed repeated dots.
pub fn matches_trusted_origin(candidate: &str, trusted: &str) -> bool {
    match (strict_origin(candidate), strict_origin(trusted)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Returns the implicit preset env var name (strictly origin-guarded) if any.
fn implicit_preset_env_var(profile: &ProviderProfile) -> Option<String> {
    if profile.is_loopback() {
        return None;
    }
    let preset =
        profile.preset_id.as_deref().and_then(find_preset).or_else(|| match profile.kind {
            ProviderKind::Openai => find_preset("openai"),
            ProviderKind::Anthropic => find_preset("anthropic"),
            ProviderKind::Gemini => find_preset("gemini"),
            ProviderKind::OpenaiCompat => None,
        })?;
    if matches_trusted_origin(profile.effective_base_url(), preset.default_base_url) {
        preset.default_env_var.map(str::to_string)
    } else {
        None
    }
}

/// Resolves the explicit `profile.api_key_env` if set and syntactically valid.
pub fn explicit_env_var_for_profile(profile: &ProviderProfile) -> Option<String> {
    profile
        .api_key_env
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| validate_env_var_name(s).ok().map(|()| s.to_string()))
}

/// Resolves the environment variable name eligible to supply a key for `profile`.
///
/// Security invariant:
/// - Explicit `profile.api_key_env` is honored only if syntactically valid.
/// - Loopback URLs return `None` (local engines are keyless unless explicitly configured).
/// - A preset's `default_env_var` is returned **only** when the effective base URL matches
///   the exact trusted `(scheme, host, port)` origin with no userinfo/query/fragment.
pub fn default_env_var_for_profile(profile: &ProviderProfile) -> Option<String> {
    explicit_env_var_for_profile(profile).or_else(|| implicit_preset_env_var(profile))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub models: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalEngineDiscovery {
    pub preset_id: String,
    pub name: String,
    pub base_url: String,
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvPresetHint {
    pub preset_id: String,
    pub env_var: String,
}

fn models_endpoint_url(kind: ProviderKind, base_url: &Url) -> String {
    let base = base_url.as_str().trim_end_matches('/');
    match kind {
        ProviderKind::Openai | ProviderKind::OpenaiCompat => format!("{base}/models"),
        ProviderKind::Anthropic => {
            if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            }
        }
        ProviderKind::Gemini => {
            if base.ends_with("/v1beta") {
                format!("{base}/models")
            } else {
                format!("{base}/v1beta/models")
            }
        }
    }
}

fn parse_probe_models(kind: ProviderKind, body: &[u8]) -> Result<Vec<String>, String> {
    let val = serde_json::from_slice::<serde_json::Value>(body)
        .map_err(|_| "unexpected non-JSON response from models endpoint".to_string())?;
    let has_data = val.get("data").and_then(|v| v.as_array()).is_some();
    let has_models = val.get("models").and_then(|v| v.as_array()).is_some();
    if !has_data && !has_models {
        return Err("unexpected JSON payload (expected data or models array)".to_string());
    }
    let mut set = BTreeSet::new();
    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()).map(str::trim)
                && !id.is_empty()
            {
                set.insert(id.to_string());
            }
        }
    }
    if set.is_empty()
        && let Some(arr) = val.get("models").and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(name) = item.get("name").and_then(|v| v.as_str()).map(str::trim) {
                let cleaned = if kind == ProviderKind::Gemini {
                    name.strip_prefix("models/").unwrap_or(name)
                } else {
                    name
                };
                if !cleaned.is_empty() {
                    set.insert(cleaned.to_string());
                }
            }
        }
    }
    Ok(set.into_iter().take(MAX_PROBE_MODELS).collect())
}

/// Probes a provider's models endpoint to verify connectivity, auth, latency, and available models.
/// Validates URL against SSRF/HTTPS rules, disables redirects, caps body size, and scrubs secrets.
pub async fn probe_provider(cfg: &ProviderConfig) -> ProbeResult {
    let secret = cfg.api_key.as_ref().map(|s| s.expose().trim()).filter(|s| !s.is_empty());
    let start = Instant::now();
    let url = match cfg.validate_url() {
        Ok(u) => u,
        Err(e) => {
            return ProbeResult {
                ok: false,
                latency_ms: 0,
                models: Vec::new(),
                error: Some(scrub_secret(&e.to_string(), secret)),
            };
        }
    };
    let client = match build_http_client(&url, cfg.timeout_secs.min(15)) {
        Ok(c) => c,
        Err(e) => {
            return ProbeResult {
                ok: false,
                latency_ms: 0,
                models: Vec::new(),
                error: Some(scrub_secret(&e.to_string(), secret)),
            };
        }
    };
    let endpoint = models_endpoint_url(cfg.kind, &url);
    let mut req = client.get(&endpoint);
    if let Some(key) = secret {
        match cfg.kind {
            ProviderKind::Openai | ProviderKind::OpenaiCompat => {
                req = req.bearer_auth(key);
            }
            ProviderKind::Anthropic => {
                req =
                    req.header("x-api-key", key).header("anthropic-version", ANTHROPIC_API_VERSION);
            }
            ProviderKind::Gemini => {
                req = req.header("x-goog-api-key", key);
            }
        }
    } else if cfg.kind == ProviderKind::Anthropic {
        req = req.header("anthropic-version", ANTHROPIC_API_VERSION);
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return ProbeResult {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                models: Vec::new(),
                error: Some(scrub_secret(&e.to_string(), secret)),
            };
        }
    };
    let latency_ms = start.elapsed().as_millis() as u64;
    let status = resp.status();
    if status.is_redirection() {
        return ProbeResult {
            ok: false,
            latency_ms,
            models: Vec::new(),
            error: Some(format!("HTTP {} redirect blocked", status.as_u16())),
        };
    }
    if !status.is_success() {
        let snippet: String =
            scrub_secret(&read_error_snippet(resp).await, secret).chars().take(200).collect();
        let err = if snippet.is_empty() {
            format!("HTTP {}", status.as_u16())
        } else {
            format!("HTTP {}: {snippet}", status.as_u16())
        };
        return ProbeResult { ok: false, latency_ms, models: Vec::new(), error: Some(err) };
    }
    let body = match read_bounded_bytes(resp, MAX_PROBE_BODY_BYTES).await {
        Ok(b) => b,
        Err(e) => {
            return ProbeResult {
                ok: false,
                latency_ms,
                models: Vec::new(),
                error: Some(scrub_secret(&e.to_string(), secret)),
            };
        }
    };
    match parse_probe_models(cfg.kind, &body) {
        Ok(models) => ProbeResult { ok: true, latency_ms, models, error: None },
        Err(err) => ProbeResult { ok: false, latency_ms, models: Vec::new(), error: Some(err) },
    }
}

async fn probe_local_preset(preset: &ProviderPreset) -> LocalEngineDiscovery {
    let mut cfg = ProviderConfig::new(preset.kind, preset.default_model);
    cfg.base_url = Some(preset.default_base_url.to_string());
    cfg.timeout_secs = 5;
    let res = tokio::time::timeout(LOCAL_DISCOVERY_TIMEOUT, probe_provider(&cfg)).await;
    match res {
        Ok(p) if p.ok => LocalEngineDiscovery {
            preset_id: preset.id.to_string(),
            name: preset.name.to_string(),
            base_url: preset.default_base_url.to_string(),
            reachable: true,
            latency_ms: Some(p.latency_ms),
            models: p.models,
        },
        _ => LocalEngineDiscovery {
            preset_id: preset.id.to_string(),
            name: preset.name.to_string(),
            base_url: preset.default_base_url.to_string(),
            reachable: false,
            latency_ms: None,
            models: Vec::new(),
        },
    }
}

/// Probes loopback Ollama and LM Studio endpoints concurrently with a tight 1.5s timeout.
pub async fn discover_local_engines() -> Vec<LocalEngineDiscovery> {
    let ollama = find_preset("ollama").expect("ollama preset present");
    let lmstudio = find_preset("lmstudio").expect("lmstudio preset present");
    let (a, b) = tokio::join!(probe_local_preset(ollama), probe_local_preset(lmstudio));
    vec![a, b]
}

/// Detects preset environment variables that are currently set and non-empty without exposing
/// their secret values.
pub fn detect_env_presets() -> Vec<EnvPresetHint> {
    let mut out = Vec::new();
    for preset in PROVIDER_PRESETS {
        if let Some(env_var) = preset.default_env_var
            && std::env::var(env_var).ok().is_some_and(|v| !v.trim().is_empty())
        {
            out.push(EnvPresetHint {
                preset_id: preset.id.to_string(),
                env_var: env_var.to_string(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_json_server(status: &'static str, body: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });
        format!("http://{addr}")
    }

    #[test]
    fn presets_are_unique_valid_and_host_guard_env_resolution() {
        let mut ids = HashSet::new();
        for p in PROVIDER_PRESETS {
            assert!(ids.insert(p.id), "duplicate preset id: {}", p.id);
            let cfg = ProviderConfig {
                kind: p.kind,
                model: p.default_model.to_string(),
                base_url: Some(p.default_base_url.to_string()),
                api_key: None,
                timeout_secs: 30,
                coordinate_space: Some(p.coordinate_space),
            };
            assert!(cfg.validate_url().is_ok(), "invalid preset url: {}", p.id);
            if p.is_local {
                assert!(is_loopback_url(&cfg.validate_url().unwrap()));
            }
        }
        assert_eq!(find_preset("gemini").unwrap().coordinate_space, CoordinateSpace::Norm1000);

        // Trusted OpenAI host receives OPENAI_API_KEY.
        let oa = ProviderProfile {
            id: "openai".into(),
            name: "OpenAI".into(),
            preset_id: Some("openai".into()),
            kind: ProviderKind::Openai,
            base_url: Some("https://api.openai.com/v1".into()),
            default_model: "gpt-4o".into(),
            models: vec![],
            credential_name: None,
            api_key_env: None,
            is_local: false,
            coordinate_space: None,
        };
        assert_eq!(default_env_var_for_profile(&oa).as_deref(), Some("OPENAI_API_KEY"));

        // Third-party compatible host, scheme downgrade, non-default port, userinfo, and double-dot
        // MUST NEVER inherit OPENAI_API_KEY even with preset_id="openai".
        for bad_url in [
            "https://evil.example.com/v1",
            "http://api.openai.com/v1",
            "https://api.openai.com:8443/v1",
            "https://user:pass@api.openai.com/v1",
            "https://api.openai.com../v1",
        ] {
            let mut bad = oa.clone();
            bad.base_url = Some(bad_url.into());
            assert_eq!(default_env_var_for_profile(&bad), None, "must reject {bad_url}");
        }

        // Loopback host returns None (keyless) unless explicit api_key_env is set.
        let mut local = oa;
        local.base_url = Some("http://127.0.0.1:11434/v1".into());
        local.is_local = true;
        assert_eq!(default_env_var_for_profile(&local), None);

        // Validation rejects secrets and bad identifiers.
        assert!(validate_profile_id("openai-main_1").is_ok());
        assert!(validate_profile_id("sk-1234567890").is_err());
        assert!(validate_profile_id("has space").is_err());
        assert!(validate_env_var_name("MY_CUSTOM_KEY").is_ok());
        assert!(validate_env_var_name("1INVALID").is_err());
        assert!(validate_credential_name("cred_openai-1").is_ok());
        assert!(validate_credential_name("AIzaSySecret").is_err());
    }

    #[tokio::test]
    async fn probe_provider_parses_openai_anthropic_gemini_scrubs_401_and_blocks_redirects() {
        // OpenAI / compatible
        let url = spawn_json_server(
            "200 OK",
            r#"{"data":[{"id":"gpt-4o"},{"id":"gpt-4o-mini"},{"id":"gpt-4o"}]}"#.into(),
        )
        .await;
        let mut cfg = ProviderConfig::new(ProviderKind::OpenaiCompat, "gpt-4o");
        cfg.base_url = Some(format!("{url}/v1"));
        let res = probe_provider(&cfg).await;
        assert!(res.ok);
        assert_eq!(res.models, vec!["gpt-4o", "gpt-4o-mini"]);

        // Anthropic
        let url_a =
            spawn_json_server("200 OK", r#"{"data":[{"id":"claude-sonnet-4-5"}]}"#.into()).await;
        let mut cfg_a = ProviderConfig::new(ProviderKind::Anthropic, "claude-sonnet-4-5");
        cfg_a.base_url = Some(url_a);
        cfg_a.api_key = Some(crate::config::RedactedSecret::new("ant-test-secret"));
        let res_a = probe_provider(&cfg_a).await;
        assert!(res_a.ok);
        assert_eq!(res_a.models, vec!["claude-sonnet-4-5"]);

        // Gemini strips "models/" prefix
        let url_g = spawn_json_server(
            "200 OK",
            r#"{"models":[{"name":"models/gemini-2.5-flash"}]}"#.into(),
        )
        .await;
        let mut cfg_g = ProviderConfig::new(ProviderKind::Gemini, "gemini-2.5-flash");
        cfg_g.base_url = Some(url_g);
        let res_g = probe_provider(&cfg_g).await;
        assert!(res_g.ok);
        assert_eq!(res_g.models, vec!["gemini-2.5-flash"]);

        // 401 scrubs secret
        let url_401 = spawn_json_server(
            "401 Unauthorized",
            r#"{"error":"invalid key sk-leak-test-99999"}"#.into(),
        )
        .await;
        let mut cfg_401 = ProviderConfig::new(ProviderKind::OpenaiCompat, "m");
        cfg_401.base_url = Some(format!("{url_401}/v1"));
        cfg_401.api_key = Some(crate::config::RedactedSecret::new("sk-leak-test-99999"));
        let res_401 = probe_provider(&cfg_401).await;
        assert!(!res_401.ok);
        let err = res_401.error.unwrap();
        assert!(!err.contains("sk-leak-test-99999"));
        assert!(err.contains("401"));

        // Redirect blocked
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        });
        let mut cfg_r = ProviderConfig::new(ProviderKind::OpenaiCompat, "m");
        cfg_r.base_url = Some(format!("http://{addr}/v1"));
        let res_r = probe_provider(&cfg_r).await;
        assert!(!res_r.ok);
        assert!(res_r.error.unwrap().contains("redirect blocked"));

        // Non-JSON HTML 200 must NOT report ok/reachable.
        let url_html = spawn_json_server("200 OK", "<html>not json</html>".into()).await;
        let mut cfg_html = ProviderConfig::new(ProviderKind::OpenaiCompat, "m");
        cfg_html.base_url = Some(format!("{url_html}/v1"));
        assert!(!probe_provider(&cfg_html).await.ok);
    }
}
