//! Wayland capture backend using fast `grim -t ppm -` (with PNG fallback) plus static-frame
//! JPEG reuse, and AT-SPI2-capable `Mode::Background` input while keeping `Mode::Drive`
//! fail-closed until RemoteDesktop/EIS portal consent is granted.

use crate::session::{LinuxSessionEnv, detect_env_scale, parse_ppm_p6_to_bgra};
use bytes::Bytes;
use dive_action::{
    AccessibilityBackend, Backends, HeldState, InputBackend, PlannedEvent, PlatformCapabilities,
};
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

enum GrimRunError {
    Spawn(String),
    Timeout(String),
    Wait(String),
}

impl GrimRunError {
    fn into_message(self) -> String {
        match self {
            Self::Spawn(m) | Self::Timeout(m) | Self::Wait(m) => m,
        }
    }
}

fn run_command_with_timeout(
    cmd: &mut ProcCommand,
    timeout: Duration,
) -> Result<(i32, Vec<u8>, Vec<u8>), GrimRunError> {
    let mut child =
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(
            |e| GrimRunError::Spawn(format!("Wayland capture helper (grim) failed to spawn: {e}")),
        )?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| GrimRunError::Wait("missing grim stdout pipe".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| GrimRunError::Wait("missing grim stderr pipe".to_string()))?;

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
            Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(GrimRunError::Timeout(
                    "Wayland capture helper (grim) timed out and was terminated".to_string(),
                ));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(GrimRunError::Wait(format!("capture helper (grim) wait failed: {e}")));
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
    last_display: Option<DisplayGeometry>,
    last_jpeg: Option<(u32, u32, Bytes)>,
    last_masks: Vec<Rect>,
}

/// Wayland capture backend powered by `grim -t ppm -` (PNG fallback) with static-frame JPEG reuse.
pub struct WaylandGrimCapture {
    inner: Mutex<WaylandCaptureInner>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl WaylandGrimCapture {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        Self {
            inner: Mutex::new(WaylandCaptureInner {
                seq: 0,
                gate: ChangeGate::default(),
                last_display: None,
                last_jpeg: None,
                last_masks: Vec::new(),
            }),
            secure_rects,
        }
    }
}

impl CaptureBackend for WaylandGrimCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        self.inner.lock().last_display.clone().into_iter().collect()
    }

    fn grab(&self, scope: CaptureScope) -> Result<Frame, String> {
        if matches!(scope, CaptureScope::Private(_)) {
            return Err(
                "Wayland private window-scoped capture is not implemented yet; failing closed"
                    .to_string(),
            );
        }
        // Prefer raw PPM P6 output (avoids slow lossless PNG encode/decode on 4K frames).
        // Fall back to PNG only when grim ran and rejected `-t ppm` or emitted unparseable PPM;
        // do NOT retry after spawn (ENOENT), timeout, or wait failure.
        let mut ppm_cmd = ProcCommand::new("grim");
        ppm_cmd.args(["-t", "ppm", "-"]);
        let ppm_attempt = match run_command_with_timeout(&mut ppm_cmd, GRIM_TIMEOUT) {
            Ok((0, stdout, _)) => parse_ppm_p6_to_bgra(&stdout).ok(),
            Ok(_) => None,
            Err(err) => return Err(err.into_message()),
        };
        let (w, h, mut bgra) = match ppm_attempt {
            Some(parsed) => parsed,
            None => {
                let mut png_cmd = ProcCommand::new("grim");
                png_cmd.arg("-");
                let (code, stdout, stderr) = run_command_with_timeout(&mut png_cmd, GRIM_TIMEOUT)
                    .map_err(GrimRunError::into_message)?;
                if code != 0 {
                    let msg = String::from_utf8_lossy(&stderr);
                    return Err(format!("grim failed (exit={code}): {}", msg.trim()));
                }
                let decoded = image::load_from_memory_with_format(&stdout, image::ImageFormat::Png)
                    .map_err(|e| format!("grim failed to decode PNG output: {e}"))?
                    .to_rgba8();
                let (dw, dh) = decoded.dimensions();
                let mut raw = decoded.into_raw();
                for px in raw.as_chunks_mut::<4>().0 {
                    px.swap(0, 2); // RGBA -> BGRA
                }
                (dw, dh, raw)
            }
        };

        let scale = detect_env_scale(std::env::var("GDK_SCALE").ok().as_deref(), None, None);
        let display = DisplayGeometry {
            id: 1,
            width_pt: f64::from(w),
            height_pt: f64::from(h),
            scale,
            origin: Point::new(0.0, 0.0),
        };
        let mapping = Mapping::new(display.clone(), w, h);
        // Fail closed on HiDPI Wayland: mask both physical-coord AT-SPI2 rects and scaled
        // logical-coord rects so password fields are never under-masked.
        let mut masks = Vec::new();
        for r in self.secure_rects.lock().iter() {
            masks.push(match &mapping {
                Some(m) => m.rect_to_shot(*r),
                None => *r,
            });
            if scale > 1.0 {
                let scaled = Rect::new(r.x * scale, r.y * scale, r.w * scale, r.h * scale);
                masks.push(match &mapping {
                    Some(m) => m.rect_to_shot(scaled),
                    None => scaled,
                });
            }
        }
        if !masks.is_empty() {
            mask_rects_bgra(&mut bgra, w, h, &masks);
        }

        let w16 = u16::try_from(w).map_err(|_| "Wayland frame width exceeds JPEG u16 limit")?;
        let h16 = u16::try_from(h).map_err(|_| "Wayland frame height exceeds JPEG u16 limit")?;
        let mut st = self.inner.lock();
        st.seq = st.seq.saturating_add(1);
        let seq = st.seq;
        st.last_display = Some(display.clone());
        let changed_rect = st.gate.check_bgra(&bgra, w, h);
        let jpeg = if changed_rect.is_none()
            && masks == st.last_masks
            && let Some((cw, ch, ref cached)) = st.last_jpeg
            && cw == w
            && ch == h
        {
            cached.clone()
        } else {
            let encoded = encode_bgra_jpeg(&bgra, w16, h16, 75)?;
            st.last_jpeg = Some((w, h, encoded.clone()));
            st.last_masks = masks;
            encoded
        };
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
        let mut st = self.inner.lock();
        st.gate = ChangeGate::default();
        st.last_jpeg = None;
        st.last_masks.clear();
    }
}

