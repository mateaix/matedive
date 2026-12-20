use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use std::process::Command;

#[derive(Parser)]
#[command(name = "xtask", about = "MateDive workspace automation")]
struct Cli {
    #[command(subcommand)]
    cmd: Task,
}

#[derive(Subcommand)]
enum Task {
    Check,
    Test,
    E2e,
    Bench,
    Smoke,
    VerifySchemas,
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program).args(args).status()?;
    if !status.success() {
        bail!("command failed: {program} {}", args.join(" "));
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Task::Check => {
            run("cargo", &["fmt", "--all", "--", "--check"])?;
            run("cargo", &["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"])?;
        }
        Task::Test => run("cargo", &["test", "--workspace"])?,
        Task::E2e => run("cargo", &["test", "-p", "matedive-e2e"])?,
        Task::Bench => run(
            "cargo",
            &["bench", "-p", "matedive-benchmarks", "--bench", "hot_paths", "--", "--quick"],
        )?,
        Task::Smoke => {
            run("cargo", &["run", "-p", "dive-runtime", "--bin", "matedive-cli", "--", "smoke"])?
        }
        Task::VerifySchemas => {
            run("cargo", &["test", "-p", "dive-protocol", "--test", "schema_spec"])?;
            run("cargo", &["test", "-p", "dive-governance", "--test", "governance_spi"])?;
        }
    }
    Ok(())
}
