# MateDive

[English](README.md) · [简体中文](README.zh-CN.md) · **日本語** · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** は、**Rust（Edition 2024 / Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** で構築された、クロスプラットフォーム・モデル非依存のリアルタイム Computer Use Agent です。

ローカルファースト（v0.1.0 では JVM・外部 DB・ミドルウェア不要）を維持しつつ、`dive-governance` と JSON Schema により、将来の Java/Spring Boot エンタープライズ統制基盤（**MateGovern**・**MateHive**・**MateOne**）向け拡張インターフェースを予約しています。

## 現在のステータス

**v0.1.0 リリース準備完了**（macOS 優先、Windows/Linux アダプタ予約）。ストリーミング Agent Harness、macOS ネイティブ認識/入力、音声・リアルタイム通信、9 ツール MCP HTTP/stdio サーバー、HMAC 署名ガバナンス REST API、E2E 受入テスト（`tests/e2e`）、Criterion ベンチマーク（`benchmarks/`）を備えています。詳細は [docs/development/LEDGER.md](docs/development/LEDGER.md) を参照してください。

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
cd apps/desktop && cargo tauri build --bundles app
```

## ライセンス

MIT — [LICENSE](LICENSE) および [NOTICE](NOTICE) を参照してください。
