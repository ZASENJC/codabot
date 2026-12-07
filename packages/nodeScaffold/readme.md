# 节点脚手架

`@coda/nodes-scaffold` 提供共享 Vite 配置、节点骨架与宿主接口。节点插件在 `packages/nodes/*` 中各自维护依赖、Vue 子组件和构建入口；跨插件共享源码位于 `packages/nodeShared`，作为独立包 `@coda/node-shared`，不单独构建节点。

```text
packages/nodeScaffold/
  index.ts                 共享构建配置
  src/runtime.ts           浏览器组件、组合式函数、类型和工具的统一入口
  src/useNode.ts           当前节点状态、端口、输出、事件和文件能力
  src/nodeSkeleton.vue     共用标题栏、内容 Card 和左右连接点
  src/values.ts            固定输出结构与类型校验
  src/nodeInputs.ts        按目标节点、输入端口读取上游值
  src/nodeEvent.ts         统一注册节点输入、输出、删除和连接校验事件
  src/workspaceFiles.ts    使用宿主文件能力、上传节点文件
  src/connection.ts        端口类型与连接校验
  src/nodeTools.ts         Agent 节点函数注册
  src/nodeAi.ts、nodeFfmpeg.ts、nodeAsr.ts  模型调用、FFmpeg 与音频转文本
packages/nodeShared/       跨插件共享组件与业务逻辑，独立包 @coda/node-shared
packages/nodes/imageNode/
  package.json             当前节点自己的依赖
  vite.config.ts           引用共享配置
  tsconfig.json
  src/index.vue            当前节点唯一入口
build/nodes/
  imageNode.umd.js          单个节点的元数据、组件、子组件、依赖和样式
data/nodes/
  imageNode.umd.js          开发时同步，供桌面 Rust 宿主加载
```

在节点自身的 `src/components/` 中封装子组件、在其它目录放工具函数，正常 import 即可；它们不会单独生成节点入口。

`packages/nodeScaffold` 仅提供通用节点基础能力、构建配置与宿主接口，运行时能力从 `@coda/nodes-scaffold/runtime` 导入。插件专属组件、交互、提示词、预设与业务逻辑放在所属插件中，通过其公开导出复用；跨插件共享组件与业务逻辑统一放在 `packages/nodeShared`，通过独立包 `@coda/node-shared` 的公开子路径导入，不混入脚手架。根入口 `@coda/nodes-scaffold` 仅供 Vite 配置导入 `createNodeConfig`，不要在浏览器组件中引用。

## 共享 Markdown 编辑依赖

Tiptap、marked 和 DOMPurify 通过构建配置的 external 复用宿主依赖。编辑器、预览组件、工具栏和生命周期由各扩展或节点在自己的包内实现，不导入宿主组件，也没有组件转发层。子包使用这些依赖时声明与宿主兼容的 peerDependencies：当前 Tiptap 各包为 `3.31.3`，`marked` 为 `18.0.13`，`dompurify` 为 `3.4.17`。

直接使用依赖原有 API：

```ts
import { Editor } from "@tiptap/core";
import { StarterKit } from "@tiptap/starter-kit";
import { Markdown } from "@tiptap/markdown";

const editor = new Editor({
  extensions: [StarterKit, Markdown],
  content: "# 标题",
  contentType: "markdown",
});
```

共享模块包括 `@tiptap/core`、`@tiptap/vue-3`、`@tiptap/starter-kit`、`@tiptap/markdown`，以及 `extension-find-and-replace`、`extension-highlight`、`extension-image`、`extension-list`、`extension-subscript`、`extension-superscript`、`extension-table`、`extension-text-align`（均为 `@tiptap/` 前缀）；还包括 `@tiptap/pm/model`、`@tiptap/pm/state`、`@tiptap/pm/view`、`marked` 和 `dompurify`。构建产物引用 `window.codaTiptapHost` 中对应的依赖，不重复打包这些实现。

Tiptap 统一使用具名导入，例如 `{ StarterKit }`、`{ Image }`、`{ Highlight }`、`{ Superscript }`、`{ Subscript }`、`{ TextAlign }`、`{ FindAndReplace }`。当前 Vite 8 UMD 的默认导入会取整个外部模块对象，不能用于这些共享模块；DOMPurify 单独共享默认函数，继续使用 `import DOMPurify from "dompurify"`。无需启用影响所有依赖的旧版 CJS 兼容开关。

宿主先检查 UMD 是否引用 `codaTiptapHost`，仅在需要时动态加载共享依赖，后续复用同一个 ES 模块；普通图片、视频或纯文本插件不会因此预载 Tiptap。组件的挂载、销毁、隐藏状态、正文更新和文件保存仍由各包管理。使用共享依赖的产物需要配套宿主版本。

## 插件侧业务复用

提示词输入、参考列表、生成历史、生成状态和错误排查放在 `packages/nodeShared`。调用节点声明 `@coda/node-shared` workspace 依赖并按子路径导入：

```ts
import promptInput from "@coda/node-shared/promptInput";
import referenceItem from "@coda/node-shared/referenceItem";
import { useNodeReferences } from "@coda/node-shared/useNodeReferences";

const { refList, referenceMentions, setReferencePreview, removeReference } = useNodeReferences("in");
```

图片编辑、宫格切分、局部重绘和打光从 `@coda/node-image` 的对应子路径导入；视频播放器从 `@coda/node-video/videoPlayer` 导入。共享源码随使用方节点打包，Vue、VueFlow 和 Element Plus 继续复用宿主实例。

## 节点骨架

从 `@coda/nodes-scaffold/runtime` 导入 `nodeSkeleton` 和 `useNode`，在节点入口用 `<nodeSkeleton v-bind="nodeProps">` 包裹内容。`label` 默认是“未命名节点”，上方标题栏无边框，下方内容使用 Element Plus Card，默认插槽用于节点内容。节点入口保留 `defineOptions({ inheritAttrs: false })`，避免 VueFlow 传入的顶层属性覆盖骨架的 `label` 等参数。

标题栏依次显示节点编号 `#N`、16px 图标与标题，未声明图标时不显示图标；节点入口在 `defineOptions({ icon: IconPhoto })` 声明图标，`useNode()` 和工作台节点列表复用同一个组件。单个实例仍可通过 `useNode({ icon })` 或骨架的 `:icon` 覆盖，图标无需写入节点的 `data`。

通过 `handles` 数组定义连接点，默认没有连接点。每项包含节点内唯一且稳定的 `id`、`type`（`target` 为左侧输入，`source` 为右侧输出）、数据类型 `dataType`，以及可选提示 `label`。同一侧支持多个连接点，按数组顺序均匀排列；单个连接点居中。Card 会按连接点数量增高。

