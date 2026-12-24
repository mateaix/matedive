//! Live pure-Rust X11 backend (`x11rb`): RandR monitor enumeration (with Xvfb root fallback),
//! `get_image` BGRA capture + `ChangeGate` + `mask_rects_bgra` + JPEG encoding, `XTest` input
//! with reverse-order modifier unwind, NFKC-validated `xdg-open`, `/proc/stat` `btime`-anchored
//! process probe, and XInput2 takeover / double-Escape monitor with XTEST-device filtering.

use crate::keys;
use crate::session::{X11WindowMeta, visible_x11_password_manager_rects_px};
use dive_action::{
    AccessibilityBackend, Backends, HeldState, InputBackend, PlannedEvent, PlatformCapabilities,
    ProcessProbe,
};
use dive_capture::{
    CaptureBackend, CaptureScope, ChangeGate, Frame, encode_bgra_jpeg, mask_rects_bgra,
};
use dive_protocol::{
    DisplayGeometry, Mapping, Mode, MouseButton, ObservedVia, Platform, Point, Rect,
    links::validate_open_target,
};
use dive_safety::{EVENT_TAG, InputArbiter, InterruptAction, UserInputEvent, escape_keycode_for};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::process::{Command as ProcCommand, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as RandrExt;
use x11rb::protocol::xinput::{self, ConnectionExt as XInputExt, KeyEventFlags, XIEventMask};
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as XProtoExt, ImageFormat, ImageOrder, MapState, Screen, Window,
};
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;

const X11_ESCAPE_KEYSYM: u32 = 0xFF1B;

fn connect_x11() -> Result<(RustConnection, usize), String> {
    x11rb::connect(None).map_err(|e| format!("X11 connect failed: {e}"))
}

fn root_screen(conn: &RustConnection, screen_num: usize) -> Result<&Screen, String> {
    conn.setup().roots.get(screen_num).ok_or_else(|| "X11 screen missing".to_string())
}

/// Enumerates monitors via RandR, falling back gracefully to root screen geometry on minimal Xvfb.
pub fn enumerate_x11_displays(
    conn: &RustConnection,
    screen_num: usize,
) -> Result<Vec<DisplayGeometry>, String> {
    let screen = root_screen(conn, screen_num)?;
    let root = screen.root;
    let mut displays = Vec::new();
    if let Ok(res_cookie) = conn.randr_get_screen_resources_current(root)
        && let Ok(res) = res_cookie.reply()
    {
        for (idx, crtc) in res.crtcs.into_iter().enumerate() {
            if let Ok(info_cookie) = conn.randr_get_crtc_info(crtc, res.config_timestamp)
                && let Ok(info) = info_cookie.reply()
                && info.width > 0
                && info.height > 0
            {
                displays.push(DisplayGeometry {
                    id: (idx + 1) as u32,
                    width_pt: f64::from(info.width),
                    height_pt: f64::from(info.height),
                    scale: 1.0,
                    origin: Point::new(f64::from(info.x), f64::from(info.y)),
                });
            }
        }
    }
    if displays.is_empty() {
        displays.push(DisplayGeometry {
            id: 1,
            width_pt: f64::from(screen.width_in_pixels),
            height_pt: f64::from(screen.height_in_pixels),
            scale: 1.0,
            origin: Point::new(0.0, 0.0),
        });
    }
    // Prefer display containing origin (0, 0) as primary.
    displays.sort_by(|a, b| {
        let ap = a.origin.x == 0.0 && a.origin.y == 0.0;
        let bp = b.origin.x == 0.0 && b.origin.y == 0.0;
        bp.cmp(&ap).then_with(|| a.id.cmp(&b.id))
    });
    Ok(displays)
}

fn normalize_ximage_to_bgra(
    raw: &[u8],
    width: usize,
    height: usize,
    byte_order: ImageOrder,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("X11 capture dimensions must be non-empty".to_string());
    }
    let needed = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "X11 frame dimensions overflow".to_string())?;
    if raw.len() < needed {
        return Err(format!("X11 ZPixmap buffer too short: {} < {needed}", raw.len()));
    }
    if byte_order == ImageOrder::LSB_FIRST {
        let mut out = raw[..needed].to_vec();
        for px in out.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(out)
    } else {
        let mut out = vec![0u8; needed];
        for (src, dst) in
            raw[..needed].as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0.iter_mut())
        {
            // MSB_FIRST: xRGB -> BGRA
            dst[0] = src[3];
            dst[1] = src[2];
            dst[2] = src[1];
            dst[3] = 255;
        }
        Ok(out)
    }
}

