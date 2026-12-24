//! Wayland capture-only backend using `grim` with strict timeout and background pipe draining.
//! Pointer injection remains fail-closed until RemoteDesktop/EIS portal consent is granted.

use crate::session::LinuxSessionEnv;
use dive_action::{Backends, HeldState, InputBackend, PlannedEvent, PlatformCapabilities};
use dive_capture::{
    CaptureBackend, CaptureScope, ChangeGate, Frame, encode_bgra_jpeg, mask_rects_bgra,
};
use dive_protocol::{DisplayGeometry, Mapping, Mode, ObservedVia, Point, Rect};
use parking_lot::Mutex;
use std::io::Read;
use std::process::{Command as ProcCommand, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const GRIM_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CAPTURE_PIPE_BYTES: u64 = 64 * 1024 * 1024;

fn run_command_with_timeout(
    cmd: &mut ProcCommand,
    timeout: Duration,
) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn capture helper: {e}"))?;

    let stdout = child.stdout.take().ok_or_else(|| "missing stdout pipe".to_string())?;
    let stderr = child.stderr.take().ok_or_else(|| "missing stderr pipe".to_string())?;

    // Drain both pipes concurrently with hard byte caps so large outputs never deadlock or OOM.
    let out_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(MAX_CAPTURE_PIPE_BYTES).read_to_end(&mut buf);
        buf
    });
    let err_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.take(64 * 1024).read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err("Wayland capture helper timed out and was terminated".to_string());
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(format!("capture helper wait failed: {e}"));
            }
        }
    };

    let out = out_handle.join().unwrap_or_default();
    let err = err_handle.join().unwrap_or_default();
    Ok((status.code().unwrap_or(-1), out, err))
}

struct WaylandCaptureInner {
    seq: u64,
    gate: ChangeGate,
}

/// Wayland capture-only backend powered by `grim` (for wlroots compositors like Sway/Hyprland).
pub struct WaylandGrimCapture {
    inner: Mutex<WaylandCaptureInner>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl WaylandGrimCapture {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        Self {
            inner: Mutex::new(WaylandCaptureInner { seq: 0, gate: ChangeGate::default() }),
            secure_rects,
        }
    }
}

impl CaptureBackend for WaylandGrimCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        Vec::new()
    }

    fn grab(&self, scope: CaptureScope) -> Result<Frame, String> {
        if matches!(scope, CaptureScope::Private(_)) {
            return Err(
                "Wayland private window-scoped capture is not implemented yet; failing closed"
                    .to_string(),
            );
        }
        let mut cmd = ProcCommand::new("grim");
        cmd.arg("-");
        let (code, stdout, stderr) = run_command_with_timeout(&mut cmd, GRIM_TIMEOUT)?;
        if code != 0 {
            let msg = String::from_utf8_lossy(&stderr);
            return Err(format!("grim failed (exit={code}): {}", msg.trim()));
        }
        let decoded = image::load_from_memory_with_format(&stdout, image::ImageFormat::Png)
            .map_err(|e| format!("failed to decode grim PNG output: {e}"))?
            .to_rgba8();
        let (w, h) = decoded.dimensions();
        let mut bgra = decoded.into_raw();
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2); // RGBA -> BGRA
        }

        let display = DisplayGeometry {
            id: 1,
            width_pt: f64::from(w),
            height_pt: f64::from(h),
            scale: 1.0,
            origin: Point::new(0.0, 0.0),
        };
        let mapping = Mapping::new(display.clone(), w, h);
        let masks: Vec<Rect> = self
            .secure_rects
            .lock()
            .iter()
            .map(|r| match &mapping {
                Some(m) => m.rect_to_shot(*r),
                None => *r,
            })
            .collect();
        if !masks.is_empty() {
            mask_rects_bgra(&mut bgra, w, h, &masks);
        }

        let (seq, changed_rect) = {
            let mut st = self.inner.lock();
            st.seq = st.seq.saturating_add(1);
            let dirty = st.gate.check_bgra(&bgra, w, h);
            (st.seq, dirty)
        };
        let w16 = u16::try_from(w).map_err(|_| "Wayland frame width exceeds JPEG u16 limit")?;
        let h16 = u16::try_from(h).map_err(|_| "Wayland frame height exceeds JPEG u16 limit")?;
        let jpeg = encode_bgra_jpeg(&bgra, w16, h16, 75)?;
        Ok(Frame {
            seq,
            width: w,
            height: h,
            captured_at: Instant::now(),
            display: Some(display),
            changed: changed_rect.is_some(),
            changed_rect,
            jpeg,
        })
    }

    fn reset_frame_guard(&self) {
        self.inner.lock().gate = ChangeGate::default();
    }
}

/// Fail-closed Wayland input adapter refusing physical pointer/keyboard injection without Portal consent.
pub struct WaylandInput {
    env: LinuxSessionEnv,
}

impl WaylandInput {
    pub fn new(env: LinuxSessionEnv) -> Self {
        Self { env }
    }
}

impl InputBackend for WaylandInput {
    fn capabilities(&self) -> PlatformCapabilities {
        let mut caps = self.env.capabilities(true);
        caps.supports_window_capture = false;
        caps.supports_physical_pointer = false;
        caps
    }

    fn physical_pointer_refusal(&self) -> Option<String> {
        Some(
            self.env
                .pointer_refusal(true)
                .unwrap_or_else(|| "wayland EIS input injection is not enabled yet".to_string()),
        )
    }

    fn execute(&self, mode: Mode, _events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        match mode {
            Mode::DryRun => Ok(ObservedVia::DryRun),
            Mode::Guide => Ok(ObservedVia::Overlay),
            Mode::Background | Mode::Drive => {
                Err("wayland RemoteDesktop/EIS input is not enabled yet; failing closed".into())
            }
        }
    }

    fn release_all(&self, held: &mut HeldState) {
        let _ = held.let_go_events();
    }
}

pub fn wayland_backends_shared(
    env: LinuxSessionEnv,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
) -> Backends {
    Backends {
        capture: Box::new(WaylandGrimCapture::new(secure_rects)),
        ax: Box::new(crate::atspi::LinuxAccessibility),
        input: Box::new(WaylandInput::new(env)),
        probe: Box::new(crate::x11_backend::LiveLinuxProcessProbe),
    }
}
