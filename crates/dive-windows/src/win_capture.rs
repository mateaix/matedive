//! Live Windows monitor/DPI enumeration, reusable RAII GDI DIB screen capture,
//! static-frame JPEG reuse, DWM cloaked filtering, overlay/window helpers, and
//! `WDA_EXCLUDEFROMCAPTURE` HUD exclusion.

use crate::capture::{
    WinTargetWindow, WinWindowMeta, plan_capture_budget, visible_password_manager_rects_px,
};
use crate::display;
use bytes::Bytes;
use dive_capture::{
    CaptureBackend, CaptureScope, ChangeGate, Frame, encode_bgra_jpeg, mask_rects_bgra,
};
use dive_protocol::{DisplayGeometry, Mapping, Point, Rect};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, ClientToScreen, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC,
    GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTONULL, MONITORINFOEXW, MonitorFromRect, MonitorFromWindow, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClientRect, GetCursorPos, GetWindowDisplayAffinity,
    GetWindowLongPtrW, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MONITORINFOF_PRIMARY, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};

const MAX_ENUM_TARGET_WINDOWS: usize = 40;

struct ScreenDc(HDC);

impl ScreenDc {
    fn acquire() -> Result<Self, String> {
        let hdc = unsafe { GetDC(null_mut()) };
        if hdc.is_null() {
            return Err("GetDC(NULL) failed".to_string());
        }
        Ok(Self(hdc))
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = ReleaseDC(null_mut(), self.0);
            }
        }
    }
}

struct MemDc(HDC);

impl MemDc {
    fn create(compat: HDC) -> Result<Self, String> {
        let hdc = unsafe { CreateCompatibleDC(compat) };
        if hdc.is_null() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        Ok(Self(hdc))
    }
}

impl Drop for MemDc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct DibSection {
    bmp: HBITMAP,
    old_obj: HGDIOBJ,
    mem_dc: MemDc,
    bits: *mut u8,
}

impl Drop for DibSection {
    fn drop(&mut self) {
        if !self.old_obj.is_null() && !self.mem_dc.0.is_null() {
            unsafe {
                let _ = SelectObject(self.mem_dc.0, self.old_obj);
            }
        }
        if !self.bmp.is_null() {
            unsafe {
                let _ = DeleteObject(self.bmp.cast());
            }
        }
    }
}

impl DibSection {
    fn create(compat: HDC, width: u32, height: u32) -> Result<Self, String> {
        let mem_dc = MemDc::create(compat)?;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut raw_bits: *mut core::ffi::c_void = null_mut();
        let bmp = unsafe {
            CreateDIBSection(mem_dc.0, &bmi, DIB_RGB_COLORS, &mut raw_bits, null_mut(), 0)
        };
        if bmp.is_null() {
            return Err("CreateDIBSection failed".to_string());
        }
        if raw_bits.is_null() {
            unsafe {
                let _ = DeleteObject(bmp.cast());
            }
            return Err("CreateDIBSection returned null pixel buffer".to_string());
        }
        let old_obj = unsafe { SelectObject(mem_dc.0, bmp.cast()) };
        if old_obj.is_null() || old_obj == (-1isize as HGDIOBJ) {
            unsafe {
                let _ = DeleteObject(bmp.cast());
            }
            return Err("SelectObject failed".to_string());
        }
        Ok(Self { bmp, old_obj, mem_dc, bits: raw_bits.cast() })
    }
}

struct ReusableDib {
    width: u32,
    height: u32,
    byte_len: usize,
    dib: DibSection,
}

// SAFETY: `ReusableDib` is held exclusively behind `CaptureState`'s `Mutex` and never
// shared concurrently across threads. Win32 GDI handles are process-global.
unsafe impl Send for ReusableDib {}

