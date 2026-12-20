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
    Brain, RunStatus, Session, SessionMcpHandler, format_diagnostic_text, run_core_diagnostics,
    safe_command_summary,
};
use dive_safety::{GateConfig, GateContext, SafetyGate, Verdict, redact};
use serde::Serialize;
use std::io::{BufRead, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
    }
}

async fn run_mcp(stdio: bool, http: Option<String>) -> anyhow::Result<()> {
    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov));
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
    let handler = Arc::new(mcp_handler);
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
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        let max_line = dive_mcp::MAX_MCP_BODY_BYTES + 2;
        loop {
            let mut buf = Vec::new();
            let mut exceeded = false;
            loop {
                let available = reader.fill_buf()?;
                if available.is_empty() {
                    break;
                }
                if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                    let take = pos + 1;
                    if !exceeded {
                        if buf.len() + take > max_line {
                            exceeded = true;
                        } else {
                            buf.extend_from_slice(&available[..take]);
                        }
                    }
                    reader.consume(take);
                    break;
                }
                let len = available.len();
                if !exceeded {
                    if buf.len() + len > max_line {
                        exceeded = true;
                    } else {
                        buf.extend_from_slice(available);
                    }
                }
                reader.consume(len);
            }
            if buf.is_empty() && !exceeded {
                break;
            }
            if exceeded {
                println!(
                    "{}",
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": serde_json::Value::Null,
                        "error": { "code": -32600, "message": "Request exceeded max size" }
                    })
                );
                continue;
            }
            let Ok(line) = std::str::from_utf8(&buf) else {
                println!(
                    "{}",
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": serde_json::Value::Null,
                        "error": { "code": -32700, "message": "Parse error" }
                    })
                );
                continue;
            };
            if let Some(resp) = handle_jsonrpc_line(handler.as_ref(), line).await {
                println!("{resp}");
            }
        }
        return Ok(());
    }
    Err(anyhow::anyhow!("pass --stdio or --http 127.0.0.1:PORT"))
}

async fn run_plan(prompt: &str, fake: bool, max_turns: u32) -> anyhow::Result<()> {
    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov));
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
}
