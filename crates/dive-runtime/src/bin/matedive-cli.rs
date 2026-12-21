use clap::{Parser, Subcommand};
use dive_action::{HeldState, fake_backends, plan_command};
use dive_governance::{AuditSink, LocalGovernance};
use dive_mcp::{McpServerConfig, handle_jsonrpc_line, spawn_mcp_http};
use dive_model::{FakeProvider, LocalDecider, ProviderConfig, build_provider};
use dive_protocol::{
    Command, Mode, Platform, Point,
    command::{LineError, ParseContext},
    parse_line,
};
use dive_runtime::{
    AgentHost, Brain, RunStatus, Session, SessionMcpHandler, connect_host, format_diagnostic_text,
    run_core_diagnostics, safe_command_summary,
};
use dive_safety::{GateConfig, GateContext, SafetyGate, Verdict, redact};
use serde::Serialize;
use std::collections::VecDeque;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const MAX_REPLAY_BYTES: usize = 256 * 1024;
const MAX_REPLAY_LINES: usize = 2_000;

#[derive(Parser)]
#[command(name = "matedive-cli", version, about = "MateDive Rust Agent Harness CLI")]
struct Cli {
    #[command(subcommand)]
    cmd: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run an offline end-to-end closed-loop smoke verification on fake backends.
    Smoke,
    /// Run built-in offline self-tests and print a redacted diagnostic health report.
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Run a single planning request using MATEDIVE_* env vars or --fake offline mode.
    Plan {
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        fake: bool,
        #[arg(long, default_value_t = 4)]
        max_turns: u32,
    },
    /// Offline dry-run & safety audit for a command script (file or stdin).
    /// Performs zero OS input, capture, or network egress.
    Replay {
        /// Script path (omit or pass `-` to read from stdin).
        file: Option<PathBuf>,
        #[arg(long, default_value = "dry-run")]
        mode: String,
        #[arg(long)]
        drive_consent: bool,
        #[arg(long)]
        json: bool,
    },
    /// Run the 9-tool MateDive MCP JSON-RPC 2.0 server over stdio or loopback HTTP.
    Mcp {
        #[arg(long)]
        stdio: bool,
        #[arg(long)]
        http: Option<String>,
    },
    /// Register (or remove) MateDive's stdio MCP entry in a coding-agent host config.
    Connect {
        /// Target host (`claude-code`, `codex`, `opencode`, `cursor`, `antigravity`).
        host: AgentHost,
        /// Remove only the `matedive` MCP entry instead of adding/updating it.
        #[arg(long)]
        disconnect: bool,
        /// Preview outcome without writing to disk.
        #[arg(long)]
        dry_run: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
        /// Override target host configuration file path.
        #[arg(long)]
        config: Option<PathBuf>,
        /// Override `matedive-cli` binary path written into host config.
        #[arg(long)]
        binary: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Commands::Smoke => run_smoke().await,
        Commands::Doctor { json } => run_doctor(json),
        Commands::Plan { prompt, fake, max_turns } => run_plan(&prompt, fake, max_turns).await,
        Commands::Replay { file, mode, drive_consent, json } => {
            run_replay(file.as_deref(), &mode, drive_consent, json)
        }
        Commands::Mcp { stdio, http } => run_mcp(stdio, http).await,
        Commands::Connect { host, disconnect, dry_run, json, config, binary } => {
            run_connect(host, disconnect, dry_run, json, config.as_deref(), binary.as_deref())
        }
    }
}

fn run_connect(
    host: AgentHost,
    disconnect: bool,
    dry_run: bool,
    json: bool,
    config: Option<&Path>,
    binary: Option<&Path>,
) -> anyhow::Result<()> {
    let bin_path = match binary {
        Some(p) => p.to_path_buf(),
        None => std::env::current_exe()?,
    };
    let report =
        connect_host(host, &bin_path, config, disconnect, dry_run).map_err(anyhow::Error::msg)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let mode_label = if report.dry_run { " (dry-run)" } else { "" };
        println!(
            "matedive-cli connect {}: {:?}{} -> {}",
            report.host.as_str(),
            report.outcome,
            mode_label,
            report.path.display()
        );
    }
    Ok(())
}

fn parse_budget_limit_env() -> Option<u64> {
    std::env::var("MATEDIVE_MAX_BUDGET_MICRO_USD").ok().and_then(|v| v.trim().parse::<u64>().ok())
}

