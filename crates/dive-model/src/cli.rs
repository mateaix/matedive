//! Multimodal CLI provider adapter (`codex`, `claude`, `gemini`, `kimi`, `qoder`, `qwen`, `opencode`).
//!
//! Security & privacy invariants:
//! - Strictly allowlists `cli://codex`, `cli://claude`, `cli://gemini`, `cli://kimi`, `cli://qoder`,
//!   `cli://qwen`, and `cli://opencode` (never arbitrary commands).
//! - Runs every CLI in a fresh `0o700` empty temporary directory with read-only / tool-disabled flags
//!   (never `--yolo` or `-y`) so the CLI acts purely as a VLM planner and never executes shell
//!   commands or modifies local files.
//! - Writes redacted screenshot JPEGs to `0o600` temp files (`create_new`, `O_NOFOLLOW` on Unix)
//!   cleaned up unconditionally by RAII `Drop` (including cancel, timeout, and panic).
//! - Reports `is_offline() == false` and a non-loopback `endpoint_url()` (`cli://<tool>`) so
//!   `keep_local` privacy mode always blocks cloud-backed CLI invocations fail-closed.

use crate::catalog::{ProbeResult, ProbeStage, ProbeStatus, classify_model};
use crate::config::{ProviderConfig, TuningProfile};
use crate::{Provider, ProviderError, ProviderStream, Role, StreamChunk, StreamRequest};
use async_trait::async_trait;
use base64::Engine;
use dive_protocol::CoordinateSpace;
use futures_util::stream;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use url::Url;

const CLI_PROBE_TIMEOUT: Duration = Duration::from_millis(1200);
const CODEX_LOCKDOWN_TTL: Duration = Duration::from_secs(300);
const CODEX_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(6);
const CODEX_IDLE_TTL: Duration = Duration::from_secs(15 * 60);
const CODEX_REAPER_INTERVAL: Duration = Duration::from_secs(60);
const MAX_STDERR_BYTES: usize = 4096;
const MAX_STDOUT_LINE_BYTES: usize = 2 * 1024 * 1024;
const MAX_MODEL_NAME_LEN: usize = 128;
const PURE_VLM_FOOTER: &str = "IMPORTANT: Do NOT call any tools, shell commands, or file operations. Reply ONLY with MateDive command lines following the system instructions above.";

const CODEX_DISABLE_FEATURES: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "apps",
    "plugins",
    "browser_use",
    "browser_use_external",
    "computer_use",
    "in_app_browser",
    "image_generation",
    "view_image",
    "multi_agent",
    "multi_agent_v2",
    "memories",
    "hooks",
    "goals",
    "sleep_tool",
    "tool_suggest",
    "web_search_request",
    "web_search_cached",
    "standalone_web_search",
    "skill_mcp_dependency_install",
    "request_permissions_tool",
];
const CODEX_REQUIRED_DISABLED: &[&str] = &["shell_tool"];
const CODEX_ALLOWED_ITEMS: &[&str] =
    &["userMessage", "agentMessage", "reasoning", "plan", "contextCompaction"];

static SANDBOX_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliTool {
    Codex,
    Claude,
    Gemini,
    Kimi,
    Qoder,
    Qwen,
    OpenCode,
}

impl CliTool {
    pub const ALL: [Self; 7] = [
        Self::Codex,
        Self::Claude,
        Self::Gemini,
        Self::Kimi,
        Self::Qoder,
        Self::Qwen,
        Self::OpenCode,
    ];

    pub fn parse_uri(raw: &str) -> Result<Self, ProviderError> {
        let trimmed = raw.trim();
        let url = Url::parse(trimmed)
            .map_err(|_| ProviderError::Fatal("invalid CLI provider URI".to_string()))?;
        if url.scheme() != "cli" {
            return Err(ProviderError::Fatal(
                "CLI provider URI must use cli:// scheme".to_string(),
            ));
        }
        if !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(ProviderError::Fatal(
                "CLI provider URI must not contain userinfo, port, query, or fragment".to_string(),
            ));
        }
        let path = url.path();
        if !path.is_empty() && path != "/" {
            return Err(ProviderError::Fatal(
                "CLI provider URI must not contain a path".to_string(),
            ));
        }
        match url.host_str().map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("codex") => Ok(Self::Codex),
            Some("claude") => Ok(Self::Claude),
            Some("gemini") => Ok(Self::Gemini),
            Some("kimi" | "kimi-code") => Ok(Self::Kimi),
            Some("qoder" | "qodercli") => Ok(Self::Qoder),
            Some("qwen" | "qwen-code") => Ok(Self::Qwen),
            Some("opencode") => Ok(Self::OpenCode),
            _ => Err(ProviderError::Fatal(
                "unsupported CLI provider; expected cli://codex, cli://claude, cli://gemini, cli://kimi, cli://qoder, cli://qwen, or cli://opencode"
                    .to_string(),
            )),
        }
    }

    pub fn uri(self) -> &'static str {
        match self {
            Self::Codex => "cli://codex",
            Self::Claude => "cli://claude",
            Self::Gemini => "cli://gemini",
            Self::Kimi => "cli://kimi",
            Self::Qoder => "cli://qoder",
            Self::Qwen => "cli://qwen",
            Self::OpenCode => "cli://opencode",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
            Self::Kimi => "kimi",
            Self::Qoder => "qoder",
            Self::Qwen => "qwen",
            Self::OpenCode => "opencode",
        }
    }

    pub fn preset_id(self) -> &'static str {
        match self {
            Self::Codex => "codex-cli",
            Self::Claude => "claude-cli",
            Self::Gemini => "gemini-cli",
            Self::Kimi => "kimi-cli",
            Self::Qoder => "qoder-cli",
            Self::Qwen => "qwen-cli",
            Self::OpenCode => "opencode-cli",
        }
    }

    pub fn binary_names(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["codex"],
            Self::Claude => &["claude"],
            Self::Gemini => &["gemini"],
            Self::Kimi => &["kimi"],
            Self::Qoder => &["qodercli", "qoderclicn", "qoder"],
            Self::Qwen => &["qwen"],
            Self::OpenCode => &["opencode"],
        }
    }

    pub fn binary_name(self) -> &'static str {
        self.binary_names()[0]
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI",
            Self::Claude => "Claude Code CLI",
            Self::Gemini => "Gemini CLI",
            Self::Kimi => "Kimi Code CLI",
            Self::Qoder => "Qoder CLI",
            Self::Qwen => "Qwen Code CLI",
            Self::OpenCode => "OpenCode CLI",
        }
    }

    pub fn default_coordinate_space(self) -> CoordinateSpace {
        match self {
            Self::Gemini => CoordinateSpace::Norm1000,
            Self::Codex | Self::Claude | Self::Kimi | Self::Qoder | Self::Qwen | Self::OpenCode => {
                CoordinateSpace::Pixel
            }
        }
    }

    pub fn install_hint(self) -> &'static str {
        match self {
            Self::Codex => "Install Codex CLI (`npm i -g @openai/codex`) and run `codex login`.",
            Self::Claude => {
                "Install Claude Code CLI (`npm i -g @anthropic-ai/claude-code`) and sign in."
            }
            Self::Gemini => "Install Gemini CLI (`npm i -g @google/gemini-cli`) and sign in.",
            Self::Kimi => {
                "Install Kimi Code CLI (`curl -fsSL https://code.kimi.com/install.sh | bash`)."
            }
            Self::Qoder => {
                "Install Qoder CLI (`npm i -g @qoder-ai/qodercli`) and run `qodercli login`."
            }
            Self::Qwen => "Install Qwen Code CLI (`npm i -g @qwen-code/qwen-code`) and sign in.",
            Self::OpenCode => "Install OpenCode CLI and run `opencode auth login`.",
        }
    }

    pub fn login_hint(self) -> &'static str {
        match self {
            Self::Codex => "Run `codex login` in Terminal to authenticate.",
            Self::Claude => "Run `claude auth login` in Terminal to authenticate.",
            Self::Gemini => "Run `gemini` in Terminal once to sign in, or set GEMINI_API_KEY.",
            Self::Kimi => "Run `kimi login` in Terminal to authenticate.",
            Self::Qoder => "Run `qodercli login` in Terminal to authenticate.",
            Self::Qwen => "Run `qwen` in Terminal once to sign in, or set DASHSCOPE_API_KEY.",
            Self::OpenCode => "Run `opencode auth login` in Terminal to authenticate.",
        }
    }

    pub fn curated_models(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["default", "gpt-5.4", "gpt-5-codex"],
            Self::Claude => &["default", "claude-sonnet-4-5", "claude-opus-4-5"],
            Self::Gemini => &["default", "gemini-2.5-flash", "gemini-2.5-pro"],
            Self::Kimi => {
                &["default", "kimi-code/k3", "kimi-code/k3.1-pro", "kimi-code/kimi-for-coding"]
            }
            Self::Qoder => &["default", "qwen3-coder-plus", "qwen3.5-plus"],
            Self::Qwen => &["default", "qwen3-coder-plus", "qwen3-coder-flash", "qwen3.5-plus"],
            Self::OpenCode => &["default"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliToolDiscovery {
    pub preset_id: String,
    pub tool: String,
    pub name: String,
    pub base_url: String,
    pub available: bool,
    pub version: Option<String>,
    pub authenticated: bool,
    pub auth_detail: Option<String>,
}

/// Validates an optional CLI model override, blocking flag injection (`-`), whitespace,
/// and control characters. Returns `Ok(None)` for `"default"` / `"auto"`.
pub fn validate_cli_model_name(model: &str) -> Result<Option<String>, ProviderError> {
    let trimmed = model.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_MODEL_NAME_LEN {
        return Err(ProviderError::Fatal("CLI model name must be 1..=128 characters".to_string()));
    }
    if trimmed.starts_with('-') || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ProviderError::Fatal(
            "CLI model name must not start with '-' or contain whitespace/control characters"
                .to_string(),
        ));
    }
    if trimmed.eq_ignore_ascii_case("default") || trimmed.eq_ignore_ascii_case("auto") {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

fn cli_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_var));
    }
    if let Some(home) = home_dir() {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".npm-global").join("bin"));
        dirs.push(home.join(".kimi-code").join("bin"));
        dirs.push(home.join(".opencode").join("bin"));
        dirs.push(home.join(".qoder").join("bin"));
        dirs.push(home.join(".qoder-cn").join("bin"));
        dirs.push(home.join(".qwen").join("bin"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

pub fn resolve_cli_binary(tool: CliTool) -> Option<PathBuf> {
    let dirs = cli_search_dirs();
    for bin in tool.binary_names() {
        for dir in &dirs {
            let candidate = dir.join(bin);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
            #[cfg(target_os = "windows")]
            {
                for ext in ["exe", "cmd"] {
                    let win_cand = dir.join(format!("{bin}.{ext}"));
                    if is_executable_file(&win_cand) {
                        return Some(win_cand);
                    }
                }
            }
        }
    }
    None
}

async fn resolve_cli_binary_async(tool: CliTool) -> Option<PathBuf> {
    tokio::task::spawn_blocking(move || resolve_cli_binary(tool)).await.ok().flatten()
}

async fn non_empty_file_async(path: PathBuf) -> bool {
    tokio::task::spawn_blocking(move || non_empty_file(&path)).await.unwrap_or(false)
}

fn non_empty_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    meta.file_type().is_file() && meta.len() > 0
}

fn has_non_empty_env(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| !v.trim().is_empty())
}

#[cfg(target_os = "windows")]
fn configure_no_window(cmd: &mut Command) {
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}

#[cfg(not(target_os = "windows"))]
fn configure_no_window(_cmd: &mut Command) {}

async fn probe_version(bin: &Path) -> Option<String> {
    let mut cmd = Command::new(bin);
    configure_no_window(&mut cmd);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(CLI_PROBE_TIMEOUT, cmd.output()).await.ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(64).collect())
}

