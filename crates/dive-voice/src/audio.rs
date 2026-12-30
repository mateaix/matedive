use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::mpsc;

pub const DEFAULT_CAPTURE_RATE: u32 = 16_000;
const MAX_PLAYBACK_SECS: usize = 5;
const MAX_RESAMPLED_SAMPLES: usize = 192_000 * 60;
const CHANNEL_PROBE_FRAMES: usize = 128;
const ZERO_SILENCE_CALLBACK_THRESHOLD: u64 = 35;
const CHANNEL_ACTIVE_PEAK: f32 = 1e-4;

/// Picks an active microphone channel from per-channel peaks while keeping `prev_ch`
/// sticky so stereo/multi-channel interfaces never jitter between callbacks.
pub fn select_active_channel(channels: usize, prev_ch: usize, peaks: &[f32]) -> (usize, bool) {
    if channels <= 1 {
        return (0, peaks.first().copied().unwrap_or(0.0) > CHANNEL_ACTIVE_PEAK);
    }
    if prev_ch < channels && peaks.get(prev_ch).copied().unwrap_or(0.0) > CHANNEL_ACTIVE_PEAK {
        return (prev_ch, true);
    }
    let mut best_ch = prev_ch.min(channels - 1);
    let mut best_peak = CHANNEL_ACTIVE_PEAK;
    for ch in 0..channels {
        let p = peaks.get(ch).copied().unwrap_or(0.0);
        if p > best_peak {
            best_peak = p;
            best_ch = ch;
        }
    }
    (best_ch, best_peak > CHANNEL_ACTIVE_PEAK)
}

fn update_zero_silence_state(
    active: bool,
    consecutive_zeros: &AtomicU64,
    saw_nonzero: &AtomicBool,
) {
    if active {
        saw_nonzero.store(true, Ordering::Relaxed);
        consecutive_zeros.store(0, Ordering::Relaxed);
    } else {
        consecutive_zeros.fetch_add(1, Ordering::Relaxed);
    }
}

struct ChannelPicker {
    channels: usize,
    active_ch: usize,
    peaks: Vec<f32>,
    consecutive_zeros: Arc<AtomicU64>,
    saw_nonzero: Arc<AtomicBool>,
}

impl ChannelPicker {
    fn new(
        channels: usize,
        consecutive_zeros: Arc<AtomicU64>,
        saw_nonzero: Arc<AtomicBool>,
    ) -> Self {
        Self {
            channels,
            active_ch: 0,
            peaks: vec![0.0f32; channels],
            consecutive_zeros,
            saw_nonzero,
        }
    }

    fn copy_mono<T: Copy>(
        &mut self,
        data: &[T],
        scratch: &mut Vec<f32>,
        to_f32: impl Fn(T) -> f32,
    ) {
        self.peaks.fill(0.0);
        for frame in data.chunks(self.channels).take(CHANNEL_PROBE_FRAMES) {
            for (ch, &raw) in frame.iter().enumerate() {
                if let Some(slot) = self.peaks.get_mut(ch) {
                    let s = to_f32(raw);
                    let abs = if s.is_finite() { s.abs() } else { 0.0 };
                    if abs > *slot {
                        *slot = abs;
                    }
                }
            }
        }
        let (chosen, active) = select_active_channel(self.channels, self.active_ch, &self.peaks);
        self.active_ch = chosen;
        update_zero_silence_state(active, &self.consecutive_zeros, &self.saw_nonzero);
        scratch.clear();
        scratch.reserve(data.len() / self.channels + 1);
        for frame in data.chunks(self.channels) {
            let raw = frame.get(chosen).copied().unwrap_or(frame[0]);
            let s = to_f32(raw);
            scratch.push(if s.is_finite() { s } else { 0.0 });
        }
    }
}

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

