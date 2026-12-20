# MateDive

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [Español](README.es.md) · **한국어**

**MateDive**는 **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4**로 구축된 크로스 플랫폼, 모델 독립적 실시간 Computer Use Agent입니다.

v0.1.0은 로컬 우선으로 JVM, 외부 데이터베이스, 미들웨어 없이 독립 실행되며, `dive-governance` 및 JSON Schema를 통해 향후 Java/Spring Boot 엔터프라이즈 거버넌스 생태계(**MateGovern**, **MateHive**, **MateOne**)와 안전하게 연동할 수 있는 인터페이스를 예약합니다.

## 현재 상태

**v0.1.0 릴리스 준비 완료** (macOS 우선, Windows/Linux 어댑터 예약). 3계층 fail-closed 그라운딩 기반 스트리밍 Agent Harness, 상시 `SCStream` 캡처 및 정지 스트림 워치독, 멀티 디스플레이 오버레이, 전이중 실시간 멀티모달(OpenAI Realtime / Gemini Live), macOS 키체인 및 설정·감사 JSONL 영속화, 데스크톱 호스트 루프백 MCP(9개 도구) 및 HMAC 거버넌스 REST API(`RemoteTaskIngress`), 모듈형 React 19 UI(106키·5개 언어), macOS 네이티브 `FixtureApp` E2E(`tests/e2e`), Criterion 벤치마크(`benchmarks/`)를 포함합니다. 자세한 내용은 [docs/development/LEDGER.md](docs/development/LEDGER.md)를 참고하세요.

## 빠른 시작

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

## 라이선스

MIT — [LICENSE](LICENSE) 및 [NOTICE](NOTICE)를 참조하세요.
