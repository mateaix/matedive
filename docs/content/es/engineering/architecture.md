# Arquitectura

MateDive mantiene la ruta de ejecución en tiempo real en Rust rápida e independiente. Los modelos, las CLIs y la gobernanza empresarial se conectan lateralmente como capacidades opcionales.

![Arquitectura de cuatro capas de MateDive](../../../public/diagrams/architecture.png)

## Cuatro capas

1. **Intención del usuario** — Cápsula flotante HUD, atajos globales, voz, audio en vivo, barra inferior `SubtitlePlatter` sin robar foco, suavizado Catmull-Rom centrípeto (`dive-overlay`) o llamadas de herramientas MCP.
2. **MateDive Runtime** — Aplicación de modos, 3 canales de ejecución, arnés en streaming, estado de sesión y recuperación tras fallos `HeldJournal`.
3. **Seguridad y ejecución nativa** — `SafetyGate` fail-closed, `InputArbiter` unificado, enmascaramiento de contraseñas y adaptadores puros en Rust (`dive-macos`, `dive-windows`, `dive-linux`).
4. **Aplicaciones de escritorio** — Ventanas nativas reales controladas mediante Accesibilidad / UIA / AT-SPI2 o eventos HID físicos.

## Bucle de ejecución

![Bucle de ejecución de MateDive: Observe, Understand, Act, Verify](../../../public/diagrams/execution-flow.png)

Cada paso sigue **Observe → Understand → Act → Verify**, con compuertas de seguridad y comprobaciones de toma de control envolviendo cada acción mutante.

## Tres canales de ejecución

1. **Canal 1 — Comandos instantáneos locales (`dive-runtime::instant`)**: Gramática determinista sin LLM en 5 idiomas (`en`, `zh-CN`, `ja`, `es`, `ko`) con plegado Unicode. Objetivo `<= 25ms` p50.
2. **Canal 2 — Sesión multimodal Live (`dive-live`)**: `OpenAI Realtime` y `Gemini Live` en dúplex completo con fotogramas delta-box adaptativos, interrupción instantánea, mantenimiento de sesión larga (`contextWindowCompression` + `sessionResumption`) y 9 herramientas protegidas por seguridad.
3. **Canal 3 — Arnés de agente en streaming (`dive-runtime::harness`)**: Bucle visión-acción multiturno con `StreamGuard`, ejecución especulativa, `SteeringQueue`, `RepeatGuard`, `ProgressGuard`, `BudgetGuard`, `ContextMemory` solo-anexar amigable con KV-cache (compactación por histéresis) y autoverificación visual en memoria (`dive-capture::annotate` retícula roja + superposiciones reflejadas).

## Matriz de soporte de plataformas

| Plataforma | Estado | Backend y verificación |
| :--- | :--- | :--- |
| **macOS** | **Disponible** | `Quartz`, `SCStream`, Accesibilidad, `NSWindow` transparente. Verificado localmente y en CI (`macos-latest`); `.dmg` `v0.1.0` notarizado. |
| **Windows** | **Experimental** | `windows-sys` GDI, `SendInput`, compuerta estricta UIPI, hooks, `windows 0.62` UIA. Verde en CI (`windows-latest`); `.exe`/`.msi` `v0.1.0`. |
| **Linux (X11)** | **Experimental** | `x11rb` X11/XTest, `XInput2`, `zbus` AT-SPI2. Verde en CI (`ubuntu-24.04`, incl. prueba E2E X11 en Xvfb); `.AppImage`/`.deb` `v0.1.0`. |
| **Linux (Wayland)** | **Solo captura / Planificado** | La captura con `grim` funciona. La entrada permanece fail-closed pendiente del consentimiento de portal RemoteDesktop/EIS. |

El DAG acíclico completo de 16 crates está documentado en `docs/architecture/overview.md` dentro del repositorio.
