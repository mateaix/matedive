//! Live pure-Rust X11 backend (`x11rb`): persistent connection, cached atoms, HiDPI scale
//! detection, `MIT-SHM` zero-copy capture with `get_image` fallback, static-frame JPEG reuse,
//! virtual-desktop-aware vault masking, X11 target-window/workarea/focus helpers, validated
//! app launcher (`xdg-open` for URLs, binary/`gtk-launch` for apps), abortable `XTest` input,
//! `OnceLock`-cached `/proc/stat` `btime` probe, and `poll(2)`-driven XInput2 takeover monitor
//! with off-thread dispatch, scroll distinction, motion throttling, and disconnect fail-safe.

use crate::keys;
use crate::session::{
    LinuxOpenPlan, LinuxTargetWindow, X11WindowMeta, detect_env_scale, parse_xft_dpi,
    plan_linux_open_target, visible_x11_password_manager_rects_px,
};
use bytes::Bytes;
use dive_action::{
    AccessibilityBackend, Backends, HeldState, InputBackend, PlannedEvent, PlatformCapabilities,
    PointerObservation, PointerObserver, ProcessProbe,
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
use std::collections::{HashMap, HashSet};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcCommand, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as RandrExt;
use x11rb::protocol::shm::{self, ConnectionExt as ShmExt};
use x11rb::protocol::xinput::{self, ConnectionExt as XInputExt, KeyEventFlags, XIEventMask};
use x11rb::protocol::xproto::{
    AtomEnum, CLIENT_MESSAGE_EVENT, ClientMessageData, ClientMessageEvent,
    ConnectionExt as XProtoExt, EventMask, ImageFormat, ImageOrder, MapState, Screen, Window,
};
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;

const X11_ESCAPE_KEYSYM: u32 = 0xFF1B;
const ALL_DESKTOPS: u32 = 0xFFFF_FFFF;
const MAX_ENUM_TARGET_WINDOWS: usize = 40;
const MOTION_THROTTLE: Duration = Duration::from_millis(12);

/// Callback polled between typed characters so kill-switch / takeover stops typing immediately.
pub type AbortCheck = Arc<dyn Fn() -> bool + Send + Sync>;

fn connect_x11() -> Result<(RustConnection, usize), String> {
    x11rb::connect(None).map_err(|e| format!("X11 connect failed: {e}"))
}

fn root_screen(conn: &RustConnection, screen_num: usize) -> Result<&Screen, String> {
    conn.setup().roots.get(screen_num).ok_or_else(|| "X11 screen missing".to_string())
}

fn intern_atom(conn: &RustConnection, name: &str) -> Option<u32> {
    conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom)
}

#[derive(Clone, Copy)]
struct X11Atoms {
    client_list_stacking: Option<u32>,
    wm_state: Option<u32>,
    wm_state_hidden: Option<u32>,
    net_wm_name: Option<u32>,
    wm_pid: Option<u32>,
    wm_window_opacity: Option<u32>,
    workarea: Option<u32>,
    active_window: Option<u32>,
    wm_desktop: Option<u32>,
    current_desktop: Option<u32>,
    wm_window_type: Option<u32>,
    wm_window_type_dock: Option<u32>,
    wm_window_type_desktop: Option<u32>,
    wm_strut_partial: Option<u32>,
}

impl X11Atoms {
    fn intern_all(conn: &RustConnection) -> Self {
        Self {
            client_list_stacking: intern_atom(conn, "_NET_CLIENT_LIST_STACKING"),
            wm_state: intern_atom(conn, "_NET_WM_STATE"),
            wm_state_hidden: intern_atom(conn, "_NET_WM_STATE_HIDDEN"),
            net_wm_name: intern_atom(conn, "_NET_WM_NAME"),
            wm_pid: intern_atom(conn, "_NET_WM_PID"),
            wm_window_opacity: intern_atom(conn, "_NET_WM_WINDOW_OPACITY"),
            workarea: intern_atom(conn, "_NET_WORKAREA"),
            active_window: intern_atom(conn, "_NET_ACTIVE_WINDOW"),
            wm_desktop: intern_atom(conn, "_NET_WM_DESKTOP"),
            current_desktop: intern_atom(conn, "_NET_CURRENT_DESKTOP"),
            wm_window_type: intern_atom(conn, "_NET_WM_WINDOW_TYPE"),
            wm_window_type_dock: intern_atom(conn, "_NET_WM_WINDOW_TYPE_DOCK"),
            wm_window_type_desktop: intern_atom(conn, "_NET_WM_WINDOW_TYPE_DESKTOP"),
            wm_strut_partial: intern_atom(conn, "_NET_WM_STRUT_PARTIAL"),
        }
    }
}

fn read_x11_string_prop(conn: &RustConnection, win: Window, atom: u32) -> Option<String> {
    let reply = conn.get_property(false, win, atom, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
    if reply.value.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&reply.value).trim_end_matches('\0').to_string())
}

fn detect_x11_scale(conn: &RustConnection, root: Window) -> f64 {
    let rm_atom: u32 = AtomEnum::RESOURCE_MANAGER.into();
    let xft_dpi = conn
        .get_property(false, root, rm_atom, AtomEnum::STRING, 0, 16_384)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| String::from_utf8(r.value).ok())
        .and_then(|s| parse_xft_dpi(&s));
    let gdk = std::env::var("GDK_SCALE").ok();
    let qt = std::env::var("QT_SCALE_FACTOR").ok();
    detect_env_scale(gdk.as_deref(), qt.as_deref(), xft_dpi)
}

/// Enumerates monitors via RandR with HiDPI scale detection (falling back to root screen on Xvfb).
pub fn enumerate_x11_displays(
    conn: &RustConnection,
    screen_num: usize,
) -> Result<Vec<DisplayGeometry>, String> {
    let screen = root_screen(conn, screen_num)?;
    let root = screen.root;
    let scale = detect_x11_scale(conn, root);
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
                    scale,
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
            scale,
            origin: Point::new(0.0, 0.0),
        });
    }
    displays.sort_by(|a, b| {
        let ap = a.origin.x == 0.0 && a.origin.y == 0.0;
        let bp = b.origin.x == 0.0 && b.origin.y == 0.0;
        bp.cmp(&ap).then_with(|| a.id.cmp(&b.id))
    });
    Ok(displays)
}

fn read_proc_comm_cached(pid: u32, cache: &mut HashMap<u32, String>) -> String {
    if let Some(cached) = cache.get(&pid) {
        return cached.clone();
    }
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    cache.insert(pid, name.clone());
    name
}

fn current_virtual_desktop(conn: &RustConnection, root: Window, atoms: &X11Atoms) -> Option<u32> {
    let cd = atoms.current_desktop?;
    conn.get_property(false, root, cd, AtomEnum::CARDINAL, 0, 1)
        .ok()?
        .reply()
        .ok()?
        .value32()
        .and_then(|mut it| it.next())
}

