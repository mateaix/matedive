//! Curated provider presets, multi-provider profile & role-routing types,
//! host-guarded environment variable resolution, real async HTTP model probing,
//! and loopback local-engine auto-discovery.

use crate::config::{
    ProviderConfig, ProviderKind, TuningProfile, build_http_client, is_loopback_url,
    read_bounded_bytes, read_error_snippet, scrub_secret,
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
    Cli,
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

/// Curated lightweight preset catalog covering CLI, Global, China, and Local engines.
pub const PROVIDER_PRESETS: &[ProviderPreset] = &[
    // CLI (reuses existing local CLI authentication; still cloud-backed, blocked under keep_local)
    ProviderPreset {
        id: "codex-cli",
        name: "Codex CLI",
        region: PresetRegion::Cli,
        kind: ProviderKind::Cli,
        default_base_url: "cli://codex",
        default_model: "default",
        default_env_var: None,
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://developers.openai.com/codex/cli/",
    },
    ProviderPreset {
        id: "claude-cli",
        name: "Claude Code CLI",
        region: PresetRegion::Cli,
        kind: ProviderKind::Cli,
        default_base_url: "cli://claude",
        default_model: "default",
        default_env_var: None,
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://docs.anthropic.com/en/docs/claude-code",
    },
    ProviderPreset {
        id: "gemini-cli",
        name: "Gemini CLI",
        region: PresetRegion::Cli,
        kind: ProviderKind::Cli,
        default_base_url: "cli://gemini",
        default_model: "default",
        default_env_var: None,
        is_local: false,
        coordinate_space: CoordinateSpace::Norm1000,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://github.com/google-gemini/gemini-cli",
    },
    ProviderPreset {
        id: "kimi-cli",
        name: "Kimi Code CLI",
        region: PresetRegion::Cli,
        kind: ProviderKind::Cli,
        default_base_url: "cli://kimi",
        default_model: "default",
        default_env_var: None,
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://moonshotai.github.io/kimi-code/",
    },
    ProviderPreset {
        id: "qoder-cli",
        name: "Qoder CLI",
        region: PresetRegion::Cli,
        kind: ProviderKind::Cli,
        default_base_url: "cli://qoder",
        default_model: "default",
        default_env_var: None,
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://qoder.com/",
    },
    ProviderPreset {
        id: "qwen-cli",
        name: "Qwen Code CLI",
        region: PresetRegion::Cli,
        kind: ProviderKind::Cli,
        default_base_url: "cli://qwen",
        default_model: "default",
        default_env_var: None,
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://github.com/QwenLM/qwen-code",
    },
    ProviderPreset {
        id: "opencode-cli",
        name: "OpenCode CLI",
        region: PresetRegion::Cli,
        kind: ProviderKind::Cli,
        default_base_url: "cli://opencode",
        default_model: "default",
        default_env_var: None,
        is_local: false,
        coordinate_space: CoordinateSpace::Pixel,
        live_kind: None,
        live_model: None,
        stt_model: None,
        docs_url: "https://opencode.ai/",
    },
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
    #[serde(default)]
    pub tuning: TuningProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision_max_edge: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_caching: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

impl ProviderProfile {
    pub fn effective_prompt_caching(&self) -> bool {
        self.prompt_caching.unwrap_or(true)
    }

    pub fn effective_timeout_secs(&self) -> u64 {
        self.timeout_secs.unwrap_or_else(|| self.tuning.default_timeout_secs()).clamp(15, 300)
    }

    pub fn effective_vision_max_edge(&self) -> u32 {
        self.vision_max_edge
            .unwrap_or_else(|| self.tuning.default_vision_max_edge())
            .clamp(512, 2048)
    }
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
            ProviderKind::OpenaiCompat | ProviderKind::Cli => None,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    Ok,
    AuthRequired,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStage {
    Endpoint,
    Dns,
    Tcp,
    Tls,
    Http,
    Websocket,
    Timeout,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDescriptor {
    pub id: String,
    pub vision: bool,
    pub live: bool,
    pub stt: bool,
    pub text_only_warning: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub ok: bool,
    pub status: ProbeStatus,
    pub stage: ProbeStage,
    pub http_status: Option<u16>,
    pub latency_ms: u64,
    pub models: Vec<String>,
    #[serde(default)]
    pub model_descriptors: Vec<ModelDescriptor>,
    pub error: Option<String>,
    pub hint: Option<String>,
}

fn is_excluded_non_chat_model(lower: &str) -> bool {
    const EXCLUDED: &[&str] = &[
        "embedding",
        "text-embedding",
        "embed-",
        "bge-",
        "rerank",
        "moderation",
        "tts-",
        "-tts",
        "dall-e",
        "imagen",
        "whisper",
        "transcribe",
        "sora",
        "veo",
        "paraformer",
        "sensevoice",
        "omni-moderation",
    ];
    EXCLUDED.iter().any(|tok| lower.contains(tok))
}

/// Classifies a model ID into lightweight UI capability tags and non-blocking warnings.
/// Unknown custom model IDs remain neutral (`vision: false, text_only_warning: false`).
pub fn classify_model(model_id: &str) -> ModelDescriptor {
    let id = model_id.trim().to_string();
    let lower = id.to_ascii_lowercase();
    if lower == "default" || lower == "auto" {
        return ModelDescriptor {
            id,
            vision: true,
            live: false,
            stt: false,
            text_only_warning: false,
        };
    }

    let stt = lower.contains("whisper")
        || lower.contains("transcribe")
        || lower.contains("asr")
        || lower.contains("paraformer")
        || lower.contains("sensevoice");

    let live = lower.contains("realtime")
        || lower.contains("native-audio")
        || lower.contains("-live")
        || lower.starts_with("live-")
        || lower.contains("gemini-2.0-flash-live")
        || lower.contains("gemini-2.5-flash-native-audio");

    let has_vision_token = lower.contains("gpt-4o")
        || lower.contains("gpt-4.1")
        || lower.contains("gpt-5")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.contains("/o3")
        || lower.contains("/o4")
        || lower.contains("claude-3")
        || lower.contains("claude-4")
        || lower.contains("claude-sonnet")
        || lower.contains("claude-opus")
        || lower.contains("claude-haiku")
        || lower.contains("gemini-")
        || lower.contains("-vl")
        || lower.contains("vl-")
        || lower.contains("qwen2.5-vl")
        || lower.contains("qwen3-vl")
        || lower.contains("qvq")
        || lower.contains("glm-4v")
        || lower.contains("glm-4.5v")
        || lower.contains("glm-4.6v")
        || lower.contains("vision")
        || lower.contains("doubao-seed")
        || lower.contains("kimi-k2.5")
        || lower.contains("pixtral")
        || lower.contains("llava")
        || lower.contains("minicpm-v")
        || lower.contains("internvl")
        || lower.contains("gemma3")
        || lower.contains("gemma-3")
        || lower.contains("gemma4")
        || lower.contains("gemma-4")
        || lower.contains("llama-4")
        || lower.contains("-omni");

    let excluded_non_vision = is_excluded_non_chat_model(&lower)
        || lower.contains("o1-mini")
        || lower.contains("o3-mini");

    let vision = has_vision_token && !excluded_non_vision && !stt;

    let known_text_only = !vision
        && !stt
        && (lower.contains("deepseek-chat")
            || lower.contains("deepseek-reasoner")
            || lower.contains("deepseek-r1")
            || lower.contains("deepseek-v3")
            || lower.contains("qwen-turbo")
            || lower.contains("qwen-plus")
            || lower.contains("qwen-max")
            || lower.contains("glm-4-flash")
            || lower.contains("glm-4-plus")
            || lower.contains("glm-4-air")
            || lower.contains("o1-mini")
            || lower.contains("o3-mini")
            || (lower.contains("llama3") && !lower.contains("vision"))
            || (lower.contains("llama-3") && !lower.contains("vision"))
            || (lower.contains("mistral")
                && !lower.contains("vision")
                && !lower.contains("pixtral")));

    ModelDescriptor { id, vision, live, stt, text_only_warning: known_text_only }
}

/// Filters a model list to usable chat/Brain candidates (excluding embeddings, TTS, STT,
/// moderation, rerank, and image/video-generation models) and attaches capability metadata.
pub fn filter_models_for_brain(models: &[String]) -> Vec<ModelDescriptor> {
    models
        .iter()
        .filter(|m| !is_excluded_non_chat_model(&m.to_ascii_lowercase()))
        .map(|m| classify_model(m))
        .collect()
}

fn error_chain_lower(err: &dyn std::error::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut cur = err.source();
    while let Some(src) = cur {
        parts.push(src.to_string());
        cur = src.source();
    }
    parts.join(" | ").to_ascii_lowercase()
}

fn classify_reqwest_error(
    err: &reqwest::Error,
    is_loopback: bool,
    secret: Option<&str>,
) -> (ProbeStage, String) {
    if err.is_timeout() {
        return (
            ProbeStage::Timeout,
            "Endpoint timed out; check network/proxy settings or increase timeout.".to_string(),
        );
    }
    let chain = scrub_secret(&error_chain_lower(err), secret);
    if chain.contains("dns error")
        || chain.contains("failed to lookup")
        || chain.contains("no such host")
        || chain.contains("name or service not known")
        || chain.contains("nodename nor servname")
    {
        return (
            ProbeStage::Dns,
            "Hostname could not be resolved; check the Base URL and DNS/proxy settings."
                .to_string(),
        );
    }
    if chain.contains("tls")
        || chain.contains("certificate")
        || chain.contains("rustls")
        || chain.contains("ssl")
        || chain.contains("invalid peer")
    {
        return (
            ProbeStage::Tls,
            "TLS certificate handshake failed; check system certificates or corporate proxy."
                .to_string(),
        );
    }
    if err.is_connect()
        || chain.contains("connection refused")
        || chain.contains("connect error")
        || chain.contains("connection reset")
    {
        let hint = if is_loopback {
            "Local server is not running on this port. Start Ollama / LM Studio / vLLM and retry."
        } else {
            "TCP connection refused by endpoint host."
        };
        return (ProbeStage::Tcp, hint.to_string());
    }
    (
        ProbeStage::Http,
        "Request failed before receiving a valid HTTP response; verify Base URL and connectivity."
            .to_string(),
    )
}

fn failed_probe(
    stage: ProbeStage,
    status: ProbeStatus,
    http_status: Option<u16>,
    latency_ms: u64,
    error: String,
    hint: String,
    secret: Option<&str>,
) -> ProbeResult {
    ProbeResult {
        ok: false,
        status,
        stage,
        http_status,
        latency_ms,
        models: Vec::new(),
        model_descriptors: Vec::new(),
        error: Some(scrub_secret(&error, secret)),
        hint: Some(scrub_secret(&hint, secret)),
    }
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
        ProviderKind::Cli => base.to_string(),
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
    if cfg.kind == ProviderKind::Cli {
        return crate::cli::probe_cli_provider(cfg).await;
    }
    let secret = cfg.api_key.as_ref().map(|s| s.expose().trim()).filter(|s| !s.is_empty());
    let start = Instant::now();
    let url = match cfg.validate_url() {
        Ok(u) => u,
        Err(e) => {
            return failed_probe(
                ProbeStage::Endpoint,
                ProbeStatus::Failed,
                None,
                0,
                e.to_string(),
                "Use https:// for remote endpoints or http://127.0.0.1 for local engines."
                    .to_string(),
                secret,
            );
        }
    };
    let is_loopback = is_loopback_url(&url);
    let client = match build_http_client(&url, cfg.timeout_secs.min(15)) {
        Ok(c) => c,
        Err(e) => {
            return failed_probe(
                ProbeStage::Endpoint,
                ProbeStatus::Failed,
                None,
                0,
                e.to_string(),
                "Could not initialize HTTP client for this endpoint.".to_string(),
                secret,
            );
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
            ProviderKind::Cli => {}
        }
    } else if cfg.kind == ProviderKind::Anthropic {
        req = req.header("anthropic-version", ANTHROPIC_API_VERSION);
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let (stage, hint) = classify_reqwest_error(&e, is_loopback, secret);
            return failed_probe(
                stage,
                ProbeStatus::Failed,
                None,
                start.elapsed().as_millis() as u64,
                e.to_string(),
                hint,
                secret,
            );
        }
    };
    let latency_ms = start.elapsed().as_millis() as u64;
    let status = resp.status();
    let code = status.as_u16();
    if status.is_redirection() {
        return failed_probe(
            ProbeStage::Http,
            ProbeStatus::Failed,
            Some(code),
            latency_ms,
            format!("HTTP {code} redirect blocked"),
            "Redirects are blocked for security; configure the final endpoint URL directly."
                .to_string(),
            secret,
        );
    }
    if !status.is_success() {
        let snippet: String =
            scrub_secret(&read_error_snippet(resp).await, secret).chars().take(200).collect();
        let err = if snippet.is_empty() {
            format!("HTTP {code}")
        } else {
            format!("HTTP {code}: {snippet}")
        };
        let (probe_status, hint) = match code {
            401 | 403 => (
                ProbeStatus::AuthRequired,
                "Endpoint is reachable, but API key is missing, invalid, or lacks permission."
                    .to_string(),
            ),
            404 => (
                ProbeStatus::Failed,
                "Models endpoint not found (404); verify the Base URL path (e.g. /v1).".to_string(),
            ),
            429 => (
                ProbeStatus::Failed,
                "Rate limited or quota exhausted (429); check billing or quota.".to_string(),
            ),
            500..=599 => (ProbeStatus::Failed, "Upstream server error; retry shortly.".to_string()),
            _ => (
                ProbeStatus::Failed,
                "Unexpected HTTP error from endpoint; verify Base URL and API protocol."
                    .to_string(),
            ),
        };
        return failed_probe(
            ProbeStage::Http,
            probe_status,
            Some(code),
            latency_ms,
            err,
            hint,
            secret,
        );
    }
    let body = match read_bounded_bytes(resp, MAX_PROBE_BODY_BYTES).await {
        Ok(b) => b,
        Err(e) => {
            return failed_probe(
                ProbeStage::Http,
                ProbeStatus::Failed,
                Some(code),
                latency_ms,
                e.to_string(),
                "Response body exceeded size limit or dropped mid-stream.".to_string(),
                secret,
            );
        }
    };
    match parse_probe_models(cfg.kind, &body) {
        Ok(models) => {
            let model_descriptors = models.iter().map(|m| classify_model(m)).collect();
            ProbeResult {
                ok: true,
                status: ProbeStatus::Ok,
                stage: ProbeStage::Http,
                http_status: Some(code),
                latency_ms,
                models,
                model_descriptors,
                error: None,
                hint: None,
            }
        }
        Err(err) => failed_probe(
            ProbeStage::Http,
            ProbeStatus::Failed,
            Some(code),
            latency_ms,
            err,
            "Response was not a valid models list JSON; verify Base URL and provider protocol."
                .to_string(),
            secret,
        ),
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
                tuning: TuningProfile::default(),
                vision_max_edge: None,
                prompt_caching: true,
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
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: None,
            timeout_secs: None,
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
        assert_eq!(res.status, ProbeStatus::Ok);
        assert_eq!(res.stage, ProbeStage::Http);
        assert_eq!(res.http_status, Some(200));
        assert_eq!(res.models, vec!["gpt-4o", "gpt-4o-mini"]);
        assert!(res.model_descriptors.iter().all(|d| d.vision));

        // Anthropic
        let url_a =
            spawn_json_server("200 OK", r#"{"data":[{"id":"claude-sonnet-4-5"}]}"#.into()).await;
        let mut cfg_a = ProviderConfig::new(ProviderKind::Anthropic, "claude-sonnet-4-5");
        cfg_a.base_url = Some(url_a);
        cfg_a.api_key = Some(crate::config::RedactedSecret::new("ant-test-secret"));
        let res_a = probe_provider(&cfg_a).await;
        assert!(res_a.ok);
        assert_eq!(res_a.status, ProbeStatus::Ok);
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

        // 401 classifies as AuthRequired and scrubs secret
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
        assert_eq!(res_401.status, ProbeStatus::AuthRequired);
        assert_eq!(res_401.stage, ProbeStage::Http);
        assert_eq!(res_401.http_status, Some(401));
        assert!(res_401.hint.as_deref().is_some_and(|h| !h.is_empty()));
        let err = res_401.error.unwrap();
        assert!(!err.contains("sk-leak-test-99999"));
        assert!(err.contains("401"));

        // 404 classifies as Failed/Http with path hint
        let url_404 = spawn_json_server("404 Not Found", r#"{"error":"not found"}"#.into()).await;
        let mut cfg_404 = ProviderConfig::new(ProviderKind::OpenaiCompat, "m");
        cfg_404.base_url = Some(format!("{url_404}/v1"));
        let res_404 = probe_provider(&cfg_404).await;
        assert!(!res_404.ok);
        assert_eq!(res_404.status, ProbeStatus::Failed);
        assert_eq!(res_404.stage, ProbeStage::Http);
        assert_eq!(res_404.http_status, Some(404));

        // Closed loopback port classifies as Failed/Tcp with local server hint
        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);
        let mut cfg_tcp = ProviderConfig::new(ProviderKind::OpenaiCompat, "m");
        cfg_tcp.base_url = Some(format!("http://127.0.0.1:{closed_port}/v1"));
        let res_tcp = probe_provider(&cfg_tcp).await;
        assert!(!res_tcp.ok);
        assert_eq!(res_tcp.status, ProbeStatus::Failed);
        assert_eq!(res_tcp.stage, ProbeStage::Tcp);
        assert!(res_tcp.hint.as_deref().unwrap_or("").contains("Local server"));

        // Invalid remote HTTP URL classifies as Failed/Endpoint
        let mut cfg_bad = ProviderConfig::new(ProviderKind::OpenaiCompat, "m");
        cfg_bad.base_url = Some("http://api.example.com/v1".into());
        let res_bad = probe_provider(&cfg_bad).await;
        assert!(!res_bad.ok);
        assert_eq!(res_bad.status, ProbeStatus::Failed);
        assert_eq!(res_bad.stage, ProbeStage::Endpoint);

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

    #[test]
    fn classify_and_filter_models_for_brain_roles() {
        let models = vec![
            "gpt-4o".to_string(),
            "gpt-4o-realtime-preview".to_string(),
            "gpt-4o-mini-transcribe".to_string(),
            "text-embedding-3-small".to_string(),
            "whisper-1".to_string(),
            "claude-sonnet-4-5".to_string(),
            "gemini-2.5-flash-native-audio-preview-09-2025".to_string(),
            "deepseek-chat".to_string(),
            "qwen2.5-vl-72b-instruct".to_string(),
            "my-custom-model".to_string(),
            "bge-reranker-v2".to_string(),
        ];
        let brain = filter_models_for_brain(&models);
        let ids: Vec<&str> = brain.iter().map(|d| d.id.as_str()).collect();
        assert!(!ids.contains(&"text-embedding-3-small"));
        assert!(!ids.contains(&"whisper-1"));
        assert!(!ids.contains(&"gpt-4o-mini-transcribe"));
        assert!(!ids.contains(&"bge-reranker-v2"));
        assert!(ids.contains(&"gpt-4o"));
        assert!(ids.contains(&"qwen2.5-vl-72b-instruct"));

        let gpt4o = classify_model("gpt-4o");
        assert!(gpt4o.vision && !gpt4o.text_only_warning);
        let rt = classify_model("gpt-4o-realtime-preview");
        assert!(rt.live && rt.vision);
        let gem_live = classify_model("gemini-2.5-flash-native-audio-preview-09-2025");
        assert!(gem_live.live && gem_live.vision);
        let whisper = classify_model("whisper-1");
        assert!(whisper.stt && !whisper.vision);
        let ds = classify_model("deepseek-chat");
        assert!(!ds.vision && ds.text_only_warning);
        let custom = classify_model("my-custom-model");
        assert!(!custom.vision && !custom.text_only_warning);
        let vlm = classify_model("my-custom-vlm");
        assert!(vlm.vision);
        let gemma4 = classify_model("gemma4:latest");
        assert!(gemma4.vision && !gemma4.text_only_warning);
    }
}