async fn probe_auth(tool: CliTool, bin: Option<&Path>) -> (bool, Option<String>) {
    match tool {
        CliTool::Codex => {
            if let Some(home) = home_dir()
                && non_empty_file_async(home.join(".codex").join("auth.json")).await
            {
                return (true, Some("~/.codex/auth.json".to_string()));
            }
            if has_non_empty_env("OPENAI_API_KEY") {
                return (true, Some("OPENAI_API_KEY".to_string()));
            }
            (false, None)
        }
        CliTool::Claude => {
            if let Some(b) = bin {
                let mut cmd = Command::new(b);
                configure_no_window(&mut cmd);
                cmd.args(["auth", "status", "--json"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                if let Ok(Ok(out)) = tokio::time::timeout(CLI_PROBE_TIMEOUT, cmd.output()).await
                    && out.status.success()
                    && let Ok(val) = serde_json::from_slice::<Value>(&out.stdout)
                {
                    if val.get("loggedIn").and_then(Value::as_bool) == Some(true) {
                        let method = val
                            .get("subscriptionType")
                            .or_else(|| val.get("authMethod"))
                            .and_then(Value::as_str)
                            .unwrap_or("signed in");
                        return (true, Some(method.chars().take(48).collect()));
                    }
                    return (false, None);
                }
            }
            if let Some(home) = home_dir()
                && non_empty_file_async(home.join(".claude").join(".credentials.json")).await
            {
                return (true, Some("~/.claude".to_string()));
            }
            if has_non_empty_env("ANTHROPIC_API_KEY") {
                return (true, Some("ANTHROPIC_API_KEY".to_string()));
            }
            (false, None)
        }
        CliTool::Gemini => {
            if let Some(home) = home_dir() {
                let gem = home.join(".gemini");
                if non_empty_file_async(gem.join("oauth_creds.json")).await {
                    return (true, Some("~/.gemini".to_string()));
                }
                if non_empty_file_async(gem.join("google_accounts.json")).await {
                    return (true, Some("Google account".to_string()));
                }
            }
            if has_non_empty_env("GEMINI_API_KEY") {
                return (true, Some("GEMINI_API_KEY".to_string()));
            }
            if has_non_empty_env("GOOGLE_API_KEY") {
                return (true, Some("GOOGLE_API_KEY".to_string()));
            }
            (false, None)
        }
        CliTool::Kimi => {
            let kimi_home = std::env::var_os("KIMI_CODE_HOME")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty())
                .or_else(|| home_dir().map(|h| h.join(".kimi-code")));
            tokio::task::spawn_blocking(move || probe_kimi_auth_in_dir(kimi_home.as_deref()))
                .await
                .unwrap_or((false, None))
        }
        CliTool::Qoder => {
            let dirs: Vec<PathBuf> =
                home_dir().map(|h| vec![h.join(".qoder"), h.join(".qoder-cn")]).unwrap_or_default();
            tokio::task::spawn_blocking(move || probe_qoder_auth_in_dirs(&dirs))
                .await
                .unwrap_or((false, None))
        }
        CliTool::Qwen => {
            let dir = home_dir().map(|h| h.join(".qwen"));
            tokio::task::spawn_blocking(move || probe_qwen_auth_in_dir(dir.as_deref()))
                .await
                .unwrap_or((false, None))
        }
        CliTool::OpenCode => {
            let data_dir = home_dir().map(|h| h.join(".local").join("share").join("opencode"));
            let cfg_dir = home_dir().map(|h| h.join(".config").join("opencode"));
            tokio::task::spawn_blocking(move || {
                probe_opencode_auth_in_dirs(data_dir.as_deref(), cfg_dir.as_deref())
            })
            .await
            .unwrap_or((false, None))
        }
    }
}

const MAX_AUTH_FILE_BYTES: usize = 256 * 1024;
const MAX_AUTH_DIR_ENTRIES: usize = 64;

fn read_bounded_utf8_file(path: &Path, max_bytes: usize) -> Option<String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, (max_bytes + 1) as u64), &mut buf)
        .ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn json_file_has_nonempty_keys(path: &Path, keys: &[&str]) -> bool {
    let Some(raw) = read_bounded_utf8_file(path, MAX_AUTH_FILE_BYTES) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    keys.iter().any(|k| val.get(*k).and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()))
}

fn strip_toml_inline_comment(s: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_single && !in_double => return s[..idx].trim_end(),
            _ => {}
        }
    }
    s
}

fn strip_jsonc(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    let mut in_str = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            let ch = raw[i..].chars().next().unwrap();
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    // Strip trailing commas before '}' or ']' outside strings.
    let mut cleaned = String::with_capacity(out.len());
    let chars: Vec<char> = out.chars().collect();
    in_str = false;
    escaped = false;
    let mut j = 0;
    while j < chars.len() {
        let ch = chars[j];
        if in_str {
            cleaned.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            j += 1;
            continue;
        }
        if ch == '"' {
            in_str = true;
            cleaned.push(ch);
            j += 1;
            continue;
        }
        if ch == ',' {
            let mut k = j + 1;
            while k < chars.len() && chars[k].is_whitespace() {
                k += 1;
            }
            if k < chars.len() && (chars[k] == '}' || chars[k] == ']') {
                j += 1;
                continue;
            }
        }
        cleaned.push(ch);
        j += 1;
    }
    cleaned
}

fn kimi_config_has_provider_api_key(content: &str) -> bool {
    let mut in_provider = false;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].trim();
            in_provider = section
                .strip_prefix("providers.")
                .is_some_and(|rest| !rest.is_empty() && !rest.contains('.'));
            continue;
        }
        if in_provider
            && let Some((lhs, rhs)) = line.split_once('=')
            && lhs.trim() == "api_key"
        {
            let without_comment = strip_toml_inline_comment(rhs).trim();
            let val = without_comment.trim_matches('"').trim_matches('\'').trim();
            if !val.is_empty() {
                return true;
            }
        }
    }
    false
}

fn probe_kimi_auth_in_dir(kimi_home: Option<&Path>) -> (bool, Option<String>) {
    for env_key in ["KIMI_MODEL_API_KEY", "KIMI_API_KEY"] {
        if has_non_empty_env(env_key) {
            return (true, Some(env_key.to_string()));
        }
    }
    if let Some(kc) = kimi_home {
        if let Ok(entries) = std::fs::read_dir(kc.join("credentials")) {
            for entry in entries.take(MAX_AUTH_DIR_ENTRIES).flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("json")
                    && json_file_has_nonempty_keys(
                        &p,
                        &[
                            "access_token",
                            "accessToken",
                            "refresh_token",
                            "token",
                            "api_key",
                            "apiKey",
                        ],
                    )
                {
                    return (true, Some("~/.kimi-code/credentials".to_string()));
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir(kc.join("oauth")) {
            for entry in entries.take(MAX_AUTH_DIR_ENTRIES).flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with('.') {
                    continue;
                }
                let p = entry.path();
                if let Some(raw) = read_bounded_utf8_file(&p, MAX_AUTH_FILE_BYTES) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() && trimmed != "{}" && trimmed != "null" {
                        return (true, Some("~/.kimi-code/oauth".to_string()));
                    }
                }
            }
        }
        if let Some(raw) = read_bounded_utf8_file(&kc.join("config.toml"), MAX_AUTH_FILE_BYTES)
            && kimi_config_has_provider_api_key(&raw)
        {
            return (true, Some("~/.kimi-code/config.toml".to_string()));
        }
    }
    (false, None)
}

fn probe_qoder_auth_in_dirs(dirs: &[PathBuf]) -> (bool, Option<String>) {
    for env_key in ["QODER_PERSONAL_ACCESS_TOKEN", "QODER_API_KEY", "DASHSCOPE_API_KEY"] {
        if has_non_empty_env(env_key) {
            return (true, Some(env_key.to_string()));
        }
    }
    for dir in dirs {
        for fname in ["auth.json", "credentials.json", "config.json", "session.json"] {
            let p = dir.join(fname);
            if json_file_has_nonempty_keys(
                &p,
                &[
                    "token",
                    "accessToken",
                    "access_token",
                    "personalAccessToken",
                    "apiKey",
                    "api_key",
                ],
            ) {
                let folder = dir.file_name().and_then(|n| n.to_str()).unwrap_or(".qoder");
                return (true, Some(format!("~/{folder}/{fname}")));
            }
        }
    }
    (false, None)
}

fn probe_qwen_auth_in_dir(dir: Option<&Path>) -> (bool, Option<String>) {
    for env_key in ["DASHSCOPE_API_KEY", "QWEN_API_KEY", "OPENAI_API_KEY"] {
        if has_non_empty_env(env_key) {
            return (true, Some(env_key.to_string()));
        }
    }
    if let Some(d) = dir {
        if json_file_has_nonempty_keys(
            &d.join("oauth_creds.json"),
            &["access_token", "refresh_token"],
        ) {
            return (true, Some("~/.qwen/oauth_creds.json".to_string()));
        }
        if json_file_has_nonempty_keys(&d.join("settings.json"), &["apiKey", "api_key", "token"]) {
            return (true, Some("~/.qwen/settings.json".to_string()));
        }
    }
    (false, None)
}

fn probe_opencode_auth_in_dirs(
    data_dir: Option<&Path>,
    cfg_dir: Option<&Path>,
) -> (bool, Option<String>) {
    for env_key in [
        "OPENCODE_API_KEY",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GEMINI_API_KEY",
        "DEEPSEEK_API_KEY",
    ] {
        if has_non_empty_env(env_key) {
            return (true, Some(env_key.to_string()));
        }
    }
    if let Some(dir) = data_dir
        && let Some(raw) = read_bounded_utf8_file(&dir.join("auth.json"), MAX_AUTH_FILE_BYTES)
        && let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw)
    {
        const CRED_KEYS: &[&str] = &[
            "key",
            "apiKey",
            "api_key",
            "access",
            "refresh",
            "token",
            "accessToken",
            "access_token",
        ];
        let has_entry = map.values().any(|v| match v {
            Value::Object(inner) => CRED_KEYS.iter().any(|k| {
                inner.get(*k).and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty())
            }),
            Value::String(s) => !s.trim().is_empty(),
            _ => false,
        });
        if has_entry {
            return (true, Some("~/.local/share/opencode/auth.json".to_string()));
        }
    }
    if let Some(dir) = cfg_dir {
        for fname in ["opencode.json", "opencode.jsonc"] {
            if let Some(raw) = read_bounded_utf8_file(&dir.join(fname), MAX_AUTH_FILE_BYTES)
                && let Ok(val) = serde_json::from_str::<Value>(&strip_jsonc(&raw))
                && let Some(provs) = val.get("provider").and_then(Value::as_object)
            {
                let has_key = provs.values().any(|p| {
                    p.pointer("/options/apiKey")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.trim().is_empty())
                });
                if has_key {
                    return (true, Some(format!("~/.config/opencode/{fname}")));
                }
            }
        }
    }
    (false, None)
}

async fn discover_single_cli(tool: CliTool) -> CliToolDiscovery {
    let bin = resolve_cli_binary_async(tool).await;
    let version = match bin.as_deref() {
        Some(b) => probe_version(b).await,
        None => None,
    };
    let available = bin.is_some() && version.is_some();
    let (authenticated, auth_detail) =
        if available { probe_auth(tool, bin.as_deref()).await } else { (false, None) };
    CliToolDiscovery {
        preset_id: tool.preset_id().to_string(),
        tool: tool.as_str().to_string(),
        name: tool.display_name().to_string(),
        base_url: tool.uri().to_string(),
        available,
        version,
        authenticated,
        auth_detail,
    }
}

pub async fn discover_local_clis() -> Vec<CliToolDiscovery> {
    futures_util::future::join_all(CliTool::ALL.into_iter().map(discover_single_cli)).await
}

pub async fn probe_cli_provider(cfg: &ProviderConfig) -> ProbeResult {
    let start = Instant::now();
    let tool = match CliTool::parse_uri(cfg.effective_base_url()) {
        Ok(t) => t,
        Err(e) => {
            return ProbeResult {
                ok: false,
                status: ProbeStatus::Failed,
                stage: ProbeStage::Endpoint,
                http_status: None,
                latency_ms: 0,
                models: Vec::new(),
                model_descriptors: Vec::new(),
                error: Some(e.to_string()),
                hint: Some(
                    "Use cli://codex, cli://claude, cli://gemini, cli://kimi, cli://qoder, cli://qwen, or cli://opencode."
                        .to_string(),
                ),
            };
        }
    };
    if let Err(e) = validate_cli_model_name(&cfg.model) {
        return ProbeResult {
            ok: false,
            status: ProbeStatus::Failed,
            stage: ProbeStage::Endpoint,
            http_status: None,
            latency_ms: 0,
            models: Vec::new(),
            model_descriptors: Vec::new(),
            error: Some(e.to_string()),
            hint: Some("Use `default` or a valid model ID without spaces.".to_string()),
        };
    }
    let disc = discover_single_cli(tool).await;
    let latency_ms = start.elapsed().as_millis() as u64;
    if !disc.available {
        return ProbeResult {
            ok: false,
            status: ProbeStatus::Failed,
            stage: ProbeStage::Endpoint,
            http_status: None,
            latency_ms,
            models: Vec::new(),
            model_descriptors: Vec::new(),
            error: Some(format!("{} not found", tool.display_name())),
            hint: Some(tool.install_hint().to_string()),
        };
    }
    if !disc.authenticated {
        return ProbeResult {
            ok: false,
            status: ProbeStatus::AuthRequired,
            stage: ProbeStage::Endpoint,
            http_status: None,
            latency_ms,
            models: Vec::new(),
            model_descriptors: Vec::new(),
            error: Some(format!("{} requires sign-in", tool.display_name())),
            hint: Some(tool.login_hint().to_string()),
        };
    }
    let models: Vec<String> = tool.curated_models().iter().map(|s| (*s).to_string()).collect();
    let model_descriptors = models.iter().map(|m| classify_model(m)).collect();
    ProbeResult {
        ok: true,
        status: ProbeStatus::Ok,
        stage: ProbeStage::Endpoint,
        http_status: None,
        latency_ms,
        models,
        model_descriptors,
        error: None,
        hint: disc.auth_detail,
    }
}

/// Private RAII sandbox directory (`0o700`) holding ephemeral `0o600` screenshot JPEGs.
/// Unconditionally removes all written files and the directory on `Drop`.
struct TempCliSandbox {
    dir: PathBuf,
    files: Vec<PathBuf>,
}

