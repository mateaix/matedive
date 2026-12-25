# モデル・CLI・音声

**17 種の組み込みプリセット**で、既存の CLI・ローカルエンジン・クラウド API をそのまま活用できます。

![MateDive ミニマルなモデルと CLI 設定](../../../public/screens/settings-models.png)

## ローカル CLI とサンドボックス隔離

**追加 API キー不要** — 既存の CLI ログインを 3 ステップで再利用できます：

1. ターミナルで `codex`・`claude`・`gemini` のいずれかに一度ログイン。
2. MateDive の **設定 → モデル** を開くと、検出済み CLI が上部に自動表示。
3. ワンクリックで Brain プロバイダーとして有効化（別 API キー不要）。

サンドボックスとプライバシー保護：

- 新規作成した `0o700` 読み取り専用・ツール無効化の一時ディレクトリで実行。
- 一時 `0o600` JPEG は呼び出し終了直後に削除。
- クラウドでスクリーンショットを処理するため、`keep_local` 有効時は fail-closed で遮断。

## ローカルエンジンとクラウド API

| カテゴリ | 対応一覧 | 備考 |
| :--- | :--- | :--- |
| **ローカルエンジン** | `Ollama`、`LM Studio`、`vLLM / llama.cpp` | localhost 自動検出。画面データは端末外に出ません。 |
| **クラウド API** | 11 種（`OpenAI`、`Anthropic`、`Gemini`、`OpenRouter`、`xAI`、`DeepSeek`、`Bailian`、`Zhipu`、`Moonshot`、`Volcengine`、`SiliconFlow`） | ロール間キー共有、階層化 HTTP/WS 確認、速度・予算上限。 |

認証情報は **macOS キーチェーン**（Windows/Linux は所有者専用ローカルファイル）に保存され、JSON 入出力に秘密情報は含まれません。

## ライブ音声とオーディオ

- **音声入力**：`cpal` 取得、サンプル計数 `EnergyVAD`、定常ノイズ回避（`750ms`）、二重特徴 `SpeechGateVad`（RMS + ZCR + Goertzel 音声帯域比）、ループバックローカル STT 自動検出（`whisper.cpp`、`Faster-Whisper / Speaches`、ローカル `SenseVoice / MLX Whisper`）、投機的 `EarlyTranscriber`。
- **全二重 Live セッション**：`OpenAI Realtime` / `Gemini Live` による即時割り込み、差分フレーム、長時間セッション維持（`Gemini Live` の `contextWindowCompression` + `sessionResumption`）、9 つの安全ゲート付きツール（`matedive_observe`、`matedive_act`、`matedive_find`、`matedive_draw`、`matedive_check`、`matedive_task`、`matedive_point`、`matedive_set_mode`、`matedive_stop`）。

## 環境変数（CLI）

```bash
# ローカル Ollama（OpenAI 互換）
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# またはマルチモーダル CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default
```
