use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::mpsc;

pub const DEFAULT_CAPTURE_RATE: u32 = 16_000;
const MAX_PLAYBACK_SECS: usize = 5;
const MAX_RESAMPLED_SAMPLES: usize = 192_000 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub default_rate: u32,
    pub channels: u16,
}

/// Lists available host microphone input devices; returns empty vec if audio host fails.
pub fn list_input_devices() -> Vec<AudioDeviceInfo> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dev in devices {
        let name = dev.description().map(|d| d.name().to_string()).unwrap_or_default();
        if let Ok(cfg) = dev.default_input_config() {
            out.push(AudioDeviceInfo {
                name,
                default_rate: cfg.sample_rate(),
                channels: cfg.channels(),
            });
        }
    }
    out
}

/// Returns true if a default microphone input device can be queried.
pub fn has_default_mic() -> bool {
    cpal::default_host().default_input_device().is_some()
}

/// Linear PCM16 little-endian mono resampler guarding zero rates and odd byte lengths.
pub fn resample_pcm16_mono(pcm: &[u8], src_rate: u32, dst_rate: u32) -> Vec<u8> {
    if src_rate == dst_rate || pcm.len() < 2 || src_rate == 0 || dst_rate == 0 {
        return pcm[..(pcm.len() & !1)].to_vec();
    }
    let src_samples: Vec<f32> =
        pcm.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32).collect();
    let dst_len = ((src_samples.len() as u64 * dst_rate as u64) / src_rate as u64)
        .min(MAX_RESAMPLED_SAMPLES as u64) as usize;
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

/// Wraps raw PCM16 LE mono bytes in a standard 44-byte RIFF/WAVE header.
pub fn encode_wav_pcm16(pcm16_le: &[u8], sample_rate: u32) -> Vec<u8> {
    let aligned_len = pcm16_le.len() & !1;
    let data_len = aligned_len as u32;
    let byte_rate = sample_rate.saturating_mul(2);
    let mut wav = Vec::with_capacity(44 + aligned_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&data_len.saturating_add(36).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm16_le[..aligned_len]);
    wav
}

fn push_ch0_i16(out: &mut Vec<u8>, sample_i16: i16) {
    out.extend_from_slice(&sample_i16.to_le_bytes());
}

/// Real-time microphone capture extracting discrete channel 0 (avoiding macOS
/// multi-channel downmix phase cancellation) and forwarding PCM16 LE mono chunks
/// via non-blocking `try_send` so the CoreAudio callback never blocks.
pub struct MicCapture {
    stream: Option<Stream>,
    pub sample_rate: u32,
}

// `cpal::Stream` on macOS wraps CoreAudio handles; dropping it stops capture cleanly.
#[cfg(target_os = "macos")]
unsafe impl Send for MicCapture {}

