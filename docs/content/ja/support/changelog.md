# v0.1.0 リリースノート

MateDive 最初の公式リリース（`v0.1.0`、コミット `f653b2b`、`2026-12-24` 公開）。macOS / Windows / Linux インストーラーと Ed25519 署名付き自動更新を提供します。

- **GitHub Release**: https://github.com/mateaix/matedive/releases/tag/v0.1.0
- **自動更新マニフェスト**: https://github.com/mateaix/matedive/releases/latest/download/latest.json
- **CI 実行（`51542727627`）**: `macos-latest`、`ubuntu-24.04`（Xvfb X11 E2E 含む）、`windows-latest` 全通過。
- **Release 実行（`51545281434`）**: 3 プラットフォーム + `SHA256SUMS` 全通過。

## リリース資産と SHA-256

| ファイル | サイズ | 備考 | SHA-256 |
| :--- | ---: | :--- | :--- |
| `MateDive_0.1.0_aarch64.dmg` | 8.3 MB | macOS Developer ID 署名・公証・staple | `17767a8d819d64b1853d1546b14c65d2224cdcbbd019223b3e9ffbba122bb0fc` |
| `MateDive_0.1.0_aarch64.app.tar.gz` | 8.0 MB | macOS 更新アーカイブ（`version:0.1.0`） | `be9f4a3750b7c6296f1cc63a107c50927d9fe0621434e6ac8ce1247c212de604` |
| `MateDive_0.1.0_aarch64.app.tar.gz.sig` | 444 B | macOS Ed25519 署名 | `1d320aeec4407660da2387513eae869b2d5445774968a38a4c19211c63eff1df` |
| `MateDive_0.1.0_x64-setup.exe` | 5.9 MB | Windows x64 NSIS（`version:0.1.0`） | `2c14c9c419caedeb6135bf29f31e36fe0a7dae4017608314e5a0e4e364a8f99a` |
| `MateDive_0.1.0_x64-setup.exe.sig` | 436 B | Windows Ed25519 署名 | `6d94b9089a06b25a22475f609d7022cd49cbccb657609a2721618dc75fad4aae` |
| `MateDive_0.1.0_x64_en-US.msi` | 8.6 MB | Windows x64 MSI | `4790fc4cc81e2d02971a7aec09397b2c3c0d9ae9d51531b0e81e217b079a36ce` |
| `MateDive_0.1.0_amd64.AppImage` | 84 MB | Linux x86_64 AppImage（`version:0.1.0`） | `c4a154ff6e8e66bc5d37478e623883af5812a513df2e342d1adb9a552a3004f0` |
| `MateDive_0.1.0_amd64.AppImage.sig` | 440 B | Linux Ed25519 署名 | `9bd898edaa7fd44d547514e97e4f8f8c61291afe9f1507a3a5fb9919defc5991` |
| `MateDive_0.1.0_amd64.deb` | 9.6 MB | Linux x86_64 Debian/Ubuntu | `345264a12c5f39ccceb4c888865bd8b9f48a157430c5601941bae070a76c0189` |
| `latest.json` | 2.0 KB | 署名済み 3 OS 更新マニフェスト | `a2dbc5a095dbc4f9db4bea72cf52dc61aab8f3f750bd280b584b38be2421f2bc` |
| `SHA256SUMS` | 951 B | チェックサム一覧 | — |

## Apple 公証 ID

- **証明書**: `Developer ID Application: Beijing Daotiandi Technology Co., Ltd. (5C8T5KLB8W)`
- **App Submission ID**: `cf2710ba-67d3-4945-978b-35ec96a39483`（`Accepted`・staple・`spctl: accepted`）
- **DMG Submission ID**: `d9fa4045-aec4-4a15-bcee-80a8e121a7bd`（`Accepted`・staple・`spctl: accepted`）

## よくある質問

- **`keep_local` は CLI も遮断しますか？** はい。`Codex`・`Claude Code`・`Gemini` CLI はクラウド処理を行うため遮断されます。オフライン時は `Ollama` / `LM Studio` / `vLLM` をご利用ください。
- **macOS 画面収録がすぐ反映されないのは？** 初回許可後に再起動が必要です。`PermissionDock` の **再起動** ボタンを使用してください。
- **API キーの保存先は？** macOS はキーチェーン、Windows/Linux は所有者専用ローカルファイルです。
- **Wayland で入力できない理由は？** 許可なしの合成入力が禁止されているため、RemoteDesktop/EIS ポータル対応まで fail-closed です。

## 既知の制限とロードマップ

- **既知の制限**：Wayland 入力未対応（取得のみ）、macOS 画面収録の初回再起動、Windows/Linux 実機確認は CI ベース。
- **ロードマップ**：RemoteDesktop/EIS Wayland 入力、Windows/Linux 実デスクトップ検証、ネイティブ macOS `NSPanel`、Java/Spring Boot 統制リファレンス。
