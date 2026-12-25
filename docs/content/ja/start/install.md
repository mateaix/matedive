# MateDive をインストール

GitHub Releases から `v0.1.0` ビルド済みインストーラーを入手するか、Rust と Node.js でソースからビルドできます。

## クイックインストール（macOS・1 行）

`sudo` 不要で、正式署名済み macOS Apple Silicon `v0.1.0` 版を導入できます（最新版を追う場合は `MATEDIVE_VERSION=latest` を指定）：

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

スクリプトは HTTPS（TLS 1.2+）を強制し、競合する重複 `SHA256SUMS` 行を拒否、`codesign --verify --deep --strict` と固定 `TeamIdentifier=5C8T5KLB8W` および `spctl` を検証したうえで、一時ステージングのバックアップと `mv` で置換（`INT`/`TERM` 時は自動ロールバック）します。

## v0.1.0 をダウンロード

[v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) から取得し、`SHA256SUMS` で検証してください。

| プラットフォーム | パッケージ | 補足 |
| :--- | :--- | :--- |
| **macOS（Apple Silicon）** | `MateDive_0.1.0_aarch64.dmg` | Developer ID 署名・Apple 公証・staple 済み。`.app.tar.gz` で自動更新。 |
| **Windows（x64）** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS はパッシブ Ed25519 署名自動更新に対応。MSI は企業配布向け。 |
| **Linux（x86_64）** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage は Ed25519 署名自動更新に対応。`.deb` は Debian/Ubuntu 向け。 |

```bash
# チェックサム検証（macOS）
shasum -a 256 -c SHA256SUMS
```

> 正式署名された macOS 版は、更新後も画面収録・アクセシビリティ・入力監視の権限を保持します。

## ソースからビルド

前提条件：

- **Rust** `1.95+` stable（Edition `2024` / Cargo Resolver `3`）
- **Node.js** `20.19+` / `22+` と `npm`
- **macOS 14+**（ローカル実機検証済み。Windows / Linux は[アーキテクチャ](../engineering/architecture.md)を参照）

```bash
git clone https://github.com/mateaix/matedive.git
cd matedive

# 全体検証（フロントエンド・fmt・clippy -D warnings・テスト・スキーマ・smoke・doctor）
./scripts/verify.sh

# 開発モードで起動
cd apps/desktop && npm install && npx tauri dev

# macOS バンドル作成（.app / .dmg）
npx tauri build --bundles app,dmg
```

## 初回チェックリスト

1. MateDive を起動し、ショートカットまたはトレイアイコンでピルを呼び出します。
2. [権限と準備状況](permissions.md) に従って画面収録・アクセシビリティ・入力監視を許可します。
3. **設定 → モデル** で検出済み CLI・ローカルエンジン・API キーを有効化します。
4. まず `下にスクロール`（即時コマンド）や `Dry-run` で動作確認してから `Drive` を使います。
