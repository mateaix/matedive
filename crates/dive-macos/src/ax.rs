use crate::permissions::check_permissions;
use dive_action::AccessibilityBackend;
use dive_capture::CaptureScope;
use dive_grounding::rank_elements;
pub use dive_grounding::sanitize_ax_context;
use dive_protocol::{AxElement, Rect};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

pub const AX_MAX_NODES: usize = 4000;
pub const AX_MAX_ELEMENTS: usize = 150;
pub const AX_TIMEOUT_S: f32 = 0.08;
pub const AX_ACTION_TIMEOUT_S: f32 = 1.5;
pub const AX_TOTAL_BUDGET: std::time::Duration = std::time::Duration::from_millis(400);

/// Safe macOS `AXUIElement` backend with RAII `CFRelease`, strict `CFGetTypeID` checks,
/// cycle detection, transient-layer priority, fail-closed secure-field pruning (never reads
/// password values or children), and live subrole + 1.0pt staleness re-validation.
pub struct MacAccessibility {
    secure_rects: Arc<Mutex<Vec<Rect>>>,
    snapshots: Mutex<HashMap<u32, AxElement>>,
    #[cfg(target_os = "macos")]
    handles: Mutex<HashMap<u32, ax_ffi::AxRef>>,
}

impl MacAccessibility {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        Self {
            secure_rects,
            snapshots: Mutex::new(HashMap::new()),
            #[cfg(target_os = "macos")]
            handles: Mutex::new(HashMap::new()),
        }
    }

    fn clear_state(&self) {
        self.secure_rects.lock().clear();
        self.snapshots.lock().clear();
        #[cfg(target_os = "macos")]
        self.handles.lock().clear();
    }
}

impl AccessibilityBackend for MacAccessibility {
    fn elements(&self, scope: CaptureScope) -> Vec<AxElement> {
        if !check_permissions().accessibility {
            self.clear_state();
            return Vec::new();
        }
        let pid = match scope {
            CaptureScope::Private(b) => b.pid,
            CaptureScope::FullScreen => {
                let own_pid = std::process::id();
                let front_pid = crate::process::frontmost_app().map(|a| a.pid);
                let pid_opt = if let Some(p) = front_pid
                    && p > 0
                    && p <= i32::MAX as u32
                    && p != own_pid
                {
                    Some(p)
                } else {
                    let wins = crate::windows::list_onscreen_windows();
                    crate::windows::topmost_foreign_app_pid(front_pid, &wins, own_pid)
                };
                let Some(pid) = pid_opt else {
                    self.clear_state();
                    return Vec::new();
                };
                pid
            }
        };
        // Guard against invalid PIDs and macOS AppKit/WebKit deadlock when scanning own PID.
        if pid == 0 || pid > i32::MAX as u32 || pid == std::process::id() {
            self.clear_state();
            return Vec::new();
        }

        #[cfg(target_os = "macos")]
        {
            let (mut els, sec, handles) = ax_ffi::collect_app_elements(pid);
            rank_elements(&mut els);
            els.truncate(AX_MAX_ELEMENTS);
            let mut next_snaps = HashMap::with_capacity(els.len());
            let mut next_handles = HashMap::with_capacity(els.len());
            for (idx, el) in els.iter_mut().enumerate() {
                let old_n = el.n;
                let new_n = (idx + 1) as u32;
                el.n = new_n;
                next_snaps.insert(new_n, el.clone());
                if let Some(h) = handles.get(&old_n) {
                    next_handles.insert(new_n, h.clone());
                }
            }
            *self.secure_rects.lock() = sec;
            *self.snapshots.lock() = next_snaps;
            *self.handles.lock() = next_handles;
            els
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = rank_elements;
            Vec::new()
        }
    }

    fn secure_rects(&self, _scope: CaptureScope) -> Vec<Rect> {
        self.secure_rects.lock().clone()
    }

    fn is_focused_secure(&self) -> Result<bool, String> {
        if !check_permissions().accessibility {
            return Err("accessibility permission required to verify non-secure focus".to_string());
        }
        #[cfg(target_os = "macos")]
        {
            match ax_ffi::focused_element_is_secure() {
                Ok(Some(is_sec)) => Ok(is_sec),
                Ok(None) => Err("cannot verify focused element (no AX value)".to_string()),
                Err(e) => Err(e),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err("macOS AX unavailable".to_string())
        }
    }

    fn perform_press(&self, n: u32) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            let snap = self.snapshots.lock().get(&n).cloned().ok_or("unknown element")?;
            let handle = self.handles.lock().get(&n).cloned().ok_or("stale element handle")?;
            ax_ffi::verify_not_stale(&snap, &handle, true)?;
            match ax_ffi::perform_action(&handle, "AXPress") {
                Ok(()) => Ok(()),
                Err(press_err)
                    if press_err.contains("-25206")
                        && !matches!(
                            snap.role.as_str(),
                            "AXTextField"
                                | "AXTextArea"
                                | "AXSearchField"
                                | "AXComboBox"
                                | "AXSecureTextField"
                        ) =>
                {
                    ax_ffi::verify_not_stale(&snap, &handle, true)?;
                    ax_ffi::perform_action(&handle, "AXConfirm")
                        .map_err(|confirm_err| format!("{press_err}; fallback: {confirm_err}"))
                }
                Err(err) => Err(err),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = n;
            Err("macOS AX unavailable".into())
        }
    }

    fn perform_focus(&self, n: u32) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            let snap = self.snapshots.lock().get(&n).cloned().ok_or("unknown element")?;
            if snap.is_secure_field() {
                return Err("refusing to focus secure field".to_string());
            }
            let handle = self.handles.lock().get(&n).cloned().ok_or("stale element handle")?;
            ax_ffi::verify_not_stale(&snap, &handle, true)?;
            ax_ffi::set_focused(&handle, true)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = n;
            Err("macOS AX unavailable".into())
        }
    }

    fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            let snap = self.snapshots.lock().get(&n).cloned().ok_or("unknown element")?;
            if snap.is_secure_field() {
                return Err("refusing to type into secure field".to_string());
            }
            let handle = self.handles.lock().get(&n).cloned().ok_or("stale element handle")?;
            // Re-verify live role AND subrole right before typing!
            ax_ffi::verify_not_stale(&snap, &handle, true)?;
            ax_ffi::set_focused(&handle, true)?;
            ax_ffi::set_value_with_settle(&handle, text)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (n, text);
            Err("macOS AX unavailable".into())
        }
    }
}

