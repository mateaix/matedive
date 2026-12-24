# 签名自动升级

MateDive 在 macOS、Windows 与 Linux 上内置基于 Ed25519 签名的应用内自动升级（`tauri-plugin-updater` `2.14.1`）。

## 更新流程

1. **启动静默检查** — 桌面端挂载 6 秒后静默请求签名清单 `https://github.com/mateaix/matedive/releases/latest/download/latest.json`。
2. **手动检查** — 随时在 **设置 → 软件更新** 或系统托盘菜单（**Check for Updates...**）触发。
3. **更新提示圆点** — 有新版本时，**设置** 页签会显示绿色提示圆点。
4. **下载并重启** — 展示脱敏更新说明与实时下载进度，安装完成后平滑重启。

## 密码学与运行时安全

- **固定 Ed25519 公钥** — 写入 `apps/desktop/src-tauri/tauri.conf.json`（与 `~/.tauri/matedive.key.pub` 完全一致）。
- **`requireSignedVersion: true`** — 防止被篡改的清单把新版本号配给旧版本的合法签名包。
- **禁止前端直接绕过** — `capabilities/default.json` 刻意移除 `updater:default`；所有检查与安装均经由校验 `require_window("main")` 的 `check_desktop_update` / `install_desktop_update` 完成。
- **先验证后停服** — `update.download(...)` 先完成 Ed25519 签名与版本校验，再原子锁定 `agent_busy`、清理 `TalkGuard`、停止语音/Live/悬浮确认及本地 MCP/治理服务并执行 `update.install(bytes)`。
- **不打断运行中任务** — 任务运行期间拒绝安装更新；更新安装期间 `run_agent_prompt` 快速拒绝新任务。
- **文本脱敏** — 错误信息与更新日志均剥离控制、bidi 与不可见 Unicode 字符。

## 各平台更新行为

| 平台 | 更新产物 | 安装模式 |
| :--- | :--- | :--- |
| **macOS（Apple Silicon）** | `MateDive_<ver>_aarch64.app.tar.gz` + `.sig` | 已公证并 staple 的 `.app` 归档，自动替换并重启。 |
| **Windows（x64）** | `MateDive_<ver>_x64-setup.exe` + `.sig` | NSIS `passive` 被动式安装器；完成清理后进程退出。 |
| **Linux（x86_64）** | `MateDive_<ver>_amd64.AppImage` + `.sig` | 便携 AppImage 替换并重启。 |

## 签名与公证手册

发版人员将 `apps/desktop/.env` 与 `~/.tauri/matedive.key` 以 `600` 权限保存在仓库外。macOS 执行 `scripts/desktop-release-macos.sh --bundles app,dmg --require-notarize --install` 完成 Developer ID 签名、Apple 公证、staple，并**仅在公证成功后**打包签名 `.app.tar.gz`。完整流程见仓库内 `docs/release/signing-and-auto-updates.md`。