impl TempCliSandbox {
    fn create() -> Result<Self, ProviderError> {
        let base = std::env::temp_dir();
        for _ in 0..4 {
            let nonce = RandomState::new().hash_one((
                std::process::id(),
                SANDBOX_COUNTER.fetch_add(1, Ordering::Relaxed),
                SystemTime::now(),
            ));
            let dir = base.join(format!("matedive-cli-{}-{nonce:016x}", std::process::id()));
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => return Ok(Self { dir, files: Vec::new() }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(ProviderError::Fatal(format!(
                        "failed to create CLI temp directory: {e}"
                    )));
                }
            }
        }
        Err(ProviderError::Fatal("failed to allocate unique CLI temp directory".to_string()))
    }

    fn dir(&self) -> &Path {
        &self.dir
    }

    fn write_jpeg(&mut self, idx: usize, bytes: &[u8]) -> Result<PathBuf, ProviderError> {
        let name = format!("frame-{idx}.jpg");
        let path = self.dir.join(&name);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut f = opts
            .open(&path)
            .map_err(|e| ProviderError::Fatal(format!("failed to create CLI temp image: {e}")))?;
        f.write_all(bytes)
            .map_err(|e| ProviderError::Fatal(format!("failed to write CLI temp image: {e}")))?;
        let _ = f.flush();
        self.files.push(path.clone());
        Ok(path)
    }
}

impl Drop for TempCliSandbox {
    fn drop(&mut self) {
        for f in &self.files {
            let _ = std::fs::remove_file(f);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn format_cli_prompt(req: &StreamRequest, image_hints: &[String]) -> String {
    let mut parts = Vec::new();
    for msg in &req.messages {
        let header = match msg.role {
            Role::System => "[SYSTEM]",
            Role::User => "[USER]",
            Role::Assistant => "[ASSISTANT]",
        };
        parts.push(format!("{header}\n{}", msg.content));
    }
    if !image_hints.is_empty() {
        parts.push(format!("[ATTACHED_SCREENSHOTS]\n{}", image_hints.join("\n")));
    }
    parts.push(PURE_VLM_FOOTER.to_string());
    parts.join("\n\n")
}

fn build_claude_stream_json_stdin(prompt: &str, req: &StreamRequest) -> String {
    let mut content = vec![json!({ "type": "text", "text": prompt })];
    for img in &req.images {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&img.jpeg);
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": "image/jpeg",
                "data": b64
            }
        }));
    }
    let msg = json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": content
        }
    });
    format!("{msg}\n")
}

fn sanitize_cli_prompt_arg(raw: &str) -> String {
    if raw.starts_with('-') { format!(" {raw}") } else { raw.to_string() }
}

fn build_cli_args(
    tool: CliTool,
    model: Option<&str>,
    tuning: TuningProfile,
    image_paths: &[PathBuf],
    prompt_arg: Option<&str>,
) -> Vec<String> {
    match tool {
        CliTool::Codex => {
            let effort = match tuning {
                TuningProfile::Fast | TuningProfile::Balanced => "low",
                TuningProfile::Detailed => "medium",
            };
            let mut args = vec![
                "exec".to_string(),
                "--ephemeral".to_string(),
                "--skip-git-repo-check".to_string(),
                "--sandbox".to_string(),
                "read-only".to_string(),
                "--json".to_string(),
                "-c".to_string(),
                format!("model_reasoning_effort=\"{effort}\""),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            for p in image_paths {
                args.push("-i".to_string());
                args.push(p.to_string_lossy().into_owned());
            }
            args.push("-".to_string());
            args
        }
        CliTool::Claude => {
            let mut args = vec![
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--include-partial-messages".to_string(),
                "--verbose".to_string(),
                "--tools".to_string(),
                String::new(),
                "--strict-mcp-config".to_string(),
                "--mcp-config".to_string(),
                r#"{"mcpServers":{}}"#.to_string(),
                "--permission-mode".to_string(),
                "plan".to_string(),
                "--no-session-persistence".to_string(),
            ];
            if !image_paths.is_empty() {
                args.push("--input-format".to_string());
                args.push("stream-json".to_string());
            }
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args
        }
        CliTool::Gemini => {
            let mut args = vec![
                "-p".to_string(),
                String::new(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--approval-mode".to_string(),
                "plan".to_string(),
                "--skip-trust".to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args
        }
        // Never pass `-y`, `--yolo`, or `--auto` — MateDive runs CLIs in an empty 0o700 sandbox.
        // Kimi 2.4+ rejects combining `-p` with `--plan` and requires `-p` for `stream-json`.
        CliTool::Kimi => {
            let safe_prompt = sanitize_cli_prompt_arg(prompt_arg.unwrap_or(""));
            let mut args = vec![
                "-p".to_string(),
                safe_prompt,
                "--output-format".to_string(),
                "stream-json".to_string(),
            ];
            if let Some(m) = model {
                args.push("-m".to_string());
                args.push(m.to_string());
            }
            args
        }
        CliTool::Qoder => {
            let safe_prompt = sanitize_cli_prompt_arg(prompt_arg.unwrap_or(""));
            let mut args = vec![
                "-p".to_string(),
                safe_prompt,
                "-f".to_string(),
                "stream-json".to_string(),
                "--permission-mode".to_string(),
                "plan".to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args
        }
        CliTool::Qwen => {
            let safe_prompt = sanitize_cli_prompt_arg(prompt_arg.unwrap_or(""));
            let mut args = vec![
                "-p".to_string(),
                safe_prompt,
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--approval-mode".to_string(),
                "plan".to_string(),
            ];
            if let Some(m) = model {
                args.push("-m".to_string());
                args.push(m.to_string());
            }
            args
        }
        CliTool::OpenCode => {
            let mut args = vec![
                "run".to_string(),
                "--format".to_string(),
                "json".to_string(),
                "--agent".to_string(),
                "plan".to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            for p in image_paths {
                args.push("-f".to_string());
                args.push(p.to_string_lossy().into_owned());
            }
            // Prefer stdin at runtime (`prompt_arg == None`). If a caller supplies a positional
            // prompt explicitly, guard it behind `--` to prevent option injection.
            if let Some(prompt) = prompt_arg {
                args.push("--".to_string());
                args.push(prompt.to_string());
            }
            args
        }
    }
}

#[derive(Debug, Default)]
struct CliParseState {
    saw_delta: bool,
    saw_assistant: bool,
    saw_terminal: bool,
    finished: bool,
}

fn parse_codex_jsonl_line(
    line: &str,
    state: &mut CliParseState,
) -> Result<Vec<StreamChunk>, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "item.completed" => {
            if let Some(item) = v.get("item")
                && item.get("type").and_then(Value::as_str) == Some("agent_message")
                && let Some(text) = item.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                state.saw_assistant = true;
                out.push(StreamChunk::Plain(text.to_string()));
            }
            // Note: `item.completed` with `item.type == "error"` carries non-fatal config
            // deprecation warnings in codex-cli and must not abort the turn.
        }
        "turn.completed" => {
            state.saw_terminal = true;
            state.finished = true;
            out.push(StreamChunk::Done { truncated: false });
        }
        "turn.failed" => {
            let msg = v
                .get("error")
                .and_then(|e| e.get("message").or(Some(e)))
                .and_then(Value::as_str)
                .unwrap_or("Codex turn failed");
            let safe: String = dive_safety::redact(msg, &[]).chars().take(240).collect();
            return Err(ProviderError::Fatal(safe));
        }
        "error" => {
            let msg = v.get("message").and_then(Value::as_str).unwrap_or("Codex error");
            let safe: String = dive_safety::redact(msg, &[]).chars().take(240).collect();
            return Err(ProviderError::Fatal(safe));
        }
        _ => {}
    }
    Ok(out)
}

fn parse_claude_jsonl_line(
    line: &str,
    state: &mut CliParseState,
) -> Result<Vec<StreamChunk>, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "stream_event" => {
            if let Some(ev) = v.get("event")
                && ev.get("type").and_then(Value::as_str) == Some("content_block_delta")
                && let Some(delta) = ev.get("delta")
                && delta.get("type").and_then(Value::as_str) == Some("text_delta")
                && let Some(text) = delta.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                state.saw_delta = true;
                out.push(StreamChunk::Plain(text.to_string()));
            }
        }
        "assistant" if !state.saw_delta => {
            if let Some(blocks) =
                v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array)
            {
                for b in blocks {
                    if b.get("type").and_then(Value::as_str) == Some("text")
                        && let Some(text) = b.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        state.saw_assistant = true;
                        out.push(StreamChunk::Plain(text.to_string()));
                    }
                }
            }
        }
        "result" => {
            if v.get("is_error").and_then(Value::as_bool) == Some(true) {
                let msg = v.get("result").and_then(Value::as_str).unwrap_or("Claude CLI error");
                let safe: String = dive_safety::redact(msg, &[]).chars().take(240).collect();
                return Err(ProviderError::Fatal(safe));
            }
            if !state.saw_delta
                && !state.saw_assistant
                && let Some(text) = v.get("result").and_then(Value::as_str)
                && !text.is_empty()
            {
                out.push(StreamChunk::Plain(text.to_string()));
            }
            state.saw_terminal = true;
            state.finished = true;
            out.push(StreamChunk::Done { truncated: false });
        }
        _ => {}
    }
    Ok(out)
}

fn parse_gemini_jsonl_line(
    line: &str,
    state: &mut CliParseState,
) -> Result<Vec<StreamChunk>, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "message" => {
            if v.get("role").and_then(Value::as_str) == Some("assistant")
                && let Some(text) = v.get("content").and_then(Value::as_str)
                && !text.is_empty()
            {
                let is_delta = v.get("delta").and_then(Value::as_bool).unwrap_or(false);
                if is_delta || !state.saw_delta {
                    if is_delta {
                        state.saw_delta = true;
                    } else {
                        state.saw_assistant = true;
                    }
                    out.push(StreamChunk::Plain(text.to_string()));
                }
            }
        }
        "result" => {
            if v.get("status").and_then(Value::as_str) == Some("error") {
                let msg = v
                    .get("error")
                    .and_then(|e| e.get("message").or(Some(e)))
                    .and_then(Value::as_str)
                    .unwrap_or("Gemini CLI error");
                let safe: String = dive_safety::redact(msg, &[]).chars().take(240).collect();
                return Err(ProviderError::Fatal(safe));
            }
            state.saw_terminal = true;
            state.finished = true;
            out.push(StreamChunk::Done { truncated: false });
        }
        "error" => {
            let msg = v
                .get("message")
                .or_else(|| v.get("error").and_then(|e| e.get("message")))
                .and_then(Value::as_str)
                .unwrap_or("Gemini CLI error");
            let safe: String = dive_safety::redact(msg, &[]).chars().take(240).collect();
            return Err(ProviderError::Fatal(safe));
        }
        _ => {}
    }
    Ok(out)
}

fn first_nonempty_str<'a>(candidates: &[Option<&'a Value>]) -> Option<&'a str> {
    candidates.iter().find_map(|opt| opt.and_then(Value::as_str).filter(|s| !s.trim().is_empty()))
}

fn parse_generic_stream_json_line(
    tool: CliTool,
    line: &str,
    state: &mut CliParseState,
) -> Result<Vec<StreamChunk>, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let ev_type = v.get("type").and_then(Value::as_str).unwrap_or("");
    let top_role = v.get("role").and_then(Value::as_str).unwrap_or("");
    match ev_type {
        "stream_event" => {
            if let Some(ev) = v.get("event")
                && ev.get("type").and_then(Value::as_str) == Some("content_block_delta")
                && let Some(delta) = ev.get("delta")
                && delta.get("type").and_then(Value::as_str) == Some("text_delta")
                && let Some(text) = delta.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                state.saw_delta = true;
                out.push(StreamChunk::Plain(text.to_string()));
            }
        }
        "assistant" if !state.saw_delta => {
            if let Some(blocks) =
                v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array)
            {
                for b in blocks {
                    if b.get("type").and_then(Value::as_str) == Some("text")
                        && let Some(text) = b.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        state.saw_assistant = true;
                        out.push(StreamChunk::Plain(text.to_string()));
                    }
                }
            }
        }
        "message" => {
            let role = v
                .pointer("/message/role")
                .or_else(|| v.get("role"))
                .and_then(Value::as_str)
                .unwrap_or("assistant");
            if role != "user" {
                if let Some(arr) = v.pointer("/message/content").and_then(Value::as_array) {
                    if !state.saw_delta {
                        for part in arr {
                            if part.get("type").and_then(Value::as_str) == Some("text")
                                && let Some(text) = part.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                state.saw_assistant = true;
                                out.push(StreamChunk::Plain(text.to_string()));
                            }
                        }
                    }
                } else if let Some(text) = v
                    .get("content")
                    .or_else(|| v.get("delta").and_then(|d| d.get("text")))
                    .or_else(|| v.get("text"))
                    .and_then(Value::as_str)
                    && !text.is_empty()
                {
                    let is_delta = v.get("delta").and_then(Value::as_bool).unwrap_or(false)
                        || v.get("delta")
                            .and_then(|d| d.get("text"))
                            .and_then(Value::as_str)
                            .is_some();
                    if is_delta || !state.saw_delta {
                        if is_delta {
                            state.saw_delta = true;
                        } else {
                            state.saw_assistant = true;
                        }
                        out.push(StreamChunk::Plain(text.to_string()));
                    }
                }
            }
        }
        // OpenCode `--format json` emits `{"type":"text","part":{"text":"..."}}` and `step_finish`.
        "text" => {
            if let Some(text) =
                v.pointer("/part/text").or_else(|| v.get("text")).and_then(Value::as_str)
                && !text.is_empty()
            {
                state.saw_delta = true;
                out.push(StreamChunk::Plain(text.to_string()));
            }
        }
        "step_finish" => match v.pointer("/part/reason").and_then(Value::as_str) {
            Some("stop") => {
                state.saw_terminal = true;
                state.finished = true;
                out.push(StreamChunk::Done { truncated: false });
            }
            Some("length") => {
                state.saw_terminal = true;
                state.finished = true;
                out.push(StreamChunk::Done { truncated: true });
            }
            _ => {}
        },
        "result" => {
            let status = v.get("status").and_then(Value::as_str);
            let is_err = v.get("is_error").and_then(Value::as_bool) == Some(true)
                || matches!(status, Some("error" | "failed" | "cancelled"));
            if is_err {
                let msg = first_nonempty_str(&[
                    v.pointer("/error/data/message"),
                    v.pointer("/error/message"),
                    v.get("result"),
                    v.get("message"),
                    v.get("error"),
                ])
                .unwrap_or("CLI error");
                let safe: String = dive_safety::redact(msg, &[]).chars().take(240).collect();
                return Err(ProviderError::Fatal(format!("{}: {safe}", tool.display_name())));
            }
            if !state.saw_delta
                && !state.saw_assistant
                && let Some(text) = v.get("result").and_then(Value::as_str)
                && !text.is_empty()
            {
                out.push(StreamChunk::Plain(text.to_string()));
            }
            state.saw_terminal = true;
            state.finished = true;
            out.push(StreamChunk::Done { truncated: false });
        }
        "error" | "turn.failed" => {
            let msg = first_nonempty_str(&[
                v.pointer("/error/data/message"),
                v.pointer("/error/message"),
                v.get("message"),
                v.get("result"),
                v.get("error"),
            ])
            .unwrap_or("CLI error");
            let safe: String = dive_safety::redact(msg, &[]).chars().take(240).collect();
            return Err(ProviderError::Fatal(format!("{}: {safe}", tool.display_name())));
        }
        _ if top_role == "assistant" => {
            if let Some(text) = v.get("content").and_then(Value::as_str)
                && !text.is_empty()
            {
                state.saw_delta = true;
                out.push(StreamChunk::Plain(text.to_string()));
            } else if let Some(arr) = v.get("content").and_then(Value::as_array) {
                for part in arr {
                    if let Some(text) = part.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        state.saw_delta = true;
                        out.push(StreamChunk::Plain(text.to_string()));
                    }
                }
            }
        }
        _ => {}
    }
    Ok(out)
}

