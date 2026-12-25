<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="316" height="76" />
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
  <strong>純 Rust 製、Python / JVM 不要。</strong>定番コマンドはモデルを介さず目標 <code>&lt;= 25ms</code> p50。<br />
  ログイン済みの <strong>Claude Code</strong>・<strong>Codex</strong>・<strong>Gemini CLI</strong> を追加 API キーなしで再利用。<br />
  <strong>Ollama</strong> / <strong>LM Studio</strong> による完全オフライン運用にも対応。
</p>

<p align="center">
  <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/MateDive_0.1.0_aarch64.dmg"><strong>macOS 版をダウンロード (DMG)</strong></a> ·
  <a href="https://github.com/mateaix/matedive/releases/tag/v0.1.0">Windows &amp; Linux</a> ·
  <a href="#クイックスタート">クイックスタート</a> ·
  <a href="#アーキテクチャ">アーキテクチャ</a> ·
  <a href="#安全性と制御">安全性</a> ·
  <a href="#ライセンス">MIT ライセンス</a>
</p>

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

<p align="center">
  <sub>macOS arm64 Developer ID 署名・公証済み · <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/SHA256SUMS"><code>SHA256SUMS</code></a> 検証 · <code>sudo</code> 不要 · パスワード管理アプリを撮影前マスク · マウス操作または <code>Esc ×2</code> で即時引き継ぎ</sub>
</p>

---

## 製品プレビュー

<p align="center">
  <img src="assets/demo/matedive-demo.gif" alt="MateDive + Codex CLI の 16 秒 macOS 実機ハイライト：Transformer 論文の図 1 の指し示し・囲み、2048 プレイ、自転車に乗る鳥の描画、即時引き継ぎ" width="720" />
</p>

<p align="center">
  <sub>Codex CLI を接続した MateDive デスクトップアプリの macOS 実機録画（16 秒ハイライト・待機時間短縮）。「Attention Is All You Need」の 3 ターン読解（図 1 の表示、矢印とタイトな枠囲み、旧マーク消去後の Encoder-Decoder 段落の囲み）、2048 戦略プレイ、7 ターンの自転車に乗る鳥の描画、クリックによる即時一時停止を収録。<a href="docs/public/media/matedive-demo.mp4">フル 66 秒 720p MP4 を見る</a>（<a href="docs/README.md">オンラインドキュメント</a>では MP4 を直接再生できます）。</sub>
</p>

<details>
<summary>デスクトップ UI の静的スクリーンショット</summary>
<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive フローティングピルとワークスペース" width="520" />
</p>
<p align="center">
  <sub>ビルド済みデスクトップフロントエンドの実キャプチャ（Tauri ホスト未接続のブラウザプレビュー）。</sub>
</p>
</details>

---

## MateDive が選ばれる理由

**ネイティブ速度、余計な依存なし。**
実行経路は Rust で動作し、JVM も外部 DB も不要です。`open`、`scroll`、`zoom`、`undo` などの定番操作はモデルを介さず、目標 `<= 25ms` p50 で完了します。

**すでにあるモデルをそのまま活用。**
ログイン済みの `Codex CLI`、`Claude Code CLI`、`Gemini CLI` を隔離された読み取り専用の一時サンドボックスで利用できます。完全ローカルなら `Ollama`、`LM Studio`、`vLLM`。さらに 11 種のクラウドプリセットにも対応します。

**必要なときだけ、静かに現れる。**
画面端の小さなフローティングピル、透過クリック透過オーバーレイ、独立 AI カーソル、ドラッグ許可対応の `PermissionDock` が作業を妨げません。

**安全性は後付けではなく構造そのもの。**
マウスやキーボードに触れると即座に一時停止し、`Esc ×2` で全動作を停止します。パスワード欄は送信前にマスクされます。

---

## 仕組み

MateDive は安全ゲート付きのシンプルなループで動きます。画面と UI ツリーを観察し、最速の経路（ローカル即時コマンドまたは隔離された CLI/モデル）を選び、OS ネイティブ操作を実行し、結果を画面で確認します。

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive 実行ループ：Observe、Understand、Act、Verify" width="100%" />
</p>

<p align="center">
  <sub>編集可能ソース：<a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 4 つの操作モード

