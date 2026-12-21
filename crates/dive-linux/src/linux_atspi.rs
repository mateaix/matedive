//! Live pure-Rust Linux AT-SPI2 accessibility backend via `zbus` on a dedicated Tokio worker.
//!
//! Connects to `org.a11y.Bus` (`/org/a11y/bus`, `GetAddress`) -> private a11y bus, enforces
//! strict traversal bounds (`MAX_ELEMENTS = 150`, `MAX_DEPTH = 10`, `MAX_NODES = 1_500`),
//! applies `atspi.rs` multi-toolkit role 40/61/79 privacy rules (never reading text values from
//! password/sensitive controls), verifies live state before `DoAction(0)` / `GrabFocus()` /
//! `SetTextContents()`, classifies `NoReply` errors as `DeliveryPhase::InFlight`
//! (`DeliveredUnverified`), and shares `secure_rects` with capture backends & `AppState`.

use crate::atspi::{
    ATSPI_ROLE_ENTRY, ATSPI_ROLE_PASSWORD_TEXT, ATSPI_ROLE_TEXT, classify_atspi_write_outcome,
    is_atspi_secure, is_atspi_writable, suppress_atspi_readback_echo,
};
use dive_action::{AccessibilityBackend, DeliveryOutcome, DeliveryPhase};
use dive_capture::CaptureScope;
use dive_protocol::{AxElement, Rect};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use zbus::address::Address;
use zbus::connection::Builder as ConnBuilder;
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, Proxy};
use zbus::{Connection, OwnedObjectPath};

const MAX_ELEMENTS: usize = 150;
const MAX_DEPTH: usize = 10;
const MAX_NODES_VISITED: usize = 1_500;
const ATSPI_TIMEOUT: Duration = Duration::from_secs(3);

// Standard AT-SPI2 `AtspiStateType` bit indices (word 0 / word 1 in `GetState() -> Vec<u32>`).
const ATSPI_STATE_ACTIVE: u32 = 1 << 1;
const ATSPI_STATE_EDITABLE: u32 = 1 << 7;
const ATSPI_STATE_ENABLED: u32 = 1 << 8;
const ATSPI_STATE_FOCUSED: u32 = 1 << 12;
const ATSPI_STATE_SENSITIVE: u32 = 1 << 24;
const ATSPI_STATE_SHOWING: u32 = 1 << 25;
// Word 1 bits (AT-SPI2 >= 2.16; `READ_ONLY` is state index 43 -> word1 bit 11).
const ATSPI_STATE_W1_READ_ONLY: u32 = 1 << (43 - 32);

const DESKTOP_COORDS: u32 = 0;
const LINUX_TYPE_CHAR_LIMIT: usize = 1_000;
const FOCUSED_NOT_FOUND_ERR: &str = "focused AT-SPI2 element not found; failing closed";

struct CachedNode {
    dest: String,
    path: String,
    role_id: u32,
    is_secure: bool,
    read_only: bool,
}

