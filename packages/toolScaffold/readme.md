# 工具插件脚手架

`packages/toolScaffold` 提供构建入口、共享类型与浏览器加载器，`packages/tools/<name>` 保存各工具包。服务端逻辑与可选的 Vue 组件统一打包为一个 `.tool.js`，安装、升级和卸载均处理这个文件。

每个工具包包含：

- `build.ts`：调用 `createToolConfig(config, import.meta.url)`，声明 `name`、`displayName`、`description`（必填，最多 4000 个字符）、可选 `author`（缺省为空字符串，最多 100 个字符）、可选 `repository`（无凭据的 `https://` 地址，最多 2048 个字符）、可选工具包提示词 `prompt`（最多 20000 个字符）、form-create 的纯 JSON 配置规则 `configRules`（最多 100 项），以及可选的对话组件映射 `components` 与配置面板组件 `configComponent`。工具只在桌面后端运行，不能声明 `environments`（清单解析固定为 `["desktop"]`）。
- 可选的 `readme.md`：构建时自动读取并嵌入首行元数据的 `readme`，无需在 `build.ts` 配置；缺失时为空字符串，最多 200000 个字符。
- `src/index.ts`：默认导出 `ToolPlugin`，实现 `validateConfig` 与 `createTools`。
- 可选的 Vue 组件：通过 `components: { askUser: "src/questionCard.vue" }` 声明工具名到组件入口的映射；一个工具包可提供多个组件。
- `package.json` 与 `tsconfig.json`：声明自身依赖及构建、类型检查命令。构建器自动读取工具子包的 `package.json.version` 与 `package.json.license` 并通过 `@coda/contracts/pluginManifest` 的 `createPluginManifest` 严格校验后嵌入元数据：`version` 必须是严格 SemVer 2.0.0（最多 100 个字符），`license` 最多 64 个字符，不在 `build.ts` 重复配置；发布更新时修改 `package.json.version`。

## 最小可运行模板

v1 的 `ToolDefinition`、`ToolResult`、`ToolExecutionContext` 與 `ToolSdk` 是腳手架自有型別，不再再匯出 pi。既有五參數 `execute(toolCallId, params, signal, onUpdate, context)`、提示詞、串行策略與文字／圖片結果不變；宿主只在直接呼叫 pi factory 的邊界適配。這不把 v1 變成 v2，也不改產品安裝路徑。

`@coda/tools-scaffold/runtime` 提供 `ToolPluginV2`、`ToolManifestV2` 型別。v2 後端只能使用 `@coda/host` 與內聯純 JS，不能使用 v1 的 `ToolContext`、pi SDK、Node 或 Bun API。開發端可顯式呼叫 `@coda/tools-scaffold/backend` 的 `await bundleBackend(entry)`：掃描所有靜態值依賴、用已讀的來源打包，最後再檢查單一 ESM，只有 `@coda/host` 可保留為外部模組。不產生首行清單，不安裝、不註冊工具。既有 `createToolConfig`、產品安裝與所有內建工具仍僅支援 v1；詳見[插件契約 v2](../../docs/clientContracts.md)。

以脚手架源码（`packages/toolScaffold/index.ts` 与 `src/runtime.ts`）和现有工具（纯服务端参考 `packages/tools/webFetch`，带 Vue 组件参考 `packages/tools/askUser`）为准。旧 `github` 字段已移除、不兼容。

目录结构：

```text
packages/tools/exampleTool/
  build.ts
  package.json
  tsconfig.json
  readme.md          7 个章节，见 docs/pluginSpecification.md 第 11 节
  src/index.ts       默认导出 ToolPlugin
  src/exampleCard.vue    可选，对话卡片组件
```

纯服务端工具的 `package.json`（`typecheck` 用 `tsc`，`tsconfig.base.json` 已开启 `noEmit`）：

```json
{
  "name": "@coda/tool-example",
  "version": "0.0.1",
  "license": "MIT",
  "private": true,
  "type": "module",
  "scripts": {
    "build": "bun build.ts",
    "typecheck": "tsc"
  },
  "dependencies": {
    "zod": "^4.6.2"
  },
  "devDependencies": {
    "@coda/tools-scaffold": "workspace:*"
  }
}
```

