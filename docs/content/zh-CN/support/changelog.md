# v0.1.0 发布说明

MateDive 首个正式版本（`v0.1.0`，提交 `f653b2b`，发布于 `2026-12-24`），提供 macOS、Windows 与 Linux 原生安装包以及 Ed25519 签名应用内自动升级。

- **GitHub Release**：https://github.com/mateaix/matedive/releases/tag/v0.1.0
- **自动更新清单**：https://github.com/mateaix/matedive/releases/latest/download/latest.json
- **CI 运行（`51542727627`）**：`macos-latest`、`ubuntu-24.04`（含 Xvfb X11 E2E）、`windows-latest` 全部通过。
- **Release 运行（`51545281434`）**：三端打包与 `SHA256SUMS` 全部通过。

## 发布资产与 SHA-256

| 文件 | 大小 | 说明 | SHA-256 |
| :--- | ---: | :--- | :--- |
| `MateDive_0.1.0_aarch64.dmg` | 8.3 MB | macOS Developer ID 签名、公证与 staple | `17767a8d819d64b1853d1546b14c65d2224cdcbbd019223b3e9ffbba122bb0fc` |
| `MateDive_0.1.0_aarch64.app.tar.gz` | 8.0 MB | macOS 更新归档（`version:0.1.0`） | `be9f4a3750b7c6296f1cc63a107c50927d9fe0621434e6ac8ce1247c212de604` |
| `MateDive_0.1.0_aarch64.app.tar.gz.sig` | 444 B | macOS Ed25519 签名 | `1d320aeec4407660da2387513eae869b2d5445774968a38a4c19211c63eff1df` |
| `MateDive_0.1.0_x64-setup.exe` | 5.9 MB | Windows x64 NSIS（`version:0.1.0`） | `2c14c9c419caedeb6135bf29f31e36fe0a7dae4017608314e5a0e4e364a8f99a` |
| `MateDive_0.1.0_x64-setup.exe.sig` | 436 B | Windows Ed25519 签名 | `6d94b9089a06b25a22475f609d7022cd49cbccb657609a2721618dc75fad4aae` |
| `MateDive_0.1.0_x64_en-US.msi` | 8.6 MB | Windows x64 MSI 安装包 | `4790fc4cc81e2d02971a7aec09397b2c3c0d9ae9d51531b0e81e217b079a36ce` |
| `MateDive_0.1.0_amd64.AppImage` | 84 MB | Linux x86_64 AppImage（`version:0.1.0`） | `c4a154ff6e8e66bc5d37478e623883af5812a513df2e342d1adb9a552a3004f0` |
| `MateDive_0.1.0_amd64.AppImage.sig` | 440 B | Linux Ed25519 签名 | `9bd898edaa7fd44d547514e97e4f8f8c61291afe9f1507a3a5fb9919defc5991` |
| `MateDive_0.1.0_amd64.deb` | 9.6 MB | Linux x86_64 Debian/Ubuntu | `345264a12c5f39ccceb4c888865bd8b9f48a157430c5601941bae070a76c0189` |
| `latest.json` | 2.0 KB | 三端签名更新清单 | `a2dbc5a095dbc4f9db4bea72cf52dc61aab8f3f750bd280b584b38be2421f2bc` |
| `SHA256SUMS` | 951 B | 全资产校验清单 | — |

## Apple 公证记录

- **签名证书**：`Developer ID Application: Beijing Daotiandi Technology Co., Ltd. (5C8T5KLB8W)`
- **App 公证 ID**：`cf2710ba-67d3-4945-978b-35ec96a39483`（`Accepted`、staple、`spctl: accepted`）
- **DMG 公证 ID**：`d9fa4045-aec4-4a15-bcee-80a8e121a7bd`（`Accepted`、staple、`spctl: accepted`）

## 常见问题

- **开启 `keep_local` 会拦截 `Codex`、`Claude Code`、`Gemini` CLI 吗？** 会——它们经由云端服务处理截图，因此会被 fail-closed 拦截。严格离线请使用 `Ollama`、`LM Studio` 或 `vLLM`。
- **macOS 开启屏幕录制后为何未立即生效？** macOS 要求首次授权后重启应用，点击 `PermissionDock` 中的 **重启** 按钮即可。
- **API Key 保存在哪里？** macOS 使用系统钥匙串；Windows 与 Linux 使用仅当前用户可读写的私有本地文件。
- **Wayland 为什么仅支持采集？** Wayland 默认禁止未经授权的合成输入；在接入 RemoteDesktop/EIS Portal 前保持 fail-closed。

## 已知限制与路线图

- **已知限制**：Wayland 暂不支持键鼠注入；macOS 屏幕录制首次授权后需重启；Windows 与 Linux 原生运行验证目前在 CI 执行。
- **路线图**：接入 RemoteDesktop/EIS Wayland 输入、完善 Windows/Linux 桌面实测、macOS 原生 `NSPanel` 升级及 Java/Spring Boot 企业治理参考实现。
