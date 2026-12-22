<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.es.md">Español</a> ·
  <strong>한국어</strong>
</p>

<h2 align="center">의도가, 움직임으로.</h2>

<p align="center">
  화면을 보고, 실제 앱 안에서 동작하며, 통제권은 언제나 당신에게 남기는 Rust 기반 로컬 우선 데스크톱 에이전트.<br />
  JVM 없음. 외부 데이터베이스 없음. MIT 라이선스.
</p>

<p align="center">
  <code>v0.1.0</code> ·
  <code>Rust 2024</code> ·
  <code>Tauri 2 + React 19</code> ·
  <code>macOS / Windows / Linux</code> ·
  <code>MIT</code>
</p>

<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive 워크스페이스 HUD" width="48%" />
  &nbsp;
  <img src="assets/screenshots/settings-models.png" alt="MateDive 미니멀 모델 설정" width="48%" />
</p>

<p align="center">
  <sub>실제 빌드된 데스크톱 프런트엔드 캡처(Tauri 호스트 미연결 브라우저 미리 보기 모드).</sub>
</p>

---

## 왜 MateDive인가

**네이티브 속도, 군더더기 없는 구성.**
실행 평면은 순수 Rust(`Edition 2024`, Cargo Resolver `3`)로 작성되었습니다. 자주 쓰는 명령(`open`, `scroll`, `zoom`, `undo`)은 LLM 호출 없이 로컬 결정론 경로(목표 `<= 25ms` p50)로 실행됩니다.

**이미 쓰는 모델을 그대로 연결.**
설치된 `Codex CLI`, `Claude Code CLI`, `Gemini CLI`를 자동 감지하며, 각 실행을 `0o700` 읽기 전용 / 도구 비활성 임시 샌드박스에 격리합니다(`0o600` 마스킹 JPEG는 종료 즉시 정리). `Ollama`, `LM Studio`, `vLLM` 로컬 엔진과 11개 글로벌·중국 API 프리셋(총 17개 내장 프리셋), macOS 키체인 저장(Windows/Linux는 로컬 비밀 파일) 및 키 없는 JSON 내보내기/가져오기를 지원합니다.

**필요할 때만 나타나고 평소엔 조용하게.**
플로팅 필 HUD는 작업을 방해하지 않고 화면 가장자리에 조용히 머뭅니다. 디스플레이별 투명 클릭 통과 오버레이가 독립 AI 커서, 강조 표시, 드래그 권한 부여용 `PermissionDock`을 제공합니다. 데스크톱 UI는 5개 언어를 지원합니다(`en`, `zh-CN`, `ja`, `es`, `ko` — **333키 × 5**).

**fail-closed 안전성, 주도권은 언제나 사용자에게.**
마우스나 키보드를 움직이면 즉시 일시 중지되며 `Esc ×2`로 모든 동작을 중단합니다. 비밀번호 입력란은 전송 전에 마스킹되고, `keep_local` 활성화 시 클라우드 기반 CLI를 포함한 모든 외부 전송을 차단합니다. 선택형 Java/Spring Boot 거버넌스(`MateGovern`, `MateHive`, `MateOne`)는 규칙을 강화할 수만 있으며 `dive-safety`를 약화시킬 수 없습니다.

---

## 동작 방식

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive 실시간 실행 파이프라인" width="100%" />
</p>

<p align="center">
  <sub>벡터 원본: <a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 4가지 동작 모드

| 모드 | OS 조작 | 설명 |
| :--- | :--- | :--- |
| **Dry-run** | 아니오 | OS 이벤트를 보내지 않고 계획 및 감사만 기록합니다. |
| **Guide** | 아니오 | 변경 없는 명령으로 가리키기, 강조, 설명만 수행합니다. |
| **Background** | 대상 앱 | 포커스를 뺏지 않고 접근성 및 대상 지정 이벤트로 동작합니다. |
| **Drive** | 실제 HID | 안전 게이트 보호 하에 실제 마우스와 키보드를 제어합니다. 정책 제한이 없다면 데스크톱 기본 모드입니다. |