带 Vue 组件（`components` 或 `configComponent`）的工具改用 `vue-tsc`，并声明宿主提供的前端依赖：

```json
{
  "name": "@coda/tool-example",
  "version": "0.0.1",
  "license": "MIT",
  "private": true,
  "type": "module",
  "scripts": {
    "build": "bun build.ts",
    "typecheck": "vue-tsc --noEmit"
  },
  "dependencies": {
    "zod": "^4.6.2"
  },
  "peerDependencies": {
    "vue": "^3.5.42",
    "element-plus": "^2.14.5"
  },
  "devDependencies": {
    "@coda/tools-scaffold": "workspace:*",
    "typescript": "~6.0.3",
    "vue-tsc": "^3.3.11"
  }
}
```

`tsconfig.json`（仓库根目录只有 `tsconfig.base.json`；纯服务端工具删去 `compilerOptions` 一行）：

```json
{
  "extends": "../../../tsconfig.base.json",
  "compilerOptions": { "lib": ["ESNext", "DOM"] },
  "include": ["build.ts", "src"]
}
```

`src/index.ts`：用 Zod 校验配置与参数，参数 Schema 用 `z.toJSONSchema(schema, { io: "input", target: "draft-07" })` 生成，`execute` 返回 `{ content, details }`：

```ts
import { z } from "zod";
import type { ToolDefinition, ToolPlugin } from "@coda/tools-scaffold/runtime";

const configSchema = z.object({
  apiKey: z.string().default(""),
}).strict();
const argsSchema = z.object({
  text: z.string().min(1).max(2000).describe("要处理的文本"),
}).strict();

const plugin: ToolPlugin = {
  validateConfig: config => configSchema.parse(config),
  createTools(context) {
    const config = configSchema.parse(context.config);
    const tool: ToolDefinition = {
      name: "exampleTool",
      label: "示例工具",
      description: "处理一段文本并返回结果。",
      promptSnippet: "需要处理文本时使用 exampleTool。",
      parameters: z.toJSONSchema(argsSchema, { io: "input", target: "draft-07" }),
      async execute(_id, params, signal) {
        signal?.throwIfAborted();
        const { text } = argsSchema.parse(params);
        return {
          content: [{ type: "text", text: `已处理：${text}` }],
          details: { length: text.length, configured: config.apiKey !== "" },
        };
      },
    };
    return [tool];
  },
};

export default plugin;
```

`ToolPlugin` 还可实现 `manage(action, input, context)`（配置面板的管理动作）与 `dispose()`（卸载或重载时释放连接）；`context` 可用能力见 `src/runtime.ts` 的 `ToolContext`。工具名（`ToolDefinition.name`）可与插件名不同，一个插件可返回多个工具。

```ts
// build.ts
import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "exampleTool",
  displayName: "示例工具",
  description: "在桌面后端执行示例操作并返回结构化结果。",
  prompt: "使用 exampleTool 执行示例任务。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  components: { exampleTool: "src/exampleCard.vue" },
  configComponent: "src/configPanel.vue",
  configRules: [{
    type: "input",
    field: "apiKey",
    title: "API Key",
    value: "",
    sensitive: true,
    props: { type: "password", showPassword: true },
  }],
}, import.meta.url);
```

构建后写入 `build/tools/exampleTool.tool.js` 首行的元数据格式：

```js
/*! codaTool:{"schemaVersion":1,"type":"tool","apiVersion":1,"displayName":"示例工具","description":"在桌面后端执行示例操作并返回结构化结果。","version":"0.0.1","author":"Coda Bot","repository":"https:\u002f\u002fgithub.com\u002fZASENJC\u002fcodabot","license":"MIT","readme":"# 示例工具\n...","name":"exampleTool","prompt":"使用 exampleTool 执行示例任务。","components":["exampleTool"],"configComponent":true,"configRules":[{"type":"input","field":"apiKey","title":"API Key","value":"","sensitive":true,"props":{"type":"password","showPassword":true}}]} */
```

