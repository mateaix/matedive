//! Cross-platform password manager window detection and z-order occlusion math.
//!
//! Used by every capture backend (macOS `ScreenCaptureKit` + `CGWindowList`, Windows GDI,
//! Linux X11) to black out entire vault windows (item lists, usernames, TOTP codes, recovery
//! notes) before change detection, frame guarding, or JPEG encoding.

use dive_protocol::Rect;

/// Canonical metadata for one on-screen window in z-order stacking analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowLayer {
    pub bounds: Rect,
    /// True when this window belongs to a password manager or system credential prompt.
    pub is_vault: bool,
    /// True only when this window is guaranteed opaque in the captured image (normal layer,
    /// alpha >= 1.0, not excluded from capture, and not an excluded own-app HUD window).
    pub opaque_cover: bool,
}

const PASSWORD_MANAGER_BUNDLE_IDS: &[&str] = &[
    "com.1password.1password",
    "com.agilebits.onepassword7",
    "com.agilebits.onepassword-osx",
    "com.bitwarden.desktop",
    "org.keepassxc.keepassxc",
    "com.dashlane.dashlanephonefinal",
    "com.dashlane.dashlane",
    "com.lastpass.lastpass",
    "me.proton.pass.electron",
    "ch.protonmail.pass",
    "com.apple.keychainaccess",
    "com.apple.passwords",
    "com.apple.securityagent",
    "com.apple.localauthentication.uiagent",
    "com.apple.localauthentication.remoteui",
    "com.apple.coreauthui",
];

const PASSWORD_MANAGER_NAME_PREFIXES: &[&str] = &[
    "1password",
    "bitwarden",
    "keepassxc",
    "keepass",
    "keeweb",
    "dashlane",
    "lastpass",
    "protonpass",
    "keychainaccess",
    "enpass",
    "nordpass",
    "keeper",
    "strongbox",
    "roboform",
    "passbolt",
    "pinentry",
    "credentialuibroker",
    "seahorse",
    "gcrprompter",
    "kwalletmanager",
    "kwalletd",
];

const PASSWORD_MANAGER_EXACT_NAMES: &[&str] =
    &["passwords", "密码", "パスワード", "암호", "securityagent"];

const MAX_VISIBLE_PARTS: usize = 256;

const SYSTEM_SETTINGS_NAMES: &[&str] = &["systemsettings", "systempreferences"];

fn squash_alnum(raw: &str) -> String {
    let trimmed = raw.trim().to_lowercase();
    let stripped =
        trimmed.strip_suffix(".exe").or_else(|| trimmed.strip_suffix(".app")).unwrap_or(&trimmed);
    stripped.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn is_passwords_pane_title(title: &str) -> bool {
    let sq = squash_alnum(title);
    matches!(
        sq.as_str(),
        "passwords" | "密码" | "パスワード" | "암호" | "contraseñas" | "contrasenas"
    )
}

/// Returns `true` when the given window identity belongs to a password manager desktop app,
/// system keychain/credential dialog, or System Settings' Passwords pane.
pub fn is_password_manager_window(
    bundle_id: Option<&str>,
    app_name: Option<&str>,
    title: Option<&str>,
) -> bool {
    if let Some(bundle) = bundle_id.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = bundle.to_ascii_lowercase();
        if PASSWORD_MANAGER_BUNDLE_IDS.iter().any(|known| *known == lower) {
            return true;
        }
        if lower == "com.apple.systempreferences" && title.is_some_and(is_passwords_pane_title) {
            return true;
        }
    }

    if let Some(name) = app_name {
        let sq = squash_alnum(name);
        if !sq.is_empty() {
            if PASSWORD_MANAGER_EXACT_NAMES.iter().any(|exact| *exact == sq) {
                return true;
            }
            if PASSWORD_MANAGER_NAME_PREFIXES.iter().any(|prefix| sq.starts_with(prefix)) {
                return true;
            }
            if SYSTEM_SETTINGS_NAMES.iter().any(|sys| *sys == sq)
                && title.is_some_and(is_passwords_pane_title)
            {
                return true;
            }
            if sq == "explorer"
                && title
                    .map(|t| t.to_ascii_lowercase())
                    .is_some_and(|t| t.contains("credential manager"))
            {
                return true;
            }
        }
    }

    if let Some(title_raw) = title {
        let lower = title_raw.trim().to_ascii_lowercase();
        if lower.contains("kde wallet")
            || lower.contains("keychain access")
            || lower.contains("windows security")
        {
            return true;
        }
    }

    false
}

