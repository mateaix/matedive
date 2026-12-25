# MCP 与命令行

MateDive 内置强类型 9 工具 MCP 服务与独立的 `matedive-cli` 工具，支持离线校验、自检诊断、规划预览与编辑器集成。

## 9 工具 MCP 服务

默认关闭（local-first）。可在 **设置 → 本地控制平面** 开启环回 HTTP，或直接通过 `stdio` 运行：

- 所有工具调用都与桌面胶囊经过同一道 `SafetyGate` 与治理审计钩子。
- 环回 HTTP 同时强制执行 `Host`、`Origin` 与 `Sec-Fetch-Site` 防跨站 / DNS 重绑定校验，并要求 CSPRNG Bearer Token（至少 32 位 ASCII 字符，常量时间比对）。
- `stdio` 传输支持安全取消与抢占。

## 对接编码智能体

一键预览或写入 `claude-code`、`codex`、`opencode`、`cursor` 与 `antigravity` 的 MCP 配置：

```bash
# 仅预览变更，不修改任何文件
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json

# 其他支持宿主：claude-code | codex | opencode | cursor | antigravity
cargo run -p dive-runtime --bin matedive-cli -- connect codex --dry-run

# 或使用打包好的插件与 SKILL.md 安装脚本
./plugin/matedive-computer-use/install_plugin.sh codex --dry-run
```

TOML 配置写入使用 `toml_edit`，所有写入均包含符号链接与 `O_NOFOLLOW` 检查及原子替换。

## 常用 CLI 命令

```bash
# 离线端到端冒烟验证
cargo run -p dive-runtime --bin matedive-cli -- smoke

# 脱敏自检诊断（文本或 JSON）
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json

# 使用假模型预览单次执行计划（另提供 replay 与 mcp 子命令）
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake
```