---

## 아키텍처

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive 시스템 아키텍처" width="100%" />
</p>

<p align="center">
  <sub>벡터 원본: <a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a></sub>
</p>

### 워크스페이스 구성

| 경로 | 역할 |
| :--- | :--- |
| `apps/desktop/` | Tauri 2(`src-tauri`) + React 19 + TypeScript + Vite + Tailwind CSS 4 데스크톱 앱 및 5개 언어 UI. |
| `crates/dive-protocol`, `dive-safety`, `dive-governance` | Wire v1 프로토콜, 타입화 `Command` AST, fail-closed `SafetyGate`, `keep_local` 차단, `LocalGovernance` SPI, `0o600` 순환 감사 JSONL. |
| `crates/dive-runtime`, `dive-model`, `dive-live`, `dive-voice` | Agent Harness, 즉시 채널, `StreamGuard`, CLI/로컬/클라우드 어댑터, 실시간 음성(`OpenAI Realtime` / `Gemini Live`), `EnergyVAD`. |
| `crates/dive-capture`, `dive-vision`, `dive-grounding`, `dive-action`, `dive-overlay` | 변화 감지 캡처, 접근성 테이블·3계층 위치 탐색, 좌표 매핑, 실행기, 플랫폼 독립 오버레이 수학·상태 관리. |
| `crates/dive-macos`, `dive-windows`, `dive-linux`, `dive-mcp` | OS 네이티브 어댑터 및 9개 도구 MCP 서버(루프백 HTTP 및 취소 안전·선점형 `stdio`). |
| `protocols/`, `integrations/java-governance/`, `tests/e2e/`, `benchmarks/`, `xtask/` | JSON Schema v1 계약, 선택형 Java/Spring Boot 연동 명세, E2E 5건, Criterion 벤치마크 11건, 검증 도구. |

### 플랫폼 지원 현황

| 플랫폼 | 구현 | 상태 |
| :--- | :--- | :--- |
| **macOS** | Quartz, `SCStream`, Accessibility API, 투명 클릭 통과 `NSWindow` | 로컬 및 CI 런타임 검증 완료 |
| **Windows** | 순수 Rust `windows-sys` GDI, `SendInput`, UIPI 게이트, 저수준 훅, `windows 0.62` UIA | 로컬 크로스 컴파일; CI 네이티브 빌드·테스트(`windows-latest`) |
| **Linux (X11)** | `x11rb` X11/RandR/XTest, `XInput2` 감지, `zbus 6.8` AT-SPI2 | 로컬 크로스 컴파일; CI 네이티브 빌드·테스트(`ubuntu-24.04`) |
| **Linux (Wayland)** | `grim` 화면 캡처 | 캡처 전용; 입력 주입은 RemoteDesktop/EIS 포털 동의 전까지 fail-closed |

---

## 빠른 시작

```bash
# 전체 검증 (프런트엔드, fmt, clippy -D warnings, 테스트, 스키마, smoke, doctor, 크로스 체크)
./scripts/verify.sh

# 개발 모드로 데스크톱 앱 실행
cd apps/desktop && npm install && npx tauri dev

# macOS 번들 빌드 (.app / .dmg)
cd apps/desktop && npx tauri build --bundles app,dmg

# CLI 진단, 안전 리플레이, MCP 호스트 연동
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
```

---

## 문서

- [시스템 아키텍처](docs/architecture/overview.md)
- [Freefall 비교 매트릭스](docs/architecture/freefall-parity-matrix.md)
- [엔지니어링 표준](docs/harness/engineering-standards.md)
- [개발 대장](docs/development/LEDGER.md)
- [Java 거버넌스 연동 명세](integrations/java-governance/README.md)

## 라이선스

MIT — [LICENSE](LICENSE) 및 [NOTICE](NOTICE)를 참조하세요.
