use crate::{McpHandler, constant_time_eq, is_valid_token_format, registered_tools};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use thiserror::Error;
use url::{Host, Url};

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const MAX_MCP_BODY_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub struct McpServerConfig {
    pub bind: SocketAddr,
    pub bearer_token: String,
}

impl fmt::Debug for McpServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServerConfig")
            .field("bind", &self.bind)
            .field("bearer_token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Error)]
pub enum McpServerError {
    #[error("MCP HTTP server must bind to a loopback address (got {0})")]
    NonLoopbackBind(SocketAddr),
    #[error("MCP bearer token must be >= 32 printable ASCII characters")]
    InvalidToken,
    #[error("failed to bind MCP listener: {0}")]
    Bind(String),
}

struct McpState {
    handler: Arc<dyn McpHandler>,
    token: String,
}

fn is_loopback_origin(origin: &str) -> bool {
    if origin.is_empty() || origin != origin.trim() || origin.chars().any(char::is_control) {
        return false;
    }
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match url.host() {
        Some(Host::Domain(d)) => d.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn is_loopback_host(raw: &str) -> bool {
    if raw.is_empty() || raw != raw.trim() || raw.chars().any(char::is_control) {
        return false;
    }
    let (host, port_opt) = if let Some(rest) = raw.strip_prefix('[') {
        let Some((h, after)) = rest.split_once(']') else {
            return false;
        };
        let p = if after.is_empty() {
            None
        } else if let Some(ps) = after.strip_prefix(':') {
            Some(ps)
        } else {
            return false;
        };
        (h, p)
    } else if let Some((h, p)) = raw.rsplit_once(':') {
        if h.contains(':') {
            return false;
        }
        (h, Some(p))
    } else {
        (raw, None)
    };
    if let Some(p) = port_opt
        && (p.is_empty()
            || !p.bytes().all(|b| b.is_ascii_digit())
            || p.parse::<u16>().ok().is_none_or(|n| n == 0))
    {
        return false;
    }
    if host.trim_end_matches('.').eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return ip.is_loopback();
    }
    if let Ok(ip) = host.parse::<Ipv6Addr>() {
        return ip.is_loopback();
    }
    false
}

fn single_header_str<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut iter = headers.get_all(name).iter();
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(());
    }
    first.to_str().map(Some).map_err(|_| ())
}

fn extract_bearer(headers: &HeaderMap) -> Option<&str> {
    let raw = single_header_str(headers, axum::http::header::AUTHORIZATION.as_str()).ok()??;
    let (scheme, tok) = raw.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") && !tok.is_empty() { Some(tok) } else { None }
}

/// Processes a single JSON-RPC 2.0 MCP request and returns the JSON-RPC response object
/// (`None` for notifications with no `id`).
pub async fn handle_jsonrpc(handler: &dyn McpHandler, req: Value) -> Option<Value> {
    if !req.is_object() {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": { "code": -32600, "message": "Invalid Request" }
        }));
    }
    let id = req.get("id").cloned();
    let id_val = id.clone().unwrap_or(Value::Null);
    if req.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": -32600, "message": "Invalid Request: expected jsonrpc 2.0" }
        }));
    }
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": -32600, "message": "Invalid Request: missing method" }
        }));
    };
    if method.starts_with("notifications/") && id.is_none() {
        return None;
    }
    let params = match req.get("params") {
        None => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "error": { "code": -32602, "message": "Invalid params: expected object" }
            }));
        }
    };

    let resp = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "matedive",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id_val, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": { "tools": registered_tools() }
        }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": { "code": -32602, "message": "Missing tool name" }
                }));
            };
            let known = registered_tools().iter().any(|t| t.name == name);
            if !known {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": { "code": -32601, "message": "Unknown tool" }
                }));
            }
            let args = match params.get("arguments") {
                None => json!({}),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => {
                    return Some(json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "error": { "code": -32602, "message": "Invalid arguments: expected object" }
                    }));
                }
            };
            match handler.call_tool(name, args).await {
                Ok(val) => json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "content": [{ "type": "text", "text": serde_json::to_string(&val).unwrap_or_default() }],
                        "isError": false
                    }
                }),
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "content": [{ "type": "text", "text": err.to_string() }],
                        "isError": true
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": -32601, "message": "Method not found" }
        }),
    };
    Some(resp)
}