在工具包目录执行 `bun run build`，只输出 `build/tools/<name>.tool.js`。开发时在根目录执行 `bun run dev:plugins`，或以 `NODE_ENV=dev` 构建工具，才复制同步到 `data/tools/`（若 `createToolConfig` 设置 `defaultInstalled: false`，仅在 `data/tools/<name>.tool.js` 已安装时同步更新，不会自动安装）。Pi 工具构造函数由宿主的 `context.sdk` 注入；`zod` 由 Server 共享，其余运行依赖随插件打包。单包构建保留其他工具的已有产物。

`import { z } from "zod"` 无需修改：构建时将 `zod` 转为外部模块 `coda:tool-zod`，Server 在加载工具前通过 Bun 虚拟模块提供完整的 Zod 4 导出。仅共享精确的 `zod` 导入，子路径仍随工具打包。共享 Zod 只影响运行时依赖，不影响清单校验：任何工具都必须带现行格式的首行清单才能加载。

新增工具后还需完成宿主登记，清单见 [`docs/pluginSpecification.md`](../../docs/pluginSpecification.md) 第 12 节。

在仓库根目录运行 `bun run build:tools` 会清空 `build/tools` 后构建全部工具，不改动 `data/tools`；`dev:desktop` 会先执行 `dev:plugins` 同步开发产物。在“设置 → 插件”中安装内置可选工具或本地 `.tool.js`、启停、卸载或编辑配置；配置写入 `data/settings.json` 的 `toolConfigs`，下一次发送消息时生效。桌面启动时通过 `initializeBundled` 和 `data/tools/bundled.json` 哈希同步内置工具（登记在 `optionalBundledTools` 中的可选工具在未安装时跳过默认写入，仅在插件列表中按需安装）；用户卸载工具时会写入 `<name>.removed` 标记，后续启动和更新不会自动恢复已卸载的工具。非强制覆盖安装已存在的同名工具时，必须提供高于已安装版本的严格 SemVer，否则返回 HTTP `409`。

文件首行 `/*! codaTool:<JSON> */` 包含由 `pluginHeader("tool", metadata)` 生成的 `ToolMetadata`（含 `schemaVersion: 1`、`type: "tool"`、`apiVersion: 1`、公共清单字段与工具专属字段），随单个 `.tool.js` 文件安装和分享。服务端通过 `parseToolMetadata(source, name)` 只解析首行注释而不执行插件脚本；不提供无头部或旧版格式兼容层，缺失或损坏的文件头、或者高于宿主支持版本的 `schemaVersion`/`apiVersion` 均抛出 `PluginManifestError`（HTTP `400`），在已安装列表中通过 `loadError` 显示原因。详情见 [`docs/pluginSpecification.md`](../../docs/pluginSpecification.md)。

`configRules` 直接使用 `@form-create/element-ui` 的 `Rule[]`，与节点和扩展配置使用相同格式；`type`、`field`、`title`、`value`、`props`、`options`、`validate` 等遵循库的原生规则。`field` 对应配置属性，`value` 为默认值。规则以 JSON 写入元数据，最多 100 项，不能包含函数或其它非 JSON 值。声明 `sensitive: true` 或 `props.type === "password"` 的规则字段（含 `children` 与 `control[].rule`），以及键名匹配 `cookie`、`token`、`apiKey`、`password`、`secret` 等的字段，在对外 MCP 与管理操作输出中统一由 `redactSecrets` 脱敏为 `"[REDACTED]"`。前端共用配置弹窗，通过 `<form-create>` 渲染，并使用 `copyRules` 隔离表单修改。插件必须在 `validateConfig` 中校验配置，不能仅依赖前端表单限制。

配置 `components` 时，构建器使用 Vite 编译 Vue 组件，第二行 `/*! codaToolClient:<JSON> */` 保存独立 UMD 代码及 CSS，元数据只保存组件对应的工具名称。`config` 是保留名称，不可用作聊天组件键。可用 `configComponent: "src/config.vue"` 声明配置界面，元数据的同名布尔值默认为 false，配置界面不进入 `components` 列表。组件必须显式导入所用 UI 组件与样式，不依赖 web 自动导入；Vue、Element Plus、Axios 和 form-create 复用 `codaToolHost` 的宿主实例。其余客户端依赖随组件打包，不生成安装包外的资源文件。

