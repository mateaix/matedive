<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <strong>日本語</strong> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.ko.md">한국어</a>
</p>

<h2 align="center">意図を、動きに。</h2>

<p align="center">
  画面を見て、実際のアプリを操作し、主導権は常にあなたの手元に残す。<br />
  Rust 製・ローカルファーストのデスクトップエージェント。JVM 不要、外部 DB 不要、MIT ライセンス。
</p>

<p align="center">
  <code>v0.1.0</code> ·
  <code>Rust 2024</code> ·
  <code>Tauri 2 + React 19</code> ·
  <code>macOS / Windows / Linux</code> ·
  <code>MIT</code>
</p>

<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive ワークスペース HUD" width="48%" />
  &nbsp;
  <img src="assets/screenshots/settings-models.png" alt="MateDive モデル設定" width="48%" />
</p>

<p align="center">
  <sub>ビルド済みデスクトップフロントエンドの実キャプチャ（Tauri ホスト未接続のブラウザプレビュー表示）。</sub>
</p>

---

## MateDive が選ばれる理由

**ネイティブ速度、余計な依存なし。**
実行プレーンは純粋な Rust（`Edition 2024` / Cargo Resolver `3`）。よく使う操作（`open`、`scroll`、`zoom`、`undo`）は LLM を介さず、決定論的なローカル経路（目標 `<= 25ms` p50）で完了します。

**すでにあるモデルをそのまま活用。**
`Codex CLI`、`Claude Code CLI`、`Gemini CLI` を自動検出し、各実行を `0o700` の読み取り専用・ツール無効化一時サンドボックスに隔離します（`0o600` のマスク済み JPEG は終了時に自動削除）。`Ollama`、`LM Studio`、`vLLM` などのローカルエンジンと 11 のグローバル・中国向け API プリセット（計 17 種）にも対応し、macOS キーチェーン保存（Windows/Linux はローカル秘密ファイル）とキーなし JSON 入出力を備えています。

**必要なときだけ、静かに現れる。**
画面端のフローティングピルは作業を邪魔しません。ディスプレイごとの透過クリック透過オーバーレイが独立 AI カーソル、強調表示、ドラッグ許可対応の `PermissionDock` を描画します。デスクトップ UI は 5 言語対応（`en`、`zh-CN`、`ja`、`es`、`ko` — **333 キー × 5**）。

**fail-closed の安全性。常にあなたの管理下。**
マウスやキーボードに触れると即座に一時停止し、`Esc ×2` で全動作を停止します。パスワード欄は送信前にマスクされ、`keep_local` 有効時はクラウド接続（クラウド利用 CLI を含む）をすべて遮断します。任意の Java/Spring Boot ガバナンス（`MateGovern`、`MateHive`、`MateOne`）はルールを厳格化することのみ可能で、`dive-safety` を弱めることはできません。

---

## 仕組み

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive リアルタイム実行パイプライン" width="100%" />
</p>

<p align="center">
  <sub>ベクターソース：<a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 4 つの操作モード

| モード | OS 操作 | 動作 |
| :--- | :--- | :--- |
| **Dry-run** | なし | OS イベントを送らず、計画と監査のみ記録します。 |
| **Guide** | なし | 変更を伴わないコマンドで指示・強調表示のみ行います。 |
| **Background** | 対象アプリ | フォーカスを奪わず、アクセシビリティと対象指定イベントで操作します。 |
| **Drive** | 実マウス/キーボード | 安全ゲートの保護下で実際に操作します。ガバナンスで制限されない限り既定で有効です。 |

---

## アーキテクチャ

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive システムアーキテクチャ" width="100%" />
</p>

<p align="center">
  <sub>ベクターソース：<a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a></sub>
</p>

### ワークスペース構成

| パス | 役割 |
| :--- | :--- |
| `apps/desktop/` | Tauri 2（`src-tauri`）+ React 19 + TypeScript + Vite + Tailwind CSS 4 デスクトップアプリ（5 言語 UI）。 |
| `crates/dive-protocol`, `dive-safety`, `dive-governance` | Wire v1 プロトコル、型付き `Command` AST、fail-closed `SafetyGate`、`keep_local` 制御、`LocalGovernance` SPI、`0o600` ローテーション監査 JSONL。 |
| `crates/dive-runtime`, `dive-model`, `dive-live`, `dive-voice` | Agent Harness、即時コマンド経路、`StreamGuard`、CLI/ローカル/クラウドモデル、ライブ音声（`OpenAI Realtime` / `Gemini Live`）、`EnergyVAD`。 |
| `crates/dive-capture`, `dive-vision`, `dive-grounding`, `dive-action`, `dive-overlay` | 差分キャプチャ、アクセシビリティ表・3 層位置特定、座標変換、アクション実行、OS 非依存オーバーレイ計算・状態管理。 |
| `crates/dive-macos`, `dive-windows`, `dive-linux`, `dive-mcp` | 各 OS ネイティブアダプタおよび 9 ツール型付き MCP サーバー（ループバック HTTP・キャンセル安全かつプリエンプティブな `stdio`）。 |
| `protocols/`, `integrations/java-governance/`, `tests/e2e/`, `benchmarks/`, `xtask/` | JSON Schema v1 契約、任意の Java/Spring Boot 連携仕様、5 件の E2E、11 件の Criterion ベンチマーク、検証タスク。 |

### プラットフォーム対応状況

| プラットフォーム | 実装 | 状態 |
| :--- | :--- | :--- |
| **macOS** | Quartz、`SCStream`、Accessibility API、透過クリック透過 `NSWindow` | ローカル・CI で実動作検証済み |
| **Windows** | Pure Rust `windows-sys` GDI、`SendInput`、UIPI ゲート、低レベルフック、`windows 0.62` UIA | ローカルでクロスコンパイル・CI でネイティブ構築/テスト（`windows-latest`） |
| **Linux (X11)** | `x11rb` X11/RandR/XTest、`XInput2` 監視、`zbus 6.8` AT-SPI2 | ローカルでクロスコンパイル・CI でネイティブ構築/テスト（`ubuntu-24.04`） |
| **Linux (Wayland)** | `grim` 画面キャプチャ | キャプチャ専用。入力注入は RemoteDesktop/EIS ポータル許可まで fail-closed |

---

## クイックスタート

```bash
# 全体検証（フロントエンド、fmt、clippy -D warnings、テスト、スキーマ、smoke、doctor、クロスチェック）
./scripts/verify.sh

# デスクトップアプリを開発モードで起動
cd apps/desktop && npm install && npx tauri dev

# macOS バンドルをビルド（.app / .dmg）
cd apps/desktop && npx tauri build --bundles app,dmg

# CLI 診断・安全リプレイ・MCP ホスト接続
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
```

---

## ドキュメント

- [システムアーキテクチャ](docs/architecture/overview.md)
- [Freefall 対比マトリクス](docs/architecture/freefall-parity-matrix.md)
- [エンジニアリング基準](docs/harness/engineering-standards.md)
- [開発台帳](docs/development/LEDGER.md)
- [Java ガバナンス連携仕様](integrations/java-governance/README.md)

## ライセンス

MIT — [LICENSE](LICENSE) および [NOTICE](NOTICE) を参照してください。
