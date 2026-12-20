# MateDive

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · **Español** · [한국어](README.ko.md)

**MateDive** es un agente de uso de computadora en tiempo real, multiplataforma, nativo en **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** e independiente del modelo.

Prioriza la ejecución local (sin JVM, bases de datos externas ni middleware en v0.1.0) y reserva contratos SPI desacoplados en `dive-governance` para futuras plataformas de gobernanza Java/Spring Boot (**MateGovern**, **MateHive**, **MateOne**), con políticas estrictamente restrictivas.

## Inicio rápido

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- smoke
```

## Licencia

MIT — consulta [LICENSE](LICENSE) y [NOTICE](NOTICE).
