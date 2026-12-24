# Permisos y preparación

MateDive solicita únicamente las capacidades del sistema operativo necesarias para observar la pantalla, enviar acciones seguras y detectar la toma de control humana.

## Permisos de macOS

Abre **Espacio de trabajo → Preparación y privacidad** y haz clic en cualquier elemento pendiente para abrir `PermissionDock` (arrastrar para conceder):

| Permiso | Propósito | ¿Requiere reinicio? |
| :--- | :--- | :--- |
| **Grabación de pantalla** | Capturar fotogramas para que MateDive comprenda qué hay en la pantalla. | Sí — haz clic en **Reiniciar** en `PermissionDock`. |
| **Accesibilidad** | Inspeccionar controles de la interfaz y ejecutar acciones dirigidas en segundo plano. | No |
| **Supervisión de entrada** | Detectar toma de control física y la parada de emergencia con doble `Esc`. | Recomendado |
| **Micrófono** *(opcional)* | Solo para entrada de voz y sesiones de audio en vivo. | No |

> Dado que las versiones oficiales `v0.1.0` de macOS están firmadas con Developer ID, notarizadas y selladas por Apple, los permisos TCC se mantienen intactos tras las actualizaciones integradas.

## Preparación en Windows y Linux

- **Windows (Experimental)**: Backend puro en Rust (captura GDI con `windows-sys` y `WDA_EXCLUDEFROMCAPTURE`, `SendInput`, compuerta estricta de integridad UIPI, hooks de bajo nivel y UIA STA COM con `windows 0.62`). Compilado y probado de forma nativa en CI (`windows-latest`).
- **Linux X11 (Experimental)**: Backend puro en Rust (`x11rb` X11/RandR/XTest, monitor de toma de control `XInput2` y worker AT-SPI2 con `zbus`). Compilado y probado de forma nativa en CI (`ubuntu-24.04`, incluida prueba E2E X11 en vivo con Xvfb).
- **Linux Wayland (Solo captura)**: La captura de pantalla funciona mediante `grim`. La inyección de puntero y teclado permanece fail-closed hasta contar con consentimiento de portal RemoteDesktop/EIS.

## Diagnósticos

Ejecuta autocomprobaciones en cualquier momento desde la terminal o dentro de **Configuración**:

```bash
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json
```

Toda la salida de diagnóstico está censurada y nunca imprime claves de API, texto escrito ni contenido de contraseñas.
