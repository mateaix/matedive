# 更新日志

MateDive 版本发布记录，每个版本单独维护一份 Markdown 文档。

## 版本列表

| 版本 | 发布日期 | 核心变更 |
| :--- | :--- | :--- |
| [v0.1.0](v0.1.0.md) | `2026-12-24` | 首个正式版，覆盖 macOS（Developer ID 公证）、Windows 与 Linux，内置 Ed25519 签名应用内自动升级。 |

- **GitHub Releases**：https://github.com/mateaix/matedive/releases
- **自动升级清单**：https://github.com/mateaix/matedive/releases/latest/download/latest.json

## 版本规范与自动升级

每个版本独立存放于 `docs/content/<lang>/changelog/v<major>.<minor>.<patch>.md`，构建时按语义化版本倒序自动发现并生成独立页面。桌面端升级前通过 `latest.json` 校验 Ed25519 签名与 `requireSignedVersion: true`。