fn parse_tool_jsonl_line(
    tool: CliTool,
    line: &str,
    state: &mut CliParseState,
) -> Result<Vec<StreamChunk>, ProviderError> {
    match tool {
        CliTool::Codex => parse_codex_jsonl_line(line, state),
        CliTool::Claude => parse_claude_jsonl_line(line, state),
        CliTool::Gemini => parse_gemini_jsonl_line(line, state),
        CliTool::Kimi | CliTool::Qoder | CliTool::Qwen | CliTool::OpenCode => {
            parse_generic_stream_json_line(tool, line, state)
        }
    }
}

fn is_bare_config_key(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[derive(Debug, Clone)]
struct CodexLockdown {
    disable_flags: Vec<String>,
    mcp_overrides: Vec<String>,
    disabled_mcp_names: HashSet<String>,
    has_required_disabled: bool,
    fetched_at: Instant,
}

impl CodexLockdown {
    fn app_server_args(&self) -> Vec<String> {
        let mut args = vec!["app-server".to_string()];
        args.extend(self.disable_flags.iter().cloned());
        args.push("-c".to_string());
        args.push(r#"web_search="disabled""#.to_string());
        args.extend(self.mcp_overrides.iter().cloned());
        args
    }

    fn exec_lockdown_args(&self) -> Vec<String> {
        let mut args = self.disable_flags.clone();
        args.push("-c".to_string());
        args.push(r#"web_search="disabled""#.to_string());
        args.extend(self.mcp_overrides.iter().cloned());
        args
    }
}

fn parse_codex_feature_names(stdout: &str) -> HashSet<String> {
    stdout
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|tok| !tok.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn build_codex_disable_flags(available: &HashSet<String>) -> (Vec<String>, bool) {
    let required_ok = CODEX_REQUIRED_DISABLED.iter().all(|f| available.contains(*f));
    let mut flags = Vec::new();
    for feat in CODEX_DISABLE_FEATURES {
        if available.contains(*feat) {
            flags.push("--disable".to_string());
            flags.push((*feat).to_string());
        }
    }
    (flags, required_ok)
}

fn build_codex_mcp_overrides(json_stdout: &str) -> Result<(Vec<String>, HashSet<String>), String> {
    let val: Value = serde_json::from_str(json_stdout)
        .map_err(|_| "could not parse Codex MCP server list JSON".to_string())?;
    let arr =
        val.as_array().ok_or_else(|| "Codex MCP server list was not a JSON array".to_string())?;
    let mut overrides = Vec::new();
    let mut names = HashSet::new();
    for item in arr {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Codex MCP list contained an unnamed server entry".to_string())?;
        if !is_bare_config_key(name) {
            return Err(format!(
                "cannot disable Codex MCP server {name:?} (unsupported characters in server name)"
            ));
        }
        overrides.push("-c".to_string());
        overrides.push(format!("mcp_servers.{name}.enabled=false"));
        names.insert(name.to_string());
    }
    Ok((overrides, names))
}

async fn run_codex_query(bin: &Path, args: &[String]) -> Option<std::process::Output> {
    let mut cmd = Command::new(bin);
    configure_no_window(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(CODEX_DISCOVERY_TIMEOUT, cmd.output()).await.ok().and_then(Result::ok)
}

fn codex_lockdown_cache() -> &'static parking_lot::Mutex<HashMap<PathBuf, CodexLockdown>> {
    static CACHE: OnceLock<parking_lot::Mutex<HashMap<PathBuf, CodexLockdown>>> = OnceLock::new();
    CACHE.get_or_init(|| parking_lot::Mutex::new(HashMap::new()))
}

async fn discover_codex_lockdown_strict_mcp(bin: &Path) -> Result<CodexLockdown, ProviderError> {
    if let Some(cached) = codex_lockdown_cache().lock().get(bin).cloned()
        && cached.fetched_at.elapsed() < CODEX_LOCKDOWN_TTL
        && cached.has_required_disabled
    {
        return Ok(cached);
    }
    let feat_out = run_codex_query(bin, &["features".to_string(), "list".to_string()]).await;
    let available = feat_out
        .filter(|o| o.status.success())
        .map(|o| parse_codex_feature_names(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    let (disable_flags, has_required_disabled) = build_codex_disable_flags(&available);
    if !has_required_disabled {
        return Err(ProviderError::Fatal(
            "Codex CLI cannot disable shell_tool; refusing to run fail-closed".to_string(),
        ));
    }
    let mut mcp_args = disable_flags.clone();
    mcp_args.extend(["mcp".to_string(), "list".to_string(), "--json".to_string()]);
    let out = run_codex_query(bin, &mcp_args).await.ok_or_else(|| {
        ProviderError::Fatal("could not list Codex MCP servers to verify lockdown".to_string())
    })?;
    if !out.status.success() {
        return Err(ProviderError::Fatal(
            "could not list Codex MCP servers to verify lockdown".to_string(),
        ));
    }
    let (mcp_overrides, disabled_mcp_names) =
        build_codex_mcp_overrides(&String::from_utf8_lossy(&out.stdout))
            .map_err(ProviderError::Fatal)?;
    let updated = CodexLockdown {
        disable_flags,
        mcp_overrides,
        disabled_mcp_names,
        has_required_disabled: true,
        fetched_at: Instant::now(),
    };
    codex_lockdown_cache().lock().insert(bin.to_path_buf(), updated.clone());
    Ok(updated)
}

enum AppServerErr {
    /// Spawn/handshake unsupported on this CLI build -> safe to fall back to locked-down `codex exec`.
    Unavailable,
    /// Fail-closed policy/auth/tool violation -> NEVER fall back.
    Fatal(ProviderError),
}

#[derive(Debug, PartialEq, Eq)]
enum AppServerAction {
    Ignore,
    Emit(Vec<StreamChunk>),
    DenyAndFail { reply_id: Value, is_approval: bool, error: String },
    Unauthorized(String),
    Fail(String),
}

fn mcp_server_has_tools(val: Option<&Value>) -> bool {
    match val {
        None | Some(Value::Null) => false,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
        Some(_) => true,
    }
}

fn parse_codex_app_server_message(msg: &Value) -> AppServerAction {
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").unwrap_or(&Value::Null);
    if let Some(id) = msg.get("id")
        && !method.is_empty()
    {
        let is_approval = matches!(
            method,
            "execCommandApproval"
                | "applyPatchApproval"
                | "item/commandExecution/requestApproval"
                | "item/fileChange/requestApproval"
        );
        return AppServerAction::DenyAndFail {
            reply_id: id.clone(),
            is_approval,
            error: format!(
                "Codex requested unauthorized operation `{method}`; stopped fail-closed"
            ),
        };
    }
    match method {
        "item/started" => {
            let kind = params
                .get("item")
                .and_then(|i| i.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !CODEX_ALLOWED_ITEMS.contains(&kind) {
                return AppServerAction::Unauthorized(format!(
                    "Codex started unauthorized item `{kind}`; stopped fail-closed"
                ));
            }
            AppServerAction::Ignore
        }
        "item/agentMessage/delta" => {
            if let Some(delta) = params.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
            {
                return AppServerAction::Emit(vec![StreamChunk::Plain(delta.to_string())]);
            }
            AppServerAction::Ignore
        }
        "error" => {
            if params.get("willRetry").and_then(Value::as_bool) == Some(true) {
                return AppServerAction::Ignore;
            }
            let raw = params
                .get("error")
                .and_then(|e| e.get("message").or(Some(e)))
                .and_then(Value::as_str)
                .unwrap_or("Codex app-server error");
            let safe: String = dive_safety::redact(raw, &[]).chars().take(240).collect();
            AppServerAction::Fail(safe)
        }
        "turn/completed" => {
            let turn = params.get("turn").unwrap_or(&Value::Null);
            let status = turn.get("status").and_then(Value::as_str).unwrap_or("");
            if status == "failed" {
                let raw = turn
                    .get("error")
                    .and_then(|e| e.get("message").or(Some(e)))
                    .and_then(Value::as_str)
                    .unwrap_or("Codex turn failed");
                let safe: String = dive_safety::redact(raw, &[]).chars().take(240).collect();
                return AppServerAction::Fail(safe);
            }
            if matches!(status, "interrupted" | "cancelled") {
                return AppServerAction::Fail(format!("Codex turn {status}"));
            }
            AppServerAction::Emit(vec![StreamChunk::Done { truncated: false }])
        }
        _ => AppServerAction::Ignore,
    }
}

fn is_codex_idle_expired(
    closed: bool,
    active_threads: usize,
    elapsed: Duration,
    ttl: Duration,
) -> bool {
    !closed && active_threads == 0 && elapsed >= ttl
}

struct CodexAppServerClient {
    stdin: Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>,
    child: Arc<tokio::sync::Mutex<Child>>,
    pending: Arc<parking_lot::Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    threads: Arc<parking_lot::Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>>,
    next_id: AtomicU64,
    closed: Arc<AtomicBool>,
    last_used: parking_lot::Mutex<Instant>,
    sandbox: TempCliSandbox,
    stderr_tail: Arc<parking_lot::Mutex<String>>,
    _reader_task: tokio::task::JoinHandle<()>,
    _stderr_task: tokio::task::JoinHandle<()>,
}

impl CodexAppServerClient {
    fn touch_used(&self) {
        *self.last_used.lock() = Instant::now();
    }

    fn is_idle_expired(&self, now: Instant, ttl: Duration) -> bool {
        let elapsed = now.saturating_duration_since(*self.last_used.lock());
        is_codex_idle_expired(
            self.closed.load(Ordering::SeqCst),
            self.threads.lock().len(),
            elapsed,
            ttl,
        )
    }
    async fn send_json(&self, msg: &Value) -> Result<(), ProviderError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(ProviderError::Transient("Codex app-server is closed".to_string()));
        }
        let mut line = serde_json::to_string(msg)
            .map_err(|e| ProviderError::Fatal(format!("JSON encode failed: {e}")))?;
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        if let Err(e) = stdin.write_all(line.as_bytes()).await {
            self.closed.store(true, Ordering::SeqCst);
            return Err(ProviderError::Transient(format!("Codex app-server write failed: {e}")));
        }
        if let Err(e) = stdin.flush().await {
            self.closed.store(true, Ordering::SeqCst);
            return Err(ProviderError::Transient(format!("Codex app-server flush failed: {e}")));
        }
        Ok(())
    }

    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ProviderError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(ProviderError::Transient("Codex app-server is closed".to_string()));
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id, tx);
        let msg = json!({ "id": id, "method": method, "params": params });
        if let Err(e) = self.send_json(&msg).await {
            self.pending.lock().remove(&id);
            return Err(e);
        }
        let resp = match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => {
                self.pending.lock().remove(&id);
                let tail = self.stderr_tail.lock().clone();
                let extra = if tail.is_empty() {
                    String::new()
                } else {
                    format!(
                        ": {}",
                        dive_safety::redact(tail.trim(), &[]).chars().take(180).collect::<String>()
                    )
                };
                return Err(ProviderError::Transient(format!("Codex app-server stopped{extra}")));
            }
            Err(_) => {
                self.pending.lock().remove(&id);
                return Err(ProviderError::Transient(format!(
                    "Codex app-server timed out on `{method}`"
                )));
            }
        };
        if let Some(err) = resp.get("error") {
            let raw =
                err.get("message").and_then(Value::as_str).unwrap_or("Codex app-server RPC error");
            let safe: String = dive_safety::redact(raw, &[]).chars().take(240).collect();
            return Err(ProviderError::Fatal(format!("Codex {method} failed: {safe}")));
        }
        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn reply_deny(&self, id: Value, is_approval: bool) {
        let body = if is_approval {
            json!({ "id": id, "result": { "decision": "cancel" } })
        } else {
            json!({ "id": id, "error": { "code": -32601, "message": "not supported by MateDive" } })
        };
        let _ = self.send_json(&body).await;
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pending.lock().clear();
        self.threads.lock().clear();
        let mut child = self.child.lock().await;
        let _ = child.kill().await;
        let _ = child.wait().await;
    }

    async fn start(
        bin: &Path,
        lockdown: &CodexLockdown,
        start_gen: u64,
        model_override: Option<&str>,
    ) -> Result<Arc<Self>, AppServerErr> {
        if CODEX_GENERATION.load(Ordering::SeqCst) != start_gen {
            return Err(AppServerErr::Unavailable);
        }
        let sandbox = TempCliSandbox::create().map_err(|_| AppServerErr::Unavailable)?;
        let args = lockdown.app_server_args();
        let mut cmd = Command::new(bin);
        configure_no_window(&mut cmd);
        cmd.args(&args)
            .current_dir(sandbox.dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|_| AppServerErr::Unavailable)?;
        let stdin = child.stdin.take().ok_or(AppServerErr::Unavailable)?;
        let stdout = child.stdout.take().ok_or(AppServerErr::Unavailable)?;
        let stderr = child.stderr.take();

        let stdin_arc = Arc::new(tokio::sync::Mutex::new(stdin));
        let child_arc = Arc::new(tokio::sync::Mutex::new(child));
        let pending: Arc<parking_lot::Mutex<HashMap<u64, oneshot::Sender<Value>>>> =
            Arc::new(parking_lot::Mutex::new(HashMap::new()));
        let threads: Arc<parking_lot::Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>> =
            Arc::new(parking_lot::Mutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let stderr_tail = Arc::new(parking_lot::Mutex::new(String::new()));

        let err_tail_clone = stderr_tail.clone();
        let stderr_task = tokio::spawn(async move {
            let Some(mut err) = stderr else { return };
            let mut buf = [0u8; 1024];
            while let Ok(n) = err.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let text = String::from_utf8_lossy(&buf[..n]);
                let mut t = err_tail_clone.lock();
                t.push_str(&text);
                if t.len() > 1024 {
                    let keep = t.len() - 1024;
                    let start = t.ceil_char_boundary(keep);
                    t.drain(0..start);
                }
            }
        });

        let pending_r = pending.clone();
        let threads_r = threads.clone();
        let closed_r = closed.clone();
        let stdin_r = stdin_arc.clone();
        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            while let Ok(Some(line)) = read_bounded_line(&mut reader, MAX_STDOUT_LINE_BYTES).await {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    let tid =
                        msg.get("params").and_then(|p| p.get("threadId")).and_then(Value::as_str);
                    if let Some(tid) = tid
                        && let Some(tx) = threads_r.lock().get(tid).cloned()
                    {
                        let _ = tx.send(msg);
                    } else if let Some(id) = msg.get("id") {
                        let _ = method;
                        let body = json!({
                            "id": id,
                            "error": { "code": -32601, "message": "not supported by MateDive" }
                        });
                        if let Ok(mut s) = serde_json::to_string(&body) {
                            s.push('\n');
                            let mut g = stdin_r.lock().await;
                            let _ = g.write_all(s.as_bytes()).await;
                            let _ = g.flush().await;
                        }
                    }
                } else if let Some(id) = msg.get("id").and_then(Value::as_u64)
                    && let Some(tx) = pending_r.lock().remove(&id)
                {
                    let _ = tx.send(msg);
                }
            }
            closed_r.store(true, Ordering::SeqCst);
            pending_r.lock().clear();
            threads_r.lock().clear();
        });

        let client = Arc::new(Self {
            stdin: stdin_arc,
            child: child_arc,
            pending,
            threads,
            next_id: AtomicU64::new(0),
            closed,
            last_used: parking_lot::Mutex::new(Instant::now()),
            sandbox,
            stderr_tail,
            _reader_task: reader_task,
            _stderr_task: stderr_task,
        });

        let start_id = CODEX_START_ID.fetch_add(1, Ordering::SeqCst) + 1;
        codex_starting_clients().lock().insert(start_id, Arc::clone(&client));
        // Ensure the in-flight client is unregistered on every exit path (including cancellation).
        struct StartingGuard(u64);
        impl Drop for StartingGuard {
            fn drop(&mut self) {
                codex_starting_clients().lock().remove(&self.0);
            }
        }
        let _starting_guard = StartingGuard(start_id);

        if CODEX_GENERATION.load(Ordering::SeqCst) != start_gen {
            client.close().await;
            return Err(AppServerErr::Unavailable);
        }

        if client
            .request(
                "initialize",
                json!({
                    "clientInfo": {
                        "name": "matedive",
                        "title": "MateDive",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "capabilities": {}
                }),
                Duration::from_secs(20),
            )
            .await
            .is_err()
        {
            client.close().await;
            return Err(AppServerErr::Unavailable);
        }
        if CODEX_GENERATION.load(Ordering::SeqCst) != start_gen {
            client.close().await;
            return Err(AppServerErr::Unavailable);
        }
        let _ = client.send_json(&json!({ "method": "initialized" })).await;

        let acct = match client.request("account/read", json!({}), Duration::from_secs(20)).await {
            Ok(v) => v,
            Err(e) => {
                client.close().await;
                return Err(AppServerErr::Fatal(e));
            }
        };
        if CODEX_GENERATION.load(Ordering::SeqCst) != start_gen {
            client.close().await;
            return Err(AppServerErr::Unavailable);
        }
        if acct.get("account").is_none_or(Value::is_null) {
            client.close().await;
            return Err(AppServerErr::Fatal(ProviderError::Fatal(format!(
                "Codex CLI is not signed in. {}",
                CliTool::Codex.login_hint()
            ))));
        }

        // Fail-closed MCP verification: every reported server must be in disabled_mcp_names with zero tools.
        let mut cursor: Option<String> = None;
        let mut verified_all_pages = false;
        for _ in 0..50 {
            let mut params = json!({ "detail": "toolsAndAuthOnly" });
            if let Some(ref c) = cursor {
                params["cursor"] = json!(c);
            }
            let page =
                match client.request("mcpServerStatus/list", params, Duration::from_secs(20)).await
                {
                    Ok(v) => v,
                    Err(e) => {
                        client.close().await;
                        return Err(AppServerErr::Fatal(ProviderError::Fatal(format!(
                            "could not verify Codex MCP servers are disabled: {e}"
                        ))));
                    }
                };
            let Some(data) = page.get("data").and_then(Value::as_array) else {
                client.close().await;
                return Err(AppServerErr::Fatal(ProviderError::Fatal(
                    "unexpected response while verifying Codex MCP lockdown".to_string(),
                )));
            };
            for srv in data {
                let name = srv.get("name").and_then(Value::as_str).unwrap_or("");
                let has_tools = mcp_server_has_tools(srv.get("tools"));
                if !lockdown.disabled_mcp_names.contains(name) || has_tools {
                    client.close().await;
                    return Err(AppServerErr::Fatal(ProviderError::Fatal(format!(
                        "Codex MCP server `{name}` remained active; disable it in ~/.codex/config.toml"
                    ))));
                }
            }
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            if cursor.is_none() {
                verified_all_pages = true;
                break;
            }
        }
        if !verified_all_pages {
            client.close().await;
            return Err(AppServerErr::Fatal(ProviderError::Fatal(
                "could not verify all Codex MCP server pages (too many pages)".to_string(),
            )));
        }

        // Pre-warm the first ephemeral thread (zero token spend, no turn/start) so Turn 1
        // skips Codex CLI's lazy model/config init penalty (~1.9s on cold start -> ~15ms warm).
        if CODEX_GENERATION.load(Ordering::SeqCst) != start_gen {
            client.close().await;
            return Err(AppServerErr::Unavailable);
        }
        let mut warm_thread_params = json!({
            "baseInstructions": "Warm-up probe.",
            "sandbox": "read-only",
            "approvalPolicy": "never",
            "ephemeral": true,
            "cwd": client.sandbox.dir().to_string_lossy(),
            "config": { "web_search": "disabled" },
            "serviceName": "matedive",
        });
        if let Some(m) = model_override {
            warm_thread_params["model"] = json!(m);
        }
        match client.request("thread/start", warm_thread_params, Duration::from_secs(20)).await {
            Ok(_)
                if !client.closed.load(Ordering::SeqCst)
                    && CODEX_GENERATION.load(Ordering::SeqCst) == start_gen =>
            {
                client.touch_used();
            }
            Err(e @ ProviderError::Fatal(_))
                if CODEX_GENERATION.load(Ordering::SeqCst) == start_gen =>
            {
                client.close().await;
                return Err(AppServerErr::Fatal(e));
            }
            Ok(_) | Err(_) => {
                client.close().await;
                return Err(AppServerErr::Unavailable);
            }
        }
        Ok(client)
    }

    async fn stream_turn(
        self: &Arc<Self>,
        req: &StreamRequest,
        model_override: Option<&str>,
        tuning: TuningProfile,
        timeout_secs: u64,
    ) -> Result<ProviderStream, ProviderError> {
        self.touch_used();
        let mut sys_parts = Vec::new();
        let mut convo_parts = Vec::new();
        for m in &req.messages {
            match m.role {
                Role::System => sys_parts.push(m.content.as_str()),
                Role::User => convo_parts.push(format!("[USER]\n{}", m.content)),
                Role::Assistant => convo_parts.push(format!("[ASSISTANT]\n{}", m.content)),
            }
        }
        sys_parts.push(PURE_VLM_FOOTER);
        let instructions = sys_parts.join("\n\n");
        let text = if convo_parts.is_empty() {
            "Look at the screen and emit the next command line.".to_string()
        } else {
            convo_parts.join("\n\n")
        };

        let mut input = Vec::with_capacity(req.images.len() + 1);
        for img in &req.images {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&img.jpeg);
            input.push(json!({
                "type": "image",
                "url": format!("data:image/jpeg;base64,{b64}")
            }));
        }
        input.push(json!({ "type": "text", "text": text, "text_elements": [] }));

        let mut thread_params = json!({
            "baseInstructions": instructions,
            "sandbox": "read-only",
            "approvalPolicy": "never",
            "ephemeral": true,
            "cwd": self.sandbox.dir().to_string_lossy(),
            "config": { "web_search": "disabled" },
            "serviceName": "matedive",
        });
        if let Some(m) = model_override {
            thread_params["model"] = json!(m);
        }
        let started = self.request("thread/start", thread_params, Duration::from_secs(20)).await?;
        let thread_id = started
            .get("thread")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ProviderError::Transient("Codex thread/start returned no id".into()))?
            .to_string();

        let (tx, rx) = mpsc::unbounded_channel();
        self.threads.lock().insert(thread_id.clone(), tx);

        let effort = match tuning {
            TuningProfile::Fast | TuningProfile::Balanced => "low",
            TuningProfile::Detailed => "medium",
        };
        let turn_started = match self
            .request(
                "turn/start",
                json!({ "threadId": thread_id, "input": input, "effort": effort }),
                Duration::from_secs(20),
            )
            .await
        {
            Ok(v) => v,
            Err(e) => {
                self.threads.lock().remove(&thread_id);
                return Err(e);
            }
        };
        let turn_id = turn_started
            .get("turn")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        struct TurnGuard {
            client: Arc<CodexAppServerClient>,
            thread_id: String,
            turn_id: String,
            turn_completed: bool,
            terminated: bool,
        }
        impl Drop for TurnGuard {
            fn drop(&mut self) {
                self.client.touch_used();
                self.client.threads.lock().remove(&self.thread_id);
                if !self.turn_completed
                    && !self.turn_id.is_empty()
                    && !self.client.closed.load(Ordering::SeqCst)
                    && let Ok(handle) = tokio::runtime::Handle::try_current()
                {
                    let c = self.client.clone();
                    let tid = self.thread_id.clone();
                    let turn_id = self.turn_id.clone();
                    handle.spawn(async move {
                        let _ = c
                            .request(
                                "turn/interrupt",
                                json!({ "threadId": tid, "turnId": turn_id }),
                                Duration::from_secs(5),
                            )
                            .await;
                    });
                }
            }
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
        let guard = TurnGuard {
            client: Arc::clone(self),
            thread_id,
            turn_id,
            turn_completed: false,
            terminated: false,
        };
        let s = stream::unfold(
            (rx, guard, deadline, VecDeque::<Result<StreamChunk, ProviderError>>::new()),
            |(mut rx, mut guard, deadline, mut queue)| async move {
                loop {
                    if let Some(item) = queue.pop_front() {
                        return Some((item, (rx, guard, deadline, queue)));
                    }
                    if guard.terminated {
                        return None;
                    }
                    match tokio::time::timeout_at(deadline, rx.recv()).await {
                        Ok(Some(msg)) => match parse_codex_app_server_message(&msg) {
                            AppServerAction::Ignore => {}
                            AppServerAction::Emit(chunks) => {
                                if chunks.iter().any(|c| matches!(c, StreamChunk::Done { .. })) {
                                    guard.turn_completed = true;
                                    guard.terminated = true;
                                }
                                queue.extend(chunks.into_iter().map(Ok));
                            }
                            AppServerAction::DenyAndFail { reply_id, is_approval, error } => {
                                guard.terminated = true;
                                guard.client.reply_deny(reply_id, is_approval).await;
                                return Some((
                                    Err(ProviderError::Fatal(error)),
                                    (rx, guard, deadline, queue),
                                ));
                            }
                            AppServerAction::Unauthorized(err) => {
                                guard.terminated = true;
                                // Kill and reap client immediately; close() sets closed = true so TurnGuard skips turn/interrupt.
                                guard.client.close().await;
                                return Some((
                                    Err(ProviderError::Fatal(err)),
                                    (rx, guard, deadline, queue),
                                ));
                            }
                            AppServerAction::Fail(err) => {
                                guard.turn_completed = true;
                                guard.terminated = true;
                                return Some((
                                    Err(ProviderError::Fatal(err)),
                                    (rx, guard, deadline, queue),
                                ));
                            }
                        },
                        Ok(None) => {
                            guard.turn_completed = true;
                            guard.terminated = true;
                            return Some((
                                Err(ProviderError::Transient(
                                    "Codex app-server disconnected mid-turn".to_string(),
                                )),
                                (rx, guard, deadline, queue),
                            ));
                        }
                        Err(_) => {
                            guard.terminated = true;
                            return Some((
                                Err(ProviderError::Transient(
                                    "Codex app-server turn timed out".to_string(),
                                )),
                                (rx, guard, deadline, queue),
                            ));
                        }
                    }
                }
            },
        );
        Ok(Box::pin(s))
    }
}