fn window_on_other_desktop(
    conn: &RustConnection,
    win: Window,
    atoms: &X11Atoms,
    current: Option<u32>,
) -> bool {
    let (Some(curr), Some(desk_atom)) = (current, atoms.wm_desktop) else {
        return false;
    };
    let Some(desk) = conn
        .get_property(false, win, desk_atom, AtomEnum::CARDINAL, 0, 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().and_then(|mut it| it.next()))
    else {
        return false;
    };
    desk != ALL_DESKTOPS && desk != curr
}

fn window_is_dock_or_desktop(conn: &RustConnection, win: Window, atoms: &X11Atoms) -> bool {
    let Some(wt) = atoms.wm_window_type else {
        return false;
    };
    conn.get_property(false, win, wt, AtomEnum::ATOM, 0, 16)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| {
            r.value32().map(|mut it| {
                it.any(|a| {
                    Some(a) == atoms.wm_window_type_dock || Some(a) == atoms.wm_window_type_desktop
                })
            })
        })
        .unwrap_or(false)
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
            dst[0] = src[3];
            dst[1] = src[2];
            dst[2] = src[1];
            dst[3] = 255;
        }
        Ok(out)
    }
}

fn enumerate_x11_password_manager_rects_px(
    conn: &RustConnection,
    root: Window,
    atoms: &X11Atoms,
) -> Vec<Rect> {
    let own_pid = std::process::id();
    let current_desk = current_virtual_desktop(conn, root, atoms);
    let stacking_wins: Vec<Window> = atoms
        .client_list_stacking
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

    let wm_class_atom: u32 = AtomEnum::WM_CLASS.into();
    let wm_name_atom: u32 = AtomEnum::WM_NAME.into();
    let mut pid_comm_cache: HashMap<u32, String> = HashMap::new();
    let mut metas = Vec::with_capacity(windows.len());

    for win in windows {
        let Some(attrs) = conn.get_window_attributes(win).ok().and_then(|c| c.reply().ok()) else {
            continue;
        };
        if attrs.map_state != MapState::VIEWABLE {
            continue;
        }
        if !attrs.override_redirect && window_on_other_desktop(conn, win, atoms, current_desk) {
            continue;
        }
        let hidden = match (atoms.wm_state, atoms.wm_state_hidden) {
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
        let mut read_win_meta =
            |target: Window, names_out: &mut Vec<String>, pid_out: &mut Option<u32>| {
                if let Some(cls) = read_x11_string_prop(conn, target, wm_class_atom) {
                    for part in cls.split('\0').filter(|s| !s.is_empty()) {
                        names_out.push(part.to_string());
                    }
                }
                if let Some(pa) = atoms.wm_pid
                    && let Some(pid) = conn
                        .get_property(false, target, pa, AtomEnum::CARDINAL, 0, 1)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .and_then(|r| r.value32().and_then(|mut it| it.next()))
                {
                    *pid_out = Some(pid);
                    let comm = read_proc_comm_cached(pid, &mut pid_comm_cache);
                    if !comm.is_empty() {
                        names_out.push(comm);
                    }
                }
            };
        read_win_meta(win, &mut names, &mut pid_opt);
        let mut title = atoms
            .net_wm_name
            .and_then(|a| read_x11_string_prop(conn, win, a))
            .or_else(|| read_x11_string_prop(conn, win, wm_name_atom))
            .unwrap_or_default();
        if names.is_empty()
            && title.is_empty()
            && let Some(sub) = conn.query_tree(win).ok().and_then(|c| c.reply().ok())
        {
            for child in sub.children {
                read_win_meta(child, &mut names, &mut pid_opt);
                if title.is_empty() {
                    title = atoms
                        .net_wm_name
                        .and_then(|a| read_x11_string_prop(conn, child, a))
                        .or_else(|| read_x11_string_prop(conn, child, wm_name_atom))
                        .unwrap_or_default();
                }
            }
        }
        let opaque = pid_opt != Some(own_pid)
            && !attrs.override_redirect
            && geom.depth != 32
            && atoms
                .wm_window_opacity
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

struct ShmBuffer {
    seg: shm::Seg,
    ptr: *mut u8,
    byte_len: usize,
    width: u16,
    height: u16,
}

// SAFETY: `ShmBuffer` is held exclusively behind `CaptureInner`'s `Mutex`.
unsafe impl Send for ShmBuffer {}

fn depth_is_32bpp(conn: &RustConnection, depth: u8) -> bool {
    conn.setup().pixmap_formats.iter().any(|f| f.depth == depth && f.bits_per_pixel == 32)
}

impl ShmBuffer {
    fn create(conn: &RustConnection, width: u16, height: u16) -> Result<Self, String> {
        let byte_len = usize::from(width)
            .checked_mul(usize::from(height))
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "SHM buffer size overflow".to_string())?;
        if byte_len == 0 {
            return Err("SHM buffer must be non-empty".to_string());
        }
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, byte_len, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            return Err("shmget failed".to_string());
        }
        let ptr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        if ptr == usize::MAX as *mut libc::c_void || ptr.is_null() {
            unsafe {
                let _ = libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            return Err("shmat failed".to_string());
        }
        let seg = match conn.generate_id() {
            Ok(s) => s,
            Err(e) => {
                unsafe {
                    let _ = libc::shmdt(ptr);
                    let _ = libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
                }
                return Err(format!("X11 generate_id failed: {e}"));
            }
        };
        if let Err(e) = conn
            .shm_attach(seg, shmid as u32, false)
            .map_err(|e| e.to_string())
            .and_then(|c| c.check().map_err(|e| e.to_string()))
        {
            unsafe {
                let _ = libc::shmdt(ptr);
                let _ = libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            return Err(format!("X11 shm_attach failed: {e}"));
        }
        // Mark segment for automatic kernel removal after shm_attach succeeds so hardened
        // kernels never reject attach with EIDRM while still guaranteeing cleanup on exit.
        unsafe {
            let _ = libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
        }
        Ok(Self { seg, ptr: ptr.cast(), byte_len, width, height })
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                let _ = libc::shmdt(self.ptr.cast());
            }
        }
    }
}

struct X11CaptureSession {
    conn: RustConnection,
    screen_num: usize,
    root: Window,
    atoms: X11Atoms,
    shm_supported: bool,
    shm_fail_streak: u8,
    shm: Option<ShmBuffer>,
}

impl X11CaptureSession {
    fn connect() -> Result<Self, String> {
        let (conn, screen_num) = connect_x11()?;
        let screen = root_screen(&conn, screen_num)?;
        let root = screen.root;
        let root_depth = screen.root_depth;
        let atoms = X11Atoms::intern_all(&conn);
        let shm_supported = (root_depth == 24 || root_depth == 32)
            && depth_is_32bpp(&conn, root_depth)
            && conn.shm_query_version().ok().and_then(|c| c.reply().ok()).is_some();
        Ok(Self { conn, screen_num, root, atoms, shm_supported, shm_fail_streak: 0, shm: None })
    }

    fn detach_shm(&mut self) {
        if let Some(buf) = self.shm.take() {
            let _ = self.conn.shm_detach(buf.seg);
            let _ = self.conn.flush();
        }
    }
}

impl Drop for X11CaptureSession {
    fn drop(&mut self) {
        self.detach_shm();
    }
}

type CachedFrameJpeg = (u32, i16, i16, u16, u16, u64, Bytes);

struct CaptureInner {
    seq: u64,
    gate: ChangeGate,
    session: Option<X11CaptureSession>,
    last_jpeg: Option<CachedFrameJpeg>,
    last_masks: Vec<Rect>,
}

/// Live pure-Rust X11 capture backend with persistent connection, cached atoms,
/// `MIT-SHM` zero-copy capture (`get_image` fallback), and static-frame JPEG reuse.
pub struct LiveX11Capture {
    inner: Mutex<CaptureInner>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl LiveX11Capture {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        Self {
            inner: Mutex::new(CaptureInner {
                seq: 0,
                gate: ChangeGate::default(),
                session: None,
                last_jpeg: None,
                last_masks: Vec::new(),
            }),
            secure_rects,
        }
    }
}

impl CaptureBackend for LiveX11Capture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        let mut st = self.inner.lock();
        if st.session.is_none() {
            st.session = X11CaptureSession::connect().ok();
        }
        let Some(sess) = st.session.as_ref() else {
            return Vec::new();
        };
        match enumerate_x11_displays(&sess.conn, sess.screen_num) {
            Ok(d) => d,
            Err(_) => {
                st.session = None;
                Vec::new()
            }
        }
    }

    fn grab(&self, scope: CaptureScope) -> Result<Frame, String> {
        if matches!(scope, CaptureScope::Private(_)) {
            return Err("X11 private window-scoped capture is not implemented yet; failing closed"
                .to_string());
        }
        let mut st = self.inner.lock();
        if st.session.is_none() {
            st.session = Some(X11CaptureSession::connect()?);
        }
        let sess = st.session.as_mut().expect("session initialized");
        let primary = match enumerate_x11_displays(&sess.conn, sess.screen_num) {
            Ok(list) => {
                list.into_iter().next().ok_or_else(|| "no X11 display available".to_string())?
            }
            Err(e) => {
                st.session = None;
                return Err(e);
            }
        };
        let gx = primary.origin.x.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let gy = primary.origin.y.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let width = primary.width_pt.round().clamp(1.0, f64::from(u16::MAX)) as u16;
        let height = primary.height_pt.round().clamp(1.0, f64::from(u16::MAX)) as u16;
        let w = usize::from(width);
        let h = usize::from(height);
        let needed = w
            .checked_mul(h)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "X11 frame dimensions overflow".to_string())?;
        let byte_order = sess.conn.setup().image_byte_order;

        let vaults_before =
            enumerate_x11_password_manager_rects_px(&sess.conn, sess.root, &sess.atoms);

        let mut owned_bgra: Option<Vec<u8>> = None;
        let mut used_shm = false;
        if sess.shm_supported {
            let needs_alloc = !matches!(
                sess.shm.as_ref(),
                Some(b) if b.width == width && b.height == height && b.byte_len == needed
            );
            if needs_alloc {
                sess.detach_shm();
                match ShmBuffer::create(&sess.conn, width, height) {
                    Ok(buf) => sess.shm = Some(buf),
                    Err(_) => {
                        sess.shm_fail_streak = sess.shm_fail_streak.saturating_add(1);
                        if sess.shm_fail_streak >= 3 {
                            sess.shm_supported = false;
                        }
                    }
                }
            }
            if let Some(buf) = sess.shm.as_ref() {
                match sess
                    .conn
                    .shm_get_image(
                        sess.root,
                        gx,
                        gy,
                        width,
                        height,
                        !0u32,
                        ImageFormat::Z_PIXMAP.into(),
                        buf.seg,
                        0,
                    )
                    .map_err(|e| e.to_string())
                    .and_then(|c| c.reply().map_err(|e| e.to_string()))
                {
                    Ok(reply)
                        if (reply.depth == 24 || reply.depth == 32)
                            && depth_is_32bpp(&sess.conn, reply.depth) =>
                    {
                        sess.shm_fail_streak = 0;
                        used_shm = true;
                    }
                    Ok(reply) if reply.depth == 24 || reply.depth == 32 => {
                        // Packed non-32bpp server format; permanently fall back to get_image.
                        sess.detach_shm();
                        sess.shm_supported = false;
                    }
                    Ok(reply) => {
                        return Err(format!(
                            "unsupported X11 SHM color depth: {} (expected 24 or 32)",
                            reply.depth
                        ));
                    }
                    Err(_) => {
                        sess.detach_shm();
                        sess.shm_fail_streak = sess.shm_fail_streak.saturating_add(1);
                        if sess.shm_fail_streak >= 3 {
                            sess.shm_supported = false;
                        }
                    }
                }
            }
        }

        if !used_shm {
            let img_res = sess
                .conn
                .get_image(ImageFormat::Z_PIXMAP, sess.root, gx, gy, width, height, !0u32)
                .map_err(|e| format!("X11 GetImage send failed: {e}"))
                .and_then(|c| c.reply().map_err(|e| format!("X11 GetImage reply failed: {e}")));
            let img = match img_res {
                Ok(i) => i,
                Err(msg) => {
                    st.session = None;
                    return Err(msg);
                }
            };
            if img.depth != 24 && img.depth != 32 {
                return Err(format!(
                    "unsupported X11 color depth: {} (expected 24 or 32)",
                    img.depth
                ));
            }
            if byte_order == ImageOrder::LSB_FIRST
                && depth_is_32bpp(&sess.conn, img.depth)
                && img.data.len() >= needed
            {
                let mut buf = img.data;
                buf.truncate(needed);
                for px in buf.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                owned_bgra = Some(buf);
            } else {
                owned_bgra = Some(normalize_ximage_to_bgra(&img.data, w, h, byte_order)?);
            }
        }

        let vaults_after =
            enumerate_x11_password_manager_rects_px(&sess.conn, sess.root, &sess.atoms);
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

        let mut converted_msb: Vec<u8>;
        let bgra: &mut [u8] = if used_shm {
            let buf = sess.shm.as_mut().expect("shm buffer present");
            let raw = unsafe { std::slice::from_raw_parts_mut(buf.ptr, buf.byte_len) };
            if byte_order == ImageOrder::LSB_FIRST {
                for px in raw.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                raw
            } else {
                converted_msb = normalize_ximage_to_bgra(raw, w, h, byte_order)?;
                &mut converted_msb
            }
        } else {
            owned_bgra.as_mut().expect("owned_bgra initialized")
        };

        if !masks.is_empty() {
            mask_rects_bgra(bgra, u32::from(width), u32::from(height), &masks);
        }
        let changed_rect = st.gate.check_bgra(bgra, u32::from(width), u32::from(height));
        st.seq = st.seq.saturating_add(1);
        let seq = st.seq;
        let cache_key = (primary.id, gx, gy, width, height, primary.scale.to_bits());
        let jpeg = if changed_rect.is_none()
            && masks == st.last_masks
            && let Some((cid, cgx, cgy, cw, ch, cscale, ref cached)) = st.last_jpeg
            && (cid, cgx, cgy, cw, ch, cscale) == cache_key
        {
            cached.clone()
        } else {
            let encoded = encode_bgra_jpeg(bgra, width, height, 75)?;
            st.last_jpeg = Some((
                cache_key.0,
                cache_key.1,
                cache_key.2,
                cache_key.3,
                cache_key.4,
                cache_key.5,
                encoded.clone(),
            ));
            st.last_masks = masks;
            encoded
        };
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
        let mut st = self.inner.lock();
        st.gate = ChangeGate::default();
        st.last_jpeg = None;
        st.last_masks.clear();
    }
}

