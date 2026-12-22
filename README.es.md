<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <strong>Español</strong> ·
  <a href="README.ko.md">한국어</a>
</p>

<h2 align="center">Tu intención, en marcha.</h2>

<p align="center">
  Un agente de escritorio nativo en Rust y local por defecto que ve tu pantalla, actúa en aplicaciones reales y deja el control en tus manos.<br />
  Sin JVM. Sin base de datos externa. Licencia MIT.
</p>

<p align="center">
  <code>v0.1.0</code> ·
  <code>Rust 2024</code> ·
  <code>Tauri 2 + React 19</code> ·
  <code>macOS / Windows / Linux</code> ·
  <code>MIT</code>
</p>

<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive Espacio de trabajo" width="48%" />
  &nbsp;
  <img src="assets/screenshots/settings-models.png" alt="MateDive Configuración minimalista de modelos" width="48%" />
</p>

<p align="center">
  <sub>Capturas reales del frontend de escritorio compilado (vista previa en navegador sin host Tauri adjunto).</sub>
</p>

---

## Por qué MateDive

**Velocidad nativa, sin lastre.**
El plano de ejecución está escrito en Rust (`Edition 2024`, Cargo Resolver `3`). Los comandos cotidianos (`open`, `scroll`, `zoom`, `undo`) siguen una ruta local determinista (objetivo `<= 25ms` p50), sin invocar un LLM.

**Usa los modelos que ya tienes.**
Detecta automáticamente `Codex CLI`, `Claude Code CLI` y `Gemini CLI` — cada uno aislado en un entorno temporal `0o700` de solo lectura / sin herramientas con capturas JPEG `0o600` que se eliminan al terminar. También admite motores locales (`Ollama`, `LM Studio`, `vLLM`) y 11 preajustes API globales y de China (17 preajustes integrados en total), con almacenamiento en llavero de macOS (archivo local privado en Windows/Linux) e importación/exportación JSON sin secretos.

**Discreto hasta que lo necesitas.**
Una píldora flotante que se mantiene apartada. Superposiciones transparentes click-through por pantalla muestran un cursor IA independiente, resaltados y un `PermissionDock` para arrastrar y conceder permisos. La interfaz de escritorio está disponible en 5 idiomas (`en`, `zh-CN`, `ja`, `es`, `ko` — **333 claves × 5**).

**Seguridad fail-closed, siempre tuya.**
Al mover el ratón o escribir, la ejecución se pausa al instante. `Esc ×2` detiene todo. Los campos de contraseña se enmascaran antes de salir del equipo. `keep_local` bloquea todo tráfico a la nube, incluidas las CLI respaldadas en la nube. La gobernanza empresarial opcional en Java/Spring Boot (`MateGovern`, `MateHive`, `MateOne`) solo puede endurecer reglas — nunca debilitar `dive-safety`.

---

## Cómo funciona

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="Flujo de ejecución en tiempo real de MateDive" width="100%" />
</p>

<p align="center">
  <sub>Fuente vectorial: <a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### Cuatro modos de operación

| Modo | Actúa en el SO | Comportamiento |
| :--- | :--- | :--- |
| **Dry-run** | No | Planifica y audita sin enviar eventos al sistema. |
| **Guide** | Nunca | Señala, resalta y explica usando solo verbos sin mutación. |
| **Background** | App objetivo | Opera mediante accesibilidad y eventos dirigidos sin robar el foco. |
| **Drive** | HID real | Usa ratón y teclado bajo compuertas de seguridad. Activo por defecto en escritorio salvo restricción de política. |

---

## Arquitectura

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="Arquitectura del sistema MateDive" width="100%" />
</p>

<p align="center">
  <sub>Fuente vectorial: <a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a></sub>
</p>

### Estructura del workspace

| Ruta | Responsabilidad |
| :--- | :--- |
| `apps/desktop/` | App de escritorio Tauri 2 (`src-tauri`) + React 19 + TypeScript + Vite + Tailwind CSS 4 con UI en 5 idiomas. |
| `crates/dive-protocol`, `dive-safety`, `dive-governance` | Protocolo Wire v1, AST tipado `Command`, `SafetyGate` fail-closed, control `keep_local`, SPI `LocalGovernance` y auditoría JSONL rotativa `0o600`. |
| `crates/dive-runtime`, `dive-model`, `dive-live`, `dive-voice` | Agent Harness, canal instantáneo, `StreamGuard`, adaptadores CLI/locales/nube, voz en vivo (`OpenAI Realtime` / `Gemini Live`) y `EnergyVAD`. |
| `crates/dive-capture`, `dive-vision`, `dive-grounding`, `dive-action`, `dive-overlay` | Captura por cambios, tabla de accesibilidad de 3 niveles, mapeo de coordenadas, ejecución y lógica de superposición agnóstica a la plataforma. |
| `crates/dive-macos`, `dive-windows`, `dive-linux`, `dive-mcp` | Adaptadores nativos de SO y servidor MCP tipado de 9 herramientas (HTTP loopback y `stdio` cancelable y apropiativo). |
| `protocols/`, `integrations/java-governance/`, `tests/e2e/`, `benchmarks/`, `xtask/` | Contratos JSON Schema v1, especificación Java/Spring Boot opcional, 5 pruebas E2E, 11 benchmarks Criterion y tareas de verificación. |

### Soporte por plataforma

| Plataforma | Implementación | Estado |
| :--- | :--- | :--- |
| **macOS** | Quartz, `SCStream`, Accessibility API, `NSWindow` transparente click-through | Verificado en ejecución local y en CI |
| **Windows** | Rust puro `windows-sys` GDI, `SendInput`, puerta UIPI, hooks de bajo nivel, `windows 0.62` UIA | Compilación cruzada local; compilado y probado en CI (`windows-latest`) |
| **Linux (X11)** | `x11rb` X11/RandR/XTest, monitor `XInput2`, `zbus 6.8` AT-SPI2 | Compilación cruzada local; compilado y probado en CI (`ubuntu-24.04`) |
| **Linux (Wayland)** | Captura con `grim` | Solo captura; inyección fail-closed hasta consentimiento de portal RemoteDesktop/EIS |

---

## Inicio rápido

```bash
# Verificación completa (frontend, fmt, clippy -D warnings, tests, schemas, smoke, doctor, cross-checks)
./scripts/verify.sh

# Ejecutar la app de escritorio en desarrollo
cd apps/desktop && npm install && npx tauri dev

# Empaquetar para macOS (.app / .dmg)
cd apps/desktop && npx tauri build --bundles app,dmg

# Diagnóstico CLI, repetición segura y conexión MCP
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
```

---

## Documentación

- [Arquitectura del sistema](docs/architecture/overview.md)
- [Matriz de paridad con Freefall](docs/architecture/freefall-parity-matrix.md)
- [Estándares de ingeniería](docs/harness/engineering-standards.md)
- [Registro de desarrollo](docs/development/LEDGER.md)
- [Especificación de gobernanza Java](integrations/java-governance/README.md)

## Licencia

MIT — consulta [LICENSE](LICENSE) y [NOTICE](NOTICE).
