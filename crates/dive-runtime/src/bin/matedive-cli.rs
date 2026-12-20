use clap::{Parser, Subcommand};
use dive_action::fake_backends;
use dive_governance::{AuditSink, LocalGovernance};
use dive_mcp::{McpServerConfig, handle_jsonrpc_line, spawn_mcp_http};
use dive_model::{FakeProvider, LocalDecider, ProviderConfig, build_provider};
use dive_runtime::{
    Brain, RunStatus, Session, SessionMcpHandler, format_diagnostic_text, run_core_diagnostics,
    safe_command_summary,
};
use std::io::BufRead;
use std::net::SocketAddr;
use std::sync::Arc;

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
                eprintln!("matedive-cli mcp provider disabled: {err}");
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