每个 node 在 `defineOptions({ handles })` 声明默认端口，UMD 组件直接暴露该数组，供工作台在创建节点前过滤可连接的节点列表。`useNode()` 自动复制这份定义到独立的 `handles` ref；需要动态初始化时仍可用 `useNode({ handles })` 覆盖，不从 `data.handles` 读取定义或默认值。节点通过修改 `handles.value` 控制端口数量、类型、提示及顺序；接收规则通过 `nodeEvent.on("canConnect", callback)` 注册。`nodeProps` 自动跟随工作台中的标题变化。标题换行、端口位置变化后会重新测量连线锚点；删除端口、修改端口 ID 或输入输出方向时，会清理原端口的失效连线。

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

`useNode(options?)` 接受 `label`、`icon`、`handles`、`outputs`，返回 `id`、`node`、`config`、`previewReady`、`nodeProps`、`handles`、`outputs`、`nodeEvent`、`nodeTools`、`files`、`ai`、`ffmpeg`、`asr`、`cardScale`、`updateNodeInternals`、`fitMediaWidth`（按媒体宽高比计算或改写卡片宽度）。`nodeProps` 是供骨架绑定的 computed，包含标题、图标、端口和输出；`outputs` 根据默认值推导类型，并恢复当前节点保存的合法输出，只接受仍存在的 source 端口及匹配类型。文本默认值保持 `STRING`；图片节点无已保存输出时保持为空。

`files.uploadFile(file)`、`files.removeNodeFiles()` 和 `updateNodeInternals()` 已绑定当前节点，无需再次传 ID；`files` 同时提供 `getWorkspaceFiles()`、`useFileUrl()`。端口定义、具体 UI、上传校验和上传/删除互斥仍由业务节点管理。选中状态可直接使用 `node.selected`，例如绑定 `v-model:bottomVisible="node.selected"`。

`useNode()` 还返回 `previewReady`，并通过 `nodeProps` 传给骨架：节点首次靠近视口时才挂载默认槽位，之后保留预览和 UI 状态。工具注册、输出及生成任务应放在节点自身的 `setup` 中，不依赖预览子组件挂载；需要立即挂载内容时，可在骨架上显式设置 `:previewReady="true"`。框选或拖动时上下槽位不挂载，单击单个节点后恢复。

连接点为 10px 圆点：未连接时为空心环，连接后填实，最后一条连线移除后恢复空心；悬停或拖线时放大，拒绝连接时显示危险色。透明鼠标交互区域向外扩大 12px。工作台中的非只读节点支持拖拽边框与四角自由调整尺寸，并按工作台 `snapGrid`（默认 16px）对齐背景网格。

宿主新建的卡片（节点菜单、空工作台、工作台工具、拖入文件）经 `newCard()` 写入持久字段 `cardScale: 1.25`；复制、粘贴沿用来源值，旧卡片和节点插件派生的卡片没有该字段，按 1 倍保持原尺寸。骨架据此设置 CSS 变量 `--nodeCardScale`，并放大默认宽度 224px、卡片最小高度及 `--nodeMediaMaxHeight`（240px）。节点插件中的默认尺寸常量需同时乘以倍率：JS 中使用 `useNode()` 返回的 `cardScale`，CSS 中写 `calc(144px * var(--nodeCardScale, 1))`。手动调整过尺寸的卡片仍以 `style` 的宽高为准。

双击节点触发 `@fullscreen` 打开节点自己的查看器，条件与工具栏全屏按钮相同；Ctrl+左键单击节点会放大并居中该节点。



### FFmpeg 媒体处理

`await useNode().ffmpeg(signal?)` 获取绑定当前工作区的工厂；在组件 setup 中获取 `ffmpeg`，事件处理函数中再调用。也可以单独使用 `useNodeFfmpeg()`（从 runtime 或 `@coda/nodes-scaffold/nodeFfmpeg` 导入）。调用方式与 tools 的 fluent 链一致，支持多输入、多输出、复杂滤镜、截图、拼接、`clone()`、`ffprobe` 和编码器等能力查询。

```ts
const { ffmpeg: loadFfmpeg, id } = useNode();

async function compose(signal?: AbortSignal) {
  const ffmpeg = await loadFfmpeg(signal);
  // 输出目录应事先通过 files 创建；新文件名避免覆盖原素材。
  const output = `assets/${id}/combined.mp4`;
  await new Promise<void>((resolve, reject) => {
    ffmpeg("assets/first.mp4")
      .input("assets/second.mp4")
      .complexFilter("[0:v][1:v]hstack=inputs=2[video]")
      .outputOptions("-map [video]")
      .videoCodec("libx264")
      .on("progress", progress => console.log(progress.timemark))
      .on("error", reject)
      .on("end", () => resolve())
      .save(output);
  });
  return output;
}
```

链式调用经 `@coda/ffmpeg/browser` 序列化后通过 `/api/ffmpeg/execute` 交给桌面 Rust 宿主（`crates/codaRuntime/src/routes/ffmpeg/`）执行，节点 UMD 不包含 Node.js 执行库。支持 `start`、`progress`、`stderr`、`codecData`、`filenames`、`end`、`error` 事件及 `on/once/off`；配置在执行前完成，并行使用独立命令或 `clone()`。目录在获取工厂时固定，切换工作区后不会写入新项目。

输入输出使用工作区文件路径，上传和读取二进制复用 `files`。浏览器不能传递 Node.js Stream、logger 或子进程，不提供 `.pipe()`、执行程序路径 setter 和服务器预设文件加载；`preset(command => ...)` 可在节点内复用配置。类型使用 `BrowserFfmpegFactory` / `BrowserFfmpegCommand`，不冒充原生 Node.js 对象。

节点卸载、传入 signal 取消或 `command.kill()` 会取消请求并终止转换；开始前取消也会阻止随后启动的 FFmpeg 继续执行。FFprobe/能力查询的原生库未暴露子进程，取消仅停止等待查询结果。缺少 FFmpeg 时复用设置中的下载提示，不自动安装或重试。

显式输入输出与截图路径沿用宿主的工作区、符号链接检查；原始参数、滤镜和媒体清单中的间接 I/O 仍仅供可信节点使用，**不是文件系统沙箱**。工具插件侧的 FFmpeg 类型与能力参见 `packages/toolScaffold/readme.md`。

### 音频转文本

在组件 setup 中取得 `const { asr } = useNode()`，再调用 `await asr.transcribe("assets/audio.wav", { lang: "zh-CN", signal })`，返回识别全文。也可以单独从 runtime 或 `@coda/nodes-scaffold/nodeAsr` 导入 `useNodeAsr()`；麦克风 API `createBrowserAsr` 及支持检测同时公开导出。