struct HelperConn {
    conn: RustConnection,
    screen_num: usize,
    root: Window,
    atoms: X11Atoms,
}

fn with_helper_conn<T>(f: impl FnOnce(&HelperConn) -> Result<Option<T>, ()>) -> Option<T> {
    static HELPER: OnceLock<Mutex<Option<HelperConn>>> = OnceLock::new();
    let slot = HELPER.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock();
    if guard.is_none() {
        let (conn, screen_num) = connect_x11().ok()?;
        let root = root_screen(&conn, screen_num).ok()?.root;
        let atoms = X11Atoms::intern_all(&conn);
        *guard = Some(HelperConn { conn, screen_num, root, atoms });
    }
    match f(guard.as_ref().expect("initialized")) {
        Ok(val) => val,
        Err(()) => {
            *guard = None;
            None
        }
    }
}

/// Enumerates live X11 displays using a cached helper connection.
pub fn enumerate_x11_displays_live() -> Result<Vec<DisplayGeometry>, String> {
    with_helper_conn(|h| enumerate_x11_displays(&h.conn, h.screen_num).map(Some).map_err(|_| ()))
        .ok_or_else(|| "X11 display enumeration unavailable".to_string())
}

/// Returns the live X11 root-pixel pointer position using its own dedicated socket so
/// overlay hit-testing never contends on the `HELPER` mutex used by window enumeration.
pub fn current_x11_cursor_pos_px() -> Option<Point> {
    static CURSOR_CONN: OnceLock<Mutex<Option<(RustConnection, Window)>>> = OnceLock::new();
    let slot = CURSOR_CONN.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock();
    if guard.is_none() {
        let (conn, screen_num) = connect_x11().ok()?;
        let root = root_screen(&conn, screen_num).ok()?.root;
        *guard = Some((conn, root));
    }
    let (conn, root) = guard.as_ref().expect("initialized");
    let res = conn.query_pointer(*root).ok().and_then(|c| c.reply().ok());
    if let Some(reply) = res {
        Some(Point::new(f64::from(reply.root_x), f64::from(reply.root_y)))
    } else {
        *guard = None;
        None
    }
}

