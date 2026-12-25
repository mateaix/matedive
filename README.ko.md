<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="316" height="76" />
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
  <strong>순수 Rust, Python / JVM 없음.</strong> 자주 쓰는 명령은 모델 없이 목표 <code>&lt;= 25ms</code> p50.<br />
  로그인된 <strong>Claude Code</strong>, <strong>Codex</strong>, <strong>Gemini CLI</strong>를 추가 API 키 없이 그대로 재사용.<br />
  <strong>Ollama</strong> / <strong>LM Studio</strong>로 100% 오프라인 실행도 지원합니다.
</p>

<p align="center">
  <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/MateDive_0.1.0_aarch64.dmg"><strong>macOS용 다운로드 (DMG)</strong></a> ·
  <a href="https://github.com/mateaix/matedive/releases/tag/v0.1.0">Windows &amp; Linux</a> ·
  <a href="#빠른-시작">빠른 시작</a> ·
  <a href="#아키텍처">아키텍처</a> ·
  <a href="#안전과-제어">안전</a> ·
  <a href="#라이선스">MIT 라이선스</a>
</p>

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

<p align="center">
  <sub>Developer ID 서명·공증 완료 (macOS arm64) · <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/SHA256SUMS"><code>SHA256SUMS</code></a> 검증 · <code>sudo</code> 불필요 · 캡처 전 비밀번호 관리자 마스킹 · 마우스 이동 또는 <code>Esc ×2</code>로 즉시 제어권 회수</sub>
</p>

---

## 제품 미리 보기

<p align="center">
  <img src="assets/demo/matedive-demo.gif" alt="MateDive + Codex CLI 16초 macOS 실기 하이라이트: 멀티턴 Transformer 논문 그림 1 가리키기 및 핵심 문단 동그라미 표시, 2048 플레이, 자전거 타는 새 그리기, 즉시 제어권 회수" width="720" />
</p>

<p align="center">
  <sub>Codex CLI에 연결한 MateDive macOS 데스크톱 앱의 16초 하이라이트 편집본(모델 대기 시간 생략)입니다. <em>Attention Is All You Need</em> 논문 3턴 읽기(그림 1 맞추기, 화살표 및 타이트한 박스 표시, 이전 표시 삭제 후 Encoder-Decoder 설명 문단 동그라미 표시), 2048 전략 플레이, 7턴 자전거 타는 새 그리기, 클릭 시 즉시 일시정지를 담았습니다. <a href="docs/public/media/matedive-demo.mp4">전체 66초 720p MP4 보기</a>(<a href="docs/README.md">온라인 문서 사이트</a>에서 MP4를 바로 재생합니다).</sub>
</p>

<details>
<summary>정적 데스크톱 UI 스크린샷</summary>
<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive 플로팅 필과 워크스페이스" width="520" />
</p>
<p align="center">
  <sub>실제 빌드된 데스크톱 프런트엔드 캡처(Tauri 호스트 미연결 브라우저 미리 보기).</sub>
</p>
</details>

---

## 왜 MateDive인가

**네이티브 속도, 군더더기 없는 구조.**
실행 경로는 순수 Rust로 동작하며 JVM이나 외부 데이터베이스가 필요 없습니다. `open`, `scroll`, `zoom`, `undo` 같은 자주 쓰는 명령은 모델을 거치지 않고 목표 `<= 25ms` p50으로 처리됩니다.

**이미 쓰는 모델을 그대로 연결.**
설치된 `Codex CLI`, `Claude Code CLI`, `Gemini CLI` 로그인을 격리된 읽기 전용 임시 샌드박스에서 그대로 활용합니다. 완전 오프라인을 원하면 `Ollama`, `LM Studio`, `vLLM`을, 클라우드 API는 11개 기본 프리셋을 연결하세요.

**필요할 때만 나타나고 평소엔 조용하게.**
화면 가장자리의 작은 플로팅 필, 투명 클릭 통과 오버레이, 독립 AI 커서, 드래그로 권한을 추가하는 `PermissionDock`이 작업 흐름을 방해하지 않습니다.

