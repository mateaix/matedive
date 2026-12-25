# 安装 MateDive

直接从 GitHub Releases 下载 `v0.1.0` 预编译安装包，或使用 Rust 与 Node.js 从源码构建。

## 快速安装（macOS，一行命令）

无需 `sudo`，一键安装正式签名的 macOS Apple Silicon `v0.1.0` 版本（如需跟随最新版本，可设置 `MATEDIVE_VERSION=latest`）：

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

脚本强制使用 HTTPS（TLS 1.2+），拒绝冲突的重复 `SHA256SUMS` 条目，执行 `codesign --verify --deep --strict` 并固定校验 `TeamIdentifier=5C8T5KLB8W` 与 `spctl`，通过暂存目录备份并 `mv` 替换，在收到 `INT`/`TERM` 时自动回滚。

## 下载 v0.1.0

前往 [v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) 获取安装包，并使用 `SHA256SUMS` 校验完整性。

| 平台 | 安装包 | 说明 |
| :--- | :--- | :--- |
| **macOS（Apple Silicon）** | `MateDive_0.1.0_aarch64.dmg` | Developer ID 正式签名、Apple 公证与 staple；通过 `.app.tar.gz` 支持应用内自动更新。 |
| **Windows（x64）** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS 支持被动式 Ed25519 签名自动更新；MSI 适合企业部署。 |
| **Linux（x86_64）** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage 支持 Ed25519 签名自动更新；`.deb` 适合 Debian/Ubuntu。 |

```bash
# 校验下载文件的 SHA-256（macOS）
shasum -a 256 -c SHA256SUMS
```

> 正式签名的 macOS 版本在后续自动升级时会保留已授予的屏幕录制、辅助功能与输入监控权限。

## 从源码构建

安装前提：

- **Rust** `1.95+` stable 工具链（Edition `2024`，Cargo Resolver `3`）
- **Node.js** `20.19+` / `22+` 与 `npm`
- **macOS 14+**（本地已实测桌面端；Windows 与 Linux 状态见[系统架构](../engineering/architecture.md)）

```bash
git clone https://github.com/mateaix/matedive.git
cd matedive

# 执行全量校验（前端、fmt、clippy -D warnings、全部测试、schema、smoke、doctor）
./scripts/verify.sh

# 开发模式启动桌面应用
cd apps/desktop && npm install && npx tauri dev

# 构建 macOS 安装包（.app 与 .dmg）
npx tauri build --bundles app,dmg
```

## 首次启动检查清单

1. 启动 MateDive，使用全局快捷键或系统托盘图标唤起悬浮胶囊。
2. 按[系统权限与就绪检查](permissions.md)完成屏幕录制、辅助功能与输入监控授权。
3. 打开 **设置 → 模型**，一键启用本机已探测到的 CLI、本地引擎或 API Key。
4. 先用 `打开计算器` 等即时指令或在 `Dry-run` 模式下熟悉流程，再切换至 `Drive`。