输入为当前工作区内的音频路径，非空且不超过 100 MB；读取时固定本次工作区，节点卸载或传入的 signal 取消会终止识别并释放音频资源。`supported` 和 `title` 为响应式能力状态。宿主可注入 `NodeAsrHost`（`nodeAsrHost`）提供系统或 Whisper 本机转写，单任务、20 分钟音频上限、10 分钟处理超时，结果完整后才成功；Web 接力由实际执行设备处理。只有自动模式在本机能力不可用时允许浏览器音轨识别，显式选择系统或 Whisper 后不静默回退。设置保存通过 `coda:audio-transcription-updated` 清除能力缓存并更新已有节点；识别失败不回退到麦克风或其他供应商。

### AI 模型调用

`useNode()` 返回的 `ai` 提供文本与媒体模型列表、文本生成和媒体生成，也可以在组件 setup 中单独调用 `useNodeAi()`。文本生成统一使用 `ai.generate()`，流式通知与私有工具都是可选参数，不需要切换调用方法。模型只来自当前站点目录与账号权益的交集，公开请求不传供应商或用户 Key。

```ts
const { ai } = useNode();
const models = await ai.getModels();
const model = models[0];
if (!model) throw new Error("当前站点没有可用模型");
const input = { modelId: model.modelId, prompt: "写一段简短介绍" };

// 一次返回完整文本，也可传入 systemPrompt。
const result = await ai.generate(input);
console.log(result.text);

// 按增量更新；Promise 最终返回完整结果。
let text = "";
await ai.generate({
  ...input,
  onEvent(event) {
    if (event.type === "text") text += event.delta;
  },
});
```

- `ai.getModels(signal?)`：读取当前站点开放的模型，返回 `providerLabel`、`modelId`、`label`、`protocol` 和可选的上下文、输出长度，不返回密钥或接口地址。
- `ai.generate(input)`：始终返回 `{ text, reasoning? }`。`input` 包含 `modelId`、`prompt`，可选 `systemPrompt`、`references`、`directory`、`tools`、`onEvent` 和 `signal`。
- `onEvent` 接收正文或思考增量 `{ type: "text" | "reasoning", delta }`，以及工具开始 `{ type: "toolStart", id, name, args }`、工具完成 `{ type: "toolEnd", id, name, result, isError }`。不传回调也使用相同执行流程，等待最终结果即可。
- `references` 按列表顺序传入 `STRING`、`IMAGE`、`VIDEO` 的 `{ dataType, value }`，对应 `{{ref 1}}` 等编号；文本携带原文，媒体携带工作区相对路径与 MIME 类型，后端校验目录并读取为附件。媒体参考必须传入工作区绝对路径 `directory`。节点不预判模型附件能力，接口错误原样回传；视频使用 Chat Completions 的 `video_url`，是否接受取决于站点模型协议。
- 组件卸载会中止浏览器请求；需要提前中止时传入 `signal: controller.signal`。HTTP 错误、流内错误和缺少完成事件的断流都会抛错，调用方负责显示错误；客户端不自动重试。
- 文本节点保留上次输出，直到收到新文本；流中断时保留已生成部分。

需要工具调用时向同一个入口传入 `tools: localTools`，类型为 `NodeAiTool[]`，从运行时入口导出。每个工具包含 `{ name, description, parameters, execute }`；`parameters` 是 JSON Schema，`execute(args, signal)` 在节点侧执行并校验参数。脚手架经 `NodeAiHost.run` 调用 `WorkbenchHost.ai.run`。浏览器宿主 `workbenchAi.ts` 维护本次上下文，接收 SSE 并按声明的 JSON Schema 校验工具参数。显式 `type` 字段支持常见的标量转换、单项数组和可选空值。组合与引用按完整 schema 校验，节点应传符合声明的 JSON 值；校验失败时向模型返回工具错误，以便下一轮修正。单轮模型传输与附件处理由桌面 Rust 宿主执行，在线模型经网关 `/v1` 调用。私有工具不注册到 `nodeTools`，后者仅用于外部总 Agent 操作节点。

带工具的调用最多请求模型 40 次，超过 10 分钟会发出取消信号；异步工具应响应传入的 `signal`，脚手架无法强制中断忽略信号的任意代码。需要原子提交的工具应只修改私有草稿；调用成功后由节点校验并保存，错误或取消时丢弃草稿。脚手架不能自动回滚工具已经产生的外部副作用。

文本 AI 只提供 `generate({ ...input, onEvent, signal })`；服务端只接收 `Context` 请求并返回 SSE，不保留旧调用格式。


- `ai.getMediaModels(signal?)`：读取当前站点目录与权益交集，返回 `modelId`、名称、类型及模式参数。图片模型可通过 `imageSizes`、`imageRatios` 声明支持的分辨率与比例选项，节点生成时使用 `size`、`ratio` 传入选择值。
- `ai.getMediaPrice(input, signal?)`：按 `mediaType` 与生成参数查询预估价格，返回 `{ price, tips }` 或 `null`。
- `ai.generateImage(input, signal?)`：提交后等待生成并下载，返回 `{ path, mimeType, mediaType: "image" }[]`。`input` 包含工作区绝对路径 `directory`、`modelId`、`prompt`、工作区相对目录 `outputDirectory`；可传 `images: { path, mimeType }[]`、`ratio`、`size`。图片参考只传工作区相对路径，由后端读取并上传。
- `ai.generateVideo(input, signal?)`：视频生成并下载，返回 `{ path, mimeType, mediaType: "video" }[]`。基础字段同图片生成；使用 `duration`、`resolution`、`ratio`、`generateAudio`、`mode` 配置视频，可传 `images`、`videos`、`audios` 和 `firstFrame`、`lastFrame`，素材均为工作区内 `{ path, mimeType }` 引用。
- `ai.generateAudio(input, signal?)`：语音合成并下载，返回 `{ path, mimeType, mediaType: "audio" }[]`，另可传 `voice`、`speed`、`volume`、`pitch`、`language`、`format`、`sampleRate`。三种媒体生成都可传第三个参数 `requestId`；`ai.resumeMedia(mediaType, task, signal?)` 按原 `requestId` 继续查询，`ai.cancelMedia(directory, requestId)` 请求停止。
- `ai.generateMusic(directory, request, signal?)` 使用调用方原 requestId；`ai.musicStatus(directory, taskId, signal?)` 只读查询并更新任务日志，`ai.recoverMusic(directory, taskId, signal?)` 显式恢复原任务，`ai.stopMusic(directory, taskId)` 停止跟踪。恢复调用只启动任务，节点须继续查询结果；查询中断时可用 `ai.musicTrackingUnavailable(directory, taskId, message)` 将任务日志标为待确认。提交结果未知时应保留原 ID，不重新提交。音乐连接、上传、作品与 B 站来源等其余操作经 `ai.musicRequest(directory, action, input?, signal?)` 调用。