fn is_stop_tool_call(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line)
        .is_ok_and(|v| v["method"] == "tools/call" && v["params"]["name"] == "matedive_stop")
}

#[derive(Default)]
struct LineReaderState {
    buf: Vec<u8>,
    exceeded: bool,
}

/// Cancel-safe bounded line reader: partial bytes consumed before cancellation remain in `state`.
async fn read_bounded_line_async(
    reader: &mut (impl AsyncBufReadExt + Unpin),
    state: &mut LineReaderState,
    max_line: usize,
) -> std::io::Result<Option<Result<String, &'static str>>> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if !state.exceeded {
                if state.buf.len() + take > max_line {
                    state.exceeded = true;
                } else {
                    state.buf.extend_from_slice(&available[..take]);
                }
            }
            reader.consume(take);
            break;
        }
        let len = available.len();
        if !state.exceeded {
            if state.buf.len() + len > max_line {
                state.exceeded = true;
            } else {
                state.buf.extend_from_slice(available);
            }
        }
        reader.consume(len);
    }
    if state.buf.is_empty() && !state.exceeded {
        return Ok(None);
    }
    let exceeded = state.exceeded;
    let buf = std::mem::take(&mut state.buf);
    state.exceeded = false;
    if exceeded {
        return Ok(Some(Err("oversized")));
    }
    match String::from_utf8(buf) {
        Ok(s) => Ok(Some(Ok(s))),
        Err(_) => Ok(Some(Err("utf8"))),
    }
}

async fn write_json_line(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    val: &serde_json::Value,
) -> anyhow::Result<()> {
    writer.write_all(format!("{val}\n").as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

async fn serve_mcp_stdio_async(
    handler: Arc<dyn dive_mcp::McpHandler>,
    reader: impl tokio::io::AsyncRead + Unpin,
    mut writer: impl tokio::io::AsyncWrite + Unpin,
) -> anyhow::Result<()> {
    let mut reader = BufReader::new(reader);
    let mut line_state = LineReaderState::default();
    let max_line = dive_mcp::MAX_MCP_BODY_BYTES + 2;
    let mut queued: VecDeque<String> = VecDeque::new();
    let mut eof = false;

    loop {
        let next_line = match queued.pop_front() {
            Some(line) => line,
            None if eof => break,
            None => match read_bounded_line_async(&mut reader, &mut line_state, max_line).await? {
                None => break,
                Some(Err("oversized")) => {
                    write_json_line(
                        &mut writer,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": serde_json::Value::Null,
                            "error": { "code": -32600, "message": "Request exceeded max size" }
                        }),
                    )
                    .await?;
                    continue;
                }
                Some(Err(_)) => {
                    write_json_line(
                        &mut writer,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": serde_json::Value::Null,
                            "error": { "code": -32700, "message": "Parse error" }
                        }),
                    )
                    .await?;
                    continue;
                }
                Some(Ok(s)) => s,
            },
        };

        // Preemptively execute incoming `matedive_stop` calls while another request awaits.
        // Never pause reads on full queue so urgent `matedive_stop` cannot be starved.
        let active = handle_jsonrpc_line(handler.as_ref(), &next_line);
        tokio::pin!(active);
        let resp = loop {
            tokio::select! {
                biased;
                res = &mut active => break res,
                incoming = read_bounded_line_async(&mut reader, &mut line_state, max_line), if !eof => {
                    match incoming? {
                        None => eof = true,
                        Some(Err("oversized")) => {
                            write_json_line(
                                &mut writer,
                                &serde_json::json!({
                                    "jsonrpc": "2.0",
                                    "id": serde_json::Value::Null,
                                    "error": { "code": -32600, "message": "Request exceeded max size" }
                                }),
                            )
                            .await?;
                        }
                        Some(Err(_)) => {
                            write_json_line(
                                &mut writer,
                                &serde_json::json!({
                                    "jsonrpc": "2.0",
                                    "id": serde_json::Value::Null,
                                    "error": { "code": -32700, "message": "Parse error" }
                                }),
                            )
                            .await?;
                        }
                        Some(Ok(s)) => {
                            if is_stop_tool_call(&s) {
                                if let Some(stop_resp) = handle_jsonrpc_line(handler.as_ref(), &s).await {
                                    writer.write_all(format!("{stop_resp}\n").as_bytes()).await?;
                                    writer.flush().await?;
                                }
                            } else if queued.len() >= 32 {
                                let req_id = serde_json::from_str::<serde_json::Value>(&s)
                                    .ok()
                                    .and_then(|v| v.get("id").cloned())
                                    .unwrap_or(serde_json::Value::Null);
                                write_json_line(
                                    &mut writer,
                                    &serde_json::json!({
                                        "jsonrpc": "2.0",
                                        "id": req_id,
                                        "error": { "code": -32000, "message": "Request queue full" }
                                    }),
                                )
                                .await?;
                            } else {
                                queued.push_back(s);
                            }
                        }
                    }
                }
            }
        };
        if let Some(reply) = resp {
            writer.write_all(format!("{reply}\n").as_bytes()).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

async fn run_mcp(stdio: bool, http: Option<String>) -> anyhow::Result<()> {
    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov));
    if let Some(limit) = parse_budget_limit_env() {
        session.set_budget_limit_micro_usd(Some(limit));
    }
    let mut mcp_handler = SessionMcpHandler::new(session, Arc::new(LocalDecider));
    if let Some(cfg) = ProviderConfig::from_env() {
        match build_provider(cfg) {
            Ok(provider) => {
                mcp_handler = mcp_handler.with_provider(provider);
            }
            Err(err) => {
                eprintln!(
                    "matedive-cli mcp provider disabled: {}",
                    dive_safety::error_text(&err.to_string(), &[])
                );
            }
        }
    }
    let handler: Arc<dyn dive_mcp::McpHandler> = Arc::new(mcp_handler);
    if let Some(bind_str) = http {
        let bind: SocketAddr = bind_str.parse()?;
        let token = std::env::var("MATEDIVE_MCP_TOKEN")
            .map_err(|_| anyhow::anyhow!("MATEDIVE_MCP_TOKEN (>= 32 chars) required for --http"))?;
        let (addr, handle) = spawn_mcp_http(McpServerConfig { bind, bearer_token: token }, handler)
            .await
            .map_err(anyhow::Error::msg)?;
        eprintln!("matedive-cli mcp listening on http://{addr}/mcp");
        tokio::signal::ctrl_c().await?;
        handle.abort();
        return Ok(());
    }
    if stdio {
        return serve_mcp_stdio_async(handler, tokio::io::stdin(), tokio::io::stdout()).await;
    }
    Err(anyhow::anyhow!("pass --stdio or --http 127.0.0.1:PORT"))
}