enum AtspiRequest {
    Snapshot {
        scope: CaptureScope,
        reply: mpsc::Sender<Result<(Vec<AxElement>, Vec<Rect>), String>>,
    },
    IsFocusedSecure {
        reply: mpsc::Sender<Result<bool, String>>,
    },
    Press {
        n: u32,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Focus {
        n: u32,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Type {
        n: u32,
        text: String,
        reply: mpsc::Sender<Result<(), String>>,
    },
}

fn atspi_role_name(role_id: u32) -> &'static str {
    match role_id {
        ATSPI_ROLE_PASSWORD_TEXT => "password",
        ATSPI_ROLE_TEXT | ATSPI_ROLE_ENTRY => "textfield",
        43 | 62 => "button", // ATSPI_ROLE_PUSH_BUTTON / ATSPI_ROLE_TOGGLE_BUTTON
        7 => "checkbox",     // ATSPI_ROLE_CHECK_BOX
        11 => "combobox",    // ATSPI_ROLE_COMBO_BOX
        88 => "link",        // ATSPI_ROLE_LINK
        8 | 34 | 45 => "menuitem", // CHECK_MENU_ITEM / MENU_ITEM / RADIO_MENU_ITEM
        44 => "radiobutton", // ATSPI_ROLE_RADIO_BUTTON
        36 => "tab",         // ATSPI_ROLE_PAGE_TAB
        16 => "dialog",      // ATSPI_ROLE_DIALOG
        _ => "other",
    }
}

/// Allowlist of unambiguous D-Bus pre-delivery errors that guarantee the target never executed
/// the RPC. Everything else (including `NoReply`, timeouts, disconnects, and unknown transport
/// errors) is treated as `DeliveryPhase::InFlight` so callers never blindly double-type.
fn is_unambiguous_before_send_error(msg: &str) -> bool {
    [
        "ServiceUnknown",
        "NameHasNoOwner",
        "UnknownObject",
        "UnknownInterface",
        "UnknownMethod",
        "AccessDenied",
        "InvalidArgs",
    ]
    .iter()
    .any(|needle| msg.contains(needle))
}

fn is_attr_unsupported_error(msg: &str) -> bool {
    msg.contains("UnknownMethod") || msg.contains("NotSupported") || msg.contains("InvalidArgs")
}

async fn uncached_proxy<'a>(
    conn: &'a Connection,
    dest: &'a str,
    path: &'a str,
    iface: &'a str,
) -> Result<Proxy<'a>, String> {
    ProxyBuilder::<Proxy<'a>>::new(conn)
        .destination(dest)
        .path(path)
        .interface(iface)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(|e| format!("AT-SPI2 {iface} proxy failed: {e}"))
}