fn is_valid_rect(r: Rect) -> bool {
    r.x.is_finite()
        && r.y.is_finite()
        && r.w.is_finite()
        && r.h.is_finite()
        && r.w > 0.0
        && r.h > 0.0
}

fn intersect_rect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    (x1 > x0 && y1 > y0).then_some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// Returns `rect` minus every valid rectangle in `above`, as non-overlapping strips.
/// Returns an empty vector if `rect` is non-finite or non-positive.
pub fn visible_parts(rect: Rect, above: &[Rect]) -> Vec<Rect> {
    if !is_valid_rect(rect) {
        return Vec::new();
    }
    let mut parts = vec![rect];
    for &hole in above {
        if !is_valid_rect(hole) {
            continue;
        }
        let mut next = Vec::with_capacity(parts.len());
        for p in parts {
            let Some(h) = intersect_rect(p, hole) else {
                next.push(p);
                continue;
            };
            let px1 = p.x + p.w;
            let py1 = p.y + p.h;
            let hx1 = h.x + h.w;
            let hy1 = h.y + h.h;
            if h.y > p.y {
                next.push(Rect::new(p.x, p.y, p.w, h.y - p.y));
            }
            if hy1 < py1 {
                next.push(Rect::new(p.x, hy1, p.w, py1 - hy1));
            }
            if h.x > p.x {
                next.push(Rect::new(p.x, h.y, h.x - p.x, h.h));
            }
            if hx1 < px1 {
                next.push(Rect::new(hx1, h.y, px1 - hx1, h.h));
            }
            if next.len() > MAX_VISIBLE_PARTS {
                // Fail closed: mask the full vault rect instead of risking combinatorial blowup.
                return vec![rect];
            }
        }
        parts = next;
        if parts.is_empty() {
            break;
        }
    }
    parts
}

