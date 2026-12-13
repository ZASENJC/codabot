# Coda 设计 Token（`@coda/tokens`）

`@coda/tokens` 是全产品家族前端（`apps/desktop/web`、`apps/site` 与各模块包）的唯一语义 Token 真值包，零运行时依赖，规范依据见 [`docs/designSystem.md`](../../docs/designSystem.md)。

## 公开入口

| 入口 | 源文件 | 用途 |
| --- | --- | --- |
| `@coda/tokens` | `src/index.ts` | 纯 TypeScript 设计常量与推导函数（节点色索引、Science 圆桌席位色索引、z-index、动效时长、五档弹簧与效果弹簧曲线、辉光时长、Coda Blue 色值 `uiBrandHex`） |
| `@coda/tokens/pixelStatus` | `src/pixelStatus.ts` | Bot 等待动画的共用帧、色阶和减弱动效静态相位。Vue 直接使用，iOS 随契约生成像素帧 |
| `@coda/tokens/tokens.css` | `src/tokens.css` | 浅色（冷中性 `#F4F6F8`）与深色（石墨 `#0D0E11`，`:root.dark` / `:root[data-theme="dark"]`）完整 `--ui*` 语义 Token（含 `--uiBgSplitPlate` 与 10-bit / 广色域 OKLCH 264° 浮点底板增强层、Coda Blue、墨色强调 `--uiAccent`、反色面、辉光 `--uiGlow*`、状态层 `--uiState*`）、`.uiPaperSurface`、多语言字体栈、五档空间弹簧 + 效果弹簧与 `prefers-reduced-motion` |
| `@coda/tokens/autoDark.css` | `src/autoDark.css` | 供 `apps/site` 引入的系统深色偏好跟随层（`@media (prefers-color-scheme: dark)`，含同步 10-bit / 广色域 OKLCH 264° 浮点底板层）；桌面端由 JS 精确控制 `html.dark`，不引入此入口 |

## 使用边界

- 模块包（`@coda/workbench`、`@coda/harness`、`@coda/science`、`@coda/news`）直接消费宿主注入的 `--ui*` CSS 变量，**不在模块 CSS 中重复导入 `tokens.css`**，避免覆写宿主 `html.macGlass` 材质层叠顺序。
- 业务组件只引用 `--ui*` 语义变量，原始色值只存在于本包。
- v2.0 兼容别名已删除（[`docs/designSystem.md`](../../docs/designSystem.md) §2.3、§7.1），不得再引用：阴影用 `--uiShadowFloat` / `--uiShadowModal`，品牌底板用 `--uiBrandContainer`，悬停叠状态层（§12）。

## 常用命令

```sh
bun run --cwd packages/tokens typecheck
```
