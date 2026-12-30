use dive_protocol::{Point, Rect};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub window_id: u32,
    pub pid: u32,
    pub owner_name: String,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
}

/// Extended front-to-back window metadata used to compute password-manager blackout masks.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureWindowMeta {
    pub pid: u32,
    pub owner_name: String,
    pub bundle_id: Option<String>,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
    pub alpha: f64,
    pub sharing_state: i32,
}

/// Computes visible rectangles of password-manager and system credential windows from
/// front-to-back `CaptureWindowMeta` entries.
///
/// Any `layer >= 0` window matching a password manager or credential prompt is masked so
/// overlays such as SecurityAgent or 1Password Quick Access cannot leak secrets. Only
/// opaque, capture-shared, layer-0 foreign windows count as covering windows behind them.
pub fn password_manager_mask_rects_from_meta(
    windows: &[CaptureWindowMeta],
    own_pid: u32,
) -> Vec<Rect> {
    let layers: Vec<dive_capture::WindowLayer> = windows
        .iter()
        .map(|w| {
            let is_vault = w.layer >= 0
                && dive_capture::is_password_manager_window(
                    w.bundle_id.as_deref(),
                    Some(&w.owner_name),
                    Some(&w.title),
                );
            let opaque_cover =
                w.layer == 0 && w.alpha >= 1.0 && w.sharing_state != 0 && w.pid != own_pid;
            dive_capture::WindowLayer { bounds: w.bounds, is_vault, opaque_cover }
        })
        .collect();
    dive_capture::visible_vault_rects(&layers)
}

/// Returns the topmost layer-0 System Settings window bounds if currently on-screen.
pub fn system_settings_window_bounds(windows: &[WindowInfo]) -> Option<Rect> {
    windows
        .iter()
        .find(|w| {
            let owner = w.owner_name.to_ascii_lowercase();
            let is_settings = owner.contains("system settings")
                || owner.contains("system preferences")
                || owner.contains("ajustes del sistema")
                || owner.contains("preferencias del sistema")
                || w.owner_name.contains("系统设置")
                || w.owner_name.contains("系统偏好设置")
                || w.owner_name.contains("システム設定")
                || w.owner_name.contains("システム環境設定")
                || w.owner_name.contains("시스템 설정")
                || w.owner_name.contains("시스템 환경설정");
            is_settings
                && w.layer == 0
                && w.bounds.x.is_finite()
                && w.bounds.y.is_finite()
                && w.bounds.w.is_finite()
                && w.bounds.h.is_finite()
                && w.bounds.w > 200.0
                && w.bounds.h > 200.0
        })
        .map(|w| w.bounds)
}

/// Computes an unobstructed origin for the Permission Dock around `target` (System Settings).
/// Priority: below target (centered) -> right of target -> left of target -> bottom-center.
pub fn dock_origin_around_rect(
    target: Rect,
    screen: Rect,
    dock_w: f64,
    dock_h: f64,
) -> Option<Point> {
    if ![
        target.x, target.y, target.w, target.h, screen.x, screen.y, screen.w, screen.h, dock_w,
        dock_h,
    ]
    .into_iter()
    .all(f64::is_finite)
        || target.w <= 0.0
        || target.h <= 0.0
        || screen.w <= 0.0
        || screen.h <= 0.0
        || dock_w <= 0.0
        || dock_h <= 0.0
    {
        return None;
    }
    let gap = 12.0;
    let margin = 12.0;
    let top_inset = 38.0;
    let min_x = screen.x + margin;
    let max_x = (screen.x + screen.w - dock_w - margin).max(min_x);
    let min_y = screen.y + top_inset;
    let max_y = (screen.y + screen.h - dock_h - margin).max(min_y);

    // 1. Directly below target (horizontally centered with target)
    if target.y + target.h + gap + dock_h <= screen.y + screen.h - margin {
        let x = (target.x + (target.w - dock_w) / 2.0).clamp(min_x, max_x);
        let y = (target.y + target.h + gap).clamp(min_y, max_y);
        return Some(Point::new(x, y));
    }
    // 2. Right of target (aligned near bottom edge)
    if target.x + target.w + gap + dock_w <= screen.x + screen.w - margin {
        let x = (target.x + target.w + gap).clamp(min_x, max_x);
        let y = (target.y + target.h - dock_h).clamp(min_y, max_y);
        return Some(Point::new(x, y));
    }
    // 3. Left of target (aligned near bottom edge)
    if target.x - gap - dock_w >= screen.x + margin {
        let x = (target.x - gap - dock_w).clamp(min_x, max_x);
        let y = (target.y + target.h - dock_h).clamp(min_y, max_y);
        return Some(Point::new(x, y));
    }
    // 4. Fallback: bottom-center of screen
    Some(Point::new((screen.x + (screen.w - dock_w) / 2.0).clamp(min_x, max_x), max_y))
}

