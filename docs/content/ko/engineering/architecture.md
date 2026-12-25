# 아키텍처

MateDive는 실시간 Rust 실행 경로를 빠르고 독립적으로 유지합니다. 모델, CLI, 엔터프라이즈 거버넌스는 측면의 선택적 기능으로 연결됩니다.

![MateDive 4계층 아키텍처](../../../public/diagrams/architecture.png)

## 4계층 구조

1. **사용자 의도** — 플로팅 캡슐 HUD, 전역 단축키, 음성, Live 오디오, 포커스를 빼앗지 않는 하단 `SubtitlePlatter`, 구심 Catmull-Rom 오버레이 스무딩(`dive-overlay`), MCP 도구 호출.
2. **MateDive Runtime** — 모드 적용, 3가지 실행 채널, 스트리밍 하니스, 세션 상태, `HeldJournal` 크래시 복구.
3. **안전성 및 네이티브 실행** — Fail-closed `SafetyGate`, 통합 `InputArbiter`, 비밀번호 마스킹, 순수 Rust OS 어댑터(`dive-macos`, `dive-windows`, `dive-linux`).
4. **데스크톱 앱** — Accessibility / UIA / AT-SPI2 또는 물리적 HID 이벤트로 제어되는 실제 네이티브 창.

## 실행 루프

![MateDive 실행 루프: Observe, Understand, Act, Verify](../../../public/diagrams/execution-flow.png)

모든 단계는 **Observe → Understand → Act → Verify** 흐름을 따르며, 상태를 변경하는 모든 작업 전후에 안전 게이트와 인계 확인이 감싸고 있습니다.

## 3가지 실행 채널

1. **채널 1 — 로컬 즉시 명령 (`dive-runtime::instant`)**: Unicode 폴딩을 적용한 5개 언어(`en`, `zh-CN`, `ja`, `es`, `ko`) 결정론적 무-LLM 문법. 목표 `<= 25ms` p50.
2. **채널 2 — Live 멀티모달 세션 (`dive-live`)**: 적응형 델타 박스 프레임, 즉시 끼어들기, 장기 세션 유지(`contextWindowCompression` + `sessionResumption`), 9개 안전 게이트 도구를 갖춘 전이중 `OpenAI Realtime` 및 `Gemini Live`.
3. **채널 3 — 스트리밍 에이전트 하니스 (`dive-runtime::harness`)**: `StreamGuard`, 추측 실행, `SteeringQueue`, `RepeatGuard`, `ProgressGuard`, `BudgetGuard`, KV-Cache 친화적 추가 전용 `ContextMemory`(히스테리시스 블록 압축), 메모리 내 폐루프 시각 자체 검증(`dive-capture::annotate` 빨간 조준선 + 오버레이 미러)이 포함된 멀티턴 비전-액션 루프.

## 플랫폼 지원 매트릭스

| 플랫폼 | 상태 | 백엔드 및 검증 |
| :--- | :--- | :--- |
| **macOS** | **지원됨** | `Quartz`, `SCStream`, Accessibility, 투명 `NSWindow`. 로컬 및 CI(`macos-latest`) 검증 완료; 공증된 `v0.1.0` `.dmg`. |
| **Windows** | **실험적** | `windows-sys` GDI, `SendInput`, 엄격한 UIPI 게이트, 훅, `windows 0.62` UIA. CI(`windows-latest`) 통과; `v0.1.0` `.exe`/`.msi`. |
| **Linux (X11)** | **실험적** | `x11rb` X11/XTest, `XInput2`, `zbus` AT-SPI2. CI(`ubuntu-24.04`, Xvfb 라이브 X11 E2E 포함) 통과; `v0.1.0` `.AppImage`/`.deb`. |
| **Linux (Wayland)** | **캡처 전용 / 계획됨** | `grim` 화면 캡처 동작. RemoteDesktop/EIS 포털 동의 전까지 입력 주입은 fail-closed 유지. |

전체 16개 크레이트 비순환 DAG는 저장소의 `docs/architecture/overview.md`에 문서화되어 있습니다.
