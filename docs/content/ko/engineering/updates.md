# 서명된 자동 업데이트

MateDive는 macOS, Windows, Linux 전반에서 Ed25519 서명 앱 내 자동 업데이트(`tauri-plugin-updater` `2.14.1`)를 제공합니다.

## 업데이트 동작 방식

1. **시작 시 무음 확인** — 앱 연결 6초 후 `https://github.com/mateaix/matedive/releases/latest/download/latest.json`의 서명된 매니페스트를 조회합니다.
2. **수동 확인** — **설정 → 소프트웨어 업데이트** 또는 시스템 트레이 메뉴(**Check for Updates...**)에서 언제든 실행할 수 있습니다.
3. **업데이트 배지** — 새 버전이 있으면 **설정** 탭에 은은한 점이 표시됩니다.
4. **다운로드 및 재시작** — 정제된 릴리스 노트를 확인하고 실시간 다운로드 진행률을 본 뒤 새 버전으로 깔끔하게 재시작합니다.

## 암호화 및 런타임 보안

- **고정 Ed25519 공개 키** — `apps/desktop/src-tauri/tauri.conf.json`에 내장되어 있습니다(`~/.tauri/matedive.key.pub`와 일치).
- **`requireSignedVersion: true`** — 변조된 매니페스트가 더 높은 버전 번호와 이전의 유효 서명 아티팩트를 조합하는 것을 차단합니다.
- **웹뷰 직접 우회 차단** — `capabilities/default.json`에서 `updater:default`를 의도적으로 제외했습니다. 모든 확인 및 설치는 `require_window("main")`이 적용된 `check_desktop_update` 및 `install_desktop_update`를 통해서만 실행됩니다.
- **종료 전 다운로드 및 검증** — `update.download(...)`가 Ed25519 서명과 서명된 버전을 먼저 검증한 **뒤에** `agent_busy`를 잠그고, `TalkGuard`를 비우고, 음성/Live/오버레이 확인 및 로컬 MCP/거버넌스 서버를 종료하고, `update.install(bytes)`를 호출합니다.
- **작업 중 중단 방지** — 작업 실행 중에는 설치를 거부하며, 업데이트 설치 중에는 `run_agent_prompt`가 즉시 실패 반환합니다.
- **정제된 출력** — 오류와 릴리스 노트에서 제어, bidi, 비가시 Unicode 문자를 제거합니다.

## 플랫폼별 업데이트 동작

| 플랫폼 | 업데이터 아티팩트 | 설치 모드 |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_<ver>_aarch64.app.tar.gz` + `.sig` | 스테이플·공증된 `.app` 아카이브 교체 및 자동 재시작. |
| **Windows (x64)** | `MateDive_<ver>_x64-setup.exe` + `.sig` | NSIS `passive` 설치 프로그램; 정리 후 프로세스 정상 종료. |
| **Linux (x86_64)** | `MateDive_<ver>_amd64.AppImage` + `.sig` | 포터블 AppImage 교체 및 재시작. |

## 서명 및 공증 런북

릴리스 엔지니어는 `apps/desktop/.env`와 `~/.tauri/matedive.key`를 git 외부에 권한 `600`으로 보관합니다. macOS에서는 `scripts/desktop-release-macos.sh --bundles app,dmg --require-notarize --install`이 Developer ID 서명, Apple 공증, 스테이플을 강제하고 공증이 성공한 **이후에만** `.app.tar.gz`를 패키징합니다. 전체 절차는 저장소의 `docs/release/signing-and-auto-updates.md`를 참고하세요.