/// Processes a single newline-delimited JSON-RPC 2.0 line (for MCP stdio transport).
pub async fn handle_jsonrpc_line(handler: &dyn McpHandler, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() > MAX_MCP_BODY_BYTES {
        return Some(
            json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32600, "message": "Request exceeded max size" }
            })
            .to_string(),
        );
    }
    let req: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => {
            return Some(
                json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": "Parse error" }
                })
                .to_string(),
            );
        }
    };
    handle_jsonrpc(handler, req).await.map(|v| v.to_string())
}

fn is_allowed_fetch_site(raw: &str) -> bool {
    if raw.is_empty() || raw != raw.trim() || raw.chars().any(char::is_control) {
        return false;
    }
    raw.eq_ignore_ascii_case("same-origin") || raw.eq_ignore_ascii_case("none")
}

fn check_browser_headers(
    headers: &HeaderMap,
    require_host: bool,
) -> Result<(), (StatusCode, Json<Value>)> {
    match single_header_str(headers, axum::http::header::HOST.as_str()) {
        Ok(None) if !require_host => {}
        Ok(Some(host)) if is_loopback_host(host) => {}
        _ => {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "invalid or non-loopback Host header" })),
            ));
        }
    }
    match single_header_str(headers, axum::http::header::ORIGIN.as_str()) {
        Ok(None) => {}
        Ok(Some(origin)) if is_loopback_origin(origin) => {}
        _ => {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "cross-origin request blocked" })),
            ));
        }
    }
    match single_header_str(headers, "sec-fetch-site") {
        Ok(None) => {}
        Ok(Some(site)) if is_allowed_fetch_site(site) => {}
        _ => {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "cross-site request blocked" })),
            ));
        }
    }
    Ok(())
}

async fn healthz(headers: HeaderMap) -> (StatusCode, Json<Value>) {
    if let Err(err) = check_browser_headers(&headers, false) {
        return err;
    }
    (StatusCode::OK, Json(json!({ "status": "ok", "protocol": "mcp-jsonrpc-2.0" })))
}

async fn mcp_post(
    State(state): State<Arc<McpState>>,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    if let Err(err) = check_browser_headers(&headers, true) {
        return err;
    }
    let Some(tok) = extract_bearer(&headers) else {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "missing bearer token" })));
    };
    if !constant_time_eq(tok, &state.token) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid bearer token" })));
    }
    let req: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": "Parse error" }
                })),
            );
        }
    };
    match handle_jsonrpc(state.handler.as_ref(), req).await {
        Some(resp) => (StatusCode::OK, Json(resp)),
        None => (StatusCode::ACCEPTED, Json(json!({ "status": "accepted" }))),
    }
}

pub fn build_mcp_router(handler: Arc<dyn McpHandler>, token: String) -> Router {
    let state = Arc::new(McpState { handler, token });
    Router::new()
        .route("/healthz", get(healthz))
        .route("/mcp", post(mcp_post))
        .layer(DefaultBodyLimit::max(MAX_MCP_BODY_BYTES))
        .with_state(state)
}

pub async fn spawn_mcp_http(
    cfg: McpServerConfig,
    handler: Arc<dyn McpHandler>,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), McpServerError> {
    if !cfg.bind.ip().is_loopback() {
        return Err(McpServerError::NonLoopbackBind(cfg.bind));
    }
    if !is_valid_token_format(&cfg.bearer_token) {
        return Err(McpServerError::InvalidToken);
    }
    let listener = tokio::net::TcpListener::bind(cfg.bind)
        .await
        .map_err(|e| McpServerError::Bind(e.to_string()))?;
    let addr = listener.local_addr().map_err(|e| McpServerError::Bind(e.to_string()))?;
    let app = build_mcp_router(handler, cfg.bearer_token);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, handle))
}
