# Modelos, CLIs y voz

MateDive funciona con los modelos que ya tienes — CLIs locales, motores en localhost o APIs en la nube — mediante **17 preajustes integrados** y credenciales compartidas entre roles.

![Vista minimalista de Configuración -> Modelos en MateDive](../../../public/screens/settings-models.png)

## CLIs locales y aislamiento en sandbox

Los inicios de sesión detectados para `Codex CLI`, `Claude Code CLI` y `Gemini CLI` aparecen automáticamente en la parte superior de **Configuración → Modelos**:

- Se ejecutan dentro de directorios temporales nuevos `0o700` de solo lectura y con herramientas deshabilitadas.
- Las capturas JPEG temporales `0o600` se eliminan inmediatamente después de cada llamada.
- Dado que estas CLIs procesan los fotogramas en sus servicios en la nube, activar `keep_local` las bloquea en modo fail-closed.

## Motores locales y APIs en la nube

| Categoría | Soportado | Notas |
| :--- | :--- | :--- |
| **Motores locales** | `Ollama`, `LM Studio`, `vLLM / llama.cpp` | Descubiertos automáticamente en localhost; las capturas nunca salen de tu equipo. |
| **APIs en la nube** | 11 preajustes (`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `xAI`, `DeepSeek`, `Bailian`, `Zhipu`, `Moonshot`, `Volcengine`, `SiliconFlow`) | Credenciales compartidas entre roles, sondeos HTTP/WS estratificados y límites de velocidad y presupuesto. |

Las credenciales se almacenan en **macOS Keychain** (archivo local privado exclusivo del propietario en Windows y Linux). La exportación/importación JSON de la configuración nunca incluye claves de API.

## Voz y audio en vivo

- **Entrada de voz**: Captura de micrófono con `cpal`, `EnergyVAD` contado por muestras, escape de ruido constante de ventilador (`750ms`), `SpeechGateVad` de doble característica (RMS + ZCR + banda vocal Goertzel), autodescubrimiento STT local en loopback (`whisper.cpp`, `Faster-Whisper / Speaches`, `SenseVoice / MLX Whisper` local) y pretranscripción especulativa `EarlyTranscriber`.
- **Sesiones Live dúplex completo**: `OpenAI Realtime` y `Gemini Live` admiten interrupción instantánea (barge-in), fotogramas adaptativos delta-box, mantenimiento de sesión larga (`contextWindowCompression` + `sessionResumption` en `Gemini Live`) y 9 herramientas protegidas por seguridad (`matedive_observe`, `matedive_act`, `matedive_find`, `matedive_draw`, `matedive_check`, `matedive_task`, `matedive_point`, `matedive_set_mode`, `matedive_stop`).

## Variables de entorno (CLI)

```bash
# Ollama local (compatible con OpenAI)
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# O una CLI multimodal
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default
```
