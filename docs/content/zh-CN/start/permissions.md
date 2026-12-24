# 系统权限与就绪检查

MateDive 仅申请观察屏幕、执行安全操作与感知人类接管所必需的系统权限。

## macOS 权限

打开 **工作台 → 就绪检查与隐私**，点击任一未授权项即可唤起可拖入授权的 `PermissionDock`：

| 权限 | 用途 | 需要重启吗？ |
| :--- | :--- | :--- |
| **屏幕录制** | 采集屏幕画面以理解当前界面内容。 | 需要 — 点击 `PermissionDock` 中的 **重启**。 |
| **辅助功能** | 读取界面控件树并执行后台定向操作。 | 不需要 |
| **输入监控** | 检测真实键鼠接管与双击 `Esc` 急停。 | 建议重启 |
| **麦克风**（*可选*） | 仅在语音输入或全双工实时语音时需要。 | 不需要 |

> 官方 `v0.1.0` macOS 版本已完成正式 Developer ID 签名、Apple 公证与 staple，后续应用内升级会保留既有 TCC 授权。

## Windows 与 Linux 就绪状态

- **Windows（实验性）**：纯 Rust 后端（`windows-sys` GDI 采集与 `WDA_EXCLUDEFROMCAPTURE`、`SendInput`、严格 UIPI 门禁、低级钩子及 `windows 0.62` STA COM UIA）。已在 CI（`windows-latest`）原生构建测试。
- **Linux X11（实验性）**：纯 Rust 后端（`x11rb` X11/RandR/XTest、`XInput2` 接管监听及 `zbus` AT-SPI2 worker）。已在 CI（`ubuntu-24.04`，含 Xvfb 实时 X11 E2E）原生构建测试。
- **Linux Wayland（仅采集）**：可通过 `grim` 采集画面；键鼠注入在获得 RemoteDesktop/EIS Portal 授权前保持 fail-closed。

## 自检诊断

可随时在终端或 **设置** 中运行自检：

```bash
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json
```

诊断输出全程脱敏，绝不打印 API Key、输入文本或密码字段内容。
