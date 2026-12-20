# MateDive

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [Español](README.es.md) · **한국어**

**MateDive**는 **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4**로 구축된 크로스 플랫폼, 모델 독립적 실시간 Computer Use Agent입니다.

v0.1.0은 로컬 우선으로 JVM, 외부 데이터베이스, 미들웨어 없이 독립 실행되며, `dive-governance` 및 JSON Schema를 통해 향후 Java/Spring Boot 엔터프라이즈 거버넌스 생태계(**MateGovern**, **MateHive**, **MateOne**)와 안전하게 연동할 수 있는 인터페이스를 예약합니다.

## 빠른 시작

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- smoke
```

## 라이선스

MIT — [LICENSE](LICENSE) 및 [NOTICE](NOTICE)를 참조하세요.
