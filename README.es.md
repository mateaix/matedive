<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="316" height="76" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <strong>Español</strong> ·
  <a href="README.ko.md">한국어</a>
</p>

<h2 align="center">Tu intención, en marcha.</h2>

<p align="center">
  <strong>Rust puro, sin Python ni JVM.</strong> Comandos locales instantáneos (objetivo <code>&lt;= 25ms</code> p50).<br />
  Reutiliza tus sesiones de <strong>Claude Code</strong>, <strong>Codex</strong> o <strong>Gemini CLI</strong> sin claves API extra.<br />
  O trabaja 100 % offline con <strong>Ollama</strong> / <strong>LM Studio</strong>.
</p>

<p align="center">
  <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/MateDive_0.1.0_aarch64.dmg"><strong>Descargar para macOS (DMG)</strong></a> ·
  <a href="https://github.com/mateaix/matedive/releases/tag/v0.1.0">Windows y Linux</a> ·
  <a href="#inicio-rápido">Inicio rápido</a> ·
  <a href="#arquitectura">Arquitectura</a> ·
  <a href="#seguridad-y-control">Seguridad</a> ·
  <a href="#licencia">Licencia MIT</a>
</p>

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

<p align="center">
  <sub>Firmado y notarizado con Developer ID (macOS arm64) · Verificado con <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/SHA256SUMS"><code>SHA256SUMS</code></a> · Sin <code>sudo</code> · Gestores de contraseñas ocultos antes de capturar · Mueve el ratón o pulsa <code>Esc ×2</code> para retomar el control</sub>
</p>

---

## Vista del producto

<p align="center">
  <img src="assets/demo/matedive-demo.gif" alt="Resumen real de 16 s en macOS de MateDive con Codex CLI: lectura multiturno del artículo Transformer señalando la Figura 1 y rodeando texto clave, 2048, pájaro en bicicleta y toma de control instantánea" width="720" />
</p>

<p align="center">
  <sub>Resumen de 16 segundos de grabaciones reales en macOS de MateDive + Codex CLI (esperas del modelo recortadas). Cuatro tareas reales: lectura en 3 turnos de <em>Attention Is All You Need</em> (encuadrar la Figura 1, señalar y rodear con recuadro el diagrama, limpiar marcas y rodear el párrafo Encoder-Decoder), partida estratégica de 2048, dibujo de un pájaro en bicicleta en 7 turnos y pausa instantánea al hacer clic. <a href="docs/public/media/matedive-demo.mp4">Ver el MP4 completo de 66 s en 720p</a> (reproducido de forma nativa en el <a href="docs/README.md">sitio de documentación</a>).</sub>
</p>

<details>
<summary>Captura estática de la interfaz de escritorio</summary>
<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive píldora flotante y espacio de trabajo" width="520" />
</p>
<p align="center">
  <sub>Captura real del frontend de escritorio compilado (vista previa en navegador sin host Tauri adjunto).</sub>
</p>
</details>

---

## Por qué MateDive

**Velocidad nativa, sin lastre.**
La ruta de ejecución corre en Rust, sin JVM y sin base de datos externa. Comandos cotidianos como `open`, `scroll`, `zoom` y `undo` evitan el modelo y apuntan a `<= 25ms` p50.

**Usa los modelos que ya tienes.**
Reutiliza tus sesiones de `Codex CLI`, `Claude Code CLI` o `Gemini CLI` dentro de entornos temporales aislados de solo lectura. ¿Prefieres 100 % local? Conecta `Ollama`, `LM Studio` o `vLLM`, o usa uno de los 11 preajustes API en la nube.

**Presente cuando lo pides. Discreto cuando no.**
Una píldora flotante compacta se mantiene al margen hasta que la necesitas, con superposiciones click-through, cursor IA independiente y un `PermissionDock` para conceder permisos arrastrando la app.

**La seguridad viene de serie, no añadida al final.**
Al mover el ratón o escribir, MateDive se pausa al instante. Pulsa `Esc ×2` para detener todo. Los campos de contraseña se enmascaran antes de salir de tu equipo.

---

## Cómo funciona

MateDive ejecuta un bucle simple protegido por compuertas de seguridad: observa la pantalla y el árbol de UI, elige la ruta más rápida (comando local instantáneo o CLI/modelo aislado), realiza acciones nativas y verifica el resultado antes de continuar.

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="Bucle de ejecución de MateDive: Observe, Understand, Act, Verify" width="100%" />
</p>

