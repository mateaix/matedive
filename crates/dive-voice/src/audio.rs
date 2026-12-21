use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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

/// Stateful streaming linear resampler preserving phase and boundary sample across CoreAudio
/// callbacks so chunked capture (e.g. 48 kHz / 44.1 kHz -> 16 kHz) has zero drift or clicks.
#[derive(Debug, Clone)]
pub struct StreamingResampler {
    src_rate: u32,
    dst_rate: u32,
    phase: f64,
    prev_sample: Option<f32>,
}

impl StreamingResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self { src_rate, dst_rate, phase: 0.0, prev_sample: None }
    }

    pub fn push_f32(&mut self, samples: &[f32], out: &mut Vec<u8>) {
        if samples.is_empty() || self.src_rate == 0 || self.dst_rate == 0 {
            return;
        }
        if self.src_rate == self.dst_rate {
            out.reserve(samples.len() * 2);
            for &raw in samples {
                let s = if raw.is_finite() { raw.clamp(-1.0, 1.0) } else { 0.0 };
                let v = (s * 32767.0).round() as i16;
                out.extend_from_slice(&v.to_le_bytes());
            }
            self.prev_sample = samples
                .last()
                .copied()
                .map(|v| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 });
            return;
        }
        let step = self.src_rate as f64 / self.dst_rate as f64;
        let len_f = samples.len() as f64;
        let limit = len_f - 1.0;
        let est = (((len_f / step) + 2.0).max(0.0) as usize).min(MAX_RESAMPLED_SAMPLES);
        out.reserve(est * 2);
        let prev = self.prev_sample.unwrap_or(samples[0]);
        let sample_at = |idx: isize| -> f32 {
            let v = if idx < 0 {
                prev
            } else if (idx as usize) < samples.len() {
                samples[idx as usize]
            } else {
                samples[samples.len() - 1]
            };
            if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
        };
        let mut emitted = 0usize;
        while self.phase < limit && emitted < MAX_RESAMPLED_SAMPLES {
            let idx = self.phase.floor() as isize;
            let frac = self.phase - idx as f64;
            let s0 = sample_at(idx) as f64;
            let s1 = sample_at(idx + 1) as f64;
            let val = ((s0 + (s1 - s0) * frac) * 32767.0).clamp(-32768.0, 32767.0).round() as i16;
            out.extend_from_slice(&val.to_le_bytes());
            self.phase += step;
            emitted += 1;
        }
        let last = samples[samples.len() - 1];
        self.prev_sample = Some(if last.is_finite() { last.clamp(-1.0, 1.0) } else { 0.0 });
        self.phase = if emitted == MAX_RESAMPLED_SAMPLES && self.phase < limit {
            0.0
        } else {
            (self.phase - len_f).max(-1.0)
        };
    }
}

/// Real-time microphone capture extracting discrete channel 0 (avoiding macOS
/// multi-channel downmix phase cancellation) and forwarding PCM16 LE mono chunks
/// via non-blocking `try_send` so the CoreAudio callback never blocks.
pub struct MicCapture {
    stream: Option<Stream>,
    pub sample_rate: u32,
    stream_error: Arc<Mutex<Option<String>>>,
    received_frames: Arc<AtomicU64>,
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

        let (tx, rx) = mpsc::channel::<Vec<u8>>(256);
        let dst_rate = target_rate.max(8_000);
        let stream_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let received_frames = Arc::new(AtomicU64::new(0));
        let err_slot = stream_error.clone();
        let err_fn = move |err| {
            // Store first sanitized error only; never log raw audio data or panic on CoreAudio thread.
            if let Some(mut slot) = err_slot.try_lock()
                && slot.is_none()
            {
                let msg: String = format!("{err}").chars().take(160).collect();
                *slot = Some(msg);
            }
        };

