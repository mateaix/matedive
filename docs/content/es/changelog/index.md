# Historial de cambios

Historial de versiones de MateDive, con una página Markdown independiente por cada versión.

## Versiones

| Versión | Fecha | Destacados |
| :--- | :--- | :--- |
| [v0.1.0](v0.1.0.md) | `2026-12-24` | Primera versión oficial para macOS (notarizada con Developer ID), Windows y Linux con actualizaciones automáticas firmadas con Ed25519. |

- **GitHub Releases**: https://github.com/mateaix/matedive/releases
- **Manifiesto de actualización**: https://github.com/mateaix/matedive/releases/latest/download/latest.json

## Versionado y actualizaciones

Cada versión se almacena en `docs/content/<lang>/changelog/v<major>.<minor>.<patch>.md` y se descubre automáticamente en orden semántico descendente. La app de escritorio verifica la firma Ed25519 y `requireSignedVersion: true` mediante `latest.json` antes de instalar cualquier actualización.
