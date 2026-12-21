# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · [简体中文](README.zh-CN.md) · **日本語** · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** は、**Rust（Edition 2024 / Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** で構築された、クロスプラットフォーム・モデル非依存のリアルタイム Computer Use Agent です。

ローカルファースト（v0.1.0 では JVM・外部 DB・ミドルウェア不要）を維持しつつ、`dive-governance` と JSON Schema により、将来の Java/Spring Boot エンタープライズ統制基盤（**MateGovern**・**MateHive**・**MateOne**）向け拡張インターフェースを予約しています。

## 現在のステータス

**v0.1.0 リリース準備完了**（**R57** まで検証済み）。macOS ネイティブバックエンドはローカルおよび CI で実動作検証済みです。Pure Rust の Windows（`windows-sys` GDI キャプチャ・`SendInput`・厳格な UIPI ゲート・`WH_MOUSE_LL`/`WH_KEYBOARD_LL` フック・`windows 0.62` STA COM UIA・`bundle.windows`）および Linux（`x11rb` X11/RandR/XTest・`XInput2TakeoverMonitor`・`/proc`+`btime` プローブ・`grim` Wayland キャプチャ専用・`zbus 6.8` AT-SPI2 ワーカー・`tests/x11_xvfb.rs`）バックエンドは macOS 上でクロスターゲットコンパイル検証済みで、3 OS の GitHub Actions CI/Release マトリクス（`macos-latest`・`windows-latest`・`ubuntu-24.04`）に接続されています。Wayland のポインタ/キーボード注入は RemoteDesktop/EIS ポータル許可まで fail-closed です。`recheck_frame_drift`・`RepeatGuard`・`ProgressGuard`・永続化 `BudgetGuard` UI・`matedive-cli connect`（`claude-code`/`codex`/`opencode`/`cursor`/`antigravity`）・プリエンプティブ `mcp --stdio`・**266 キー × 5 言語** i18n（Model Hub：14 プリセット・30 秒クイック設定・ロール自動割り当て・階層化 HTTP / Live WS 接続確認・能力フィルタ・速度/コスト `TuningProfile` & `vision_max_edge` 縮小 & プロンプトキャッシュ・キーなし JSON 入出力・ローカル検出・`ReadinessPanel` 機能バッジ含む）・9 ツール Live Multimodal・ループバック MCP/HMAC ガバナンス API・5 件の E2E・11 件の Criterion ベンチマークを備えています。詳細は [docs/development/LEDGER.md](docs/development/LEDGER.md) を参照してください。

## クイックスタート

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
printf 'scroll 640 400 0 -120\ndone "ok"\n' | cargo run -p dive-runtime --bin matedive-cli -- replay --mode dry-run --json
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
cd apps/desktop && cargo tauri build --bundles app,dmg
```

## ライセンス

MIT — [LICENSE](LICENSE) および [NOTICE](NOTICE) を参照してください。