**안전은 옵션이 아니라 구조입니다.**
마우스를 움직이거나 키보드를 입력하면 즉시 일시 중지됩니다. `Esc ×2`로 모든 동작을 중단할 수 있고, 비밀번호 입력란은 기기를 떠나기 전에 마스킹됩니다.

---

## 동작 방식

MateDive는 안전 게이트가 감싸는 간결한 루프로 동작합니다. 화면과 UI 트리를 관찰하고, 가장 빠른 경로(로컬 즉시 명령 또는 격리된 CLI/모델)를 선택한 뒤, 네이티브 OS 동작을 실행하고 결과를 다시 확인합니다.

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive 실행 루프: Observe, Understand, Act, Verify" width="100%" />
</p>

<p align="center">
  <sub>편집 가능한 원본: <a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 4가지 동작 모드

| 모드 | OS 조작 | 적합한 상황 |
| :--- | :--- | :--- |
| **Dry-run** | 아니오 | 실제 데스크톱을 건드리지 않고 계획과 안전 판정을 미리 봅니다. |
| **Guide** | 아니오 | 다음에 클릭할 위치를 가리키고 강조 표시하며 설명합니다. |
| **Background** | 대상 앱 | 접근성과 대상 지정 이벤트로 포커스 방해를 최소화하며 동작합니다. |
| **Drive** | 실제 마우스·키보드 | 안전 게이트 보호 하에 실제 조작을 수행합니다. 정책 제한이 없다면 데스크톱 기본 모드입니다. |

---

## 핵심 기능

- **플로팅 필과 오버레이** — 간결한 워크스페이스, 구심 Catmull-Rom 부드러운 궤적/잉크를 갖춘 독립 AI 커서, 포커스를 빼앗지 않는 하단 `SubtitlePlatter` 자막 바(이중 마스킹 및 피싱 차단), 강조 표시, 단계별 macOS 권한 안내용 `PermissionDock`.
- **3가지 실행 채널** — 5개 언어 결정론적 로컬 즉시 명령(목표 `<= 25ms` p50), 양방향 실시간 음성·시각(`OpenAI Realtime` / `Gemini Live`, `contextWindowCompression` + `sessionResumption` 장기 세션 유지), 순수 Rust `SpeechGateVad` + 루프백 로컬 STT 자동 탐색, 그리고 KV-Cache 친화적 `ContextMemory`(히스테리시스 블록 압축)·메모리 내 폐루프 시각 자체 검증(빨간 조준선 + 오버레이 미러)·작업 중 HUD 입력(`자동` / `일시 중지`; `Esc`는 항상 중지)을 지원하는 멀티턴 스트리밍 플래너.
- **모델 및 CLI 자유 전환** — 로컬 CLI와 로컬 엔진 자동 감지, 17개 내장 프리셋, 전역 모델 속도·커서 정착 프리셋, 원클릭 작업 기억 삭제, 세션 예산 한도, 키 없는 JSON 내보내기/가져오기.
- **5개 언어 데스크톱 UI** — `en`, `zh-CN`, `ja`, `es`, `ko` 지원(385키 완전 일치).
- **서명된 자동 업데이트** — `tauri-plugin-updater` 내장으로 시작 후 자동 확인 또는 **설정 → 소프트웨어 업데이트** / 트레이에서 `latest.json`을 확인하며 설치 전 Ed25519 서명과 `requireSignedVersion`을 검증합니다.
- **MCP 기본 지원** — 9개 도구 MCP 서버(루프백 HTTP 및 취소 안전·선점형 `stdio`), `claude-code`, `codex`, `opencode`, `cursor`, `antigravity` 원커맨드 연동, 그리고 패키징된 [`plugin/matedive-computer-use`](plugin/matedive-computer-use/) (`SKILL.md` + `install_plugin.sh`).

---

## 아키텍처

