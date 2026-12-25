# MCP 및 CLI

MateDive는 강타입 9개 도구 MCP 서버와 오프라인 검증, 진단, 계획 수립, 에디터 연동을 위한 독립 실행형 `matedive-cli` 바이너리를 제공합니다.

## 9개 도구 MCP 서버

기본적으로 비활성화되어 있습니다(로컬 우선). **설정 → 제어 평면**에서 루프백 HTTP를 활성화하거나 `stdio`를 직접 실행하세요:

- 모든 도구 호출은 데스크톱 HUD와 동일한 `SafetyGate` 및 거버넌스 감사 훅을 거칩니다.
- 루프백 HTTP는 CSPRNG bearer 토큰(`>= 32` ASCII 문자, 상수 시간 비교)과 함께 `Host`, `Origin`, `Sec-Fetch-Site` CSRF/DNS 리바인딩 방어를 강제합니다.
- `stdio` 전송은 취소 안전하며 선점 가능합니다.

## 코딩 에이전트 연결

`claude-code`, `codex`, `opencode`, `cursor`, `antigravity`용 MCP 설정을 미리 보거나 적용하세요:

```bash
# 파일을 수정하지 않고 변경 사항 미리보기
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json

# 지원 대상: claude-code | codex | opencode | cursor | antigravity
cargo run -p dive-runtime --bin matedive-cli -- connect codex --dry-run

# 또는 패키징된 플러그인 및 SKILL.md 래퍼 사용
./plugin/matedive-computer-use/install_plugin.sh codex --dry-run
```

TOML 설정 파일 쓰기는 `toml_edit`을 사용하며 모든 쓰기에 symlink 및 `O_NOFOLLOW` 가드와 원자적 교체를 적용합니다.

## 핵심 CLI 명령

```bash
# 오프라인 엔드투엔드 스모크 테스트
cargo run -p dive-runtime --bin matedive-cli -- smoke

# 마스킹된 자가 진단 (텍스트 또는 JSON)
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json

# 가짜 모델로 단일 오프라인 계획 미리보기 (replay, mcp 서브커맨드도 제공)
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake
```