impl MicCapture {
    pub fn start(target_rate: u32) -> Result<(Self, mpsc::Receiver<Vec<u8>>), String> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| "no default microphone device".to_string())?;
        let supported = device
            .default_input_config()
            .map_err(|e| format!("failed to query mic config: {e}"))?;
        let src_rate = supported.sample_rate();
        let channels = supported.channels().max(1) as usize;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();

        let (tx, rx) = mpsc::channel::<Vec<u8>>(64);
        let dst_rate = target_rate.max(8_000);
        let err_fn = |_err| {
            // Never log audio internals or panic on the CoreAudio thread.
        };

        let stream = match sample_format {
            SampleFormat::F32 => {
                let tx_cb = tx.clone();
                device.build_input_stream(
                    config,
                    move |data: &[f32], _| {
                        let mut raw = Vec::with_capacity((data.len() / channels + 1) * 2);
                        for frame in data.chunks(channels) {
                            let sample = if frame[0].is_finite() { frame[0] } else { 0.0 };
                            let s = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                            push_ch0_i16(&mut raw, s);
                        }
                        let resampled = resample_pcm16_mono(&raw, src_rate, dst_rate);
                        if !resampled.is_empty() {
                            let _ = tx_cb.try_send(resampled);
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::I16 => {
                let tx_cb = tx.clone();
                device.build_input_stream(
                    config,
                    move |data: &[i16], _| {
                        let mut raw = Vec::with_capacity((data.len() / channels + 1) * 2);
                        for frame in data.chunks(channels) {
                            push_ch0_i16(&mut raw, frame[0]);
                        }
                        let resampled = resample_pcm16_mono(&raw, src_rate, dst_rate);
                        if !resampled.is_empty() {
                            let _ = tx_cb.try_send(resampled);
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::U16 => {
                let tx_cb = tx.clone();
                device.build_input_stream(
                    config,
                    move |data: &[u16], _| {
                        let mut raw = Vec::with_capacity((data.len() / channels + 1) * 2);
                        for frame in data.chunks(channels) {
                            let s = (frame[0] as i32 - 32768).clamp(-32768, 32767) as i16;
                            push_ch0_i16(&mut raw, s);
                        }
                        let resampled = resample_pcm16_mono(&raw, src_rate, dst_rate);
                        if !resampled.is_empty() {
                            let _ = tx_cb.try_send(resampled);
                        }
                    },
                    err_fn,
                    None,
                )
            }
            other => return Err(format!("unsupported mic sample format: {other:?}")),
        }
        .map_err(|e| format!("failed to build input stream: {e}"))?;

        stream.play().map_err(|e| format!("failed to start mic stream: {e}"))?;
        Ok((Self { stream: Some(stream), sample_rate: dst_rate }, rx))
    }

    pub fn stop(&mut self) {
        self.stream.take();
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Real-time audio output player backed by a bounded ring buffer with instant barge-in clear.
pub struct AudioPlayer {
    stream: Option<Stream>,
    ring: Arc<Mutex<VecDeque<i16>>>,
    out_rate: u32,
    max_samples: usize,
}

#[cfg(target_os = "macos")]
unsafe impl Send for AudioPlayer {}

impl AudioPlayer {
    pub fn start() -> Result<Self, String> {
        let host = cpal::default_host();
        let device =
            host.default_output_device().ok_or_else(|| "no default output device".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|e| format!("failed to query output config: {e}"))?;
        let out_rate = supported.sample_rate();
        let channels = supported.channels().max(1) as usize;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let max_samples = (out_rate as usize).saturating_mul(MAX_PLAYBACK_SECS);
        let ring = Arc::new(Mutex::new(VecDeque::with_capacity(max_samples)));
        let ring_cb = ring.clone();
        let err_fn = |_err| {};

        let stream = match sample_format {
            SampleFormat::F32 => device.build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    let mut q_opt = ring_cb.try_lock();
                    for frame in data.chunks_mut(channels) {
                        let s = q_opt.as_mut().and_then(|q| q.pop_front()).unwrap_or(0) as f32
                            / 32768.0;
                        for ch in frame {
                            *ch = s;
                        }
                    }
                },
                err_fn,
                None,
            ),
            SampleFormat::I16 => device.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    let mut q_opt = ring_cb.try_lock();
                    for frame in data.chunks_mut(channels) {
                        let s = q_opt.as_mut().and_then(|q| q.pop_front()).unwrap_or(0);
                        for ch in frame {
                            *ch = s;
                        }
                    }
                },
                err_fn,
                None,
            ),
            other => return Err(format!("unsupported output sample format: {other:?}")),
        }
        .map_err(|e| format!("failed to build output stream: {e}"))?;

        stream.play().map_err(|e| format!("failed to start output stream: {e}"))?;
        Ok(Self { stream: Some(stream), ring, out_rate, max_samples })
    }

    /// Enqueues mono PCM16 LE samples, resampled to the output device rate.
    pub fn push_pcm16(&self, pcm16_le: &[u8], rate: u32) {
        if rate == 0 || pcm16_le.len() < 2 {
            return;
        }
        let max_src_bytes = (rate as usize).saturating_mul(MAX_PLAYBACK_SECS).saturating_mul(2);
        let slice = if pcm16_le.len() > max_src_bytes {
            &pcm16_le[pcm16_le.len() - max_src_bytes..]
        } else {
            pcm16_le
        };
        let converted = resample_pcm16_mono(slice, rate, self.out_rate);
        let mut q = self.ring.lock();
        for c in converted.chunks_exact(2) {
            if q.len() >= self.max_samples {
                q.pop_front();
            }
            q.push_back(i16::from_le_bytes([c[0], c[1]]));
        }
    }

    /// Immediately clears all queued playback samples on barge-in or kill-switch.
    pub fn interrupt(&self) {
        self.ring.lock().clear();
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.interrupt();
        self.stream.take();
    }
}
