# MateDive 설치

GitHub Releases에서 사전 빌드된 `v0.1.0` 설치 파일을 내려받거나 Rust 및 Node.js로 소스에서 직접 빌드하세요.

## 빠른 설치 (macOS, 한 줄)

`sudo` 없이 정식 서명 macOS Apple Silicon `v0.1.0` 빌드를 설치합니다(최신 릴리스 추적 시 `MATEDIVE_VERSION=latest` 설정):

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

설치 스크립트는 HTTPS(TLS 1.2+)를 강제하고 충돌하는 중복 `SHA256SUMS` 항목을 거부하며, 고정된 `TeamIdentifier=5C8T5KLB8W`로 `codesign --verify --deep --strict` 및 `spctl` 검증을 통과한 뒤 백업 및 `mv`로 교체하고 `INT`/`TERM` 시 자동 롤백합니다.

## v0.1.0 다운로드

[v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0)에서 설치 파일을 내려받고 `SHA256SUMS`로 무결성을 검증하세요.

| 플랫폼 | 패키지 | 참고 |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_0.1.0_aarch64.dmg` | Developer ID 서명, Apple 공증 및 스테이플 완료; `.app.tar.gz`로 앱 내 자동 업데이트 지원. |
| **Windows (x64)** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS는 Ed25519 서명 패시브 자동 업데이트 지원; MSI는 엔터프라이즈 배포용. |
| **Linux (x86_64)** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage는 Ed25519 서명 자동 업데이트 지원; `.deb`는 Debian/Ubuntu용. |

```bash
# 다운로드한 체크섬 검증 (macOS)
shasum -a 256 -c SHA256SUMS
```

> 정식 서명된 macOS 빌드는 향후 업그레이드에서도 화면 기록, 손쉬운 사용, 입력 모니터링 권한을 유지합니다.

## 소스에서 빌드

사전 요구 사항:

- **Rust** `1.95+` 안정 툴체인 (Edition `2024`, Cargo Resolver `3`)
- **Node.js** `20.19+` / `22+` 및 `npm`
- **macOS 14+** (로컬 런타임 검증 완료 데스크톱 앱 기준; Windows 및 Linux 상태는 [아키텍처](../engineering/architecture.md) 참고)

```bash
git clone https://github.com/mateaix/matedive.git
cd matedive

# 전체 검증 실행 (frontend, fmt, clippy -D warnings, tests, schemas, smoke, doctor)
./scripts/verify.sh

# 개발 모드로 데스크톱 앱 실행
cd apps/desktop && npm install && npx tauri dev

# macOS 번들(.app 및 .dmg) 빌드
npx tauri build --bundles app,dmg
```

## 첫 실행 체크리스트

1. MateDive를 실행하고 전역 단축키 또는 트레이 아이콘으로 플로팅 캡슐을 여세요.
2. [권한 및 준비 상태](permissions.md) 안내에 따라 화면 기록, 손쉬운 사용, 입력 모니터링 권한을 허용하세요.
3. **설정 → 모델**에서 감지된 CLI, 로컬 엔진 또는 API 키를 활성화하세요.
4. `Drive`로 전환하기 전에 `open Calculator` 같은 로컬 명령이나 `Dry-run` 모드로 먼저 테스트하세요.
