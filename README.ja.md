# MateDive

[English](README.md) · [简体中文](README.zh-CN.md) · **日本語** · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** は、**Rust（Edition 2024 / Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** で構築された、クロスプラットフォーム・モデル非依存のリアルタイム Computer Use Agent です。

ローカルファースト（v0.1.0 では JVM・外部 DB・ミドルウェア不要）を維持しつつ、`dive-governance` と JSON Schema により、将来の Java/Spring Boot エンタープライズ統制基盤（**MateGovern**・**MateHive**・**MateOne**）向け拡張インターフェースを予約しています。

## クイックスタート

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- smoke
```

## ライセンス

MIT — [LICENSE](LICENSE) および [NOTICE](NOTICE) を参照してください。
