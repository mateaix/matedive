//! Zero-egress loopback auto-discovery for local OpenAI-compatible STT servers
//! (`whisper.cpp`, `Faster-Whisper / Speaches`, local `SenseVoice` / `MLX Whisper`).
//! Strictly restricts probes to loopback addresses with `no_proxy()` and a 250ms timeout.

use crate::stt::{OpenAISttConfig, is_loopback_host, validate_http_url};
use std::time::Duration;

const PROBE_TIMEOUT_MS: u64 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalSttCandidate {
    pub label: &'static str,
    pub base_url: &'static str,
    pub default_model: &'static str,
}

pub const LOCAL_STT_CANDIDATES: &[LocalSttCandidate] = &[
    LocalSttCandidate {
        label: "whisper.cpp",
        base_url: "http://127.0.0.1:8178/v1",
        default_model: "whisper-1",
    },
    LocalSttCandidate {
        label: "Faster-Whisper / Speaches",
        base_url: "http://127.0.0.1:8000/v1",
        default_model: "Systran/faster-whisper-small",
    },
    LocalSttCandidate {
        label: "SenseVoice / MLX Whisper",
        base_url: "http://127.0.0.1:8765/v1",
        default_model: "FunAudioLLM/SenseVoiceSmall",
    },
];

fn is_valid_loopback_base(raw: &str) -> bool {
    let Ok(url) = validate_http_url(raw) else {
        return false;
    };
    url.scheme() == "http" && url.host().as_ref().is_some_and(is_loopback_host)
}

fn is_stt_models_json(body: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    val.get("data").is_some_and(serde_json::Value::is_array)
        || val.get("models").is_some_and(serde_json::Value::is_array)
}

fn is_stt_health_json(body: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    let lower = val.to_string().to_ascii_lowercase();
    lower.contains("whisper")
        || lower.contains("sensevoice")
        || lower.contains("asr")
        || lower.contains("stt")
        || lower.contains("transcri")
}

async fn probe_loopback_url(client: &reqwest::Client, base_url: &str) -> bool {
    if !is_valid_loopback_base(base_url) {
        return false;
    }
    let root = base_url.trim_end_matches('/');
    let models_url = format!("{root}/models");
    let health_url = format!("{}/health", root.strip_suffix("/v1").unwrap_or(root));
    for (target, is_models) in [(models_url, true), (health_url, false)] {
        if let Ok(resp) = client.get(&target).send().await
            && resp.status().is_success()
            && let Ok(bytes) = resp.bytes().await
            && bytes.len() <= 64 * 1024
        {
            let body = String::from_utf8_lossy(&bytes);
            if if is_models { is_stt_models_json(&body) } else { is_stt_health_json(&body) } {
                return true;
            }
        }
    }
    false
}

/// Probes explicit loopback `MATEDIVE_STT_URL` (if set) and standard local STT ports
/// concurrently with a 250ms timeout and `no_proxy()`.
pub async fn discover_local_stt() -> Option<OpenAISttConfig> {
    if let Some(env_cfg) = OpenAISttConfig::from_env()
        && is_valid_loopback_base(env_cfg.effective_base_url())
    {
        return Some(env_cfg);
    }
    discover_from_candidates(LOCAL_STT_CANDIDATES).await
}

pub async fn discover_from_candidates(candidates: &[LocalSttCandidate]) -> Option<OpenAISttConfig> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(PROBE_TIMEOUT_MS))
        .timeout(Duration::from_millis(PROBE_TIMEOUT_MS))
        .build()
        .ok()?;

    let (tx, mut rx) = tokio::sync::mpsc::channel(candidates.len().max(1));
    let mut handles = Vec::with_capacity(candidates.len());
    for cand in candidates {
        let c = client.clone();
        let cand_copy = *cand;
        let tx_c = tx.clone();
        handles.push(tokio::spawn(async move {
            if probe_loopback_url(&c, cand_copy.base_url).await {
                let _ = tx_c.send(cand_copy).await;
            }
        }));
    }
    drop(tx);
    let found = rx.recv().await;
    for h in handles {
        h.abort();
    }
    found.map(|hit| OpenAISttConfig {
        base_url: Some(hit.base_url.to_string()),
        model: hit.default_model.to_string(),
        api_key: None,
        language: None,
        timeout_secs: 60,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SttProvider;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn discovers_loopback_stt_and_rejects_remote_candidates() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"data\":[]}")
                .await;
        });

        let base = format!("http://127.0.0.1:{port}/v1");
        let base_static: &'static str = Box::leak(base.into_boxed_str());
        let candidates = [
            LocalSttCandidate {
                label: "remote-blocked",
                base_url: "https://api.example.com/v1",
                default_model: "whisper-1",
            },
            LocalSttCandidate {
                label: "local-mock",
                base_url: base_static,
                default_model: "whisper-local",
            },
        ];
        let found = discover_from_candidates(&candidates).await.expect("should discover mock");
        assert_eq!(found.model, "whisper-local");
        assert_eq!(found.effective_base_url(), base_static);
        let provider = crate::OpenAISttProvider::new(found).expect("valid local provider");
        assert!(provider.is_local());
    }
}