<p align="center">
  <sub>Fuente editable: <a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### Cuatro modos de operación

| Modo | Actúa en el SO | Ideal para |
| :--- | :--- | :--- |
| **Dry-run** | No | Revisar planes y decisiones de seguridad sin tocar tu escritorio. |
| **Guide** | Nunca | Señalar, resaltar y explicar qué pulsar a continuación. |
| **Background** | App objetivo | Actuar mediante accesibilidad y eventos dirigidos sin robar el foco. |
| **Drive** | Ratón y teclado reales | Ejecución completa bajo compuertas de seguridad. Activo por defecto en escritorio salvo restricción de política. |

---

## Funciones clave

- **Píldora flotante y superposición** — Espacio de trabajo minimalista, cursor IA independiente con estela/trazo suave Catmull-Rom centrípeta, barra inferior de subtítulos `SubtitlePlatter` sin robar foco (doble censura y antiphishing), resaltados y `PermissionDock` paso a paso para permisos de macOS.
- **Tres canales de ejecución** — Comandos locales deterministas en 5 idiomas (objetivo `<= 25ms` p50), voz y visión en vivo (`OpenAI Realtime` / `Gemini Live` con `contextWindowCompression` + `sessionResumption`), `SpeechGateVad` en Rust puro + autodescubrimiento STT local en loopback, y planificador en streaming con `ContextMemory` amigable con KV-cache (compactación por histéresis), autoverificación visual en memoria (retícula roja + superposiciones reflejadas) y redirección `Escribir mientras trabaja` (`Automático` / `Pausar`; `Esc` siempre detiene).
- **Cualquier modelo o CLI** — Detección automática de CLI y motores locales, 17 preajustes integrados, velocidad global y ritmo del cursor, limpieza de memoria en 1 clic, límite de gasto y exportación/importación JSON sin secretos.
- **Interfaz en 5 idiomas** — Disponible en `en`, `zh-CN`, `ja`, `es` y `ko` (385 claves alineadas).
- **Actualizaciones firmadas** — `tauri-plugin-updater` integrado consulta `latest.json` tras iniciar o desde **Ajustes → Actualizaciones** y la bandeja, verificando firmas Ed25519 y `requireSignedVersion` antes de instalar.
- **Listo para MCP** — Servidor MCP tipado de 9 herramientas (HTTP loopback y `stdio` cancelable y apropiativo) con configuración rápida para `claude-code`, `codex`, `opencode`, `cursor` y `antigravity`, además del paquete [`plugin/matedive-computer-use`](plugin/matedive-computer-use/) (`SKILL.md` + `install_plugin.sh`).

---

## Arquitectura

Cuatro capas claras mantienen el control del escritorio rápido e independiente. Modelos, CLI y gobernanza empresarial se conectan lateralmente como capacidades opcionales.

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="Arquitectura en cuatro capas de MateDive" width="100%" />
</p>

<p align="center">
  <sub>Fuente editable: <a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a> · Grafo detallado de 16 crates: <a href="docs/architecture/overview.md">docs/architecture/overview.md</a></sub>
</p>

---

## Seguridad y control

Toda acción — ya provenga de voz, comando local, modelo en la nube, CLI o MCP — pasa por la misma compuerta de seguridad fail-closed.

- **Toma de control inmediata** — `InputArbiter` multiplataforma unificado con sensibilidad configurable (`Estándar` / `Sensible` / `Asistiva`) y escritura en HUD sin pausar (`Esc` nunca se exime).
- **Parada de emergencia** — Pulsa `Esc ×2` para detener todo y liberar teclas o botones retenidos.
- **Privacidad por defecto** — Las contraseñas se enmascaran antes de salir del equipo. `keep_local` bloquea todo tráfico a la nube, incluidas las CLI respaldadas en la nube.
- **Aislamiento de CLI** — `Codex`, `Claude Code` y `Gemini` CLI se ejecutan en directorios temporales `0o700` de solo lectura / sin herramientas con JPEG `0o600` eliminados al salir.
- **Actualizaciones firmadas** — Clave pública Ed25519 fijada con `requireSignedVersion: true`. Descarga y verifica antes de bloquear tareas o detener servicios. Las compilaciones oficiales de macOS están firmadas con Developer ID, notarizadas por Apple y con staple.
- **Gobernanza local por defecto** — La auditoría se guarda en JSONL rotativo local `0o600`. Los servidores HTTP en loopback (`dive-governance` y `dive-mcp`) exigen `Host`, `Origin` y `Sec-Fetch-Site` frente a peticiones entre sitios junto con tokens bearer CSPRNG y protección HMAC-SHA256 + TTL. Los planos opcionales en Java/Spring Boot (`MateGovern`, `MateHive`, `MateOne`) solo pueden endurecer reglas, nunca debilitar la seguridad local.

