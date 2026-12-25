use crate::local::LocalGovernance;
use crate::spi::{AuditSink, DeviceRegistry, GovernanceError, IdentityProvider, PolicyEngine};
use crate::types::{PolicyBundle, RemoteTaskEnvelope};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use url::{Host, Url};

pub const MIN_GOV_TOKEN_LEN: usize = 32;
pub const MAX_GOV_BODY_BYTES: usize = 256 * 1024;
pub const HMAC_REPLAY_WINDOW_SECS: i64 = 300;
const MAX_REPLAY_ENTRIES: usize = 2048;

#[derive(Clone)]
pub struct GovernanceServerConfig {
    pub bind: SocketAddr,
    pub bearer_token: String,
    pub hmac_secret: Option<String>,
}

impl fmt::Debug for GovernanceServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GovernanceServerConfig")
            .field("bind", &self.bind)
            .field("bearer_token", &"[REDACTED]")
            .field("hmac_secret", &self.hmac_secret.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

struct GovState {
    gov: Arc<LocalGovernance>,
    bearer_token: String,
    hmac_secret: Option<String>,
    replay_cache: Mutex<HashMap<(i64, [u8; 32]), i64>>,
}

#[derive(Deserialize)]
struct AuditQuery {
    limit: Option<usize>,
}

fn constant_time_eq_sha256(a: &str, b: &str) -> bool {
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    let mut diff = 0u8;
    for (&x, &y) in ha.iter().zip(hb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_valid_token(token: &str) -> bool {
    token.len() >= MIN_GOV_TOKEN_LEN && token.bytes().all(|b| (0x21..=0x7e).contains(&b))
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

/// Computes lowercase hex `HMAC-SHA256(secret, "{timestamp}.{body}")` for control-plane signing.
pub fn compute_hmac_signature(secret: &str, timestamp_secs: i64, body: &[u8]) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(timestamp_secs.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    hex::encode(mac.finalize().into_bytes())
}

/// Verifies `HMAC-SHA256(secret, "{timestamp}.{body}")` in constant time with a ±300s replay window.
pub fn verify_hmac_signature(
    secret: &str,
    timestamp_secs: i64,
    body: &[u8],
    sig_hex: &str,
    now_secs: i64,
) -> bool {
    if now_secs.abs_diff(timestamp_secs) > HMAC_REPLAY_WINDOW_SECS as u64 {
        return false;
    }
    if sig_hex.len() != 64 || !sig_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let expected = compute_hmac_signature(secret, timestamp_secs, body);
    constant_time_eq_sha256(&expected, &sig_hex.to_ascii_lowercase())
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

fn authorize(state: &GovState, headers: &HeaderMap) -> Result<(), (StatusCode, Json<Value>)> {
    check_browser_headers(headers, true)?;
    let Ok(Some(raw)) = single_header_str(headers, axum::http::header::AUTHORIZATION.as_str())
    else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "missing or duplicate bearer token" })),
        ));
    };
    let (scheme, tok) = raw.split_once(' ').ok_or_else(|| {
        (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid authorization header" })))
    })?;
    if !scheme.eq_ignore_ascii_case("bearer")
        || tok.is_empty()
        || !constant_time_eq_sha256(tok, &state.bearer_token)
    {
        return Err((StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid bearer token" }))));
    }
    Ok(())
}

fn verify_mutation_hmac(
    state: &GovState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(), (StatusCode, Json<Value>)> {
    let Some(secret) = &state.hmac_secret else {
        return Ok(());
    };
    let Ok(Some(ts_raw)) = single_header_str(headers, "x-matedive-timestamp") else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "missing or duplicate X-MateDive-Timestamp" })),
        ));
    };
    if ts_raw.is_empty() || ts_raw.starts_with('+') || ts_raw.trim() != ts_raw {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid X-MateDive-Timestamp" })),
        ));
    }
    let ts = ts_raw.parse::<i64>().map_err(|_| {
        (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid X-MateDive-Timestamp" })))
    })?;
    let Ok(Some(sig)) = single_header_str(headers, "x-matedive-signature") else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "missing or duplicate X-MateDive-Signature" })),
        ));
    };
    let now = Utc::now().timestamp();
    if !verify_hmac_signature(secret, ts, body, sig, now) {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid or expired HMAC signature" })),
        ));
    }
    let sig_hash: [u8; 32] = Sha256::digest(sig.to_ascii_lowercase().as_bytes()).into();
    let key = (ts, sig_hash);
    let mut cache = state.replay_cache.lock();
    cache.retain(|_, &mut seen_at| now.abs_diff(seen_at) <= HMAC_REPLAY_WINDOW_SECS as u64);
    if cache.contains_key(&key) {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "replayed HMAC signature" })),
        ));
    }
    if cache.len() >= MAX_REPLAY_ENTRIES {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "replay protection capacity reached" })),
        ));
    }
    cache.insert(key, now);
    Ok(())
}