`/api/tools/renderers` 仅列出已启用的组件映射及内容版本地址，`/api/tools/client` 只下发对应浏览器代码与样式，不执行或暴露服务端入口、配置和密钥。web 使用 `@coda/tools-scaffold/client` 的 `loadToolComponent(tool.name)`，统一向组件传入 `{ tool: ToolCall, directory?: string }`；无组件时展示普通工具消息，加载失败时提示用户停止后重试。历史消息可能只有 `args/result`，组件不能假定一定存在实时交互信息。`askUser` 的回答、跳过和历史展示均由包内 `src/questionCard.vue` 维护，web 不导入该组件。
`CanvasToolCall`、`QuestionAnswer`、`QuestionField`、`QuestionRequest`、`ToolCall` 定义在 `@coda/contracts/agent/toolCalls`，并由 `@coda/tools-scaffold/runtime` 重新导出。

配置组件接收 `modelValue`、`disabled`、`callAction(action, input?)`，通过 `update:modelValue` 更新草稿，宿主保存按钮提交草稿；组件可选暴露 `prepareClose()` 供宿主在保存或关闭弹窗前等待在途管理请求收尾并清理临时状态。`callAction` 调用本机 `/api/tools/action` 并按插件串行执行，插件可实现 `manage(action, input, context)` 短时返回，耗时准备留在插件后台。管理上下文只提供该插件的已校验 `config`、`dataDirectory`、请求中断 `signal` 和 `saveConfig(config)`；后者校验并持久化配置，不销毁当前实例。`dispose()` 可用于释放后台资源，保存、禁用、卸载和替换时调用；插件目录 `data/toolData/<name>` 保留。浏览器可通过 `loadToolConfigComponent(pluginName)` 按版本加载配置组件。

`createTools(context)` 返回 Pi 的工具定义数组，一个插件可提供多个工具。全局工具的 `context.dataDirectory` 指向同一个插件专属目录；团队工具可不提供此字段。宿主传入当前工作区 `cwd`、仅属于该工具且已校验的配置 `config`、统一文件能力 `files`，以及 Pi SDK 工具构造函数。不传入应用全局设置或其他工具的配置；工具需要的密钥通过自身配置项填写。工作区文件插件通过宿主方法限制路径；只读模式只注册 `read` 与 `ls`。

`context.files` 提供 `readFile`、`access`、`stat`、`readdir`、`detectImageMimeType`、`writeFile`、`mkdir`、`rename`、`remove` 和 `copyFile`，全部接入宿主的统一文件层。读取方法第二个参数 `readOnly=true` 时额外允许读取全局技能目录；写入始终限制在当前工作区。`writeFile(path, content, exclusive?)` 原子保存，`exclusive=true` 禁止覆盖；`mkdir(path, recursive?)` 和 `remove(path, recursive?)` 默认不递归；`rename` 禁止覆盖已有目标；`copyFile(path, target, exclusive?)` 默认允许覆盖。旧 `resolvePath`、`writeFile` 入口继续保留，新工具使用 `files`，避免直接导入文件 API 或把文件层实现打入插件。已有直接调用系统 API 的旧工具需要更新其源码后重新构建。

`context.skills` 提供统一的技能扫描、读取、新建和修改，复用宿主的 SDK 扫描与文件落盘。`skillOperator` 据此操作工作区 `skill/` 和全局 `data/skills/`，无需把 Pi SDK 打入工具。读取、新建、修改默认开启，可在工具配置中分别关闭；目录查询始终保留，普通工作区文件的写入范围不因此扩大。

