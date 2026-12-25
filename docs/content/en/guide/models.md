# Models, CLIs & Voice

MateDive works with the models you already have — local CLIs, localhost engines, or cloud APIs — using **17 built-in presets** and shared credentials across roles.

![MateDive minimalist Settings -> Models view](../../../public/screens/settings-models.png)

## Local CLIs & sandbox isolation

**Zero extra API keys** — reuse the coding CLIs you are already logged into:

1. Authenticate `codex`, `claude`, or `gemini` once in your terminal.
2. Open **Settings → Models** in MateDive — detected CLIs appear automatically at the top.
3. Click once to activate as your Brain provider; no separate API key or proxy needed.

Sandbox & privacy guarantees:

- Executed inside fresh `0o700` read-only / tool-disabled temporary directories.
- Temporary `0o600` JPEG screenshots are deleted immediately after each call.
- Because these CLIs process frames through their cloud services, turning on `keep_local` blocks them fail-closed.

## Local engines & cloud APIs

| Category | Supported | Notes |
| :--- | :--- | :--- |
| **Local engines** | `Ollama`, `LM Studio`, `vLLM / llama.cpp` | Auto-discovered on localhost; screenshots never leave your machine. |
| **Cloud APIs** | 11 presets (`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `xAI`, `DeepSeek`, `Bailian`, `Zhipu`, `Moonshot`, `Volcengine`, `SiliconFlow`) | Shared credentials across roles, stratified HTTP/WS probes, speed & budget limits. |

Credentials are stored in **macOS Keychain** (private owner-only local credential file on Windows and Linux). JSON config export/import never includes API keys.

## Live voice & audio

- **Voice input**: `cpal` mic capture with sample-counted `EnergyVAD`, steady-fan noise-escape (`750ms`), dual-feature `SpeechGateVad` (RMS + ZCR + Goertzel speech-band ratio), loopback local STT auto-discovery (`whisper.cpp`, `Faster-Whisper / Speaches`, local `SenseVoice / MLX Whisper`), and speculative `EarlyTranscriber` pre-transcription.
- **Full-duplex Live sessions**: `OpenAI Realtime` and `Gemini Live` support instant barge-in, adaptive delta-box frames, long-session keepalive (`contextWindowCompression` + `sessionResumption` on `Gemini Live`), and 9 safety-gated tools (`matedive_observe`, `matedive_act`, `matedive_find`, `matedive_draw`, `matedive_check`, `matedive_task`, `matedive_point`, `matedive_set_mode`, `matedive_stop`).

## Environment variables (CLI)

```bash
# Local Ollama (OpenAI-compatible)
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# Or a multimodal CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default
```
