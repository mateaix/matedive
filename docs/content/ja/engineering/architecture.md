# アーキテクチャ

リアルタイムな Rust 実行経路を高速かつ自立したまま保ち、モデル・CLI・エンタープライズ統制を横から差し込める構造です。

![MateDive 4 層アーキテクチャ](../../../public/diagrams/architecture.png)

## 4 つの層

1. **User Intent** — フローティングピル、ショートカット、音声、Live、フォーカスを奪わない下部 `SubtitlePlatter`、求心 Catmull-Rom オーバーレイ平滑化（`dive-overlay`）、MCP ツール呼び出し。
2. **MateDive Runtime** — モード強制、3 つの実行チャネル、ストリーミング計画、`HeldJournal` クラッシュ復旧。
3. **Safety & Native Execution** — fail-closed `SafetyGate`、統一 `InputArbiter`、パスワードマスク、Pure Rust アダプター（`dive-macos`、`dive-windows`、`dive-linux`）。
4. **Desktop Apps** — Accessibility / UIA / AT-SPI2 または物理 HID で実アプリを操作。

## 実行ループ

![MateDive 実行ループ：Observe、Understand、Act、Verify](../../../public/diagrams/execution-flow.png)

すべてのステップは **Observe → Understand → Act → Verify** を辿り、変更操作の前後に安全ゲートと引き継ぎ確認を行います。

## 3 つの実行チャネル

1. **チャネル 1 — ローカル即時コマンド（`dive-runtime::instant`）**：Unicode フォールディング対応・5 言語（`en`、`zh-CN`、`ja`、`es`、`ko`）の決定論的ルール（目標 `<= 25ms` p50）。
2. **チャネル 2 — Live マルチモーダル（`dive-live`）**：`OpenAI Realtime` / `Gemini Live` の全二重音声・差分フレーム・割り込み・長時間セッション維持（`contextWindowCompression` + `sessionResumption`）・9 ツール。
3. **チャネル 3 — ストリーミングプランナー（`dive-runtime::harness`）**：`StreamGuard`・投機実行・`SteeringQueue`・`RepeatGuard`・`ProgressGuard`・`BudgetGuard`・KV-Cache 最適化 `ContextMemory`（ヒステリシス圧縮）・閉ループ視覚セルフチェック（`dive-capture::annotate` 赤い照準＋オーバーレイミラー）付き多ターン制御。

## プラットフォーム対応マトリクス

| プラットフォーム | 状態 | バックエンド・検証 |
| :--- | :--- | :--- |
| **macOS** | **利用可能** | `Quartz` / `SCStream` / Accessibility / 透過 `NSWindow`。ローカル・CI 実機検証済み、公証 `v0.1.0` `.dmg`。 |
| **Windows** | **実験的** | `windows-sys` GDI / `SendInput` / UIPI / フック / `windows 0.62` UIA。CI（`windows-latest`）成功、`v0.1.0` `.exe`/`.msi`。 |
| **Linux (X11)** | **実験的** | `x11rb` X11/XTest / `XInput2` / `zbus` AT-SPI2。CI（`ubuntu-24.04`・Xvfb E2E）成功、`v0.1.0` `.AppImage`/`.deb`。 |
| **Linux (Wayland)** | **キャプチャのみ / 計画中** | `grim` キャプチャ対応。入力は RemoteDesktop/EIS ポータル許可まで fail-closed。 |

16 crate の詳細な非循環 DAG はリポジトリの `docs/architecture/overview.md` を参照してください。