type SharedCodexMap = HashMap<(PathBuf, Vec<String>), Arc<CodexAppServerClient>>;

fn codex_app_servers() -> &'static tokio::sync::Mutex<SharedCodexMap> {
    static SERVERS: OnceLock<tokio::sync::Mutex<SharedCodexMap>> = OnceLock::new();
    SERVERS.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

static CODEX_GENERATION: AtomicU64 = AtomicU64::new(0);
static CODEX_START_ID: AtomicU64 = AtomicU64::new(0);
static CODEX_REAPER_RUNNING: AtomicBool = AtomicBool::new(false);

fn codex_starting_clients() -> &'static parking_lot::Mutex<HashMap<u64, Arc<CodexAppServerClient>>>
{
    static STARTING: OnceLock<parking_lot::Mutex<HashMap<u64, Arc<CodexAppServerClient>>>> =
        OnceLock::new();
    STARTING.get_or_init(|| parking_lot::Mutex::new(HashMap::new()))
}

/// Synchronously advances the Codex app-server generation so any in-flight `warm()` or
/// `start()` refuses to spawn or cache a subprocess after `keep_local` is enabled or exit begins.
pub fn cancel_codex_app_servers() -> u64 {
    CODEX_GENERATION.fetch_add(1, Ordering::SeqCst) + 1
}