/// Returns the active virtual desktop's X11 `_NET_WORKAREA` rectangle in physical pixels
/// together with effective scale.
pub fn primary_x11_work_area_px() -> Option<(Rect, f64)> {
    with_helper_conn(|h| {
        let Some(wa) = h.atoms.workarea else {
            return Ok(None);
        };
        let desktop_idx = h
            .atoms
            .current_desktop
            .and_then(|cd| {
                h.conn.get_property(false, h.root, cd, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()
            })
            .and_then(|r| r.value32()?.next())
            .unwrap_or(0) as usize;
        let reply = h
            .conn
            .get_property(false, h.root, wa, AtomEnum::CARDINAL, 0, 256)
            .map_err(|_| ())?
            .reply()
            .map_err(|_| ())?;
        let Some(iter) = reply.value32() else {
            return Ok(None);
        };
        let all: Vec<u32> = iter.collect();
        let base = if desktop_idx.saturating_mul(4).saturating_add(4) <= all.len() {
            desktop_idx * 4
        } else {
            0
        };
        if all.len() < base + 4 || all[base + 2] == 0 || all[base + 3] == 0 {
            return Ok(None);
        }
        let scale = detect_x11_scale(&h.conn, h.root);
        Ok(Some((
            Rect::new(
                f64::from(all[base]),
                f64::from(all[base + 1]),
                f64::from(all[base + 2]),
                f64::from(all[base + 3]),
            ),
            scale,
        )))
    })
}

/// Queries `(top, right, bottom, left)` logical CSS-pixel safe-area insets for an X11
/// display. Uses per-monitor `_NET_WM_STRUT_PARTIAL` dock struts on multi-monitor setups
/// (avoiding global `_NET_WORKAREA` distortion across mixed-height monitors), falling back
/// to active-desktop `_NET_WORKAREA` only for single-monitor setups.
pub fn safe_insets_for_x11_display_css(display: &DisplayGeometry) -> Option<(f64, f64, f64, f64)> {
    let monitor_count = enumerate_x11_displays_live().map(|d| d.len()).unwrap_or(1);
    let strut_res = with_helper_conn(|h| {
        let (Some(list_atom), Some(type_atom), Some(dock_atom), Some(strut_atom)) = (
            h.atoms.client_list_stacking,
            h.atoms.wm_window_type,
            h.atoms.wm_window_type_dock,
            h.atoms.wm_strut_partial,
        ) else {
            return Ok(None);
        };
        let geom = h.conn.get_geometry(h.root).map_err(|_| ())?.reply().map_err(|_| ())?;
        let root_w = f64::from(geom.width);
        let root_h = f64::from(geom.height);
        let list_reply = h
            .conn
            .get_property(false, h.root, list_atom, AtomEnum::WINDOW, 0, 4096)
            .map_err(|_| ())?
            .reply()
            .map_err(|_| ())?;
        let Some(wins) = list_reply.value32() else {
            return Ok(None);
        };
        let mut struts = Vec::new();
        for w in wins.take(64) {
            let Ok(Ok(wt)) =
                h.conn.get_property(false, w, type_atom, AtomEnum::ATOM, 0, 16).map(|c| c.reply())
            else {
                continue;
            };
            let is_dock = wt.value32().is_some_and(|mut it| it.any(|a| a == dock_atom));
            if !is_dock {
                continue;
            }
            let Ok(Ok(sr)) = h
                .conn
                .get_property(false, w, strut_atom, AtomEnum::CARDINAL, 0, 12)
                .map(|c| c.reply())
            else {
                continue;
            };
            let Some(vals) = sr.value32().map(|it| it.take(12).collect::<Vec<_>>()) else {
                continue;
            };
            if vals.len() == 12 {
                let mut arr = [0u32; 12];
                arr.copy_from_slice(&vals);
                struts.push(arr);
            }
        }
        Ok(Some((root_w, root_h, struts)))
    });
    if let Some((root_w, root_h, struts)) = strut_res
        && !struts.is_empty()
    {
        return Some(crate::session::compute_x11_strut_insets_css(
            display, root_w, root_h, &struts,
        ));
    }
    if monitor_count > 1 {
        return None;
    }
    let (work, _) = primary_x11_work_area_px()?;
    Some(crate::session::compute_work_area_safe_insets_css(display, work))
}

/// Lists visible, non-hidden, non-dock/desktop foreign top-level X11 windows (capped at 40).
pub fn list_x11_onscreen_windows() -> Vec<LinuxTargetWindow> {
    let own_pid = std::process::id();
    with_helper_conn(|h| {
        let Some(list_atom) = h.atoms.client_list_stacking else {
            return Ok(None);
        };
        let reply = h
            .conn
            .get_property(false, h.root, list_atom, AtomEnum::WINDOW, 0, 4096)
            .map_err(|_| ())?
            .reply()
            .map_err(|_| ())?;
        let Some(iter) = reply.value32() else {
            return Ok(Some(Vec::new()));
        };
        let wins: Vec<Window> = iter.collect();
        let current_desk = current_virtual_desktop(&h.conn, h.root, &h.atoms);
        let wm_class_atom: u32 = AtomEnum::WM_CLASS.into();
        let wm_name_atom: u32 = AtomEnum::WM_NAME.into();
        let mut pid_comm_cache: HashMap<u32, String> = HashMap::new();
        let mut out = Vec::new();
        for win in wins.into_iter().rev() {
            if out.len() >= MAX_ENUM_TARGET_WINDOWS {
                break;
            }
            let Some(attrs) = h.conn.get_window_attributes(win).ok().and_then(|c| c.reply().ok())
            else {
                continue;
            };
            if attrs.map_state != MapState::VIEWABLE {
                continue;
            }
            if window_on_other_desktop(&h.conn, win, &h.atoms, current_desk)
                || window_is_dock_or_desktop(&h.conn, win, &h.atoms)
            {
                continue;
            }
            let hidden = match (h.atoms.wm_state, h.atoms.wm_state_hidden) {
                (Some(sa), Some(ha)) => h
                    .conn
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
            let pid = h
                .atoms
                .wm_pid
                .and_then(|pa| {
                    h.conn
                        .get_property(false, win, pa, AtomEnum::CARDINAL, 0, 1)
                        .ok()?
                        .reply()
                        .ok()?
                        .value32()
                        .and_then(|mut it| it.next())
                })
                .unwrap_or(0);
            if pid == own_pid {
                continue;
            }
            let Some(geom) = h.conn.get_geometry(win).ok().and_then(|c| c.reply().ok()) else {
                continue;
            };
            if geom.width <= 40 || geom.height <= 40 {
                continue;
            }
            let Some(origin) =
                h.conn.translate_coordinates(win, h.root, 0, 0).ok().and_then(|c| c.reply().ok())
            else {
                continue;
            };
            let title = h
                .atoms
                .net_wm_name
                .and_then(|a| read_x11_string_prop(&h.conn, win, a))
                .or_else(|| read_x11_string_prop(&h.conn, win, wm_name_atom))
                .unwrap_or_default();
            let owner_name = if pid != 0 {
                let c = read_proc_comm_cached(pid, &mut pid_comm_cache);
                if !c.is_empty() {
                    c
                } else {
                    read_x11_string_prop(&h.conn, win, wm_class_atom)
                        .and_then(|s| s.split('\0').next().map(str::to_string))
                        .unwrap_or_default()
                }
            } else {
                read_x11_string_prop(&h.conn, win, wm_class_atom)
                    .and_then(|s| s.split('\0').next().map(str::to_string))
                    .unwrap_or_default()
            };
            out.push(LinuxTargetWindow {
                window_id: win,
                pid,
                owner_name,
                title,
                bounds: Rect::new(
                    f64::from(origin.dst_x),
                    f64::from(origin.dst_y),
                    f64::from(geom.width),
                    f64::from(geom.height),
                ),
                layer: 0,
            });
        }
        Ok(Some(out))
    })
    .unwrap_or_default()
}

/// Requests the X11 window manager to activate the topmost eligible foreign window after hiding HUD.
pub fn yield_focus_to_foreign_x11_window(own_pid: u32) -> bool {
    let target = list_x11_onscreen_windows().into_iter().find(|w| w.pid != own_pid);
    let Some(win) = target else {
        return false;
    };
    with_helper_conn(|h| {
        let Some(active_atom) = h.atoms.active_window else {
            return Ok(Some(false));
        };
        let msg = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: win.window_id,
            type_: active_atom,
            data: ClientMessageData::from([1u32, 0, 0, 0, 0]),
        };
        h.conn
            .send_event(
                false,
                h.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                msg,
            )
            .map_err(|_| ())?;
        h.conn.flush().map_err(|_| ())?;
        Ok(Some(true))
    })
    .unwrap_or(false)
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

fn is_exec_file(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    use std::os::unix::fs::PermissionsExt;
    (meta.permissions().mode() & 0o111) != 0
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') || name.contains('\0') {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if is_exec_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn spawn_and_check_launch(mut cmd: ProcCommand, label: &str, check_ms: u64) -> Result<(), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("linux app launcher failed to start {label}: {e}"))?;
    let deadline = Instant::now() + Duration::from_millis(check_ms);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!("linux app launcher: {label} exited with status {status}"));
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Validates and launches a URL (`xdg-open`) or app (`PATH` binary / `gtk-launch`).
/// Never passes a plain app display name to `xdg-open` and checks immediate exit status.
pub(crate) fn open_target_linux(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    validate_open_target(trimmed).map_err(|e| format!("open target denied: {e}"))?;
    let folded: String = trimmed.nfkc().collect();
    validate_open_target(&folded).map_err(|e| format!("open target denied: {e}"))?;
    match plan_linux_open_target(&folded) {
        LinuxOpenPlan::XdgUrl(url) => {
            let mut cmd = ProcCommand::new("xdg-open");
            cmd.arg(url);
            spawn_and_check_launch(cmd, "xdg-open", 400)
        }
        LinuxOpenPlan::DesktopOrBin(candidates) => {
            let gtk_launch = find_in_path("gtk-launch");
            let mut last_err = None;
            for &cand in candidates {
                if let Some(bin) = find_in_path(cand) {
                    match spawn_and_check_launch(ProcCommand::new(bin), cand, 250) {
                        Ok(()) => return Ok(()),
                        Err(e) => last_err = Some(e),
                    }
                }
                if let Some(ref gl) = gtk_launch {
                    let mut cmd = ProcCommand::new(gl);
                    cmd.arg(cand);
                    match spawn_and_check_launch(cmd, cand, 250) {
                        Ok(()) => return Ok(()),
                        Err(e) => last_err = Some(e),
                    }
                }
            }
            Err(last_err.unwrap_or_else(|| {
                format!("linux app launcher could not find or start `{folded}`")
            }))
        }
        LinuxOpenPlan::RawApp(name) => {
            let mut last_err = None;
            if let Some(bin) = find_in_path(name) {
                match spawn_and_check_launch(ProcCommand::new(bin), name, 250) {
                    Ok(()) => return Ok(()),
                    Err(e) => last_err = Some(e),
                }
            }
            if let Some(gl) = find_in_path("gtk-launch") {
                let mut cmd = ProcCommand::new(gl);
                cmd.arg(name);
                match spawn_and_check_launch(cmd, name, 250) {
                    Ok(()) => return Ok(()),
                    Err(e) => last_err = Some(e),
                }
            }
            Err(last_err.unwrap_or_else(|| {
                format!("linux app launcher could not find or start `{folded}`")
            }))
        }
    }
}

/// Live pure-Rust X11 `InputBackend` using `XTest`.
pub struct LiveX11Input {
    conn: Mutex<Option<(RustConnection, usize)>>,
    hook_active: Arc<AtomicBool>,
    ax: Option<Arc<dyn AccessibilityBackend>>,
    should_abort: Option<AbortCheck>,
    pointer_observer: Option<PointerObserver>,
}

impl LiveX11Input {
    pub fn new(hook_active: Arc<AtomicBool>, ax: Option<Arc<dyn AccessibilityBackend>>) -> Self {
        Self::with_hooks(hook_active, ax, None, None)
    }

    pub fn with_abort(
        hook_active: Arc<AtomicBool>,
        ax: Option<Arc<dyn AccessibilityBackend>>,
        should_abort: Option<AbortCheck>,
    ) -> Self {
        Self::with_hooks(hook_active, ax, should_abort, None)
    }

    pub fn with_hooks(
        hook_active: Arc<AtomicBool>,
        ax: Option<Arc<dyn AccessibilityBackend>>,
        should_abort: Option<AbortCheck>,
        pointer_observer: Option<PointerObserver>,
    ) -> Self {
        Self { conn: Mutex::new(None), hook_active, ax, should_abort, pointer_observer }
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
            *guard = None;
        }
        res
    }

    fn queue_fake_key(
        &self,
        conn: &RustConnection,
        root: Window,
        keycode: u8,
        down: bool,
    ) -> Result<(), String> {
        let ev_type = if down { 2u8 } else { 3u8 };
        conn.xtest_fake_input(ev_type, keycode, 0, root, 0, 0, 0)
            .map(|_| ())
            .map_err(|e| format!("XTest key failed: {e}"))
    }

    fn send_fake_key(
        &self,
        conn: &RustConnection,
        root: Window,
        keycode: u8,
        down: bool,
    ) -> Result<(), String> {
        self.queue_fake_key(conn, root, keycode, down)?;
        conn.flush().map_err(|e| format!("X11 flush failed: {e}"))
    }

    fn send_fake_button(
        &self,
        conn: &RustConnection,
        root: Window,
        btn: u8,
        down: bool,
    ) -> Result<(), String> {
        let ev_type = if down { 4u8 } else { 5u8 };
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
        conn.xtest_fake_input(6u8, 0, 0, root, rx, ry, 0)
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
                    .ok_or("Linux AT-SPI2 backend unavailable for background mode")?;
                for ev in events {
                    match ev {
                        PlannedEvent::ElementPress { n } => ax.perform_press(*n)?,
                        PlannedEvent::ElementFocus { n } => ax.perform_focus(*n)?,
                        PlannedEvent::ElementType { n, text, .. } => {
                            ax.perform_type(*n, text.as_str())?
                        }
                        PlannedEvent::OpenTarget { target } => open_target_linux(target)?,
                        PlannedEvent::WaitMs { ms } => {
                            let mut rem = (*ms).min(10_000);
                            while rem > 0 {
                                if let Some(abort) = &self.should_abort
                                    && abort()
                                {
                                    return Err(
                                        "wait aborted (kill-switch or user takeover)".to_string()
                                    );
                                }
                                let chunk = rem.min(50);
                                thread::sleep(Duration::from_millis(chunk));
                                rem -= chunk;
                            }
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
                let mut pressed_btn: Option<(f64, f64, MouseButton)> = None;
                for ev in events {
                    match ev {
                        PlannedEvent::Move { x, y } => {
                            self.send_fake_motion(conn, root, *x, *y)?;
                            if let Some(obs) = &self.pointer_observer
                                && !obs(Point::new(*x, *y), PointerObservation::Move)
                            {
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string(),
                                );
                            }
                        }
                        PlannedEvent::MouseDown { x, y, button } => {
                            if self.should_abort.as_ref().is_some_and(|f| f()) {
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string(),
                                );
                            }
                            self.send_fake_motion(conn, root, *x, *y)?;
                            self.send_fake_button(conn, root, x11_button(*button), true)?;
                            pressed_btn = Some((*x, *y, *button));
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(Point::new(*x, *y), PointerObservation::ClickDown);
                            }
                        }
                        PlannedEvent::MouseDrag { x, y, button: _ } => {
                            if self.should_abort.as_ref().is_some_and(|f| f()) {
                                if let Some((ox, oy, btn)) = pressed_btn.take() {
                                    let _ = self.send_fake_motion(conn, root, ox, oy);
                                    let _ =
                                        self.send_fake_button(conn, root, x11_button(btn), false);
                                    if let Some(obs) = &self.pointer_observer {
                                        let _ = obs(Point::new(ox, oy), PointerObservation::Move);
                                    }
                                }
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string(),
                                );
                            }
                            self.send_fake_motion(conn, root, *x, *y)?;
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(Point::new(*x, *y), PointerObservation::Move);
                            }
                        }
                        PlannedEvent::MouseUp { x, y, button } => {
                            self.send_fake_motion(conn, root, *x, *y)?;
                            self.send_fake_button(conn, root, x11_button(*button), false)?;
                            pressed_btn = None;
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(Point::new(*x, *y), PointerObservation::Move);
                            }
                        }
                        PlannedEvent::Scroll { x, y, dx_lines, dy_lines } => {
                            if self.should_abort.as_ref().is_some_and(|f| f()) {
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string(),
                                );
                            }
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
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(
                                    Point::new(*x, *y),
                                    PointerObservation::Scroll {
                                        dx_lines: *dx_lines,
                                        dy_lines: *dy_lines,
                                    },
                                );
                            }
                        }
                        PlannedEvent::TypeChunk { text, .. } => {
                            if keymap.is_none() {
                                keymap = Some(KeymapCache::fetch(conn)?);
                            }
                            let km = keymap.as_ref().expect("fetched above");
                            let shift_kc = km.find(0xFFE1).ok().map(|(k, _)| k);
                            let initial_focus = conn
                                .get_input_focus()
                                .map_err(|e| format!("X11 GetInputFocus send failed: {e}"))?
                                .reply()
                                .map_err(|e| format!("X11 GetInputFocus reply failed: {e}"))?
                                .focus;
                            for (idx, ch) in text.as_str().chars().enumerate() {
                                if let Some(abort) = &self.should_abort
                                    && abort()
                                {
                                    return Err(
                                        "typing aborted (kill-switch or user takeover)".to_string()
                                    );
                                }
                                if idx > 0 {
                                    let live = conn
                                        .get_input_focus()
                                        .map_err(|e| {
                                            format!(
                                                "typing aborted: X11 GetInputFocus send failed: {e}"
                                            )
                                        })?
                                        .reply()
                                        .map_err(|e| {
                                            format!(
                                                "typing aborted: X11 GetInputFocus reply failed: {e}"
                                            )
                                        })?
                                        .focus;
                                    if live != initial_focus {
                                        return Err(
                                            "typing aborted: focused X11 window changed mid-input"
                                                .to_string(),
                                        );
                                    }
                                }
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
                                    self.queue_fake_key(conn, root, sk, true)?;
                                    let res = (|| {
                                        self.queue_fake_key(conn, root, kc, true)?;
                                        self.queue_fake_key(conn, root, kc, false)
                                    })();
                                    let _ = self.queue_fake_key(conn, root, sk, false);
                                    conn.flush().map_err(|e| format!("X11 flush failed: {e}"))?;
                                    res?;
                                } else {
                                    self.queue_fake_key(conn, root, kc, true)?;
                                    self.queue_fake_key(conn, root, kc, false)?;
                                    conn.flush().map_err(|e| format!("X11 flush failed: {e}"))?;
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
                            let ax = self.ax.as_ref().ok_or("Linux AT-SPI2 backend unavailable")?;
                            ax.perform_press(*n)?;
                        }
                        PlannedEvent::ElementFocus { n } => {
                            let ax = self.ax.as_ref().ok_or("Linux AT-SPI2 backend unavailable")?;
                            ax.perform_focus(*n)?;
                        }
                        PlannedEvent::ElementType { n, text, .. } => {
                            let ax = self.ax.as_ref().ok_or("Linux AT-SPI2 backend unavailable")?;
                            ax.perform_type(*n, text.as_str())?;
                        }
                        PlannedEvent::OpenTarget { target } => open_target_linux(target)?,
                        PlannedEvent::WaitMs { ms } => {
                            let mut rem = (*ms).min(10_000);
                            while rem > 0 {
                                if let Some(abort) = &self.should_abort
                                    && abort()
                                {
                                    return Err(
                                        "wait aborted (kill-switch or user takeover)".to_string()
                                    );
                                }
                                let chunk = rem.min(50);
                                thread::sleep(Duration::from_millis(chunk));
                                rem -= chunk;
                            }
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
        Err("X11 clipboard selection readback is not enabled yet".to_string())
    }
}

