# 模型图标组件与匹配工具（`@coda/model-icons`）

`@coda/model-icons` 根据模型 ID 匹配模型家族或厂商 SVG 图标，提供图标查找函数与带深色模式适配及未知模型占位符的 Vue 组件。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/model-icons` | `src/index.ts` | 导出 `modelIcon` Vue 组件与 `getModelIcon` 查找函数 |
| `src/modelAliases.json` | [模型家族别名](./src/modelAliases.json) | Vue 与 [iOS](../../apps/ios/app/modelIcon.swift) 共用的展示名称映射。Xcode 将同一文件加入资源，常用品牌的矢量图标来自本包依赖，见[许可](../../apps/ios/app/modelIconLicense.txt)。 |

### 内部模块

- `src/getModelIcon.ts`：通过 `import.meta.glob` 加载 `@lobehub/icons-static-svg` 图标资源与内置 `src/quanyin.svg`（`quanyin` 品牌图标，供音乐模型统一展示）。匹配时先用 `@coda/contracts/customModel` 的 `displayModelId` 提取上游模型名称，按 `/` 分段从末段向前匹配品牌名及[共用别名表](./src/modelAliases.json)（如 `gpt` / `o1` 对应 `openai`、`seedance` / `seedream` 对应 `bytedance`、`veo` / `imagen` / `lyria` 对应 `google` 等），返回 `{ src, monochrome }`。
- `src/modelIcon.vue`：接收 `model`（字符串）与可选 `size`（默认 `16`）。匹配到图标时渲染 `<img>`（单色图标在 `.dark` 容器下自动反色）；未匹配时渲染带无障碍标签的圆形 `?` 占位符。

## 职责与边界

- **内部依赖**：`@coda/contracts`（及 `@lobehub/icons-static-svg`；`vue` 为 `peerDependencies`）。
- **使用方**：`apps/desktop/web`（模型选择弹层等，并经 `moduleBundleInstalled.ts` 注入给模块包）、`@coda/node-shared`（`src/components/modelSelect.vue`）；模块包与节点包构建时把它外部化为宿主注入的全局：`@coda/workbench` 与 `@coda/harness` 用 `codaWorkbenchHost.modelIcons`，`@coda/science` 用 `codaScienceHost.modelIcons`，`@coda/news` 用 `codaNewsHost.modelIcons`，画布节点用 `codaNodeHost.modelIcons`（`packages/nodeScaffold/index.ts`）。
- **明确不做**：
  - 仅用于前端界面展示品牌图标，不校验模型权限或可用性，也不根据模型名称推断协议类型或模型能力（模型能力由目录契约显式声明）。

## 常用命令

`packages/modelIcons/package.json` 未定义独立 `scripts`，随引用方的构建与类型检查一并校验。

## 相关文档

- [AGENTS.md · 命名与代码风格](../../AGENTS.md#命名与代码风格)
- [视频与音频固定通用端口及独立兼容层规范](../../docs/mediaCompatibilityLayer.md)