| モード | OS 操作 | 用途 |
| :--- | :--- | :--- |
| **Dry-run** | なし | デスクトップに触れず、計画と安全判定だけを確認します。 |
| **Guide** | なし | 次のクリック先を指し示し、強調表示して説明します。 |
| **Background** | 対象アプリ | アクセシビリティと対象指定イベントで、フォーカスをなるべく奪わずに操作します。 |
| **Drive** | 実マウス/キーボード | 安全ゲートの保護下で実操作を行います。ポリシー制限がない限り既定で有効です。 |

---

## 主な機能

- **フローティングピルとオーバーレイ** — ミニマルなワークスペース、独立 AI カーソル（求心 Catmull-Rom スムーズ軌跡）、フォーカスを奪わない下部 `SubtitlePlatter` 字幕バー（二重マスキング・フィッシング防止）、強調表示、macOS 権限案内用 `PermissionDock`。
- **3 つの実行チャネル** — 5 言語対応の決定論的ローカル即時コマンド（目標 `<= 25ms` p50）、全二重ライブ音声・視覚（`OpenAI Realtime` / `Gemini Live`、`contextWindowCompression` + `sessionResumption` 長時間セッション維持）、Pure Rust `SpeechGateVad` + ループバックローカル STT 自動検出、KV-Cache 最適化 `ContextMemory`（ヒステリシス圧縮）・閉ループ視覚セルフチェック（赤い照準＋オーバーレイミラー）・実行中入力（`自動` / `一時停止`、`Esc` は常に停止）対応の多ターン計画実行。
- **モデルと CLI の自由選択** — ローカル CLI とローカルエンジンを自動検出し、17 種のプリセット、モデル速度/カーソル間隔プリセット、タスク履歴のワンクリック消去、セッション予算上限、キーなし JSON 入出力を備えます。
- **5 言語デスクトップ UI** — `en`、`zh-CN`、`ja`、`es`、`ko`（385 キー完全一致）。
- **署名付き自動更新** — `tauri-plugin-updater` を内蔵し、起動後に自動確認または **設定 → ソフトウェアアップデート** / トレイメニューから `latest.json` を確認。インストール前に Ed25519 署名と `requireSignedVersion` を検証します。
- **MCP 対応** — 9 ツール型付き MCP サーバー（ループバック HTTP・キャンセル安全かつプリエンプティブな `stdio`）。`claude-code`、`codex`、`opencode`、`cursor`、`antigravity` を 1 コマンドで接続でき、同梱プラグイン [`plugin/matedive-computer-use`](plugin/matedive-computer-use/)（`SKILL.md` + `install_plugin.sh`）も提供します。

---

## アーキテクチャ

4 つの明快な層が、高速で自立したデスクトップ制御を支えます。モデル・CLI・エンタープライズ統制は横から差し込める任意の拡張です。

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive 4 層アーキテクチャ" width="100%" />
</p>

<p align="center">
  <sub>編集可能ソース：<a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a> · 16 crate の詳細依存図：<a href="docs/architecture/overview.md">docs/architecture/overview.md</a></sub>
</p>

---

## 安全性と制御

音声・ローカルコマンド・クラウドモデル・CLI・MCP のいずれから来た操作も、同じ fail-closed 安全ゲートを通過します。

- **即時引き継ぎ** — クロスプラットフォーム統一 `InputArbiter` で感度（標準 / 高感度 / 誤操作防止）と実行中入力（`Esc` は常に非免除）を制御。
- **緊急停止** — `Esc ×2` で全動作を止め、押下中のキーやボタンを安全に解放します。
- **プライバシー優先** — パスワード欄は送信前にマスクされ、`keep_local` はクラウド利用 CLI を含む全クラウド送信を遮断します。
- **CLI の隔離実行** — `Codex`、`Claude Code`、`Gemini` CLI は `0o700` の読み取り専用・ツール無効化一時ディレクトリで動き、`0o600` の JPEG は終了時に削除されます。
- **署名付きアップデート** — Ed25519 公開鍵固定と `requireSignedVersion: true`。ダウンロードと署名検証を終えてからタスクをロックしローカルサービスを停止します。macOS 公式版は Developer ID 署名・Apple 公証・staple 済み。
- **既定はローカル監査のみ** — 監査ログは `0o600` のローカルローテーション JSONL です。ループバック HTTP サーバー（`dive-governance`・`dive-mcp`）は CSPRNG Bearer トークンおよび HMAC-SHA256 + TTL リプレイ防止に加え、`Host`・`Origin`・`Sec-Fetch-Site` クロスサイト防御を強制します。任意の Java/Spring Boot 統制基盤（`MateGovern`、`MateHive`、`MateOne`）はルールを厳格化できるのみで、ローカル安全を弱めることはできません。