async fn connect_a11y_bus() -> Result<Connection, String> {
    let session =
        Connection::session().await.map_err(|e| format!("D-Bus session connect failed: {e}"))?;
    let bus_proxy = uncached_proxy(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus")
        .await
        .map_err(|e| format!("org.a11y.Bus proxy failed: {e}"))?;
    let addr_str: String = bus_proxy
        .call("GetAddress", &())
        .await
        .map_err(|e| format!("org.a11y.Bus.GetAddress failed: {e}"))?;
    let addr: Address =
        addr_str.parse().map_err(|e| format!("invalid AT-SPI2 bus address: {e}"))?;
    ConnBuilder::address(addr).build().await.map_err(|e| format!("AT-SPI2 bus connect failed: {e}"))
}

async fn get_proxy_state(proxy: &Proxy<'_>) -> Result<(u32, u32), String> {
    let states: Vec<u32> =
        proxy.call("GetState", &()).await.map_err(|e| format!("AT-SPI2 GetState failed: {e}"))?;
    let w0 = states.first().copied().unwrap_or(0);
    let w1 = states.get(1).copied().unwrap_or(0);
    Ok((w0, w1))
}

async fn get_proxy_role(proxy: &Proxy<'_>) -> Result<u32, String> {
    proxy.call("GetRole", &()).await.map_err(|e| format!("AT-SPI2 GetRole failed: {e}"))
}

async fn get_proxy_prop_str(proxy: &Proxy<'_>, prop: &str) -> Option<String> {
    let val: String = proxy.get_property(prop).await.ok()?;
    let trimmed = val.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
}

async fn get_proxy_children(proxy: &Proxy<'_>) -> Vec<(String, String)> {
    let Ok(children): Result<Vec<(String, OwnedObjectPath)>, _> =
        proxy.call("GetChildren", &()).await
    else {
        return Vec::new();
    };
    children.into_iter().map(|(d, p)| (d, p.to_string())).collect()
}

/// Checks AT-SPI2 attributes for password markers. Only unambiguous unsupported-method errors
/// yield `Ok(false)`; transient D-Bus/timeout errors fail closed as `Err`.
async fn get_proxy_is_password_attr(proxy: &Proxy<'_>) -> Result<bool, String> {
    match proxy.call::<_, _, HashMap<String, String>>("GetAttributes", &()).await {
        Ok(attrs) => Ok(["text-input-type", "html-input-type", "type"]
            .into_iter()
            .any(|k| attrs.get(k).is_some_and(|v| v.trim().eq_ignore_ascii_case("password")))),
        Err(e) => {
            let msg = e.to_string();
            if is_attr_unsupported_error(&msg) {
                Ok(false)
            } else {
                Err(format!("AT-SPI2 GetAttributes failed: {msg}"))
            }
        }
    }
}

async fn get_node_extents(conn: &Connection, dest: &str, path: &str) -> Option<Rect> {
    let proxy = uncached_proxy(conn, dest, path, "org.a11y.atspi.Component").await.ok()?;
    let (x, y, w, h): (i32, i32, i32, i32) =
        proxy.call("GetExtents", &(DESKTOP_COORDS,)).await.ok()?;
    if w > 0 && h > 0 {
        Some(Rect::new(f64::from(x), f64::from(y), f64::from(w), f64::from(h)))
    } else {
        None
    }
}

async fn get_node_children(conn: &Connection, dest: &str, path: &str) -> Vec<(String, String)> {
    let Ok(proxy) = uncached_proxy(conn, dest, path, "org.a11y.atspi.Accessible").await else {
        return Vec::new();
    };
    get_proxy_children(&proxy).await
}

async fn get_sender_pid(conn: &Connection, dest: &str) -> Option<u32> {
    let proxy = uncached_proxy(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await
    .ok()?;
    proxy.call::<_, _, u32>("GetConnectionUnixProcessID", &(dest,)).await.ok()
}

struct LiveNodeState {
    role_id: u32,
    w0: u32,
    w1: u32,
    is_pwd_attr: bool,
    name: Option<String>,
    desc: Option<String>,
}

async fn inspect_live_node(conn: &Connection, node: &CachedNode) -> Result<LiveNodeState, String> {
    let ax_proxy =
        uncached_proxy(conn, &node.dest, &node.path, "org.a11y.atspi.Accessible").await?;
    let role_id = get_proxy_role(&ax_proxy).await?;
    let (w0, w1) = get_proxy_state(&ax_proxy).await?;
    let is_pwd_attr = get_proxy_is_password_attr(&ax_proxy).await?;
    let name = get_proxy_prop_str(&ax_proxy, "Name").await;
    let desc = get_proxy_prop_str(&ax_proxy, "Description").await;
    Ok(LiveNodeState { role_id, w0, w1, is_pwd_attr, name, desc })
}

async fn get_node_text_safe(conn: &Connection, dest: &str, path: &str) -> Option<String> {
    let proxy = uncached_proxy(conn, dest, path, "org.a11y.atspi.Text").await.ok()?;
    let text: String = proxy.call("GetText", &(0i32, -1i32)).await.ok()?;
    Some(text)
}

async fn snapshot_atspi(
    conn: &Connection,
    scope: CaptureScope,
    cache: &mut HashMap<u32, CachedNode>,
) -> Result<(Vec<AxElement>, Vec<Rect>), String> {
    cache.clear();
    if let CaptureScope::Private(binding) = scope {
        use dive_action::ProcessProbe;
        let live_start = crate::x11_backend::LiveLinuxProcessProbe.start_time_us(binding.pid);
        if live_start != Some(binding.start_time_us) {
            return Err(format!(
                "target pid {} is dead or identity changed (PID reused)",
                binding.pid
            ));
        }
    }
    let apps =
        get_node_children(conn, "org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root").await;
    let own_pid = std::process::id();

    let mut roots: Vec<(String, String)> = Vec::new();
    for (dest, path) in apps {
        let app_pid = get_sender_pid(conn, dest.as_str()).await;
        if app_pid == Some(own_pid) {
            continue;
        }
        if let CaptureScope::Private(binding) = scope
            && app_pid != Some(binding.pid)
        {
            continue;
        }
        roots.push((dest, path));
    }

    let mut elements = Vec::new();
    let mut secure_rects = Vec::new();
    let mut stack: Vec<(String, String, usize)> =
        roots.into_iter().map(|(d, p)| (d, p, 0)).collect();
    let mut visited = 0usize;
    let mut next_id = 1u32;

    while let Some((dest, path, depth)) = stack.pop() {
        if visited >= MAX_NODES_VISITED || elements.len() >= MAX_ELEMENTS {
            break;
        }
        visited += 1;
        let Ok(ax_proxy) = uncached_proxy(conn, &dest, &path, "org.a11y.atspi.Accessible").await
        else {
            continue;
        };
        let Ok(role_id) = get_proxy_role(&ax_proxy).await else {
            continue;
        };
        let Ok((w0, w1)) = get_proxy_state(&ax_proxy).await else {
            continue;
        };
        let bounds = get_node_extents(conn, &dest, &path).await;
        let Ok(is_pwd_attr) = get_proxy_is_password_attr(&ax_proxy).await else {
            // Fail closed: mask and refuse to descend when password attributes cannot be checked.
            if let Some(r) = bounds {
                secure_rects.push(r);
            }
            continue;
        };
        let name = get_proxy_prop_str(&ax_proxy, "Name").await;
        let desc = get_proxy_prop_str(&ax_proxy, "Description").await;
        let secure = is_atspi_secure(role_id, is_pwd_attr, name.as_deref(), desc.as_deref());

        if secure {
            if let Some(r) = bounds {
                secure_rects.push(r);
            }
            // Privacy invariant: NEVER descend into or read values from secure AT-SPI2 nodes.
            continue;
        }

        let showing = (w0 & ATSPI_STATE_SHOWING) != 0;
        let role_label = atspi_role_name(role_id);
        if showing
            && let Some(frame) = bounds
            && role_label != "other"
        {
            let enabled = (w0 & (ATSPI_STATE_ENABLED | ATSPI_STATE_SENSITIVE))
                == (ATSPI_STATE_ENABLED | ATSPI_STATE_SENSITIVE);
            let read_only = (w1 & ATSPI_STATE_W1_READ_ONLY) != 0;
            let n = next_id;
            next_id = next_id.saturating_add(1);
            elements.push(AxElement {
                n,
                role: role_label.to_string(),
                title: name.clone(),
                label: name,
                placeholder: None,
                id: None,
                value: None, // Never dump field text into AX snapshots.
                help: desc,
                ancestor: None,
                dialog: None,
                frame,
                enabled,
                layer: None,
            });
            cache.insert(
                n,
                CachedNode {
                    dest: dest.clone(),
                    path: path.clone(),
                    role_id,
                    is_secure: false,
                    read_only,
                },
            );
        }

        if depth < MAX_DEPTH {
            let children = get_proxy_children(&ax_proxy).await;
            for (cd, cp) in children.into_iter().rev() {
                stack.push((cd, cp, depth + 1));
            }
        }
    }

    Ok((elements, secure_rects))
}

async fn check_focused_secure(conn: &Connection) -> Result<bool, String> {
    let apps =
        get_node_children(conn, "org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root").await;
    let mut stack: Vec<(String, String, usize)> =
        apps.into_iter().map(|(d, p)| (d, p, 0)).collect();
    let mut visited = 0usize;

    let mut saw_state_err = false;
    while let Some((dest, path, depth)) = stack.pop() {
        if visited >= MAX_NODES_VISITED {
            break;
        }
        visited += 1;
        let Ok(ax_proxy) = uncached_proxy(conn, &dest, &path, "org.a11y.atspi.Accessible").await
        else {
            saw_state_err = true;
            continue;
        };
        let Ok((w0, _w1)) = get_proxy_state(&ax_proxy).await else {
            saw_state_err = true;
            continue;
        };
        if (w0 & ATSPI_STATE_FOCUSED) != 0 {
            let role_id = get_proxy_role(&ax_proxy).await?;
            let is_pwd_attr = get_proxy_is_password_attr(&ax_proxy).await?;
            let name = get_proxy_prop_str(&ax_proxy, "Name").await;
            let desc = get_proxy_prop_str(&ax_proxy, "Description").await;
            let secure = is_atspi_secure(role_id, is_pwd_attr, name.as_deref(), desc.as_deref());
            if secure {
                return Ok(true);
            }
            if saw_state_err {
                return Err(
                    "AT-SPI2 focus check incomplete due to unreachable node; failing closed"
                        .to_string(),
                );
            }
            return Ok(false);
        }
        // Only prune inactive top-level windows at depth == 1; intermediate containers inside an
        // active window do not carry ATSPI_STATE_ACTIVE.
        if depth < MAX_DEPTH && (depth != 1 || (w0 & ATSPI_STATE_ACTIVE) != 0) {
            let children = get_proxy_children(&ax_proxy).await;
            for (cd, cp) in children.into_iter().rev() {
                stack.push((cd, cp, depth + 1));
            }
        }
    }
    Err(FOCUSED_NOT_FOUND_ERR.to_string())
}

fn run_worker(rx: mpsc::Receiver<AtspiRequest>) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return;
    };
    let mut conn_opt: Option<Connection> = None;
    let mut cache: HashMap<u32, CachedNode> = HashMap::new();

    while let Ok(req) = rx.recv() {
        if conn_opt.is_none() {
            match rt
                .block_on(async { tokio::time::timeout(ATSPI_TIMEOUT, connect_a11y_bus()).await })
            {
                Ok(Ok(c)) => conn_opt = Some(c),
                _ => {
                    let err = "AT-SPI2 D-Bus connection unavailable".to_string();
                    match req {
                        AtspiRequest::Snapshot { reply, .. } => {
                            cache.clear();
                            let _ = reply.send(Err(err));
                        }
                        AtspiRequest::IsFocusedSecure { reply } => {
                            let _ = reply.send(Err(err));
                        }
                        AtspiRequest::Press { reply, .. }
                        | AtspiRequest::Focus { reply, .. }
                        | AtspiRequest::Type { reply, .. } => {
                            let _ = reply.send(Err(err));
                        }
                    }
                    continue;
                }
            }
        }
        let conn = conn_opt.as_ref().expect("connected above");

        match req {
            AtspiRequest::Snapshot { scope, reply } => {
                let res = rt.block_on(async {
                    tokio::time::timeout(ATSPI_TIMEOUT, snapshot_atspi(conn, scope, &mut cache))
                        .await
                        .map_err(|_| "AT-SPI2 snapshot timed out".to_string())?
                });
                if res.is_err() {
                    cache.clear();
                    conn_opt = None;
                }
                let _ = reply.send(res);
            }
            AtspiRequest::IsFocusedSecure { reply } => {
                let res = rt.block_on(async {
                    tokio::time::timeout(ATSPI_TIMEOUT, check_focused_secure(conn))
                        .await
                        .map_err(|_| "AT-SPI2 focused check timed out".to_string())?
                });
                if let Err(ref e) = res
                    && e != FOCUSED_NOT_FOUND_ERR
                {
                    conn_opt = None;
                }
                let _ = reply.send(res);
            }
            AtspiRequest::Press { n, reply } => {
                let res = rt.block_on(async {
                    tokio::time::timeout(ATSPI_TIMEOUT, async {
                        let node = cache
                            .get(&n)
                            .ok_or_else(|| format!("unknown or stale AT-SPI2 element #{n}"))?;
                        if node.is_secure {
                            return Err("refusing to press secure AT-SPI2 node".to_string());
                        }
                        let live = inspect_live_node(conn, node).await?;
                        if is_atspi_secure(
                            live.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        ) || is_atspi_secure(
                            node.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        ) || (live.w0 & (ATSPI_STATE_ENABLED | ATSPI_STATE_SENSITIVE))
                            != (ATSPI_STATE_ENABLED | ATSPI_STATE_SENSITIVE)
                        {
                            return Err(format!("AT-SPI2 element #{n} is disabled or secure"));
                        }
                        let proxy = uncached_proxy(
                            conn,
                            node.dest.as_str(),
                            node.path.as_str(),
                            "org.a11y.atspi.Action",
                        )
                        .await?;
                        let ok: bool = proxy
                            .call("DoAction", &(0i32,))
                            .await
                            .map_err(|e| format!("AT-SPI2 DoAction failed: {e}"))?;
                        if ok { Ok(()) } else { Err("AT-SPI2 DoAction returned false".to_string()) }
                    })
                    .await
                    .map_err(|_| "AT-SPI2 press timed out".to_string())?
                });
                let _ = reply.send(res);
            }
            AtspiRequest::Focus { n, reply } => {
                let res = rt.block_on(async {
                    tokio::time::timeout(ATSPI_TIMEOUT, async {
                        let node = cache
                            .get(&n)
                            .ok_or_else(|| format!("unknown or stale AT-SPI2 element #{n}"))?;
                        if node.is_secure {
                            return Err("refusing to focus secure AT-SPI2 node".to_string());
                        }
                        let live = inspect_live_node(conn, node).await?;
                        if is_atspi_secure(
                            live.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        ) || is_atspi_secure(
                            node.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        ) {
                            return Err("refusing to focus secure AT-SPI2 node".to_string());
                        }
                        let proxy = uncached_proxy(
                            conn,
                            node.dest.as_str(),
                            node.path.as_str(),
                            "org.a11y.atspi.Component",
                        )
                        .await?;
                        let ok: bool = proxy
                            .call("GrabFocus", &())
                            .await
                            .map_err(|e| format!("AT-SPI2 GrabFocus failed: {e}"))?;
                        if ok {
                            Ok(())
                        } else {
                            Err("AT-SPI2 GrabFocus returned false".to_string())
                        }
                    })
                    .await
                    .map_err(|_| "AT-SPI2 focus timed out".to_string())?
                });
                let _ = reply.send(res);
            }
            AtspiRequest::Type { n, text, reply } => {
                let res = rt.block_on(async {
                    tokio::time::timeout(ATSPI_TIMEOUT, async {
                        if text.chars().count() > LINUX_TYPE_CHAR_LIMIT {
                            return Err(format!(
                                "AT-SPI2 type exceeds {LINUX_TYPE_CHAR_LIMIT}-char limit"
                            ));
                        }
                        let node = cache
                            .get(&n)
                            .ok_or_else(|| format!("unknown or stale AT-SPI2 element #{n}"))?;
                        if node.is_secure {
                            return Err("refusing to type into secure AT-SPI2 node".to_string());
                        }
                        let live = inspect_live_node(conn, node).await?;
                        if is_atspi_secure(
                            live.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        ) || is_atspi_secure(
                            node.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        ) {
                            return Err("refusing to type into secure AT-SPI2 node".to_string());
                        }
                        if !is_atspi_writable(
                            (live.w0 & ATSPI_STATE_EDITABLE) != 0,
                            node.read_only || (live.w1 & ATSPI_STATE_W1_READ_ONLY) != 0,
                        ) {
                            return Err(format!("AT-SPI2 element #{n} is not writable"));
                        }
                        let suppress_echo = suppress_atspi_readback_echo(
                            live.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        ) || suppress_atspi_readback_echo(
                            node.role_id,
                            live.is_pwd_attr,
                            live.name.as_deref(),
                            live.desc.as_deref(),
                        );
                        let before = if suppress_echo {
                            None
                        } else {
                            get_node_text_safe(conn, &node.dest, &node.path).await
                        };
                        let proxy = uncached_proxy(
                            conn,
                            node.dest.as_str(),
                            node.path.as_str(),
                            "org.a11y.atspi.EditableText",
                        )
                        .await?;
                        let call_res: Result<bool, _> =
                            proxy.call("SetTextContents", &(text.as_str(),)).await;
                        match call_res {
                            Ok(true) => {
                                let after = if suppress_echo {
                                    None
                                } else {
                                    get_node_text_safe(conn, &node.dest, &node.path).await
                                };
                                match classify_atspi_write_outcome(
                                    DeliveryPhase::InFlight,
                                    None,
                                    &text,
                                    before.as_deref(),
                                    after.as_deref(),
                                    suppress_echo,
                                ) {
                                    DeliveryOutcome::NotDelivered => {
                                        Err("AT-SPI2 SetTextContents did not persist".to_string())
                                    }
                                    DeliveryOutcome::Verified
                                    | DeliveryOutcome::DeliveredUnverified => Ok(()),
                                }
                            }
                            Ok(false) => Err("AT-SPI2 SetTextContents returned false".to_string()),
                            Err(e) => {
                                let msg = e.to_string();
                                let phase = if is_unambiguous_before_send_error(&msg) {
                                    DeliveryPhase::BeforeSend
                                } else {
                                    DeliveryPhase::InFlight
                                };
                                let outcome = classify_atspi_write_outcome(
                                    phase,
                                    Some(&msg),
                                    &text,
                                    before.as_deref(),
                                    None,
                                    suppress_echo,
                                );
                                if outcome == DeliveryOutcome::DeliveredUnverified {
                                    Err(format!(
                                        "AT-SPI2 SetTextContents failed ({phase:?}, {outcome:?}; in-flight, do not retry blindly): {msg}"
                                    ))
                                } else {
                                    Err(format!(
                                        "AT-SPI2 SetTextContents failed ({phase:?}, {outcome:?}): {msg}"
                                    ))
                                }
                            }
                        }
                    })
                    .await
                    .map_err(|_| {
                        "AT-SPI2 type timed out (in-flight; do not retry blindly)".to_string()
                    })?
                });
                let _ = reply.send(res);
            }
        }
    }
}

