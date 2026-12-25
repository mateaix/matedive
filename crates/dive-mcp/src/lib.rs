//! Typed MCP tool registry (9 tools matching Freefall parity), SHA-256 constant-time
//! bearer token verification, `McpHandler` trait, and loopback JSON-RPC 2.0 HTTP/stdio server.

pub mod server;

pub use server::{
    MAX_MCP_BODY_BYTES, MCP_PROTOCOL_VERSION, McpServerConfig, McpServerError, build_mcp_router,
    handle_jsonrpc, handle_jsonrpc_line, spawn_mcp_http,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const MIN_TOKEN_LEN: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpToolDef {
    pub name: &'static str,
    pub description: &'static str,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

#[derive(Debug, Error)]
pub enum McpToolError {
    #[error("invalid tool arguments: {0}")]
    InvalidArgs(String),
    #[error("tool execution denied: {0}")]
    Denied(String),
    #[error("tool execution failed: {0}")]
    Failed(String),
}

#[async_trait]
pub trait McpHandler: Send + Sync {
    async fn call_tool(&self, name: &str, args: Value) -> Result<Value, McpToolError>;
}

pub fn registered_tools() -> Vec<McpToolDef> {
    vec![
        McpToolDef {
            name: "matedive_observe",
            description: "Return latest screen frame metadata and session state (secure fields redacted).",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolDef {
            name: "matedive_run_task",
            description: "Start a tracked task (instant commands execute through SafetyGate).",
            input_schema: json!({
                "type": "object",
                "properties": { "prompt": { "type": "string", "minLength": 1 } },
                "required": ["prompt"],
                "additionalProperties": false
            }),
        },
        McpToolDef {
            name: "matedive_task_status",
            description: "Query status and outcome of a tracked task.",
            input_schema: json!({
                "type": "object",
                "properties": { "task_id": { "type": "string", "minLength": 1 } },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        },
        McpToolDef {
            name: "matedive_tasks",
            description: "List all tracked tasks in the current session.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolDef {
            name: "matedive_act",
            description: "Parse and execute validated command lines strictly through SafetyGate.",
            input_schema: json!({
                "type": "object",
                "properties": { "lines": { "type": "array", "items": { "type": "string" }, "minItems": 1 } },
                "required": ["lines"],
                "additionalProperties": false
            }),
        },
        McpToolDef {
            name: "matedive_point",
            description: "Point to coordinates via the overlay (subject to SafetyGate).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "element": { "type": "integer", "minimum": 1 }
                },
                "required": ["x", "y"],
                "additionalProperties": false
            }),
        },
        McpToolDef {
            name: "matedive_decide",
            description: "Evaluate decision questions using the configured Decider (egress-checked).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "questions": { "type": "array", "items": { "type": "object" }, "minItems": 1 }
                },
                "required": ["text", "questions"],
                "additionalProperties": false
            }),
        },
        McpToolDef {
            name: "matedive_stop",
            description: "Emergency stop active tasks, trigger kill switch, and release inputs.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolDef {
            name: "matedive_set_mode",
            description: "Switch operating mode while idle (subject to Drive consent and policy).",
            input_schema: json!({
                "type": "object",
                "properties": { "mode": { "type": "string", "enum": ["dry-run", "guide", "background", "drive"] } },
                "required": ["mode"],
                "additionalProperties": false
            }),
        },
    ]
}