/// Resolves the best foreign app PID to inspect in `FullScreen` mode.
/// Prefers `front_pid` when it is a valid non-self process; otherwise falls back to the
/// topmost layer-0 foreign window larger than 40×40 pt (skipping own HUD/overlay windows).
pub fn topmost_foreign_app_pid(
    front_pid: Option<u32>,
    windows: &[WindowInfo],
    own_pid: u32,
) -> Option<u32> {
    if let Some(p) = front_pid
        && p > 0
        && p <= i32::MAX as u32
        && p != own_pid
    {
        return Some(p);
    }
    windows
        .iter()
        .find(|w| {
            w.layer == 0
                && w.pid > 0
                && w.pid <= i32::MAX as u32
                && w.pid != own_pid
                && w.bounds.w.is_finite()
                && w.bounds.h.is_finite()
                && w.bounds.w > 40.0
                && w.bounds.h > 40.0
        })
        .map(|w| w.pid)
}

/// Finds the topmost non-negative-layer window belonging to `pid` that contains `pt`
/// (supports sheets/popovers/dialogs for `CGEventPostToPid` private fields 91 & 92).
pub fn window_id_at_point(windows: &[WindowInfo], pid: u32, pt: Point) -> Option<u32> {
    windows
        .iter()
        .find(|w| w.layer >= 0 && w.pid == pid && w.bounds.contains(pt))
        .map(|w| w.window_id)
}

/// Returns the owner name of the first foreign window (including non-zero layers such as
/// TCC/Keychain/system prompts and popovers) sitting in front of `target_pid` at `pt`.
pub fn occluding_owner_at_point(
    windows: &[WindowInfo],
    target_pid: u32,
    own_pid: u32,
    pt: Point,
) -> Option<String> {
    for w in windows {
        if !w.bounds.contains(pt) || w.layer < 0 {
            continue;
        }
        if w.pid == own_pid {
            continue;
        }
        if w.pid == target_pid {
            return None;
        }
        return Some(w.owner_name.clone());
    }
    None
}

/// Computes the union bounding box of a target app's layer-0 windows, padded by 8 pt.
pub fn target_app_bounds(windows: &[WindowInfo], pid: u32) -> Option<Rect> {
    let mut min_x = f64::MAX;
    let mut min_y = f64::MAX;
    let mut max_x = f64::MIN;
    let mut max_y = f64::MIN;
    let mut found = false;
    for w in windows {
        if w.layer == 0
            && w.pid == pid
            && w.bounds.x.is_finite()
            && w.bounds.y.is_finite()
            && w.bounds.w.is_finite()
            && w.bounds.h.is_finite()
            && w.bounds.w > 0.0
            && w.bounds.h > 0.0
        {
            found = true;
            min_x = min_x.min(w.bounds.x);
            min_y = min_y.min(w.bounds.y);
            max_x = max_x.max(w.bounds.x + w.bounds.w);
            max_y = max_y.max(w.bounds.y + w.bounds.h);
        }
    }
    if !found {
        return None;
    }
    Some(Rect::new(min_x - 8.0, min_y - 8.0, (max_x - min_x) + 16.0, (max_y - min_y) + 16.0))
}