`directory` 在生成前通过 `files.getWorkspaceFiles().list()` 取得快照。生成结果位于 `assets/generated/<assetId>.<ext>`，可直接赋给 `outputs.value.image = { dataType: "IMAGE", value: { url: result.path, mimeType: result.mimeType } }`；使用 `files.useFileUrl` 预览。图片生成节点会合并文本参考、传入图片参考，成功后替换输出，失败或停止时保留上次图片；删除节点前取消请求。当前工作台为支持撤销而保留节点素材，不随节点删除物理文件。

### Agent 节点函数

在节点的同步 `setup` 中调用 `nodeTools.register`。可以直接从运行时入口导入 `nodeTools`，也可以从 `useNode()` 返回值取得。方法自动绑定当前节点 ID，返回注销函数，并在组件卸载时自动注销。

```ts
import { useNode, z } from "@coda/nodes-scaffold/runtime";

const { outputs, nodeTools } = useNode({
  handles: [{ id: "text", type: "source", dataType: "STRING" }],
  outputs: { text: { dataType: "STRING", value: "" } },
});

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

函数名使用小驼峰，上例显示为 `node:setText`；同名函数通过 `nodeId` 区分。启用内置原生“工作台操作”工具（`canvas`）后，Agent 用 `findCanvasNodes` 查找节点，用 `getCanvasNodes` 按需查询节点字段与端口，用 `getNodeTools({ nodeIds: [...] })` 查询目标函数的完整 schema，并通过统一的 `nodeTools` 调用：

```json
{ "nodeId": "具体节点 ID", "name": "node:setText", "args": { "text": "新内容" } }
```

`parameters` 使用 Zod 对象 schema，`z` 由脚手架统一导出，节点无需单独安装 Zod。`execute` 的参数类型自动推导，注册时转为输入类型的 Draft 7 JSON Schema 供 Agent 和服务端使用。前端执行前调用原始 schema 的 `parseAsync`，保留默认值、转换和异步 `refine`，参数不合法时不会执行回调。不能转换为 JSON Schema 的输入类型会在注册时直接报错。

回调支持同步或异步，返回值须可 JSON 序列化；没有返回值时传回 `null`，抛错会作为工具执行错误返回 Agent。

注册表共用宿主 Vue Flow 实例，不写入工作台 JSON。每次函数查询读取当前注册表；`addNode` 返回新增节点信息，可在同一轮 Agent 对话中通过 `getNodeTools` 查询并调用。节点卸载后的函数不可调用；手动切换工作台会终止当前对话绑定的旧工作台操作；Agent 通过 `addCanvas` 新建或 `switchCanvas` 切换后，仅发起操作的对话重新绑定新工作台并可在同轮继续调用。修改通过 Vue Flow 实例完成，前端执行后等待现有工作台保存流程完成再返回结果；读取不触发保存。

`getCanvas` 默认只返回工作台概览，`include: ["canvases"]` 才分页返回工作区工作台列表（`id`、`name`），`include: ["nodeTypes"]` 分页返回可用节点类型。`addCanvas({ name? })` 新建空工作台并选中，省略名称时使用未占用的 `工作台N`；`switchCanvas({ canvasId })` 在保存后切换工作台；`renameCanvas({ canvasId?, name })` 重命名对应 JSON 文件，省略 `canvasId` 则修改激活工作台，`name` 不含 `.json` 后缀。三者返回更新后的激活工作台概览，新建和重命名不会覆盖已有文件。

工作台读取包括 `getCanvas`、`findCanvasNodes`、`getCanvasNodes`、`getCanvasEdges` 和 `getNodeTools`，均有分页和 64 KiB 响应上限。检查 `hasMore/nextCursor`，保持原参数继续分页；空结果也可能尚未扫描完。`getCanvasNodes` 每批最多 20 个 ID，支持字段投影和 `dataKeys`，大值可沿 `path` 读取，以 `textOffset/textLimit` 分段读字符串、`valueOffset/valueLimit` 分页读数组或对象；返回的 `truncated` 提供续读路径及偏移。全图任务分批处理并保留摘要，不累积全部详情；函数 schema 始终完整。

节点与连线每页最多扫描 2000 项，`totalNodes/totalEdges` 是工作台总量而非筛选命中数，`selectedOnly` 读取现场选择状态；名称匹配全文，但列表中的名称预览最多 512 字符。详情和函数查询的 `nodeIds` 必须去重，正数 `textOffset/valueOffset` 必须配合 `path`。路径最多 64 层、JSON UTF-8 编码最多 2048 字节；`pathDepthLimit` 表示达到深度边界。结构操作的 ID 回执最多 100 项，整理、适配视口、删除分别带 `arrangedCount`、`nodeCount`、`removedEdgeCount`；`truncated` 仅表示回执缩略，不应重执行。`nodeTools` 业务返回值维持节点定义，不适用五个读取工具的 64 KiB 限制。

工作台基础变更包括 `addCanvas`、`switchCanvas`、`renameCanvas`、`addNode`、`deleteNodes`、`moveNodes`、`renameNodes`、`connectNodes`、`deleteEdges`、`selectNodes`、`arrangeCanvas` 和 `fitCanvas`。节点内容仍通过已注册函数修改，不向 Agent 开放任意写入节点 `data`。删除会先触发节点的 `delete` 回调并清理连接边；连接复用端口方向、数据类型和节点的 `canConnect` 校验。

异步回调可从第二个参数取得 `{ signal }`，传给 `fetch` 等操作并在修改状态前检查 `signal.throwIfAborted()`。单次调用最多等待 120 秒；取消或切换工作台会停止等待，但回调内部的异步工作需要配合 signal 才能停止。浏览器直接断开且运行时未触发关闭事件时，服务端由超时清理等待。

### 上下悬浮插槽

骨架提供 `top`、`bottom` 两个具名插槽，分别通过 `v-model:topVisible`、`v-model:bottomVisible` 控制显隐，默认隐藏。未提供 `top` 插槽时，上方默认显示“添加到素材库、下载、全屏”工具栏；未提供 `bottom` 插槽时不渲染下方浮层。浮层水平居中，与节点相距 12px，上方浮层位于标题栏之上，避免遮挡标题。两者不占据节点布局空间，不影响卡片和连接点位置。

`topWidth`、`bottomWidth` 默认均为 `"20vw"`。数字按 px 处理，字符串支持百分比等 CSS 宽度。默认工具栏建议设置 `topWidth="max-content"`；传入 `downloadUrl`、`downloadName` 控制下载，通过 `@fullscreen` 打开节点自己的全屏视图。素材库按钮复用节点的输出与宿主保存弹窗，没有输出时禁用。额外按钮放在 `topActions` 插槽，位置在下载按钮前；图片、视频、音频节点在此提供替换按钮。自定义 `top` 则替换整个工具栏。编辑浮层内容不会拖动工作台或弹出节点右键菜单。

```vue
<template>
  <nodeSkeleton v-model:topVisible="topVisible" v-model:bottomVisible="bottomVisible" :bottomWidth="480">
    <template #top>上方内容</template>
    <template #bottom>下方内容</template>
  </nodeSkeleton>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { nodeSkeleton } from "@coda/nodes-scaffold/runtime";

