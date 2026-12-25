# 模型、CLI 与实时语音

MateDive 直接复用你已有的模型资源——本机 CLI、本地推理引擎或云端 API——内置 **17 个预设**并支持凭证跨角色共享。

![MateDive 极简模型与 CLI 设置界面](../../../public/screens/settings-models.png)

## 本机 CLI 与沙箱隔离

**免额外 API Key**，3 步直接复用本机已登录的编码 CLI：

1. 在终端完成一次 `codex`、`claude` 或 `gemini` 登录。
2. 打开 MateDive **设置 → 模型**，已探测到的 CLI 会自动置顶列出。
3. 一键启用为大脑模型，无需再购买或粘贴单独的 API Key。

沙箱与隐私边界：

- 运行在全新创建的 `0o700` 只读 / 禁用工具临时目录中。
- 临时 `0o600` JPEG 截图在每次调用结束后立即删除。
- 由于这些 CLI 会经由各自云端处理截图，开启 `keep_local` 后会 fail-closed 拦截。

## 本地引擎与云端 API

| 类别 | 支持列表 | 说明 |
| :--- | :--- | :--- |
| **本地引擎** | `Ollama`、`LM Studio`、`vLLM / llama.cpp` | 自动发现本机服务，截图全程不离机。 |
| **云端 API** | 11 个预设（`OpenAI`、`Anthropic`、`Gemini`、`OpenRouter`、`xAI`、`DeepSeek`、百炼、智谱、Moonshot、火山引擎、硅基流动） | 凭证跨角色复用，分层 HTTP/WS 测活，支持速度与预算上限。 |

密钥保存在 **macOS 钥匙串**（Windows 与 Linux 使用仅当前用户可读写的私有本地凭证文件），JSON 导入导出绝不包含任何 API Key。

## 实时语音与音频

- **语音输入**：`cpal` 麦克风采集，配合采样计数 `EnergyVAD`、稳态风扇噪音逃逸（`750ms`）、双特征 `SpeechGateVad`（RMS + ZCR + Goertzel 语音频带比）、本机环回 STT 自动发现（`whisper.cpp`、`Faster-Whisper / Speaches`、本地 `SenseVoice / MLX Whisper`）与投机式 `EarlyTranscriber` 预转写。
- **全双工 Live 会话**：`OpenAI Realtime` 与 `Gemini Live` 支持随时打断、自适应增量框帧、长会话保活（`Gemini Live` 的 `contextWindowCompression` + `sessionResumption`）与 9 个受安全门禁保护的工具（`matedive_observe`、`matedive_act`、`matedive_find`、`matedive_draw`、`matedive_check`、`matedive_task`、`matedive_point`、`matedive_set_mode`、`matedive_stop`）。

## 命令行环境变量

```bash
# 连接本地 Ollama（OpenAI 兼容接口）
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# 或使用多模态 CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default
```