unsafe extern "system" fn collect_monitor_cb(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> i32 {
    if lparam == 0 {
        return 0;
    }
    let list = unsafe { &mut *(lparam as *mut Vec<HMONITOR>) };
    list.push(monitor);
    1
}

/// Enumerates all attached Windows monitors in physical virtual-desktop pixels with
/// true effective per-monitor DPI scaling in `scale`.
/// Fails closed if `EnumDisplayMonitors`, `GetMonitorInfoW`, or `GetDpiForMonitor` reports errors.
pub fn enumerate_monitors() -> Result<Vec<DisplayGeometry>, String> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect_monitor_cb),
            (&raw mut handles) as LPARAM,
        )
    };
    let mut info_failed = false;
    let mut dpi_failed = false;
    let mut displays = Vec::with_capacity(handles.len());

    for (idx, hmon) in handles.into_iter().enumerate() {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, (&raw mut info).cast()) } == 0 {
            info_failed = true;
            break;
        }
        let mut dpi_x = 0u32;
        let mut dpi_y = 0u32;
        let hr = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let Some(scale) = display::effective_dpi_scale(hr, dpi_x) else {
            dpi_failed = true;
            break;
        };
        let r = info.monitorInfo.rcMonitor;
        let px_w = r.right.abs_diff(r.left) as f64;
        let px_h = r.bottom.abs_diff(r.top) as f64;
        // Store physical virtual-desktop pixels so all Win32 APIs share one gap-free space.
        displays.push(DisplayGeometry {
            id: (idx + 1) as u32,
            width_pt: px_w,
            height_pt: px_h,
            scale,
            origin: Point::new(r.left as f64, r.top as f64),
        });
    }

    match display::classify_enumeration(ok != 0, info_failed, dpi_failed) {
        display::EnumerationOutcome::Completed => {
            if displays.is_empty() {
                return Err("no monitors returned by EnumDisplayMonitors".to_string());
            }
            display::sort_displays_primary_first(&mut displays);
            Ok(displays)
        }
        display::EnumerationOutcome::MonitorInfoUnreadable => {
            Err("GetMonitorInfoW failed while enumerating monitors".to_string())
        }
        display::EnumerationOutcome::DpiUnreadable => {
            Err("GetDpiForMonitor returned invalid effective DPI".to_string())
        }
        display::EnumerationOutcome::EnumerationFailed => {
            Err("EnumDisplayMonitors failed".to_string())
        }
    }
}

/// Returns the primary monitor's work area (`rcWork`, excluding taskbar on any edge)
/// in physical virtual-desktop pixels together with its effective DPI scale factor.
pub fn primary_monitor_work_area_px() -> Option<(Rect, f64)> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect_monitor_cb),
            (&raw mut handles) as LPARAM,
        )
    };
    if ok == 0 || handles.is_empty() {
        return None;
    }
    let mut fallback: Option<(Rect, f64)> = None;
    for hmon in handles {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, (&raw mut info).cast()) } == 0 {
            continue;
        }
        let mut dpi_x = 0u32;
        let mut dpi_y = 0u32;
        let hr = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let scale = display::effective_dpi_scale(hr, dpi_x).unwrap_or(1.0);
        let w = info.monitorInfo.rcWork;
        let work = Rect::new(
            w.left as f64,
            w.top as f64,
            w.right.saturating_sub(w.left).max(0) as f64,
            w.bottom.saturating_sub(w.top).max(0) as f64,
        );
        if (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0
            || (info.monitorInfo.rcMonitor.left == 0 && info.monitorInfo.rcMonitor.top == 0)
        {
            return Some((work, scale));
        }
        if fallback.is_none() {
            fallback = Some((work, scale));
        }
    }
    fallback
}

/// Queries `(top, right, bottom, left)` logical CSS-pixel safe-area insets for the given
/// physical-pixel Windows display using `MonitorFromRect` + `GetMonitorInfoW`.
pub fn safe_insets_for_display_css(display: &DisplayGeometry) -> Option<(f64, f64, f64, f64)> {
    if !display.origin.x.is_finite()
        || !display.origin.y.is_finite()
        || !display.width_pt.is_finite()
        || !display.height_pt.is_finite()
        || display.width_pt <= 0.0
        || display.height_pt <= 0.0
    {
        return None;
    }
    let rect = RECT {
        left: display.origin.x.round() as i32,
        top: display.origin.y.round() as i32,
        right: (display.origin.x + display.width_pt).round() as i32,
        bottom: (display.origin.y + display.height_pt).round() as i32,
    };
    let hmon = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) };
    if hmon.is_null() {
        return None;
    }
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(hmon, (&raw mut info).cast()) } == 0 {
        return None;
    }
    let w = info.monitorInfo.rcWork;
    let work = Rect::new(
        w.left as f64,
        w.top as f64,
        w.right.saturating_sub(w.left).max(0) as f64,
        w.bottom.saturating_sub(w.top).max(0) as f64,
    );
    Some(display::compute_work_area_safe_insets_css(display, work))
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