/// Computes the visible rectangles of all password-manager windows from front-to-back layers.
/// Only windows with `opaque_cover == true` subtract from vault windows stacked behind them.
pub fn visible_vault_rects(front_to_back: &[WindowLayer]) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut above = Vec::new();
    for layer in front_to_back {
        if !is_valid_rect(layer.bounds) {
            continue;
        }
        if layer.is_vault {
            out.extend(visible_parts(layer.bounds, &above));
        }
        if layer.opaque_cover {
            above.push(layer.bounds);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_known_bundle_ids_names_and_system_panes() {
        assert!(is_password_manager_window(Some("com.1password.1password"), None, None));
        assert!(is_password_manager_window(Some("COM.APPLE.PASSWORDS"), None, None));
        assert!(is_password_manager_window(Some("com.apple.SecurityAgent"), None, None));
        assert!(is_password_manager_window(Some("com.apple.keychainaccess"), None, None));
        assert!(is_password_manager_window(Some("org.keepassxc.keepassxc"), None, None));
        assert!(is_password_manager_window(Some("com.bitwarden.desktop"), None, None));
        assert!(is_password_manager_window(Some("me.proton.pass.electron"), None, None));
        assert!(is_password_manager_window(Some("com.dashlane.Dashlane"), None, None));
        assert!(is_password_manager_window(Some("com.lastpass.LastPass"), None, None));

        // Renamed/punctuated process names and .exe/.app suffixes
        assert!(is_password_manager_window(None, Some("1Password 8.app"), None));
        assert!(is_password_manager_window(None, Some("KeePassXC.exe"), None));
        assert!(is_password_manager_window(None, Some("Proton-Pass.exe"), None));
        assert!(is_password_manager_window(None, Some("Bitwarden"), None));
        assert!(is_password_manager_window(None, Some("CredentialUIBroker.exe"), None));
        assert!(is_password_manager_window(None, Some("Passwords"), None));

        // System Settings Passwords pane across locales
        assert!(is_password_manager_window(
            Some("com.apple.systempreferences"),
            Some("System Settings"),
            Some("Passwords")
        ));
        assert!(is_password_manager_window(None, Some("System Settings"), Some("密码")));
        assert!(is_password_manager_window(None, Some("System Settings"), Some("パスワード")));
        assert!(is_password_manager_window(None, Some("System Settings"), Some("암호")));
        assert!(is_password_manager_window(None, Some("System Settings"), Some("Contraseñas")));
        assert!(!is_password_manager_window(
            Some("com.apple.systempreferences"),
            Some("System Settings"),
            Some("Displays")
        ));

        // Windows Explorer Credential Manager vs regular folder
        assert!(is_password_manager_window(
            None,
            Some("explorer.exe"),
            Some("Control Panel\\All Control Panel Items\\Credential Manager")
        ));
        assert!(!is_password_manager_window(None, Some("explorer.exe"), Some("Downloads")));

        // Linux credential managers
        assert!(is_password_manager_window(None, Some("seahorse"), None));
        assert!(is_password_manager_window(None, Some("gcr-prompter"), None));
        assert!(is_password_manager_window(None, Some("kwalletmanager5"), None));
        assert!(is_password_manager_window(None, Some("kwalletd6"), None));
        assert!(is_password_manager_window(None, Some("unknown"), Some("KDE Wallet Service")));
        assert!(is_password_manager_window(None, Some("unknown"), Some("Keychain Access")));
        assert!(is_password_manager_window(None, Some("unknown"), Some("Windows Security")));
        assert!(is_password_manager_window(None, Some("Enpass"), None));
        assert!(is_password_manager_window(None, Some("NordPass.exe"), None));
        assert!(is_password_manager_window(None, Some("pinentry-mac"), None));
        assert!(is_password_manager_window(None, Some("密码"), None));
        assert!(is_password_manager_window(
            Some("com.apple.localauthentication.uiagent"),
            None,
            None
        ));
        assert!(is_password_manager_window(Some("com.apple.coreauthui"), None, None));

        // Non-password-manager apps stay unmasked
        assert!(!is_password_manager_window(
            Some("com.apple.finder"),
            Some("Finder"),
            Some("Home")
        ));
        assert!(!is_password_manager_window(
            Some("com.google.Chrome"),
            Some("Google Chrome"),
            Some("GitHub")
        ));
    }

    #[test]
    fn visible_parts_subtracts_center_hole_and_ignores_invalid_rects() {
        let vault = Rect::new(100.0, 100.0, 400.0, 300.0);
        let hole = Rect::new(200.0, 150.0, 100.0, 100.0);
        let parts = visible_parts(vault, &[hole, Rect::new(f64::NAN, 0.0, 10.0, 10.0)]);
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], Rect::new(100.0, 100.0, 400.0, 50.0)); // top
        assert_eq!(parts[1], Rect::new(100.0, 250.0, 400.0, 150.0)); // bottom
        assert_eq!(parts[2], Rect::new(100.0, 150.0, 100.0, 100.0)); // left
        assert_eq!(parts[3], Rect::new(300.0, 150.0, 200.0, 100.0)); // right
        let total_area: f64 = parts.iter().map(|r| r.area()).sum();
        assert!((total_area - (vault.area() - hole.area())).abs() < 1e-6);

        // Full cover removes all parts
        assert!(visible_parts(vault, &[Rect::new(0.0, 0.0, 1000.0, 1000.0)]).is_empty());
        // Invalid vault rect yields empty
        assert!(visible_parts(Rect::new(0.0, 0.0, 0.0, 100.0), &[]).is_empty());
        assert!(visible_parts(Rect::new(f64::INFINITY, 0.0, 100.0, 100.0), &[]).is_empty());
    }

    #[test]
    fn visible_vault_rects_respects_opaque_cover_and_negative_origins() {
        let vault_bounds = Rect::new(-1600.0, 100.0, 600.0, 400.0);
        let layers = vec![
            // Translucent / excluded window in front must NOT hide the vault.
            WindowLayer {
                bounds: Rect::new(-1600.0, 100.0, 600.0, 400.0),
                is_vault: false,
                opaque_cover: false,
            },
            // Opaque window covering left half.
            WindowLayer {
                bounds: Rect::new(-1600.0, 100.0, 300.0, 400.0),
                is_vault: false,
                opaque_cover: true,
            },
            // Vault behind both.
            WindowLayer { bounds: vault_bounds, is_vault: true, opaque_cover: true },
        ];
        let masks = visible_vault_rects(&layers);
        assert_eq!(masks, vec![Rect::new(-1300.0, 100.0, 300.0, 400.0)]);
    }
}