async fn health(
    State(state): State<Arc<GovState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    check_browser_headers(&headers, false)?;
    Ok(Json(json!({
        "status": "ok",
        "protocol_version": "1.0",
        "device_id": state.gov.device_id()
    })))
}

async fn get_device(
    State(state): State<Arc<GovState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    authorize(&state, &headers)?;
    let device = state.gov.current().await;
    let identity = state.gov.current_identity().await;
    Ok(Json(json!({ "device": device, "identity": identity })))
}

async fn get_policy(
    State(state): State<Arc<GovState>>,
    headers: HeaderMap,
) -> Result<Json<PolicyBundle>, (StatusCode, Json<Value>)> {
    authorize(&state, &headers)?;
    Ok(Json(state.gov.effective_policy().await))
}

async fn post_policy(
    State(state): State<Arc<GovState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PolicyBundle>, (StatusCode, Json<Value>)> {
    authorize(&state, &headers)?;
    verify_mutation_hmac(&state, &headers, &body)?;
    let bundle: PolicyBundle = serde_json::from_slice(&body).map_err(|_| {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid request payload" })))
    })?;
    let merged = state.gov.apply_remote_policy(bundle).await.map_err(|_| {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid policy bundle" })))
    })?;
    Ok(Json(merged))
}

async fn get_audits(
    State(state): State<Arc<GovState>>,
    headers: HeaderMap,
    Query(q): Query<AuditQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    authorize(&state, &headers)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let events = state.gov.recent(limit).await;
    Ok(Json(json!({ "events": events })))
}

async fn post_task(
    State(state): State<Arc<GovState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    authorize(&state, &headers)?;
    verify_mutation_hmac(&state, &headers, &body)?;
    let task: RemoteTaskEnvelope = serde_json::from_slice(&body).map_err(|_| {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid request payload" })))
    })?;
    let task_id = task.task_id.clone();
    state
        .gov
        .enqueue_task(task)
        .map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({ "error": "task rejected" }))))?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "accepted": true, "task_id": task_id }))))
}

pub fn build_governance_router(
    gov: Arc<LocalGovernance>,
    bearer_token: String,
    hmac_secret: Option<String>,
) -> Router {
    let state = Arc::new(GovState {
        gov,
        bearer_token,
        hmac_secret,
        replay_cache: Mutex::new(HashMap::new()),
    });
    Router::new()
        .route("/v1/governance/health", get(health))
        .route("/v1/governance/device", get(get_device))
        .route("/v1/governance/policy", get(get_policy).post(post_policy))
        .route("/v1/governance/audits", get(get_audits))
        .route("/v1/governance/tasks", post(post_task))
        .layer(DefaultBodyLimit::max(MAX_GOV_BODY_BYTES))
        .with_state(state)
}

pub async fn spawn_governance_http(
    cfg: GovernanceServerConfig,
    gov: Arc<LocalGovernance>,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), GovernanceError> {
    if !cfg.bind.ip().is_loopback() {
        return Err(GovernanceError::PolicyDenied(format!(
            "governance HTTP server must bind to loopback (got {})",
            cfg.bind
        )));
    }
    if !is_valid_token(&cfg.bearer_token) {
        return Err(GovernanceError::PolicyDenied(
            "governance bearer token must be >= 32 printable ASCII characters".to_string(),
        ));
    }
    if let Some(secret) = &cfg.hmac_secret
        && !is_valid_token(secret)
    {
        return Err(GovernanceError::PolicyDenied(
            "governance HMAC secret must be >= 32 printable ASCII characters".to_string(),
        ));
    }
    let listener = tokio::net::TcpListener::bind(cfg.bind)
        .await
        .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
    let addr = listener.local_addr().map_err(|e| GovernanceError::AuditError(e.to_string()))?;
    let app = build_governance_router(gov, cfg.bearer_token, cfg.hmac_secret);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, handle))
}
