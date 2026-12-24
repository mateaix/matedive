# 署名付き自動更新

macOS・Windows・Linux のすべてで Ed25519 署名付きアプリ内自動更新（`tauri-plugin-updater` `2.14.1`）を備えています。

## 更新の流れ

1. **起動時のサイレント確認** — 起動 6 秒後に `https://github.com/mateaix/matedive/releases/latest/download/latest.json` を確認。
2. **手動確認** — **設定 → ソフトウェアアップデート** またはシステムトレイ（**Check for Updates...**）から実行。
3. **通知ドット** — 新バージョン検出時は **設定** タブに控えめなドットを表示。
4. **ダウンロードと再起動** — 無害化されたリリースノートと進捗を確認し、そのまま再起動して更新。

## 暗号学的・実行時セキュリティ

- **Ed25519 公開鍵固定** — `apps/desktop/src-tauri/tauri.conf.json` にピン留め（`~/.tauri/matedive.key.pub` と一致）。
- **`requireSignedVersion: true`** — 改ざんマニフェストによる古い署名済みパッケージのすり替えを防止。
- **webview 直接バイパス禁止** — `capabilities/default.json` から `updater:default` を除外し、`require_window("main")` 付き `check_desktop_update` / `install_desktop_update` 経由に限定。
- **検証完了後に停止** — `update.download(...)` で署名・バージョンを検証してから `agent_busy` をロックし、`TalkGuard` をクリアし、音声/Live/確認/ローカルサーバーを停止して `update.install(bytes)` を実行。
- **作業中の中断なし** — タスク実行中は更新を拒否し、更新中は `run_agent_prompt` も即座に拒否。
- **文字列サニタイズ** — エラー・リリースノートから制御/bidi/不可視文字を除去。

## プラットフォーム別の挙動

| プラットフォーム | 更新成果物 | インストール方式 |
| :--- | :--- | :--- |
| **macOS（Apple Silicon）** | `MateDive_<ver>_aarch64.app.tar.gz` + `.sig` | 公証・staple 済み `.app` を置換して再起動。 |
| **Windows（x64）** | `MateDive_<ver>_x64-setup.exe` + `.sig` | NSIS `passive` インストーラー（停止処理後に終了）。 |
| **Linux（x86_64）** | `MateDive_<ver>_amd64.AppImage` + `.sig` | ポータブル AppImage を置換して再起動。 |

## 署名と公証手順

秘密情報は `apps/desktop/.env` と `~/.tauri/matedive.key`（権限 `600`）でリポジトリ外管理します。macOS は `scripts/desktop-release-macos.sh --bundles app,dmg --require-notarize --install` により公証成功後のみ `.app.tar.gz` を署名します。詳細は `docs/release/signing-and-auto-updates.md` を参照してください。
