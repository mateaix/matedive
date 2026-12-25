# MateDive ドキュメント

Python/JVM 不要の純 Rust デスクトップエージェント。日常操作はローカル即時経路（目標 `<= 25ms` p50）で処理し、既存の `Claude Code` / `Codex` / `Gemini` CLI ログインを追加 API キーなしでそのまま再利用できます。

## はじめに読む

- [MateDive をインストール](install.md) — macOS / Windows / Linux 向け `v0.1.0` 公式インストーラー、またはソースビルド。
- [権限と準備状況](permissions.md) — `PermissionDock` で macOS の画面収録・アクセシビリティ・入力監視・マイクを設定。
- [モードと操作設定](../guide/modes.md) — `Dry-run` / `Guide` / `Background` / `Drive` の切り替えと引き継ぎ感度調整。
- [モデル・CLI・音声](../guide/models.md) — `Codex` / `Claude Code` / `Gemini` CLI の再利用、ローカルエンジン、クラウド API。
- [MCP と CLI](../guide/mcp.md) — 9 ツール型付き MCP サーバーと `matedive-cli` で開発ツールと連携。
- [アーキテクチャ](../engineering/architecture.md) — 4 層構成、3 つの実行チャネル、16 crate の非循環 DAG。
- [安全性とプライバシー](../engineering/safety.md) — fail-closed ゲート、パスワードマスク、`keep_local`、単調強化ガバナンス。
- [署名付き自動更新](../engineering/updates.md) — Ed25519 公開鍵固定、`requireSignedVersion`、Apple 公証。
- [変更履歴](../changelog/index.md) — バージョン別のリリースノート、SHA-256、公証 ID、FAQ、ロードマップ。
