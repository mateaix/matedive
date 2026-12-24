# Actualizaciones automáticas firmadas

MateDive incluye actualizaciones automáticas integradas firmadas con Ed25519 (`tauri-plugin-updater` `2.14.1`) en macOS, Windows y Linux.

## Cómo funcionan las actualizaciones

1. **Comprobación silenciosa al iniciar** — 6 segundos después de acoplarse, la app de escritorio consulta el manifiesto firmado en `https://github.com/mateaix/matedive/releases/latest/download/latest.json`.
2. **Comprobación manual** — Lánzala en cualquier momento desde **Configuración → Actualizaciones de software** o el menú de la bandeja (**Buscar actualizaciones...**).
3. **Indicador de actualización** — Cuando hay una versión más reciente, aparece un discreto punto en la pestaña **Configuración**.
4. **Descargar y reiniciar** — Consulta las notas de versión saneadas, sigue el progreso de descarga en vivo y reinicia limpiamente en la nueva versión.

## Seguridad criptográfica y en ejecución

- **Clave pública Ed25519 fijada** — Integrada en `apps/desktop/src-tauri/tauri.conf.json` (coincide con `~/.tauri/matedive.key.pub`).
- **`requireSignedVersion: true`** — Evita que manifiestos alterados combinen un número de versión nuevo con un artefacto antiguo válidamente firmado.
- **Sin desvío directo desde WebView** — `capabilities/default.json` omite intencionalmente `updater:default`; todas las comprobaciones e instalaciones pasan por `check_desktop_update` e `install_desktop_update` con `require_window("main")`.
- **Descarga antes del cierre** — `update.download(...)` verifica la firma Ed25519 y la versión firmada **antes** de bloquear `agent_busy`, limpiar `TalkGuard`, detener voz/Live/confirmaciones superpuestas y servidores locales MCP/gobernanza, y llamar a `update.install(bytes)`.
- **Sin interrupciones a mitad de tarea** — Rechaza instalar mientras hay una tarea activa, y `run_agent_prompt` falla rápido mientras se instala una actualización.
- **Salida saneada** — Los errores y notas de versión eliminan caracteres Unicode de control, bidi e invisibles.

## Comportamiento por plataforma

| Plataforma | Artefacto de actualización | Modo de instalación |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_<ver>_aarch64.app.tar.gz` + `.sig` | Archivo `.app` notarizado y sellado; reemplaza y reinicia automáticamente. |
| **Windows (x64)** | `MateDive_<ver>_x64-setup.exe` + `.sig` | Instalador NSIS `passive`; el proceso sale limpiamente tras el cierre controlado. |
| **Linux (x86_64)** | `MateDive_<ver>_amd64.AppImage` + `.sig` | Sustitución y reinicio del AppImage portable. |

## Guía de firma y notarización

Los ingenieros de publicación mantienen `apps/desktop/.env` y `~/.tauri/matedive.key` fuera de git con permisos `600`. En macOS, `scripts/desktop-release-macos.sh --bundles app,dmg --require-notarize --install` exige firma Developer ID, notarización y sellado de Apple, y empaqueta `.app.tar.gz` **solo después** de que la notarización finalice con éxito. Consulta `docs/release/signing-and-auto-updates.md` en el repositorio para el procedimiento completo.
