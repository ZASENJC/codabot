# 节点跨插件共享组件与组合式工具（`@coda/node-shared`）

`@coda/node-shared` 存放跨工作台节点插件（及轻量工作台音乐页）复用的 Vue 组件、模型分组工具与节点交互组合式函数，统一按公开子路径导入。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/node-shared/promptInput` | `src/components/promptInput.vue` | 基于 `x-sender` 的提示词输入框，支持 `{{ref N}}` 引用标签、放大弹窗编辑、参考图预览及自定义标签净化 |
| `@coda/node-shared/xSenderComposition` | `src/xSenderComposition.ts` | `guardXSenderComposition(instance)`：桌面端输入法组字开始前，按库的删除逻辑清掉选区并把光标移出空节点占位符，避免选中后组字报错丢字与组字光标错位；`x-sender` 编辑器统一接入（含宿主 Coda 对话输入框） |
| `@coda/node-shared/referenceItem` | `src/components/referenceItem.vue` | 节点输入参考列表（内部组合 `src/components/referenceCard.vue`），支持拖拽与 `Alt+方向键` 排序、预览、视频时长回传与移除连线 |
| `@coda/node-shared/mediaHistory` | `src/components/mediaHistory.vue` | 图片与视频节点的历史生成结果分页浏览、预览与切换当前输出弹窗 |
| `@coda/node-shared/mediaPrice` | `src/components/mediaPrice.vue` | 防抖调用 `useNodeAi().getMediaPrice` 查询并展示当前模型与参数组合的预估价格提示 |
| `@coda/node-shared/modelSelect` | `src/components/modelSelect.vue` | 按分组展示的模型下拉选择器，集成 `@coda/model-icons` 并在悬停时显示模型能力标签、规格与定价详情 |
| `@coda/node-shared/showNodeError` | `src/showNodeError.ts` | 使用 `ElNotification` 渲染 `src/components/nodeError.vue` 错误通知，自动忽略 `AbortError` |
| `@coda/node-shared/useNodeReferences` | `src/useNodeReferences.ts` | 监听节点输入句柄事件，维护参考顺序、`{{ref N}}` 提及项、预览图、视频时长与连线删除 |
| `@coda/node-shared/useNodeGeneration` | `src/useNodeGeneration.ts` | 管理节点生成状态（`idle` / `running` / `succeeded` / `failed`），并向 `nodeTools` 注册 `getGenerationStatus` 与 `cancelGeneration` |
| `@coda/node-shared/usePendingMediaTask` | `src/usePendingMediaTask.ts` | 在节点 `data.pendingTask` 中保存进行中的媒体请求标识，支持重开节点后只查恢复及显式停止取消 |
| `@coda/node-shared/useAudioTranscription` | `src/useAudioTranscription.ts` | 调用 `useNodeAsr().transcribe` 识别音频文本，并在画布右侧自动创建 `remote-textNode` 文本节点 |
| `@coda/node-shared/groupNodeModels` | `src/groupNodeModels.ts` | 提供 `groupNodeModels`、`resolveModelCategoryLabel`、`buildModelTooltipDetail` 并重导出 `readNodeModelId` |
| `@coda/node-shared/musicAudioWorkbench` | `src/components/musicAudioWorkbench.vue` | 基于 `@coda/music-audio` 的音频工作台，支持波形选区裁剪/分割、淡化、增益、拼接、格式转换、变速变调与频谱分析 |
| `@coda/node-shared/musicAudioEditor` | `src/components/musicAudioEditor.vue` | `musicAudioWorkbench` 的音频编辑（`tool="editor"`）封装组件 |
| `@coda/node-shared/musicAudioConverter` | `src/components/musicAudioConverter.vue` | `musicAudioWorkbench` 的格式转换（`tool="converter"`）封装组件 |
| `@coda/node-shared/musicAudioTransform` | `src/components/musicAudioTransform.vue` | `musicAudioWorkbench` 的变速变调（`tool="transform"`）封装组件 |
| `@coda/node-shared/musicAudioSpectrum` | `src/components/musicAudioSpectrum.vue` | `musicAudioWorkbench` 的频谱分析（`tool="spectrum"`）封装组件 |
| `@coda/node-shared/musicSifengPanel` | `src/components/musicSifengPanel.vue` | 音乐创作“司凤化”面板，提供曲风预设、同音/拼音替换、整理歌词与影响度调节 |
| `@coda/node-shared/musicSources` | `src/components/musicSources.vue` | 音乐参考来源组件，支持上传音频、选择本人作品及解析提取 B 站视频音频 |
| `@coda/node-shared/neteaseDialog` | `src/components/neteaseDialog.vue` | 网易云音乐搜索、歌词预览与导入对话框 |

## 职责与边界

- **内部依赖**：`@coda/model-icons`、`@coda/music`、`@coda/music-audio`（开发依赖含 `@coda/nodes-scaffold`；`vue`、`@vue-flow/core`、`element-plus` 为 `peerDependencies`）。
- **使用方**：`packages/nodes/*` 下的全部工作台节点插件；宿主 `apps/desktop/web` 复用 `qrCode` 与 `xSenderComposition`。
- **明确不做**：
  - 不存放单一插件专属的组件、提示词、预设或业务逻辑（留在所属插件目录内）。
  - 不承担通用节点宿主接口与插件打包构建配置（由 `@coda/nodes-scaffold` 负责）。
  - 不提供根路径导出，使用方必须按公开子路径导入。

## 常用命令

```bash
bun --cwd packages/nodeShared run typecheck
```

## 相关文档

- [AGENTS.md · 模块边界](../../AGENTS.md#模块边界)
- [双端模块边界 · 当前共享边界](../../docs/moduleBoundaries.md#当前共享边界)
- [节点脚手架说明](../nodeScaffold/readme.md)