#[cfg(target_os = "macos")]
mod ax_ffi {
    use super::{AX_ACTION_TIMEOUT_S, AX_MAX_NODES, AX_TIMEOUT_S};
    use dive_grounding::is_stale;
    use dive_protocol::{AxElement, AxLayer, Rect};
    use objc2_core_foundation::{CFArray, CFBoolean, CFString, CGPoint, CGSize};
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::ffi::c_void;
    use std::hash::{Hash, Hasher};
    use std::time::{Duration, Instant};

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        fn CFArrayCreate(
            allocator: *const c_void,
            values: *const *const c_void,
            num_values: isize,
            callbacks: *const c_void,
        ) -> *const c_void;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFHash(cf: *const c_void) -> usize;
        fn CFEqual(cf1: *const c_void, cf2: *const c_void) -> u8;
        fn CFStringGetTypeID() -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFArrayGetTypeID() -> usize;
        fn CFRetain(cf: *const c_void) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXUIElementGetTypeID() -> usize;
        fn AXValueGetTypeID() -> usize;
        fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
        fn AXUIElementCreateSystemWide() -> *mut c_void;
        fn AXUIElementSetMessagingTimeout(el: *mut c_void, timeout_s: f32) -> i32;
        fn AXUIElementCopyAttributeValue(
            el: *mut c_void,
            attr: *const c_void,
            value: *mut *const c_void,
        ) -> i32;
        fn AXUIElementCopyMultipleAttributeValues(
            el: *mut c_void,
            attributes: *const c_void,
            options: u32,
            values: *mut *const c_void,
        ) -> i32;
        fn AXUIElementSetAttributeValue(
            el: *mut c_void,
            attr: *const c_void,
            value: *const c_void,
        ) -> i32;
        fn AXUIElementPerformAction(el: *mut c_void, action: *const c_void) -> i32;
        fn AXValueGetType(value: *const c_void) -> u32;
        fn AXValueGetValue(value: *const c_void, value_type: u32, value_ptr: *mut c_void) -> bool;
    }

    const AX_VALUE_CGPOINT: u32 = 1;
    const AX_VALUE_CGSIZE: u32 = 2;
    const AX_VALUE_AX_ERROR: u32 = 5;
    const K_AX_ERROR_ATTRIBUTE_UNSUPPORTED: i32 = -25205;

    /// RAII wrapper around any `+1` CoreFoundation object pointer.
    struct OwnedCf(*const c_void);
    impl OwnedCf {
        fn type_id(&self) -> usize {
            unsafe { CFGetTypeID(self.0) }
        }
        fn as_ptr(&self) -> *const c_void {
            self.0
        }
    }
    impl Drop for OwnedCf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    /// RAII wrapper around a retained `AXUIElementRef`.
    pub struct AxRef(*mut c_void);

    unsafe impl Send for AxRef {}
    unsafe impl Sync for AxRef {}

    impl AxRef {
        pub fn from_owned(ptr: *mut c_void) -> Option<Self> {
            if ptr.is_null() || unsafe { CFGetTypeID(ptr) != AXUIElementGetTypeID() } {
                if !ptr.is_null() {
                    unsafe { CFRelease(ptr) };
                }
                return None;
            }
            unsafe { AXUIElementSetMessagingTimeout(ptr, AX_TIMEOUT_S) };
            Some(Self(ptr))
        }

        pub fn from_borrowed(ptr: *const c_void) -> Option<Self> {
            if ptr.is_null() || unsafe { CFGetTypeID(ptr) != AXUIElementGetTypeID() } {
                return None;
            }
            let retained = unsafe { CFRetain(ptr) as *mut c_void };
            unsafe { AXUIElementSetMessagingTimeout(retained, AX_TIMEOUT_S) };
            Some(Self(retained))
        }

        pub fn as_ptr(&self) -> *mut c_void {
            self.0
        }

        pub fn cf_hash(&self) -> usize {
            unsafe { CFHash(self.0) }
        }
    }

    impl Clone for AxRef {
        fn clone(&self) -> Self {
            let ptr = unsafe { CFRetain(self.0) as *mut c_void };
            Self(ptr)
        }
    }

    impl PartialEq for AxRef {
        fn eq(&self, other: &Self) -> bool {
            self.0 == other.0 || unsafe { CFEqual(self.0, other.0) != 0 }
        }
    }

    impl Eq for AxRef {}

    impl Hash for AxRef {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.cf_hash().hash(state);
        }
    }

    impl Drop for AxRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn copy_multiple_attrs(el: &AxRef, names: &[&str]) -> Option<Vec<Option<OwnedCf>>> {
        let cf_names: Vec<_> = names.iter().map(|n| CFString::from_str(n)).collect();
        let ptrs: Vec<*const c_void> =
            cf_names.iter().map(|s| (s.as_ref() as *const CFString).cast()).collect();
        let attr_arr = OwnedCf(unsafe {
            CFArrayCreate(
                std::ptr::null(),
                ptrs.as_ptr(),
                ptrs.len() as isize,
                &raw const kCFTypeArrayCallBacks,
            )
        });
        if attr_arr.as_ptr().is_null() {
            return None;
        }
        let mut out: *const c_void = std::ptr::null();
        let rc = unsafe {
            AXUIElementCopyMultipleAttributeValues(el.as_ptr(), attr_arr.as_ptr(), 0, &mut out)
        };
        if rc != 0 || out.is_null() {
            if !out.is_null() {
                unsafe { CFRelease(out) };
            }
            return None;
        }
        let values_cf = OwnedCf(out);
        if values_cf.type_id() != unsafe { CFArrayGetTypeID() } {
            return None;
        }
        let arr = unsafe { &*(values_cf.as_ptr() as *const CFArray) };
        let count = arr.count().max(0) as usize;
        if count != names.len() {
            return None;
        }
        let mut result = Vec::with_capacity(count);
        for i in 0..count {
            let item = unsafe { arr.value_at_index(i as isize) };
            if item.is_null() {
                result.push(None);
            } else {
                let retained = unsafe { CFRetain(item) };
                result.push(Some(OwnedCf(retained)));
            }
        }
        Some(result)
    }

    fn cf_as_ax_error(cf: Option<&OwnedCf>) -> Option<i32> {
        let obj = cf?;
        if obj.type_id() != unsafe { AXValueGetTypeID() } {
            return None;
        }
        if unsafe { AXValueGetType(obj.as_ptr()) } != AX_VALUE_AX_ERROR {
            return None;
        }
        let mut err: i32 = 0;
        if unsafe {
            AXValueGetValue(obj.as_ptr(), AX_VALUE_AX_ERROR, (&mut err as *mut i32).cast())
        } {
            Some(err)
        } else {
            None
        }
    }

    fn cf_as_string(cf: Option<&OwnedCf>) -> Option<String> {
        let obj = cf?;
        if obj.type_id() != unsafe { CFStringGetTypeID() } {
            return None;
        }
        let s = unsafe { &*(obj.as_ptr() as *const CFString) }.to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    fn cf_as_bool(cf: Option<&OwnedCf>) -> Option<bool> {
        let obj = cf?;
        if obj.type_id() != unsafe { CFBooleanGetTypeID() } {
            return None;
        }
        Some(unsafe { &*(obj.as_ptr() as *const CFBoolean) }.value())
    }

    fn cf_as_frame(pos_cf: Option<&OwnedCf>, size_cf: Option<&OwnedCf>) -> Option<Rect> {
        let ax_val_tid = unsafe { AXValueGetTypeID() };
        let pos = pos_cf?;
        if pos.type_id() != ax_val_tid {
            return None;
        }
        let mut pt = CGPoint::ZERO;
        if !unsafe {
            AXValueGetValue(pos.as_ptr(), AX_VALUE_CGPOINT, (&mut pt as *mut CGPoint).cast())
        } {
            return None;
        }
        let sz_obj = size_cf?;
        if sz_obj.type_id() != ax_val_tid {
            return None;
        }
        let mut sz = CGSize::ZERO;
        if !unsafe {
            AXValueGetValue(sz_obj.as_ptr(), AX_VALUE_CGSIZE, (&mut sz as *mut CGSize).cast())
        } {
            return None;
        }
        if !pt.x.is_finite()
            || !pt.y.is_finite()
            || !sz.width.is_finite()
            || !sz.height.is_finite()
            || sz.width <= 0.0
            || sz.height <= 0.0
        {
            return None;
        }
        Some(Rect::new(pt.x, pt.y, sz.width, sz.height))
    }

    fn copy_attr(el: &AxRef, name: &str) -> Option<OwnedCf> {
        let key = CFString::from_str(name);
        let mut out: *const c_void = std::ptr::null();
        let rc = unsafe {
            AXUIElementCopyAttributeValue(
                el.as_ptr(),
                (key.as_ref() as *const CFString).cast(),
                &mut out,
            )
        };
        if rc == 0 && !out.is_null() {
            Some(OwnedCf(out))
        } else {
            if !out.is_null() {
                unsafe { CFRelease(out) };
            }
            None
        }
    }

    fn attr_element(el: &AxRef, name: &str) -> Option<AxRef> {
        let cf = copy_attr(el, name)?;
        AxRef::from_borrowed(cf.as_ptr())
    }

    fn attr_string_raw(el: &AxRef, name: &str) -> Option<String> {
        let cf = copy_attr(el, name)?;
        if cf.type_id() != unsafe { CFStringGetTypeID() } {
            return None;
        }
        Some(unsafe { &*(cf.as_ptr() as *const CFString) }.to_string())
    }

    fn attr_string(el: &AxRef, name: &str) -> Option<String> {
        attr_string_raw(el, name).filter(|s| !s.is_empty())
    }

    fn attr_bool(el: &AxRef, name: &str) -> Option<bool> {
        let cf = copy_attr(el, name)?;
        if cf.type_id() != unsafe { CFBooleanGetTypeID() } {
            return None;
        }
        Some(unsafe { &*(cf.as_ptr() as *const CFBoolean) }.value())
    }

    fn attr_frame(el: &AxRef) -> Option<Rect> {
        let ax_val_tid = unsafe { AXValueGetTypeID() };
        let pos_cf = copy_attr(el, "AXPosition")?;
        if pos_cf.type_id() != ax_val_tid {
            return None;
        }
        let mut pt = CGPoint::ZERO;
        if !unsafe {
            AXValueGetValue(pos_cf.as_ptr(), AX_VALUE_CGPOINT, (&mut pt as *mut CGPoint).cast())
        } {
            return None;
        }
        let size_cf = copy_attr(el, "AXSize")?;
        if size_cf.type_id() != ax_val_tid {
            return None;
        }
        let mut sz = CGSize::ZERO;
        if !unsafe {
            AXValueGetValue(size_cf.as_ptr(), AX_VALUE_CGSIZE, (&mut sz as *mut CGSize).cast())
        } {
            return None;
        }
        if !pt.x.is_finite()
            || !pt.y.is_finite()
            || !sz.width.is_finite()
            || !sz.height.is_finite()
            || sz.width <= 0.0
            || sz.height <= 0.0
        {
            return None;
        }
        Some(Rect::new(pt.x, pt.y, sz.width, sz.height))
    }

    fn attr_children(el: &AxRef, name: &str) -> Vec<AxRef> {
        let Some(cf) = copy_attr(el, name) else {
            return Vec::new();
        };
        if cf.type_id() != unsafe { CFArrayGetTypeID() } {
            return Vec::new();
        }
        let arr = unsafe { &*(cf.as_ptr() as *const CFArray) };
        let n = arr.count().max(0);
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n {
            let child = unsafe { arr.value_at_index(i) };
            if let Some(r) = AxRef::from_borrowed(child) {
                out.push(r);
            }
        }
        out
    }

    fn is_secure_role(role: &str, subrole: Option<&str>) -> bool {
        let rl = role.to_ascii_lowercase();
        if matches!(rl.as_str(), "axsecuretextfield" | "axpasswordfield") {
            return true;
        }
        subrole.is_some_and(|sr| {
            let sl = sr.to_ascii_lowercase();
            matches!(sl.as_str(), "axsecuretextfield" | "axpasswordfield")
        })
    }

    fn normalize_role(role: &str, subrole: Option<&str>) -> String {
        if role == "AXTextField" && subrole == Some("AXSearchField") {
            "AXSearchField".to_string()
        } else {
            role.to_string()
        }
    }

    fn layer_of(role: &str, subrole: Option<&str>) -> Option<AxLayer> {
        match role {
            "AXMenu" => Some(AxLayer::Menu),
            "AXPopover" => Some(AxLayer::Popover),
            "AXSheet" => Some(AxLayer::Sheet),
            "AXDialog" => Some(AxLayer::Dialog),
            _ => match subrole {
                Some(
                    "AXDialog"
                    | "AXSystemDialog"
                    | "AXApplicationDialog"
                    | "AXApplicationAlertDialog",
                ) => Some(AxLayer::Dialog),
                _ => None,
            },
        }
    }

    fn is_kept_role(role: &str) -> bool {
        matches!(
            role,
            "AXTextField"
                | "AXTextArea"
                | "AXSearchField"
                | "AXComboBox"
                | "AXButton"
                | "AXCheckBox"
                | "AXRadioButton"
                | "AXMenuItem"
                | "AXMenuButton"
                | "AXPopUpButton"
                | "AXLink"
                | "AXDisclosureTriangle"
                | "AXMenuBarItem"
                | "AXTab"
                | "AXStaticText"
        )
    }

    struct AxQueueEntry {
        node: AxRef,
        layer: Option<AxLayer>,
        ancestor: Option<String>,
        dialog: Option<String>,
    }

    const MAX_RENDERER_AX_CACHE: usize = 256;

    fn renderer_ax_cache() -> &'static parking_lot::Mutex<HashSet<(u32, i64)>> {
        static CACHE: std::sync::OnceLock<parking_lot::Mutex<HashSet<(u32, i64)>>> =
            std::sync::OnceLock::new();
        CACHE.get_or_init(|| parking_lot::Mutex::new(HashSet::new()))
    }

    fn cache_renderer_ax(pid: u32, start_us: i64) {
        let mut cache = renderer_ax_cache().lock();
        if cache.len() >= MAX_RENDERER_AX_CACHE {
            cache.clear();
        }
        cache.insert((pid, start_us));
    }

    fn set_bool_attr(el: &AxRef, name: &str, value: bool) -> i32 {
        let _guard = ActionTimeoutGuard::new(el);
        let attr = CFString::from_str(name);
        let val = CFBoolean::new(value);
        unsafe {
            AXUIElementSetAttributeValue(
                el.as_ptr(),
                (attr.as_ref() as *const CFString).cast(),
                (val as *const CFBoolean).cast(),
            )
        }
    }

    /// Lazily activates Chromium/Electron renderer accessibility once per `(pid, start_time_us)`.
    /// Returns `true` when callers should briefly pause and re-query `AXWindows` for cold trees.
    /// Never delays already-active apps, avoids caching transient AX errors (`-25204`/`-25211`),
    /// and tolerates Chromium's `kAXErrorNotImplemented` (`-25208`) when readback confirms `true`.
    fn ensure_renderer_accessibility(app: &AxRef, pid: u32, has_windows: bool) -> bool {
        use dive_action::ProcessProbe;
        let Some(start_us) = crate::process::MacProcessProbe.start_time_us(pid) else {
            return false;
        };
        if renderer_ax_cache().lock().contains(&(pid, start_us)) {
            return false;
        }
        if attr_bool(app, "AXEnhancedUserInterface") == Some(true) {
            cache_renderer_ax(pid, start_us);
            return false;
        }
        let rc = set_bool_attr(app, "AXEnhancedUserInterface", true);
        let readback = attr_bool(app, "AXEnhancedUserInterface");
        let status = super::classify_renderer_ax_activation(rc, readback, has_windows);
        let needs_wait = status == super::RendererAxActivationStatus::NeedsDebounceWait;
        if needs_wait {
            let _ = set_bool_attr(app, "AXManualAccessibility", true);
        }
        // Do not permanently cache transient AX errors (kAXErrorCannotComplete / kAXErrorAPIDisabled).
        if !matches!(rc, -25204 | -25211) {
            cache_renderer_ax(pid, start_us);
        }
        needs_wait
    }

    pub fn collect_app_elements(pid: u32) -> (Vec<AxElement>, Vec<Rect>, HashMap<u32, AxRef>) {
        let Some(app) = AxRef::from_owned(unsafe { AXUIElementCreateApplication(pid as i32) })
        else {
            return (Vec::new(), Vec::new(), HashMap::new());
        };
        let mut secure_rects = Vec::new();
        // Fail-closed focused-element pre-check BEFORE BFS so password fields are always masked
        // even if a huge DOM exhausts `AX_TOTAL_BUDGET` mid-traversal.
        if let Some(focused) = attr_element(&app, "AXFocusedUIElement") {
            let role = attr_string(&focused, "AXRole").unwrap_or_default();
            let subrole = attr_string(&focused, "AXSubrole");
            let role_desc_secure = attr_string(&focused, "AXRoleDescription")
                .is_some_and(|rd| super::is_secure_role_description(&rd));
            if (is_secure_role(&role, subrole.as_deref()) || role_desc_secure)
                && let Some(frame) = attr_frame(&focused)
            {
                secure_rects.push(frame);
            }
        }
        let mut windows = attr_children(&app, "AXWindows");
        if ensure_renderer_accessibility(&app, pid, !windows.is_empty()) {
            // Brief settle after cold Chromium/Electron AX activation before re-querying windows.
            std::thread::sleep(Duration::from_millis(60));
            windows = attr_children(&app, "AXWindows");
        }
        // Start the BFS time budget AFTER one-time Chromium/Electron AX warm-up so cold
        // activation never immediately truncates the first scan to zero elements.
        let started = std::time::Instant::now();
        let mut transient_queue: VecDeque<AxQueueEntry> = VecDeque::new();
        let mut normal_queue: VecDeque<AxQueueEntry> = VecDeque::new();
        let mut seen: HashSet<AxRef> = HashSet::new();
        for w in windows {
            normal_queue.push_back(AxQueueEntry {
                node: w,
                layer: None,
                ancestor: None,
                dialog: None,
            });
        }
        for c in attr_children(&app, "AXChildren") {
            normal_queue.push_back(AxQueueEntry {
                node: c,
                layer: None,
                ancestor: None,
                dialog: None,
            });
        }

        const NODE_ATTRS: &[&str] = &[
            "AXRole",
            "AXSubrole",
            "AXRoleDescription",
            "AXPosition",
            "AXSize",
            "AXTitle",
            "AXDescription",
            "AXEnabled",
        ];

        let mut elements = Vec::new();
        let mut handles = HashMap::new();
        let mut visited = 0usize;
        let mut next_id = 1u32;

        while let Some(AxQueueEntry {
            node,
            layer: inherited_layer,
            ancestor: inherited_ancestor,
            dialog: inherited_dialog,
        }) = transient_queue.pop_front().or_else(|| normal_queue.pop_front())
        {
            if visited >= AX_MAX_NODES || started.elapsed() >= super::AX_TOTAL_BUDGET {
                break;
            }
            if !seen.insert(node.clone()) {
                continue;
            }
            visited += 1;

            let (role, subrole, role_desc, frame_opt, title_raw, label_raw, enabled_opt) =
                if let Some(vals) = copy_multiple_attrs(&node, NODE_ATTRS) {
                    let Some(r) = cf_as_string(vals[0].as_ref()) else {
                        continue;
                    };
                    (
                        r,
                        cf_as_string(vals[1].as_ref()),
                        cf_as_string(vals[2].as_ref()),
                        cf_as_frame(vals[3].as_ref(), vals[4].as_ref()),
                        cf_as_string(vals[5].as_ref()).filter(|s| !s.trim().is_empty()),
                        cf_as_string(vals[6].as_ref()).filter(|s| !s.trim().is_empty()),
                        cf_as_bool(vals[7].as_ref()),
                    )
                } else {
                    let Some(r) = attr_string(&node, "AXRole") else {
                        continue;
                    };
                    (
                        r,
                        attr_string(&node, "AXSubrole"),
                        attr_string(&node, "AXRoleDescription"),
                        attr_frame(&node),
                        attr_string(&node, "AXTitle").filter(|s| !s.trim().is_empty()),
                        attr_string(&node, "AXDescription").filter(|s| !s.trim().is_empty()),
                        attr_bool(&node, "AXEnabled"),
                    )
                };

            // Fail-closed password pruning: NEVER read value or descend into secure fields.
            if is_secure_role(&role, subrole.as_deref())
                || role_desc.as_deref().is_some_and(super::is_secure_role_description)
            {
                if let Some(frame) = frame_opt {
                    secure_rects.push(frame);
                }
                continue;
            }

            let own_layer = layer_of(&role, subrole.as_deref());
            let cur_layer = own_layer.or(inherited_layer);
            let reported_role = normalize_role(&role, subrole.as_deref());
            let is_dialog_or_sheet = matches!(own_layer, Some(AxLayer::Dialog | AxLayer::Sheet));
            let kept_frame = if is_kept_role(&reported_role) { frame_opt } else { None };
            let is_kept = kept_frame.is_some();
            let skip_descend = is_kept
                && matches!(
                    reported_role.as_str(),
                    "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
                );
            let children =
                if skip_descend { Vec::new() } else { attr_children(&node, "AXChildren") };

            let (title, label) = if is_kept || is_dialog_or_sheet || !children.is_empty() {
                (title_raw, label_raw)
            } else {
                (None, None)
            };
            let own_ctx = title
                .as_deref()
                .or(label.as_deref())
                .and_then(|s| super::sanitize_ax_context(s, 80));

            let next_dialog = if is_dialog_or_sheet {
                title
                    .as_deref()
                    .or(label.as_deref())
                    .and_then(|s| super::sanitize_ax_context(s, 120))
                    .or_else(|| inherited_dialog.clone())
            } else {
                inherited_dialog.clone()
            };

            if let Some(frame) = kept_frame {
                let id = next_id;
                next_id += 1;
                let ancestor = inherited_ancestor.clone().filter(|a| {
                    own_ctx.as_deref().is_none_or(|n| !n.eq_ignore_ascii_case(a))
                        && next_dialog.as_deref().is_none_or(|d| !d.eq_ignore_ascii_case(a))
                });
                let (placeholder, identifier, help) = if let Some(meta) =
                    copy_multiple_attrs(&node, &["AXPlaceholderValue", "AXIdentifier", "AXHelp"])
                {
                    (
                        cf_as_string(meta[0].as_ref()),
                        cf_as_string(meta[1].as_ref()),
                        cf_as_string(meta[2].as_ref()),
                    )
                } else {
                    (
                        attr_string(&node, "AXPlaceholderValue"),
                        attr_string(&node, "AXIdentifier"),
                        attr_string(&node, "AXHelp"),
                    )
                };
                let is_sensitive_meta = [
                    title.as_deref(),
                    label.as_deref(),
                    placeholder.as_deref(),
                    identifier.as_deref(),
                    help.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(dive_safety::is_sensitive_field);
                if is_sensitive_meta
                    && matches!(
                        reported_role.as_str(),
                        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
                    )
                {
                    // Fail closed: mask non-AXSecureTextField sensitive text inputs (OTP/API key/web
                    // password) without blacking out harmless labels like "Forgot password?" links.
                    secure_rects.push(frame);
                }
                elements.push(AxElement {
                    n: id,
                    role: reported_role.clone(),
                    title,
                    label,
                    placeholder,
                    id: identifier,
                    value: if !is_sensitive_meta
                        && matches!(
                            reported_role.as_str(),
                            "AXTextField" | "AXSearchField" | "AXStaticText"
                        ) {
                        attr_string(&node, "AXValue")
                    } else {
                        None
                    },
                    help,
                    ancestor,
                    dialog: next_dialog.clone(),
                    frame,
                    enabled: enabled_opt.unwrap_or(true),
                    layer: cur_layer,
                });
                handles.insert(id, node.clone());
                if skip_descend {
                    continue;
                }
            }

            let next_ancestor = if reported_role != "AXApplication" {
                own_ctx.or(inherited_ancestor)
            } else {
                inherited_ancestor
            };

            for child in children {
                let entry = AxQueueEntry {
                    node: child,
                    layer: cur_layer,
                    ancestor: next_ancestor.clone(),
                    dialog: next_dialog.clone(),
                };
                if cur_layer.is_some() {
                    transient_queue.push_back(entry);
                } else {
                    normal_queue.push_back(entry);
                }
            }
        }
        (elements, secure_rects, handles)
    }

    pub fn verify_not_stale(
        snapshot: &AxElement,
        live_ref: &AxRef,
        forbid_secure: bool,
    ) -> Result<(), String> {
        const VERIFY_ATTRS: &[&str] = &[
            "AXRole",
            "AXSubrole",
            "AXRoleDescription",
            "AXPosition",
            "AXSize",
            "AXTitle",
            "AXDescription",
            "AXPlaceholderValue",
            "AXIdentifier",
            "AXHelp",
            "AXEnabled",
        ];
        let (
            raw_role,
            subrole,
            role_desc,
            frame_opt,
            title,
            label,
            placeholder,
            identifier,
            help,
            enabled,
        ) = if let Some(vals) = copy_multiple_attrs(live_ref, VERIFY_ATTRS) {
            (
                cf_as_string(vals[0].as_ref()).unwrap_or_default(),
                cf_as_string(vals[1].as_ref()),
                cf_as_string(vals[2].as_ref()),
                cf_as_frame(vals[3].as_ref(), vals[4].as_ref()),
                cf_as_string(vals[5].as_ref()),
                cf_as_string(vals[6].as_ref()),
                cf_as_string(vals[7].as_ref()),
                cf_as_string(vals[8].as_ref()),
                cf_as_string(vals[9].as_ref()),
                cf_as_bool(vals[10].as_ref()).unwrap_or(true),
            )
        } else {
            (
                attr_string(live_ref, "AXRole").unwrap_or_default(),
                attr_string(live_ref, "AXSubrole"),
                attr_string(live_ref, "AXRoleDescription"),
                attr_frame(live_ref),
                attr_string(live_ref, "AXTitle"),
                attr_string(live_ref, "AXDescription"),
                attr_string(live_ref, "AXPlaceholderValue"),
                attr_string(live_ref, "AXIdentifier"),
                attr_string(live_ref, "AXHelp"),
                attr_bool(live_ref, "AXEnabled").unwrap_or(true),
            )
        };
        if forbid_secure {
            if is_secure_role(&raw_role, subrole.as_deref())
                || role_desc.as_deref().is_some_and(super::is_secure_role_description)
            {
                return Err("refusing to type into live secure field".to_string());
            }
            if [
                title.as_deref(),
                label.as_deref(),
                placeholder.as_deref(),
                identifier.as_deref(),
                help.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(dive_safety::is_sensitive_field)
            {
                return Err("refusing to interact with live sensitive field".to_string());
            }
        }
        let role = normalize_role(&raw_role, subrole.as_deref());
        let frame = frame_opt.ok_or("stale_target: missing frame")?;
        let live = AxElement {
            n: snapshot.n,
            role,
            title,
            label,
            placeholder,
            id: identifier,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame,
            enabled,
            layer: snapshot.layer,
        };
        if !live.enabled {
            return Err("element_disabled".to_string());
        }
        if is_stale(snapshot, &live) {
            return Err("stale_target".to_string());
        }
        Ok(())
    }

    struct ActionTimeoutGuard<'a>(&'a AxRef);
    impl<'a> ActionTimeoutGuard<'a> {
        fn new(el: &'a AxRef) -> Self {
            unsafe { AXUIElementSetMessagingTimeout(el.as_ptr(), AX_ACTION_TIMEOUT_S) };
            Self(el)
        }
    }
    impl Drop for ActionTimeoutGuard<'_> {
        fn drop(&mut self) {
            unsafe { AXUIElementSetMessagingTimeout(self.0.as_ptr(), AX_TIMEOUT_S) };
        }
    }

    pub fn perform_action(el: &AxRef, action: &str) -> Result<(), String> {
        let _guard = ActionTimeoutGuard::new(el);
        let act = CFString::from_str(action);
        let rc = unsafe {
            AXUIElementPerformAction(el.as_ptr(), (act.as_ref() as *const CFString).cast())
        };
        if rc == 0 { Ok(()) } else { Err(format!("AXPerformAction({action}) failed: {rc}")) }
    }

    const K_AX_ERROR_NO_VALUE: i32 = -25212;

    /// Returns `Ok(Some(true))` if the system-wide focused AX element is secure or sensitive,
    /// `Ok(Some(false))` if confirmed non-secure, `Ok(None)` if no element reports focus,
    /// and `Err(...)` on any AX error (fail closed).
    pub fn focused_element_is_secure() -> Result<Option<bool>, String> {
        let sys_ptr = unsafe { AXUIElementCreateSystemWide() };
        let Some(sys) = AxRef::from_owned(sys_ptr) else {
            return Err("AXUIElementCreateSystemWide failed".to_string());
        };
        let attr = CFString::from_str("AXFocusedUIElement");
        let mut out: *const c_void = std::ptr::null();
        let rc = unsafe {
            AXUIElementCopyAttributeValue(
                sys.as_ptr(),
                (attr.as_ref() as *const CFString).cast(),
                &mut out,
            )
        };
        if rc == K_AX_ERROR_NO_VALUE {
            if !out.is_null() {
                unsafe { CFRelease(out) };
            }
            return Ok(None);
        }
        if rc != 0 || out.is_null() {
            if !out.is_null() {
                unsafe { CFRelease(out) };
            }
            return Err(format!("AXFocusedUIElement query failed: {rc}"));
        }
        let Some(focused) = AxRef::from_owned(out as *mut c_void) else {
            return Err("AXFocusedUIElement returned non-element".to_string());
        };
        const FOCUS_ATTRS: &[&str] = &[
            "AXRole",
            "AXSubrole",
            "AXRoleDescription",
            "AXTitle",
            "AXDescription",
            "AXPlaceholderValue",
            "AXIdentifier",
            "AXHelp",
        ];
        if let Some(vals) = copy_multiple_attrs(&focused, FOCUS_ATTRS) {
            // Fail closed on any AXError sentinel inside the batch except attribute-unsupported
            // or no-value (per AXUIElement.h, `options = 0` encodes per-slot errors as AXValue).
            for (i, item) in vals.iter().enumerate() {
                if let Some(err) = cf_as_ax_error(item.as_ref())
                    && err != K_AX_ERROR_ATTRIBUTE_UNSUPPORTED
                    && err != K_AX_ERROR_NO_VALUE
                {
                    return Err(format!(
                        "AXFocusedUIElement attribute {} failed: {err}",
                        FOCUS_ATTRS[i]
                    ));
                }
            }
            let raw_role = cf_as_string(vals[0].as_ref()).unwrap_or_default();
            let subrole = cf_as_string(vals[1].as_ref());
            if is_secure_role(&raw_role, subrole.as_deref()) {
                return Ok(Some(true));
            }
            if cf_as_string(vals[2].as_ref())
                .as_deref()
                .is_some_and(super::is_secure_role_description)
            {
                return Ok(Some(true));
            }
            for item in &vals[3..] {
                if let Some(val) = cf_as_string(item.as_ref())
                    && dive_safety::is_sensitive_field(&val)
                {
                    return Ok(Some(true));
                }
            }
            return Ok(Some(false));
        }
        let raw_role = attr_string(&focused, "AXRole").unwrap_or_default();
        let subrole = attr_string(&focused, "AXSubrole");
        if is_secure_role(&raw_role, subrole.as_deref()) {
            return Ok(Some(true));
        }
        if attr_string(&focused, "AXRoleDescription")
            .as_deref()
            .is_some_and(super::is_secure_role_description)
        {
            return Ok(Some(true));
        }
        for key in ["AXTitle", "AXDescription", "AXPlaceholderValue", "AXIdentifier", "AXHelp"] {
            if let Some(val) = attr_string(&focused, key)
                && dive_safety::is_sensitive_field(&val)
            {
                return Ok(Some(true));
            }
        }
        Ok(Some(false))
    }

    pub fn set_focused(el: &AxRef, focused: bool) -> Result<(), String> {
        let _guard = ActionTimeoutGuard::new(el);
        let attr = CFString::from_str("AXFocused");
        let val = CFBoolean::new(focused);
        let rc = unsafe {
            AXUIElementSetAttributeValue(
                el.as_ptr(),
                (attr.as_ref() as *const CFString).cast(),
                (val as *const CFBoolean).cast(),
            )
        };
        if rc == 0 { Ok(()) } else { Err(format!("AXSetFocused failed: {rc}")) }
    }

    /// Sets `AXValue` and polls every 10ms up to 200ms so async Electron/Chromium DOMs commit.
    /// Fails loudly (without logging raw text) if the readback still disagrees after settle.
    pub fn set_value_with_settle(el: &AxRef, text: &str) -> Result<(), String> {
        let _guard = ActionTimeoutGuard::new(el);
        let attr = CFString::from_str("AXValue");
        let val = CFString::from_str(text);
        let rc = unsafe {
            AXUIElementSetAttributeValue(
                el.as_ptr(),
                (attr.as_ref() as *const CFString).cast(),
                (val.as_ref() as *const CFString).cast(),
            )
        };
        if rc != 0 {
            return Err(format!("AXSetValue failed: {rc}"));
        }
        let deadline = Instant::now() + Duration::from_millis(200);
        let mut last_read = None;
        while Instant::now() < deadline {
            let cur = attr_string_raw(el, "AXValue");
            if super::verify_value_settled(cur.as_deref(), text).is_ok() {
                return Ok(());
            }
            last_read = cur;
            std::thread::sleep(Duration::from_millis(10));
        }
        super::verify_value_settled(last_read.as_deref(), text)
    }
}

