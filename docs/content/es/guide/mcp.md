# MCP y CLI

MateDive incluye un servidor MCP de 9 herramientas fuertemente tipado y el binario independiente `matedive-cli` para verificación sin conexión, diagnósticos, planificación e integración con editores.

## Servidor MCP de 9 herramientas

Deshabilitado por defecto (local-first). Activa HTTP en loopback desde **Configuración → Plano de control** o ejecuta `stdio` directamente:

- Cada llamada de herramienta pasa por los mismos hooks de `SafetyGate` y auditoría de gobernanza que el HUD de escritorio.
- HTTP en loopback aplica protecciones anti-CSRF / DNS-rebinding (`Host`, `Origin` y `Sec-Fetch-Site`) junto con un token bearer CSPRNG (`>= 32` caracteres ASCII, comparación en tiempo constante).
- El transporte `stdio` es seguro ante cancelaciones y preemptible.

## Conectar agentes de programación

Previsualiza o aplica la configuración MCP para `claude-code`, `codex`, `opencode`, `cursor` y `antigravity`:

```bash
# Previsualizar cambios sin modificar ningún archivo
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json

# Otros destinos soportados: claude-code | codex | opencode | cursor | antigravity
cargo run -p dive-runtime --bin matedive-cli -- connect codex --dry-run

# O usa el plugin empaquetado con SKILL.md
./plugin/matedive-computer-use/install_plugin.sh codex --dry-run
```

Las escrituras de archivos usan `toml_edit` para configuraciones TOML, protecciones de symlink y `O_NOFOLLOW`, y reemplazo atómico.

## Comandos esenciales de CLI

```bash
# Prueba de humo sin conexión de extremo a extremo
cargo run -p dive-runtime --bin matedive-cli -- smoke

# Autodiagnósticos censurados (texto o JSON)
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json

# Vista previa de un plan sin conexión con modelo simulado (también: replay, mcp)
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake
```
