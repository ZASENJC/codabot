# 节点脚手架

`@coda/nodes-scaffold` 提供共享 Vite 配置、节点骨架与宿主接口。节点插件在 `plugins/nodes/*` 中各自维护依赖、Vue 子组件和构建入口；跨插件共享源码在独立包 `packages/nodeShared`（`@coda/node-shared`），不单独构建节点。清单字段、文件头与安装错误码的唯一规范见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 第 4–6 章。

```text
plugins/nodeScaffold/
  index.ts                 共享构建配置 createNodeConfig（仅供 vite.config.ts 导入）
  src/runtime.ts           浏览器组件、组合式函数、类型和工具的统一入口
  src/useNode.ts           当前节点状态、端口、输出、事件和文件能力
  src/nodeSkeleton.vue     通过 `@coda/canvas` 接入共用卡片、端口与浮层。脚手架负责插件事件、工作区文件、文档挂载和节点菜单
  src/nodeSpinner.vue      节点加载图标，复用 @coda/ui/spinnerIcon 并保留 nodeSpinner 类名
  src/values.ts            固定输出结构与类型校验
  src/nodeInputs.ts        按目标节点、输入端口读取上游值
  src/nodeEvent.ts         节点输入、输出、删除、保存、复制与连接校验事件
  src/workspaceFiles.ts    宿主文件能力与节点文件上传
  src/connection.ts        端口类型与连接校验
  src/nodeTools.ts         Agent 节点函数注册
  src/nodeAi.ts、nodeFfmpeg.ts、nodeAsr.ts  模型调用、FFmpeg 与音频转文本
  src/mediaDrag.ts         页面内媒体文件拖放
  src/nodeDocument.ts      节点在文档页展示时的宿主上下文
plugins/nodes/imageNode/
  package.json、vite.config.ts、tsconfig.json
  src/index.vue            当前节点唯一入口（src/components/ 等子模块正常 import）
build/nodes/imageNode.umd.js   单个节点的元数据、组件、依赖和样式
data/nodes/imageNode.umd.js    脚手架的开发同步副本
```

运行时能力一律从 `@coda/nodes-scaffold/runtime` 导入；根入口只供 Vite 配置使用，不要在浏览器组件中引用。脚手架只放通用节点能力；插件专属组件、提示词、预设与业务逻辑放在所属插件，跨插件共享的放 `packages/nodeShared`。

运行时从 `@coda/media/types` 导出 `compareVideoResolutions`，用于视频规格排序。

`nodeAi.musicRequest` 提取 B 站来源时传递当前页面的工程租约，接入[宿主音乐服务](../../crates/codaRuntime/src/routes/music/service.rs)。

## 共享依赖与插件侧复用

**Markdown 编辑依赖**：Tiptap（`@tiptap/core`、`vue-3`、`starter-kit`、`markdown`、`pm/model|state|view` 及 find-and-replace、highlight、image、list、subscript、superscript、table、text-align 扩展）、`marked` 与 `dompurify` 经 external 复用宿主 `window.codaTiptapHost`，清单以 `index.ts` 的 `tiptapGlobals` 为准。子包按与宿主兼容的版本声明 peerDependencies（当前 Tiptap `3.31.3`、`marked` `18.0.13`、`dompurify` `3.4.17`），编辑器、工具栏与生命周期在自己包内实现。Tiptap 一律具名导入（`{ StarterKit }`、`{ Image }` 等）——Vite 8 UMD 的默认导入会拿到整个外部模块对象；DOMPurify 仍用默认导入。宿主只在 UMD 引用 `codaTiptapHost` 时才动态加载这批依赖，使用它们的产物需要配套宿主版本。

**插件侧复用**：提示词输入、参考列表、生成历史、价格、模型选择、生成状态与错误提示从 `@coda/node-shared/<子路径>` 导入（子路径见其 `package.json` 的 `exports`，如 `promptInput`、`referenceItem`、`useNodeReferences`、`useNodeGeneration`）；图片编辑、宫格切分、局部重绘与打光从 `@coda/node-image` 子路径导入，视频播放器从 `@coda/node-video/videoPlayer` 导入。共享源码随使用方节点打包，Vue、VueFlow 与 Element Plus 仍复用宿主实例。

## 节点骨架

