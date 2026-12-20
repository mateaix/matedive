# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · **Español** · [한국어](README.ko.md)

**MateDive** es un agente de uso de computadora en tiempo real, multiplataforma, nativo en **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** e independiente del modelo.

Prioriza la ejecución local (sin JVM, bases de datos externas ni middleware en v0.1.0) y reserva contratos SPI desacoplados en `dive-governance` para futuras plataformas de gobernanza Java/Spring Boot (**MateGovern**, **MateHive**, **MateOne**), con políticas estrictamente restrictivas.

## Estado actual

**v0.1.0 lista para publicación** (prioridad macOS, adaptadores Windows/Linux reservados, endurecida hasta **R39**). Incluye Agent Harness en streaming con ejecución especulativa, `SteeringQueue`, `TaskManager`/`TaskDelegator`, `AppNotesStore`, `RunHistoryStore` redactado, resolución de alias multiplataforma y grounding fail-closed de 3 niveles (contexto `ancestor`/`dialog`, readback `AXValue`, omisión de `AXValue` en campos sensibles y recuperación acotada en `Drive`), captura persistente `SCStream` con exclusión de ventanas propias y recorte `sourceRect`, lectura acotada y con aprobación de `NSPasteboard` en macOS (`<UNTRUSTED_CLIPBOARD>`), puerta de seguridad antiofuscación (`merge_held_modifiers`, guardias `ElementFocus`/`Copy`, redacción PEM/KV), superposición multipantalla con aviso de combinaciones de teclas, anotaciones `Step`/`Answer` con TTL, paridad `prefers-reduced-motion`, botón fijo Detener y banner de reanudación, multimodal dúplex en vivo (OpenAI Realtime y Gemini Live, **9 herramientas**, vídeo delta con bbox y rebase dinámico en ambos), `EarlyTranscriber` STT especulativo con cancelación verificada en loopback, Llavero de macOS y persistencia `0o600`/auditoría JSONL rotativa (TTL de tareas y rechazo de rollback de políticas), MCP loopback (9 herramientas) y API REST HMAC, HUD flotante con `ReadinessPanel`, atajos globales personalizables (`e.code`), historial/notas e **i18n de 150 claves × 5 idiomas** (paridad de claves y `{marcadores}`), `matedive-cli` (`smoke`, `doctor`, `plan`, `replay` sin conexión, `mcp`), 5 pruebas E2E incl. `FixtureApp` y 11 benchmarks Criterion `0.8.2` (`protocol_parse_line`: `647.62 ns`, `safety_gate_evaluate_and_deny`: `12.428 µs`, `voice_vad_trim_3s_pcm`: `36.352 µs`, `vision_diff_box_crop_1280x800`: `2.3083 ms`). Consulta [docs/development/LEDGER.md](docs/development/LEDGER.md).

## Inicio rápido

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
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
