# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [Español](README.es.md) · **한국어**

**MateDive**는 **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4**로 구축된 크로스 플랫폼, 모델 독립적 실시간 Computer Use Agent입니다.

v0.1.0은 로컬 우선으로 JVM, 외부 데이터베이스, 미들웨어 없이 독립 실행되며, `dive-governance` 및 JSON Schema를 통해 향후 Java/Spring Boot 엔터프라이즈 거버넌스 생태계(**MateGovern**, **MateHive**, **MateOne**)와 안전하게 연동할 수 있는 인터페이스를 예약합니다.

## 현재 상태

**v0.1.0 릴리스 준비 완료** (macOS 우선, Windows/Linux 어댑터 예약, **R39**까지 검증 완료). 추측 스트리밍 실행·`SteeringQueue`·`TaskManager`/`TaskDelegator`·`AppNotesStore`·마스킹된 `RunHistoryStore`·크로스 앱 별칭 해석·3계층 fail-closed 그라운딩(`ancestor`/`dialog` 문맥, `AXValue` 읽기 검증, 민감 필드 `AXValue` 생략, `Drive` 유한 복구) 기반 Agent Harness, 상시 `SCStream` 캡처·워치독, 승인 기반 유한 macOS `NSPasteboard` 읽기(`<UNTRUSTED_CLIPBOARD>`), 난독화 방어 안전 게이트(`merge_held_modifiers`, `ElementFocus`/`Copy` 보호, PEM/KV 마스킹), 키 조합 토스트·`Step`/`Answer` TTL 주석·`prefers-reduced-motion` 대응·고정 중지 버튼·재개 배너 포함 멀티 디스플레이 오버레이, OpenAI Realtime/Gemini Live 양방향 멀티모달(**9개 도구**, 양쪽 백엔드 bbox 델타 영상 및 동적 리베이스), 루프백 취소 검증된 `EarlyTranscriber` 추측 STT, macOS 키체인 및 `0o600` 설정/순환 감사 JSONL(작업 TTL 만료·정책 롤백 거부), 루프백 MCP(9개 도구) 및 HMAC 거버넌스 REST API, 최초 실행 `ReadinessPanel`·커스텀 전역 단축키(`e.code`)·기록/메모 패널 및 **150키 × 5개 언어**(키·`{자리표시자}` 일치) HUD, `matedive-cli`(`smoke`, `doctor`, `plan`, 오프라인 `replay`, `mcp`), 5개 E2E, 11개 Criterion `0.8.2` 벤치마크(`protocol_parse_line`: `647.62 ns`, `safety_gate_evaluate_and_deny`: `12.428 µs`, `voice_vad_trim_3s_pcm`: `36.352 µs`, `vision_diff_box_crop_1280x800`: `2.3083 ms`)를 포함합니다. 자세한 내용은 [docs/development/LEDGER.md](docs/development/LEDGER.md)를 참고하세요.

## 빠른 시작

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

## 라이선스

MIT — [LICENSE](LICENSE) 및 [NOTICE](NOTICE)를 참조하세요.
