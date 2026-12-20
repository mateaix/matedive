# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · [简体中文](README.zh-CN.md) · **日本語** · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** は、**Rust（Edition 2024 / Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** で構築された、クロスプラットフォーム・モデル非依存のリアルタイム Computer Use Agent です。

ローカルファースト（v0.1.0 では JVM・外部 DB・ミドルウェア不要）を維持しつつ、`dive-governance` と JSON Schema により、将来の Java/Spring Boot エンタープライズ統制基盤（**MateGovern**・**MateHive**・**MateOne**）向け拡張インターフェースを予約しています。

## 現在のステータス

**v0.1.0 リリース準備完了**（macOS 優先、Windows/Linux アダプタ予約、**R39** まで検証済み）。投機的ストリーミング実行・実行中 `SteeringQueue`・`TaskManager`/`TaskDelegator`・`AppNotesStore`・マスク済み `RunHistoryStore`・クロスアプリエイリアス解決・3 層 fail-closed グラウンディング（サニタイズ済み `ancestor`/`dialog`、`AXValue` 読み戻し検証、機密欄 `AXValue` スキップ、`Drive` 有界リカバリ）付き Agent Harness、常駐 `SCStream` キャプチャ＋静黙監視、承認制・有界 macOS `NSPasteboard` 読み取り（`<UNTRUSTED_CLIPBOARD>`）、難読化対策安全ゲート（`merge_held_modifiers`・`ElementFocus`/`Copy` 保護・PEM/KV マスク）、キーコードトースト・`Step`/`Answer` TTL 自動フェード注釈・`prefers-reduced-motion` 対応・固定停止ピル・操作引き継ぎ再開バナー付きオーバーレイ、OpenAI Realtime / Gemini Live 双方向ライブ（**9 ツール**・両バックエンドでの bbox 付き差分動画と動的リベース）、`EarlyTranscriber` 投機的 STT（ループバック取消検証済み）、キーチェーン＋`0o600` 設定/ローテーション監査 JSONL（タスク TTL・ロールバック拒否）、ループバック MCP（9 ツール）＆ HMAC ガバナンス REST API、初回 `ReadinessPanel`・カスタムグローバルホットキー・履歴/メモパネル・**150 キー × 5 言語**（キー・プレースホルダ一致）付きピル HUD、`matedive-cli`（`smoke`・`doctor`・`plan`・オフライン `replay`・`mcp`）、5 件の E2E、11 件の Criterion `0.8.2` ベンチマーク（`protocol_parse_line`: `647.62 ns`、`safety_gate_evaluate_and_deny`: `12.428 µs`、`voice_vad_trim_3s_pcm`: `36.352 µs`、`vision_diff_box_crop_1280x800`: `2.3083 ms`）を備えています。詳細は [docs/development/LEDGER.md](docs/development/LEDGER.md) を参照してください。

## クイックスタート

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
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
