//! Live bidirectional multimodal session abstractions, modality usage accounting,
//! and PCM16 resampler (24kHz wire <-> 16kHz Gemini/Qwen backends).

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub in_text: u64,
    pub in_audio: u64,
    pub in_image: u64,
    pub out_text: u64,
    pub out_audio: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    TranscriptIn { text: String, is_final: bool },
    TranscriptOut { text: String },
    AudioOut { pcm_24k: Bytes },
    ToolCall { call_id: String, name: String, args: serde_json::Value },
    ToolCancel { ids: Vec<String> },
    Interrupted,
    Activity { active: bool },
    TurnComplete,
    Usage(Usage),
    Error(String),
    Closed,
}

#[derive(Debug, Error)]
pub enum LiveError {
    #[error("live backend not connected")]
    NotConnected,
    #[error("live backend error: {0}")]
    Backend(String),
}

#[async_trait]
pub trait LiveBackend: Send + Sync {
    fn name(&self) -> &str;
    fn max_fps(&self) -> f32;
    fn audio_rate(&self) -> u32;
    fn full_duplex(&self) -> bool {
        false
    }
    async fn send_audio(&self, pcm: &[u8], rate: u32) -> Result<(), LiveError>;
    async fn send_text(&self, text: &str) -> Result<(), LiveError>;
    async fn close(&self) -> Result<(), LiveError>;
}

/// Linear PCM16 little-endian mono resampler (e.g. 24kHz <-> 16kHz).
pub fn resample_pcm16(pcm: &[u8], src_rate: u32, dst_rate: u32) -> Vec<u8> {
    if src_rate == dst_rate || pcm.len() < 2 || src_rate == 0 || dst_rate == 0 {
        return pcm.to_vec();
    }
    let src_samples: Vec<f32> =
        pcm.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32).collect();
    let dst_len = ((src_samples.len() as u64 * dst_rate as u64) / src_rate as u64) as usize;
    let mut out = Vec::with_capacity(dst_len * 2);
    for i in 0..dst_len {
        let pos = (i as f64 * src_rate as f64) / dst_rate as f64;
        let idx = pos.floor() as usize;
        let frac = pos - idx as f64;
        let s0 = src_samples.get(idx).copied().unwrap_or(0.0);
        let s1 = src_samples.get(idx + 1).copied().unwrap_or(s0);
        let val = (s0 as f64 + (s1 - s0) as f64 * frac).clamp(-32768.0, 32767.0).round() as i16;
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_24k_to_16k_ratio() {
        let pcm_24k = vec![0u8; 2400 * 2];
        let pcm_16k = resample_pcm16(&pcm_24k, 24_000, 16_000);
        assert_eq!(pcm_16k.len(), 1600 * 2);
    }
}