4개의 명확한 계층이 실시간 데스크톱 제어를 빠르고 독립적으로 유지합니다. 모델, CLI, 엔터프라이즈 거버넌스는 측면의 선택적 확장으로 연결됩니다.

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive 4계층 아키텍처" width="100%" />
</p>

<p align="center">
  <sub>편집 가능한 원본: <a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a> · 16개 crate 상세 의존성: <a href="docs/architecture/overview.md">docs/architecture/overview.md</a></sub>
</p>

---

## 안전과 제어

음성, 로컬 명령, 클라우드 모델, CLI, MCP 등 어떤 경로의 동작도 동일한 fail-closed 안전 게이트를 통과합니다.

- **즉시 제어권 회수** — 통합 크로스플랫폼 `InputArbiter`로 민감도(`표준` / `민감` / `보조`)와 작업 중 입력(`Esc`는 절대 예외 없음)을 제어합니다.
- **비상 정지** — `Esc ×2`로 모든 동작을 멈추고 누르고 있던 키와 마우스 버튼을 해제합니다.
- **기본 프라이버시** — 비밀번호 입력란은 캡처가 기기를 떠나기 전에 마스킹됩니다. `keep_local`은 클라우드 기반 CLI를 포함한 모든 외부 전송을 차단합니다.
- **CLI 샌드박스 격리** — `Codex`, `Claude Code`, `Gemini` CLI는 `0o700` 읽기 전용 / 도구 비활성 임시 디렉터리에서 실행되며, `0o600` JPEG는 종료 즉시 삭제됩니다.
- **서명된 소프트웨어 업데이트** — 고정 Ed25519 공개 키와 `requireSignedVersion: true`. 다운로드·검증 후에만 작업을 잠그고 서비스를 중지합니다. 공식 macOS 빌드는 Developer ID 서명·Apple 공증·staple 완료.
- **기본 로컬 감사** — 감사 로그는 `0o600` 순환 로컬 JSONL 파일로 저장됩니다. 루프백 HTTP 서버(`dive-governance`, `dive-mcp`)는 CSPRNG bearer 토큰 및 HMAC-SHA256 + TTL 재전송 방지와 함께 `Host`, `Origin`, `Sec-Fetch-Site` 교차 사이트 방어를 강제합니다. 선택형 Java/Spring Boot 제어 평면(`MateGovern`, `MateHive`, `MateOne`)은 규칙을 강화할 수만 있으며 로컬 안전을 약화시킬 수 없습니다.

---

## 빠른 시작

### v0.1.0 설치

[v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0)에서 설치 패키지를 다운로드하고 `SHA256SUMS`로 검증하세요.

| 플랫폼 | 설치 패키지 | 비고 |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_0.1.0_aarch64.dmg` | Developer ID 서명·Apple 공증·staple 완료. `.app.tar.gz`로 앱 내 자동 업데이트. |
| **Windows (x64)** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS는 서명된 자동 업데이트 지원, MSI는 엔터프라이즈 배포용. |
| **Linux (x86_64)** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage는 서명된 자동 업데이트 지원, `.deb`는 Debian/Ubuntu용. |

설치 후 [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json)을 자동 확인하거나 **설정 → 소프트웨어 업데이트** 및 트레이 메뉴에서 수동으로 확인할 수 있습니다.

### 소스에서 빌드

#### 사전 요구 사항

- **Rust** `1.95+` stable 툴체인(Edition `2024`, Cargo Resolver `3`)
- **Node.js** `20+` 및 `npm`
- **macOS 14+** (런타임 검증 완료 데스크톱 앱; Windows/Linux 현황은 [플랫폼 지원](#플랫폼-지원) 참고)

#### 실행 및 빌드

```bash
# 전체 검증 (프런트엔드, fmt, clippy -D warnings, 테스트, 스키마, smoke, doctor, 크로스 체크)
./scripts/verify.sh

# 개발 모드로 데스크톱 앱 실행
cd apps/desktop && npm install && npx tauri dev