defineOptions({ inheritAttrs: false });
const topVisible = ref(true);
const bottomVisible = ref(false);
</script>
```

### 数据类型与连接校验

`dataType` 仿照 [ComfyUI 类型](https://docs.comfy.org/custom-nodes/backend/datatypes)，使用区分大小写的大写字符串：`STRING`、`INT`、`FLOAT`、`BOOLEAN`、`IMAGE`、`MASK`、`LATENT`、`AUDIO`、`VIDEO`、`MODEL`、`CLIP`、`VAE`、`CONDITIONING`，也支持自定义类型。`*` 为通配类型，`["INT", "FLOAT"]` 表示接受多种类型，单类型仍可写 `"IMAGE"`；兼容旧的逗号字符串写法；默认两端类型有交集即可连接。图片输出类型为 `IMAGE`，通用节点使用 `*`。这只是端口兼容性声明，不负责生成或转换数据。

只允许 `source` 连接 `target`，同类端口和缺失的端口或类型始终拒绝连接。节点通过 `nodeEvent.on("canConnect", callback)` 注册连接校验回调，使用 VueFlow 的 `ValidConnectionFunc` 签名：`(connection, context) => boolean`。`connection` 包含 `source`、`target`、`sourceHandle`、`targetHandle`；`context` 包含两端节点以及当前工作台的节点、连线。无论从哪端开始拖线，字段始终按实际输入输出方向提供，且**只调用 target 节点的回调，source 不参与校验**。

附加接收规则在具体节点组件的 `setup` 中注册。下例限制每个输入端口最多接收两条连线；在回调内也可读取 `sourceNode.id`、`sourceNode.type`、`sourceNode.data` 和来源端口来限制来源。图片节点只有输出，不需要接收回调。

```vue
<template>
  <nodeSkeleton v-bind="nodeProps" />
</template>

<script setup lang="ts">
import { nodeSkeleton, useNode } from "@coda/nodes-scaffold/runtime";

defineOptions({ inheritAttrs: false });
const { nodeProps, nodeEvent } = useNode({
  handles: [
    { id: "in", type: "target", dataType: "*" },
    { id: "out", type: "source", dataType: "*" },
  ],
});

nodeEvent.on("canConnect", (connection, { edges }) => {
  // 类型兼容由骨架统一检查，本节点只限制每个输入端口的连接数量。
  return edges.filter(edge => edge.target === connection.target && edge.targetHandle === connection.targetHandle).length < 2;
});
</script>
```

公共校验先检查端口方向、存在性和类型兼容，通过后才调用 target 的附加回调。未注册回调时允许连接；已注册的回调必须全部同步、严格返回 `true`，返回其它值或抛出异常会拒绝连接，不支持异步校验。node 内无需重复调用 `isTypeCompatible`，也不能通过返回 `true` 绕过类型限制。回调会在拖动过程中重复执行，应保持无副作用。

骨架将端口定义放在 `node.data.handles`，事件按当前 VueFlow 实例和节点 ID 共享，支持独立 UMD 节点互相连接。所有端口使用共享校验入口，以保证从 source 起拖也能调用 target 的回调。`NodeData`、`NodeHandle`、`NodeDataType` 类型以及 `isTypeCompatible`、`validateConnection` 均从 `@coda/nodes-scaffold/runtime` 导出；手动调用 `addEdges` 时需要自行调用校验函数，不能绕过拖线流程后仍假定已完成校验。

## 节点删除

节点通过 `nodeEvent.on("delete", callback)` 注册删除处理，可以使用异步回调。骨架按注册顺序逐个等待，全部成功后才移除节点及连线；没有处理函数则直接移除，任一处理抛错则停止、提示并保留节点。删除按钮和右键菜单共用此入口，不要在组件卸载时清理文件，否则切换工作台或刷新节点也会误删资源。

```ts
import { useNode } from "@coda/nodes-scaffold/runtime";

const { nodeEvent, files } = useNode();
nodeEvent.on("delete", async () => {
  await files.removeNodeFiles();
});
```

图片节点在删除回调中调用 `files.removeNodeFiles()`。当前工作台通过 `retainNodeFiles` 保留素材以支持撤销，该方法不会物理删除文件；未启用保留策略的宿主会清理工作区 `assets/<nodeId>/`，目录不存在视为已清理。上传期间拒绝删除，清理期间禁用上传。清理仅作用于该节点自己的目录，不根据输出 URL 删除其它节点的文件；复制节点仍可能共享原图片路径，宿主启用物理清理前须考虑这些引用。

## 输出值与读取工具

输出由 `useNode` 返回的 `outputs` ref 维护，随 `nodeProps` 传给骨架。对象的 key 是 source handle ID，每个值固定为 `{ dataType, value }`，例如图片节点准备好资源后：

```ts
import { useNode } from "@coda/nodes-scaffold/runtime";