pub fn is_valid_token_format(token: &str) -> bool {
    token.len() >= MIN_TOKEN_LEN && token.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Constant-time comparison using SHA-256 digests so even length mismatches never early-return.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    let mut diff = 0u8;
    for (&x, &y) in ha.iter().zip(hb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Arc;

    struct EchoHandler;

    #[async_trait]
    impl McpHandler for EchoHandler {
        async fn call_tool(&self, name: &str, args: Value) -> Result<Value, McpToolError> {
            Ok(json!({ "tool": name, "args": args }))
        }
    }

    #[test]
    fn exposes_nine_tools_and_constant_time_token_eq() {
        assert_eq!(registered_tools().len(), 9);
        assert!(!is_valid_token_format("short"));
        let good = "a".repeat(32);
        assert!(is_valid_token_format(&good));
        assert!(constant_time_eq(&good, &good));
        assert!(!constant_time_eq(&good, &"b".repeat(32)));
        assert!(!constant_time_eq(&good, "short"));
    }

    #[tokio::test]
    async fn mcp_http_enforces_loopback_bearer_origin_and_jsonrpc() {
        let token = "matedive-test-token-0123456789abcdef".to_string();
        // Reject non-loopback bind
        let bad_bind = McpServerConfig {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
            bearer_token: token.clone(),
        };
        assert!(spawn_mcp_http(bad_bind, Arc::new(EchoHandler)).await.is_err());

        // Reject short token
        let bad_tok = McpServerConfig {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            bearer_token: "too-short".into(),
        };
        assert!(spawn_mcp_http(bad_tok, Arc::new(EchoHandler)).await.is_err());

        let (addr, handle) = spawn_mcp_http(
            McpServerConfig {
                bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
                bearer_token: token.clone(),
            },
            Arc::new(EchoHandler),
        )
        .await
        .unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://{addr}/mcp");

        // 401 without bearer token
        let unauth = client
            .post(&url)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 401 without bearer token even on malformed JSON (auth runs before JSON parse)
        let unauth_bad_json = client
            .post(&url)
            .header("Content-Type", "application/json")
            .body("{not-json")
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_bad_json.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 403 on DNS-rebinding Host header
        let rebind = client
            .post(&url)
            .bearer_auth(&token)
            .header("Host", "evil.example.com")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap();
        assert_eq!(rebind.status(), reqwest::StatusCode::FORBIDDEN);

        // 403 on cross-origin Origin header
        let csrf = client
            .post(&url)
            .bearer_auth(&token)
            .header("Origin", "https://evil.example.com")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap();
        assert_eq!(csrf.status(), reqwest::StatusCode::FORBIDDEN);

        // 403 on loopback Origin with userinfo or path
        let bad_origin = client
            .post(&url)
            .bearer_auth(&token)
            .header("Origin", "http://127.0.0.1/evil")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_origin.status(), reqwest::StatusCode::FORBIDDEN);

        // Sec-Fetch-Site defense-in-depth on both /mcp and /healthz
        let health_url = format!("http://{addr}/healthz");
        for site in ["cross-site", "same-site"] {
            assert_eq!(
                client
                    .post(&url)
                    .bearer_auth(&token)
                    .header("Sec-Fetch-Site", site)
                    .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                reqwest::StatusCode::FORBIDDEN
            );
            assert_eq!(
                client
                    .get(&health_url)
                    .header("Sec-Fetch-Site", site)
                    .send()
                    .await
                    .unwrap()
                    .status(),
                reqwest::StatusCode::FORBIDDEN
            );
        }
        assert_eq!(
            client
                .post(&url)
                .bearer_auth(&token)
                .header("Sec-Fetch-Site", "same-origin")
                .json(&json!({"jsonrpc":"2.0","id":1,"method":"ping"}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        let mut dup_headers = reqwest::header::HeaderMap::new();
        dup_headers.append("sec-fetch-site", "none".parse().unwrap());
        dup_headers.append("sec-fetch-site", "cross-site".parse().unwrap());
        assert_eq!(
            client.get(&health_url).headers(dup_headers).send().await.unwrap().status(),
            reqwest::StatusCode::FORBIDDEN
        );

        // initialize + tools/list + tools/call + unknown tool
        let init: Value = client
            .post(&url)
            .bearer_auth(&token)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

        let list: Value = client
            .post(&url)
            .bearer_auth(&token)
            .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 9);

        let call: Value = client
            .post(&url)
            .bearer_auth(&token)
            .json(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"matedive_observe","arguments":{}}}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(call["result"]["isError"], false);

        let bad_tool: Value = client
            .post(&url)
            .bearer_auth(&token)
            .json(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"shell_exec","arguments":{}}}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(bad_tool["error"]["code"], -32601);

        handle.abort();
    }
}