fn query_process_image_name(pid: u32, cache: &mut HashMap<u32, String>) -> String {
    if pid == 0 {
        return String::new();
    }
    if let Some(cached) = cache.get(&pid) {
        return cached.clone();
    }
    let name = {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            String::new()
        } else {
            let mut path_buf = [0u16; 512];
            let mut path_len = path_buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(handle, 0, path_buf.as_mut_ptr(), &mut path_len)
            };
            unsafe {
                let _ = CloseHandle(handle);
            }
            if ok != 0 {
                let full = String::from_utf16_lossy(&path_buf[..path_len as usize]);
                full.rsplit(['\\', '/']).next().unwrap_or("").to_string()
            } else {
                String::new()
            }
        }
    };
    cache.insert(pid, name.clone());
    name
}

fn read_window_title(hwnd: HWND) -> String {
    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    if title_len <= 0 {
        return String::new();
    }
    let capped = (title_len as usize).min(256);
    let mut buf = vec![0u16; capped.saturating_add(1)];
    let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..copied.max(0) as usize])
}

struct EnumMetaCtx {
    metas: Vec<WinWindowMeta>,
    pid_names: HashMap<u32, String>,
}

unsafe extern "system" fn collect_window_meta_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
    if lparam == 0 {
        return 0;
    }
    let ctx = unsafe { &mut *(lparam as *mut EnumMetaCtx) };
    if unsafe { IsWindowVisible(hwnd) } == 0
        || unsafe { IsIconic(hwnd) } != 0
        || is_window_cloaked(hwnd)
    {
        return 1;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
        return 1;
    }
    let w = rc.right.saturating_sub(rc.left);
    let h = rc.bottom.saturating_sub(rc.top);
    if w <= 0 || h <= 0 {
        return 1;
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    let see_through = (ex_style & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) != 0;
    let mut affinity = WDA_NONE;
    // Fail closed: if GetWindowDisplayAffinity fails (e.g. elevated window), treat as excluded
    // so it cannot falsely subtract from a vault window stacked behind it.
    let affinity_ok = unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) } != 0;
    let excluded_from_capture = !affinity_ok || affinity != WDA_NONE;

    let mut client_rc = RECT::default();
    let mut client_origin = POINT::default();
    let cover_bounds_px = if unsafe { GetClientRect(hwnd, &mut client_rc) } != 0
        && unsafe { ClientToScreen(hwnd, &mut client_origin) } != 0
        && client_rc.right > client_rc.left
        && client_rc.bottom > client_rc.top
    {
        Some(Rect::new(
            client_origin.x as f64,
            client_origin.y as f64,
            (client_rc.right - client_rc.left) as f64,
            (client_rc.bottom - client_rc.top) as f64,
        ))
    } else {
        None
    };

    let title = read_window_title(hwnd);
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    let process_name = query_process_image_name(pid, &mut ctx.pid_names);

    ctx.metas.push(WinWindowMeta {
        visible: true,
        iconic: false,
        cloaked: false,
        see_through,
        excluded_from_capture,
        process_name,
        title,
        bounds_px: Rect::new(rc.left as f64, rc.top as f64, w as f64, h as f64),
        cover_bounds_px,
    });
    1
}

/// Enumerates visible password-manager windows in physical desktop pixels (front-to-back).
pub fn enumerate_password_manager_rects_px() -> Vec<Rect> {
    let mut ctx = EnumMetaCtx { metas: Vec::new(), pid_names: HashMap::new() };
    let _ = unsafe { EnumWindows(Some(collect_window_meta_cb), (&raw mut ctx) as LPARAM) };
    visible_password_manager_rects_px(&ctx.metas)
}

struct EnumTargetCtx {
    own_pid: u32,
    windows: Vec<WinTargetWindow>,
    pid_names: HashMap<u32, String>,
}