const { outputs } = useNode({
  handles: [{ id: "image", type: "source", dataType: "IMAGE" }],
});
// 在节点的实际加载或生成逻辑完成后赋值。
outputs.value.image = { dataType: "IMAGE", value: { url: "assets/example.png", mimeType: "image/png" } };
```

首批输出协议如下。媒体使用文件引用，不是 ComfyUI 后端的 Python 张量；不进行数据转换。

| dataType | value |
| --- | --- |
| STRING | string |
| INT | 安全整数 number |
| FLOAT | 有限 number |
| BOOLEAN | boolean |
| IMAGE / MASK | `{ url: string, mimeType: "image/…" }` |
| VIDEO | `{ url: string, mimeType: "video/…" }` |
| AUDIO | `{ url: string, mimeType: "audio/…" }` |

输出值必须使用具体类型，不能写 `*` 或类型数组；它们仅用于端口的兼容声明。`LATENT`、`MODEL` 等其它端口类型暂未定义传值协议，新增协议时同步扩展 `NodeValueMap` 与 `isNodeOutput`。图片节点未上传时输出为空，刷新时从工作台保存的 `data.outputs` 恢复。

### 图片上传与工作区文件

图片节点通过上传按钮选择图片，文件保存到当前工作区的 `assets/<nodeId>/<随机文件名>.<扩展名>`（目录名为 `assets`）。替换图片使用新文件名，保留旧文件，避免影响复制节点的已有引用。图片输出为 `{ dataType: "IMAGE", value: { url: "assets/...", mimeType: "image/..." } }`；`url` 是工作区相对路径，不是可直接放入 `<img src>` 的地址。

在节点 `setup` 中取得 `useNode()` 返回的 `files`，无需自行注入或请求接口：

```ts
import { useNode } from "@coda/nodes-scaffold/runtime";

const { files } = useNode();
const path = await files.uploadFile(file); // 创建当前节点目录，使用唯一文件名写入
const workspaceFiles = files.getWorkspaceFiles();
const bytes = await workspaceFiles.read(path);
```

`getWorkspaceFiles()` 返回宿主的完整文件方法：`list`、`read`、`readText`、`readTextSnapshot`、`writeTextSnapshot`、`readJson`、`write`、`writeAudioResult`、`writeJson`、`rename`、`remove`、`mkdir`，以及可选的 `acquireUrl`。`writeAudioResult` 仅用于独占写入指定音频结果路径，最多 128 MiB；服务端以文件签名及 FFprobe 验证容器和音频流，FFprobe 不可用时拒绝写入。普通写入仍限 100 MiB。每次调用绑定当时的工作目录，多步操作复用同一个返回值；`uploadFile` 内部也只取得一次，避免上传中切换项目导致文件写到另一目录。文件类型和大小校验由具体节点负责。

工作台通过 Vue `provide("workspaceFiles", factory)` 提供宿主文件能力，脚手架负责注入，不打包 Axios 或 Pinia。宿主通过可选的 `acquireUrl(path, mimeType)` 共享相同工作区文件的读取与 Blob URL，返回 `{ url: Promise<string>, release() }`；最后一个使用者释放后撤销 URL，文件写入、改名或删除后使缓存失效。工作台 JSON 只持久化相对路径与 MIME 类型。

`files.useFileUrl(media, onError)` 在 `setup` 中接收 `{ url, mimeType }` 的 ref、computed 或 getter，返回可绑定到图片、音视频 `src` 的 URL ref。它在节点首次靠近视口后读取文件，忽略过期请求，并在替换或卸载时释放资源引用；旧宿主未提供 `acquireUrl` 时仍使用普通读取。错误交给 `onError` 处理。图片节点只需 `const previewUrl = files.useFileUrl(image, error => showError(error, "图片读取失败"))`。

在节点 `setup` 中使用工具集读取指定 target：

```ts
import { computed } from "vue";
import { useNode, useNodeInputs } from "@coda/nodes-scaffold/runtime";

const { id } = useNode();
const { getTargetSources, getTargetValues } = useNodeInputs();
const sources = computed(() => getTargetSources(id, "in"));
// 每项为 { node, handle }：上游节点对象、与该输入连接的 source 端口。
const inputValues = computed(() => getTargetValues(id, "in"));
// 也可传其它目标节点 ID：getTargetValues("otherNodeId", "imageInput")。
// 每项为 { source, sourceHandle, dataType, value }。
```

一个输入可连接多个 source，因此返回数组，按工作台连线顺序排列。断开的、端口不存在的、类型不兼容的连接不返回结果；尚未输出的连接仍保留来源和端口声明的 `dataType`，`value` 为 `undefined`，参考列表显示类型图标。合法的 `0`、`false`、空字符串会保留。读取内容或发起生成前须检查 `value`，不能把空引用作为附件发送。输出结构或输出类型不符合 source 声明时抛出错误。放入 `computed` 后，连线、端口及输出值变化会自动更新读取结果。工具只读取当前值，不执行上游节点或请求媒体文件。

`getTargetSources` 按连线顺序返回该 target handle 的来源，不要求上游已有输出。缺失节点、端口、方向错误或端口类型不兼容的连接不会返回；同一上游不同端口分别保留。只查询连接时使用它，需要实际输出值时使用 `getTargetValues`。

纯函数 `getTargetSources(targetId, targetHandleId, nodes, edges)` 和 `getTargetValues(targetId, targetHandleId, nodes, edges)` 也从 `@coda/nodes-scaffold/runtime` 导出，可在已有工作台数据的逻辑中直接使用。

### 节点事件

在节点组件的 `setup` 中取得 `useNode()` 返回的 `nodeEvent`，也可单独调用 `useNodeEvent()`；不传参数默认使用当前节点，`useNodeEvent(nodeId)` 则使用指定节点。统一通过 `nodeEvent.on(name, callback)` 注册，只有事件名和回调两个参数。`input:<handleId>` 监听 target handle 的上游输入，`output:<handleId>` 监听 source handle 的输出，同名的输入、输出端口分别监听；删除处理和连接校验使用前文的 `delete`、`canConnect` 事件。媒体节点通过 `nodeEvent.on("togglePlayback", callback)` 响应工作台空格：只选中一个节点时轻按空格（按住期间没有指针操作）触发，输入框、可编辑区域、按钮等控件和对话框内保留原生空格，按住空格拖动仍为平移。

页面内拖放内存中的媒体文件使用 `@coda/nodes-scaffold/mediaDrag`：在 `dragstart` 调用 `startMediaDrag(event, file)`，拖到工作台后宿主通过 `readMediaDrag(event)` 取得文件并按普通文件导入为对应节点。只保留最近一次拖动的文件。`useNodeInputs()` 保留即时读取工具，不负责事件注册。

`save` 回调应等待节点文件写入完成；抛错会阻止当前切换或刷新。普通保存不传参数，强制刷新时传入 `"reload"`，生成或导出尚未结束的节点可据此拒绝卸载，避免新实例读到未完成的内容。工作台顶部刷新按钮会检查所有已打开工作台的节点，保存文档与工作台后重新加载页面，并恢复刷新前的当前工作台。

```ts
import { useNode, useNodeEvent } from "@coda/nodes-scaffold/runtime";

