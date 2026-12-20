//! MateDive Agent Harness runtime orchestrating Channel 1 (instant commands),
//! Channel 3 (streaming planner loop), 4 operating modes, `SafetyGate`, and `Governance`.

pub mod harness;
pub mod instant;
pub mod session;

pub use harness::{Brain, RunReport, RunStatus};
pub use instant::match_instant;
pub use session::{RuntimeStatus, Session};
