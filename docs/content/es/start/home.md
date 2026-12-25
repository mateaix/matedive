# Documentación de MateDive

Un agente de escritorio en Rust puro sin Python ni JVM, comandos locales instantáneos (objetivo `<= 25ms` p50) y reutilización directa de tus sesiones de `Claude Code`, `Codex` y `Gemini` CLI sin claves API adicionales.

## Empieza aquí

- [Instalar MateDive](install.md) — Descarga instaladores firmados de `v0.1.0` para macOS, Windows y Linux, o compila desde el código fuente.
- [Permisos y preparación](permissions.md) — Configura Grabación de pantalla, Accesibilidad, Supervisión de entrada y Micrófono en macOS mediante `PermissionDock`.
- [Modos y controles](../guide/modes.md) — Cambia entre `Dry-run`, `Guide`, `Background` y `Drive`, y ajusta la sensibilidad de toma de control.
- [Modelos, CLIs y voz](../guide/models.md) — Reutiliza `Codex`, `Claude Code` o `Gemini` CLI, conecta motores locales o configura APIs en la nube.
- [MCP y CLI](../guide/mcp.md) — Conecta editores y agentes mediante el servidor MCP de 9 herramientas y `matedive-cli`.
- [Arquitectura](../engineering/architecture.md) — Resumen de cuatro capas, tres canales de ejecución y DAG acíclico de 16 crates.
- [Seguridad y privacidad](../engineering/safety.md) — Compuertas fail-closed, enmascaramiento de contraseñas, `keep_local` y gobernanza monotónica.
- [Actualizaciones automáticas firmadas](../engineering/updates.md) — Verificación Ed25519 fijada, `requireSignedVersion` y notarización de Apple.
- [Historial de cambios](../changelog/index.md) — Notas por versión, sumas SHA-256 verificadas, IDs de notarización, preguntas frecuentes y hoja de ruta.
