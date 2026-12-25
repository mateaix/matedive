# MCP と CLI

型付き 9 ツール MCP サーバーと単体バイナリ `matedive-cli` により、検証・診断・外部エージェント接続を行えます。

## 9 ツール MCP サーバー

既定では無効（ローカルファースト）。**設定 → コントロールプレーン** からループバック HTTP を起動するか、`stdio` で直接起動できます。

- 全ツール呼び出しがデスクトップ HUD と同じ `SafetyGate` と監査フックを通過。
- ループバック HTTP は `Host`・`Origin`・`Sec-Fetch-Site` クロスサイト / DNS リバインディング防御と CSPRNG Bearer トークン（32 文字以上の ASCII、定数時間比較）を必須化。
- `stdio` トランスポートはキャンセル安全かつプリエンプティブ。

## コーディングエージェント接続

`claude-code`、`codex`、`opencode`、`cursor`、`antigravity` 向け設定をプレビュー・適用できます。

```bash
# ファイルを変更せず差分だけ確認
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json

# 他対応ホスト: claude-code | codex | opencode | cursor | antigravity
cargo run -p dive-runtime --bin matedive-cli -- connect codex --dry-run

# 同梱プラグイン & SKILL.md ラッパーを使用する場合
./plugin/matedive-computer-use/install_plugin.sh codex --dry-run
```

TOML 設定は `toml_edit` で編集し、シンボリックリンク/`O_NOFOLLOW` 検証とアトミック置換で安全に書き込みます。

## 主要な CLI コマンド

```bash
# オフライン E2E スモーク検証
cargo run -p dive-runtime --bin matedive-cli -- smoke

# マスク済み自己診断（テキスト / JSON）
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json

# フェイクモデルで単発プランを確認（他に replay・mcp も利用可能）
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake
```