unsafe extern "system" fn collect_target_windows_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
    if lparam == 0 {
        return 0;
    }
    let ctx = unsafe { &mut *(lparam as *mut EnumTargetCtx) };
    if ctx.windows.len() >= MAX_ENUM_TARGET_WINDOWS {
        return 0;
    }
    if unsafe { IsWindowVisible(hwnd) } == 0
        || unsafe { IsIconic(hwnd) } != 0
        || is_window_cloaked(hwnd)
    {
        return 1;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid == 0 || pid == ctx.own_pid {
        return 1;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
        return 1;
    }
    let w = rc.right.saturating_sub(rc.left);
    let h = rc.bottom.saturating_sub(rc.top);
    if w <= 40 || h <= 40 {
        return 1;
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    let title = read_window_title(hwnd);
    if (ex_style & WS_EX_TOOLWINDOW) != 0 && title.is_empty() {
        return 1;
    }
    let owner_name = query_process_image_name(pid, &mut ctx.pid_names);
    ctx.windows.push(WinTargetWindow {
        window_id: hwnd as usize as u32,
        pid,
        owner_name,
        title,
        bounds: Rect::new(rc.left as f64, rc.top as f64, w as f64, h as f64),
        layer: 0,
    });
    1
}

/// Lists visible, non-iconic, non-cloaked foreign top-level windows (capped at 40).
pub fn list_onscreen_windows() -> Vec<WinTargetWindow> {
    let mut ctx = EnumTargetCtx {
        own_pid: std::process::id(),
        windows: Vec::new(),
        pid_names: HashMap::new(),
    };
    let _ = unsafe { EnumWindows(Some(collect_target_windows_cb), (&raw mut ctx) as LPARAM) };
    ctx.windows
}

struct EnumYieldCtx {
    own_pid: u32,
    found: HWND,
}

unsafe extern "system" fn find_foreign_window_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
    if lparam == 0 {
        return 0;
    }
    let ctx = unsafe { &mut *(lparam as *mut EnumYieldCtx) };
    if unsafe { IsWindowVisible(hwnd) } == 0
        || unsafe { IsIconic(hwnd) } != 0
        || is_window_cloaked(hwnd)
    {
        return 1;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid == 0 || pid == ctx.own_pid {
        return 1;
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW) != 0 {
        return 1;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
        return 1;
    }
    let w = rc.right.saturating_sub(rc.left);
    let h = rc.bottom.saturating_sub(rc.top);
    if w <= 40 || h <= 40 {
        return 1;
    }
    ctx.found = hwnd;
    0
}

/// Returns focus to the topmost eligible foreign window in Z-order after hiding the HUD.
pub fn yield_focus_to_foreign_window(own_pid: u32) -> bool {
    let mut ctx = EnumYieldCtx { own_pid, found: null_mut() };
    let _ = unsafe { EnumWindows(Some(find_foreign_window_cb), (&raw mut ctx) as LPARAM) };
    if ctx.found.is_null() {
        return false;
    }
    unsafe { SetForegroundWindow(ctx.found) != 0 }
}

/// Returns the live physical-pixel OS cursor position via `GetCursorPos`.
pub fn current_cursor_pos_px() -> Option<Point> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    Some(Point::new(f64::from(pt.x), f64::from(pt.y)))
}

/// Marks an overlay HWND as non-activating and hidden from Alt+Tab (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`).
pub fn configure_overlay_hwnd(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd: HWND = hwnd_raw as HWND;
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = ex_style | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        ) != 0
    }
}

/// Shows or hides an overlay HWND without stealing foreground focus (`SW_SHOWNOACTIVATE` / `SW_HIDE`).
pub fn set_overlay_hwnd_visible(hwnd_raw: isize, visible: bool) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd: HWND = hwnd_raw as HWND;
    if unsafe { IsWindow(hwnd) } == 0 {
        return false;
    }
    let cmd = if visible { SW_SHOWNOACTIVATE } else { SW_HIDE };
    unsafe {
        let _ = ShowWindow(hwnd, cmd);
    }
    true
}