pub type LinuxTakeoverCallback = Arc<dyn Fn(InterruptAction) + Send + Sync>;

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

fn create_wakeup_pipe() -> Result<(i32, i32), String> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::FD_CLOEXEC) } != 0 {
        return Err("pipe2() failed for XInput2 wakeup".to_string());
    }
    Ok((fds[0], fds[1]))
}

/// Dedicated `poll(2)`-driven XInput2 raw-event listener with zero-wakeup idle wait,
/// off-thread callback dispatch, scroll/click distinction, motion throttling, hotplug/keymap
/// refresh, confirmation-approval hit-testing, and disconnect fail-safe `KillAll`.
pub struct XInput2TakeoverMonitor {
    stop: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    wake_wr: i32,
    xi2_join: Option<JoinHandle<()>>,
    dispatch_join: Option<JoinHandle<()>>,
}

impl XInput2TakeoverMonitor {
    pub fn start(
        arbiter: Arc<InputArbiter>,
        agent_busy: Arc<AtomicBool>,
        active: Arc<AtomicBool>,
        callback: LinuxTakeoverCallback,
    ) -> Result<Self, String> {
        let (conn, screen_num) = connect_x11()?;
        conn.xinput_xi_query_version(2, 2)
            .map_err(|e| format!("XInput2 XIQueryVersion send failed: {e}"))?
            .reply()
            .map_err(|e| format!("XInput2 XIQueryVersion failed: {e}"))?;

        let mut xtest_ids = query_xtest_device_ids(&conn);
        let root = root_screen(&conn, screen_num)?.root;
        let mut esc_kc = KeymapCache::fetch(&conn)?.find(X11_ESCAPE_KEYSYM)?.0;
        let raw_mask =
            XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_MOTION;
        // Per XInput2 spec, XI_HierarchyChanged may only be selected on XIAllDevices (`Device::ALL`);
        // selecting it on `Device::ALL_MASTER` unconditionally returns `BadValue`.
        conn.xinput_xi_select_events(
            root,
            &[
                xinput::EventMask {
                    deviceid: xinput::Device::ALL_MASTER.into(),
                    mask: vec![raw_mask],
                },
                xinput::EventMask {
                    deviceid: xinput::Device::ALL.into(),
                    mask: vec![XIEventMask::HIERARCHY],
                },
            ],
        )
        .map_err(|e| format!("XInput2 XISelectEvents failed: {e}"))?
        .check()
        .map_err(|e| format!("XInput2 XISelectEvents error: {e}"))?;
        let _ = conn.flush();

        let (wake_rd, wake_wr) = create_wakeup_pipe()?;
        let (dispatch_tx, dispatch_rx) = mpsc::channel::<InterruptAction>();
        let dispatch_join = match thread::Builder::new()
            .name("matedive-x11-xi2-dispatch".to_string())
            .spawn(move || {
                while let Ok(action) = dispatch_rx.recv() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        callback(action);
                    }));
                }
            }) {
            Ok(j) => j,
            Err(e) => {
                unsafe {
                    libc::close(wake_rd);
                    libc::close(wake_wr);
                }
                return Err(format!("failed to spawn XI2 dispatch thread: {e}"));
            }
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let active_clone = active.clone();
        active.store(true, Ordering::SeqCst);

        let xi2_join =
            match thread::Builder::new().name("matedive-x11-xi2".to_string()).spawn(move || {
                let x11_fd = conn.stream().as_raw_fd();
                let mut last_motion_query =
                    Instant::now().checked_sub(MOTION_THROTTLE).unwrap_or_else(Instant::now);
                'outer: while !stop_clone.load(Ordering::SeqCst) {
                    // Drain all buffered events before blocking in poll(2).
                    loop {
                        if stop_clone.load(Ordering::SeqCst) {
                            break 'outer;
                        }
                        match conn.poll_for_event() {
                            Ok(Some(Event::XinputHierarchy(_))) => {
                                xtest_ids = query_xtest_device_ids(&conn);
                            }
                            Ok(Some(Event::MappingNotify(_))) => {
                                if let Ok(km) = KeymapCache::fetch(&conn)
                                    && let Ok((kc, _)) = km.find(X11_ESCAPE_KEYSYM)
                                {
                                    esc_kc = kc;
                                }
                            }
                            Ok(Some(Event::XinputRawKeyPress(ev))) => {
                                if ev.flags.contains(KeyEventFlags::KEY_REPEAT) {
                                    continue;
                                }
                                let tag =
                                    if xtest_ids.contains(&ev.sourceid) { EVENT_TAG } else { 0 };
                                let is_esc = ev.detail == u32::from(esc_kc);
                                let busy = agent_busy.load(Ordering::Acquire);
                                if !busy && !is_esc {
                                    arbiter.reset_moves();
                                    continue;
                                }
                                let keycode =
                                    if is_esc { escape_keycode_for(Platform::Linux) } else { 0 };
                                let action = arbiter.handle(
                                    UserInputEvent::KeyDown { keycode, tag, at: Instant::now() },
                                    busy,
                                );
                                if action != InterruptAction::Ignore {
                                    let _ = dispatch_tx.send(action);
                                }
                            }
                            Ok(Some(Event::XinputRawButtonPress(ev))) => {
                                let tag =
                                    if xtest_ids.contains(&ev.sourceid) { EVENT_TAG } else { 0 };
                                let mut busy = agent_busy.load(Ordering::Acquire);
                                if !busy {
                                    arbiter.reset_moves();
                                    continue;
                                }
                                let need_pt = tag != EVENT_TAG
                                    && (arbiter.type_while_working()
                                        || arbiter.is_awaiting_approval());
                                let pt = if need_pt {
                                    let p = conn
                                        .query_pointer(root)
                                        .ok()
                                        .and_then(|c| c.reply().ok())
                                        .map(|ptr| (f64::from(ptr.root_x), f64::from(ptr.root_y)));
                                    busy = agent_busy.load(Ordering::Acquire);
                                    p
                                } else {
                                    None
                                };
                                let at = Instant::now();
                                let input_ev = if matches!(ev.detail, 4..=7) {
                                    UserInputEvent::Scroll { tag, at }
                                } else {
                                    UserInputEvent::MouseDown { tag, at }
                                };
                                let action = arbiter.handle_at(input_ev, busy, pt);
                                if action != InterruptAction::Ignore {
                                    let _ = dispatch_tx.send(action);
                                }
                            }
                            Ok(Some(Event::XinputRawMotion(ev))) => {
                                if xtest_ids.contains(&ev.sourceid) {
                                    continue;
                                }
                                let busy = agent_busy.load(Ordering::Acquire);
                                if !busy {
                                    arbiter.reset_moves();
                                    continue;
                                }
                                let now = Instant::now();
                                if now.saturating_duration_since(last_motion_query)
                                    < MOTION_THROTTLE
                                {
                                    continue;
                                }
                                last_motion_query = now;
                                if let Ok(cookie) = conn.query_pointer(root)
                                    && let Ok(ptr) = cookie.reply()
                                {
                                    let busy = agent_busy.load(Ordering::Acquire);
                                    let action = arbiter.handle(
                                        UserInputEvent::MouseMove {
                                            x: f64::from(ptr.root_x),
                                            y: f64::from(ptr.root_y),
                                            tag: 0,
                                            at: now,
                                        },
                                        busy,
                                    );
                                    if action != InterruptAction::Ignore {
                                        let _ = dispatch_tx.send(action);
                                    }
                                }
                            }
                            Ok(Some(_)) => {}
                            Ok(None) => break,
                            Err(_) => {
                                // Fail-safe: stop active run if X11 monitor disconnects.
                                active_clone.store(false, Ordering::SeqCst);
                                if agent_busy.load(Ordering::Acquire) {
                                    let _ = dispatch_tx.send(InterruptAction::KillAll);
                                }
                                break 'outer;
                            }
                        }
                    }

                    let mut pfds = [
                        libc::pollfd { fd: x11_fd, events: libc::POLLIN, revents: 0 },
                        libc::pollfd { fd: wake_rd, events: libc::POLLIN, revents: 0 },
                    ];
                    let rc = unsafe { libc::poll(pfds.as_mut_ptr(), 2, -1) };
                    if rc < 0 {
                        let err = std::io::Error::last_os_error();
                        if err.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        active_clone.store(false, Ordering::SeqCst);
                        if agent_busy.load(Ordering::Acquire) {
                            let _ = dispatch_tx.send(InterruptAction::KillAll);
                        }
                        break;
                    }
                    if (pfds[1].revents & libc::POLLIN) != 0 {
                        break;
                    }
                    if (pfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                        active_clone.store(false, Ordering::SeqCst);
                        if agent_busy.load(Ordering::Acquire) {
                            let _ = dispatch_tx.send(InterruptAction::KillAll);
                        }
                        break;
                    }
                }
                active_clone.store(false, Ordering::SeqCst);
                unsafe {
                    libc::close(wake_rd);
                }
            }) {
                Ok(j) => j,
                Err(e) => {
                    active.store(false, Ordering::SeqCst);
                    unsafe {
                        libc::close(wake_rd);
                        libc::close(wake_wr);
                    }
                    let _ = dispatch_join.join();
                    return Err(format!("failed to spawn XI2 thread: {e}"));
                }
            };

        Ok(Self {
            stop,
            active,
            wake_wr,
            xi2_join: Some(xi2_join),
            dispatch_join: Some(dispatch_join),
        })
    }
}