/// Captures on-screen windows AND password-manager vault masks in a SINGLE
/// `CGWindowListCopyWindowInfo` pass with pre-allocated `CFString` keys and cached bundle IDs.
/// Invisible (`alpha <= 0.0`) windows are omitted from `WindowInfo` so transparent helper windows
/// never falsely trigger `occluding_owner_at_point`.
#[cfg(target_os = "macos")]
pub fn capture_window_snapshot(own_pid: u32) -> (Vec<WindowInfo>, Vec<u32>, Vec<Rect>) {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString};
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
    use std::collections::HashMap;
    use std::ffi::c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFBooleanGetValue(b: *const c_void) -> bool;
        fn CFDictionaryGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFStringGetTypeID() -> usize;
    }

    unsafe fn dict_get_raw_cf(dict: &CFDictionary, cf_key: &CFString) -> Option<*const c_void> {
        let key_ptr: *const c_void = (cf_key as *const CFString).cast();
        let ptr = unsafe { dict.value(key_ptr) };
        if ptr.is_null() { None } else { Some(ptr) }
    }

    let k_is_onscreen = CFString::from_str("kCGWindowIsOnscreen");
    let k_owner_pid = CFString::from_str("kCGWindowOwnerPID");
    let k_bounds = CFString::from_str("kCGWindowBounds");
    let k_layer = CFString::from_str("kCGWindowLayer");
    let k_number = CFString::from_str("kCGWindowNumber");
    let k_alpha = CFString::from_str("kCGWindowAlpha");
    let k_sharing = CFString::from_str("kCGWindowSharingState");
    let k_owner_name = CFString::from_str("kCGWindowOwnerName");
    let k_name = CFString::from_str("kCGWindowName");
    let k_x = CFString::from_str("X");
    let k_y = CFString::from_str("Y");
    let k_w = CFString::from_str("Width");
    let k_h = CFString::from_str("Height");

    let opts = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(arr) = CGWindowListCopyWindowInfo(opts, 0) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let count = arr.count().max(0);
    let dict_tid = unsafe { CFDictionaryGetTypeID() };
    let num_tid = unsafe { CFNumberGetTypeID() };
    let str_tid = unsafe { CFStringGetTypeID() };
    let bool_tid = unsafe { CFBooleanGetTypeID() };

    let get_i64 = |dict: &CFDictionary, k: &CFString| -> Option<i64> {
        let raw = unsafe { dict_get_raw_cf(dict, k)? };
        if unsafe { CFGetTypeID(raw) != num_tid } {
            return None;
        }
        unsafe { &*(raw as *const CFNumber) }.as_i64()
    };
    let get_f64 = |dict: &CFDictionary, k: &CFString| -> Option<f64> {
        let raw = unsafe { dict_get_raw_cf(dict, k)? };
        if unsafe { CFGetTypeID(raw) != num_tid } {
            return None;
        }
        unsafe { &*(raw as *const CFNumber) }.as_f64()
    };
    let get_bool = |dict: &CFDictionary, k: &CFString| -> Option<bool> {
        let raw = unsafe { dict_get_raw_cf(dict, k)? };
        if unsafe { CFGetTypeID(raw) != bool_tid } {
            return None;
        }
        Some(unsafe { CFBooleanGetValue(raw) })
    };
    let get_str = |dict: &CFDictionary, k: &CFString| -> Option<String> {
        let raw = unsafe { dict_get_raw_cf(dict, k)? };
        if unsafe { CFGetTypeID(raw) != str_tid } {
            return None;
        }
        Some(unsafe { &*(raw as *const CFString) }.to_string())
    };

    let mut bundle_cache: HashMap<u32, Option<String>> = HashMap::new();
    let mut windows = Vec::with_capacity(count as usize);
    let mut metas = Vec::with_capacity(count as usize);
    let mut vault_window_ids = Vec::new();

    for i in 0..count {
        let raw = unsafe { arr.value_at_index(i) };
        if raw.is_null() || unsafe { CFGetTypeID(raw) } != dict_tid {
            continue;
        }
        let dict = unsafe { &*(raw as *const CFDictionary) };
        if get_bool(dict, &k_is_onscreen) == Some(false) {
            continue;
        }
        let Some(pid_i64) = get_i64(dict, &k_owner_pid) else {
            continue;
        };
        let Ok(pid) = u32::try_from(pid_i64) else {
            continue;
        };
        if pid == 0 {
            continue;
        }
        let Some(bounds_raw) = (unsafe { dict_get_raw_cf(dict, &k_bounds) }) else {
            continue;
        };
        if unsafe { CFGetTypeID(bounds_raw) } != dict_tid {
            continue;
        }
        let bd = unsafe { &*(bounds_raw as *const CFDictionary) };
        let bounds = Rect::new(
            get_f64(bd, &k_x).unwrap_or(0.0),
            get_f64(bd, &k_y).unwrap_or(0.0),
            get_f64(bd, &k_w).unwrap_or(0.0),
            get_f64(bd, &k_h).unwrap_or(0.0),
        );
        if !bounds.x.is_finite()
            || !bounds.y.is_finite()
            || !bounds.w.is_finite()
            || !bounds.h.is_finite()
            || bounds.w <= 0.0
            || bounds.h <= 0.0
        {
            continue;
        }
        // Default missing kCGWindowLayer to 0 (fail-closed: never silently drop an unknown window).
        let layer = match get_i64(dict, &k_layer) {
            Some(v) => v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            None => 0,
        };
        if layer < 0 {
            continue;
        }
        let wid = get_i64(dict, &k_number).and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
        let alpha_opt = get_f64(dict, &k_alpha);
        let alpha = alpha_opt.unwrap_or(0.0);
        let sharing_state = get_i64(dict, &k_sharing).unwrap_or(0) as i32;
        let owner_name = get_str(dict, &k_owner_name).unwrap_or_default();
        let title = get_str(dict, &k_name).unwrap_or_default();

        // Fail closed for occlusion/password checks: only omit when alpha is explicitly <= 0.0.
        if wid != 0 && bounds.w >= 1.0 && bounds.h >= 1.0 && alpha_opt.is_none_or(|a| a > 0.0) {
            windows.push(WindowInfo {
                window_id: wid,
                pid,
                owner_name: owner_name.clone(),
                title: title.clone(),
                bounds,
                layer,
            });
        }

        let bundle_id = bundle_cache
            .entry(pid)
            .or_insert_with(|| crate::process::bundle_id_for_pid(pid))
            .clone();
        if dive_capture::is_password_manager_window(
            bundle_id.as_deref(),
            Some(&owner_name),
            Some(&title),
        ) {
            vault_window_ids.push(wid);
        }
        metas.push(CaptureWindowMeta {
            pid,
            owner_name,
            bundle_id,
            title,
            bounds,
            layer,
            alpha,
            sharing_state,
        });
    }
    vault_window_ids.sort_unstable();
    (windows, vault_window_ids, password_manager_mask_rects_from_meta(&metas, own_pid))
}

