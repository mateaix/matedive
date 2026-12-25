# MateDive 文档中心

纯 Rust 桌面智能体：零 Python / JVM，常见操作走本地即时通道（目标 `<= 25ms` p50），直接复用已登录的 `Claude Code`、`Codex`、`Gemini` CLI，无需额外 API Key。

## 从这里开始

- [安装 MateDive](install.md) — 下载 macOS、Windows 与 Linux 的 `v0.1.0` 正式安装包，或从源码构建。
- [系统权限与就绪检查](permissions.md) — 通过 `PermissionDock` 完成 macOS 屏幕录制、辅助功能、输入监控与麦克风授权。
- [协作模式与控制项](../guide/modes.md) — 切换 `Dry-run`、`Guide`、`Background` 与 `Drive`，并调整接管灵敏度与纠偏策略。
- [模型、CLI 与实时语音](../guide/models.md) — 复用 `Codex`、`Claude Code`、`Gemini` CLI，直连本地引擎或配置云端 API。
- [MCP 与命令行](../guide/mcp.md) — 通过 9 工具 MCP 服务与 `matedive-cli` 对接常见编码智能体。
- [系统架构](../engineering/architecture.md) — 四层架构、三条执行通道与 16 个 crate 无环依赖图。
- [安全与隐私](../engineering/safety.md) — fail-closed 安全门禁、密码遮蔽、`keep_local` 与单调收紧治理 SPI。
- [签名自动升级](../engineering/updates.md) — 固定 Ed25519 校验、`requireSignedVersion` 与 Apple 公证机制。
- [更新日志](../changelog/index.md) — 按版本拆分的发布记录、SHA-256 校验值、公证 ID、常见问题与路线图。
