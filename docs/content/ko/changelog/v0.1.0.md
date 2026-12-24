# v0.1.0 릴리스 노트

네이티브 macOS, Windows, Linux 설치 파일과 Ed25519 서명 앱 내 자동 업데이트를 포함한 MateDive 공식 첫 릴리스(`v0.1.0`, 커밋 `f653b2b`, `2026-12-24` 발행)입니다.

- **GitHub Release**: https://github.com/mateaix/matedive/releases/tag/v0.1.0
- **자동 업데이트 매니페스트**: https://github.com/mateaix/matedive/releases/latest/download/latest.json
- **CI 실행 (`51542727627`)**: `macos-latest`, `ubuntu-24.04`(Xvfb X11 E2E 포함), `windows-latest` — 모두 통과.
- **릴리스 실행 (`51545281434`)**: 3개 플랫폼 번들 + `SHA256SUMS` — 모두 통과.

## 릴리스 아티팩트 및 SHA-256

| 파일 | 크기 | 참고 | SHA-256 |
| :--- | ---: | :--- | :--- |
| `MateDive_0.1.0_aarch64.dmg` | 8.3 MB | macOS Developer ID 서명, 공증 및 스테이플 | `17767a8d819d64b1853d1546b14c65d2224cdcbbd019223b3e9ffbba122bb0fc` |
| `MateDive_0.1.0_aarch64.app.tar.gz` | 8.0 MB | macOS 업데이터 아카이브 (`version:0.1.0`) | `be9f4a3750b7c6296f1cc63a107c50927d9fe0621434e6ac8ce1247c212de604` |
| `MateDive_0.1.0_aarch64.app.tar.gz.sig` | 444 B | macOS Ed25519 서명 | `1d320aeec4407660da2387513eae869b2d5445774968a38a4c19211c63eff1df` |
| `MateDive_0.1.0_x64-setup.exe` | 5.9 MB | Windows x64 NSIS (`version:0.1.0`) | `2c14c9c419caedeb6135bf29f31e36fe0a7dae4017608314e5a0e4e364a8f99a` |
| `MateDive_0.1.0_x64-setup.exe.sig` | 436 B | Windows Ed25519 서명 | `6d94b9089a06b25a22475f609d7022cd49cbccb657609a2721618dc75fad4aae` |
| `MateDive_0.1.0_x64_en-US.msi` | 8.6 MB | Windows x64 MSI 설치 파일 | `4790fc4cc81e2d02971a7aec09397b2c3c0d9ae9d51531b0e81e217b079a36ce` |
| `MateDive_0.1.0_amd64.AppImage` | 84 MB | Linux x86_64 AppImage (`version:0.1.0`) | `c4a154ff6e8e66bc5d37478e623883af5812a513df2e342d1adb9a552a3004f0` |
| `MateDive_0.1.0_amd64.AppImage.sig` | 440 B | Linux Ed25519 서명 | `9bd898edaa7fd44d547514e97e4f8f8c61291afe9f1507a3a5fb9919defc5991` |
| `MateDive_0.1.0_amd64.deb` | 9.6 MB | Linux x86_64 Debian/Ubuntu | `345264a12c5f39ccceb4c888865bd8b9f48a157430c5601941bae070a76c0189` |
| `latest.json` | 2.0 KB | 서명된 3개 OS 업데이터 매니페스트 | `a2dbc5a095dbc4f9db4bea72cf52dc61aab8f3f750bd280b584b38be2421f2bc` |
| `SHA256SUMS` | 951 B | 전체 체크섬 매니페스트 | — |

## Apple 공증 ID

- **신원**: `Developer ID Application: Beijing Daotiandi Technology Co., Ltd. (5C8T5KLB8W)`
- **앱 제출 ID**: `cf2710ba-67d3-4945-978b-35ec96a39483` (`Accepted`, 스테이플 완료, `spctl: accepted`)
- **DMG 제출 ID**: `d9fa4045-aec4-4a15-bcee-80a8e121a7bd` (`Accepted`, 스테이플 완료, `spctl: accepted`)

## 자주 묻는 질문

- **`keep_local`이 `Codex`, `Claude Code`, `Gemini` CLI를 차단하나요?** 예 — 클라우드 서비스로 스크린샷을 처리하므로 `keep_local`이 fail-closed로 차단합니다. 오프라인에서는 `Ollama`, `LM Studio`, `vLLM`을 사용하세요.
- **macOS에서 화면 기록 권한이 즉시 적용되지 않는 이유는 무엇인가요?** 최초 허용 후 macOS에서 재시작이 필요합니다. `PermissionDock` 내부의 **재시작**을 클릭하세요.
- **API 키는 어디에 저장되나요?** macOS에서는 macOS Keychain, Windows와 Linux에서는 소유자 전용 비공개 로컬 파일에 저장됩니다.
- **Wayland가 캡처 전용인 이유는 무엇인가요?** Wayland는 설계상 동의 없는 합성 입력을 차단하며, RemoteDesktop/EIS 포털 지원 전까지 MateDive는 fail-closed를 유지합니다.

## 알려진 제한 사항 및 로드맵

- **제한 사항**: Wayland 입력 주입 불가(캡처 전용); macOS 화면 기록은 최초 1회 재시작 필요; Windows/Linux 네이티브 런타임은 CI에서 검증됨.
- **로드맵**: RemoteDesktop/EIS 기반 Wayland 입력, Windows/Linux 실제 데스크톱 앱 검증, macOS 네이티브 `NSPanel` 업그레이드, Java/Spring Boot 엔터프라이즈 거버넌스 참조 구현.
