use dive_action::ProcessProbe;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontmostApp {
    pub pid: u32,
    pub name: String,
    pub bundle_id: Option<String>,
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct ProcBsdInfo {
    pbi_flags: u32,
    pbi_status: u32,
    pbi_xstatus: u32,
    pbi_pid: u32,
    pbi_ppid: u32,
    pbi_uid: u32,
    pbi_gid: u32,
    pbi_ruid: u32,
    pbi_rgid: u32,
    pbi_svuid: u32,
    pbi_svgid: u32,
    rfu_1: u32,
    pbi_comm: [u8; 16],
    pbi_name: [u8; 32],
    pbi_nfiles: u32,
    pbi_pgid: u32,
    pbi_pjobc: u32,
    e_tdev: u32,
    e_tpgid: u32,
    pbi_nice: i32,
    pbi_start_tvsec: u64,
    pbi_start_tvusec: u64,
}

#[cfg(target_os = "macos")]
const PROC_PIDTBSDINFO: libc::c_int = 3;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_pidinfo(
        pid: libc::c_int,
        flavor: libc::c_int,
        arg: u64,
        buffer: *mut libc::c_void,
        buffersize: libc::c_int,
    ) -> libc::c_int;
}

/// macOS process identity probe reading `proc_bsdinfo.pbi_start_tvsec/tvusec` via `proc_pidinfo`
/// to prevent PID-reuse attacks in Private/Background capture.
#[derive(Debug, Default, Clone, Copy)]
pub struct MacProcessProbe;

impl ProcessProbe for MacProcessProbe {
    fn start_time_us(&self, pid: u32) -> Option<i64> {
        #[cfg(target_os = "macos")]
        {
            if pid == 0 || pid > i32::MAX as u32 {
                return None;
            }
            let mut info: ProcBsdInfo = unsafe { std::mem::zeroed() };
            let size = std::mem::size_of::<ProcBsdInfo>() as libc::c_int;
            let got = unsafe {
                proc_pidinfo(
                    pid as libc::c_int,
                    PROC_PIDTBSDINFO,
                    0,
                    (&mut info as *mut ProcBsdInfo).cast(),
                    size,
                )
            };
            if got != size {
                return None;
            }
            let sec = i64::try_from(info.pbi_start_tvsec).ok()?;
            let usec = i64::try_from(info.pbi_start_tvusec).ok()?;
            Some(sec.saturating_mul(1_000_000).saturating_add(usec))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = pid;
            None
        }
    }
}

/// Queries the currently frontmost macOS application via `NSWorkspace`.
#[cfg(target_os = "macos")]
pub fn frontmost_app() -> Option<FrontmostApp> {
    use objc2_app_kit::NSWorkspace;

    objc2::rc::autoreleasepool(|_| {
        let ws = NSWorkspace::sharedWorkspace();
        let app = ws.frontmostApplication()?;
        let pid: libc::pid_t = unsafe { objc2::msg_send![&app, processIdentifier] };
        if pid <= 0 {
            return None;
        }
        let name = app.localizedName().map(|s| s.to_string()).unwrap_or_default();
        let bundle_id = app.bundleIdentifier().map(|s| s.to_string());
        Some(FrontmostApp { pid: pid as u32, name, bundle_id })
    })
}

#[cfg(not(target_os = "macos"))]
pub fn frontmost_app() -> Option<FrontmostApp> {
    None
}

