# MateDive

[English](README.md) · [简体中文](README.zh-CN.md) · **日本語** · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** は、**Rust（Edition 2024 / Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** で構築された、クロスプラットフォーム・モデル非依存のリアルタイム Computer Use Agent です。

ローカルファースト（v0.1.0 では JVM・外部 DB・ミドルウェア不要）を維持しつつ、`dive-governance` と JSON Schema により、将来の Java/Spring Boot エンタープライズ統制基盤（**MateGovern**・**MateHive**・**MateOne**）向け拡張インターフェースを予約しています。

## 現在のステータス

**v0.1.0 リリース準備完了**（macOS 優先、Windows/Linux アダプタ予約）。投機的ストリーミング実行・実行中 `SteeringQueue` 指示追加・`TaskManager`/`TaskDelegator`・3 層 fail-closed グラウンディング（`AXValue` 読み戻し検証 & `-25206` フォールバック）付き Agent Harness、自ウィンドウ除外・対象 `sourceRect` クロップ対応の常駐 `SCStream` キャプチャ＋静黙ストリーム監視、`Step`/`Answer` TTL 自動フェード注釈・固定停止ピル・操作引き継ぎ再開バナー付きマルチディスプレイオーバーレイ、全二重ライブマルチモーダル（OpenAI Realtime / Gemini Live・**9 ツール**・bbox 付き差分動画）、`EarlyTranscriber` 投機的 STT＋リアルタイム RMS マイクレベル、macOS キーチェーン＋設定・監査 JSONL 永続化、ループバック MCP（9 ツール）と HMAC ガバナンス REST API、ミニマル上部フローティングピル HUD（**119 キー・5 言語**）、5 件の E2E（macOS ネイティブ `FixtureApp` 含む）、11 件の Criterion ベンチマークを備えています。詳細は [docs/development/LEDGER.md](docs/development/LEDGER.md) を参照してください。

## クイックスタート

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
cd apps/desktop && cargo tauri build --bundles app,dmg
```

## ライセンス

MIT — [LICENSE](LICENSE) および [NOTICE](NOTICE) を参照してください。