fn validate_capture_dims(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err("capture rectangle must be non-empty".to_string());
    }
    let byte_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "capture buffer dimensions overflow".to_string())?;
    if isize::try_from(byte_len).is_err() {
        return Err("capture buffer exceeds isize::MAX".to_string());
    }
    if width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err("capture dimensions exceed Win32 GDI limits".to_string());
    }
    Ok(byte_len)
}

/// Captures a physical-pixel virtual desktop rectangle into a tightly packed top-down BGRA buffer.
pub fn capture_rect_bgra(x: i32, y: i32, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let byte_len = validate_capture_dims(width, height)?;
    let screen = ScreenDc::acquire()?;
    let dib = DibSection::create(screen.0, width, height)?;

    let ok = unsafe {
        BitBlt(
            dib.mem_dc.0,
            0,
            0,
            width as i32,
            height as i32,
            screen.0,
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        )
    };
    if ok == 0 {
        return Err("BitBlt screen capture failed".to_string());
    }
    unsafe {
        let _ = GdiFlush();
    }
    let slice = unsafe { std::slice::from_raw_parts(dib.bits, byte_len) };
    Ok(slice.to_vec())
}

/// Returns the effective DPI scale factor (`dpi_x / 96.0`) for the monitor containing `hwnd_raw`.
/// Fails closed if `hwnd_raw == 0`, monitor lookup fails, or DPI is invalid.
pub fn window_dpi_scale(hwnd_raw: isize) -> Result<f64, String> {
    if hwnd_raw == 0 {
        return Err("null hwnd for monitor DPI lookup".to_string());
    }
    let hwnd: HWND = hwnd_raw as HWND;
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_null() {
        return Err("MonitorFromWindow returned null".to_string());
    }
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    let hr = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    display::effective_dpi_scale(hr, dpi_x)
        .ok_or_else(|| "GetDpiForMonitor returned invalid effective DPI for window".to_string())
}

/// Excludes a native Win32 HWND (e.g., Tauri HUD or overlay window) from screenshots via
/// `WDA_EXCLUDEFROMCAPTURE` and verifies the applied affinity readback.
pub fn exclude_hwnd_from_capture(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd: HWND = hwnd_raw as HWND;
    let mut actual = WDA_NONE;
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
            && GetWindowDisplayAffinity(hwnd, &mut actual) != 0
            && actual == WDA_EXCLUDEFROMCAPTURE
    }
}

struct CaptureState {
    seq: u64,
    gate: ChangeGate,
    reusable: Option<ReusableDib>,
    last_jpeg: Option<(u32, u32, Bytes)>,
    last_masks: Vec<Rect>,
}

/// Live Windows GDI screen capture backend with reusable DIB buffer, `ChangeGate`,
/// in-place secure-rect masking, static-frame JPEG reuse, and direct BGRA JPEG encoding.
pub struct LiveWindowsCapture {
    state: Mutex<CaptureState>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl Default for LiveWindowsCapture {
    fn default() -> Self {
        Self::new(Arc::new(Mutex::new(Vec::new())))
    }
}

impl LiveWindowsCapture {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        Self {
            state: Mutex::new(CaptureState {
                seq: 0,
                gate: ChangeGate::default(),
                reusable: None,
                last_jpeg: None,
                last_masks: Vec::new(),
            }),
            secure_rects,
        }
    }
}

