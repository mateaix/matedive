# 変更履歴

MateDive のリリース履歴です。バージョンごとに専用の Markdown ページで管理しています。

## リリース一覧

| バージョン | 公開日 | 主な変更 |
| :--- | :--- | :--- |
| [v0.1.0](v0.1.0.md) | `2026-12-24` | macOS（Developer ID 公証）・Windows・Linux 対応の初回公式リリース。Ed25519 署名付き自動更新を内蔵。 |

- **GitHub Releases**: https://github.com/mateaix/matedive/releases
- **自動更新マニフェスト**: https://github.com/mateaix/matedive/releases/latest/download/latest.json

## バージョン管理と更新

各リリースは `docs/content/<lang>/changelog/v<major>.<minor>.<patch>.md` として配置され、ビルド時にセマンティックバージョンの降順で自動検出されます。デスクトップ版は更新前に `latest.json` で Ed25519 署名と `requireSignedVersion: true` を検証します。