async fn run_plan(prompt: &str, fake: bool, max_turns: u32) -> anyhow::Result<()> {
    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov));
    if let Some(limit) = parse_budget_limit_env() {
        session.set_budget_limit_micro_usd(Some(limit));
    }
    let provider: Arc<dyn dive_model::Provider> = if fake {
        Arc::new(FakeProvider::scripted(vec![
            "say \"Planning task\"\ndone \"offline fake plan complete\"\n".to_string(),
        ]))
    } else {
        let cfg = ProviderConfig::from_env().ok_or_else(|| {
            anyhow::anyhow!(
                "set MATEDIVE_PROVIDER and MATEDIVE_MODEL (or pass --fake for offline mode)"
            )
        })?;
        build_provider(cfg).map_err(anyhow::Error::msg)?
    };
    let brain =
        Brain::new(session, provider, max_turns).with_decider(Arc::new(dive_model::LocalDecider));
    let rep = brain.run(prompt).await.map_err(anyhow::Error::msg)?;
    println!(
        "matedive-cli plan status={:?} instant={} turns={} cmds={}",
        rep.status,
        rep.used_instant_channel,
        rep.turns,
        rep.records.len()
    );
    for rec in &rep.records {
        println!(
            "  - {} verdict={:?} executed={}",
            safe_command_summary(&rec.command),
            rec.verdict,
            rec.executed
        );
    }
    Ok(())
}

fn run_doctor(json: bool) -> anyhow::Result<()> {
    let report = run_core_diagnostics(Vec::new());
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", format_diagnostic_text(&report));
    }
    if !report.ok {
        anyhow::bail!("one or more diagnostic checks failed");
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ReplayLineResult {
    line: usize,
    verdict: String,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ReplayReport {
    mode: String,
    ok: bool,
    allow_count: usize,
    confirm_count: usize,
    deny_count: usize,
    parse_error_count: usize,
    results: Vec<ReplayLineResult>,
}

fn parse_replay_mode(raw: &str) -> anyhow::Result<Mode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dry-run" | "dryrun" => Ok(Mode::DryRun),
        "guide" => Ok(Mode::Guide),
        "background" => Ok(Mode::Background),
        "drive" => Ok(Mode::Drive),
        other => anyhow::bail!(
            "unsupported replay mode `{other}` (expected dry-run, guide, background, or drive)"
        ),
    }
}

