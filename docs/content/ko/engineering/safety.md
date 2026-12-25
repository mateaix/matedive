# 안전성 및 개인정보 보호

음성, 로컬 즉시 명령, 클라우드 모델, CLI, MCP 등 모든 경로의 작업은 동일한 fail-closed `SafetyGate`를 통과합니다.

## Fail-closed 불변 조건

- **거부 우선, 확인 다음, 허용은 마지막** — 잘못된 모델/판단기 출력, 모호한 대상, 타임아웃, 보안 입력 필드 감지 실패 시 절대 조용히 실행하지 않습니다.
- **타입화된 명령만 허용** — 파싱을 우회하는 원시 셸 문자열은 없으며, 모든 채널이 `SafetyGate`가 평가하는 `dive_protocol::Command` AST 노드를 생성합니다.
- **선형 시간 거부 규칙** — 백트래킹 엔진 없이 Rust `regex`와 결정론적 bash/PowerShell 난독화 해제를 사용하며 2,000자 이상의 적대적 페이로드로 검증됩니다.
- **프로세스 신원 바인딩** — 프라이빗 캡처와 백그라운드 실행은 PID 단독이 아닌 `(pid, start_time)`에 바인딩됩니다.
- **안전한 해제 보장** — 취소, 오류, 드롭 시 `HeldState`가 드래그 원점에서 마우스 버튼을 떼고 눌린 키를 역순으로 해제합니다.

## 제어권 인계 및 긴급 정지

- **통합 `InputArbiter`** — macOS(`CGEventTap`), Windows(`WH_MOUSE_LL`/`WH_KEYBOARD_LL`), Linux X11(`XInput2`)에서 `Standard`, `Sensitive`, `Assistive` 임계값으로 동작합니다.
- **작업 중 입력** — `Automatic` 모드는 HUD 자체 상호작용만 예외 처리해 실시간 방향 수정을 허용하며, **`Esc`는 절대 예외 처리되지 않습니다**.
- **긴급 정지 (`Esc ×2`)** — `KillSwitch`를 작동시켜 대기열 작업을 비우고 음성/Live를 즉시 중단하며 유지 중인 입력을 해제합니다.

## 개인정보 보호 및 마스킹

- **비밀번호 마스킹** — 보안 텍스트 필드는 프레임이 기기를 떠나기 전 BGRA 버퍼에서 마스킹됩니다.
- **비밀정보 로깅 금지** — 오류, 로그, 감사 이벤트는 `dive_safety::redact`를 통과하며 제어/bidi/비가시 문자를 제거합니다.
- **`keep_local` 외부 전송 게이트** — 모든 클라우드 API와 클라우드 기반 CLI(`Codex`, `Claude Code`, `Gemini`)를 차단합니다.
- **소유자 전용 저장소** — 로컬 설정 및 순환 감사 JSONL 파일은 `0o600`(디렉터리 `0o700`) 권한과 symlink/hardlink 거부를 강제합니다.

## 단조 강화 거버넌스 SPI

`v0.1.0`은 JVM이나 데이터베이스 없이 100% 독립 실행됩니다. 선택적 엔터프라이즈 제어 평면(`MateGovern`, `MateHive`, `MateOne`)은 HMAC-SHA256 + TTL 재전송 방지를 사용하는 `dive-governance`로 연결되며 **규칙을 강화하는 것만 가능**합니다. 로컬 안전 정책을 약화하거나 사용자 확인을 우회할 수 없습니다. 루프백 HTTP 서버(`dive-governance`, `dive-mcp`)는 CSPRNG bearer 토큰과 함께 `Host`, `Origin`, `Sec-Fetch-Site` 교차 사이트 방어도 강제합니다.
