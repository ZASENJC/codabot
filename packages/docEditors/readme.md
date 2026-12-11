# `@coda/doc-editors`（`packages/docEditors`）

Coda 通用原生文档引擎的共享前端包（详见 [`docs/codaDocsDesign.md`](../../docs/codaDocsDesign.md) §5 与 [`docs/codaDocsCoreDesign.md`](../../docs/codaDocsCoreDesign.md) §7）。

## 公开子入口

| 子入口 | 职责 | 承载方 |
| --- | --- | --- |
| `@coda/doc-editors` | 公开类型、`DocTransport`（唯一实现 `createHttpDocTransport`）、`DocHost` 注入（`installDocHost` / `useDocHost`）与按需动态 `import()` 加载函数 | 桌面宿主自带（线上 Web `--mode web` 严格不打包） |
| `@coda/doc-editors/core` | Pointer Events 视口手势与虚拟页窗口（`viewportGesture.ts`）、IME 组合态键盘守卫（`imeGuard.ts`）、按字节预算 LRU 淘汰的 `ImageBitmap` 缓存（`tileCache.ts`）、通用响应式文档外壳（`docShell.vue`）与 D0c 文档属性面板（`docPropsPanel.vue`） | 同上 |
| `@coda/doc-editors/viewer` | 只读文档查看器（Bot 聊天、协作空间附件与 Science 阅读器共用；D0c 暴露 `docShell` / `docPropsPanel`，D1 起逐格式补齐） | 桌面宿主按需懒加载 |
| `@coda/doc-editors/word` / `excel` / `pdf` / `ppt` | 四类文档编辑器子入口（D2–D5 落地，随 Work 模块包按需下发） | Work 模块包（经 `moduleBundleInstalled.ts` 全局桥共享宿主基础包，不重复打包） |

## 依赖与边界约束

- **对等依赖**：`vue`、`@coda/i18n`、`@coda/tokens`、`@tabler/icons-vue`；TipTap 仅经 `DocHost.loadTiptap()` 取得，不依赖 `@coda/workbench` 的全局 `codaTiptapHost`。
- **禁止反向导入**：严禁导入 `apps/*` 以及 `@coda/workbench`、`@coda/science`、`@coda/harness` 内部源码。
- **线上 Web 隔离**：`apps/desktop/web/vite.config.ts` 在 `--mode web` 构建下将 `@/lib/docEditorsSource` 替换为 `docEditorsUnavailable.ts`，绝不把本包打入线上 Web 产物。
- **输入法与视觉规范**：组合输入期间方向键、Tab、回车与 Esc 不触发跳格或提交；样式全部使用 `@coda/tokens` 提供的 `--ui*` 语义变量。

## 常用命令

```sh
bun run --cwd packages/docEditors typecheck
```
