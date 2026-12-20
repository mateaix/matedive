//! MateDive Agent Harness runtime orchestrating Channel 1 (instant commands),
//! Channel 3 (streaming planner loop), 4 operating modes, `SafetyGate`, and `Governance`.

pub mod harness;
pub mod instant;
pub mod prompt;
pub mod session;

pub use harness::{
    Brain, HarnessEvent, HarnessObserver, RunReport, RunStatus, safe_command_summary,
};
pub use instant::match_instant;
pub use prompt::build_system_prompt;
pub use session::{RuntimeStatus, Session};