#[cfg(not(target_os = "macos"))]
pub fn capture_window_snapshot(_own_pid: u32) -> (Vec<WindowInfo>, Vec<u32>, Vec<Rect>) {
    (Vec::new(), Vec::new(), Vec::new())
}

/// Lists on-screen macOS windows in front-to-back stacking order via `CGWindowListCopyWindowInfo`
/// with strict `CFGetTypeID` checks before every CoreFoundation cast (prevents type confusion UB).
/// Reuses `CFString` keys and filters out fully transparent (`alpha <= 0.0`) helper windows.
#[cfg(target_os = "macos")]
pub fn list_onscreen_windows() -> Vec<WindowInfo> {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString};
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
    use std::ffi::c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFDictionaryGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFStringGetTypeID() -> usize;
    }

    let k_owner_pid = CFString::from_str("kCGWindowOwnerPID");
    let k_bounds = CFString::from_str("kCGWindowBounds");
    let k_layer = CFString::from_str("kCGWindowLayer");
    let k_number = CFString::from_str("kCGWindowNumber");
    let k_alpha = CFString::from_str("kCGWindowAlpha");
    let k_owner_name = CFString::from_str("kCGWindowOwnerName");
    let k_name = CFString::from_str("kCGWindowName");
    let k_x = CFString::from_str("X");
    let k_y = CFString::from_str("Y");
    let k_w = CFString::from_str("Width");
    let k_h = CFString::from_str("Height");

    let opts = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(arr) = CGWindowListCopyWindowInfo(opts, 0) else {
        return Vec::new();
    };
    let count = arr.count().max(0);
    let mut out = Vec::with_capacity(count as usize);
    let dict_tid = unsafe { CFDictionaryGetTypeID() };
    let num_tid = unsafe { CFNumberGetTypeID() };
    let str_tid = unsafe { CFStringGetTypeID() };

    let get_raw = |dict: &CFDictionary, k: &CFString| -> Option<*const c_void> {
        let ptr = unsafe { dict.value((k as *const CFString).cast()) };
        if ptr.is_null() { None } else { Some(ptr) }
    };
    let get_i64 = |dict: &CFDictionary, k: &CFString| -> Option<i64> {
        let raw = get_raw(dict, k)?;
        if unsafe { CFGetTypeID(raw) != num_tid } {
            return None;
        }
        unsafe { &*(raw as *const CFNumber) }.as_i64()
    };
    let get_f64 = |dict: &CFDictionary, k: &CFString| -> Option<f64> {
        let raw = get_raw(dict, k)?;
        if unsafe { CFGetTypeID(raw) != num_tid } {
            return None;
        }
        unsafe { &*(raw as *const CFNumber) }.as_f64()
    };
    let get_str = |dict: &CFDictionary, k: &CFString| -> Option<String> {
        let raw = get_raw(dict, k)?;
        if unsafe { CFGetTypeID(raw) != str_tid } {
            return None;
        }
        Some(unsafe { &*(raw as *const CFString) }.to_string())
    };

    for i in 0..count {
        let raw = unsafe { arr.value_at_index(i) };
        if raw.is_null() || unsafe { CFGetTypeID(raw) } != dict_tid {
            continue;
        }
        let dict = unsafe { &*(raw as *const CFDictionary) };
        let layer = get_i64(dict, &k_layer)
            .unwrap_or(0)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        if layer < 0 {
            continue;
        }
        if let Some(alpha) = get_f64(dict, &k_alpha)
            && alpha <= 0.0
        {
            continue;
        }
        let Some(pid_i64) = get_i64(dict, &k_owner_pid) else {
            continue;
        };
        let Some(wid_i64) = get_i64(dict, &k_number) else {
            continue;
        };
        let (Ok(pid), Ok(window_id)) = (u32::try_from(pid_i64), u32::try_from(wid_i64)) else {
            continue;
        };
        if pid == 0 || window_id == 0 {
            continue;
        }
        let owner_name = get_str(dict, &k_owner_name).unwrap_or_default();
        let title = get_str(dict, &k_name).unwrap_or_default();
        let Some(bounds_raw) = get_raw(dict, &k_bounds) else {
            continue;
        };
        if unsafe { CFGetTypeID(bounds_raw) } != dict_tid {
            continue;
        }
        let bd = unsafe { &*(bounds_raw as *const CFDictionary) };
        let bounds = Rect::new(
            get_f64(bd, &k_x).unwrap_or(0.0),
            get_f64(bd, &k_y).unwrap_or(0.0),
            get_f64(bd, &k_w).unwrap_or(0.0),
            get_f64(bd, &k_h).unwrap_or(0.0),
        );
        if !bounds.x.is_finite()
            || !bounds.y.is_finite()
            || !bounds.w.is_finite()
            || !bounds.h.is_finite()
            || bounds.w < 1.0
            || bounds.h < 1.0
        {
            continue;
        }
        out.push(WindowInfo { window_id, pid, owner_name, title, bounds, layer });
    }
    out
}

