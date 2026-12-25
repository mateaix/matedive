# Instalar MateDive

Descarga instaladores precompilados de `v0.1.0` desde GitHub Releases o compila desde el código fuente con Rust y Node.js.

## Instalación rápida (macOS, 1 línea)

Instala la compilación firmada `v0.1.0` de macOS (Apple Silicon) sin `sudo` (define `MATEDIVE_VERSION=latest` para seguir la versión más reciente):

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

El instalador exige HTTPS (TLS 1.2+), rechaza entradas duplicadas en conflicto en `SHA256SUMS`, ejecuta `codesign --verify --deep --strict` con `TeamIdentifier=5C8T5KLB8W` fijado, valida con `spctl` y reemplaza mediante copia de seguridad y `mv` con reversión ante `INT`/`TERM`.

## Descargar v0.1.0

Obtén los instaladores en [v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) y verifica su integridad con `SHA256SUMS`.

| Plataforma | Paquete | Notas |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_0.1.0_aarch64.dmg` | Firmado con Developer ID, notarizado y sellado por Apple; actualizaciones integradas vía `.app.tar.gz`. |
| **Windows (x64)** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS admite actualizaciones automáticas pasivas firmadas con Ed25519; MSI para despliegue empresarial. |
| **Linux (x86_64)** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage admite actualizaciones automáticas firmadas con Ed25519; `.deb` para Debian/Ubuntu. |

```bash
# Verificar las sumas de verificación descargadas (macOS)
shasum -a 256 -c SHA256SUMS
```

> Las compilaciones de macOS firmadas formalmente conservan tus permisos de Grabación de pantalla, Accesibilidad y Supervisión de entrada en futuras actualizaciones.

## Compilar desde el código fuente

Requisitos previos:

- **Rust** `1.95+` estable (Edition `2024`, Cargo Resolver `3`)
- **Node.js** `20.19+` / `22+` y `npm`
- **macOS 14+** para la aplicación de escritorio verificada localmente en ejecución (consulta [Arquitectura](../engineering/architecture.md) para el estado en Windows y Linux)

```bash
git clone https://github.com/mateaix/matedive.git
cd matedive

# Ejecutar verificación completa (frontend, fmt, clippy -D warnings, tests, schemas, smoke, doctor)
./scripts/verify.sh

# Iniciar la aplicación de escritorio en modo desarrollo
cd apps/desktop && npm install && npx tauri dev

# Compilar paquetes de macOS (.app y .dmg)
npx tauri build --bundles app,dmg
```

## Lista de comprobación del primer inicio

1. Inicia MateDive y abre la cápsula flotante con tu atajo global o el icono de la bandeja.
2. Completa [Permisos y preparación](permissions.md) para Grabación de pantalla, Accesibilidad y Supervisión de entrada.
3. Abre **Configuración → Modelos** y activa una CLI detectada, un motor local o una clave de API.
4. Empieza con un comando local rápido como `open Calculator` o prueba `Dry-run` antes de cambiar a `Drive`.