const { nodeEvent } = useNode();
const stopInput = nodeEvent.on("input:in", values => {
  // values: NodeInputValue[]，每项包含 source、sourceHandle、dataType、value。
});
const stopOutput = nodeEvent.on("output:text", output => {
  // output: NodeOutput | undefined，包含 dataType、value。
});

useNodeEvent("otherNodeId").on("output:text", output => {
  // 监听其它节点的指定输出端口。
});
// 需要提前停止时调用 stopInput() / stopOutput()。
```

输入、输出监听注册后立即回调当前值；此后输入随连线、端口和上游输出变化而通知，输出随端口及输出值变化而通知，包含媒体对象内的 URL 等嵌套字段。输入无有效值时为 `[]`，输出不存在时为 `undefined`；删除节点、移除端口或清空输出也会通知，合法的 `0`、`false`、空字符串会保留。类型校验沿用读取工具，非法输出会抛错。

输入、输出监听使用共享 Vue 的深度 `watch`，同一轮同步修改按 Vue 调度合并，不执行上游节点；不要在回调里无条件修改正在监听的输出，以免循环触发。所有 `on` 注册均返回取消函数，在 `setup` 中同步注册会随组件作用域销毁自动清理，也可提前调用返回的函数取消。

## 构建和加载

在仓库根目录运行：

```powershell
bun install
bun run dev:plugins
bun run dev
```

只构建或监听一个节点：

```powershell
bun run --cwd packages/nodes/imageNode build
bun run --cwd packages/nodes/imageNode dev
```

节点监听命令与根目录 `bun run dev` 分别在两个终端运行；修改源码后刷新宿主页面。默认构建只输出到根目录 `build/nodes`；`dev:plugins` 设置 `NODE_ENV=dev`，节点监听或 Vite `--mode development` 也会同步当前节点到 `data/nodes`。同步先写临时文件，再替换正式文件，避免宿主读取到未写完的脚本；同步失败会报告构建错误。

单包构建不清空这两个目录，避免删掉其它节点的产物。根目录 `bun run build:nodes` 先清空 `build/nodes` 再构建全部节点，不改动 `data/nodes`。已安装但不再需要的节点通过设置页卸载。

桌面 Rust 宿主（`crates/codaRuntime/src/routes/plugins/nodes.rs`）从 `data/nodes` 提供节点列表 `/api/nodes/get`，并通过 `/api/nodes/files?name=<节点名>` 提供脚本。Work 画布读取列表，加载对应 `window.codaNodes[节点名]` 并注册到 VueFlow，右键菜单中可添加已加载的节点，无需单独启动产物服务。

节点菜单默认将音频、图片和视频生成节点连续排列；在设置中自定义过的顺序和分组继续保留，恢复默认后使用默认顺序。连接线拖出的菜单沿用同一顺序，并只显示兼容的节点。

已安装列表支持启用、禁用和卸载。禁用状态存为 `data/nodes/<节点名>.disabled` 标记，开发同步不会重置；禁用包仍显示在已安装列表，后端停止提供它的脚本。卸载只删除 `data/nodes` 中对应的 UMD 和状态标记，保留源码及 `build/nodes` 产物；重新安装或开发同步会再次添加该节点。操作后工作台添加菜单立即同步，当前工作台已有实例和连线保留，刷新页面后仅加载已启用包。
桌面启动时由 `syncBundledNodes`（`crates/codaRuntime/src/plugins/installer.rs`）按 `data/nodes/bundled.json` 记录的哈希同步内置节点；用户卸载节点时会写入 `<节点名>.removed` 标记，普通重启或应用升级不会自动恢复已卸载的节点。`environments` 含 `"web"` 仅为清单兼容保留，线上 Web 已移除工作台，节点当前只在桌面加载。

## 新增节点

1. 参考 `packages/nodes/imageNode`，在尚不存在的目录（例如 `packages/nodes/exampleNode`）创建源码与配置，按新节点需求编写内容，修改 `package.json` 的包名，例如 `@coda/node-example`，并把 `vite.config.ts` 的节点名改为 `exampleNode`。
2. 修改 `src/index.vue`。宿主已提供的 `vue`、`@vue-flow/core`、`element-plus` 写在 `peerDependencies`；随节点打包的第三方库（如 `@tabler/icons-vue`）写在 `dependencies`；`@coda/nodes-scaffold`、`@coda/node-shared` 等 workspace 包以及 `vite`、`vue-tsc`、`typescript`、Sass 等构建工具写在 `devDependencies`。
3. 根目录运行 `bun install` 和 `bun run dev:plugins`，得到 `build/nodes/exampleNode.umd.js` 并同步到 `data/nodes/exampleNode.umd.js`；启动 `bun run dev` 或刷新已打开的工作台即可加载，浏览器导出为 `window.codaNodes.exampleNode`。仅生成发布产物使用 `bun run build:nodes`。

节点名必须唯一且使用小驼峰；显式指定名字可避免 Windows 工具链路径大小写变化影响导出名。以 `packages/nodeScaffold/index.ts` 为准，各包的 `package.json`、`vite.config.ts` 与首行清单示例如下：

```json
{
  "name": "@coda/node-example",
  "version": "0.0.1",
  "license": "MIT",
  "private": true,
  "type": "module",
  "scripts": {
    "build": "vite build",
    "dev": "vite build --watch",
    "typecheck": "vue-tsc --noEmit"
  },
  "peerDependencies": {
    "vue": "^3.5.42",
    "@vue-flow/core": "^1.48.2",
    "element-plus": "^2.14.5"
  },
  "dependencies": {
    "@tabler/icons-vue": "^3.46.0"
  },
  "devDependencies": {
    "@coda/node-shared": "workspace:*",
    "@coda/nodes-scaffold": "workspace:*",
    "typescript": "~6.0.3",
    "vite": "^8.2.4",
    "vue-tsc": "^3.3.11"
  }
}
```

```json
// tsconfig.json（仓库根目录只有 tsconfig.base.json）
{
  "extends": "../../../tsconfig.base.json",
  "compilerOptions": {
    "lib": ["ESNext", "DOM", "DOM.Iterable"],
    "types": ["vite/client"]
  },
  "include": ["src", "vite.config.ts"]
}
```

```ts
// vite.config.ts
import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "exampleNode",
  displayName: "示例节点",
  description: "示例节点功能说明",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot", // 不含凭据的 https:// 仓库地址
  environments: ["desktop"], // 可选，缺省即 ["desktop"]
}, import.meta.url);
```

构建后写入 `build/nodes/exampleNode.umd.js` 首行的元数据格式：

```js
/*! codaNode:{"schemaVersion":1,"type":"node","apiVersion":1,"displayName":"示例节点","description":"示例节点功能说明","version":"0.0.1","author":"Coda Bot","repository":"https:\u002f\u002fgithub.com\u002fZASENJC\u002fcodabot","license":"MIT","readme":"# 示例节点\n...","environments":["desktop"],"configRules":[]} */
```

`name` 是节点的唯一标识，决定文件名和 VueFlow 注册名；`displayName` 是插件管理显示的名称。`description`、`author`、`repository` 可以省略或留空（省略 `description` 时首行清单不写该键，解析后为空字符串）；`repository` 非空时必须是不含账号密码的 `https://` 地址（旧 `github` 字段已移除、不兼容）。`environments` 声明支持的运行环境，缺省为 `["desktop"]`（`"web"` 仅为清单兼容保留，见上文）。新节点无需改宿主即可加载；如需自定义菜单默认顺序、设置页图标或匿名统计，见 [`docs/developerWhitepaper.md` 第 6.2 节](../../docs/developerWhitepaper.md#62-新增内置节点扩展团队与技能登记表)。

