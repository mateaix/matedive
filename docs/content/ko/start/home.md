# MateDive 문서

Python/JVM 없이 순수 Rust로 동작하며 일상 명령을 로컬 즉시 채널(목표 `<= 25ms` p50)로 처리하고, 로그인된 `Claude Code`, `Codex`, `Gemini` CLI를 추가 API 키 없이 그대로 재사용하는 데스크톱 에이전트입니다.

## 시작하기

- [MateDive 설치](install.md) — macOS, Windows, Linux용 서명된 `v0.1.0` 설치 파일을 내려받거나 소스에서 빌드하세요.
- [권한 및 준비 상태](permissions.md) — `PermissionDock`으로 macOS 화면 기록, 손쉬운 사용, 입력 모니터링, 마이크 권한을 설정하세요.
- [모드 및 제어](../guide/modes.md) — `Dry-run`, `Guide`, `Background`, `Drive` 모드를 전환하고 제어권 인계 민감도를 조정하세요.
- [모델, CLI 및 음성](../guide/models.md) — `Codex`, `Claude Code`, `Gemini` CLI를 재사용하거나 로컬 엔진 및 클라우드 API를 연결하세요.
- [MCP 및 CLI](../guide/mcp.md) — 9개 도구 MCP 서버와 `matedive-cli`로 에디터 및 에이전트를 연결하세요.
- [아키텍처](../engineering/architecture.md) — 4계층 구조, 3가지 실행 채널, 16개 크레이트 비순환 DAG를 확인하세요.
- [안전성 및 개인정보 보호](../engineering/safety.md) — Fail-closed 게이트, 비밀번호 마스킹, `keep_local`, 단조 강화 거버넌스를 알아보세요.
- [서명된 자동 업데이트](../engineering/updates.md) — 고정 Ed25519 검증, `requireSignedVersion`, Apple 공증 흐름을 설명합니다.
- [변경 로그](../changelog/index.md) — 버전별 릴리스 노트, 검증된 SHA-256 체크섬, 공증 ID, FAQ, 로드맵을 확인하세요.
