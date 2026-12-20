use clap::{Parser, Subcommand};
use dive_action::fake_backends;
use dive_governance::{AuditSink, LocalGovernance};
use dive_model::FakeProvider;
use dive_runtime::{Brain, RunStatus, Session};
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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Commands::Smoke => run_smoke().await,
    }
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