fn intern_atom(conn: &RustConnection, name: &str) -> Option<u32> {
    conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom)
}

fn read_x11_string_prop(conn: &RustConnection, win: Window, atom: u32) -> Option<String> {
    let reply = conn.get_property(false, win, atom, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
    if reply.value.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&reply.value).trim_end_matches('\0').to_string())
}

fn enumerate_x11_password_manager_rects_px(conn: &RustConnection, root: Window) -> Vec<Rect> {
    let own_pid = std::process::id();
    let stacking_atom = intern_atom(conn, "_NET_CLIENT_LIST_STACKING");
    let stacking_wins: Vec<Window> = stacking_atom
        .and_then(|atom| {
            conn.get_property(false, root, atom, AtomEnum::WINDOW, 0, 4096)
                .ok()?
                .reply()
                .ok()
                .and_then(|r| {
                    r.value32().map(|it| it.collect::<Vec<Window>>()).filter(|v| !v.is_empty())
                })
        })
        .unwrap_or_default();
    let tree_wins: Vec<Window> = conn
        .query_tree(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|t| t.children)
        .unwrap_or_default();
    let mut windows: Vec<Window> =
        if stacking_wins.is_empty() { tree_wins.clone() } else { stacking_wins };
    let seen: HashSet<Window> = windows.iter().copied().collect();
    // Include viewable override_redirect popups (pinentry, gcr-prompter, quick-fill overlays)
    // which EWMH `_NET_CLIENT_LIST_STACKING` omits.
    for w in tree_wins {
        if seen.contains(&w) {
            continue;
        }
        if let Some(a) = conn.get_window_attributes(w).ok().and_then(|c| c.reply().ok())
            && a.override_redirect
            && a.map_state == MapState::VIEWABLE
        {
            windows.push(w);
        }
    }

    let state_atom = intern_atom(conn, "_NET_WM_STATE");
    let hidden_atom = intern_atom(conn, "_NET_WM_STATE_HIDDEN");
    let net_name_atom = intern_atom(conn, "_NET_WM_NAME");
    let pid_atom = intern_atom(conn, "_NET_WM_PID");
    let wm_class_atom: u32 = AtomEnum::WM_CLASS.into();
    let wm_name_atom: u32 = AtomEnum::WM_NAME.into();
    let opacity_atom = intern_atom(conn, "_NET_WM_WINDOW_OPACITY");

    let mut metas = Vec::with_capacity(windows.len());
    for win in windows {
        let Some(attrs) = conn.get_window_attributes(win).ok().and_then(|c| c.reply().ok()) else {
            continue;
        };
        if attrs.map_state != MapState::VIEWABLE {
            continue;
        }
        let hidden = match (state_atom, hidden_atom) {
            (Some(sa), Some(ha)) => conn
                .get_property(false, win, sa, AtomEnum::ATOM, 0, 64)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().map(|mut it| it.any(|a| a == ha)))
                .unwrap_or(false),
            _ => false,
        };
        if hidden {
            continue;
        }
        let Some(geom) = conn.get_geometry(win).ok().and_then(|c| c.reply().ok()) else {
            continue;
        };
        if geom.width == 0 || geom.height == 0 {
            continue;
        }
        let Some(origin) =
            conn.translate_coordinates(win, root, 0, 0).ok().and_then(|c| c.reply().ok())
        else {
            continue;
        };
        let mut names = Vec::new();
        let mut pid_opt: Option<u32> = None;
        let read_win_meta =
            |target: Window, names_out: &mut Vec<String>, pid_out: &mut Option<u32>| {
                if let Some(cls) = read_x11_string_prop(conn, target, wm_class_atom) {
                    for part in cls.split('\0').filter(|s| !s.is_empty()) {
                        names_out.push(part.to_string());
                    }
                }
                if let Some(pa) = pid_atom
                    && let Some(pid) = conn
                        .get_property(false, target, pa, AtomEnum::CARDINAL, 0, 1)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .and_then(|r| r.value32().and_then(|mut it| it.next()))
                {
                    *pid_out = Some(pid);
                    if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
                        let comm = comm.trim();
                        if !comm.is_empty() {
                            names_out.push(comm.to_string());
                        }
                    }
                }
            };
        read_win_meta(win, &mut names, &mut pid_opt);
        let mut title = net_name_atom
            .and_then(|a| read_x11_string_prop(conn, win, a))
            .or_else(|| read_x11_string_prop(conn, win, wm_name_atom))
            .unwrap_or_default();
        // When falling back to `query_tree(root)`, top-level entries are often WM reparenting
        // frames with empty properties; inspect direct children (depth 1) for client identity.
        if names.is_empty()
            && title.is_empty()
            && let Some(sub) = conn.query_tree(win).ok().and_then(|c| c.reply().ok())
        {
            for child in sub.children {
                read_win_meta(child, &mut names, &mut pid_opt);
                if title.is_empty() {
                    title = net_name_atom
                        .and_then(|a| read_x11_string_prop(conn, child, a))
                        .or_else(|| read_x11_string_prop(conn, child, wm_name_atom))
                        .unwrap_or_default();
                }
            }
        }
        // Fail closed on cover eligibility for own windows, override-redirect popups,
        // 32-bit ARGB windows, and non-opaque `_NET_WM_WINDOW_OPACITY`.
        let opaque = pid_opt != Some(own_pid)
            && !attrs.override_redirect
            && geom.depth != 32
            && opacity_atom
                .and_then(|oa| {
                    conn.get_property(false, win, oa, AtomEnum::CARDINAL, 0, 1)
                        .ok()?
                        .reply()
                        .ok()?
                        .value32()
                        .and_then(|mut it| it.next())
                })
                .is_none_or(|v| v == u32::MAX);

        metas.push(X11WindowMeta {
            viewable: true,
            hidden: false,
            opaque,
            names,
            title,
            bounds_px: Rect::new(
                f64::from(origin.dst_x),
                f64::from(origin.dst_y),
                f64::from(geom.width),
                f64::from(geom.height),
            ),
        });
    }
    visible_x11_password_manager_rects_px(&metas)
}

