# 권한 및 준비 상태

MateDive는 화면을 관찰하고 안전한 작업을 전송하며 사용자의 개입을 감지하는 데 필요한 최소한의 OS 권한만 요청합니다.

## macOS 권한

**작업 공간 → 준비 상태 및 개인정보**를 열고 누락된 항목을 클릭해 드래그 허용 방식의 `PermissionDock`을 여세요:

| 권한 | 목적 | 재시작 필요 여부 |
| :--- | :--- | :--- |
| **화면 기록** | 화면 내용을 이해하기 위해 프레임을 캡처합니다. | 예 — `PermissionDock`에서 **재시작** 클릭. |
| **손쉬운 사용** | UI 컨트롤을 검사하고 백그라운드 대상 작업을 수행합니다. | 아니요 |
| **입력 모니터링** | 물리적 제어권 인계와 `Esc` 두 번 누르기 긴급 정지를 감지합니다. | 권장 |
| **마이크** *(선택)* | 음성 입력 및 실시간 오디오 세션에만 사용됩니다. | 아니요 |

> 공식 `v0.1.0` macOS 릴리스는 정식 Developer ID 서명, Apple 공증, 스테이플이 완료되어 앱 내 업데이트 이후에도 TCC 권한이 유지됩니다.

## Windows 및 Linux 준비 상태

- **Windows (실험적)**: 순수 Rust 백엔드(`windows-sys` GDI 캡처 + `WDA_EXCLUDEFROMCAPTURE`, `SendInput`, 엄격한 UIPI 무결성 게이트, 저수준 훅, `windows 0.62` STA COM UIA). CI(`windows-latest`)에서 네이티브 빌드 및 테스트 통과.
- **Linux X11 (실험적)**: 순수 Rust 백엔드(`x11rb` X11/RandR/XTest, `XInput2` 인계 모니터, `zbus` AT-SPI2 워커). CI(`ubuntu-24.04`, Xvfb 라이브 X11 E2E 포함)에서 네이티브 빌드 및 테스트 통과.
- **Linux Wayland (캡처 전용)**: `grim`을 통한 화면 캡처만 동작합니다. RemoteDesktop/EIS 포털 동의 지원 전까지 포인터 및 키보드 주입은 fail-closed 상태를 유지합니다.

## 진단

터미널 또는 **설정**에서 언제든 자가 진단을 실행할 수 있습니다:

```bash
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json
```

모든 진단 출력은 마스킹 처리되며 API 키, 입력 텍스트, 비밀번호 내용을 절대 출력하지 않습니다.
