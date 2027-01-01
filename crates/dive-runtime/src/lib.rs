//! MateDive Agent Harness runtime orchestrating Channel 1 (instant commands),
//! Channel 3 (streaming planner loop), 4 operating modes, `SafetyGate`, and `Governance`.

pub mod approval;
pub mod connect;
pub mod context;
pub mod diagnostics;
pub mod guards;
pub mod harness;
pub mod history;
pub mod instant;
pub mod journal;
pub mod mcp;
pub mod memory;
pub mod notes;
pub mod prompt;
pub mod session;
pub mod tasks;

pub use approval::{
    ApprovalError, ApprovalStore, ApprovalWaiter, PendingApproval, PendingApprovalView,
};
pub use connect::{AgentHost, ConnectOutcome, ConnectReport, connect_host};
pub use context::{ContextMemory, ContextStats};
pub use diagnostics::{
    DiagnosticCheck, DiagnosticReport, DiagnosticStatus, format_diagnostic_text,
    run_core_diagnostics,
};
pub use guards::{
    BatchLoopVerdict, BudgetGuard, DEFAULT_PROGRESS_STALL_LIMIT,
    DEFAULT_PROGRESSIVE_NAV_HARD_LIMIT, DEFAULT_PROGRESSIVE_NAV_WARN_TURNS,
    DEFAULT_REPEAT_ACTION_LIMIT, DEFAULT_REPEAT_CLICK_TOLERANCE_PX, ProgressGuard, RepeatGuard,
    is_progressive_nav_command,
};
pub use harness::{
    Brain, BusyGuard, ConfirmHandler, HarnessEvent, HarnessObserver, MAX_MUTATING_PER_TURN,
    RunReport, RunStatus, TaskDelegator, safe_command_summary,
};
pub use history::{RunHistoryEntry, RunHistoryStore};
pub use instant::match_instant;
pub use journal::{HeldJournal, MAX_JOURNAL_BYTES};
pub use mcp::{McpTaskRecord, SessionMcpHandler};
pub use memory::{
    MAX_SESSION_ANCHORS_PER_TURN, MAX_SESSION_MEMORY_PROMPT_BYTES, MAX_SESSION_MEMORY_TURNS,
    SESSION_MEMORY_TTL, SessionAnchor, SessionMemory, SessionTurnEntry,
};
pub use notes::{AppNote, AppNotesStore, normalize_app_key};
pub use prompt::build_system_prompt;
pub use session::{
    MAX_CLIPBOARD_READBACK_BYTES, RuntimeStatus, Session, UserInkRegion, UserInkStroke,
    sanitize_clipboard_readback,
};
pub use tasks::{SteeringQueue, TaskManager, TaskStatus, TaskSummary};