# macOS 번들 빌드 (.app / .dmg)
cd apps/desktop && npx tauri build --bundles app,dmg
```

### 첫 실행과 macOS 권한

**워크스페이스 → 준비 상태 및 개인정보**에서 미허용 항목을 클릭해 드래그 권한 부여용 `PermissionDock`을 여세요.

1. **화면 기록** — 화면을 읽는 데 필요(*허용 후 MateDive 재시작 필요; 정식 서명 빌드는 업데이트 후 권한 유지*).
2. **손쉬운 사용** — UI 요소를 읽고 동작을 수행하는 데 필요.
3. **입력 모니터링** — `Esc ×2` 및 사용자 개입 감지에 필요.
4. **마이크**(*선택*) — 음성 입력 시에만 필요.

### 설정 예시

**데스크톱 앱(권장):**
**설정 → 모델**을 여세요. 감지된 CLI(`Codex CLI` 등)나 로컬 엔진(`Ollama`)이 상단에 표시되며 **활성화** 버튼 한 번으로 시작할 수 있습니다.

**환경 변수를 통한 CLI 설정:**

```bash
# 로컬 Ollama (OpenAI 호환)
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# 또는 멀티모달 CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default

# 진단, 오프라인 스모크, 단일 계획 실행
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake

# MCP 호스트 연결 미리 보기 (claude-code | codex | opencode | cursor | antigravity)
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
```

---

## 플랫폼 지원

| 플랫폼 | 상태 | 비고 |
| :--- | :--- | :--- |
| **macOS** | **사용 가능** | 로컬 및 CI 런타임 검증 완료(`Quartz`, `SCStream`, Accessibility, 투명 클릭 통과 `NSWindow`). `v0.1.0` 공증 `.dmg` 및 서명된 자동 업데이트 제공. |
| **Windows** | **실험적** | 순수 Rust 백엔드(`windows-sys` GDI, `SendInput`, UIPI 게이트, UIA). CI 빌드·테스트(`windows-latest`), `v0.1.0` `.exe`/`.msi` 및 서명된 자동 업데이트 제공. |
| **Linux (X11)** | **실험적** | 순수 Rust 백엔드(`x11rb` X11/XTest, `XInput2`, AT-SPI2). CI 빌드·테스트(`ubuntu-24.04`, Xvfb X11 E2E 포함), `v0.1.0` `.AppImage`/`.deb` 및 서명된 자동 업데이트 제공. |
| **Linux (Wayland)** | **캡처 전용 / 계획 중** | `grim` 화면 캡처 지원. 입력 주입은 RemoteDesktop/EIS 포털 동의 전까지 fail-closed. |

---

## 모델 연동

**17개 내장 프리셋**을 제공합니다. 자격 증명은 **macOS 키체인**(Windows/Linux는 소유자 전용 로컬 파일)에 저장되며 JSON 내보내기에 포함되지 않습니다.

| 분류 | 지원 목록 | 설명 |
| :--- | :--- | :--- |
| **로컬 CLI** | `Codex CLI`, `Claude Code CLI`, `Gemini CLI` | 자동 감지, `0o700` 읽기 전용 / 도구 비활성 임시 샌드박스, `keep_local` 시 차단. |
| **로컬 엔진** | `Ollama`, `LM Studio`, `vLLM` | localhost 자동 탐색, 스크린샷이 기기 밖으로 나가지 않음. |
| **클라우드 API** | 11개 프리셋(`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `xAI`, `DeepSeek`, `Bailian`, `Zhipu`, `Moonshot`, `Volcengine`, `SiliconFlow`) | 역할 간 키 공유, 계층형 HTTP/WS 확인, 속도·해상도 조절. |
| **실시간 음성** | `OpenAI Realtime`, `Gemini Live` | 양방향 음성, `EnergyVAD`, 즉시 끼어들기, 안전 게이트 도구 호출. |

<p align="center">
  <img src="assets/screenshots/settings-models.png" alt="MateDive 미니멀 모델 및 CLI 설정" width="520" />