struct CaptureInner {
    seq: u64,
    gate: ChangeGate,
}

/// Live pure-Rust X11 capture backend (`x11rb` `get_image` + RandR + `ChangeGate` + JPEG).
pub struct LiveX11Capture {
    inner: Mutex<CaptureInner>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl LiveX11Capture {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        Self {
            inner: Mutex::new(CaptureInner { seq: 0, gate: ChangeGate::default() }),
            secure_rects,
        }
    }
}

impl CaptureBackend for LiveX11Capture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        let Ok((conn, screen_num)) = connect_x11() else {
            return Vec::new();
        };
        enumerate_x11_displays(&conn, screen_num).unwrap_or_default()
    }

    fn grab(&self, scope: CaptureScope) -> Result<Frame, String> {
        if matches!(scope, CaptureScope::Private(_)) {
            return Err("X11 private window-scoped capture is not implemented yet; failing closed"
                .to_string());
        }
        let (conn, screen_num) = connect_x11()?;
        let screen = root_screen(&conn, screen_num)?;
        let root: Window = screen.root;
        let primary = enumerate_x11_displays(&conn, screen_num)?
            .into_iter()
            .next()
            .ok_or_else(|| "no X11 display available".to_string())?;
        let gx = primary.origin.x.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let gy = primary.origin.y.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let width = primary.width_pt.round().clamp(1.0, f64::from(u16::MAX)) as u16;
        let height = primary.height_pt.round().clamp(1.0, f64::from(u16::MAX)) as u16;

        let vaults_before = enumerate_x11_password_manager_rects_px(&conn, root);
        let img = conn
            .get_image(ImageFormat::Z_PIXMAP, root, gx, gy, width, height, !0u32)
            .map_err(|e| format!("X11 GetImage send failed: {e}"))?
            .reply()
            .map_err(|e| format!("X11 GetImage reply failed: {e}"))?;
        let vaults_after = enumerate_x11_password_manager_rects_px(&conn, root);

        if img.depth != 24 && img.depth != 32 {
            return Err(format!("unsupported X11 color depth: {} (expected 24 or 32)", img.depth));
        }
        let w = usize::from(width);
        let h = usize::from(height);
        let mut bgra = normalize_ximage_to_bgra(&img.data, w, h, conn.setup().image_byte_order)?;
        let mapping = Mapping::new(primary.clone(), u32::from(width), u32::from(height));
        let mut masks: Vec<Rect> = self
            .secure_rects
            .lock()
            .iter()
            .map(|r| match &mapping {
                Some(m) => m.rect_to_shot(*r),
                None => *r,
            })
            .collect();
        masks.extend(
            vaults_before
                .into_iter()
                .chain(vaults_after)
                .map(|r| Rect::new(r.x - f64::from(gx), r.y - f64::from(gy), r.w, r.h)),
        );
        if !masks.is_empty() {
            mask_rects_bgra(&mut bgra, u32::from(width), u32::from(height), &masks);
        }
        let (seq, changed_rect) = {
            let mut st = self.inner.lock();
            st.seq = st.seq.saturating_add(1);
            let dirty = st.gate.check_bgra(&bgra, u32::from(width), u32::from(height));
            (st.seq, dirty)
        };
        let jpeg = encode_bgra_jpeg(&bgra, width, height, 75)?;
        Ok(Frame {
            seq,
            width: u32::from(width),
            height: u32::from(height),
            captured_at: Instant::now(),
            display: Some(primary),
            changed: changed_rect.is_some(),
            changed_rect,
            jpeg,
        })
    }

    fn reset_frame_guard(&self) {
        self.inner.lock().gate = ChangeGate::default();
    }
}

