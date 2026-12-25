# 모델, CLI 및 음성

MateDive는 **17개 내장 프리셋**과 역할 간 공유 자격 증명으로 로컬 CLI, localhost 엔진, 클라우드 API 등 이미 보유한 모델을 바로 활용할 수 있습니다.

![MateDive 미니멀 설정 -> 모델 화면](../../../public/screens/settings-models.png)

## 로컬 CLI 및 샌드박스 격리

**추가 API 키 불필요** — 이미 로그인한 CLI를 3단계로 바로 재사용하세요:

1. 터미널에서 `codex`, `claude`, `gemini` 중 하나에 한 번 로그인합니다.
2. MateDive **설정 → 모델**을 열면 감지된 CLI가 상단에 자동 표시됩니다.
3. 한 번의 클릭으로 Brain 프로바이더로 활성화합니다(별도 API 키 불필요).

샌드박스 및 개인정보 보호:

- 매 호출마다 새로운 `0o700` 읽기 전용 / 도구 비활성 임시 디렉터리에서 실행됩니다.
- 임시 `0o600` JPEG 스크린샷은 호출 직후 즉시 삭제됩니다.
- 이 CLI들은 클라우드 서비스로 프레임을 처리하므로 `keep_local` 활성화 시 fail-closed로 차단됩니다.

## 로컬 엔진 및 클라우드 API

| 분류 | 지원 항목 | 참고 |
| :--- | :--- | :--- |
| **로컬 엔진** | `Ollama`, `LM Studio`, `vLLM / llama.cpp` | localhost 자동 탐색; 스크린샷이 기기 외부로 전송되지 않음. |
| **클라우드 API** | 11개 프리셋 (`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `xAI`, `DeepSeek`, `Bailian`, `Zhipu`, `Moonshot`, `Volcengine`, `SiliconFlow`) | 역할 간 자격 증명 공유, 계층형 HTTP/WS 프로브, 속도 및 예산 제한. |

자격 증명은 **macOS Keychain**(Windows 및 Linux는 소유자 전용 로컬 파일)에 저장됩니다. JSON 설정 내보내기/가져오기에는 API 키가 절대 포함되지 않습니다.

## 실시간 음성 및 오디오

- **음성 입력**: `cpal` 마이크 캡처, 샘플 카운트 기반 `EnergyVAD`, 고정 팬 소음 회피(`750ms`), 이중 특징 `SpeechGateVad`(RMS + ZCR + Goertzel 음성 대역 비율), 루프백 로컬 STT 자동 탐색(`whisper.cpp`, `Faster-Whisper / Speaches`, 로컬 `SenseVoice / MLX Whisper`), 추측성 `EarlyTranscriber` 사전 전사.
- **전이중 Live 세션**: `OpenAI Realtime` 및 `Gemini Live`에서 즉시 끼어들기(barge-in), 적응형 델타 박스 프레임, 장기 세션 유지(`Gemini Live`의 `contextWindowCompression` + `sessionResumption`), 9개 안전 게이트 도구(`matedive_observe`, `matedive_act`, `matedive_find`, `matedive_draw`, `matedive_check`, `matedive_task`, `matedive_point`, `matedive_set_mode`, `matedive_stop`) 지원.

## 환경 변수 (CLI)

```bash
# 로컬 Ollama (OpenAI 호환)
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# 또는 멀티모달 CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default
```