fn ensure_codex_idle_reaper() {
    if CODEX_REAPER_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        CODEX_REAPER_RUNNING.store(false, Ordering::SeqCst);
        return;
    };
    handle.spawn(async {
        loop {
            tokio::time::sleep(CODEX_REAPER_INTERVAL).await;
            let (to_close, stopped): (Vec<Arc<CodexAppServerClient>>, bool) = {
                let mut map = codex_app_servers().lock().await;
                let now = Instant::now();
                let mut drained = Vec::new();
                map.retain(|_, c| {
                    let drop_it =
                        c.closed.load(Ordering::SeqCst) || c.is_idle_expired(now, CODEX_IDLE_TTL);
                    if drop_it {
                        drained.push(Arc::clone(c));
                    }
                    !drop_it
                });
                let empty = map.is_empty();
                if empty {
                    CODEX_REAPER_RUNNING.store(false, Ordering::SeqCst);
                }
                (drained, empty)
            };
            for client in to_close {
                client.close().await;
            }
            if stopped {
                // Re-check under lock so a concurrent insert cannot be left without a reaper.
                let map = codex_app_servers().lock().await;
                if !map.is_empty()
                    && CODEX_REAPER_RUNNING
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    continue;
                }
                break;
            }
        }
    });
}

/// Gracefully stops and reaps all cached AND in-flight `codex app-server` subprocesses so their
/// `0o700` temp sandboxes and child processes exit cleanly (e.g. on `keep_local` or app exit).
pub async fn shutdown_codex_app_servers() {
    cancel_codex_app_servers();
    // Kill any in-flight starters immediately without waiting on handshake locks.
    let mut to_close: Vec<Arc<CodexAppServerClient>> =
        codex_starting_clients().lock().drain().map(|(_, c)| c).collect();
    {
        let mut map = codex_app_servers().lock().await;
        to_close.extend(map.drain().map(|(_, c)| c));
    }
    for client in to_close {
        client.close().await;
    }
}

async fn get_or_start_codex_app_server(
    bin: &Path,
    expected_gen: u64,
    model_override: Option<&str>,
) -> Result<Arc<CodexAppServerClient>, AppServerErr> {
    if CODEX_GENERATION.load(Ordering::SeqCst) != expected_gen {
        return Err(AppServerErr::Unavailable);
    }
    let lockdown = discover_codex_lockdown_strict_mcp(bin).await.map_err(AppServerErr::Fatal)?;
    if CODEX_GENERATION.load(Ordering::SeqCst) != expected_gen {
        return Err(AppServerErr::Unavailable);
    }
    let key = (bin.to_path_buf(), lockdown.app_server_args());
    {
        let mut map = codex_app_servers().lock().await;
        map.retain(|_, c| !c.closed.load(Ordering::SeqCst));
        if let Some(existing) = map.get(&key) {
            existing.touch_used();
            return Ok(Arc::clone(existing));
        }
    }
    // Release map lock during slow start handshake so shutdown/exit never blocks behind it.
    let client = CodexAppServerClient::start(bin, &lockdown, expected_gen, model_override).await?;
    let mut map = codex_app_servers().lock().await;
    map.retain(|_, c| !c.closed.load(Ordering::SeqCst));
    if CODEX_GENERATION.load(Ordering::SeqCst) != expected_gen
        || client.closed.load(Ordering::SeqCst)
    {
        drop(map);
        client.close().await;
        return Err(AppServerErr::Unavailable);
    }
    if let Some(existing) = map.get(&key) {
        existing.touch_used();
        let existing = Arc::clone(existing);
        drop(map);
        client.close().await;
        return Ok(existing);
    }
    map.insert(key, Arc::clone(&client));
    drop(map);
    ensure_codex_idle_reaper();
    Ok(client)
}

/// Local CLI provider delegating VLM turns to an already-authenticated `codex`, `claude`,
/// `gemini`, `kimi`, `qoder`, `qwen`, or `opencode` binary inside an empty `0o700` sandbox.
pub struct CliProvider {
    tool: CliTool,
    name: String,
    model_override: Option<String>,
    coord_space: CoordinateSpace,
    tuning: TuningProfile,
    vision_max_edge: u32,
    timeout_secs: u64,
}

impl CliProvider {
    pub fn new(cfg: ProviderConfig) -> Result<Self, ProviderError> {
        let tool = CliTool::parse_uri(cfg.effective_base_url())?;
        let model_override = validate_cli_model_name(&cfg.model)?;
        let display_model = model_override.as_deref().unwrap_or("default");
        let coord_space = cfg.coordinate_space.unwrap_or_else(|| tool.default_coordinate_space());
        Ok(Self {
            tool,
            name: format!("cli:{}:{display_model}", tool.as_str()),
            model_override,
            coord_space,
            tuning: cfg.tuning,
            vision_max_edge: cfg.effective_vision_max_edge(),
            timeout_secs: cfg.effective_timeout_secs(),
        })
    }

    pub fn tool(&self) -> CliTool {
        self.tool
    }
}

