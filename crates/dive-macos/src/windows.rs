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

/// Finds the topmost layer-0 window belonging to `pid` that contains `pt`
/// (required for `CGEventPostToPid` private fields 91 & 92).
pub fn window_id_at_point(windows: &[WindowInfo], pid: u32, pt: Point) -> Option<u32> {
    windows
        .iter()
        .find(|w| w.layer == 0 && w.pid == pid && w.bounds.contains(pt))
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

/// Lists on-screen macOS windows in front-to-back stacking order via `CGWindowListCopyWindowInfo`
/// with strict `CFGetTypeID` checks before every CoreFoundation cast (prevents type confusion UB).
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

    unsafe fn dict_get_raw(dict: &CFDictionary, key: &str) -> Option<*const c_void> {
        let cf_key = CFString::from_str(key);
        let key_ptr: *const c_void = cf_key.as_ref() as *const CFString as *const c_void;
        let ptr = unsafe { dict.value(key_ptr) };
        if ptr.is_null() { None } else { Some(ptr) }
    }

    unsafe fn dict_get_i64(dict: &CFDictionary, key: &str) -> Option<i64> {
        let raw = unsafe { dict_get_raw(dict, key)? };
        if unsafe { CFGetTypeID(raw) != CFNumberGetTypeID() } {
            return None;
        }
        unsafe { &*(raw as *const CFNumber) }.as_i64()
    }

    unsafe fn dict_get_f64(dict: &CFDictionary, key: &str) -> Option<f64> {
        let raw = unsafe { dict_get_raw(dict, key)? };
        if unsafe { CFGetTypeID(raw) != CFNumberGetTypeID() } {
            return None;
        }
        unsafe { &*(raw as *const CFNumber) }.as_f64()
    }

    unsafe fn dict_get_string(dict: &CFDictionary, key: &str) -> Option<String> {
        let raw = unsafe { dict_get_raw(dict, key)? };
        if unsafe { CFGetTypeID(raw) != CFStringGetTypeID() } {
            return None;
        }
        Some(unsafe { &*(raw as *const CFString) }.to_string())
    }

    let opts = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(arr) = CGWindowListCopyWindowInfo(opts, 0) else {
        return Vec::new();
    };
    let count = arr.count().max(0);
    let mut out = Vec::with_capacity(count as usize);
    let dict_tid = unsafe { CFDictionaryGetTypeID() };

    for i in 0..count {
        let raw = unsafe { arr.value_at_index(i) };
        if raw.is_null() || unsafe { CFGetTypeID(raw) } != dict_tid {
            continue;
        }
        let dict = unsafe { &*(raw as *const CFDictionary) };
        let layer = unsafe { dict_get_i64(dict, "kCGWindowLayer") }.unwrap_or(0) as i32;
        if layer < 0 {
            continue;
        }
        let Some(pid_i64) = (unsafe { dict_get_i64(dict, "kCGWindowOwnerPID") }) else {
            continue;
        };
        let Some(wid_i64) = (unsafe { dict_get_i64(dict, "kCGWindowNumber") }) else {
            continue;
        };
        let (Ok(pid), Ok(window_id)) = (u32::try_from(pid_i64), u32::try_from(wid_i64)) else {
            continue;
        };
        if pid == 0 || window_id == 0 {
            continue;
        }
        let owner_name = unsafe { dict_get_string(dict, "kCGWindowOwnerName") }.unwrap_or_default();
        let title = unsafe { dict_get_string(dict, "kCGWindowName") }.unwrap_or_default();
        let Some(bounds_raw) = (unsafe { dict_get_raw(dict, "kCGWindowBounds") }) else {
            continue;
        };
        if unsafe { CFGetTypeID(bounds_raw) } != dict_tid {
            continue;
        }
        let bd = unsafe { &*(bounds_raw as *const CFDictionary) };
        let bounds = Rect::new(
            unsafe { dict_get_f64(bd, "X") }.unwrap_or(0.0),
            unsafe { dict_get_f64(bd, "Y") }.unwrap_or(0.0),
            unsafe { dict_get_f64(bd, "Width") }.unwrap_or(0.0),
            unsafe { dict_get_f64(bd, "Height") }.unwrap_or(0.0),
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
}