</p>

<p align="center">
  <sub>미니멀한 설정 → 모델 화면(실제 프런트엔드 캡처; CLI 클라우드 처리 여부가 화면에 명시됨).</sub>
</p>

---

## 자주 묻는 질문, 알려진 제한 및 로드맵

**자동 업데이트는 어떻게 동작하나요?**
시작 6초 후 GitHub Releases의 Ed25519 서명된 [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json)을 조용히 확인하며, **설정 → 소프트웨어 업데이트** 또는 트레이 메뉴에서도 수동 확인할 수 있습니다. `requireSignedVersion: true`가 적용되어 서명 검증 완료 전에는 실행 중인 작업이나 서비스를 중지하지 않습니다.

**`keep_local`은 `Codex`, `Claude Code`, `Gemini` CLI를 차단하나요?**
네. 해당 CLI들은 클라우드 서비스로 스크린샷을 처리하므로 `keep_local`에서 fail-closed로 차단됩니다. 완전 오프라인 환경에서는 `Ollama`, `LM Studio`, `vLLM`을 사용하세요.

**macOS에서 화면 기록 권한을 켰는데 바로 적용되지 않는 이유는 무엇인가요?**
macOS 정책상 권한 허용 후 앱을 다시 시작해야 합니다. `PermissionDock`의 **다시 시작** 버튼을 눌러 주세요.

**API 키는 어디에 저장되나요?**
macOS는 시스템 키체인, Windows/Linux는 소유자 전용 로컬 파일에 저장됩니다. 내보낸 JSON에는 비밀 정보가 포함되지 않습니다.

**Wayland에서 클릭이나 입력이 되지 않는 이유는 무엇인가요?**
Wayland는 동의 없는 합성 입력을 기본적으로 차단합니다. RemoteDesktop/EIS 포털 지원 전까지 fail-closed를 유지합니다.

### 알려진 제한

- Wayland 입력 주입은 아직 지원하지 않습니다(화면 캡처 전용).
- macOS 화면 기록은 최초 허용 후 앱 재시작이 필요합니다.
- Windows 및 Linux 네이티브 런타임 검증은 로컬 macOS 환경이 아닌 CI에서 수행됩니다.

### 로드맵

- **Wayland 입력 지원** — RemoteDesktop / EIS 포털 동의 흐름 연동.
- **Windows 및 Linux 완성도 강화** — 설치 패키지 및 실제 데스크톱 앱 호환성 검증 확대.
- **네이티브 `NSPanel` 전환** — macOS에서 완전한 비활성 패널 서브클래싱 적용.
- **엔터프라이즈 거버넌스** — `MateGovern`, `MateHive`, `MateOne`용 Java/Spring Boot 제어 평면 참조 구현.

---

## 문서

- [온라인 문서 사이트 (5개 언어)](docs/README.md)
- [시스템 아키텍처 및 Crate 의존성](docs/architecture/overview.md)
- [서명 및 자동 업데이트 가이드](docs/release/signing-and-auto-updates.md)
- [v0.1.0 릴리스 노트 및 체크섬](docs/releases/v0.1.0.md)
- [멀티 플랫폼 로드맵](docs/architecture/multi-platform-roadmap.md)
- [Freefall 비교 매트릭스](docs/architecture/freefall-parity-matrix.md)
- [엔지니어링 및 안전 표준](docs/harness/engineering-standards.md)
- [개발 대장](docs/development/LEDGER.md)
- [Java 거버넌스 SPI 명세](integrations/java-governance/README.md)

## 기여하기

PR을 환영합니다. 변경은 간결하게 유지하고, fail-closed 안전 불변량을 지키며, PR 전 `./scripts/verify.sh`를 실행해 주세요. 자세한 기준은 [엔지니어링 및 안전 표준](docs/harness/engineering-standards.md)을 참고하세요.

## 라이선스

MIT — [LICENSE](LICENSE) 및 [NOTICE](NOTICE)를 참조하세요.