节点入口用 `<nodeSkeleton v-bind="nodeProps">` 包裹内容，并保留 `defineOptions({ inheritAttrs: false })`，避免 VueFlow 的顶层属性覆盖骨架参数。

```vue
<template>
  <nodeSkeleton v-bind="nodeProps">
    <el-input v-model="outputs.text.value" type="textarea" class="nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop />
  </nodeSkeleton>
</template>

<script setup lang="ts">
import { ElInput } from "element-plus";
import { nodeSkeleton, useNode, type NodeHandle } from "@coda/nodes-scaffold/runtime";

defineOptions({
  inheritAttrs: false,
  handles: [{ id: "text", type: "source", dataType: "STRING", label: "文本输出" }] satisfies NodeHandle[],
});
const { nodeProps, outputs } = useNode({
  label: "文本",
  outputs: { text: { dataType: "STRING", value: "" } },
});
</script>
```

- **标题与图标**：标题栏显示 `#N`、16px 图标与标题（默认“未命名节点”），随工作台改名更新。图标在 `defineOptions({ icon })` 声明，节点列表复用同一组件；单个实例可用 `useNode({ icon })` 或骨架 `:icon` 覆盖，不写入 `data`。
- **端口**：`defineOptions({ handles })` 声明默认端口，UMD 直接暴露该数组，供工作台建节点前过滤可连接类型。每项含节点内唯一稳定的 `id`、`type`（`target` 左侧输入 / `source` 右侧输出）、`dataType` 与可选 `label`；同侧多个端口均匀排列，Card 随数量增高。`useNode()` 把定义复制到独立的 `handles` ref（也可用 `useNode({ handles })` 覆盖，不从 `data.handles` 读取默认值）；改 `handles.value` 即可调整端口，删除或改 ID / 方向会清理失效连线。端口为 10px 圆点，未连接空心、连接后填实，交互区向外扩 12px。
- **`useNode(options?)`** 接受 `label`、`icon`、`handles`、`outputs`，返回 `id`、`node`、`config`、`previewReady`、`cardScale`、`nodeProps`、`handles`、`outputs`、`nodeEvent`、`nodeTools`、`files`、`ai`、`ffmpeg`、`asr`、`updateNodeInternals`、`fitMediaWidth`（按媒体宽高比计算或改写卡片宽度）。`outputs` 按默认值推导类型，只恢复仍存在的 source 端口且类型匹配的已保存输出。`files` 的 `uploadFile`、`removeNodeFiles` 与 `updateNodeInternals()` 已绑定当前节点。选中状态直接用 `node.selected`。
- **延迟挂载**：节点首次靠近视口才挂载默认槽位（`previewReady`），之后保留状态；框选或拖动时上下浮层不挂载。工具注册、输出与生成任务应放在节点自身 `setup`，不依赖预览子组件；需立即挂载时在骨架上设 `:previewReady="true"`。
- **尺寸**：非只读节点可拖边框与四角调整尺寸，按 `snapGrid`（16px）对齐。宿主新建的卡片经 `newCard()` 写入 `cardScale: 1.25`（复制粘贴沿用来源值，无该字段按 1 倍），骨架据此设置 `--nodeCardScale` 并放大默认宽 224px、最小高度与 `--nodeMediaMaxHeight`（240px）。节点自有尺寸常量需同乘倍率：JS 用 `cardScale`，CSS 写 `calc(144px * var(--nodeCardScale, 1))`；手动调整过的卡片以 `style` 宽高为准。
- **交互**：双击节点触发 `@fullscreen`（与工具栏全屏按钮同条件）；Ctrl+左键单击放大居中该节点。

### 上下悬浮插槽

骨架的 `top`、`bottom` 具名插槽经 `v-model:topVisible`、`v-model:bottomVisible` 控制显隐（默认隐藏），水平居中、距节点 12px，不占布局空间。未提供 `top` 时默认显示“下载、全屏”工具栏（`downloadUrl`、`downloadName` 控制下载，额外按钮放 `topActions` 插槽，建议 `topWidth="max-content"`）；未提供 `bottom` 时不渲染。`topWidth`、`bottomWidth` 默认 `"20vw"`，数字按 px。浮层内编辑不会拖动工作台或弹出右键菜单。

### 数据类型与连接校验