/// Queries the bundle identifier for a running macOS process by PID, cached per
/// `(pid, start_time_us)` (bounded at 256 entries) so PID reuse never yields a stale ID.
/// Returns `None` on non-macOS platforms, invalid PIDs, or processes without a bundle ID.
pub fn bundle_id_for_pid(pid: u32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        use dive_action::ProcessProbe;
        use parking_lot::Mutex;
        use std::collections::HashMap;
        use std::sync::OnceLock;

        if pid == 0 || pid > i32::MAX as u32 {
            return None;
        }
        let start_us = MacProcessProbe.start_time_us(pid);
        if let Some(su) = start_us {
            type BundleIdCache = HashMap<(u32, i64), String>;
            static CACHE: OnceLock<Mutex<BundleIdCache>> = OnceLock::new();
            let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
            if let Some(hit) = cache.lock().get(&(pid, su)) {
                return Some(hit.clone());
            }
            use objc2_app_kit::NSRunningApplication;
            let val = objc2::rc::autoreleasepool(|_| {
                let app = NSRunningApplication::runningApplicationWithProcessIdentifier(
                    pid as libc::pid_t,
                )?;
                app.bundleIdentifier().map(|s| s.to_string())
            });
            // Never permanently cache `None`: LaunchServices may publish the bundle ID shortly
            // after process start (e.g. credential prompts / password managers).
            if let Some(ref bid) = val {
                let mut guard = cache.lock();
                if guard.len() >= 256 {
                    guard.clear();
                }
                guard.insert((pid, su), bid.clone());
            }
            return val;
        }
        use objc2_app_kit::NSRunningApplication;
        objc2::rc::autoreleasepool(|_| {
            let app =
                NSRunningApplication::runningApplicationWithProcessIdentifier(pid as libc::pid_t)?;
            app.bundleIdentifier().map(|s| s.to_string())
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        None
    }
}

/// Activates a foreign macOS application by PID via `NSRunningApplication`.
/// Never activates own PID or invalid PIDs.
pub fn activate_app_pid(pid: u32) -> bool {
    #[cfg(target_os = "macos")]
    {
        if pid == 0 || pid > i32::MAX as u32 || pid == std::process::id() {
            return false;
        }
        use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
        objc2::rc::autoreleasepool(|_| {
            let Some(app) =
                NSRunningApplication::runningApplicationWithProcessIdentifier(pid as libc::pid_t)
            else {
                return false;
            };
            app.activateWithOptions(NSApplicationActivationOptions::empty())
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        false
    }
}

/// Yields keyboard focus to `preferred_pid` (or the topmost foreign layer-0 window)
/// ONLY when MateDive itself is currently the frontmost macOS application.
/// Returns the activated PID when focus was transferred.
pub fn yield_focus_to_foreign_app(preferred_pid: Option<u32>) -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let own_pid = std::process::id();
        if frontmost_app().is_none_or(|a| a.pid != own_pid) {
            return None;
        }
        let target_pid = preferred_pid
            .filter(|&p| p > 0 && p <= i32::MAX as u32 && p != own_pid)
            .or_else(|| {
            let wins = crate::windows::list_onscreen_windows();
            crate::windows::topmost_foreign_app_pid(None, &wins, own_pid)
        })?;
        activate_app_pid(target_pid).then_some(target_pid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = preferred_pid;
        None
    }
}

/// Pure matcher comparing an app launch target (e.g. `"Calculator"`, `"Calculator.app"`)
/// against a running app's localized name (e.g. `"计算器"`) and `.app` bundle stem
/// (e.g. `"Calculator"`).
#[cfg(any(target_os = "macos", test))]
pub(crate) fn matches_app_name(
    target: &str,
    localized_name: Option<&str>,
    bundle_stem: Option<&str>,
) -> bool {
    let strip_app = |raw: &str| -> String {
        let trimmed = raw.trim();
        let lower = trimmed.to_lowercase();
        if let Some(stem) = lower.strip_suffix(".app") { stem.trim().to_string() } else { lower }
    };
    let needle = strip_app(target);
    if needle.is_empty() {
        return false;
    }
    if localized_name.is_some_and(|n| {
        let cand = strip_app(n);
        !cand.is_empty() && cand == needle
    }) {
        return true;
    }
    bundle_stem.is_some_and(|s| {
        let cand = strip_app(s);
        !cand.is_empty() && cand == needle
    })
}

/// Polls running macOS GUI (`Regular`) apps briefly after `/usr/bin/open -a <app_name>`
/// and raises the matching foreign app to the foreground so cold-launched apps are
/// immediately visible. Skips helpers, agents, `.appex`/`.xpc`, and terminated processes.
pub fn activate_launched_app_by_name(app_name: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        if app_name.trim().is_empty() {
            return false;
        }
        use objc2_app_kit::{
            NSApplicationActivationOptions, NSApplicationActivationPolicy, NSWorkspace,
        };
        let own_pid = std::process::id();
        const MAX_ATTEMPTS: usize = 12;
        for attempt in 0..MAX_ATTEMPTS {
            let activated = objc2::rc::autoreleasepool(|_| {
                let ws = NSWorkspace::sharedWorkspace();
                let apps = ws.runningApplications();
                let mut found_unready = Vec::new();
                for app in apps.iter() {
                    let pid = app.processIdentifier();
                    if pid <= 0
                        || pid as u32 == own_pid
                        || app.isTerminated()
                        || app.activationPolicy() != NSApplicationActivationPolicy::Regular
                    {
                        continue;
                    }
                    let localized = app.localizedName().map(|s| s.to_string());
                    let bundle_stem =
                        app.bundleURL().and_then(|u| u.path()).map(|p| p.to_string()).and_then(
                            |p| {
                                let path = std::path::Path::new(&p);
                                if !path
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .is_some_and(|e| e.eq_ignore_ascii_case("app"))
                                {
                                    return None;
                                }
                                path.file_stem().and_then(|s| s.to_str()).map(str::to_string)
                            },
                        );
                    if matches_app_name(app_name, localized.as_deref(), bundle_stem.as_deref()) {
                        if app.isFinishedLaunching() {
                            #[allow(deprecated)]
                            if app.activateWithOptions(
                                NSApplicationActivationOptions::ActivateIgnoringOtherApps,
                            ) {
                                return true;
                            }
                        } else {
                            found_unready.push(app);
                        }
                    }
                }
                if attempt + 1 == MAX_ATTEMPTS {
                    for app in found_unready {
                        #[allow(deprecated)]
                        if app.activateWithOptions(
                            NSApplicationActivationOptions::ActivateIgnoringOtherApps,
                        ) {
                            return true;
                        }
                    }
                }
                false
            });
            if activated {
                return true;
            }
            if attempt + 1 < MAX_ATTEMPTS {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app_name;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_app_name_handles_localized_and_bundle_stem() {
        assert!(matches_app_name("Calculator", Some("计算器"), Some("Calculator")));
        assert!(matches_app_name("calculator.app", Some("计算器"), Some("Calculator")));
        assert!(matches_app_name("CALCULATOR", Some("Calculator"), None));
        assert!(matches_app_name("计算器", Some("计算器"), Some("Calculator")));
        assert!(!matches_app_name("", Some("Calculator"), Some("Calculator")));
        assert!(!matches_app_name(".app", Some("Calculator"), Some("Calculator")));
        assert!(!matches_app_name("Safari", Some("计算器"), Some("Calculator")));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn reads_current_process_start_time() {
        let probe = MacProcessProbe;
        let ts = probe.start_time_us(std::process::id()).expect("start_time_us");
        assert!(ts > 0);
    }
}