---

## クイックスタート

### v0.1.0 をインストール

[v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) からビルド済みインストーラーを入手し、`SHA256SUMS` で検証してください。

| プラットフォーム | インストーラー | 補足 |
| :--- | :--- | :--- |
| **macOS（Apple Silicon）** | `MateDive_0.1.0_aarch64.dmg` | Developer ID 署名・Apple 公証・staple 済み。`.app.tar.gz` でアプリ内自動更新。 |
| **Windows（x64）** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS は署名付きパッシブ自動更新に対応。MSI は企業配布向け。 |
| **Linux（x86_64）** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage は署名付き自動更新に対応。`.deb` は Debian/Ubuntu 向け。 |

インストール後は [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json) を自動確認するほか、**設定 → ソフトウェアアップデート** またはトレイメニューから手動確認できます。

### ソースからビルド

#### 前提条件

- **Rust** `1.95+` stable ツールチェーン（Edition `2024` / Cargo Resolver `3`）
- **Node.js** `20+` および `npm`
- **macOS 14+**（実動作検証済みデスクトップ版。Windows / Linux は[プラットフォーム対応](#プラットフォーム対応)を参照）

#### 実行とビルド

```bash
# 全体検証（フロントエンド、fmt、clippy -D warnings、テスト、スキーマ、smoke、doctor、クロスチェック）
./scripts/verify.sh

# 開発モードでデスクトップアプリを起動
cd apps/desktop && npm install && npx tauri dev

# macOS バンドルをビルド（.app / .dmg）
cd apps/desktop && npx tauri build --bundles app,dmg
```

### 初回起動と macOS 権限

**ワークスペース → 準備状況とプライバシー** を開き、未許可の項目をクリックするとドラッグ許可対応の `PermissionDock` が開きます。

1. **画面収録** — 画面取得に必要（*許可後は MateDive の再起動が必要。正式署名版は更新後も権限を保持*）。
2. **アクセシビリティ** — UI 要素の認識と操作に必要。
3. **入力監視** — `Esc ×2` とユーザー引き継ぎの検出に必要。
4. **マイク**（*任意*）— 音声入力時のみ必要。

### 設定例

**デスクトップアプリ（推奨）：**
**設定 → モデル** を開くと、検出された CLI（`Codex CLI` など）やローカルエンジン（`Ollama`）が上部に表示されます。**有効化** を押すだけで使えます。

**CLI と環境変数：**

```bash
# ローカル Ollama（OpenAI 互換）
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# またはマルチモーダル CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default

# 診断・オフラインスモーク・単発プラン実行
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake

# MCP ホスト接続のドライラン確認（claude-code | codex | opencode | cursor | antigravity）
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
```

---

## プラットフォーム対応

| プラットフォーム | 状態 | 補足 |
| :--- | :--- | :--- |
| **macOS** | **利用可能** | ローカル・CI で実動作検証済み（`Quartz`、`SCStream`、Accessibility、透過クリック透過 `NSWindow`）。`v0.1.0` 公証済み `.dmg` と署名付き自動更新を提供。 |
| **Windows** | **実験的** | Pure Rust バックエンド（`windows-sys` GDI、`SendInput`、UIPI ゲート、UIA）。CI で構築/テスト（`windows-latest`）。`v0.1.0` `.exe`/`.msi` と署名付き自動更新を提供。 |
| **Linux (X11)** | **実験的** | Pure Rust バックエンド（`x11rb` X11/XTest、`XInput2`、AT-SPI2）。CI で構築/テスト（`ubuntu-24.04`、Xvfb 実 X11 E2E 含む）。`v0.1.0` `.AppImage`/`.deb` と署名付き自動更新を提供。 |
| **Linux (Wayland)** | **キャプチャのみ / 計画中** | `grim` による画面取得に対応。入力注入は RemoteDesktop/EIS ポータル許可まで fail-closed。 |

---

## モデル連携

**17 種の組み込みプリセット**を用意しています。認証情報は **macOS キーチェーン**（Windows/Linux はユーザー専用のローカル秘密ファイル）に保存され、JSON エクスポートには含まれません。

| カテゴリ | 対応一覧 | 詳細 |
| :--- | :--- | :--- |
| **ローカル CLI** | `Codex CLI`、`Claude Code CLI`、`Gemini CLI` | 自動検出。`0o700` 読み取り専用・ツール無効化サンドボックス。`keep_local` 時は遮断。 |
| **ローカルエンジン** | `Ollama`、`LM Studio`、`vLLM` | localhost 自動検出。スクリーンショットは端末外に出ません。 |
| **クラウド API** | 11 種（`OpenAI`、`Anthropic`、`Gemini`、`OpenRouter`、`xAI`、`DeepSeek`、`Bailian`、`Zhipu`、`Moonshot`、`Volcengine`、`SiliconFlow`） | ロール間キー共有、階層化 HTTP/WS 確認、速度/解像度調整。 |
| **ライブ音声** | `OpenAI Realtime`、`Gemini Live` | 全二重音声、`EnergyVAD`、割り込み、安全ゲート付きツール呼び出し。 |

<p align="center">
  <img src="assets/screenshots/settings-models.png" alt="MateDive ミニマルなモデルと CLI 設定" width="520" />
</p>

<p align="center">
  <sub>ミニマルな「設定 → モデル」画面（実フロントエンド撮影。CLI のクラウド処理は画面内に明記）。</sub>
</p>

---

## よくある質問・既知の制限・ロードマップ

**自動アップデートはどのように動作しますか？**
起動から 6 秒後に GitHub Releases の Ed25519 署名済み [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json) を静かに確認します（**設定 → ソフトウェアアップデート** やトレイメニューからの手動確認も可能）。`requireSignedVersion: true` により、署名検証が完了するまで実行中タスクやサービスを停止しません。

**`keep_local` は `Codex`、`Claude Code`、`Gemini` CLI を遮断しますか？**
はい。これらの CLI はスクリーンショットをクラウドで処理するため、`keep_local` では fail-closed で遮断されます。完全オフラインには `Ollama`、`LM Studio`、`vLLM` を使ってください。

**macOS で「画面収録」を有効にしてもすぐ反映されないのはなぜですか？**
macOS の仕様上、アプリの再起動が必要です。`PermissionDock` 内の **再起動** ボタンを使用してください。

**API キーはどこに保存されますか？**
macOS ではシステムキーチェーン、Windows/Linux では所有者限定のローカル秘密ファイルです。エクスポートした JSON に秘密情報は含まれません。

**Wayland でクリックや入力ができないのはなぜですか？**
Wayland は未許可の合成入力を既定で禁止しています。RemoteDesktop/EIS ポータル対応まで fail-closed を維持します。

### 既知の制限

- Wayland の入力注入は未対応（画面取得のみ）。
- macOS の画面収録は初回許可後に再起動が必要。
- Windows / Linux の実ランタイム検証は現在 CI で実施しており、ローカル macOS 環境では対象外です。

### ロードマップ

- **Wayland 入力対応** — RemoteDesktop / EIS ポータル許可フローの実装。
- **Windows / Linux 同等化** — インストーラー整備と実デスクトップアプリでの検証強化。
- **ネイティブ `NSPanel` 化** — macOS で完全な非アクティブパネル化。
- **エンタープライズ統制** — `MateGovern`、`MateHive`、`MateOne` 向け Java/Spring Boot 連携リファレンス。

---

## ドキュメント

- [オンラインドキュメントサイト（5 言語）](docs/README.md)
- [システムアーキテクチャと Crate 依存図](docs/architecture/overview.md)
- [署名・自動更新ガイド](docs/release/signing-and-auto-updates.md)
- [v0.1.0 リリースノートとチェックサム](docs/releases/v0.1.0.md)
- [マルチプラットフォームロードマップ](docs/architecture/multi-platform-roadmap.md)
- [Freefall 対比マトリクス](docs/architecture/freefall-parity-matrix.md)
- [エンジニアリング・安全基準](docs/harness/engineering-standards.md)
- [開発台帳](docs/development/LEDGER.md)
- [Java ガバナンス SPI 仕様](integrations/java-governance/README.md)

## コントリビューション

PR を歓迎します。変更は最小限に保ち、fail-closed の安全不変量を守り、提出前に `./scripts/verify.sh` を実行してください。詳細は [エンジニアリング・安全基準](docs/harness/engineering-standards.md) をご覧ください。

## ライセンス

MIT — [LICENSE](LICENSE) および [NOTICE](NOTICE) を参照してください。