        let frames_cb = received_frames.clone();
        let stream = match sample_format {
            SampleFormat::F32 => {
                let tx_cb = tx.clone();
                let mut resampler = StreamingResampler::new(src_rate, dst_rate);
                let mut scratch = Vec::<f32>::new();
                device.build_input_stream(
                    config,
                    move |data: &[f32], _| {
                        scratch.clear();
                        scratch.reserve(data.len() / channels + 1);
                        for frame in data.chunks(channels) {
                            let s = if frame[0].is_finite() { frame[0] } else { 0.0 };
                            scratch.push(s);
                        }
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            let mut out = Vec::new();
                            resampler.push_f32(&scratch, &mut out);
                            if !out.is_empty() {
                                let _ = tx_cb.try_send(out);
                            }
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::I16 => {
                let tx_cb = tx.clone();
                let mut resampler = StreamingResampler::new(src_rate, dst_rate);
                let mut scratch = Vec::<f32>::new();
                device.build_input_stream(
                    config,
                    move |data: &[i16], _| {
                        scratch.clear();
                        scratch.reserve(data.len() / channels + 1);
                        for frame in data.chunks(channels) {
                            scratch.push(frame[0] as f32 / 32768.0);
                        }
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            let mut out = Vec::new();
                            resampler.push_f32(&scratch, &mut out);
                            if !out.is_empty() {
                                let _ = tx_cb.try_send(out);
                            }
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::U16 => {
                let tx_cb = tx.clone();
                let mut resampler = StreamingResampler::new(src_rate, dst_rate);
                let mut scratch = Vec::<f32>::new();
                device.build_input_stream(
                    config,
                    move |data: &[u16], _| {
                        scratch.clear();
                        scratch.reserve(data.len() / channels + 1);
                        for frame in data.chunks(channels) {
                            scratch.push((frame[0] as f32 - 32768.0) / 32768.0);
                        }
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            let mut out = Vec::new();
                            resampler.push_f32(&scratch, &mut out);
                            if !out.is_empty() {
                                let _ = tx_cb.try_send(out);
                            }
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::I32 => {
                let tx_cb = tx.clone();
                let mut resampler = StreamingResampler::new(src_rate, dst_rate);
                let mut scratch = Vec::<f32>::new();
                device.build_input_stream(
                    config,
                    move |data: &[i32], _| {
                        scratch.clear();
                        scratch.reserve(data.len() / channels + 1);
                        for frame in data.chunks(channels) {
                            scratch.push((frame[0] as f64 / 2_147_483_648.0) as f32);
                        }
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            let mut out = Vec::new();
                            resampler.push_f32(&scratch, &mut out);
                            if !out.is_empty() {
                                let _ = tx_cb.try_send(out);
                            }
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::F64 => {
                let tx_cb = tx.clone();
                let mut resampler = StreamingResampler::new(src_rate, dst_rate);
                let mut scratch = Vec::<f32>::new();
                device.build_input_stream(
                    config,
                    move |data: &[f64], _| {
                        scratch.clear();
                        scratch.reserve(data.len() / channels + 1);
                        for frame in data.chunks(channels) {
                            let s = if frame[0].is_finite() { frame[0] as f32 } else { 0.0 };
                            scratch.push(s);
                        }
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            let mut out = Vec::new();
                            resampler.push_f32(&scratch, &mut out);
                            if !out.is_empty() {
                                let _ = tx_cb.try_send(out);
                            }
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
        Ok((
            Self { stream: Some(stream), sample_rate: dst_rate, stream_error, received_frames },
            rx,
        ))
    }

    pub fn take_error(&self) -> Option<String> {
        self.stream_error.lock().take()
    }

    pub fn received_frames(&self) -> u64 {
        self.received_frames.load(Ordering::Relaxed)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_f32(freq: f32, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| (i as f32 * freq * std::f32::consts::TAU / rate as f32).sin() * 0.5)
            .collect()
    }

    #[test]
    fn streaming_resampler_preserves_phase_and_exact_count_across_chunks() {
        // 48 kHz -> 16 kHz (3:1 integer ratio) over 30 x 512-frame chunks = 15,360 in => 5,120 out.
        let src_48 = sine_f32(440.0, 48_000, 30 * 512);
        let mut r48 = StreamingResampler::new(48_000, 16_000);
        let mut chunked_48 = Vec::new();
        for ch in src_48.chunks(512) {
            r48.push_f32(ch, &mut chunked_48);
        }
        let out_samples = chunked_48.len() / 2;
        assert_eq!(out_samples, 30 * 512 / 3);

        // Compare against single-shot resample of identical PCM16 input.
        let mut src_pcm = Vec::with_capacity(src_48.len() * 2);
        for &s in &src_48 {
            let v = (s * 32767.0).round() as i16;
            src_pcm.extend_from_slice(&v.to_le_bytes());
        }
        let ref_48 = resample_pcm16_mono(&src_pcm, 48_000, 16_000);
        let max_diff = chunked_48
            .chunks_exact(2)
            .zip(ref_48.chunks_exact(2))
            .map(|(a, b)| {
                (i16::from_le_bytes([a[0], a[1]]) as i32 - i16::from_le_bytes([b[0], b[1]]) as i32)
                    .abs()
            })
            .max()
            .unwrap_or(0);
        assert!(max_diff <= 2, "boundary phase drift too large: max_diff={max_diff}");

        // 44.1 kHz -> 16 kHz (fractional ratio) over 512-frame chunks.
        let total_44 = 30 * 512;
        let src_44 = sine_f32(440.0, 44_100, total_44);
        let mut r44 = StreamingResampler::new(44_100, 16_000);
        let mut chunked_44 = Vec::new();
        for ch in src_44.chunks(512) {
            r44.push_f32(ch, &mut chunked_44);
        }
        let expected_44 = (total_44 as u64 * 16_000) / 44_100;
        let actual_44 = (chunked_44.len() / 2) as u64;
        assert!(
            actual_44.abs_diff(expected_44) <= 1,
            "unexpected 44.1k->16k sample count: {actual_44} vs {expected_44}"
        );
        // Verify smooth continuity (no boundary spike between adjacent samples).
        let samples_44: Vec<i32> =
            chunked_44.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as i32).collect();
        let max_step = samples_44.windows(2).map(|w| (w[1] - w[0]).abs()).max().unwrap_or(0);
        assert!(max_step < 4000, "unexpected discontinuity spike in 44.1k stream: {max_step}");

        // Edge cases: single-sample chunks, identity rate, upsampling, NaN/Inf, zero rate.
        let mut r_id = StreamingResampler::new(16_000, 16_000);
        let mut id_out = Vec::new();
        r_id.push_f32(&[0.0, f32::NAN, f32::INFINITY, -2.0], &mut id_out);
        assert_eq!(id_out.len(), 8);
        assert_eq!(i16::from_le_bytes([id_out[2], id_out[3]]), 0);
        assert_eq!(i16::from_le_bytes([id_out[4], id_out[5]]), 0);
        assert_eq!(i16::from_le_bytes([id_out[6], id_out[7]]), -32767);

        let mut r_up = StreamingResampler::new(8_000, 16_000);
        let mut up_out = Vec::new();
        for s in sine_f32(440.0, 8_000, 100) {
            r_up.push_f32(&[s], &mut up_out);
        }
        assert!(up_out.len() / 2 >= 196 && up_out.len() / 2 <= 200);

        let mut r_zero = StreamingResampler::new(0, 16_000);
        let mut zero_out = Vec::new();
        r_zero.push_f32(&[0.5, -0.5], &mut zero_out);
        assert!(zero_out.is_empty());
    }
}