版本和许可证由每个节点子包的 `package.json`（`version` 与可选 `license`）维护，例如 `"version": "0.0.1"`、`"license": "MIT"`，发布新版本时修改该字段，无需在 Vite 配置重复填写。构建要求 `version` 为严格 SemVer 2.0.0，并监听 `package.json` 与 `readme.md` 的变化。

构建通过 `@coda/contracts/pluginManifest` 的 `createPluginManifest` 与 `pluginHeader("node", metadata)` 把 `schemaVersion: 1`、`type: "node"`、`apiVersion: 1`、`displayName`、`description`、`version`、`author`、`repository`、`license`、`readme`、`environments` 和 `configRules` 写入 UMD 第一行的 `/*! codaNode:<JSON> */` 注释，无需额外清单文件。宿主只解析首行 JSON，不执行节点代码，且不做无头部或旧版格式兼容层：缺少或损坏的文件头、或者高于宿主支持版本的 `schemaVersion`/`apiVersion` 会直接报错（HTTP `400`），在已安装列表中写入 `loadError`。非强制安装同名节点时要求新版本严格高于已安装版本，否则返回 HTTP `409`。详情见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

需要额外 alias、插件等配置时，在该节点的 `vite.config.ts` 中用 Vite 的 `mergeConfig` 合并。保持共享配置中的 UMD 格式、输出目录和所有共享依赖的 external/globals 设置。

### 节点插件配置

节点可在 `createNodeConfig` 中声明 `configRules`，类型直接使用 `@form-create/element-ui` 的 `Rule[]`，与工具共用同一套格式和前端 `<form-create>` 渲染。`type`、`field`、`title`、`value`、`props`、`options`、`validate` 等均遵循库的原生规则，不另定义表单格式。规则随插件元数据以 JSON 传输，最多 100 项，不能包含函数或其它非 JSON 值。未声明或为空时隐藏配置按钮；必填字段使用 `validate` 声明：

```ts
export default createNodeConfig({
  name: "exampleNode",
  displayName: "示例节点",
  description: "示例节点功能说明",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  configRules: [{
    type: "input",
    field: "apiKey",
    title: "API Key",
    sensitive: true,
    props: { type: "password", showPassword: true },
    validate: [{ required: true, whitespace: true, message: "请填写 API Key" }],
  }],
}, import.meta.url);
```

用户在设置的插件管理中打开节点的“配置”表单并保存；缺少必填配置时，配置按钮显示小红点。配置按节点类型保存，同类型的所有节点实例共用，不写入 `node.data` 或工作台 JSON。

```ts
const { config } = useNode();
// 在实际执行时读取，保留配置保存后的响应式更新。
const apiKey = computed(() => String(config.value.apiKey ?? ""));
```

`config` 是只读 computed，仅包含当前节点类型自己的配置，不提供全局 settings。宿主通过 Vue `provide("nodeConfig", (nodeType: string) => config)` 提供响应式读取能力；脚手架传入当前节点的完整类型（例如 `remote-exampleNode`）。用户保存后，已有节点会取得新配置；未保存的字段使用 `configRules` 中声明的 `value` 默认值，未提供宿主能力时返回 `{}`。

## 依赖和样式边界

- `vue` 和 `@vue-flow/core` 是节点的 peer dependency，UMD 直接使用宿主提供的 `window.codaNodeHost.vue`、`.vueFlow`；节点内不创建 Vue app，`useVueFlow()` 继承所在工作台。
- `element-plus` 同样声明为 peer dependency，复用 `window.codaNodeHost.elementPlus`。组件从根入口按需导入，例如 `import { ElButton } from "element-plus"`，模板使用 `<el-button>`；不要导入 `element-plus/es/...` 或其 CSS。宿主统一加载 Element Plus 组件与样式，节点产物不重复打包。
- `three` 核心通过 external 复用 `window.codaNodeHost.three`，宿主提供完整 API。节点继续声明与宿主一致的 `three` 版本（当前 `0.184.0`），正常使用 `import { WebGLRenderer, Vector3 } from "three"`，无需直接访问全局对象。`three/addons/*`、`three/examples/jsm/*` 扩展仍按需打入节点，扩展内部的 `three` 引用同样复用宿主核心；不要从 `three/src/*` 深层导入核心。节点 UMD 与宿主需要使用配套版本。
- `@coda/model-icons` 同样通过 external 复用 `window.codaNodeHost.modelIcons`，不随节点打包。
- 宿主接口 v4 只通过 `useNode().ai.generate()` 或 `useNodeAi().generate()` 提供节点文本生成。使用旧 `window.codaNodeHost.ai` 的第三方节点会显示重建提示。维护者须将旧调用改用上述入口，再用新版脚手架构建并重新安装 UMD。
- 第三方库直接引用 `@vue/runtime-core` 或 `@vue/runtime-dom` 时，也使用宿主的 Vue 导出。各节点的 Vue/VueFlow 版本必须与宿主兼容；不要引入自行内嵌 Vue 的库或直接导入 Vue 的 `dist` 产物。
- 其它依赖随各节点独立打包；不同节点可以使用不同 UI 框架和第三方库版本，同一个库也可能重复出现在不同 UMD 中。
- 其它 UI 库的组件优先局部 import，所需 CSS 也在节点源码中 import。Vite 的 UMD 模式配合 `cssCodeSplit: true` 将 CSS 注入同一个 JS。需要 provider 的组件库，在节点根组件内包裹它自己的 provider。
- 独立子包提供依赖管理边界，不提供页面样式隔离；全局 CSS、reset 或依赖 `app.use()` 全局安装的库需要单独适配。节点自有样式优先使用 `<style scoped>`。