impl Drop for XInput2TakeoverMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let b = [1u8];
        unsafe {
            let _ = libc::write(self.wake_wr, b.as_ptr().cast(), 1);
        }
        if let Some(j) = self.xi2_join.take() {
            let _ = j.join();
        }
        unsafe {
            libc::close(self.wake_wr);
        }
        self.active.store(false, Ordering::SeqCst);
        if let Some(d) = self.dispatch_join.take() {
            let _ = d.join();
        }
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

fn cached_boot_info() -> Option<(i64, u128)> {
    static BOOT_INFO: OnceLock<Option<(i64, u128)>> = OnceLock::new();
    *BOOT_INFO.get_or_init(|| {
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if hz <= 0 {
            return None;
        }
        let sys_stat = std::fs::read_to_string("/proc/stat").ok()?;
        let btime_secs = parse_proc_stat_btime(&sys_stat)?;
        let boot_us = btime_secs.checked_mul(1_000_000)?;
        Some((boot_us, hz as u128))
    })
}

/// Live Linux `ProcessProbe` reading `/proc/<pid>/stat` creation ticks anchored to
/// a `OnceLock`-cached `/proc/stat` `btime` and `_SC_CLK_TCK`.
#[derive(Default)]
pub struct LiveLinuxProcessProbe;

