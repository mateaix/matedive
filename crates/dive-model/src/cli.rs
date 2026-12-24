//! Multimodal CLI provider adapter (`codex`, `claude`, `gemini`).
//!
//! Security & privacy invariants:
//! - Strictly allowlists `cli://codex`, `cli://claude`, and `cli://gemini` (never arbitrary commands).
//! - Runs every CLI in a fresh `0o700` empty temporary directory with read-only / tool-disabled flags
//!   so the CLI acts purely as a VLM planner and never executes shell commands or modifies local files.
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
use std::collections::VecDeque;
use std::hash::{BuildHasher, RandomState};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use url::Url;

const CLI_PROBE_TIMEOUT: Duration = Duration::from_millis(1200);
const MAX_STDERR_BYTES: usize = 4096;
const MAX_STDOUT_LINE_BYTES: usize = 2 * 1024 * 1024;
const MAX_MODEL_NAME_LEN: usize = 128;
const PURE_VLM_FOOTER: &str = "IMPORTANT: Do NOT call any tools, shell commands, or file operations. Reply ONLY with MateDive command lines following the system instructions above.";

static SANDBOX_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliTool {
    Codex,
    Claude,
    Gemini,
}

impl CliTool {
    pub const ALL: [Self; 3] = [Self::Codex, Self::Claude, Self::Gemini];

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
            _ => Err(ProviderError::Fatal(
                "unsupported CLI provider; expected cli://codex, cli://claude, or cli://gemini"
                    .to_string(),
            )),
        }
    }

    pub fn uri(self) -> &'static str {
        match self {
            Self::Codex => "cli://codex",
            Self::Claude => "cli://claude",
            Self::Gemini => "cli://gemini",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
        }
    }

    pub fn preset_id(self) -> &'static str {
        match self {
            Self::Codex => "codex-cli",
            Self::Claude => "claude-cli",
            Self::Gemini => "gemini-cli",
        }
    }

    pub fn binary_name(self) -> &'static str {
        self.as_str()
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI",
            Self::Claude => "Claude Code CLI",
            Self::Gemini => "Gemini CLI",
        }
    }

    pub fn default_coordinate_space(self) -> CoordinateSpace {
        match self {
            Self::Codex | Self::Claude => CoordinateSpace::Pixel,
            Self::Gemini => CoordinateSpace::Norm1000,
        }
    }

    pub fn install_hint(self) -> &'static str {
        match self {
            Self::Codex => "Install Codex CLI (`npm i -g @openai/codex`) and run `codex login`.",
            Self::Claude => {
                "Install Claude Code CLI (`npm i -g @anthropic-ai/claude-code`) and sign in."
            }
            Self::Gemini => "Install Gemini CLI (`npm i -g @google/gemini-cli`) and sign in.",
        }
    }

    pub fn login_hint(self) -> &'static str {
        match self {
            Self::Codex => "Run `codex login` in Terminal to authenticate.",
            Self::Claude => "Run `claude auth login` in Terminal to authenticate.",
            Self::Gemini => "Run `gemini` in Terminal once to sign in, or set GEMINI_API_KEY.",
        }
    }

    pub fn curated_models(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["default", "gpt-5.4", "gpt-5-codex"],
            Self::Claude => &["default", "claude-sonnet-4-5", "claude-opus-4-5"],
            Self::Gemini => &["default", "gemini-2.5-flash", "gemini-2.5-pro"],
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
    let bin = tool.binary_name();
    for dir in cli_search_dirs() {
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
    None
}

async fn resolve_cli_binary_async(tool: CliTool) -> Option<PathBuf> {
    tokio::task::spawn_blocking(move || resolve_cli_binary(tool)).await.ok().flatten()
}

async fn non_empty_file_async(path: PathBuf) -> bool {
    tokio::task::spawn_blocking(move || non_empty_file(&path)).await.unwrap_or(false)
}

fn non_empty_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

fn has_non_empty_env(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| !v.trim().is_empty())
}

async fn probe_version(bin: &Path) -> Option<String> {
    let mut cmd = Command::new(bin);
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
    }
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
    let (codex, claude, gemini) = tokio::join!(
        discover_single_cli(CliTool::Codex),
        discover_single_cli(CliTool::Claude),
        discover_single_cli(CliTool::Gemini),
    );
    vec![codex, claude, gemini]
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
                hint: Some("Use cli://codex, cli://claude, or cli://gemini.".to_string()),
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

fn build_cli_args(
    tool: CliTool,
    model: Option<&str>,
    tuning: TuningProfile,
    image_paths: &[PathBuf],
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
                "--verbose".to_string(),
                "--tools".to_string(),
                String::new(),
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

fn parse_tool_jsonl_line(
    tool: CliTool,
    line: &str,
    state: &mut CliParseState,
) -> Result<Vec<StreamChunk>, ProviderError> {
    match tool {
        CliTool::Codex => parse_codex_jsonl_line(line, state),
        CliTool::Claude => parse_claude_jsonl_line(line, state),
        CliTool::Gemini => parse_gemini_jsonl_line(line, state),
    }
}

/// Local CLI provider delegating VLM turns to an already-authenticated `codex`, `claude`,
/// or `gemini` binary running inside an empty `0o700` read-only sandbox.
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

    async fn stream(&self, req: StreamRequest) -> Result<ProviderStream, ProviderError> {
        let bin = resolve_cli_binary_async(self.tool).await.ok_or_else(|| {
            ProviderError::Fatal(format!(
                "{} is not installed. {}",
                self.tool.display_name(),
                self.tool.install_hint()
            ))
        })?;
        let tool = self.tool;
        let images: Vec<_> = req.images.iter().map(|f| f.jpeg.clone()).collect();
        let need_files = matches!(tool, CliTool::Codex | CliTool::Gemini);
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

        let image_hints: Vec<String> = if tool == CliTool::Gemini {
            sandbox
                .files
                .iter()
                .filter_map(|p| p.file_name().map(|n| format!("@{}", n.to_string_lossy())))
                .collect()
        } else {
            Vec::new()
        };
        let prompt = format_cli_prompt(&req, &image_hints);
        let stdin_payload = if tool == CliTool::Claude && !req.images.is_empty() {
            build_claude_stream_json_stdin(&prompt, &req)
        } else {
            prompt
        };
        let args = build_cli_args(
            tool,
            self.model_override.as_deref(),
            self.tuning,
            if tool == CliTool::Codex { &sandbox.files } else { &[] },
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(self.timeout_secs);
        let mut cmd = Command::new(bin);
        cmd.args(&args)
            .current_dir(sandbox.dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| {
            ProviderError::Fatal(format!("failed to start {}: {e}", tool.display_name()))
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            let write_fut = async {
                stdin.write_all(stdin_payload.as_bytes()).await?;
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
}
