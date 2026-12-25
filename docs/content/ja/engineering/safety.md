# 安全性とプライバシー

音声・ローカルコマンド・クラウドモデル・CLI・MCP のいずれの経路でも、必ず同一の fail-closed `SafetyGate` を通過します。

## fail-closed 不変量

- **拒否優先・確認次位・許可最終** — 異常応答・曖昧対象・タイムアウト・パスワード欄検出失敗では絶対に無断実行しません。
- **型付きコマンドのみ** — 生のシェル文字列を直接実行せず、`dive_protocol::Command` AST として審査します。
- **線形時間ルール** — バックトラックのない Rust `regex` と決定論的難読化解除を用い、2,000 文字超の攻撃入力をテスト済み。
- **プロセス同一性バインド** — プライベート取得・バックグラウンド実行は `(pid, start_time)` で厳密に紐付けます。
- **安全解放保証** — 中断・エラー・Drop 時は `HeldState` がドラッグ開始点へ戻ってボタンを解放し、キーを逆順で解放します。

## 引き継ぎと緊急停止

- **統一 `InputArbiter`** — macOS（`CGEventTap`）、Windows（`WH_MOUSE_LL`/`WH_KEYBOARD_LL`）、Linux X11（`XInput2`）で `Standard` / `Sensitive` / `Assistive` の感度制御。
- **実行中の入力** — `自動` モードでは HUD 内操作のみ免除してライブ修正できますが、**`Esc` は常に非免除**です。
- **緊急停止（`Esc ×2`）** — `KillSwitch` を発動し、キューを消去し、音声/Live を停止して押下中入力を解放します。

## プライバシーとマスキング

- **パスワード欄マスク** — 送信前に BGRA バッファ上でパスワード欄を遮蔽します。
- **秘密情報ゼロログ** — ログ・エラー・監査イベントは `dive_safety::redact` と制御/bidi 文字除去を通します。
- **`keep_local` 出口制限** — クラウド API とクラウド処理 CLI（`Codex` / `Claude Code` / `Gemini`）を遮断します。
- **所有者限定保存** — 設定・監査 JSONL は `0o600`（ディレクトリ `0o700`）、シンボリック/ハードリンクを拒否します。

## 単調強化ガバナンス SPI

`v0.1.0` は JVM も DB も不要で単体動作します。任意の企業統制基盤（`MateGovern` / `MateHive` / `MateOne`）は `dive-governance` 経由・HMAC-SHA256 + TTL 防御付きで接続でき、**制約を強化できるのみ**でローカル安全を弱められません。ループバック HTTP サーバー（`dive-governance`・`dive-mcp`）は CSPRNG Bearer トークンに加え、`Host`・`Origin`・`Sec-Fetch-Site` クロスサイト防御を強制します。
