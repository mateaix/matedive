//! Typed MCP tool registry (9 tools matching Freefall parity) and constant-time
//! loopback bearer token validation (full `rmcp` stdio/HTTP server arrives in R7).

use serde::{Deserialize, Serialize};

pub const MIN_TOKEN_LEN: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolDef {
    pub name: &'static str,
    pub description: &'static str,
}

pub fn registered_tools() -> Vec<McpToolDef> {
    vec![
        McpToolDef {
            name: "matedive_observe",
            description: "Return latest screen frame and session state.",
        },
        McpToolDef {
            name: "matedive_run_task",
            description: "Start an asynchronous planner task.",
        },
        McpToolDef {
            name: "matedive_task_status",
            description: "Query status and outcome of a task.",
        },
        McpToolDef {
            name: "matedive_tasks",
            description: "List all tasks in the current session.",
        },
        McpToolDef {
            name: "matedive_act",
            description: "Execute validated command lines through SafetyGate.",
        },
        McpToolDef {
            name: "matedive_point",
            description: "Point to a semantic target via overlay.",
        },
        McpToolDef {
            name: "matedive_decide",
            description: "Evaluate decision questions on the latest frame.",
        },
        McpToolDef {
            name: "matedive_stop",
            description: "Cancel active tasks and reset state safely.",
        },
        McpToolDef {
            name: "matedive_set_mode",
            description: "Switch mode while idle (subject to consent).",
        },
    ]
}

pub fn is_valid_token_format(token: &str) -> bool {
    token.len() >= MIN_TOKEN_LEN && token.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Constant-time byte comparison to prevent timing side-channels on MCP HTTP auth.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_nine_tools_and_validates_tokens() {
        assert_eq!(registered_tools().len(), 9);
        assert!(!is_valid_token_format("short"));
        let good = "a".repeat(32);
        assert!(is_valid_token_format(&good));
        assert!(constant_time_eq(&good, &good));
        assert!(!constant_time_eq(&good, &"b".repeat(32)));
    }
}