/// PCM16 little-endian mono resampler with triangle-weighted (Bartlett) anti-aliasing
/// when downsampling (e.g. Windows WASAPI 48 kHz -> 16 kHz) and linear interpolation when
/// upsampling. Guards zero rates and odd byte lengths.
pub fn resample_pcm16_mono(pcm: &[u8], src_rate: u32, dst_rate: u32) -> Vec<u8> {
    if src_rate == dst_rate || pcm.len() < 2 || src_rate == 0 || dst_rate == 0 {
        return pcm[..(pcm.len() & !1)].to_vec();
    }
    let src_samples: Vec<f32> =
        pcm.as_chunks::<2>().0.iter().map(|&c| i16::from_le_bytes(c) as f32).collect();
    let dst_len = ((src_samples.len() as u64 * dst_rate as u64) / src_rate as u64)
        .min(MAX_RESAMPLED_SAMPLES as u64) as usize;
    let ratio = src_rate as f64 / dst_rate as f64;
    let mut out = Vec::with_capacity(dst_len * 2);
    if src_rate > dst_rate {
        let len = src_samples.len();
        for i in 0..dst_len {
            let center = i as f64 * ratio;
            let start = (center - ratio).floor().max(0.0) as usize;
            let end = ((center + ratio).ceil() as usize).min(len.saturating_sub(1));
            let mut acc = 0.0f64;
            let mut w_sum = 0.0f64;
            for (j, &s) in src_samples.iter().enumerate().take(end + 1).skip(start) {
                let dist = (j as f64 - center).abs();
                let w = 1.0 - dist / ratio;
                if w > 0.0 {
                    acc += s as f64 * w;
                    w_sum += w;
                }
            }
            let sample = if w_sum > 0.0 { acc / w_sum } else { 0.0 };
            let val = sample.clamp(-32768.0, 32767.0).round() as i16;
            out.extend_from_slice(&val.to_le_bytes());
        }
    } else {
        for i in 0..dst_len {
            let pos = i as f64 * ratio;
            let idx = pos.floor() as usize;
            let frac = pos - idx as f64;
            let s0 = src_samples.get(idx).copied().unwrap_or(0.0);
            let s1 = src_samples.get(idx + 1).copied().unwrap_or(s0);
            let val = (s0 as f64 + (s1 - s0) as f64 * frac).clamp(-32768.0, 32767.0).round() as i16;
            out.extend_from_slice(&val.to_le_bytes());
        }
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

/// Stateful streaming resampler preserving phase and boundary samples across CoreAudio/WASAPI
/// callbacks so chunked capture (e.g. 48 kHz / 44.1 kHz -> 16 kHz) has zero drift or clicks.
/// Uses triangle-weighted (Bartlett) anti-aliasing when downsampling to match `resample_pcm16_mono`.
#[derive(Debug, Clone)]
pub struct StreamingResampler {
    src_rate: u32,
    dst_rate: u32,
    phase: f64,
    prev_sample: Option<f32>,
    history: VecDeque<f32>,
    history_start: f64,
}

impl StreamingResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate,
            dst_rate,
            phase: 0.0,
            prev_sample: None,
            history: VecDeque::with_capacity(4096),
            history_start: 0.0,
        }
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
        if self.src_rate > self.dst_rate {
            self.history.reserve(samples.len());
            for &raw in samples {
                let s = if raw.is_finite() { raw.clamp(-1.0, 1.0) } else { 0.0 };
                self.history.push_back(s);
            }
            let total_end = self.history_start + self.history.len() as f64;
            let ready_limit = total_end - (step - 1.0);
            let est = (((samples.len() as f64 / step) + 2.0).max(0.0) as usize)
                .min(MAX_RESAMPLED_SAMPLES);
            out.reserve(est * 2);
            let mut emitted = 0usize;
            while self.phase < ready_limit && emitted < MAX_RESAMPLED_SAMPLES {
                let start = (self.phase - step).floor().max(0.0);
                let end = (self.phase + step).ceil();
                let mut acc = 0.0f64;
                let mut w_sum = 0.0f64;
                let base = self.history_start as usize;
                let mut idx = start.max(self.history_start) as usize;
                let end_idx = (end as usize).min(base + self.history.len() - 1);
                while idx <= end_idx {
                    let dist = (idx as f64 - self.phase).abs();
                    let w = 1.0 - dist / step;
                    if w > 0.0 {
                        acc += self.history[idx - base] as f64 * w;
                        w_sum += w;
                    }
                    idx += 1;
                }
                let sample = if w_sum > 0.0 { acc / w_sum } else { 0.0 };
                let val = (sample * 32767.0).clamp(-32768.0, 32767.0).round() as i16;
                out.extend_from_slice(&val.to_le_bytes());
                self.phase += step;
                emitted += 1;
            }
            if emitted == MAX_RESAMPLED_SAMPLES && self.phase < ready_limit {
                // Guard against unbounded history retention on single oversized pushes.
                let keep_from = (total_end - step).floor().max(self.history_start) as usize;
                let base = self.history_start as usize;
                let drop_count = keep_from.saturating_sub(base).min(self.history.len());
                for _ in 0..drop_count {
                    let _ = self.history.pop_front();
                }
                self.history_start = 0.0;
                self.phase = self.history.len() as f64;
            } else {
                let drop_before = (self.phase - step).floor().max(self.history_start) as usize;
                let base = self.history_start as usize;
                let drop_count = drop_before.saturating_sub(base).min(self.history.len());
                for _ in 0..drop_count {
                    let _ = self.history.pop_front();
                }
                if drop_count > 0 {
                    self.history_start = (base + drop_count) as f64;
                }
            }
            return;
        }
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
    consecutive_zero_callbacks: Arc<AtomicU64>,
    saw_nonzero_audio: Arc<AtomicBool>,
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
        let consecutive_zero_callbacks = Arc::new(AtomicU64::new(0));
        let saw_nonzero_audio = Arc::new(AtomicBool::new(false));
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
        let zeros_cb = consecutive_zero_callbacks.clone();
        let nonzero_cb = saw_nonzero_audio.clone();
        let stream = match sample_format {
            SampleFormat::F32 => {
                let tx_cb = tx.clone();
                let mut resampler = StreamingResampler::new(src_rate, dst_rate);
                let mut scratch = Vec::<f32>::with_capacity(2048);
                let mut out_buf = Vec::<u8>::with_capacity(4096);
                let mut picker = ChannelPicker::new(channels, zeros_cb, nonzero_cb);
                device.build_input_stream(
                    config,
                    move |data: &[f32], _| {
                        picker.copy_mono(data, &mut scratch, |v| v);
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            out_buf.clear();
                            resampler.push_f32(&scratch, &mut out_buf);
                            if !out_buf.is_empty() {
                                let _ = tx_cb.try_send(out_buf.clone());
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
                let mut scratch = Vec::<f32>::with_capacity(2048);
                let mut out_buf = Vec::<u8>::with_capacity(4096);
                let mut picker = ChannelPicker::new(channels, zeros_cb, nonzero_cb);
                device.build_input_stream(
                    config,
                    move |data: &[i16], _| {
                        picker.copy_mono(data, &mut scratch, |v| v as f32 / 32768.0);
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            out_buf.clear();
                            resampler.push_f32(&scratch, &mut out_buf);
                            if !out_buf.is_empty() {
                                let _ = tx_cb.try_send(out_buf.clone());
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
                let mut scratch = Vec::<f32>::with_capacity(2048);
                let mut out_buf = Vec::<u8>::with_capacity(4096);
                let mut picker = ChannelPicker::new(channels, zeros_cb, nonzero_cb);
                device.build_input_stream(
                    config,
                    move |data: &[u16], _| {
                        picker.copy_mono(data, &mut scratch, |v| (v as f32 - 32768.0) / 32768.0);
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            out_buf.clear();
                            resampler.push_f32(&scratch, &mut out_buf);
                            if !out_buf.is_empty() {
                                let _ = tx_cb.try_send(out_buf.clone());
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
                let mut scratch = Vec::<f32>::with_capacity(2048);
                let mut out_buf = Vec::<u8>::with_capacity(4096);
                let mut picker = ChannelPicker::new(channels, zeros_cb, nonzero_cb);
                device.build_input_stream(
                    config,
                    move |data: &[i32], _| {
                        picker
                            .copy_mono(data, &mut scratch, |v| (v as f64 / 2_147_483_648.0) as f32);
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            out_buf.clear();
                            resampler.push_f32(&scratch, &mut out_buf);
                            if !out_buf.is_empty() {
                                let _ = tx_cb.try_send(out_buf.clone());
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
                let mut scratch = Vec::<f32>::with_capacity(2048);
                let mut out_buf = Vec::<u8>::with_capacity(4096);
                let mut picker = ChannelPicker::new(channels, zeros_cb, nonzero_cb);
                device.build_input_stream(
                    config,
                    move |data: &[f64], _| {
                        picker.copy_mono(data, &mut scratch, |v| v as f32);
                        if !scratch.is_empty() {
                            frames_cb.fetch_add(scratch.len() as u64, Ordering::Relaxed);
                            out_buf.clear();
                            resampler.push_f32(&scratch, &mut out_buf);
                            if !out_buf.is_empty() {
                                let _ = tx_cb.try_send(out_buf.clone());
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
            Self {
                stream: Some(stream),
                sample_rate: dst_rate,
                stream_error,
                received_frames,
                consecutive_zero_callbacks,
                saw_nonzero_audio,
            },
            rx,
        ))
    }

    pub fn take_error(&self) -> Option<String> {
        self.stream_error.lock().take()
    }

    pub fn received_frames(&self) -> u64 {
        self.received_frames.load(Ordering::Relaxed)
    }

    /// Returns `true` when the microphone delivered >= 35 callbacks containing only silence
    /// (common when macOS virtual audio drivers or muted interfaces emit zero buffers).
    pub fn is_delivering_zero_silence(&self) -> bool {
        self.received_frames.load(Ordering::Relaxed) > 0
            && !self.saw_nonzero_audio.load(Ordering::Relaxed)
            && self.consecutive_zero_callbacks.load(Ordering::Relaxed)
                >= ZERO_SILENCE_CALLBACK_THRESHOLD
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
        // Decode i16 samples outside the ring lock to minimize contention with try_lock().
        let samples: Vec<i16> =
            converted.as_chunks::<2>().0.iter().map(|&c| i16::from_le_bytes(c)).collect();
        let mut q = self.ring.lock();
        let overflow = (q.len() + samples.len()).saturating_sub(self.max_samples);
        if overflow >= q.len() {
            q.clear();
            let start = samples.len().saturating_sub(self.max_samples);
            q.extend(samples[start..].iter().copied());
        } else {
            for _ in 0..overflow {
                let _ = q.pop_front();
            }
            q.extend(samples);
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
            .as_chunks::<2>()
            .0
            .iter()
            .zip(ref_48.as_chunks::<2>().0.iter())
            .map(|(&a, &b)| (i16::from_le_bytes(a) as i32 - i16::from_le_bytes(b) as i32).abs())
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
            chunked_44.as_chunks::<2>().0.iter().map(|&c| i16::from_le_bytes(c) as i32).collect();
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

    #[test]
    fn select_active_channel_handles_multichannel_and_sticky_retention() {
        assert_eq!(select_active_channel(1, 0, &[0.2]), (0, true));
        assert_eq!(select_active_channel(1, 0, &[0.0]), (0, false));
        // Channel 0 silent, channel 1 active -> switches to channel 1.
        assert_eq!(select_active_channel(2, 0, &[0.0, 0.25]), (1, true));
        // Sticky retention: keeps channel 1 while active even if channel 0 is louder.
        assert_eq!(select_active_channel(2, 1, &[0.8, 0.05]), (1, true));
        // All-zero buffers report inactive without jittering.
        assert_eq!(select_active_channel(4, 2, &[0.0, 0.0, 0.0, 0.0]), (2, false));
    }

    #[test]
    fn downsample_attenuates_nyquist_alias_and_preserves_speech_tone() {
        let make_pcm = |freq_hz: f32, rate: u32, frames: usize| -> Vec<u8> {
            let mut pcm = Vec::with_capacity(frames * 2);
            for i in 0..frames {
                let s = (2.0 * std::f32::consts::PI * freq_hz * i as f32 / rate as f32).sin();
                let v = (s * 20_000.0).round() as i16;
                pcm.extend_from_slice(&v.to_le_bytes());
            }
            pcm
        };
        let peak_amp = |pcm: &[u8]| -> i32 {
            // Skip edge frames to measure steady-state amplitude.
            let samples: Vec<i32> =
                pcm.as_chunks::<2>().0.iter().map(|&c| i16::from_le_bytes(c) as i32).collect();
            samples[16..samples.len() - 16].iter().map(|v| v.abs()).max().unwrap_or(0)
        };

        let speech = make_pcm(1_000.0, 48_000, 4_800);
        let speech_out = resample_pcm16_mono(&speech, 48_000, 16_000);
        let speech_peak = peak_amp(&speech_out);
        assert!(speech_peak > 17_000, "speech tone attenuated too much: {speech_peak}");

        // 16 kHz at 48 kHz input aliases directly to DC under naive 3:1 point sampling.
        let alias = make_pcm(16_000.0, 48_000, 4_800);
        let alias_out = resample_pcm16_mono(&alias, 48_000, 16_000);
        let alias_peak = peak_amp(&alias_out);
        assert!(alias_peak < 500, "16 kHz alias not attenuated: {alias_peak}");

        // Verify StreamingResampler matches anti-aliased attenuation across chunk boundaries.
        let mut sr = StreamingResampler::new(48_000, 16_000);
        let alias_f32: Vec<f32> = alias
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| i16::from_le_bytes(c) as f32 / 32767.0)
            .collect();
        let mut sr_out = Vec::new();
        for ch in alias_f32.chunks(512) {
            sr.push_f32(ch, &mut sr_out);
        }
        assert!(peak_amp(&sr_out) < 500, "StreamingResampler 16 kHz alias not attenuated");
    }
}