`await context.asr.transcribe(path, { lang?, signal? })` 将工作区音频识别为文本，`path` 支持工作区内的相对路径或绝对路径，默认语言为 `zh-CN`。音频不能为空且不能超过 100 MB。优先直接调用执行设备服务端已就绪的本机系统转写（SpeechAnalyzer）或 Whisper 引擎；只有自动模式且本机能力不可用、同时当前轮次连接了工作台时才回退到浏览器识别。`packages/tools/ffmpeg` 通过 `transcribeAudio` 工具将此能力统一提供给 Coda、内置 Agent 与对外 MCP。本机引擎限制 20 分钟音频和 10 分钟处理时间，浏览器沿用 30 秒无响应/播放停滞与 15 秒收尾超时。停止整轮对话或切换工作区会取消对应请求；浏览器原生识别可能使用其供应商的在线服务，不能视为离线识别。

工具的浏览器组件可从 `@coda/tools-scaffold/client` 导入 `createBrowserAsr`、`isBrowserAsrSupported`、`isBrowserAudioAsrSupported`、`transcribeBrowserAudio` 及相关类型，直接复用 `@coda/asr`。这些浏览器函数不从服务端 `runtime` 入口导出。

`await context.ffmpeg(signal?)` 获取绑定 `context.cwd` 的原生 `@renmu/fluent-ffmpeg` 工厂，全局工具和团队私有工具均可使用；工具无需打包执行库。Coda 模式绑定当前助手的 `cd-<uuid>` 专属目录，与 `context.files` 默认读写位置一致；Work 模式绑定工程目录。工厂构造参数、链式方法、事件、流、`.run()`、`.save()`、`.pipe()`、`.clone()` 和 `ffprobe` 回调均沿用原生 API，不再记录 JSON 计划。

```ts
const ffmpeg = await context.ffmpeg(signal);
await new Promise<void>((resolve, reject) => {
  ffmpeg("assets/first.mp4")
    .input("assets/second.mp4")
    .complexFilter("[0:v][1:v]hstack=inputs=2[video]")
    .outputOptions("-map [video]")
    .videoCodec("libx264")
    .on("error", reject)
    .on("end", () => resolve())
    .save("assets/sideBySide.mp4");
});

ffmpeg.ffprobe("assets/first.mp4", (error, data) => {
  // 按原生回调处理错误和媒体信息。
});
```

显式文件路径可以是工作区相对路径或工作区内的绝对路径；原型检查覆盖输入、输出及其别名、截图目录、预设文件和克隆实例，并检查符号链接及待创建路径的已有父目录。原生输入输出流保持原样。FFmpeg 参数、滤镜、媒体清单中的间接文件访问不另做解析，**这些能力只供可信代码使用，不是文件系统沙箱**；也不隔离其他进程在检查后替换目录的竞态。

输出覆盖、超时、事件和错误处理沿用原生库，调用方负责使用新文件名保护素材。`signal` 仅取消工厂准备阶段；运行中的命令由调用方监听取消并调用 `command.kill("SIGKILL")`，同时处理启动前已取消的情况和监听器清理。入口按需检查 FFmpeg/FFprobe，缺失时仍通知前端下载并抛出 `FfmpegRequiredError`；不自动安装或重试。

工具不再使用 `convert`、配置回调或 JSON plan。`FfmpegFactory`、`FfmpegCommand`、`FfprobeData` 从 `@coda/ffmpeg/types` 和 `@coda/tools-scaffold/runtime` 导出，直接复用原生类型。浏览器节点通过 `await useNode().ffmpeg(signal?)` 使用对应的文件型链式 API，由 HTTP 事件流交给同一宿主执行，具体边界见 `packages/nodeScaffold/readme.md`。

工具包的静态提示词在 `build.ts` 的 `createToolConfig({ ..., prompt: "工具操作规则", configRules: [...] }, import.meta.url)` 中声明。`prompt` 为可选字符串，最多 20000 个字符，支持多行文本；未声明时默认为空字符串 `""`。

`src/index.ts` 返回的工具定义保留 `promptSnippet` 简短用途说明；`promptGuidelines` 用于根据 `context.config` 和运行上下文生成的动态规则，例如只读模式、当前工作台 ID。扩展 SDK 工具时追加原有 `promptGuidelines`，不要覆盖其规则。

