# Seguridad y privacidad

Toda acción — desde voz, comandos instantáneos locales, modelos en la nube, CLIs o MCP — pasa por la misma `SafetyGate` fail-closed.

## Invariantes fail-closed

- **Denegar primero, confirmar segundo, permitir al final** — Salidas malformadas del modelo/decisor, objetivos ambiguos, tiempos de espera o fallos en detección de campos seguros nunca se ejecutan silenciosamente.
- **Solo comandos tipados** — Ninguna cadena shell sin procesar evita el análisis; todos los canales producen nodos AST `dive_protocol::Command` evaluados por `SafetyGate`.
- **Reglas de denegación en tiempo lineal** — Usa `regex` de Rust más desofuscación determinista bash/PowerShell (sin motores con backtracking), probado frente a cargas adversariales de más de 2,000 caracteres.
- **Vinculación por identidad de proceso** — La captura privada y la ejecución en segundo plano se vinculan a `(pid, start_time)`, nunca solo al PID.
- **Garantía de liberación segura** — Ante cancelación, error o drop, `HeldState` suelta los botones del ratón en el origen del arrastre y libera las teclas presionadas en orden inverso.

## Toma de control y parada de emergencia

- **`InputArbiter` unificado** — Funciona en macOS (`CGEventTap`), Windows (`WH_MOUSE_LL`/`WH_KEYBOARD_LL`) y Linux X11 (`XInput2`) con umbrales `Standard`, `Sensitive` y `Assistive`.
- **Escribir mientras trabaja** — El modo `Automatic` exime las autointeracciones del HUD para que puedas dirigir en vivo; **`Esc` nunca está exento**.
- **Parada de emergencia (`Esc ×2`)** — Dispara `KillSwitch`, limpia las tareas en cola, detiene inmediatamente voz/Live y libera las entradas retenidas.

## Privacidad y censura

- **Enmascaramiento de contraseñas** — Los campos de texto seguro se enmascaran en buffers BGRA antes de que los fotogramas salgan del dispositivo.
- **Cero registro de secretos** — Errores, logs y eventos de auditoría pasan por `dive_safety::redact` y eliminan caracteres de control, bidi e invisibles.
- **Compuerta de salida `keep_local`** — Bloquea todas las APIs en la nube y las CLIs respaldadas por nube (`Codex`, `Claude Code`, `Gemini`).
- **Almacenamiento exclusivo del propietario** — La configuración local y los archivos JSONL de auditoría rotativos aplican permisos `0o600` (directorios `0o700`) con rechazo de symlinks y hardlinks.

## SPI de gobernanza monotónica

`v0.1.0` se ejecuta 100% de forma independiente sin JVM ni base de datos. Los planos de control empresariales opcionales (`MateGovern`, `MateHive`, `MateOne`) se conectan mediante `dive-governance` con HMAC-SHA256 + protección contra repetición TTL y **solo pueden endurecer reglas** — nunca debilitar la seguridad local ni omitir confirmaciones del usuario. Los servidores HTTP en loopback (`dive-governance` y `dive-mcp`) aplican además comprobaciones `Host`, `Origin` y `Sec-Fetch-Site` junto con tokens bearer CSPRNG.
