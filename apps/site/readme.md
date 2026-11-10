# Coda Bot 官网

`https://codabot.app` 的静态官网。没有运行时依赖，用 Bun 打包，部署为只含静态资源的 Cloudflare Worker。视觉依据是 [设计规范](../../docs/designSystem.md) §11.9。

```sh
bun run dev        # 构建后用 wrangler 在 http://127.0.0.1:5191 预览，响应头与线上一致
bun run build      # 输出到 dist/
bun run deploy     # 构建并部署到 codabot.app
bun run typecheck  # 需要先在仓库根目录 bun install
```

## 结构

| 位置 | 内容 |
| --- | --- |
| `src/index.html`、`src/404.html` | 页面。所有文案都在这里和 `src/scripts/scenarios.ts` |
| `src/styles/` | `tokens.css` 是设计 token 的副本，其余按页面分区 |
| `src/scripts/` | `chat.ts` Coda 对话演示，`canvas.ts` Work 画布，`main.ts` 字符潮汐、进入动效与模式跳转 |
| `src/vendor/glyphTide.js` | 字符潮汐，复制自 `apps/desktop/web/src/pages/hello/` |
| `src/images/` | 头像与画布示例图。默认 Coda 头像 `avatars/codaAvatar.svg` 复制自 `apps/desktop/web/src/assets/codaAvatar.svg`，眼睛位置取 `components/bot/avatarFaces.ts`，产品换头像时一并同步。示例图是 AI 生成的示意，不是产品产物 |
| `public/` | 原样复制到站点根目录：`_headers`、`robots.txt`、`sitemap.xml`、`ogImage.png`、`thirdPartyNotices.txt` |

`www.codabot.app` 与根域名提供相同内容，页面声明根域名为 canonical。

## 改内容时

- 产品能力以 `docs/botMode.md` 与 `README.md` 为准，只写已实现的。平台状态不得写得比 README 更乐观（开发规范：不把未验证的平台写成已通过）。
- 安装包公开后，把 `src/index.html` 下载区里对应行的“即将开放”换成下载按钮，并同步改写该行的验收说明。
- 工具行与授权卡的文案对齐 `botToolLabels.ts` 和 `utils/bot/review.ts`，产品改了这边跟着改。
- 改 token 时按规范 §15.4 同步 `src/styles/tokens.css`。