struct KeymapCache {
    min_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: Vec<u32>,
}

impl KeymapCache {
    fn fetch(conn: &RustConnection) -> Result<Self, String> {
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        let mapping = conn
            .get_keyboard_mapping(min_kc, count)
            .map_err(|e| format!("X11 GetKeyboardMapping send failed: {e}"))?
            .reply()
            .map_err(|e| format!("X11 GetKeyboardMapping reply failed: {e}"))?;
        let per_kc = usize::from(mapping.keysyms_per_keycode);
        if per_kc == 0 {
            return Err("X11 keyboard mapping empty".to_string());
        }
        Ok(Self { min_keycode: min_kc, keysyms_per_keycode: per_kc, keysyms: mapping.keysyms })
    }

    fn find(&self, target_sym: u32) -> Result<(u8, bool), String> {
        for (idx, chunk) in self.keysyms.chunks_exact(self.keysyms_per_keycode).enumerate() {
            let kc = self.min_keycode.saturating_add(idx as u8);
            if chunk.first().copied() == Some(target_sym) {
                return Ok((kc, false));
            }
            if self.keysyms_per_keycode >= 2 && chunk[1] == target_sym {
                return Ok((kc, true));
            }
            // Per X11 core protocol, if col 1 is NoSymbol (0), lowercase letters map shifted to uppercase.
            if target_sym <= 0x7F
                && (target_sym as u8).is_ascii_uppercase()
                && chunk.first().copied() == Some(target_sym + 32)
                && chunk.get(1).copied().unwrap_or(0) == 0
            {
                return Ok((kc, true));
            }
        }
        Err(format!("keysym 0x{target_sym:x} not mapped on active X11 keymap"))
    }
}

fn x11_button(btn: MouseButton) -> u8 {
    match btn {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 3,
    }
}

fn open_target_xdg(raw: &str) -> Result<(), String> {
    let folded: String = raw.trim().nfkc().collect();
    validate_open_target(&folded).map_err(|e| format!("open target denied: {e}"))?;
    let mut child = ProcCommand::new("xdg-open")
        .arg(&folded)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to spawn xdg-open: {e}"))?;
    // Reap in a detached thread so zero zombie processes accumulate.
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Live pure-Rust X11 `InputBackend` using `XTest`.
pub struct LiveX11Input {
    conn: Mutex<Option<(RustConnection, usize)>>,
    hook_active: Arc<AtomicBool>,
    ax: Option<Arc<dyn AccessibilityBackend>>,
}

impl LiveX11Input {
    pub fn new(hook_active: Arc<AtomicBool>, ax: Option<Arc<dyn AccessibilityBackend>>) -> Self {
        Self { conn: Mutex::new(None), hook_active, ax }
    }

    fn with_conn<T>(
        &self,
        f: impl FnOnce(&RustConnection, Window) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.conn.lock();
        if guard.is_none() {
            *guard = Some(connect_x11()?);
        }
        let (conn, screen_num) = guard.as_ref().expect("initialized above");
        let root = root_screen(conn, *screen_num)?.root;
        let res = f(conn, root);
        if res.is_err() {
            // Drop cached socket on error so subsequent calls reconnect cleanly.
            *guard = None;
        }
        res
    }

    fn send_fake_key(
        &self,
        conn: &RustConnection,
        root: Window,
        keycode: u8,
        down: bool,
    ) -> Result<(), String> {
        let ev_type = if down { 2u8 } else { 3u8 }; // KeyPress / KeyRelease
        conn.xtest_fake_input(ev_type, keycode, 0, root, 0, 0, 0)
            .map_err(|e| format!("XTest key failed: {e}"))?;
        conn.flush().map_err(|e| format!("X11 flush failed: {e}"))
    }

    fn send_fake_button(
        &self,
        conn: &RustConnection,
        root: Window,
        btn: u8,
        down: bool,
    ) -> Result<(), String> {
        let ev_type = if down { 4u8 } else { 5u8 }; // ButtonPress / ButtonRelease
        conn.xtest_fake_input(ev_type, btn, 0, root, 0, 0, 0)
            .map_err(|e| format!("XTest button failed: {e}"))?;
        conn.flush().map_err(|e| format!("X11 flush failed: {e}"))
    }

    fn send_fake_motion(
        &self,
        conn: &RustConnection,
        root: Window,
        x: f64,
        y: f64,
    ) -> Result<(), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("pointer coordinates must be finite".to_string());
        }
        let rx = x.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let ry = y.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        conn.xtest_fake_input(6u8, 0, 0, root, rx, ry, 0) // MotionNotify
            .map_err(|e| format!("XTest motion failed: {e}"))?;
        conn.flush().map_err(|e| format!("X11 flush failed: {e}"))
    }
}