/// Wayland input adapter supporting semantic AT-SPI2 `Mode::Background` actions while
/// failing closed on `Mode::Drive` physical injection until RemoteDesktop/EIS portal consent.
pub struct WaylandInput {
    env: LinuxSessionEnv,
    ax: Option<Arc<dyn AccessibilityBackend>>,
}

impl WaylandInput {
    pub fn new(env: LinuxSessionEnv, ax: Option<Arc<dyn AccessibilityBackend>>) -> Self {
        Self { env, ax }
    }
}

impl InputBackend for WaylandInput {
    fn capabilities(&self) -> PlatformCapabilities {
        let mut caps = self.env.capabilities(true);
        caps.supports_background_click = self.ax.is_some();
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

    fn execute(&self, mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        match mode {
            Mode::DryRun => Ok(ObservedVia::DryRun),
            Mode::Guide => Ok(ObservedVia::Overlay),
            Mode::Background => {
                let ax = self
                    .ax
                    .as_ref()
                    .ok_or("Linux AT-SPI2 backend unavailable for background mode")?;
                for ev in events {
                    match ev {
                        PlannedEvent::ElementPress { n } => ax.perform_press(*n)?,
                        PlannedEvent::ElementFocus { n } => ax.perform_focus(*n)?,
                        PlannedEvent::ElementType { n, text, .. } => {
                            ax.perform_type(*n, text.as_str())?
                        }
                        PlannedEvent::OpenTarget { target } => {
                            crate::x11_backend::open_target_linux(target)?
                        }
                        PlannedEvent::WaitMs { ms } => {
                            thread::sleep(Duration::from_millis((*ms).min(10_000)));
                        }
                        PlannedEvent::Noop => {}
                        _ => {
                            return Err(
                                "background mode allows only semantic AT-SPI2 actions on Wayland"
                                    .to_string(),
                            );
                        }
                    }
                }
                Ok(ObservedVia::AxPress)
            }
            Mode::Drive => {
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
    ax_opt: Option<Arc<dyn AccessibilityBackend>>,
) -> Backends {
    struct SharedAx(Arc<dyn AccessibilityBackend>);
    impl AccessibilityBackend for SharedAx {
        fn elements(&self, scope: CaptureScope) -> Vec<dive_protocol::AxElement> {
            self.0.elements(scope)
        }
        fn secure_rects(&self, scope: CaptureScope) -> Vec<Rect> {
            self.0.secure_rects(scope)
        }
        fn is_focused_secure(&self) -> Result<bool, String> {
            self.0.is_focused_secure()
        }
        fn perform_press(&self, n: u32) -> Result<(), String> {
            self.0.perform_press(n)
        }
        fn perform_focus(&self, n: u32) -> Result<(), String> {
            self.0.perform_focus(n)
        }
        fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
            self.0.perform_type(n, text)
        }
    }
    let ax_box: Box<dyn AccessibilityBackend> = match &ax_opt {
        Some(a) => Box::new(SharedAx(a.clone())),
        None => Box::new(crate::atspi::LinuxAccessibility),
    };
    Backends {
        capture: Box::new(WaylandGrimCapture::new(secure_rects)),
        ax: ax_box,
        input: Box::new(WaylandInput::new(env, ax_opt)),
        probe: Box::new(crate::x11_backend::LiveLinuxProcessProbe),
    }
}
