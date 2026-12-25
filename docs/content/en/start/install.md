# Install MateDive

Download prebuilt `v0.1.0` installers from GitHub Releases or build from source with Rust and Node.js.

## Quick install (macOS, 1 line)

Install the signed `v0.1.0` macOS Apple Silicon build without `sudo` (set `MATEDIVE_VERSION=latest` to track the newest release):

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

The installer verifies strict HTTPS (TLS 1.2+), rejects conflicting duplicate `SHA256SUMS` entries, runs `codesign --verify --deep --strict` with pinned `TeamIdentifier=5C8T5KLB8W`, assesses via `spctl`, and swaps via staged backup + `mv` with rollback on `INT`/`TERM`.

## Download v0.1.0

Get installers from the [v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) and verify integrity against `SHA256SUMS`.

| Platform | Package | Notes |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_0.1.0_aarch64.dmg` | Developer ID signed, Apple notarized & stapled; in-app updates via `.app.tar.gz`. |
| **Windows (x64)** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS supports passive Ed25519-signed auto-updates; MSI for enterprise rollout. |
| **Linux (x86_64)** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage supports Ed25519-signed auto-updates; `.deb` for Debian/Ubuntu. |

```bash
# Verify downloaded checksums (macOS)
shasum -a 256 -c SHA256SUMS
```

> Formally signed macOS builds preserve your Screen Recording, Accessibility, and Input Monitoring permissions across future upgrades.

## Build from source

Prerequisites:

- **Rust** `1.95+` stable toolchain (Edition `2024`, Cargo Resolver `3`)
- **Node.js** `20.19+` / `22+` and `npm`
- **macOS 14+** for the locally runtime-verified desktop app (see [Architecture](../engineering/architecture.md) for Windows & Linux status)

```bash
git clone https://github.com/mateaix/matedive.git
cd matedive

# Run full verification (frontend, fmt, clippy -D warnings, tests, schemas, smoke, doctor)
./scripts/verify.sh

# Launch desktop app in dev mode
cd apps/desktop && npm install && npx tauri dev

# Build macOS bundles (.app and .dmg)
npx tauri build --bundles app,dmg
```

## First-run checklist

1. Launch MateDive and wake the floating pill with your global shortcut or tray icon.
2. Complete [Permissions & Readiness](permissions.md) for Screen Recording, Accessibility, and Input Monitoring.
3. Open **Settings → Models** and enable a detected CLI, local engine, or API key.
4. Start with a quick local command such as `open Calculator` or try `Dry-run` before switching to `Drive`.
