# Notas de la versión v0.1.0

Publicación inicial oficial de MateDive (`v0.1.0`, commit `f653b2b`, publicada el `2026-12-24`) con instaladores nativos para macOS, Windows y Linux y actualizaciones automáticas integradas firmadas con Ed25519.

- **GitHub Release**: https://github.com/mateaix/matedive/releases/tag/v0.1.0
- **Manifiesto de actualización**: https://github.com/mateaix/matedive/releases/latest/download/latest.json
- **Ejecución de CI (`51542727627`)**: `macos-latest`, `ubuntu-24.04` (incl. prueba E2E X11 en Xvfb), `windows-latest` — todo en verde.
- **Ejecución de Release (`51545281434`)**: Los 3 paquetes de plataforma + `SHA256SUMS` — todo en verde.

## Artefactos de la versión y SHA-256

| Archivo | Tamaño | Notas | SHA-256 |
| :--- | ---: | :--- | :--- |
| `MateDive_0.1.0_aarch64.dmg` | 8.3 MB | macOS firmado con Developer ID, notarizado y sellado | `17767a8d819d64b1853d1546b14c65d2224cdcbbd019223b3e9ffbba122bb0fc` |
| `MateDive_0.1.0_aarch64.app.tar.gz` | 8.0 MB | Archivo updater macOS (`version:0.1.0`) | `be9f4a3750b7c6296f1cc63a107c50927d9fe0621434e6ac8ce1247c212de604` |
| `MateDive_0.1.0_aarch64.app.tar.gz.sig` | 444 B | Firma Ed25519 macOS | `1d320aeec4407660da2387513eae869b2d5445774968a38a4c19211c63eff1df` |
| `MateDive_0.1.0_x64-setup.exe` | 5.9 MB | Windows x64 NSIS (`version:0.1.0`) | `2c14c9c419caedeb6135bf29f31e36fe0a7dae4017608314e5a0e4e364a8f99a` |
| `MateDive_0.1.0_x64-setup.exe.sig` | 436 B | Firma Ed25519 Windows | `6d94b9089a06b25a22475f609d7022cd49cbccb657609a2721618dc75fad4aae` |
| `MateDive_0.1.0_x64_en-US.msi` | 8.6 MB | Instalador Windows x64 MSI | `4790fc4cc81e2d02971a7aec09397b2c3c0d9ae9d51531b0e81e217b079a36ce` |
| `MateDive_0.1.0_amd64.AppImage` | 84 MB | Linux x86_64 AppImage (`version:0.1.0`) | `c4a154ff6e8e66bc5d37478e623883af5812a513df2e342d1adb9a552a3004f0` |
| `MateDive_0.1.0_amd64.AppImage.sig` | 440 B | Firma Ed25519 Linux | `9bd898edaa7fd44d547514e97e4f8f8c61291afe9f1507a3a5fb9919defc5991` |
| `MateDive_0.1.0_amd64.deb` | 9.6 MB | Linux x86_64 Debian/Ubuntu | `345264a12c5f39ccceb4c888865bd8b9f48a157430c5601941bae070a76c0189` |
| `latest.json` | 2.0 KB | Manifiesto firmado de 3 SO | `a2dbc5a095dbc4f9db4bea72cf52dc61aab8f3f750bd280b584b38be2421f2bc` |
| `SHA256SUMS` | 951 B | Manifiesto completo de sumas | — |

## IDs de notarización de Apple

- **Identidad**: `Developer ID Application: Beijing Daotiandi Technology Co., Ltd. (5C8T5KLB8W)`
- **ID de envío de la app**: `cf2710ba-67d3-4945-978b-35ec96a39483` (`Accepted`, sellado, `spctl: accepted`)
- **ID de envío del DMG**: `d9fa4045-aec4-4a15-bcee-80a8e121a7bd` (`Accepted`, sellado, `spctl: accepted`)

## Preguntas frecuentes

- **¿`keep_local` bloquea `Codex`, `Claude Code` y `Gemini` CLIs?** Sí — procesan capturas mediante sus servicios en la nube, así que `keep_local` las bloquea en modo fail-closed. Usa `Ollama`, `LM Studio` o `vLLM` sin conexión.
- **¿Por qué Grabación de pantalla no surtió efecto de inmediato en macOS?** macOS exige reiniciar tras la concesión inicial. Haz clic en **Reiniciar** dentro de `PermissionDock`.
- **¿Dónde se guardan las claves de API?** En macOS Keychain en macOS, o en un archivo privado exclusivo del propietario en Windows y Linux.
- **¿Por qué Wayland es solo captura?** Wayland bloquea por diseño la entrada sintética sin consentimiento; MateDive permanece fail-closed pendiente del soporte del portal RemoteDesktop/EIS.

## Limitaciones conocidas y hoja de ruta

- **Limitaciones**: La inyección de entrada en Wayland no está disponible (solo captura); Grabación de pantalla en macOS requiere un único reinicio; los runtimes nativos de Windows/Linux están verificados en CI.
- **Hoja de ruta**: Entrada Wayland mediante RemoteDesktop/EIS, verificación interactiva en escritorio real para Windows/Linux, actualización nativa a `NSPanel` en macOS y referencia de gobernanza empresarial Java/Spring Boot.
