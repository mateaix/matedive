# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [Español](README.es.md) · **한국어**

**MateDive**는 **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4**로 구축된 크로스 플랫폼, 모델 독립적 실시간 Computer Use Agent입니다.

v0.1.0은 로컬 우선으로 JVM, 외부 데이터베이스, 미들웨어 없이 독립 실행되며, `dive-governance` 및 JSON Schema를 통해 향후 Java/Spring Boot 엔터프라이즈 거버넌스 생태계(**MateGovern**, **MateHive**, **MateOne**)와 안전하게 연동할 수 있는 인터페이스를 예약합니다.

## 현재 상태

**v0.1.0 릴리스 준비 완료** (**R57**까지 검증 완료). macOS 네이티브 백엔드는 로컬 및 CI에서 실제 런타임 검증되었으며, 순수 Rust Windows(`windows-sys` GDI 캡처, `SendInput`, 엄격한 UIPI 게이트, `WH_MOUSE_LL`/`WH_KEYBOARD_LL` 훅, `windows 0.62` STA COM UIA, `bundle.windows`) 및 Linux(`x11rb` X11/RandR/XTest, `XInput2TakeoverMonitor`, `/proc`+`btime` 프로브, `grim` Wayland 캡처 전용, `zbus 6.8` AT-SPI2 워커, `tests/x11_xvfb.rs`) 백엔드는 macOS 크로스 타깃 컴파일 검증을 통과하고 GitHub Actions 3-OS CI/Release 매트릭스(`macos-latest`, `windows-latest`, `ubuntu-24.04`)에 연결되어 있습니다. Wayland 입력 주입은 RemoteDesktop/EIS 포털 동의 전까지 fail-closed로 유지됩니다. `recheck_frame_drift`, `RepeatGuard`, `ProgressGuard`, 영속 `BudgetGuard` UI, `matedive-cli connect`(`claude-code`, `codex`, `opencode`, `cursor`, `antigravity`), 선점형 `mcp --stdio`, **266키 × 5개 언어** i18n(모델 허브 14개 프리셋·30초 빠른 설정·원클릭 역할 라우팅·계층형 HTTP/Live WS 테스트·역량 필터·`TuningProfile` 속도/비용 조절 및 `vision_max_edge` 축소/프롬프트 캐싱·키 없는 JSON 내보내기/가져오기·로컬 자동 감지·`ReadinessPanel` 기능 배지 포함), 9개 도구 실시간 멀티모달, 루프백 MCP/HMAC 거버넌스 API, 5개 E2E 및 11개 Criterion `0.8.2` 벤치마크를 포함합니다. 자세한 내용은 [docs/development/LEDGER.md](docs/development/LEDGER.md)를 참고하세요.

## 빠른 시작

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

## 라이선스

MIT — [LICENSE](LICENSE) 및 [NOTICE](NOTICE)를 참조하세요.