fn sanitize_replay_text(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '\u{00AD}'
                        | '\u{034F}'
                        | '\u{061C}'
                        | '\u{180E}'
                        | '\u{200B}'..='\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2060}'..='\u{2069}'
                        | '\u{3164}'
                        | '\u{FE00}'..='\u{FE0F}'
                        | '\u{FEFF}'
                )
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    let redacted = redact(&cleaned, &[]);
    let collapsed = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(240).collect()
}

fn safe_parse_error_reason(err: &LineError) -> String {
    match err {
        LineError::Empty => "empty line".to_string(),
        LineError::UnknownVerb(_) => "unknown command verb".to_string(),
        LineError::InvalidArgs { .. } => "invalid arguments".to_string(),
        LineError::UnterminatedQuote => "unterminated quoted string".to_string(),
        LineError::OutOfBounds { w, h, .. } => {
            format!("coordinate out of bounds for frame {w}x{h}")
        }
        LineError::UnknownElement(_) => "unknown element reference".to_string(),
        LineError::DisabledElement(_) => "element is disabled".to_string(),
    }
}

fn read_replay_source(path: Option<&Path>) -> anyhow::Result<String> {
    let mut bytes = Vec::new();
    match path {
        None => {
            std::io::stdin().lock().take(MAX_REPLAY_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        }
        Some(p) if p == Path::new("-") => {
            std::io::stdin().lock().take(MAX_REPLAY_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        }
        Some(p) => {
            let meta = std::fs::symlink_metadata(p)?;
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                anyhow::bail!("refusing to read symlink or non-regular replay file");
            }
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let f = opts.open(p)?;
            let fmeta = f.metadata()?;
            if !fmeta.file_type().is_file() {
                anyhow::bail!("refusing to read non-regular replay file");
            }
            if fmeta.len() > MAX_REPLAY_BYTES as u64 {
                anyhow::bail!(
                    "replay input exceeds maximum allowed size ({MAX_REPLAY_BYTES} bytes)"
                );
            }
            f.take(MAX_REPLAY_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        }
    }
    if bytes.len() > MAX_REPLAY_BYTES {
        anyhow::bail!("replay input exceeds maximum allowed size ({MAX_REPLAY_BYTES} bytes)");
    }
    if bytes.contains(&0) {
        anyhow::bail!("replay input must not contain NUL bytes");
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("replay input must be valid UTF-8"))?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_string();
    if text.replace("\r\n", "\n").contains('\r') {
        anyhow::bail!("replay input must not contain standalone CR line breaks");
    }
    Ok(text)
}

fn replay_script(script: &str, mode: Mode, drive_consent: bool) -> anyhow::Result<ReplayReport> {
    let script = script.strip_prefix('\u{FEFF}').unwrap_or(script);
    if script.replace("\r\n", "\n").contains('\r') {
        anyhow::bail!("replay script must not contain standalone CR line breaks");
    }
    if script.contains('\0') {
        anyhow::bail!("replay script must not contain NUL bytes");
    }
    let ctx_parse = ParseContext::new(1280, 800, Platform::current());
    let gate = SafetyGate::new();
    let cfg = GateConfig::default();
    let mut held = HeldState::default();
    let mut results = Vec::new();
    let mut allow_count = 0usize;
    let mut confirm_count = 0usize;
    let mut deny_count = 0usize;
    let mut parse_error_count = 0usize;
    let mut evaluated = 0usize;

    for (idx, raw_line) in script.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        evaluated += 1;
        if evaluated > MAX_REPLAY_LINES {
            anyhow::bail!("replay script exceeds maximum line limit ({MAX_REPLAY_LINES})");
        }
        let line_no = idx + 1;
        match parse_line(trimmed, &ctx_parse) {
            Ok(cmd) => {
                let summary = safe_command_summary(&cmd);
                let held_keys = held.snapshot_keys();
                let gate_ctx = GateContext {
                    mode,
                    drive_consent,
                    private_capture: false,
                    elements: &[],
                    held_keys: &held_keys,
                };
                let (verdict, reason) = match gate.evaluate(&cmd, &gate_ctx, &cfg) {
                    Verdict::Allow => {
                        allow_count += 1;
                        let _ = plan_command(&cmd, &mut held, Point::new(0.0, 0.0));
                        let caveat = if mode == Mode::DryRun && matches!(cmd, Command::Copy { .. })
                        {
                            Some(
                                "note: copy requires confirmation in background/drive and is denied in guide"
                                    .to_string(),
                            )
                        } else {
                            None
                        };
                        ("allow".to_string(), caveat)
                    }
                    Verdict::Confirm { reason } => {
                        confirm_count += 1;
                        ("confirm".to_string(), Some(sanitize_replay_text(&reason)))
                    }
                    Verdict::Deny { reason } => {
                        deny_count += 1;
                        ("deny".to_string(), Some(sanitize_replay_text(&reason)))
                    }
                };
                results.push(ReplayLineResult { line: line_no, verdict, summary, reason });
            }
            Err(err) => {
                parse_error_count += 1;
                results.push(ReplayLineResult {
                    line: line_no,
                    verdict: "parse_error".to_string(),
                    summary: "invalid".to_string(),
                    reason: Some(safe_parse_error_reason(&err)),
                });
            }
        }
    }

    Ok(ReplayReport {
        mode: mode.as_str().to_string(),
        ok: deny_count == 0 && parse_error_count == 0,
        allow_count,
        confirm_count,
        deny_count,
        parse_error_count,
        results,
    })
}

fn run_replay(
    file: Option<&Path>,
    mode_raw: &str,
    drive_consent: bool,
    json: bool,
) -> anyhow::Result<()> {
    let mode = parse_replay_mode(mode_raw)?;
    let script = read_replay_source(file)?;
    let report = replay_script(&script, mode, drive_consent)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "matedive-cli replay mode={} ok={} allow={} confirm={} deny={} parse_error={}",
            report.mode,
            report.ok,
            report.allow_count,
            report.confirm_count,
            report.deny_count,
            report.parse_error_count
        );
        for item in &report.results {
            match &item.reason {
                Some(reason) => {
                    println!(
                        "  L{:>3} [{}] {} — {}",
                        item.line, item.verdict, item.summary, reason
                    );
                }
                None => {
                    println!("  L{:>3} [{}] {}", item.line, item.verdict, item.summary);
                }
            }
        }
    }
    if !report.ok {
        anyhow::bail!(
            "replay audit failed (deny={}, parse_error={})",
            report.deny_count,
            report.parse_error_count
        );
    }
    Ok(())
}

