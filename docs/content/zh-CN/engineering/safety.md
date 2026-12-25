# 安全与隐私

所有操作——无论来自语音、本地即时指令、云端模型、CLI 还是 MCP——都必须通过同一道 fail-closed `SafetyGate`。

## Fail-closed 不变量

- **拒绝优先、确认其次、放行最后** — 模型/判定器输出异常、目标歧义、超时或安全输入框检测失败时绝不静默执行。
- **仅限强类型命令** — 不允许裸 shell 字符串绕过解析；所有通道统一转为 `dive_protocol::Command` AST 并交由 `SafetyGate` 评估。
- **线性时间拦截规则** — 采用 Rust `regex` 与确定性 bash/PowerShell 去混淆状态机（无回溯正则），通过 2,000+ 字符对抗用例测试。
- **进程身份绑定** — 私有采集与后台执行绑定 `(pid, start_time)`，绝不只依赖 PID。
- **安全释放保证** — 中断、取消、错误或释放时，`HeldState` 先移回拖拽起点松开鼠标按钮，再按逆序释放按下的按键。

## 接管与紧急停止

- **统一 `InputArbiter`** — 跨 macOS（`CGEventTap`）、Windows（`WH_MOUSE_LL`/`WH_KEYBOARD_LL`）与 Linux X11（`XInput2`）运行，支持标准 / 灵敏 / 防误触三档阈值。
- **运行中打字纠偏** — `自动` 模式豁免胶囊内部交互以便实时纠偏，但 **`Esc` 永不豁免**。
- **紧急停止（`Esc ×2`）** — 触发 `KillSwitch`、清空排队任务、立即停止语音/Live 并释放按住的键鼠。

## 隐私与脱敏

- **密码框遮蔽** — 密码输入框在截图离开设备前完成 BGRA 遮蔽。
- **零密钥日志** — 错误、日志与审计事件均经 `dive_safety::redact` 处理并剥离控制/bidi/不可见字符。
- **`keep_local` 出口门禁** — 拦截全部云端 API 以及云端驱动的 CLI（`Codex`、`Claude Code`、`Gemini`）。
- **所有者私有存储** — 本地配置与滚动审计 JSONL 强制 `0o600` 文件权限（目录 `0o700`）并拒绝符号链接与硬链接。

## 单调收紧治理 SPI

`v0.1.0` 完全独立运行，零 JVM、零数据库。可选企业控制平面（`MateGovern`、`MateHive`、`MateOne`）通过 `dive-governance` 以 HMAC-SHA256 + TTL 防重放接入，且**只能收紧规则**——绝不能削弱本地安全或绕过用户确认。本地环回 HTTP 服务（`dive-governance` 与 `dive-mcp`）同时强制校验 `Host`、`Origin` 与 `Sec-Fetch-Site` 跨站请求头及 CSPRNG Bearer Token。