---

## Inicio rápido

### Instalar v0.1.0

Descarga los instaladores oficiales desde [GitHub Release v0.1.0](https://github.com/mateaix/matedive/releases/tag/v0.1.0) y verifica `SHA256SUMS`:

| Plataforma | Instalador | Notas |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_0.1.0_aarch64.dmg` | Firmado con Developer ID, notarizado por Apple y staple; autoactualización vía `.app.tar.gz`. |
| **Windows (x64)** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS admite actualizaciones firmadas en modo pasivo; MSI para despliegue empresarial. |
| **Linux (x86_64)** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage admite autoactualización firmada; `.deb` para Debian/Ubuntu. |

Las apps instaladas comprueban [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json) automáticamente o desde **Ajustes → Actualizaciones** y el menú de la bandeja.

### Compilar desde el código fuente

#### Requisitos previos

- **Rust** `1.95+` estable (Edition `2024`, Cargo Resolver `3`)
- **Node.js** `20+` y `npm`
- **macOS 14+** para la app de escritorio verificada en ejecución (ver [Soporte de plataformas](#soporte-de-plataformas))

#### Ejecutar y compilar

```bash
# Verificación completa (frontend, fmt, clippy -D warnings, tests, schemas, smoke, doctor, cross-checks)
./scripts/verify.sh

# Ejecutar la app de escritorio en desarrollo
cd apps/desktop && npm install && npx tauri dev

# Compilar paquetes para macOS (.app y .dmg)
cd apps/desktop && npx tauri build --bundles app,dmg
```

### Primer inicio y permisos en macOS

Abre **Espacio de trabajo → Preparación y privacidad** y pulsa cualquier permiso pendiente para abrir el `PermissionDock`:

1. **Grabación de pantalla** — Necesario para leer la pantalla (*requiere reiniciar MateDive tras activarlo; las compilaciones firmadas conservan el permiso al actualizar*).
2. **Accesibilidad** — Necesario para inspeccionar controles y enviar acciones.
3. **Monitorización de entrada** — Necesario para detectar `Esc ×2` y la toma de control manual.
4. **Micrófono** (*opcional*) — Solo para entrada de voz.

### Ejemplos de configuración

**App de escritorio (recomendado):**
Abre **Ajustes → Modelos**. Las CLI detectadas (`Codex CLI`) o motores locales (`Ollama`) aparecen arriba; pulsa **Activar** para empezar.

**CLI con variables de entorno:**

```bash
# Ollama local (compatible con OpenAI)
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# O una CLI multimodal
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default

# Diagnóstico, prueba smoke offline o un plan único
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake

# Vista previa de integración MCP (claude-code | codex | opencode | cursor | antigravity)
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
```

---

## Soporte de plataformas

| Plataforma | Estado | Notas |
| :--- | :--- | :--- |
| **macOS** | **Disponible** | Verificado en ejecución local y en CI (`Quartz`, `SCStream`, Accessibility, `NSWindow` transparente click-through). `.dmg` oficial `v0.1.0` notarizado y autoactualización firmada. |
| **Windows** | **Experimental** | Backend en Rust puro (`windows-sys` GDI, `SendInput`, puerta UIPI, UIA). Compilado y probado en CI (`windows-latest`); `.exe`/`.msi` oficial `v0.1.0` y autoactualización firmada. |
| **Linux (X11)** | **Experimental** | Backend en Rust puro (`x11rb` X11/XTest, `XInput2`, AT-SPI2). Compilado y probado en CI (`ubuntu-24.04`, incl. Xvfb X11 E2E); `.AppImage`/`.deb` oficial `v0.1.0` y autoactualización firmada. |
| **Linux (Wayland)** | **Solo captura / Planificado** | La captura funciona con `grim`. La inyección de entrada sigue fail-closed hasta el consentimiento del portal RemoteDesktop/EIS. |

---

## Integraciones de modelos

MateDive incluye **17 preajustes integrados**. Las credenciales se guardan en **llavero de macOS** (archivo local privado en Windows y Linux) y nunca se exportan en JSON.

| Categoría | Soportados | Detalles |
| :--- | :--- | :--- |
| **CLI locales** | `Codex CLI`, `Claude Code CLI`, `Gemini CLI` | Detección automática; sandbox temporal `0o700` de solo lectura / sin herramientas; bloqueado con `keep_local`. |
| **Motores locales** | `Ollama`, `LM Studio`, `vLLM` | Descubrimiento en localhost; las capturas no salen del equipo. |
| **API en la nube** | 11 preajustes (`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `xAI`, `DeepSeek`, `Bailian`, `Zhipu`, `Moonshot`, `Volcengine`, `SiliconFlow`) | Credenciales compartidas, pruebas HTTP/WS estratificadas y ajuste de velocidad/resolución. |
| **Audio en vivo** | `OpenAI Realtime`, `Gemini Live` | Voz dúplex con `EnergyVAD`, interrupción inmediata y herramientas protegidas. |

