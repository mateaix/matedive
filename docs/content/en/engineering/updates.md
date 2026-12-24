# Signed Auto-Updates

MateDive ships with Ed25519-signed in-app auto-updates (`tauri-plugin-updater` `2.14.1`) across macOS, Windows, and Linux.

## How updates work

1. **Silent startup check** — 6 seconds after attaching, the desktop app queries the signed manifest at `https://github.com/mateaix/matedive/releases/latest/download/latest.json`.
2. **Manual check** — Trigger anytime from **Settings → Software updates** or the system tray menu (**Check for Updates...**).
3. **Update badge** — When a newer version is available, a subtle dot appears on the **Settings** tab.
4. **Download & restart** — View sanitized release notes, watch live download progress, and restart cleanly into the new version.

## Cryptographic & runtime security

- **Pinned Ed25519 public key** — Embedded in `apps/desktop/src-tauri/tauri.conf.json` (matching `~/.tauri/matedive.key.pub`).
- **`requireSignedVersion: true`** — Prevents tampered manifests from pairing a newer version number with an older validly signed artifact.
- **No direct webview bypass** — `capabilities/default.json` intentionally omits `updater:default`; all checks and installs go through `check_desktop_update` and `install_desktop_update` with `require_window("main")`.
- **Download before teardown** — `update.download(...)` verifies the Ed25519 signature and signed version **before** locking `agent_busy`, clearing `TalkGuard`, stopping voice/live/overlay confirmations and local MCP/governance servers, and calling `update.install(bytes)`.
- **No mid-task interruption** — Refuses to install while a task is active, and `run_agent_prompt` fast-fails while an update is installing.
- **Sanitized output** — Errors and release notes strip control, bidi, and invisible Unicode characters.

## Platform update behavior

| Platform | Updater artifact | Install mode |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_<ver>_aarch64.app.tar.gz` + `.sig` | Stapled notarized `.app` archive, replaces & restarts automatically. |
| **Windows (x64)** | `MateDive_<ver>_x64-setup.exe` + `.sig` | NSIS `passive` installer; process exits cleanly after teardown. |
| **Linux (x86_64)** | `MateDive_<ver>_amd64.AppImage` + `.sig` | Portable AppImage swap & restart. |

## Signing & notarization runbook

Release engineers keep `apps/desktop/.env` and `~/.tauri/matedive.key` outside git with mode `600`. On macOS, `scripts/desktop-release-macos.sh --bundles app,dmg --require-notarize --install` enforces Developer ID signing, Apple notarization, stapling, and packages `.app.tar.gz` **only after** notarization succeeds. See `docs/release/signing-and-auto-updates.md` in the repository for the full runbook.
