# 변경 로그

MateDive 릴리스 이력입니다. 각 버전은 개별 Markdown 페이지로 관리됩니다.

## 릴리스 목록

| 버전 | 출시일 | 주요 내용 |
| :--- | :--- | :--- |
| [v0.1.0](v0.1.0.md) | `2026-12-24` | macOS(Developer ID 공증), Windows, Linux용 첫 공식 릴리스 및 Ed25519 서명 앱 내 자동 업데이트 지원. |

- **GitHub Releases**: https://github.com/mateaix/matedive/releases
- **자동 업데이트 매니페스트**: https://github.com/mateaix/matedive/releases/latest/download/latest.json

## 버전 관리 및 업데이트

각 릴리스는 `docs/content/<lang>/changelog/v<major>.<minor>.<patch>.md` 경로에 개별 파일로 저장되며 빌드 시 시맨틱 버전 내림차순으로 자동 탐색됩니다. 데스크톱 앱은 업데이트 적용 전 `latest.json`에서 Ed25519 서명과 `requireSignedVersion: true`를 검증합니다.