<p align="center">
  <img src="assets/screenshots/settings-models.png" alt="MateDive configuración minimalista de modelos y CLI" width="520" />
</p>

<p align="center">
  <sub>Vista minimalista Ajustes → Modelos (captura real del frontend; el envío en la nube de las CLI se informa explícitamente).</sub>
</p>

---

## Preguntas frecuentes, limitaciones y hoja de ruta

**¿Cómo funcionan las actualizaciones automáticas?**
MateDive comprueba el manifiesto [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json) firmado con Ed25519 en GitHub Releases 6 segundos tras iniciar o manualmente desde **Ajustes → Actualizaciones** / bandeja. Con `requireSignedVersion: true`, las firmas se validan antes de bloquear tareas o detener servicios.

**¿`keep_local` bloquea las CLI `Codex`, `Claude Code` y `Gemini`?**
Sí. Estas CLI procesan capturas en sus servicios en la nube, así que `keep_local` las bloquea en modo fail-closed. Para uso estrictamente offline, emplea `Ollama`, `LM Studio` o `vLLM`.

**¿Por qué Grabación de pantalla no surte efecto de inmediato en macOS?**
macOS exige reiniciar la app tras habilitar el permiso. Usa el botón **Reiniciar** en `PermissionDock`.

**¿Dónde se guardan las claves API?**
En el llavero de macOS o en un archivo local privado exclusivo del usuario en Windows y Linux. El JSON exportado nunca incluye secretos.

**¿Por qué MateDive no hace clic ni escribe en Wayland?**
Wayland bloquea por diseño la entrada sintética sin consentimiento explícito. MateDive se mantiene fail-closed hasta soportar el portal RemoteDesktop/EIS.

### Limitaciones conocidas

- La inyección de entrada en Wayland aún no está disponible (solo captura).
- Grabación de pantalla en macOS requiere reiniciar la app tras la autorización inicial.
- La ejecución nativa de Windows y Linux se verifica en CI, no en máquinas de desarrollo macOS.

### Hoja de ruta

- **Entrada en Wayland** — Flujo de consentimiento del portal RemoteDesktop / EIS.
- **Paridad Windows y Linux** — Mejora de instaladores y validación en escritorio real.
- **Actualización a `NSPanel` nativo** — Subclase completa de panel no activante en macOS.
- **Gobernanza empresarial** — Integración de referencia Java/Spring Boot para `MateGovern`, `MateHive` y `MateOne`.

---

## Documentación

- [Sitio de documentación en línea (5 idiomas)](docs/README.md)
- [Arquitectura del sistema y grafo de crates](docs/architecture/overview.md)
- [Guía de firma y actualizaciones automáticas](docs/release/signing-and-auto-updates.md)
- [Notas de lanzamiento y checksums v0.1.0](docs/releases/v0.1.0.md)
- [Hoja de ruta multiplataforma](docs/architecture/multi-platform-roadmap.md)
- [Matriz de paridad con Freefall](docs/architecture/freefall-parity-matrix.md)
- [Estándares de ingeniería y seguridad](docs/harness/engineering-standards.md)
- [Registro de desarrollo](docs/development/LEDGER.md)
- [Especificación SPI de gobernanza Java](integrations/java-governance/README.md)

## Contribuir

Las contribuciones son bienvenidas. Mantén los cambios mínimos, preserva los invariantes fail-closed y ejecuta `./scripts/verify.sh` antes de abrir un pull request. Consulta [Estándares de ingeniería y seguridad](docs/harness/engineering-standards.md).

## Licencia

MIT — consulta [LICENSE](LICENSE) y [NOTICE](NOTICE).
