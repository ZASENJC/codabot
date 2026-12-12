# Coda Bot 官网

`https://codabot.app` 的官网。页面是静态资源（Bun 打包，没有运行时依赖），部署为 Cloudflare Worker：Worker 处理首页语言分流与下载相关的两个路径，其余请求直接由 Assets 返回。视觉依据是 [设计规范](../../docs/designSystem.md) §11.9。

网页入口暂未开放。中英文页面区分 Coda Cloud 的云端单会话和接力访问在线电脑的本机工程。

```sh
bun run dev        # 构建后用 wrangler 在 http://127.0.0.1:5191 预览，响应头与线上一致；R2 直接读线上桶（需要 wrangler 登录）
bun run build      # 输出到 dist/
bun run deploy     # 构建并部署到 codabot.app
bun run typecheck  # 需要先在仓库根目录 bun install
```

## 结构

| 位置 | 内容 |
| --- | --- |
| `src/index.html`、`src/en/index.html`、`src/404.html`、`src/en/404.html` | 中英文页面。所有文案都在这里和 `src/scripts/scenarios.ts`、`chat.ts`、`downloads.ts` |
| `src/worker.ts` | 根路径语言分流（Cookie `codaLang` 优先，其次按 `Accept-Language` 将非中文访客 302 到 `/en/`，爬虫保持 `200` 中文页）与下载接口：`GET /api/latest` 返回各平台最新安装包，`GET /download/<平台>` 302 到 `dl.codabot.app` 上的最新安装包 |
| `src/styles/` | `main.css` 引入 `@coda/tokens`；`tokens.css` 仅保留官网专用展示 token，其余按页面分区 |
| `src/scripts/` | `locale.ts` 语言识别与切换记忆，`downloads.ts` 填入版本并把访客的设备排在第一位，`chat.ts` Coda 对话演示，`canvas.ts` Work 画布，`main.ts` 复制按钮与页面脚本初始化，`motion.ts` 读取动效 token 与减弱动效判断，`notFound.ts` 404 页语言适配 |
| `src/logoMark.svg`、`favicon.svg`、`appleTouchIcon.png` | 品牌标志，复制自 `brand/logo/`（首屏直接展示 `logoMark.svg`，要求白色剖影 + 黑色线条）。品牌换图时一并替换 |
| `src/images/avatars/` | Coda 形象头像，复制自 `apps/desktop/web/src/assets/codaAvatar.svg` 与 `assets/avatars/`；眼睛位置写在 `index.html` 里，取自 `components/bot/avatarFaces.ts`。产品换头像时一并同步 |
| `src/images/qqGroupQr.svg` | QQ 交流群二维码，内容是加群链接 `https://qm.qq.com/q/mMk1tXZAcw`（从产品里的 `qqCommunity.png` 解码后重新生成，不带旧品牌）。群号 1131025199 |
| `src/images/sample*.webp` | 画布示例图，AI 生成的示意，不是产品产物 |
| `public/` | 原样复制到站点根目录：`_headers`、`robots.txt`、`sitemap.xml`、`favicon.ico` 与 `ogImage.png`（复制自 `brand/logo/web/`）、`thirdPartyNotices.txt` |

`www.codabot.app` 与根域名提供相同内容，页面声明根域名为 canonical。

## 下载链路

页面不写死版本号。Worker 绑定桌面更新主源 R2 桶 `coda-updates`（只读），每次请求现读：

- **Mac、Windows、Linux**：优先读 `desktop/stable-<平台>-<架构>-tauri-update.json` 的版本（尚未发布 Tauri 版的平台回退读旧清单 `desktop/stable-<平台>-<架构>-update.json`），再按 `apps/desktop/shell/scripts/releaseShared.ts` 的安装包命名拼出文件名。
- **Linux 格式**：`/download/linuxX64` 保持默认 DEB；`?format=rpm`、`?format=flatpak` 指向同版本对应格式，只接受 `deb`、`rpm`、`flatpak`。`/api/latest` 的 `platforms.linuxX64.formats` 只列桶中实际存在的格式，下载区按此显示额外按钮；旧版本只有 DEB 时不会显示 RPM/Flatpak 下载按钮。
- **Android**：没有更新清单，列出 `desktop/coda-*-android-arm64.apk` 取最高版本（排序与发布脚本一致：dev < alpha < beta < rc < 正式版）。
- 安装包必须真的在桶里才给出；某平台没有时接口不含该平台，页面显示“暂未发布”并藏起按钮。
- 页面拿不到 `/api/latest` 时，按钮仍指向 `/download/<平台>`，由 Worker 当场重定向。

`publishRelease.ts` 发布后官网自动指向新版本（`/api/latest` 经 Workers Cache API 与 `Cache-Control` 边缘缓存 60 秒并支持 `stale-while-revalidate=300`），不需要重新部署官网。Worker 配置显式启用 Observability（Logs + Traces）、`limits.cpu_ms: 10000` 并关闭 `workers_dev` 与 `preview_urls`。改变安装包命名或新增平台时，同步 `src/worker.ts` 的平台表。

## 改内容时

- 页面面向不懂技术的用户：用“积木”“工作区”这类日常说法，不写 MCP、底层协议和内部模块名。
- 产品能力以 `docs/botMode.md` 与 `README.md` 为准，只写已实现的。平台状态不得写得比 README 更乐观，系统版本要求只写验证过的。
- 下载区“第一次打开”的说明对应内测版现状：macOS 包为 ad-hoc 签名、未公证，Windows 安装包没有数字签名。做了 Developer ID 签名公证或 Windows 签名后，删掉对应说明和常见问题里的那一条。
- 工具行与授权卡的文案对齐 `botToolLabels.ts` 和 `packages/bot` 的 `reviewToolCall`，产品改了这边跟着改。
- 改 token 时按规范 §15.1 / §15.5 修改 `@coda/tokens`，官网专有 token 改 `src/styles/tokens.css`。