宿主把包级 `prompt` 与运行时 `promptGuidelines` 合并，Agent 仅汇总本轮实际加载工具的摘要与规则，并对相同文本去重；一个工具包提供多个工具时，包级提示词只出现一次。工具被禁用或因缺少上下文返回空数组时，其规则不会进入系统提示词。新增工具不需要修改 `apps/desktop/server/src/agent/runtime/prompt.ts`。

现有内置工具插件（详见 [`packages/tools/readme.md`](../tools/readme.md) 与各子包 `readme.md`）：

- `askUser`：提问器，通过 `context.question.ask` 一次发送一个或多个问题，支持单选/多选选项（`multiple` 与 `defaultValue`）或最多 12 项动态表单字段（含字段级 `defaultValue`），等待用户回答或明确跳过后继续执行。
- `assetOperator`：全局资产管理，通过 `list`/`read`/`create`/`update`/`mkdir`/`move`/`delete`/`import` 查询、读取和维护全局素材库，或将素材复制到当前工作区，支持只读模式。
- `biliEyes`：B 站冲浪，支持扫码登录管理、个性化推荐流、全站热门、分区排行榜、WBI 搜索、视频详情、弹幕热力分析、CC/AI 字幕文稿提取、评论读取、UP 主投稿查询与关键帧截取。
- `browser`：网页浏览器，操作本机独立 Chrome 或 Edge 并在对话卡片中实时预览与交互。
- `canvas`：工作台操作，通过 `context.canvas` 提供 `getCanvas`、`findCanvasNodes`、`getCanvasNodes`、`getCanvasEdges`、`getNodeTools`、`addCanvas`、`switchCanvas`、`renameCanvas`、`addNode`、`deleteNodes`、`moveNodes`、`renameNodes`、`connectNodes`、`deleteEdges`、`selectNodes`、`arrangeCanvas`、`fitCanvas` 与 `nodeTools`。
- `ffmpeg`：FFmpeg 媒体处理，提供 `ffprobe`、`ffmpeg` 与 `transcribeAudio`。
- `fishPet`：大肥鱼桌宠，提供伴侣状态联动、Token 投喂升级、互动、台词气泡、对话卡片与本地透明角色桌宠窗口（由 `initializeBundled` 的 `disabledOnFirstInstall` 在首次安装且无记录时默认写入 `fishPet.disabled`）。
- `mediaGeneration`：媒体生成，查询已配置媒体模型并生成图片、视频、音频或操作音乐任务保存到当前工作区。
- `pluginBuilder`：插件构建器，支持 `action: inspect/build/install` 在对话内按 Coda 插件规范构建、静态与干跑校验、打包并可选安装工具插件（`.tool.js`）或流程化技能包（`SKILL.md` + `.skill.zip`），同时在工作区 `plugins/<name>/` 保留完整源码与产物包。
- `qqOfficial`：QQ 官方机器人，连接 QQ 开放平台官方机器人（支持手机 QQ 扫码登录授权或填写 `AppID` + `AppSecret`），通过官方 WebSocket 网关与 API v2 收发群聊、单聊与频道消息。
- `skillOperator`：通过 `action: list/read/create/update` 聚合技能目录与读写，支持按 `name`、`scope`、技能相对 `path` 操作正文及资料。默认同名工作区技能优先；新建默认工作区，`SKILL.md` 校验名称和描述，新建不覆盖、修改只针对已有文件。启用后由此工具按需查询目录，保留 `/skill:名称` 调用。
- `webFetch`：读取网页，使用 Bun 原生 fetch 读取公开网页、文本与 JSON（最多 5 次重定向、2 MiB 响应正文）。
- `webSearch`：联网搜索，默认使用免密钥的 DuckDuckGo，可配置切换 DeepSeek 或 Tavily。
- `workspace`：工作区文件，提供 `read`、`write`、`edit`、`ls` 与 `downloadImage`，可开启只读模式。

工具插件是可信的服务端代码，导入后拥有服务器进程权限，**不是沙箱**。`context.resolvePath` 等方法限制现有工作区工具的行为，不能阻止第三方插件自行调用系统 API。仅安装可信来源的工具文件。