`dataType` 仿照 [ComfyUI 类型](https://docs.comfy.org/custom-nodes/backend/datatypes)，使用区分大小写的大写字符串（`STRING`、`INT`、`FLOAT`、`BOOLEAN`、`IMAGE`、`MASK`、`LATENT`、`AUDIO`、`VIDEO`、`MODEL`、`CLIP`、`VAE`、`CONDITIONING` 或自定义）；`*` 为通配，`["INT", "FLOAT"]` 表示多类型，兼容旧逗号字符串。两端类型有交集即可连接，这只是兼容性声明，不转换数据。

只允许 `source` 连 `target`。公共校验先查方向、端口存在与类型兼容，通过后才调用 **target 节点**经 `nodeEvent.on("canConnect", (connection, context) => boolean)` 注册的附加回调（VueFlow `ValidConnectionFunc` 签名，无论从哪端拖线字段都按实际方向提供，source 不参与）。回调须同步、无副作用、严格返回 `true`，抛错或其他返回值即拒绝；不能绕过类型限制。

```ts
nodeEvent.on("canConnect", (connection, { edges }) =>
  edges.filter(edge => edge.target === connection.target && edge.targetHandle === connection.targetHandle).length < 2);
```

`NodeData`、`NodeHandle`、`NodeDataType`、`isTypeCompatible`、`validateConnection` 从 runtime 导出；手动 `addEdges` 时须自行调用校验。

## 输出值与读取工具

`outputs` 的 key 是 source handle ID，值固定为 `{ dataType, value }`，随 `nodeProps` 传给骨架并保存到 `data.outputs`。媒体使用工作区文件引用，不是张量；输出必须用具体类型（不能写 `*` 或数组）。

| dataType | value |
| --- | --- |
| STRING / INT / FLOAT / BOOLEAN | string / 安全整数 / 有限 number / boolean |
| IMAGE / MASK、VIDEO、AUDIO | `{ url: string, mimeType: "image/…" / "video/…" / "audio/…" }` |

`LATENT`、`MODEL` 等暂无传值协议，新增时同步扩展 `NodeValueMap` 与 `isNodeOutput`。`url` 是工作区相对路径，不能直接放进 `<img src>`。

`useNodeInputs()` 提供 `getTargetSources(id, handleId)`（按连线顺序返回 `{ node, handle }`，不要求上游已有输出）与 `getTargetValues(id, handleId)`（返回 `{ source, sourceHandle, dataType, value }[]`）；同名纯函数版本接受 `nodes, edges` 参数。断开、端口缺失或类型不兼容的连接不返回；未输出的连接 `value` 为 `undefined`（发起生成前须检查），合法的 `0`、`false`、空字符串保留；上游输出不符合声明时抛错。放入 `computed` 即随连线与输出变化更新，不执行上游节点。

### 工作区文件

`useNode().files` 提供 `uploadFile(file)`（写入 `assets/<nodeId>/<随机名>.<扩展名>`，替换图片用新文件名以免影响复制节点的引用）、`removeNodeFiles()`、`getWorkspaceFiles()` 与 `useFileUrl(media, onError)`。

- `getWorkspaceFiles()` 返回宿主文件方法 `list`、`read`、`readText`、`readTextSnapshot`、`writeTextSnapshot`、`readJson`、`write`、`writeAudioResult`、`writeJson`、`rename`、`remove`、`mkdir` 与可选 `acquireUrl`；每次调用绑定当时的工作目录，多步操作复用同一返回值。普通写入限 100 MiB；`writeAudioResult` 独占写入音频结果（最多 128 MiB，服务端以文件签名与 FFprobe 校验，FFprobe 不可用时拒绝）。文件类型与大小校验由节点负责。
- 宿主经 Vue `provide("workspaceFiles", factory)` 提供能力；可选 `acquireUrl(path, mimeType)` 共享 Blob URL（`{ url: Promise<string>, release() }`，最后一个使用者释放后撤销，写入 / 改名 / 删除后失效）。
- `useFileUrl` 接收 `{ url, mimeType }` 的 ref / getter，返回可绑定 `src` 的 URL ref，首次靠近视口才读取，替换或卸载时释放，错误交给 `onError`。

### 节点事件

`nodeEvent.on(name, callback)`（或 `useNodeEvent(nodeId?)`）统一注册，返回取消函数，在 `setup` 中同步注册会随作用域自动清理：

- `input:<handleId>` / `output:<handleId>`：注册后立即回调当前值，此后随连线、端口与（含嵌套字段的）输出变化通知；无输入为 `[]`，无输出为 `undefined`。基于深度 `watch`，不要在回调里无条件修改正在监听的输出。
- `delete`：可异步，按注册顺序等待，全部成功才移除节点与连线，任一抛错则保留节点。删除按钮与右键菜单共用此入口；不要在组件卸载时清理文件（切换工作台或刷新也会卸载）。当前工作台以 `retainNodeFiles` 保留素材支持撤销，`removeNodeFiles()` 不物理删除；未启用保留的宿主才清理 `assets/<nodeId>/`。
- `save`：应等待节点文件写入完成，抛错阻止切换或刷新；强制刷新时传入 `"reload"`，未完成的生成或导出可据此拒绝卸载。
- `copy`：复制、创建副本或复制到剪贴板前调用，返回的对象合并进副本 `data`（如清除 `pendingTask`）。
- `canConnect`：见上文。`togglePlayback`：媒体节点响应工作台空格（只选中一个节点且轻按时触发，输入控件内保留原生空格）。

页面内拖放内存媒体文件用 `@coda/nodes-scaffold/mediaDrag`：`dragstart` 调 `startMediaDrag(event, file)`，宿主以 `readMediaDrag(event)` 取回并按普通文件导入（只保留最近一次）。

## 宿主能力

### AI 模型调用

`useNode().ai`（或 `useNodeAi()`）只使用当前账号、它关联的站点账号和本机自定义供应商可用的模型，请求不传供应商或用户 Key；组件卸载会中止请求，也可传 `signal`。

```ts
import { autoModels } from "@coda/nodes-scaffold/nodeAi";

const { ai } = useNode();
const [model] = autoModels(await ai.getModels());
if (!model) throw new Error("请先选择模型");
let text = "";
const result = await ai.generate({
  modelId: model.modelId,
  prompt: "写一段简短介绍",
  onEvent(event) { if (event.type === "text") text += event.delta; },
});
```

- `getModels(signal?)`：返回 `providerLabel`、`modelId`、`label`、`protocol` 与可选上下文 / 输出长度，不含密钥或地址。分组、显示名和已保存编号的对应关系用同一入口转出的 `groupModels`、`createModelNamer`、`resolveModelChoice`，不要直接比较编号。关联站点账号的模型也在列表里，由那个账号付费：没有用户指定时用 `autoModels` 排除它们；已选模型不支持某项操作、要另挑一个时用 `peerModels(modelId, models)`，选的是关联账号的就只在那个账号里挑。`getMediaModels` 同理。
- `generate(input)`：文本生成唯一入口，返回 `{ text, reasoning? }`。`input` 含 `modelId`、`prompt`，可选 `systemPrompt`、`references`、`directory`、`tools`、`onEvent`、`signal`。`onEvent` 接收 `text` / `reasoning` 增量与 `toolStart` / `toolEnd`。`references` 按顺序对应 `{{ref 1}}` 等编号，文本带原文、媒体带工作区相对路径与 MIME（媒体参考必须传工作区绝对路径 `directory`，视频走 Chat Completions `video_url`，是否接受由站点模型决定）。HTTP 错误、流内错误与断流都会抛错，不自动重试。
- **私有工具**：`tools: NodeAiTool[]`，每项 `{ name, description, parameters, execute(args, signal) }`（`parameters` 为 JSON Schema）。脚手架经 `NodeAiHost.run` 调用宿主（桌面为 `apps/desktop/ui/src/lib/workbenchAi.ts`），宿主按 schema 校验参数，失败时把工具错误返回模型。带工具的调用最多 40 轮、10 分钟超时；异步工具须响应 `signal`。需要原子提交时只改私有草稿、成功后再保存，脚手架不会回滚外部副作用。私有工具不进入 `nodeTools`。
- **媒体**：`getMediaModels`（图片模型可声明 `imageSizes`、`imageRatios`）、`getMediaPrice(input)`（返回 `{ price, tips }` 或 `null`）、`generateImage` / `generateVideo` / `generateAudio(input, signal?, requestId?)`（`input` 含工作区绝对路径 `directory`、`modelId`、`prompt`、相对目录 `outputDirectory` 及各类型参数，素材一律为工作区内 `{ path, mimeType }`；返回 `{ path, mimeType, mediaType }[]`，文件位于 `assets/generated/<assetId>.<ext>`）、`resumeMedia(mediaType, task)` 按原 `requestId` 继续查询、`cancelMedia(directory, requestId)`。
- **音乐**：`generateMusic(directory, request)` 使用调用方的 requestId；`musicStatus` 只读查询、`recoverMusic` 显式恢复原任务（之后须继续查询）、`stopMusic` 停止跟踪、`musicTrackingUnavailable` 把查询中断的任务标为待确认；提交结果未知时保留原 ID，不重新提交。连接、上传、作品与 B 站来源等经 `musicRequest(directory, action, input?)`。

`directory` 在生成前用 `files.getWorkspaceFiles().list()` 取得快照。生成失败或停止时保留上次输出；删除节点前取消请求。宿主接口 v4 起文本生成只经 `ai.generate()`，使用旧 `window.codaNodeHost.ai` 的第三方节点会显示重建提示，须改用上述入口并用新版脚手架重新构建。

### FFmpeg 与音频转文本

`await useNode().ffmpeg(signal?)`（或 `useNodeFfmpeg()`）取得绑定当前工作区的工厂，API 与 fluent-ffmpeg 链一致（多输入输出、复杂滤镜、截图、拼接、`clone()`、`preset(fn)`、`ffprobe` 与能力查询），类型为 `BrowserFfmpegFactory` / `BrowserFfmpegCommand`。链式调用经 `@coda/ffmpeg/browser` 序列化后由 `/api/ffmpeg/execute` 交给桌面 Rust 宿主（`crates/codaRuntime/src/routes/ffmpeg/`）执行，支持 `start`、`progress`、`stderr`、`codecData`、`filenames`、`end`、`error` 事件。输入输出均为工作区路径，不提供 `.pipe()`、Stream 或执行程序路径 setter。卸载、`signal` 或 `command.kill()` 会终止转换。显式输入输出路径受工作区与符号链接检查，但原始参数、滤镜与媒体清单中的间接 I/O **不是文件系统沙箱**，只供可信节点使用。缺少 FFmpeg 时复用设置中的下载提示。

```ts
const ffmpeg = await useNode().ffmpeg(signal);
await new Promise<void>((resolve, reject) => {
  ffmpeg("assets/first.mp4").input("assets/second.mp4")
    .complexFilter("[0:v][1:v]hstack=inputs=2[video]").outputOptions("-map [video]")
    .on("error", reject).on("end", () => resolve())
    .save(`assets/${id}/combined.mp4`);
});
```

`const { asr } = useNode()` 后调用 `await asr.transcribe("assets/audio.wav", { lang: "zh-CN", signal })` 返回识别全文（也可用 `useNodeAsr()`；`createBrowserAsr` 等麦克风 API 一并导出）。输入为工作区内非空且不超过 100 MB 的音频，`supported`、`title` 为响应式能力状态。宿主经 `nodeAsrHost` 提供系统或 Whisper 本机转写（单任务、20 分钟音频、10 分钟超时）；只有自动模式在本机不可用时才退到浏览器音轨识别，显式选择后不静默回退。设置保存经 `coda:audio-transcription-updated` 刷新能力缓存。

### Agent 节点函数

在同步 `setup` 中调用 `nodeTools.register`（自动绑定节点 ID，卸载时注销，返回注销函数）：

```ts
import { useNode, z } from "@coda/nodes-scaffold/runtime";

const { outputs, nodeTools } = useNode({ outputs: { text: { dataType: "STRING", value: "" } } });
nodeTools.register({
  name: "setText",
  description: "修改此节点的文本输出",
  parameters: z.strictObject({ text: z.string().min(1) }),
  execute({ text }) {
    outputs.value.text.value = text;
    return { text };
  },
});
```

`parameters` 用脚手架导出的 Zod 对象 schema，注册时转为 Draft 7 JSON Schema（不可转换的类型直接报错）；执行前调用原 schema 的 `parseAsync`，保留默认值、转换与异步 `refine`。回调可同步或异步，返回值须可 JSON 序列化（无返回值传 `null`），抛错作为工具错误返回；异步回调从第二个参数取 `{ signal }`，单次最多等待 120 秒。

函数名显示为 `node:setText`，同名函数靠 `nodeId` 区分。Agent 经内置 `canvas` 工具（`findCanvasNodes` / `getCanvasNodes` 查节点，`getNodeTools` 查完整 schema）后以 `nodeTools` 调用：`{ "nodeId": "…", "name": "node:setText", "args": { "text": "新内容" } }`。注册表在宿主 Vue Flow 实例内、不写入工作台 JSON；节点内容只能经已注册函数修改，不向 Agent 开放任意写 `data`。`canvas` 工具组的读写动作见 [`plugins/toolScaffold/readme.md`](../toolScaffold/readme.md)，参数与分页、64 KiB 响应等上限以 `packages/contracts/src/canvas.ts` 与 `modules/workbench/src/workspace/panels/canvas/canvasQueries.ts` 为准；结构变更（增删节点 / 连线等）在 Vue Flow 实例上执行并等待保存完成，删除会先触发节点 `delete` 回调，连接复用端口与 `canConnect` 校验。

### 节点插件配置

`createNodeConfig` 可声明 `configRules`（`@form-create/element-ui` 的 `Rule[]`，与工具、扩展同一格式，JSON 序列化、最多 100 项、不能含函数；`sensitive: true` 标记敏感字段，必填用 `validate`）。用户在设置的插件管理里编辑，缺必填项时配置按钮显示红点。配置按节点类型保存、同类型实例共用，不写入 `node.data`：

```ts
const { config } = useNode();
const apiKey = computed(() => String(config.value.apiKey ?? "")); // 执行时读取，保存后响应式更新
```

`config` 是只读 computed，宿主经 `provide("nodeConfig", (nodeType) => config)` 提供，未保存字段取规则 `value` 默认值，无宿主时为 `{}`。

## 构建和加载

```sh
bun install
bun run dev:plugins                               # 构建全部节点 / 扩展 / 团队并同步到 data/
bun run dev                                       # 另开终端启动宿主
bun run --cwd plugins/nodes/imageNode dev        # 只监听一个节点（build 为单次构建）
bun run build:nodes                               # 清空 build/nodes 后构建全部节点，不动 data/nodes
```

默认构建只输出 `build/nodes`；`NODE_ENV=dev`、`--watch` 或 `--mode development` 时另以“临时文件 + 替换”同步到 `data/nodes`。单包构建不清空公共产物目录。桌面开发窗口从 `build/nodes/` 同步到自己的数据根，目录选择见[资源装配](../readme.md#源码构建产物与数据目录)。

桌面 Rust 宿主（`crates/codaRuntime/src/routes/plugins/nodes.rs`）提供 `/api/nodes/get` 列表与 `/api/nodes/files?name=<节点名>` 脚本，Work 画布加载 `window.codaNodes[节点名]` 注册到 VueFlow。设置页可启用、禁用（`<节点名>.disabled` 标记，后端停止提供脚本）与卸载（只删 `data/nodes` 中的 UMD 与状态并写 `<节点名>.removed`）；当前工作台已有实例保留，刷新后只加载已启用包。启动时 `syncBundledNodes`（`crates/codaRuntime/src/plugins/installer.rs`）按 `data/nodes/bundled.json` 的哈希同步内置节点，已卸载的不会因重启或升级恢复。节点菜单默认把音频、图片、视频生成节点连续排列，用户自定义顺序保留。

## 新增节点

1. 参考 `plugins/nodes/imageNode` 新建目录（如 `plugins/nodes/exampleNode`），改 `package.json` 包名（`@coda/node-example`）与 `vite.config.ts` 节点名（小驼峰、唯一，显式指定以免 Windows 路径大小写影响导出名）。
2. 编写 `src/index.vue`。依赖分类：宿主提供的 `vue`、`@vue-flow/core`、`element-plus` 写 `peerDependencies`；随节点打包的库（如 `@tabler/icons-vue`）写 `dependencies`；`@coda/nodes-scaffold`、`@coda/node-shared` 等 workspace 包与 `vite`、`vue-tsc`、`typescript` 写 `devDependencies`。
3. 根目录 `bun install` 与 `bun run dev:plugins`，刷新工作台即可加载 `window.codaNodes.exampleNode`。

```json
{
  "name": "@coda/node-example",
  "version": "0.0.1",
  "license": "MIT",
  "private": true,
  "type": "module",
  "scripts": { "build": "vite build", "dev": "vite build --watch", "typecheck": "vue-tsc --noEmit" },
  "peerDependencies": { "vue": "^3.5.42", "@vue-flow/core": "^1.48.2", "element-plus": "^2.14.5" },
  "dependencies": { "@tabler/icons-vue": "^3.46.0" },
  "devDependencies": {
    "@coda/node-shared": "workspace:*",
    "@coda/nodes-scaffold": "workspace:*",
    "typescript": "~6.0.3",
    "vite": "^8.2.4",
    "vue-tsc": "^3.3.11"
  }
}
```

`tsconfig.json` 继承根 `tsconfig.base.json`：`{ "extends": "../../../tsconfig.base.json", "compilerOptions": { "lib": ["ESNext", "DOM", "DOM.Iterable"], "types": ["vite/client"] }, "include": ["src", "vite.config.ts"] }`。

```ts
// vite.config.ts（需要额外 alias 或插件时用 Vite 的 mergeConfig 合并，保持 UMD 格式、输出目录与 external/globals）
import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "exampleNode",
  displayName: "示例节点",
  description: "示例节点功能说明",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/CodaBot", // 可选，不含凭据的 https:// 地址
  environments: ["desktop"], // 可选，缺省 ["desktop"]；"web" 仅为清单兼容保留，节点只在桌面加载
  configRules: [],           // 可选，见“节点插件配置”
}, import.meta.url);
```

节点名从 `createNodeConfig` 的 `name` 取得，用于 `<name>.umd.js` 文件名和 `window.codaNodes[名称]` 导出。列表里的 `name` 由[宿主](../../crates/codaRuntime/src/routes/plugins/nodes.rs)从文件名取得，首行的 `displayName` 用于界面显示。[解析器](../../crates/codaRuntime/src/plugins/metadata.rs)只接受 `configRules` 作为节点专属字段。

构建经 `@coda/contracts/pluginManifest` 的 `createPluginManifest` 与 `pluginHeader("node", …)` 把清单写入 UMD 首行 `/*! codaNode:<JSON> */`（`schemaVersion: 1`、`type: "node"`、`apiVersion: 1`、`displayName`、`description`、`version`、`author`、`repository`、`license`、`readme`、`environments`、`configRules`）。`version`（严格 SemVer）与 `license` 取自子包 `package.json`，`readme` 取自同目录 `readme.md`，构建监听两者变化。宿主只解析首行、不执行节点代码，不兼容无头部或旧格式（旧 `github` 字段已移除）；文件头错误（`400`）与版本保护（`409`）见白皮书第 4.3–4.4 节，自定义菜单默认顺序、设置页图标或匿名统计见[第 6.2 节](../../docs/developerWhitepaper.md#62-新增内置节点扩展团队与技能登记表)。

## 依赖和样式边界

- `vue`（含 `@vue/runtime-core`、`@vue/runtime-dom`）、`@vue-flow/core`、`element-plus`、`three` 核心与 `@coda/model-icons` 经 external 复用 `window.codaNodeHost` 的宿主实例；节点不创建 Vue app，`useVueFlow()` 继承所在工作台。Vue / VueFlow 版本须与宿主兼容，不要引入自行内嵌 Vue 的库或导入 Vue 的 `dist` 产物。
- Element Plus 从根入口按需导入（`import { ElButton } from "element-plus"`），不要导入 `element-plus/es/...` 或其 CSS，样式由宿主统一加载。
- `three` 声明与宿主一致的版本（当前 `0.184.0`），正常 `import { WebGLRenderer } from "three"`；`three/addons/*`、`three/examples/jsm/*` 按需打入节点，不要从 `three/src/*` 深层导入。
- 其它依赖随各节点独立打包，不同节点可用不同 UI 框架与版本；Vite UMD 配合 `cssCodeSplit: true` 把 CSS 注入同一 JS。需要 provider 的组件库在节点根组件内包裹。
- 独立子包只是依赖边界，不隔离样式；全局 CSS、reset 或依赖 `app.use()` 的库需单独适配，节点样式优先 `<style scoped>`。
