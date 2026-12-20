use clap::{Parser, Subcommand};
use dive_action::fake_backends;
use dive_governance::{AuditSink, LocalGovernance};
use dive_model::{FakeProvider, ProviderConfig, build_provider};
use dive_runtime::{Brain, RunStatus, Session, safe_command_summary};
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
    /// Run a single planning request using MATEDIVE_* env vars or --fake offline mode.
    Plan {
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        fake: bool,
        #[arg(long, default_value_t = 4)]
        max_turns: u32,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Commands::Smoke => run_smoke().await,
        Commands::Plan { prompt, fake, max_turns } => run_plan(&prompt, fake, max_turns).await,
    }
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