#[async_trait]
impl Provider for CliProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn coordinate_space(&self) -> CoordinateSpace {
        self.coord_space
    }

    fn endpoint_url(&self) -> Option<&str> {
        // Non-loopback URI ensures `keep_local` always blocks cloud-backed CLIs fail-closed.
        Some(self.tool.uri())
    }

    fn is_offline(&self) -> bool {
        false
    }

    fn vision_max_edge(&self) -> Option<u32> {
        Some(self.vision_max_edge)
    }

    async fn warm(&self) {
        if self.tool != CliTool::Codex {
            return;
        }
        let gen_at_entry = CODEX_GENERATION.load(Ordering::SeqCst);
        if let Some(bin) = resolve_cli_binary_async(CliTool::Codex).await {
            let _ =
                get_or_start_codex_app_server(&bin, gen_at_entry, self.model_override.as_deref())
                    .await;
        }
    }

    async fn stream(&self, req: StreamRequest) -> Result<ProviderStream, ProviderError> {
        let gen_at_entry = CODEX_GENERATION.load(Ordering::SeqCst);
        let bin = resolve_cli_binary_async(self.tool).await.ok_or_else(|| {
            ProviderError::Fatal(format!(
                "{} is not installed. {}",
                self.tool.display_name(),
                self.tool.install_hint()
            ))
        })?;
        let tool = self.tool;
        let mut codex_exec_lockdown: Option<Vec<String>> = None;
        if tool == CliTool::Codex {
            match get_or_start_codex_app_server(&bin, gen_at_entry, self.model_override.as_deref())
                .await
            {
                Ok(client) => {
                    match client
                        .stream_turn(
                            &req,
                            self.model_override.as_deref(),
                            self.tuning,
                            self.timeout_secs,
                        )
                        .await
                    {
                        Ok(stream) => return Ok(stream),
                        Err(e @ ProviderError::Fatal(_)) => return Err(e),
                        Err(_) => {
                            // Fall through to strictly locked-down `codex exec` on transient error.
                        }
                    }
                }
                Err(AppServerErr::Fatal(e)) => return Err(e),
                Err(AppServerErr::Unavailable) => {}
            }
            codex_exec_lockdown =
                Some(discover_codex_lockdown_strict_mcp(&bin).await?.exec_lockdown_args());
        }
        let images: Vec<_> = req.images.iter().map(|f| f.jpeg.clone()).collect();
        let need_files = matches!(
            tool,
            CliTool::Codex
                | CliTool::Gemini
                | CliTool::Kimi
                | CliTool::Qoder
                | CliTool::Qwen
                | CliTool::OpenCode
        );
        let sandbox =
            tokio::task::spawn_blocking(move || -> Result<TempCliSandbox, ProviderError> {
                let mut sb = TempCliSandbox::create()?;
                if need_files {
                    for (i, jpeg) in images.iter().enumerate() {
                        sb.write_jpeg(i, jpeg)?;
                    }
                }
                Ok(sb)
            })
            .await
            .map_err(|e| ProviderError::Fatal(format!("CLI sandbox task failed: {e}")))??;

        let uses_at_hints =
            matches!(tool, CliTool::Gemini | CliTool::Kimi | CliTool::Qoder | CliTool::Qwen);
        let image_hints: Vec<String> = if uses_at_hints {
            sandbox
                .files
                .iter()
                .filter_map(|p| p.file_name().map(|n| format!("@{}", n.to_string_lossy())))
                .collect()
        } else {
            Vec::new()
        };
        let prompt = format_cli_prompt(&req, &image_hints);
        let passes_prompt_arg = matches!(tool, CliTool::Kimi | CliTool::Qoder | CliTool::Qwen);
        let stdin_payload = if passes_prompt_arg {
            None
        } else if tool == CliTool::Claude && !req.images.is_empty() {
            Some(build_claude_stream_json_stdin(&prompt, &req))
        } else {
            Some(prompt.clone())
        };
        let pass_file_flags = matches!(tool, CliTool::Codex | CliTool::OpenCode);
        let mut args = build_cli_args(
            tool,
            self.model_override.as_deref(),
            self.tuning,
            if pass_file_flags { &sandbox.files } else { &[] },
            passes_prompt_arg.then_some(prompt.as_str()),
        );
        if tool == CliTool::Codex
            && let Some(lock_args) = codex_exec_lockdown
            && !lock_args.is_empty()
        {
            // Insert lockdown flags immediately after `exec`.
            args.splice(1..1, lock_args);
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(self.timeout_secs);
        let mut cmd = Command::new(bin);
        configure_no_window(&mut cmd);
        cmd.args(&args)
            .current_dir(sandbox.dir())
            .stdin(if stdin_payload.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| {
            ProviderError::Fatal(format!("failed to start {}: {e}", tool.display_name()))
        })?;

        if let Some(payload) = stdin_payload
            && let Some(mut stdin) = child.stdin.take()
        {
            let write_fut = async {
                stdin.write_all(payload.as_bytes()).await?;
                stdin.shutdown().await
            };
            match tokio::time::timeout_at(deadline, write_fut).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    let _ = child.kill().await;
                    return Err(ProviderError::Transient(format!(
                        "failed writing prompt to {}: {e}",
                        tool.display_name()
                    )));
                }
                Err(_) => {
                    let _ = child.kill().await;
                    return Err(ProviderError::Transient(format!(
                        "{} timed out while sending prompt",
                        tool.display_name()
                    )));
                }
            }
        }
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ProviderError::Fatal("CLI missing stdout pipe".to_string()))?;
        let stderr = child.stderr.take();
        let stderr_task = tokio::spawn(async move {
            let Some(mut err) = stderr else {
                return String::new();
            };
            let mut buf = Vec::with_capacity(MAX_STDERR_BYTES);
            let mut chunk = [0u8; 1024];
            while buf.len() < MAX_STDERR_BYTES {
                match err.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let keep = n.min(MAX_STDERR_BYTES - buf.len());
                        buf.extend_from_slice(&chunk[..keep]);
                    }
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        });

        let reader = BufReader::new(stdout);
        let state = CliParseState::default();
        let queue: VecDeque<Result<StreamChunk, ProviderError>> = VecDeque::new();

        struct UnfoldState {
            tool: CliTool,
            reader: BufReader<tokio::process::ChildStdout>,
            child: Child,
            stderr_task: Option<tokio::task::JoinHandle<String>>,
            _sandbox: TempCliSandbox,
            queue: VecDeque<Result<StreamChunk, ProviderError>>,
            state: CliParseState,
            deadline: tokio::time::Instant,
            eof: bool,
        }

        let init = UnfoldState {
            tool,
            reader,
            child,
            stderr_task: Some(stderr_task),
            _sandbox: sandbox,
            queue,
            state,
            deadline,
            eof: false,
        };

        let s = stream::unfold(init, |mut st| async move {
            loop {
                if let Some(item) = st.queue.pop_front() {
                    return Some((item, st));
                }
                if st.state.finished || st.eof {
                    return None;
                }
                match tokio::time::timeout_at(
                    st.deadline,
                    read_bounded_line(&mut st.reader, MAX_STDOUT_LINE_BYTES),
                )
                .await
                {
                    Ok(Ok(Some(line))) => {
                        match parse_tool_jsonl_line(st.tool, &line, &mut st.state) {
                            Ok(chunks) => {
                                st.queue.extend(chunks.into_iter().map(Ok));
                            }
                            Err(e) => {
                                st.state.finished = true;
                                let _ = st.child.kill().await;
                                if let Some(h) = st.stderr_task.take() {
                                    h.abort();
                                }
                                return Some((Err(e), st));
                            }
                        }
                    }
                    Ok(Ok(None)) => {
                        st.eof = true;
                        let status =
                            match tokio::time::timeout_at(st.deadline, st.child.wait()).await {
                                Ok(res) => res,
                                Err(_) => {
                                    st.state.finished = true;
                                    let _ = st.child.kill().await;
                                    if let Some(h) = st.stderr_task.take() {
                                        h.abort();
                                    }
                                    st.queue.push_back(Err(ProviderError::Transient(format!(
                                        "{} timed out waiting for exit",
                                        st.tool.display_name()
                                    ))));
                                    continue;
                                }
                            };
                        let stderr_raw = match st.stderr_task.take() {
                            Some(mut h) => {
                                match tokio::time::timeout_at(st.deadline, &mut h).await {
                                    Ok(Ok(s)) => s,
                                    Ok(Err(_)) => String::new(),
                                    Err(_) => {
                                        h.abort();
                                        String::new()
                                    }
                                }
                            }
                            None => String::new(),
                        };
                        match status {
                            Ok(es) if es.success() => {
                                if !st.state.saw_terminal {
                                    st.state.finished = true;
                                    st.queue.push_back(Ok(StreamChunk::Done { truncated: false }));
                                }
                            }
                            Ok(es) => {
                                st.state.finished = true;
                                let safe_err: String = dive_safety::redact(stderr_raw.trim(), &[])
                                    .chars()
                                    .take(240)
                                    .collect();
                                let msg = if safe_err.is_empty() {
                                    format!("{} exited with status {es}", st.tool.display_name())
                                } else {
                                    format!(
                                        "{} exited with status {es}: {safe_err}",
                                        st.tool.display_name()
                                    )
                                };
                                st.queue.push_back(Err(ProviderError::Fatal(msg)));
                            }
                            Err(e) => {
                                st.state.finished = true;
                                st.queue.push_back(Err(ProviderError::Transient(format!(
                                    "{} wait failed: {e}",
                                    st.tool.display_name()
                                ))));
                            }
                        }
                    }
                    Ok(Err(e)) => {
                        st.eof = true;
                        st.state.finished = true;
                        let _ = st.child.kill().await;
                        if let Some(h) = st.stderr_task.take() {
                            h.abort();
                        }
                        return Some((Err(e), st));
                    }
                    Err(_) => {
                        st.eof = true;
                        st.state.finished = true;
                        let _ = st.child.kill().await;
                        if let Some(h) = st.stderr_task.take() {
                            h.abort();
                        }
                        return Some((
                            Err(ProviderError::Transient(format!(
                                "{} timed out",
                                st.tool.display_name()
                            ))),
                            st,
                        ));
                    }
                }
            }
        });
        Ok(Box::pin(s))
    }
}

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, ProviderError> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|e| ProviderError::Transient(format!("CLI stdout read error: {e}")))?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if buf.len() + pos > max_bytes {
                return Err(ProviderError::Fatal(
                    "CLI stdout line exceeded maximum allowed size".to_string(),
                ));
            }
            buf.extend_from_slice(&available[..pos]);
            reader.consume(pos + 1);
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        let take = available.len();
        if buf.len() + take > max_bytes {
            return Err(ProviderError::Fatal(
                "CLI stdout line exceeded maximum allowed size".to_string(),
            ));
        }
        buf.extend_from_slice(available);
        reader.consume(take);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProviderKind;

    #[test]
    fn cli_uri_and_model_validation_rejects_injection() {
        assert_eq!(CliTool::parse_uri("cli://codex").unwrap(), CliTool::Codex);
        assert_eq!(CliTool::parse_uri("cli://claude").unwrap(), CliTool::Claude);
        assert_eq!(CliTool::parse_uri("cli://gemini").unwrap(), CliTool::Gemini);
        assert_eq!(CliTool::parse_uri("cli://kimi").unwrap(), CliTool::Kimi);
        assert_eq!(CliTool::parse_uri("cli://kimi-code").unwrap(), CliTool::Kimi);
        assert_eq!(CliTool::parse_uri("cli://qoder").unwrap(), CliTool::Qoder);
        assert_eq!(CliTool::parse_uri("cli://qodercli").unwrap(), CliTool::Qoder);
        assert_eq!(CliTool::parse_uri("cli://qwen").unwrap(), CliTool::Qwen);
        assert_eq!(CliTool::parse_uri("cli://qwen-code").unwrap(), CliTool::Qwen);
        assert_eq!(CliTool::parse_uri("cli://opencode").unwrap(), CliTool::OpenCode);
        assert_eq!(CliTool::parse_uri("cli://codex/").unwrap(), CliTool::Codex);
        assert!(CliTool::parse_uri("http://127.0.0.1:11434/v1").is_err());
        assert!(CliTool::parse_uri("cli://bash").is_err());
        assert!(CliTool::parse_uri("cli://codex?x=1").is_err());
        assert!(CliTool::parse_uri("cli://codex#frag").is_err());
        assert!(CliTool::parse_uri("cli://user@codex").is_err());
        assert!(CliTool::parse_uri("cli://codex/sub").is_err());
        assert!(CliTool::parse_uri("cli://codex:8080").is_err());

        assert_eq!(validate_cli_model_name("default").unwrap(), None);
        assert_eq!(validate_cli_model_name("AUTO").unwrap(), None);
        assert_eq!(validate_cli_model_name("gpt-5.4").unwrap(), Some("gpt-5.4".to_string()));
        assert!(validate_cli_model_name("").is_err());
        assert!(validate_cli_model_name("-danger").is_err());
        assert!(validate_cli_model_name("bad model").is_err());
        assert!(validate_cli_model_name("bad\nmodel").is_err());
    }

    #[test]
    fn cli_provider_reports_non_offline_and_non_loopback_endpoint() {
        let mut cfg = ProviderConfig::new(ProviderKind::Cli, "default");
        cfg.base_url = Some("cli://codex".to_string());
        let p = CliProvider::new(cfg).unwrap();
        assert_eq!(p.name(), "cli:codex:default");
        assert_eq!(p.endpoint_url(), Some("cli://codex"));
        assert!(!p.is_offline());
        assert_eq!(p.coordinate_space(), CoordinateSpace::Pixel);

        let mut gem = ProviderConfig::new(ProviderKind::Cli, "default");
        gem.base_url = Some("cli://gemini".to_string());
        let pg = CliProvider::new(gem).unwrap();
        assert_eq!(pg.coordinate_space(), CoordinateSpace::Norm1000);
        assert!(!pg.is_offline());
    }

    #[test]
    fn jsonl_parsers_handle_real_codex_claude_and_gemini_events() {
        // Real codex-cli 0.177.4 output incl. non-fatal deprecation item error.
        let mut cst = CliParseState::default();
        assert!(
            parse_codex_jsonl_line(
                r#"{"type":"item.completed","item":{"id":"item_0","type":"error","message":"deprecated"}}"#,
                &mut cst
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            parse_codex_jsonl_line(
                r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"done \"ok\""}}"#,
                &mut cst
            )
            .unwrap(),
            vec![StreamChunk::Plain("done \"ok\"".to_string())]
        );
        assert_eq!(
            parse_codex_jsonl_line(r#"{"type":"turn.completed","usage":{}}"#, &mut cst).unwrap(),
            vec![StreamChunk::Done { truncated: false }]
        );
        assert!(
            parse_codex_jsonl_line(
                r#"{"type":"turn.failed","error":{"message":"boom"}}"#,
                &mut cst
            )
            .is_err()
        );

        // Claude delta deduplication vs assistant fallback.
        let mut lst = CliParseState::default();
        assert_eq!(
            parse_claude_jsonl_line(
                r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"done \"hi\""}}}"#,
                &mut lst
            )
            .unwrap(),
            vec![StreamChunk::Plain("done \"hi\"".to_string())]
        );
        assert!(
            parse_claude_jsonl_line(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"duplicate"}]}}"#,
                &mut lst
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            parse_claude_jsonl_line(r#"{"type":"result","result":"done \"hi\""}"#, &mut lst)
                .unwrap(),
            vec![StreamChunk::Done { truncated: false }]
        );

        // Gemini message + result + error.
        let mut gst = CliParseState::default();
        assert_eq!(
            parse_gemini_jsonl_line(
                r#"{"type":"message","role":"assistant","content":"done \"g\"","delta":true}"#,
                &mut gst
            )
            .unwrap(),
            vec![StreamChunk::Plain("done \"g\"".to_string())]
        );
        assert_eq!(
            parse_gemini_jsonl_line(r#"{"type":"result","status":"success"}"#, &mut gst).unwrap(),
            vec![StreamChunk::Done { truncated: false }]
        );
        assert!(
            parse_gemini_jsonl_line(r#"{"type":"error","message":"auth required"}"#, &mut gst)
                .is_err()
        );
    }

    #[test]
    fn temp_cli_sandbox_sets_private_modes_and_cleans_on_drop() {
        let dir_path: PathBuf;
        let file_path: PathBuf;
        {
            let mut sb = TempCliSandbox::create().unwrap();
            dir_path = sb.dir().to_path_buf();
            file_path = sb.write_jpeg(0, b"fake-jpeg").unwrap();
            assert!(dir_path.is_dir());
            assert!(file_path.is_file());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    std::fs::metadata(&dir_path).unwrap().permissions().mode() & 0o777,
                    0o700
                );
                assert_eq!(
                    std::fs::metadata(&file_path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
        assert!(!file_path.exists());
        assert!(!dir_path.exists());
    }

    #[tokio::test]
    async fn read_bounded_line_handles_crlf_eof_and_overflow() {
        let input = b"first\r\nsecond\nlast_no_nl";
        let mut reader = BufReader::with_capacity(4, &input[..]);
        assert_eq!(read_bounded_line(&mut reader, 16).await.unwrap().as_deref(), Some("first"));
        assert_eq!(read_bounded_line(&mut reader, 16).await.unwrap().as_deref(), Some("second"));
        assert_eq!(
            read_bounded_line(&mut reader, 16).await.unwrap().as_deref(),
            Some("last_no_nl")
        );
        assert_eq!(read_bounded_line(&mut reader, 16).await.unwrap(), None);

        let oversized = b"0123456789abcdef\n";
        let mut bad_reader = BufReader::with_capacity(4, &oversized[..]);
        assert!(read_bounded_line(&mut bad_reader, 8).await.is_err());

        let oversized_no_nl = b"0123456789";
        let mut bad_no_nl = BufReader::with_capacity(4, &oversized_no_nl[..]);
        assert!(read_bounded_line(&mut bad_no_nl, 8).await.is_err());
    }

    #[test]
    fn new_clis_build_readonly_args_without_yolo_and_parse_stream_json() {
        assert_eq!(CliTool::Qoder.binary_names(), &["qodercli", "qoderclicn", "qoder"]);
        assert_eq!(CliTool::Kimi.binary_names(), &["kimi"]);
        assert_eq!(CliTool::Qwen.binary_names(), &["qwen"]);
        assert_eq!(CliTool::OpenCode.binary_names(), &["opencode"]);

        let img = PathBuf::from("/tmp/frame-0.jpg");
        for tool in [CliTool::Kimi, CliTool::Qoder, CliTool::Qwen, CliTool::OpenCode] {
            let args = build_cli_args(
                tool,
                Some("test-model"),
                TuningProfile::Balanced,
                if tool == CliTool::OpenCode { std::slice::from_ref(&img) } else { &[] },
                Some("-flag-shaped-prompt"),
            );
            assert!(
                !args.iter().any(|a| a == "--yolo" || a == "-y" || a == "--auto"),
                "{tool:?} must never pass --yolo, -y, or --auto: {args:?}"
            );
            assert!(args.iter().any(|a| a == "test-model"));
            match tool {
                CliTool::Qoder => {
                    assert!(args.windows(2).any(|w| w == ["--permission-mode", "plan"]));
                    assert!(args.iter().any(|a| a == " -flag-shaped-prompt"));
                }
                CliTool::Qwen => {
                    assert!(args.windows(2).any(|w| w == ["--approval-mode", "plan"]));
                    assert!(args.iter().any(|a| a == " -flag-shaped-prompt"));
                }
                CliTool::Kimi => {
                    assert!(!args.iter().any(|a| a == "--plan"));
                    assert!(args.iter().any(|a| a == " -flag-shaped-prompt"));
                }
                CliTool::OpenCode => {
                    assert!(args.windows(2).any(|w| w == ["--agent", "plan"]));
                    assert!(args.windows(2).any(|w| w == ["--", "-flag-shaped-prompt"]));
                    assert!(args.iter().any(|a| a == "-f"));
                    // Stdin mode emits no positional prompt.
                    let stdin_args = build_cli_args(
                        CliTool::OpenCode,
                        Some("test-model"),
                        TuningProfile::Balanced,
                        std::slice::from_ref(&img),
                        None,
                    );
                    assert!(!stdin_args.iter().any(|a| a == "--"));
                }
                _ => {}
            }
        }

        // OpenCode JSON events
        let mut ost = CliParseState::default();
        assert_eq!(
            parse_tool_jsonl_line(
                CliTool::OpenCode,
                r#"{"type":"text","part":{"text":"done \"oc\""}}"#,
                &mut ost
            )
            .unwrap(),
            vec![StreamChunk::Plain("done \"oc\"".to_string())]
        );
        assert_eq!(
            parse_tool_jsonl_line(
                CliTool::OpenCode,
                r#"{"type":"step_finish","part":{"reason":"stop"}}"#,
                &mut ost
            )
            .unwrap(),
            vec![StreamChunk::Done { truncated: false }]
        );
        let mut ost_len = CliParseState::default();
        assert_eq!(
            parse_tool_jsonl_line(
                CliTool::OpenCode,
                r#"{"type":"step_finish","part":{"reason":"length"}}"#,
                &mut ost_len
            )
            .unwrap(),
            vec![StreamChunk::Done { truncated: true }]
        );

        // Kimi/Qoder/Qwen stream-json events + dedup + error extraction
        let mut kst = CliParseState::default();
        assert_eq!(
            parse_tool_jsonl_line(
                CliTool::Kimi,
                r#"{"type":"message","role":"assistant","content":"done \"k\"","delta":true}"#,
                &mut kst
            )
            .unwrap(),
            vec![StreamChunk::Plain("done \"k\"".to_string())]
        );
        // Subsequent final message array after delta must NOT duplicate output.
        assert!(
            parse_tool_jsonl_line(
                CliTool::Kimi,
                r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"done \"k\""}]}}"#,
                &mut kst
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            parse_tool_jsonl_line(
                CliTool::Kimi,
                r#"{"type":"result","status":"success"}"#,
                &mut kst
            )
            .unwrap(),
            vec![StreamChunk::Done { truncated: false }]
        );
        assert!(
            parse_tool_jsonl_line(
                CliTool::Qoder,
                r#"{"type":"error","message":"login required"}"#,
                &mut CliParseState::default()
            )
            .is_err()
        );
        let failed_err = parse_tool_jsonl_line(
            CliTool::Qwen,
            r#"{"type":"result","status":"failed","result":null,"error":{"message":"quota"}}"#,
            &mut CliParseState::default(),
        )
        .unwrap_err();
        assert!(failed_err.to_string().contains("quota"), "got {failed_err}");
    }

    #[test]
    fn auth_probes_detect_temp_credentials_without_leaking_secrets() {
        let base =
            std::env::temp_dir().join(format!("matedive-cli-auth-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("kimi/credentials")).unwrap();
        std::fs::create_dir_all(base.join("qoder")).unwrap();
        std::fs::create_dir_all(base.join("qwen")).unwrap();
        std::fs::create_dir_all(base.join("oc-data")).unwrap();
        std::fs::create_dir_all(base.join("oc-cfg")).unwrap();

        // Kimi config.toml provider api_key detection
        std::fs::write(
            base.join("kimi/config.toml"),
            "[providers.kimi]\napi_key = \"sk-test-secret\"\n",
        )
        .unwrap();
        assert_eq!(
            probe_kimi_auth_in_dir(Some(&base.join("kimi"))),
            (true, Some("~/.kimi-code/config.toml".to_string()))
        );
        assert!(kimi_config_has_provider_api_key("[providers.x]\napi_key = \"abc\" # comment"));
        assert!(!kimi_config_has_provider_api_key("[providers.x]\napi_key = \"\" # empty"));
        assert!(!kimi_config_has_provider_api_key("[providers.x.sub]\napi_key = \"nested\""));
        assert!(!kimi_config_has_provider_api_key("api_key = \"top-level\""));

        // Kimi oauth dotfiles and empty objects must not count as authenticated.
        std::fs::create_dir_all(base.join("kimi-empty/oauth")).unwrap();
        std::fs::write(base.join("kimi-empty/oauth/.DS_Store"), "junk").unwrap();
        std::fs::write(base.join("kimi-empty/oauth/state.json"), "{}").unwrap();
        assert_eq!(probe_kimi_auth_in_dir(Some(&base.join("kimi-empty"))), (false, None));

        // Qoder auth.json detection
        std::fs::write(base.join("qoder/auth.json"), r#"{"accessToken":"tok-123"}"#).unwrap();
        let (q_ok, q_detail) = probe_qoder_auth_in_dirs(&[base.join("qoder")]);
        assert!(q_ok);
        assert_eq!(q_detail.as_deref(), Some("~/qoder/auth.json"));

        // Symlinked auth files must be rejected via O_NOFOLLOW.
        #[cfg(unix)]
        {
            let link_path = base.join("qoder/link.json");
            std::os::unix::fs::symlink(base.join("qoder/auth.json"), &link_path).unwrap();
            assert!(!json_file_has_nonempty_keys(&link_path, &["accessToken"]));
            assert!(!non_empty_file(&link_path));
        }

        // Qwen oauth_creds.json detection
        std::fs::write(base.join("qwen/oauth_creds.json"), r#"{"access_token":"qw-tok"}"#).unwrap();
        assert_eq!(
            probe_qwen_auth_in_dir(Some(&base.join("qwen"))),
            (true, Some("~/.qwen/oauth_creds.json".to_string()))
        );

        // OpenCode auth.json empty-key entry must NOT count as authenticated.
        std::fs::write(base.join("oc-data/auth.json"), r#"{"openai":{"type":"api","key":""}}"#)
            .unwrap();
        assert_eq!(
            probe_opencode_auth_in_dirs(Some(&base.join("oc-data")), Some(&base.join("oc-cfg"))),
            (false, None)
        );
        // OpenCode jsonc config with comments, UTF-8 string & trailing commas parses cleanly.
        let jsonc_sample = "{\n  // comment\n  \"provider\": { \"x\": { \"name\": \"名称\", \"options\": { \"apiKey\": \"sk-jc\", }, }, },\n}\n";
        assert!(strip_jsonc(jsonc_sample).contains("\"名称\""));
        std::fs::write(base.join("oc-cfg/opencode.jsonc"), jsonc_sample).unwrap();
        assert_eq!(
            probe_opencode_auth_in_dirs(Some(&base.join("oc-data")), Some(&base.join("oc-cfg"))),
            (true, Some("~/.config/opencode/opencode.jsonc".to_string()))
        );

        // OpenCode auth.json valid credential key detection.
        std::fs::write(
            base.join("oc-data/auth.json"),
            r#"{"openai":{"type":"api","key":"sk-oc"}}"#,
        )
        .unwrap();
        assert_eq!(
            probe_opencode_auth_in_dirs(Some(&base.join("oc-data")), Some(&base.join("oc-cfg"))),
            (true, Some("~/.local/share/opencode/auth.json".to_string()))
        );

        // Oversized (>256 KiB) auth files must be rejected cleanly without panicking.
        let oversized_path = base.join("qoder/oversized.json");
        let pad = "a".repeat(MAX_AUTH_FILE_BYTES + 64);
        std::fs::write(&oversized_path, format!(r#"{{"token":"{pad}"}}"#)).unwrap();
        assert!(!json_file_has_nonempty_keys(&oversized_path, &["token"]));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn codex_lockdown_and_app_server_parser_fail_closed() {
        let feats = parse_codex_feature_names("shell_tool stable true\napps stable true\n");
        let (flags, ok) = build_codex_disable_flags(&feats);
        assert!(ok);
        assert_eq!(flags, vec!["--disable", "shell_tool", "--disable", "apps"]);

        let missing_shell = parse_codex_feature_names("apps stable true\n");
        assert!(!build_codex_disable_flags(&missing_shell).1);

        let (ov, names) =
            build_codex_mcp_overrides(r#"[{"name":"computer-use"},{"name":"node_repl"}]"#).unwrap();
        assert_eq!(
            ov,
            vec![
                "-c",
                "mcp_servers.computer-use.enabled=false",
                "-c",
                "mcp_servers.node_repl.enabled=false"
            ]
        );
        assert!(names.contains("computer-use") && names.contains("node_repl"));
        assert!(build_codex_mcp_overrides(r#"[{"name":"bad.key"}]"#).is_err());
        assert!(build_codex_mcp_overrides(r#"[{"name":"a b"}]"#).is_err());

        // App-server deltas stream cleanly; unauthorized items & requests fail closed.
        assert_eq!(
            parse_codex_app_server_message(&json!({
                "method": "item/agentMessage/delta",
                "params": { "delta": "click 10 20\n" }
            })),
            AppServerAction::Emit(vec![StreamChunk::Plain("click 10 20\n".into())])
        );
        assert_eq!(
            parse_codex_app_server_message(&json!({
                "method": "item/started",
                "params": { "item": { "type": "agentMessage" } }
            })),
            AppServerAction::Ignore
        );
        assert!(matches!(
            parse_codex_app_server_message(&json!({
                "method": "item/started",
                "params": { "item": { "type": "commandExecution" } }
            })),
            AppServerAction::Unauthorized(_)
        ));
        assert!(matches!(
            parse_codex_app_server_message(&json!({
                "method": "turn/completed",
                "params": { "turn": { "status": "interrupted" } }
            })),
            AppServerAction::Fail(_)
        ));
        assert!(!mcp_server_has_tools(None));
        assert!(!mcp_server_has_tools(Some(&json!([]))));
        assert!(!mcp_server_has_tools(Some(&json!({}))));
        assert!(mcp_server_has_tools(Some(&json!([{"name":"x"}]))));
        assert!(mcp_server_has_tools(Some(&json!({"x":{}}))));
        assert!(mcp_server_has_tools(Some(&json!("unexpected"))));
        assert!(matches!(
            parse_codex_app_server_message(&json!({
                "id": 9,
                "method": "item/commandExecution/requestApproval",
                "params": {}
            })),
            AppServerAction::DenyAndFail { is_approval: true, .. }
        ));
        assert_eq!(
            parse_codex_app_server_message(&json!({
                "method": "turn/completed",
                "params": { "turn": { "status": "completed" } }
            })),
            AppServerAction::Emit(vec![StreamChunk::Done { truncated: false }])
        );
        assert!(matches!(
            parse_codex_app_server_message(&json!({
                "method": "turn/completed",
                "params": { "turn": { "status": "failed", "error": { "message": "boom" } } }
            })),
            AppServerAction::Fail(_)
        ));

        // Claude partial stream args & dedup against trailing assistant/result messages.
        let claude_args = build_cli_args(CliTool::Claude, None, TuningProfile::Balanced, &[], None);
        assert!(claude_args.contains(&"--include-partial-messages".to_string()));
        assert!(claude_args.contains(&"--strict-mcp-config".to_string()));
        assert!(claude_args.contains(&r#"{"mcpServers":{}}"#.to_string()));

        let mut cst = CliParseState::default();
        assert_eq!(
            parse_claude_jsonl_line(
                r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"say \"hi\"\n"}}}"#,
                &mut cst
            )
            .unwrap(),
            vec![StreamChunk::Plain("say \"hi\"\n".into())]
        );
        assert!(
            parse_claude_jsonl_line(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"say \"hi\"\n"}]}}"#,
                &mut cst
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            parse_claude_jsonl_line(r#"{"type":"result","result":"say \"hi\"\n"}"#, &mut cst)
                .unwrap(),
            vec![StreamChunk::Done { truncated: false }]
        );
    }

    #[test]
    fn codex_idle_expiry_guards_active_and_closed_clients() {
        let ttl = Duration::from_secs(900);
        assert!(!is_codex_idle_expired(false, 1, Duration::from_secs(1200), ttl));
        assert!(!is_codex_idle_expired(false, 0, Duration::from_secs(899), ttl));
        assert!(is_codex_idle_expired(false, 0, Duration::from_secs(900), ttl));
        assert!(is_codex_idle_expired(false, 0, Duration::from_secs(1200), ttl));
        assert!(!is_codex_idle_expired(true, 0, Duration::from_secs(1200), ttl));
    }
}
