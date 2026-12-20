# MateDive

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · **Español** · [한국어](README.ko.md)

**MateDive** es un agente de uso de computadora en tiempo real, multiplataforma, nativo en **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** e independiente del modelo.

Prioriza la ejecución local (sin JVM, bases de datos externas ni middleware en v0.1.0) y reserva contratos SPI desacoplados en `dive-governance` para futuras plataformas de gobernanza Java/Spring Boot (**MateGovern**, **MateHive**, **MateOne**), con políticas estrictamente restrictivas.

## Estado actual

**v0.1.0 lista para publicación** (prioridad macOS, adaptadores Windows/Linux reservados). Incluye Agent Harness en streaming con grounding fail-closed de 3 niveles, captura persistente `SCStream` con watchdog, superposición multipantalla, multimodal en vivo dúplex (OpenAI Realtime y Gemini Live), Llavero de macOS y persistencia atómica de ajustes/auditoría JSONL, servidor MCP loopback (9 herramientas) y API REST de gobernanza firmada con HMAC (`RemoteTaskIngress`), UI modular React 19 (106 claves en 5 idiomas), E2E nativo macOS `FixtureApp` (`tests/e2e`) y benchmarks Criterion (`benchmarks/`). Consulta [docs/development/LEDGER.md](docs/development/LEDGER.md).

## Inicio rápido

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
cd apps/desktop && cargo tauri build --bundles app
```

## Licencia

MIT — consulta [LICENSE](LICENSE) y [NOTICE](NOTICE).
