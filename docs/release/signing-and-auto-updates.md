# Signing, Notarization & Auto-Updates Guide

This runbook documents MateDive's desktop signing, Apple notarization, multi-platform CI/Release pipeline, and Ed25519-signed in-app auto-update architecture.

## 1. Local Secret Hygiene

Never commit, print, or log private signing credentials. Keep all local secrets outside git with owner-only permissions (`chmod 600`):

- **`apps/desktop/.env`** *(gitignored, mode `600`)* — Loaded via an allowlist by `scripts/desktop-release-macos.sh`. Typical keys: `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD`, `APPLE_TEAM_ID`, and `TAURI_SIGNING_PRIVATE_KEY_PATH` (or `APPLE_NOTARY_PROFILE` / App Store Connect API key variables).
- **`~/.tauri/matedive.key`** *(mode `600`)* — Ed25519 (minisign) private key for signing Tauri v2 updater artifacts.
- **`~/.tauri/matedive.key.pub`** — Public key pinned inside `apps/desktop/src-tauri/tauri.conf.json` under `plugins.updater.pubkey`.

## 2. macOS Developer ID Signing, Notarization & Updater Archive

Run on a macOS host with the Developer ID Application certificate in the login keychain and credentials in `apps/desktop/.env`:

```bash
bash scripts/desktop-release-macos.sh --bundles app,dmg --require-notarize --install
```

What the script enforces:
1. Fails closed if `apps/desktop/.env` is not mode `600`/`400`, or if no valid Developer ID certificate/notarization credentials exist.
2. Passes `--config '{"bundle":{"createUpdaterArtifacts":false}}'` to `tauri build` so an un-stapled `.app` is never archived.
3. Verifies `codesign --verify --deep --strict`, Hardened Runtime (`runtime`), secure timestamp, bundle identifier (`dev.matedive.desktop`), and 10-char `TeamIdentifier` on `MateDive.app`, then signs and verifies `*.dmg`.
4. Calls `scripts/desktop-notarize-macos.sh` to submit `MateDive.app` and `*.dmg` to Apple Notary Service, staple tickets, validate with `xcrun stapler validate`, and check Gatekeeper (`spctl -a -vv`).
5. **Only when `MAC_NOTARIZED == true`**, packages `MateDive_<version>_<arch>.app.tar.gz` from the stapled `MateDive.app` (`COPYFILE_DISABLE=1 tar -czf`) and signs it with `tauri signer sign --app-version <version>`.
6. Atomically installs `/Applications/MateDive.app` when `--install` is passed and verifies the binary SHA-256.

Formally signed macOS releases preserve user TCC grants (Screen Recording, Accessibility, Input Monitoring) across updates.

## 3. Multi-Platform CI & Release Workflows

- **`.github/workflows/ci.yml`** runs on `macos-latest`, `windows-latest`, and `ubuntu-24.04`:
  - Enforces LF line endings via `.gitattributes` and `git config --global core.autocrlf false` so Windows `cargo fmt --all -- --check` succeeds.
  - Runs frontend tests/build, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` (e.g., Rust `1.100+` on `stable`), `xtask verify-schemas`, `cargo test --workspace`, and `matedive-cli smoke` / `doctor`.
  - Runs live X11 E2E on Ubuntu with `xvfb-run -a -s "-screen 0 1280x800x24 -noreset" cargo test -p dive-linux --test x11_xvfb -- --nocapture` so Xvfb does not reset between short-lived X11 connections.
- **`.github/workflows/release.yml`** runs on `v*` tag pushes and manual dispatch:
  - Builds native macOS (`app,dmg`), Windows (`msi,nsis`), and Linux (`deb,appimage`) bundles.
  - Sets `NO_STRIP: "true"` and `APPIMAGE_EXTRACT_AND_RUN: "1"` for reliable Ubuntu 24.04 AppImage packaging.
  - Conditionally builds updater artifacts only when `secrets.TAURI_SIGNING_PRIVATE_KEY` is configured in GitHub Actions (otherwise falls back to `createUpdaterArtifacts: false`).

> **Note**: In `release.yml`, narrow the Linux AppImage staging pattern from `-name '*.AppImage'` to `-name 'MateDive_*.AppImage'` in future releases so `linuxdeploy*.AppImage` helper binaries are never staged.

## 4. Local Ed25519 Post-Signing & `latest.json` Publication

When GitHub Actions does not hold signing secrets:
1. Download the CI release assets (`gh release download v<version> -D <dir>`).
2. Replace the unsigned CI macOS `.dmg` with the locally Developer ID signed, Apple-notarized, and stapled `.dmg`, and add `MateDive_<version>_aarch64.app.tar.gz` + `.sig`.
3. Sign the CI-built Windows NSIS `.exe` and Linux `.AppImage` locally using **exactly one** key env source (the Tauri CLI rejects having both `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PATH` set):

```bash
env -u TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
  apps/desktop/node_modules/.bin/tauri signer sign \
  --app-version <version> -f "$HOME/.tauri/matedive.key" <artifact>
```

4. Confirm every `.sig` trusted comment (base64-decoded) embeds `version:<version>` to satisfy `requireSignedVersion: true`.
5. Generate `latest.json` mapping `darwin-aarch64`, `windows-x86_64`, and `linux-x86_64` to their exact GitHub Release download URLs and `.sig` contents, recompute `SHA256SUMS` sorted in `LC_ALL=C` order, upload with `gh release upload v<version> ... --clobber`, and verify `https://github.com/mateaix/matedive/releases/latest/download/latest.json` returns HTTP 200.

## 5. Runtime Auto-Updater Security Model

Implemented in [`apps/desktop/src-tauri/src/updater.rs`](../../apps/desktop/src-tauri/src/updater.rs):

- **Pinned key & version binding**: `tauri.conf.json` pins `plugins.updater.pubkey` and sets `requireSignedVersion: true`.
- **No webview bypass**: `capabilities/default.json` omits `updater:default`; all checks/installs flow through `check_desktop_update` and `install_desktop_update`.
- **Window restriction**: Both IPC commands enforce `require_window(&window, "main")?`.
- **Download-before-teardown**: `update.download(...)` verifies the Ed25519 signature and signed version before acquiring `dive_runtime::BusyGuard` on `agent_busy`, clearing `TalkGuard`, stopping voice/live/overlay confirmations and local MCP/governance servers, and calling `update.install(bytes)`.
- **No mid-task disruption**: Installs refuse to run if `agent_busy` is true, and `run_agent_prompt` fast-fails while `updater_busy` is active.
- **Sanitized strings**: Release notes and errors strip control, bidi, and invisible Unicode characters (`sanitize_release_notes`, `sanitize_error_text`).
- **Windows exit behavior**: On Windows, `update.install` invokes `std::process::exit(0)` internally after launching the passive installer, so teardown completes beforehand.
