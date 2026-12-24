# Changelog

Release history for MateDive, with one dedicated Markdown page per version.

## Releases

| Version | Date | Highlights |
| :--- | :--- | :--- |
| [v0.1.0](v0.1.0.md) | `2026-12-24` | Initial official release for macOS (Developer ID notarized), Windows, and Linux with Ed25519-signed in-app auto-updates. |

- **GitHub Releases**: https://github.com/mateaix/matedive/releases
- **Auto-Update Manifest**: https://github.com/mateaix/matedive/releases/latest/download/latest.json

## Versioning & updates

Each release lives in its own file under `docs/content/<lang>/changelog/v<major>.<minor>.<patch>.md` and is discovered automatically in reverse-semver order. Installed desktop builds verify Ed25519 signatures and `requireSignedVersion: true` via `latest.json` before applying any update.
