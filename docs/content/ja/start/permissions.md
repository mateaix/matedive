# 権限と準備状況

MateDive は画面観察、安全操作、引き継ぎ検出に必要な最小限の OS 権限のみを求めます。

## macOS の権限

**ワークスペース → 準備状況とプライバシー** から未許可項目をクリックし、`PermissionDock` でドラッグ許可します。

| 権限 | 用途 | 再起動 |
| :--- | :--- | :--- |
| **画面収録** | 画面を取得し現在の UI を理解する。 | 必要（`PermissionDock` の **再起動**） |
| **アクセシビリティ** | UI 要素の読み取りとバックグラウンド操作。 | 不要 |
| **入力監視** | 物理操作による引き継ぎと `Esc ×2` 緊急停止。 | 推奨 |
| **マイク**（*任意*） | 音声入力とライブ音声セッション時のみ。 | 不要 |

> 公式 `v0.1.0` macOS 版は Developer ID 署名・Apple 公証・staple 済みのため、アプリ内更新後も TCC 権限を保持します。

## Windows と Linux の状況

- **Windows（実験的）**：Pure Rust バックエンド（`windows-sys` GDI / `WDA_EXCLUDEFROMCAPTURE`、`SendInput`、厳格 UIPI ゲート、低レベルフック、`windows 0.62` UIA）。CI（`windows-latest`）で構築・テスト。
- **Linux X11（実験的）**：Pure Rust バックエンド（`x11rb` X11/RandR/XTest、`XInput2`、`zbus` AT-SPI2）。CI（`ubuntu-24.04`、Xvfb 実 X11 E2E 含む）で構築・テスト。
- **Linux Wayland（キャプチャのみ）**：`grim` による画面取得に対応。入力注入は RemoteDesktop/EIS ポータル許可まで fail-closed。

## 診断コマンド

ターミナルまたは **設定** からいつでも自己診断を実行できます。

```bash
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json
```

診断出力はマスク処理され、API キー・入力文字列・パスワード内容は決して表示されません。
