# v0.1.0 Release Notes

Official initial release of MateDive (`v0.1.0`, commit `f653b2b`, published `2026-12-24`) with native macOS, Windows, and Linux installers and Ed25519-signed in-app auto-updates.

- **GitHub Release**: https://github.com/mateaix/matedive/releases/tag/v0.1.0
- **Auto-Update Manifest**: https://github.com/mateaix/matedive/releases/latest/download/latest.json
- **CI Run (`51542727627`)**: `macos-latest`, `ubuntu-24.04` (incl. Xvfb X11 E2E), `windows-latest` — all green.
- **Release Run (`51545281434`)**: All 3 platform bundles + `SHA256SUMS` — all green.

## Release assets & SHA-256

| File | Size | Notes | SHA-256 |
| :--- | ---: | :--- | :--- |
| `MateDive_0.1.0_aarch64.dmg` | 8.3 MB | macOS Developer ID signed, notarized & stapled | `17767a8d819d64b1853d1546b14c65d2224cdcbbd019223b3e9ffbba122bb0fc` |
| `MateDive_0.1.0_aarch64.app.tar.gz` | 8.0 MB | macOS updater archive (`version:0.1.0`) | `be9f4a3750b7c6296f1cc63a107c50927d9fe0621434e6ac8ce1247c212de604` |
| `MateDive_0.1.0_aarch64.app.tar.gz.sig` | 444 B | macOS Ed25519 signature | `1d320aeec4407660da2387513eae869b2d5445774968a38a4c19211c63eff1df` |
| `MateDive_0.1.0_x64-setup.exe` | 5.9 MB | Windows x64 NSIS (`version:0.1.0`) | `2c14c9c419caedeb6135bf29f31e36fe0a7dae4017608314e5a0e4e364a8f99a` |
| `MateDive_0.1.0_x64-setup.exe.sig` | 436 B | Windows Ed25519 signature | `6d94b9089a06b25a22475f609d7022cd49cbccb657609a2721618dc75fad4aae` |
| `MateDive_0.1.0_x64_en-US.msi` | 8.6 MB | Windows x64 MSI installer | `4790fc4cc81e2d02971a7aec09397b2c3c0d9ae9d51531b0e81e217b079a36ce` |
| `MateDive_0.1.0_amd64.AppImage` | 84 MB | Linux x86_64 AppImage (`version:0.1.0`) | `c4a154ff6e8e66bc5d37478e623883af5812a513df2e342d1adb9a552a3004f0` |
| `MateDive_0.1.0_amd64.AppImage.sig` | 440 B | Linux Ed25519 signature | `9bd898edaa7fd44d547514e97e4f8f8c61291afe9f1507a3a5fb9919defc5991` |
| `MateDive_0.1.0_amd64.deb` | 9.6 MB | Linux x86_64 Debian/Ubuntu | `345264a12c5f39ccceb4c888865bd8b9f48a157430c5601941bae070a76c0189` |
| `latest.json` | 2.0 KB | Signed 3-OS updater manifest | `a2dbc5a095dbc4f9db4bea72cf52dc61aab8f3f750bd280b584b38be2421f2bc` |
| `SHA256SUMS` | 951 B | Full checksum manifest | — |

## Apple notarization IDs

- **Identity**: `Developer ID Application: Beijing Daotiandi Technology Co., Ltd. (5C8T5KLB8W)`
- **App Submission ID**: `cf2710ba-67d3-4945-978b-35ec96a39483` (`Accepted`, stapled, `spctl: accepted`)
- **DMG Submission ID**: `d9fa4045-aec4-4a15-bcee-80a8e121a7bd` (`Accepted`, stapled, `spctl: accepted`)

## FAQ

- **Does `keep_local` block `Codex`, `Claude Code`, and `Gemini` CLIs?** Yes — they process screenshots via their cloud services, so `keep_local` blocks them fail-closed. Use `Ollama`, `LM Studio`, or `vLLM` offline.
- **Why didn't Screen Recording take effect immediately on macOS?** macOS requires relaunching after initial grant. Click **Relaunch** inside `PermissionDock`.
- **Where are API keys stored?** macOS Keychain on macOS, or a private owner-only file on Windows and Linux.
- **Why is Wayland capture-only?** Wayland blocks unconsented synthetic input by design; MateDive stays fail-closed pending RemoteDesktop/EIS portal support.

## Known limitations & roadmap

- **Limitations**: Wayland input injection unavailable (capture-only); macOS Screen Recording needs one-time relaunch; Windows/Linux native runtimes verified in CI.
- **Roadmap**: RemoteDesktop/EIS Wayland input, Windows/Linux live desktop app verification, native macOS `NSPanel` upgrade, and Java/Spring Boot enterprise governance reference.