/// Returns `true` when an accessibility `AXRoleDescription` indicates a secure/password input
/// across all 5 supported macOS UI locales (`en`, `zh-CN`, `ja`, `es`, `ko`).
pub fn is_secure_role_description(role_desc: &str) -> bool {
    let low = role_desc.to_lowercase();
    [
        "secure",
        "password",
        "安全文本",
        "密码",
        "安全なテキスト",
        "パスワード",
        "campo de texto seguro",
        "contraseña",
        "보안 텍스트",
        "암호",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

/// Verifies `AXValue` readback matched the expected string without leaking raw typed text.
/// Normalizes `\r\n` to `\n` so native line-ending conversions do not trigger false failures.
pub fn verify_value_settled(readback: Option<&str>, expected: &str) -> Result<(), String> {
    let exp_norm = expected.replace("\r\n", "\n");
    match readback {
        Some(actual) if actual.replace("\r\n", "\n") == exp_norm => Ok(()),
        Some(actual) => Err(format!(
            "AXSetValue did not persist after 200ms settle (expected {} chars, got {} chars)",
            expected.chars().count(),
            actual.chars().count()
        )),
        None => Err("AXSetValue readback unavailable after 200ms settle".to_string()),
    }
}

/// macOS error code returned by Chromium after accepting `AXEnhancedUserInterface`.
pub const AX_ERROR_NOT_IMPLEMENTED: i32 = -25208;

/// Classification of renderer accessibility activation (`AXEnhancedUserInterface` /
/// `AXManualAccessibility`) on Chromium/Electron apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererAxActivationStatus {
    /// Already enabled or tree exposes readable elements.
    AlreadyActive,
    /// Setter reported success or Chromium's `-25208`, and live readback confirmed `true`.
    ActivatedAfterReadback,
    /// Setter accepted or returned ambiguous state; caller may retry/try `AXManualAccessibility`.
    NeedsDebounceWait,
    /// Platform/app does not support renderer accessibility activation.
    Unsupported,
}

/// Pure cross-host classifier for Chromium/Electron AX activation.
/// Tolerates `kAXErrorNotImplemented` (`-25208`) only when live readback confirms `Some(true)`.
pub fn classify_renderer_ax_activation(
    setter_rc: i32,
    readback: Option<bool>,
    has_readable_tree: bool,
) -> RendererAxActivationStatus {
    if readback == Some(true) {
        return if setter_rc == 0 || setter_rc == AX_ERROR_NOT_IMPLEMENTED {
            RendererAxActivationStatus::ActivatedAfterReadback
        } else {
            RendererAxActivationStatus::AlreadyActive
        };
    }
    if setter_rc == 0 {
        return RendererAxActivationStatus::NeedsDebounceWait;
    }
    if has_readable_tree {
        return RendererAxActivationStatus::AlreadyActive;
    }
    RendererAxActivationStatus::Unsupported
}

#[cfg(test)]
mod settle_tests {
    use super::{
        AX_ERROR_NOT_IMPLEMENTED, RendererAxActivationStatus, classify_renderer_ax_activation,
        sanitize_ax_context, verify_value_settled,
    };

    #[test]
    fn classifies_chromium_and_electron_renderer_ax_activation() {
        // Chromium returns -25208 even after enabling AXEnhancedUserInterface.
        assert_eq!(
            classify_renderer_ax_activation(AX_ERROR_NOT_IMPLEMENTED, Some(true), false),
            RendererAxActivationStatus::ActivatedAfterReadback
        );
        // Contradictory readback must NOT claim activation.
        assert_eq!(
            classify_renderer_ax_activation(AX_ERROR_NOT_IMPLEMENTED, Some(false), false),
            RendererAxActivationStatus::Unsupported
        );
        // Electron readable tree with missing/false getter stays usable.
        assert_eq!(
            classify_renderer_ax_activation(AX_ERROR_NOT_IMPLEMENTED, None, true),
            RendererAxActivationStatus::AlreadyActive
        );
        // Setter rc=0 with pending readback signals debounce/manual follow-up.
        assert_eq!(
            classify_renderer_ax_activation(0, Some(false), true),
            RendererAxActivationStatus::NeedsDebounceWait
        );
        assert_eq!(
            classify_renderer_ax_activation(0, Some(true), true),
            RendererAxActivationStatus::ActivatedAfterReadback
        );
        assert_eq!(
            classify_renderer_ax_activation(0, None, false),
            RendererAxActivationStatus::NeedsDebounceWait
        );
        assert_eq!(
            classify_renderer_ax_activation(-25204, None, false),
            RendererAxActivationStatus::Unsupported
        );
        assert_eq!(
            classify_renderer_ax_activation(-1, Some(true), false),
            RendererAxActivationStatus::AlreadyActive
        );
    }

    #[test]
    fn verify_value_settled_catches_uncommitted_writes_without_leaking_text() {
        assert!(verify_value_settled(Some("hello"), "hello").is_ok());
        // Clearing a field (`""`) must succeed when raw readback returns `Some("")`.
        assert!(verify_value_settled(Some(""), "").is_ok());
        // Native CRLF -> LF normalization must succeed.
        assert!(verify_value_settled(Some("a\nb"), "a\r\nb").is_ok());
        let mismatch = verify_value_settled(Some("secret-old"), "secret-new").unwrap_err();
        assert!(!mismatch.contains("secret"));
        assert!(mismatch.contains("expected 10 chars, got 10 chars"));
        let missing = verify_value_settled(None, "secret-new").unwrap_err();
        assert!(!missing.contains("secret"));
    }

    #[test]
    fn sanitize_ax_context_strips_controls_quotes_and_truncates_cjk() {
        assert_eq!(
            sanitize_ax_context(
                "  Confirm\n\t\"Delete\x07\u{2028}Row\" 'x' <y>\u{202E}\u{200B}  ",
                80
            )
            .as_deref(),
            Some("Confirm Delete Row x y")
        );
        assert_eq!(sanitize_ax_context("确认删除文件确认", 4).as_deref(), Some("确认删除"));
        assert_eq!(sanitize_ax_context(" \n\t\x00\u{200B}\u{FEFF} ", 80), None);
        assert_eq!(sanitize_ax_context("hello", 0), None);
    }

    #[test]
    fn recognizes_localized_secure_role_descriptions() {
        assert!(super::is_secure_role_description("secure text field"));
        assert!(super::is_secure_role_description("安全文本栏"));
        assert!(super::is_secure_role_description("安全なテキストフィールド"));
        assert!(super::is_secure_role_description("campo de texto seguro"));
        assert!(super::is_secure_role_description("보안 텍스트 필드"));
        assert!(!super::is_secure_role_description("search text field"));
    }
}