#[cfg(not(target_os = "macos"))]
pub fn list_onscreen_windows() -> Vec<WindowInfo> {
    Vec::new()
}

/// Lists visible rectangles and owning window IDs of on-screen password-manager and system
/// credential windows in Quartz top-left global points (front-to-back occlusion applied).
#[cfg(target_os = "macos")]
pub fn list_password_manager_snapshot(own_pid: u32) -> (Vec<u32>, Vec<Rect>) {
    let (_, ids, rects) = capture_window_snapshot(own_pid);
    (ids, rects)
}

#[cfg(target_os = "macos")]
pub fn list_password_manager_mask_rects(own_pid: u32) -> Vec<Rect> {
    list_password_manager_snapshot(own_pid).1
}

#[cfg(not(target_os = "macos"))]
pub fn list_password_manager_snapshot(_own_pid: u32) -> (Vec<u32>, Vec<Rect>) {
    (Vec::new(), Vec::new())
}

#[cfg(not(target_os = "macos"))]
pub fn list_password_manager_mask_rects(_own_pid: u32) -> Vec<Rect> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_window_id_occlusion_and_bounds() {
        let wins = vec![
            WindowInfo {
                window_id: 10,
                pid: 200,
                owner_name: "SystemDialog".into(),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, 500.0, 500.0),
                layer: 25,
            },
            WindowInfo {
                window_id: 20,
                pid: 100,
                owner_name: "Target".into(),
                title: "Doc".into(),
                bounds: Rect::new(50.0, 50.0, 400.0, 300.0),
                layer: 0,
            },
        ];
        assert_eq!(window_id_at_point(&wins, 100, Point::new(100.0, 100.0)), Some(20));
        // Non-zero layer foreign dialog must occlude target app!
        assert_eq!(
            occluding_owner_at_point(&wins, 100, 999, Point::new(100.0, 100.0)),
            Some("SystemDialog".into())
        );
        assert_eq!(occluding_owner_at_point(&wins, 100, 200, Point::new(100.0, 100.0)), None);
        let bounds = target_app_bounds(&wins, 100).unwrap();
        assert_eq!(bounds, Rect::new(42.0, 42.0, 416.0, 316.0));
    }

    #[test]
    fn topmost_foreign_app_pid_falls_back_when_self_frontmost() {
        let own = 999u32;
        let wins = vec![
            WindowInfo {
                window_id: 1,
                pid: own,
                owner_name: "MateDive".into(),
                title: "MateDive".into(),
                bounds: Rect::new(0.0, 0.0, 480.0, 640.0),
                layer: 0,
            },
            WindowInfo {
                window_id: 2,
                pid: 300,
                owner_name: "Dialog".into(),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, 300.0, 200.0),
                layer: 25,
            },
            WindowInfo {
                window_id: 3,
                pid: 301,
                owner_name: "TinyStrip".into(),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, 30.0, 30.0),
                layer: 0,
            },
            WindowInfo {
                window_id: 4,
                pid: 500,
                owner_name: "Google Chrome".into(),
                title: "Baidu".into(),
                bounds: Rect::new(0.0, 0.0, 1280.0, 800.0),
                layer: 0,
            },
        ];
        // Valid foreign front_pid wins directly.
        assert_eq!(topmost_foreign_app_pid(Some(777), &wins, own), Some(777));
        // Self frontmost falls back past own window, non-zero layer, and tiny strip to Chrome.
        assert_eq!(topmost_foreign_app_pid(Some(own), &wins, own), Some(500));
        assert_eq!(topmost_foreign_app_pid(None, &wins, own), Some(500));
        // No eligible foreign window -> None.
        assert_eq!(topmost_foreign_app_pid(Some(own), &wins[..3], own), None);
        // Invalid front PIDs and non-finite / exact-boundary windows fail closed.
        let edge_wins = vec![
            WindowInfo {
                window_id: 5,
                pid: 0,
                owner_name: "Zero".into(),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, 500.0, 500.0),
                layer: 0,
            },
            WindowInfo {
                window_id: 6,
                pid: u32::MAX,
                owner_name: "Huge".into(),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, 500.0, 500.0),
                layer: 0,
            },
            WindowInfo {
                window_id: 7,
                pid: 601,
                owner_name: "NaN".into(),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, f64::NAN, 500.0),
                layer: 0,
            },
            WindowInfo {
                window_id: 8,
                pid: 602,
                owner_name: "Exact40".into(),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, 40.0, 40.0),
                layer: 0,
            },
        ];
        assert_eq!(topmost_foreign_app_pid(Some(0), &edge_wins, own), None);
        assert_eq!(topmost_foreign_app_pid(Some(u32::MAX), &edge_wins, own), None);
    }

    #[test]
    fn finds_system_settings_and_docks_without_overlap() {
        let wins = vec![
            WindowInfo {
                window_id: 1,
                pid: 400,
                owner_name: "System Settings".into(),
                title: "Tiny".into(),
                bounds: Rect::new(0.0, 0.0, 120.0, 30.0),
                layer: 0,
            },
            WindowInfo {
                window_id: 2,
                pid: 400,
                owner_name: "System Settings".into(),
                title: "Sheet".into(),
                bounds: Rect::new(100.0, 100.0, 500.0, 400.0),
                layer: 1,
            },
            WindowInfo {
                window_id: 3,
                pid: 400,
                owner_name: "System Settings".into(),
                title: "Screen Recording".into(),
                bounds: Rect::new(246.0, 30.0, 723.0, 773.0),
                layer: 0,
            },
        ];
        let target = system_settings_window_bounds(&wins).unwrap();
        assert_eq!(target, Rect::new(246.0, 30.0, 723.0, 773.0));

        let zh = vec![WindowInfo {
            window_id: 4,
            pid: 401,
            owner_name: "系统设置".into(),
            title: "屏幕录制".into(),
            bounds: Rect::new(100.0, 40.0, 700.0, 700.0),
            layer: 0,
        }];
        assert_eq!(system_settings_window_bounds(&zh), Some(Rect::new(100.0, 40.0, 700.0, 700.0)));

        // 1. Live 1920x1080 layout -> docks directly below centered under target.
        let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let below = dock_origin_around_rect(target, screen, 480.0, 212.0).unwrap();
        assert_eq!(below, Point::new(367.5, 815.0));

        // 2. Tall window leaving no room below -> docks to the right.
        let tall = Rect::new(100.0, 30.0, 700.0, 960.0);
        let right = dock_origin_around_rect(tall, screen, 480.0, 212.0).unwrap();
        assert_eq!(right, Point::new(812.0, 778.0));

        // 3. Tall window near right edge -> docks to the left.
        let right_edge = Rect::new(1200.0, 30.0, 700.0, 960.0);
        let left = dock_origin_around_rect(right_edge, screen, 480.0, 212.0).unwrap();
        assert_eq!(left, Point::new(708.0, 778.0));

        // 4. Fullscreen-sized target -> bottom-center fallback.
        let full = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let fallback = dock_origin_around_rect(full, full, 480.0, 212.0).unwrap();
        assert_eq!(fallback, Point::new(400.0, 576.0));

        // 5. Invalid geometry -> None.
        assert_eq!(
            dock_origin_around_rect(target, Rect::new(0.0, 0.0, 0.0, 800.0), 480.0, 212.0),
            None
        );
        assert_eq!(
            dock_origin_around_rect(Rect::new(f64::NAN, 0.0, 500.0, 500.0), screen, 480.0, 212.0),
            None
        );
    }

    #[test]
    fn password_manager_mask_rects_handles_layers_alpha_sharing_and_own_pid() {
        let own = 999u32;
        let metas = vec![
            // Own floating HUD window must NOT count as covering a vault behind it.
            CaptureWindowMeta {
                pid: own,
                owner_name: "MateDive".into(),
                bundle_id: Some("dev.matedive.app".into()),
                title: "HUD".into(),
                bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
                layer: 0,
                alpha: 1.0,
                sharing_state: 1,
            },
            // Translucent foreign window must NOT count as opaque cover.
            CaptureWindowMeta {
                pid: 201,
                owner_name: "Preview".into(),
                bundle_id: Some("com.apple.Preview".into()),
                title: "Overlay".into(),
                bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
                layer: 0,
                alpha: 0.9,
                sharing_state: 1,
            },
            // Unshared foreign window must NOT count as opaque cover.
            CaptureWindowMeta {
                pid: 202,
                owner_name: "PrivateWin".into(),
                bundle_id: Some("com.example.private".into()),
                title: "".into(),
                bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
                layer: 0,
                alpha: 1.0,
                sharing_state: 0,
            },
            // Opaque shared foreign window covering the left 200pt.
            CaptureWindowMeta {
                pid: 203,
                owner_name: "Safari".into(),
                bundle_id: Some("com.apple.Safari".into()),
                title: "Docs".into(),
                bounds: Rect::new(0.0, 0.0, 200.0, 600.0),
                layer: 0,
                alpha: 1.0,
                sharing_state: 1,
            },
            // Elevated SecurityAgent prompt MUST still be masked even on layer 25.
            CaptureWindowMeta {
                pid: 300,
                owner_name: "SecurityAgent".into(),
                bundle_id: Some("com.apple.SecurityAgent".into()),
                title: "Authenticate".into(),
                bounds: Rect::new(300.0, 200.0, 300.0, 150.0),
                layer: 25,
                alpha: 1.0,
                sharing_state: 1,
            },
            // 1Password main vault partially covered on the left by Safari.
            CaptureWindowMeta {
                pid: 400,
                owner_name: "1Password".into(),
                bundle_id: Some("com.1password.1password".into()),
                title: "Personal".into(),
                bounds: Rect::new(100.0, 100.0, 400.0, 300.0),
                layer: 0,
                alpha: 1.0,
                sharing_state: 1,
            },
            // System Settings Passwords pane.
            CaptureWindowMeta {
                pid: 500,
                owner_name: "System Settings".into(),
                bundle_id: Some("com.apple.systempreferences".into()),
                title: "Passwords".into(),
                bounds: Rect::new(600.0, 100.0, 300.0, 300.0),
                layer: 0,
                alpha: 1.0,
                sharing_state: 1,
            },
        ];

        let masks = password_manager_mask_rects_from_meta(&metas, own);
        assert_eq!(
            masks,
            vec![
                Rect::new(300.0, 200.0, 300.0, 150.0),
                Rect::new(200.0, 100.0, 300.0, 300.0),
                Rect::new(600.0, 100.0, 300.0, 300.0),
            ]
        );
    }
}