async fn run_smoke() -> anyhow::Result<()> {
    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov.clone()));

    // 1. Channel 1: instant command (zero LLM)
    let provider = Arc::new(FakeProvider::scripted(vec![
        "type #1 \"matedive\"\npress #2\ndone \"search complete\"\n".to_string(),
    ]));
    let brain = Brain::new(session.clone(), provider, 4);
    let instant_rep = brain.run("scroll down").await.map_err(anyhow::Error::msg)?;
    assert!(instant_rep.used_instant_channel);
    assert_eq!(instant_rep.status, RunStatus::Completed);

    // 2. Channel 3: streaming planner task
    let task_rep = brain.run("search for matedive").await.map_err(anyhow::Error::msg)?;
    assert!(!task_rep.used_instant_channel);
    assert_eq!(task_rep.status, RunStatus::Completed);
    assert_eq!(task_rep.records.len(), 3);

    // 3. Safety deny verification (obfuscated rm -rf)
    let deny_brain = Brain::new(
        session.clone(),
        Arc::new(FakeProvider::scripted(vec!["type \"r\\m -rf /tmp/x\"\n".to_string()])),
        2,
    );
    let deny_rep = deny_brain.run("run dangerous command").await.map_err(anyhow::Error::msg)?;
    assert_eq!(deny_rep.status, RunStatus::Denied);

    let audit_count = gov.recent(100).await.len();
    println!(
        "matedive-cli smoke OK | instant=pass | planner=pass ({} cmds) | safety_deny=pass | audit_events={audit_count}",
        task_rep.records.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_audits_modes_blocks_obfuscated_denies_and_redacts_secrets() {
        let benign = "# comment\nscroll 640 400 0 -120\ntype \"sk-proj-1234567890abcdefghijklmnopqrstuvwxyz\"\ndone \"ok\"\n";
        let rep = replay_script(benign, Mode::DryRun, false).unwrap();
        assert!(rep.ok);
        assert_eq!(rep.allow_count, 3);
        assert_eq!(rep.deny_count, 0);
        let json = serde_json::to_string(&rep).unwrap();
        assert!(
            !json.contains("sk-proj-1234567890"),
            "raw secret must never appear in replay JSON"
        );

        // Guide mode denies mutating click.
        let guide_rep = replay_script("click 100 100\nsay \"hi\"\n", Mode::Guide, false).unwrap();
        assert!(!guide_rep.ok);
        assert_eq!(guide_rep.deny_count, 1);
        assert_eq!(guide_rep.allow_count, 1);

        // Drive without consent denies; Drive with consent still hard-denies obfuscated rm -rf.
        let no_consent = replay_script("type \"r\\m -rf /tmp/x\"\n", Mode::Drive, false).unwrap();
        assert!(!no_consent.ok);
        assert_eq!(no_consent.deny_count, 1);

        let with_consent = replay_script("type \"r\\m -rf /tmp/x\"\n", Mode::Drive, true).unwrap();
        assert!(!with_consent.ok);
        assert_eq!(with_consent.deny_count, 1);

        // Invalid syntax increments parse_error_count without echoing raw secret tokens.
        let bad = replay_script(
            "opaque_raw_secret_xyz123 1 2 3\nopen opaque_raw_secret_xyz123://foo\npress opaque_raw_secret_xyz123\n",
            Mode::DryRun,
            false,
        )
        .unwrap();
        assert!(!bad.ok);
        assert_eq!(bad.parse_error_count, 3);
        let bad_json = serde_json::to_string(&bad).unwrap();
        assert!(
            !bad_json.contains("opaque_raw_secret_xyz123"),
            "parse_error reasons must be fixed categories"
        );

        // Held modifiers propagate across lines on Allow and trigger shortcut checks.
        let held_rep =
            replay_script("hold command\npress w\ntype \"q\"\nrelease all\n", Mode::Drive, true)
                .unwrap();
        assert_eq!(held_rep.results[0].verdict, "allow");
        assert_eq!(held_rep.results[1].verdict, "confirm");
        assert!(held_rep.results[1].reason.as_deref().unwrap_or("").contains("close/quit"));
        assert_eq!(held_rep.results[2].verdict, "confirm");
        assert!(held_rep.results[2].reason.as_deref().unwrap_or("").contains("modifier"));
        assert_eq!(held_rep.results[3].verdict, "allow");

        // Denied hold must not mutate simulated held state.
        let guide_hold = replay_script("hold command\ntype \"q\"\n", Mode::Guide, false).unwrap();
        assert_eq!(guide_hold.results[0].verdict, "deny");
        assert_eq!(guide_hold.results[1].verdict, "deny");

        // Copy emits a DryRun caveat and requires confirmation in Background.
        let copy_dry = replay_script("copy 10 10 200 100\n", Mode::DryRun, false).unwrap();
        assert!(copy_dry.ok);
        assert!(copy_dry.results[0].reason.as_deref().unwrap_or("").contains("confirmation"));
        let copy_bg = replay_script("copy 10 10 200 100\n", Mode::Background, false).unwrap();
        assert!(copy_bg.ok);
        assert_eq!(copy_bg.confirm_count, 1);
    }

    #[test]
    fn replay_strips_bom_and_rejects_cr_and_nul() {
        let with_bom = "\u{FEFF}done \"ok\"\n";
        let rep = replay_script(with_bom, Mode::DryRun, false).unwrap();
        assert!(rep.ok);
        assert_eq!(rep.allow_count, 1);

        assert!(replay_script("say \"a\"\rdone \"b\"\n", Mode::DryRun, false).is_err());
        assert!(replay_script("say \"a\0b\"\n", Mode::DryRun, false).is_err());

        let dir =
            std::env::temp_dir().join(format!("matedive-replay-bytes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let bom_path = dir.join("bom.txt");
        std::fs::write(&bom_path, b"\xEF\xBB\xBFdone \"ok\"\n").unwrap();
        assert_eq!(read_replay_source(Some(&bom_path)).unwrap(), "done \"ok\"\n");

        let nul_path = dir.join("nul.txt");
        std::fs::write(&nul_path, b"done \"ok\"\0\n").unwrap();
        assert!(read_replay_source(Some(&nul_path)).is_err());

        let cr_path = dir.join("cr.txt");
        std::fs::write(&cr_path, b"say \"a\"\rdone \"b\"\n").unwrap();
        assert!(read_replay_source(Some(&cr_path)).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_rejects_oversized_and_symlink_files() {
        let dir = std::env::temp_dir().join(format!("matedive-replay-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let big_path = dir.join("big.txt");
        std::fs::write(&big_path, vec![b'a'; MAX_REPLAY_BYTES + 1]).unwrap();
        assert!(read_replay_source(Some(&big_path)).is_err());

        #[cfg(unix)]
        {
            let target = dir.join("ok.txt");
            let sym = dir.join("sym.txt");
            std::fs::write(&target, "done \"ok\"\n").unwrap();
            std::os::unix::fs::symlink(&target, &sym).unwrap();
            assert!(read_replay_source(Some(&sym)).is_err());
        }

        let many_lines = "wait 1\n".repeat(MAX_REPLAY_LINES + 1);
        assert!(replay_script(&many_lines, Mode::DryRun, false).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mcp_stdio_preempts_matedive_stop_while_request_is_blocked() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct PreemptHandler {
            stopped: AtomicBool,
            stop_notify: tokio::sync::Notify,
        }
        #[async_trait::async_trait]
        impl dive_mcp::McpHandler for PreemptHandler {
            async fn call_tool(
                &self,
                name: &str,
                _args: serde_json::Value,
            ) -> Result<serde_json::Value, dive_mcp::McpToolError> {
                if name == "matedive_stop" {
                    self.stopped.store(true, Ordering::SeqCst);
                    self.stop_notify.notify_waiters();
                    return Ok(serde_json::json!({ "stopped": true }));
                }
                self.stop_notify.notified().await;
                Ok(serde_json::json!({ "unblocked_by_stop": self.stopped.load(Ordering::SeqCst) }))
            }
        }

        let handler = Arc::new(PreemptHandler {
            stopped: AtomicBool::new(false),
            stop_notify: tokio::sync::Notify::new(),
        });
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"matedive_observe\",\"arguments\":{}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"matedive_stop\",\"arguments\":{}}}\n"
        );
        let mut out = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            serve_mcp_stdio_async(handler.clone(), input.as_bytes(), &mut out),
        )
        .await
        .expect("stdio loop must preempt matedive_stop instead of deadlocking")
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<serde_json::Value> =
            text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2, "got: {text}");
        assert_eq!(lines[0]["id"], 2, "matedive_stop must preempt id=1: {text}");
        assert_eq!(lines[0]["result"]["isError"], false);
        assert!(
            lines[0]["result"]["content"][0]["text"].as_str().unwrap().contains("\"stopped\":true")
        );
        assert_eq!(lines[1]["id"], 1);
        assert!(
            lines[1]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("\"unblocked_by_stop\":true")
        );
    }

    #[tokio::test]
    async fn mcp_stdio_preserves_partial_line_across_select_cancellation() {
        use tokio::io::AsyncWriteExt;
        struct QuickHandler;
        #[async_trait::async_trait]
        impl dive_mcp::McpHandler for QuickHandler {
            async fn call_tool(
                &self,
                name: &str,
                _args: serde_json::Value,
            ) -> Result<serde_json::Value, dive_mcp::McpToolError> {
                if name == "matedive_observe" {
                    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                }
                Ok(serde_json::json!({ "ok": name }))
            }
        }

        let (mut client, server) = tokio::io::duplex(4096);
        let mut out = Vec::new();
        let server_task = tokio::spawn(async move {
            serve_mcp_stdio_async(Arc::new(QuickHandler), server, &mut out).await.unwrap();
            out
        });

        client
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"matedive_observe\",\"arguments\":{}}}\n")
            .await
            .unwrap();
        // Send first half of line 2 while request 1 is sleeping, then second half after request 1 finishes.
        client
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",")
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        client
            .write_all(b"\"params\":{\"name\":\"matedive_tasks\",\"arguments\":{}}}\n")
            .await
            .unwrap();
        drop(client);

        let out = server_task.await.unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<serde_json::Value> =
            text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2, "got: {text}");
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[1]["id"], 2);
        assert_eq!(lines[1]["result"]["isError"], false);
    }
}