impl CaptureBackend for LiveWindowsCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        enumerate_monitors().unwrap_or_default()
    }

    fn grab(&self, scope: CaptureScope) -> Result<Frame, String> {
        if matches!(scope, CaptureScope::Private(_)) {
            return Err(
                "windows private window-scoped capture is not implemented yet; failing closed"
                    .to_string(),
            );
        }
        // Reserve deadline routing using the cross-tested WGC/GDI budget planner.
        // Live D3D11/WGC frame pool lands on top of this GDI path once validated in Windows CI.
        let _route = plan_capture_budget(1_000, false);
        let displays = enumerate_monitors()?;
        let primary =
            displays.into_iter().next().ok_or_else(|| "no primary monitor".to_string())?;
        let px_x = primary.origin.x.round() as i32;
        let px_y = primary.origin.y.round() as i32;
        let px_w = primary.width_pt.round().max(1.0) as u32;
        let px_h = primary.height_pt.round().max(1.0) as u32;
        let byte_len = validate_capture_dims(px_w, px_h)?;
        let w16 = u16::try_from(px_w).map_err(|_| "monitor width exceeds JPEG u16 limit")?;
        let h16 = u16::try_from(px_h).map_err(|_| "monitor height exceeds JPEG u16 limit")?;

        let vaults_before = enumerate_password_manager_rects_px();
        let screen = ScreenDc::acquire()?;
        let mut s = self.state.lock();
        if !matches!(s.reusable.as_ref(), Some(r) if r.width == px_w && r.height == px_h && r.byte_len == byte_len)
        {
            let dib = DibSection::create(screen.0, px_w, px_h)?;
            s.reusable = Some(ReusableDib { width: px_w, height: px_h, byte_len, dib });
            s.last_jpeg = None;
            s.last_masks.clear();
        }
        let ok = {
            let r = s.reusable.as_ref().expect("reusable dib initialized");
            unsafe {
                BitBlt(
                    r.dib.mem_dc.0,
                    0,
                    0,
                    px_w as i32,
                    px_h as i32,
                    screen.0,
                    px_x,
                    px_y,
                    SRCCOPY | CAPTUREBLT,
                )
            }
        };
        if ok == 0 {
            return Err("BitBlt screen capture failed".to_string());
        }
        unsafe {
            let _ = GdiFlush();
        }
        drop(screen);
        let vaults_after = enumerate_password_manager_rects_px();

        let mapping = Mapping::new(primary.clone(), px_w, px_h);
        let mut masks: Vec<Rect> = self
            .secure_rects
            .lock()
            .iter()
            .map(|r| match &mapping {
                Some(m) => m.rect_to_shot(*r),
                None => Rect::new(r.x - primary.origin.x, r.y - primary.origin.y, r.w, r.h),
            })
            .collect();
        masks.extend(
            vaults_before
                .into_iter()
                .chain(vaults_after)
                .map(|r| Rect::new(r.x - f64::from(px_x), r.y - f64::from(px_y), r.w, r.h)),
        );

        let r = s.reusable.as_mut().expect("reusable dib initialized");
        let bgra = unsafe { std::slice::from_raw_parts_mut(r.dib.bits, r.byte_len) };
        if !masks.is_empty() {
            mask_rects_bgra(bgra, px_w, px_h, &masks);
        }

        s.seq = s.seq.saturating_add(1);
        let seq = s.seq;
        let changed_rect = s.gate.check_bgra(bgra, px_w, px_h);
        let jpeg = if changed_rect.is_none()
            && masks == s.last_masks
            && let Some((cw, ch, ref cached)) = s.last_jpeg
            && cw == px_w
            && ch == px_h
        {
            cached.clone()
        } else {
            let encoded = encode_bgra_jpeg(bgra, w16, h16, 75)?;
            s.last_jpeg = Some((px_w, px_h, encoded.clone()));
            s.last_masks = masks;
            encoded
        };

        Ok(Frame {
            seq,
            width: px_w,
            height: px_h,
            captured_at: Instant::now(),
            display: Some(primary),
            changed: changed_rect.is_some(),
            changed_rect,
            jpeg,
        })
    }

    fn reset_frame_guard(&self) {
        let mut s = self.state.lock();
        s.gate = ChangeGate::default();
        s.last_jpeg = None;
        s.last_masks.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_and_overflow_capture_rects_and_null_hwnd() {
        assert!(capture_rect_bgra(0, 0, 0, 100).is_err());
        assert!(capture_rect_bgra(0, 0, 100, 0).is_err());
        assert!(capture_rect_bgra(0, 0, u32::MAX, 2).is_err());
        assert!(!exclude_hwnd_from_capture(0));
        assert!(!configure_overlay_hwnd(0));
        assert!(!set_overlay_hwnd_visible(0, true));
    }

    #[test]
    fn private_scope_fails_closed() {
        let cap = LiveWindowsCapture::default();
        let scope = CaptureScope::Private(dive_capture::TargetBinding { pid: 1, start_time_us: 1 });
        assert!(cap.grab(scope).is_err());
    }
}
