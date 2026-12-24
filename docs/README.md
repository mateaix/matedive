# MateDive Online Documentation Site

Standalone, static, 5-language (`en`, `zh-CN`, `ja`, `es`, `ko`) documentation site for MateDive.
Built with **Vite 8 + React 19 + `react-markdown` + `remark-gfm` + `lucide-react`**, prerendered to **56 static HTML pages** (`dist/index.html` + `dist/<lang>-<topic>.html`, including per-version `changelog-v*.html` pages) with zero backend required.

All existing engineering documents (`docs/architecture/`, `docs/harness/`, `docs/release/`, `docs/releases/`, `docs/development/`) stay untouched at their original paths.

## Structure

```text
docs/
├── content/{en,zh-CN,ja,es,ko}/   # 10 guide topics + per-version changelog/v*.md (55 Markdown files)
├── public/                        # Logo, diagrams, screenshots, and 60s demo MP4 + poster
├── src/                           # React 19 renderer, CSS theme, search, and lean runtimes
├── index.html                     # Multi-entry shell
├── vite.config.js                 # Vite 8 manifest & image-size build config
├── prerender.mjs                  # Static HTML + hreflang + optional sitemap.xml generator
├── check.py                       # Content parity, link, asset & heading validator
└── check-build.mjs                # Output HTML & asset integrity checker
```

## Local development & build

```bash
# Install dependencies
npm --prefix docs install

# Validate 55 Markdown articles, headings, links, and local assets
python3 docs/check.py

# Run search unit tests
node --test docs/src/search.test.js

# Build portable relative-path static site (works on any host or subpath)
npm --prefix docs run build

# Build with canonical URLs, hreflang alternates, and sitemap.xml
DOCS_SITE_URL="https://mateaix.github.io/matedive/" npm --prefix docs run build

# Preview locally on http://127.0.0.1:4173
npm --prefix docs run preview -- --host 127.0.0.1 --port 4173
```

## Adding a new release

Drop one Markdown file per language at `docs/content/{en,zh-CN,ja,es,ko}/changelog/v<major>.<minor>.<patch>.md`, add a row in each `changelog/index.md`, and rebuild. Release pages are discovered automatically in reverse-semver order (`compareSemverDesc`) — no JS code edits required.

## Deployment

The build outputs a self-contained static bundle in `docs/dist/`:

- **GitHub Pages**: Workflow [`.github/workflows/docs.yml`](../.github/workflows/docs.yml) validates and builds on every push touching `docs/**` and uploads `docs/dist` as an artifact. Trigger it manually (`workflow_dispatch`) to deploy via `actions/deploy-pages@v4` once GitHub Pages is enabled in repository settings.
- **Cloudflare Pages**: Set root directory to `docs`, build command to `npm run build`, output directory to `dist` (optionally set `DOCS_SITE_URL`).
- **Vercel / Netlify**: Set root directory to `docs`, build command to `npm run build`, publish directory to `dist`.
- **Nginx / Caddy / static bucket**: Upload `docs/dist/` as-is; all links and assets use portable relative paths when `DOCS_SITE_URL` is omitted.

---

# MateDive 在线文档站

独立、静态、5 语言（`en`、`zh-CN`、`ja`、`es`、`ko`）的 MateDive 在线文档站。
基于 **Vite 8 + React 19 + `react-markdown` + `remark-gfm` + `lucide-react`** 构建，预渲染生成 **56 个静态 HTML 页面**（`dist/index.html` + `dist/<lang>-<topic>.html`，含按版本拆分的 `changelog-v*.html` 页面），无需任何后端服务。

仓库原有的工程文档目录（`docs/architecture/`、`docs/harness/`、`docs/release/`、`docs/releases/`、`docs/development/`）均保持原路径不变。

## 本地开发与构建

```bash
# 安装依赖
npm --prefix docs install

# 校验 55 篇 Markdown 文档的标题结构、相对链接与本地资源
python3 docs/check.py

# 运行搜索单元测试
node --test docs/src/search.test.js

# 构建可移植的相对路径静态站点（支持任意域名与子路径）
npm --prefix docs run build

# 生成带 canonical、hreflang 与 sitemap.xml 的生产构建
DOCS_SITE_URL="https://mateaix.github.io/matedive/" npm --prefix docs run build

# 本地预览（http://127.0.0.1:4173）
npm --prefix docs run preview -- --host 127.0.0.1 --port 4173
```

## 新增版本日志

发布新版本时，在 `docs/content/{en,zh-CN,ja,es,ko}/changelog/` 下新增 `v<major>.<minor>.<patch>.md`，并在各语言 `changelog/index.md` 增加一行索引即可；构建时按语义化版本倒序自动发现，无需修改 JS 代码。

## 在线部署

构建产物为自包含静态目录 `docs/dist/`：

- **GitHub Pages**：[`.github/workflows/docs.yml`](../.github/workflows/docs.yml) 会在 `docs/**` 变更时自动执行校验、构建并上传产物；在仓库设置开启 GitHub Pages 后，可通过手动触发（`workflow_dispatch`）使用 `actions/deploy-pages@v4` 发布。
- **Cloudflare Pages**：根目录设为 `docs`，构建命令 `npm run build`，输出目录 `dist`（可选配置 `DOCS_SITE_URL`）。
- **Vercel / Netlify**：根目录设为 `docs`，构建命令 `npm run build`，发布目录 `dist`。
- **Nginx / Caddy / 对象存储**：直接托管 `docs/dist/`；未设置 `DOCS_SITE_URL` 时所有链接与资源均使用可移植相对路径。