/// Thread-safe handle to the dedicated AT-SPI2 `zbus` worker.
#[derive(Clone)]
pub struct LiveLinuxAccessibility {
    tx: mpsc::SyncSender<AtspiRequest>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl LiveLinuxAccessibility {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<AtspiRequest>(32);
        let _ = thread::Builder::new()
            .name("matedive-linux-atspi".to_string())
            .spawn(move || run_worker(rx));
        Self { tx, secure_rects }
    }

    fn send_req<T>(
        &self,
        build: impl FnOnce(mpsc::Sender<Result<T, String>>) -> AtspiRequest,
    ) -> Result<T, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .try_send(build(reply_tx))
            .map_err(|_| "AT-SPI2 worker queue unavailable or full".to_string())?;
        reply_rx
            .recv_timeout(ATSPI_TIMEOUT + Duration::from_secs(1))
            .map_err(|_| "AT-SPI2 worker request timed out".to_string())?
    }
}

impl AccessibilityBackend for LiveLinuxAccessibility {
    fn elements(&self, scope: CaptureScope) -> Vec<AxElement> {
        match self.send_req(|reply| AtspiRequest::Snapshot { scope, reply }) {
            Ok((els, sec)) => {
                *self.secure_rects.lock() = sec;
                els
            }
            // Preserve previously masked `secure_rects` on transient AT-SPI2 errors so password
            // fields remain redacted until a fresh snapshot succeeds or scope switches explicitly.
            Err(_) => Vec::new(),
        }
    }

    /// Returns cached secure rects from the latest `elements()` snapshot without re-walking AT-SPI2.
    fn secure_rects(&self, _scope: CaptureScope) -> Vec<Rect> {
        self.secure_rects.lock().clone()
    }

    fn is_focused_secure(&self) -> Result<bool, String> {
        self.send_req(|reply| AtspiRequest::IsFocusedSecure { reply })
    }

    fn perform_press(&self, n: u32) -> Result<(), String> {
        self.send_req(|reply| AtspiRequest::Press { n, reply })
    }

    fn perform_focus(&self, n: u32) -> Result<(), String> {
        self.send_req(|reply| AtspiRequest::Focus { n, reply })
    }

    fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
        self.send_req(|reply| AtspiRequest::Type { n, text: text.to_string(), reply })
    }
}