impl ProcessProbe for LiveLinuxProcessProbe {
    fn start_time_us(&self, pid: u32) -> Option<i64> {
        if pid == 0 {
            return None;
        }
        let (boot_us, hz) = cached_boot_info()?;
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let ticks = parse_proc_stat_starttime_ticks(&stat)?;
        let offset_us = (u128::from(ticks) * 1_000_000u128) / hz;
        i64::try_from(offset_us).ok().map(|off| boot_us.saturating_add(off))
    }
}

/// Builds X11 `Backends` sharing `secure_rects` and `hook_active`.
pub fn x11_backends_shared(
    hook_active: Arc<AtomicBool>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
    ax_opt: Option<Arc<dyn AccessibilityBackend>>,
) -> Backends {
    x11_backends_with_abort(hook_active, secure_rects, ax_opt, None)
}

/// Builds X11 `Backends` with an optional abort predicate polled during typing.
pub fn x11_backends_with_abort(
    hook_active: Arc<AtomicBool>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
    ax_opt: Option<Arc<dyn AccessibilityBackend>>,
    should_abort: Option<AbortCheck>,
) -> Backends {
    x11_backends_with_hooks(hook_active, secure_rects, ax_opt, should_abort, None)
}

/// Builds X11 `Backends` with optional abort predicate and live `PointerObserver`.
pub fn x11_backends_with_hooks(
    hook_active: Arc<AtomicBool>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
    ax_opt: Option<Arc<dyn AccessibilityBackend>>,
    should_abort: Option<AbortCheck>,
    pointer_observer: Option<PointerObserver>,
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
        input: Box::new(LiveX11Input::with_hooks(
            hook_active,
            ax_opt,
            should_abort,
            pointer_observer,
        )),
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
