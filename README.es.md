# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · **Español** · [한국어](README.ko.md)

**MateDive** es un agente de uso de computadora en tiempo real, multiplataforma, nativo en **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** e independiente del modelo.

Prioriza la ejecución local (sin JVM, bases de datos externas ni middleware en v0.1.0) y reserva contratos SPI desacoplados en `dive-governance` para futuras plataformas de gobernanza Java/Spring Boot (**MateGovern**, **MateHive**, **MateOne**), con políticas estrictamente restrictivas.

## Estado actual

**v0.1.0 lista para publicación** (endurecida hasta **R57**). El backend nativo de macOS está verificado en ejecución local y en CI; los backends en Rust puro para Windows (captura GDI `windows-sys`, `SendInput`, puerta estricta UIPI, hooks `WH_MOUSE_LL`/`WH_KEYBOARD_LL`, worker STA COM UIA `windows 0.62`, `bundle.windows`) y Linux (`x11rb` X11/RandR/XTest, `XInput2TakeoverMonitor`, sonda `/proc`+`btime`, captura Wayland con `grim`, worker AT-SPI2 `zbus 6.8`, `tests/x11_xvfb.rs`) compilan en verificación cruzada desde macOS y están conectados a la matriz CI/Release de 3 SO en GitHub Actions (`macos-latest`, `windows-latest`, `ubuntu-24.04`). La inyección de entrada en Wayland permanece fail-closed hasta contar con consentimiento RemoteDesktop/EIS. Incluye `recheck_frame_drift`, `RepeatGuard`, `ProgressGuard`, `BudgetGuard` persistente en UI, `matedive-cli connect` (`claude-code`, `codex`, `opencode`, `cursor`, `antigravity`), `mcp --stdio` asíncrono preemptible, **i18n de 266 claves × 5 idiomas** (incl. Centro de modelos con 14 preajustes, configuración rápida de 30 s, rutas automáticas por rol, sondeo HTTP y WS Live estratificado, filtrado por capacidades, perfil `TuningProfile` con `vision_max_edge` y caché de prompts, exportación/importación JSON sin secretos, detección local e insignias en `ReadinessPanel`), multimodal dúplex en vivo (9 herramientas), API MCP/HMAC, 5 pruebas E2E y 11 benchmarks Criterion `0.8.2`. Consulta [docs/development/LEDGER.md](docs/development/LEDGER.md).

## Inicio rápido

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
printf 'scroll 640 400 0 -120\ndone "ok"\n' | cargo run -p dive-runtime --bin matedive-cli -- replay --mode dry-run --json
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
cd apps/desktop && cargo tauri build --bundles app,dmg
```

## Licencia

MIT — consulta [LICENSE](LICENSE) y [NOTICE](NOTICE).