impl InputBackend for LiveX11Input {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            platform: Platform::Linux,
            supports_background_click: self.ax.is_some(),
            supports_window_activation: false,
            supports_physical_pointer: true,
            supports_clipboard_readback: false,
            supports_global_input_tap: self.hook_active.load(Ordering::SeqCst),
            supports_window_capture: false,
            display_server: Some("x11".to_string()),
        }
    }

    fn execute(&self, mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        match mode {
            Mode::DryRun => Ok(ObservedVia::DryRun),
            Mode::Guide => Ok(ObservedVia::Overlay),
            Mode::Background => {
                let ax = self
                    .ax
                    .as_ref()
                    .ok_or_else(|| "Linux AT-SPI2 backend unavailable for background mode")?;
                for ev in events {
                    match ev {
                        PlannedEvent::ElementPress { n } => ax.perform_press(*n)?,
                        PlannedEvent::ElementFocus { n } => ax.perform_focus(*n)?,
                        PlannedEvent::ElementType { n, text, .. } => {
                            ax.perform_type(*n, text.as_str())?
                        }
                        PlannedEvent::OpenTarget { target } => open_target_xdg(target)?,
                        PlannedEvent::WaitMs { ms } => {
                            thread::sleep(Duration::from_millis((*ms).min(10_000)));
                        }
                        PlannedEvent::Noop => {}
                        _ => {
                            return Err(
                                "background mode allows only semantic AT-SPI2 actions on Linux"
                                    .to_string(),
                            );
                        }
                    }
                }
                Ok(ObservedVia::AxPress)
            }
            Mode::Drive => self.with_conn(|conn, root| {
                let mut keymap: Option<KeymapCache> = None;
                for ev in events {
                    match ev {
                        PlannedEvent::Move { x, y } => self.send_fake_motion(conn, root, *x, *y)?,
                        PlannedEvent::MouseDown { x, y, button } => {
                            self.send_fake_motion(conn, root, *x, *y)?;
                            self.send_fake_button(conn, root, x11_button(*button), true)?;
                        }
                        PlannedEvent::MouseDrag { x, y, button: _ } => {
                            self.send_fake_motion(conn, root, *x, *y)?;
                        }
                        PlannedEvent::MouseUp { x, y, button } => {
                            self.send_fake_motion(conn, root, *x, *y)?;
                            self.send_fake_button(conn, root, x11_button(*button), false)?;
                        }
                        PlannedEvent::Scroll { x, y, dx_lines, dy_lines } => {
                            self.send_fake_motion(conn, root, *x, *y)?;
                            let v_btn = if *dy_lines >= 0 { 5u8 } else { 4u8 };
                            for _ in 0..dy_lines.unsigned_abs().min(20) {
                                self.send_fake_button(conn, root, v_btn, true)?;
                                self.send_fake_button(conn, root, v_btn, false)?;
                            }
                            let h_btn = if *dx_lines >= 0 { 7u8 } else { 6u8 };
                            for _ in 0..dx_lines.unsigned_abs().min(20) {
                                self.send_fake_button(conn, root, h_btn, true)?;
                                self.send_fake_button(conn, root, h_btn, false)?;
                            }
                        }
                        PlannedEvent::TypeChunk { text, .. } => {
                            if keymap.is_none() {
                                keymap = Some(KeymapCache::fetch(conn)?);
                            }
                            let km = keymap.as_ref().expect("fetched above");
                            let shift_kc = km.find(0xFFE1).ok().map(|(k, _)| k);
                            for ch in text.as_str().chars() {
                                let sym = match ch {
                                    '\n' | '\r' => 0xFF0D,
                                    '\t' => 0xFF09,
                                    c if (c as u32) < 0x20 || (c as u32) == 0x7F => {
                                        return Err("refusing control character in X11 type".into());
                                    }
                                    c if (c as u32) <= 0xFF => c as u32,
                                    c => 0x0100_0000 | (c as u32),
                                };
                                let (kc, needs_shift) = km.find(sym)?;
                                if needs_shift {
                                    let Some(sk) = shift_kc else {
                                        return Err(
                                            "Shift_L missing from X11 keymap; refusing unshifted character"
                                                .to_string(),
                                        );
                                    };
                                    self.send_fake_key(conn, root, sk, true)?;
                                    let res = (|| {
                                        self.send_fake_key(conn, root, kc, true)?;
                                        self.send_fake_key(conn, root, kc, false)
                                    })();
                                    let _ = self.send_fake_key(conn, root, sk, false);
                                    res?;
                                } else {
                                    self.send_fake_key(conn, root, kc, true)?;
                                    self.send_fake_key(conn, root, kc, false)?;
                                }
                            }
                        }
                        PlannedEvent::KeyPress { combo } => {
                            if keymap.is_none() {
                                keymap = Some(KeymapCache::fetch(conn)?);
                            }
                            let km = keymap.as_ref().expect("fetched above");
                            let mut pressed: Vec<u8> = Vec::with_capacity(combo.modifiers.len());
                            let res = (|| -> Result<(), String> {
                                for m in &combo.modifiers {
                                    let sym = keys::keysym(m)
                                        .ok_or_else(|| format!("unmapped X11 modifier: {m}"))?;
                                    let (kc, _) = km.find(sym)?;
                                    self.send_fake_key(conn, root, kc, true)?;
                                    pressed.push(kc);
                                }
                                let sym = keys::keysym(&combo.key)
                                    .ok_or_else(|| format!("unmapped X11 key: {}", combo.key))?;
                                let (kc, _) = km.find(sym)?;
                                self.send_fake_key(conn, root, kc, true)?;
                                let _ = self.send_fake_key(conn, root, kc, false);
                                Ok(())
                            })();
                            for kc in pressed.into_iter().rev() {
                                let _ = self.send_fake_key(conn, root, kc, false);
                            }
                            res?;
                        }
                        PlannedEvent::KeyDown { key } => {
                            if keymap.is_none() {
                                keymap = Some(KeymapCache::fetch(conn)?);
                            }
                            let km = keymap.as_ref().expect("fetched above");
                            let sym = keys::keysym(key)
                                .ok_or_else(|| format!("unmapped X11 key: {key}"))?;
                            let (kc, _) = km.find(sym)?;
                            self.send_fake_key(conn, root, kc, true)?;
                        }
                        PlannedEvent::KeyUp { key } => {
                            if keymap.is_none() {
                                keymap = Some(KeymapCache::fetch(conn)?);
                            }
                            let km = keymap.as_ref().expect("fetched above");
                            let sym = keys::keysym(key)
                                .ok_or_else(|| format!("unmapped X11 key: {key}"))?;
                            let (kc, _) = km.find(sym)?;
                            self.send_fake_key(conn, root, kc, false)?;
                        }
                        PlannedEvent::ElementPress { n } => {
                            let ax = self
                                .ax
                                .as_ref()
                                .ok_or_else(|| "Linux AT-SPI2 backend unavailable")?;
                            ax.perform_press(*n)?;
                        }
                        PlannedEvent::ElementFocus { n } => {
                            let ax = self
                                .ax
                                .as_ref()
                                .ok_or_else(|| "Linux AT-SPI2 backend unavailable")?;
                            ax.perform_focus(*n)?;
                        }
                        PlannedEvent::ElementType { n, text, .. } => {
                            let ax = self
                                .ax
                                .as_ref()
                                .ok_or_else(|| "Linux AT-SPI2 backend unavailable")?;
                            ax.perform_type(*n, text.as_str())?;
                        }
                        PlannedEvent::OpenTarget { target } => open_target_xdg(target)?,
                        PlannedEvent::WaitMs { ms } => {
                            thread::sleep(Duration::from_millis((*ms).min(10_000)));
                        }
                        PlannedEvent::Noop => {}
                    }
                }
                Ok(ObservedVia::HidEvents)
            }),
        }
    }

    fn release_all(&self, held: &mut HeldState) {
        let evs = held.let_go_events();
        let _ = self.with_conn(|conn, root| {
            let km = KeymapCache::fetch(conn).ok();
            for ev in evs {
                match ev {
                    PlannedEvent::MouseUp { x, y, button } => {
                        let _ = self.send_fake_motion(conn, root, x, y);
                        let _ = self.send_fake_button(conn, root, x11_button(button), false);
                    }
                    PlannedEvent::KeyUp { key } => {
                        if let Some(ref map) = km
                            && let Some(sym) = keys::keysym(&key)
                            && let Ok((kc, _)) = map.find(sym)
                        {
                            let _ = self.send_fake_key(conn, root, kc, false);
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        });
    }

    fn read_clipboard_text(
        &self,
        ax: &dyn AccessibilityBackend,
        _max_bytes: usize,
    ) -> Result<Option<String>, String> {
        if ax.is_focused_secure()? {
            return Err("focused UI element is secure or sensitive".to_string());
        }
        Err("X11 clipboard selection readback is not enabled in R51".to_string())
    }
}

pub type LinuxTakeoverCallback = Arc<dyn Fn(InterruptAction) + Send + Sync>;

/// Discovers XTEST slave device IDs via `XIQueryDevice` so `XInput2TakeoverMonitor` ignores
/// ONLY synthetic XTest events while preserving real-time hardware `Esc ×2` and human takeover
/// even during continuous agent bursts.
fn query_xtest_device_ids(conn: &RustConnection) -> HashSet<u16> {
    let mut ids = HashSet::new();
    if let Ok(cookie) = conn.xinput_xi_query_device(xinput::Device::ALL)
        && let Ok(reply) = cookie.reply()
    {
        for dev in reply.infos {
            let name = String::from_utf8_lossy(&dev.name);
            if name.to_ascii_lowercase().contains("xtest") {
                ids.insert(dev.deviceid);
            }
        }
    }
    ids
}

/// Dedicated XInput2 raw-event listener detecting physical human takeover & double-Escape stop.
pub struct XInput2TakeoverMonitor {
    stop: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl XInput2TakeoverMonitor {
    pub fn start(
        arbiter: Arc<InputArbiter>,
        agent_busy: Arc<AtomicBool>,
        active: Arc<AtomicBool>,
        callback: LinuxTakeoverCallback,
    ) -> Result<Self, String> {
        let (conn, screen_num) = connect_x11()?;
        // Mandatory XInput2 version negotiation before XISelectEvents / XIQueryDevice.
        conn.xinput_xi_query_version(2, 2)
            .map_err(|e| format!("XInput2 XIQueryVersion send failed: {e}"))?
            .reply()
            .map_err(|e| format!("XInput2 XIQueryVersion failed: {e}"))?;

        let xtest_ids = query_xtest_device_ids(&conn);
        let root = root_screen(&conn, screen_num)?.root;
        let esc_kc = KeymapCache::fetch(&conn)?.find(X11_ESCAPE_KEYSYM)?.0;
        let mask =
            XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_MOTION;
        conn.xinput_xi_select_events(
            root,
            &[xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![mask] }],
        )
        .map_err(|e| format!("XInput2 XISelectEvents failed: {e}"))?
        .check()
        .map_err(|e| format!("XInput2 XISelectEvents error: {e}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let active_clone = active.clone();
        active.store(true, Ordering::SeqCst);

        let join = thread::Builder::new()
            .name("matedive-x11-xi2".to_string())
            .spawn(move || {
                while !stop_clone.load(Ordering::SeqCst) {
                    match conn.poll_for_event() {
                        Ok(Some(Event::XinputRawKeyPress(ev))) => {
                            if ev.flags.contains(KeyEventFlags::KEY_REPEAT) {
                                continue;
                            }
                            let tag = if xtest_ids.contains(&ev.sourceid) { EVENT_TAG } else { 0 };
                            let keycode = if ev.detail == u32::from(esc_kc) {
                                escape_keycode_for(Platform::Linux)
                            } else {
                                0
                            };
                            let busy = agent_busy.load(Ordering::SeqCst);
                            let action = arbiter.handle(
                                UserInputEvent::KeyDown { keycode, tag, at: Instant::now() },
                                busy,
                            );
                            if action != InterruptAction::Ignore {
                                callback(action);
                            }
                        }
                        Ok(Some(Event::XinputRawButtonPress(ev))) => {
                            let tag = if xtest_ids.contains(&ev.sourceid) { EVENT_TAG } else { 0 };
                            let mut busy = agent_busy.load(Ordering::SeqCst);
                            let pt = if busy && tag != EVENT_TAG && arbiter.type_while_working() {
                                let p = conn
                                    .query_pointer(root)
                                    .ok()
                                    .and_then(|c| c.reply().ok())
                                    .map(|ptr| (f64::from(ptr.root_x), f64::from(ptr.root_y)));
                                busy = agent_busy.load(Ordering::SeqCst);
                                p
                            } else {
                                None
                            };
                            let action = arbiter.handle_at(
                                UserInputEvent::MouseDown { tag, at: Instant::now() },
                                busy,
                                pt,
                            );
                            if action != InterruptAction::Ignore {
                                callback(action);
                            }
                        }
                        Ok(Some(Event::XinputRawMotion(ev))) => {
                            if xtest_ids.contains(&ev.sourceid) {
                                continue;
                            }
                            let busy = agent_busy.load(Ordering::SeqCst);
                            if !busy {
                                arbiter.reset_moves();
                                continue;
                            }
                            if let Ok(cookie) = conn.query_pointer(root)
                                && let Ok(ptr) = cookie.reply()
                            {
                                let busy = agent_busy.load(Ordering::SeqCst);
                                let action = arbiter.handle(
                                    UserInputEvent::MouseMove {
                                        x: f64::from(ptr.root_x),
                                        y: f64::from(ptr.root_y),
                                        tag: 0,
                                        at: Instant::now(),
                                    },
                                    busy,
                                );
                                if action != InterruptAction::Ignore {
                                    callback(action);
                                }
                            }
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => thread::sleep(Duration::from_millis(10)),
                        Err(_) => break,
                    }
                }
                active_clone.store(false, Ordering::SeqCst);
            })
            .map_err(|e| {
                active.store(false, Ordering::SeqCst);
                format!("failed to spawn XI2 thread: {e}")
            })?;

        Ok(Self { stop, active, join: Some(join) })
    }
}

impl Drop for XInput2TakeoverMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.active.store(false, Ordering::SeqCst);
    }
}

/// Parses `/proc/<pid>/stat` safely by splitting after the last `')'`.
/// Returns `None` for dead/zombie processes (`Z`, `X`, `x`) or malformed lines.
pub fn parse_proc_stat_starttime_ticks(stat: &str) -> Option<u64> {
    let close_paren = stat.rfind(')')?;
    let after = stat.get(close_paren + 1..)?.trim_start();
    let mut fields = after.split_whitespace();
    let state = fields.next()?;
    if matches!(state, "Z" | "X" | "x") {
        return None;
    }
    // Field 3 is `state` (index 0 in `after`); field 22 is `starttime` (index 19).
    let start_tok = fields.nth(18)?;
    start_tok.parse::<u64>().ok()
}

/// Extracts invariant Unix boot timestamp (`btime`, seconds since epoch) from `/proc/stat`.
pub fn parse_proc_stat_btime(proc_stat: &str) -> Option<i64> {
    for line in proc_stat.lines() {
        if let Some(rest) = line.strip_prefix("btime ") {
            return rest.trim().parse::<i64>().ok();
        }
    }
    None
}

/// Live Linux `ProcessProbe` reading `/proc/<pid>/stat` creation ticks anchored to
/// `/proc/stat`'s invariant integer `btime` (deterministic across repeated calls).
#[derive(Default)]
pub struct LiveLinuxProcessProbe;

impl ProcessProbe for LiveLinuxProcessProbe {
    fn start_time_us(&self, pid: u32) -> Option<i64> {
        if pid == 0 {
            return None;
        }
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let ticks = parse_proc_stat_starttime_ticks(&stat)?;
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if hz <= 0 {
            return None;
        }
        let sys_stat = std::fs::read_to_string("/proc/stat").ok()?;
        let btime_secs = parse_proc_stat_btime(&sys_stat)?;
        let boot_us = btime_secs.checked_mul(1_000_000)?;
        let offset_us = (u128::from(ticks) * 1_000_000u128) / (hz as u128);
        i64::try_from(offset_us).ok().map(|off| boot_us.saturating_add(off))
    }
}

/// Builds X11 `Backends` sharing `secure_rects` and `hook_active`.
pub fn x11_backends_shared(
    hook_active: Arc<AtomicBool>,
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
        capture: Box::new(LiveX11Capture::new(secure_rects)),
        ax: ax_box,
        input: Box::new(LiveX11Input::new(hook_active, ax_opt)),
        probe: Box::new(LiveLinuxProcessProbe),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_with_spaces_parens_btime_and_rejects_zombies() {
        let normal = "1234 (my (weird) app) S 1 1234 1234 0 -1 4194304 100 0 0 0 10 2 0 0 20 0 4 0 987654 1000";
        assert_eq!(parse_proc_stat_starttime_ticks(normal), Some(987654));
        let zombie =
            "1234 (dead app) Z 1 1234 1234 0 -1 4194304 100 0 0 0 10 2 0 0 20 0 4 0 987654 1000";
        assert_eq!(parse_proc_stat_starttime_ticks(zombie), None);
        let sys_stat = "cpu 1 2 3\nbtime 1700000000\nprocesses 42\n";
        assert_eq!(parse_proc_stat_btime(sys_stat), Some(1_700_000_000));
    }
}
