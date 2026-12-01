# 工具插件脚手架

`packages/toolScaffold` 提供工具插件的构建入口（支持桌面 v2 与 Android v1 双轨打包）、共享类型与浏览器组件加载器，`packages/tools/<name>` 保存各内置工具包。完整的清单契约、C1 宿主能力门禁、沙箱配额与宿主登记唯一以 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 为准。

每个工具包包含：

- **桌面 v2 入口（主线启用）**：`buildV2.ts` 调用 `createToolConfig({ name, entry: "src/v2.ts", outDir: "../../../build/toolsV2", capabilities, ... }, import.meta.url)`，输出首行含 `schemaVersion: 2, apiVersion: 2, backend: "esm"` 的单一内联 ESM 包至 `build/toolsV2/<name>.tool.js`（运行数据目录 `data/toolsV2/`）。`src/v2.ts` 默认导出 `ToolPluginV2`，后端**唯一允许的外部导入为 `@coda/host`**，在桌面 `crates/codaPluginHost` 的 QuickJS 沙箱中受 `crates/codaHost` 门禁运行；桌面端已停用 v1 工具插件。
- **Android v1 兼容入口**：`build.ts` 调用 `createToolConfig(config, import.meta.url)`（不传 `capabilities`），输出 `schemaVersion: 1, apiVersion: 1` 的 `build/tools/<name>.tool.js`（仅保留给 Android Bun 运行）。`src/index.ts` 默认导出 `ToolPlugin`。
- **公共声明与组件**：声明 `name`、`displayName`、`description`（必填，最多 4000 字符）、可选 `author`（最多 100 字符）、可选无凭据 `https://` `repository`（最多 2048 字符）、可选静态 `prompt`（最多 20000 字符）、`configRules`（最多 100 项）、可选对话卡片映射 `components` 与配置面板 `configComponent`。工具禁止声明 `environments`（固定 `["desktop"]`）。同目录 `readme.md`（7 个标准章节）自动内联，`version`（严格 SemVer 2.0.0）与 `license` 自动读取自子包 `package.json`。

## 最小可运行模板

以脚手架源码（`packages/toolScaffold/index.ts` 与 `src/runtime.ts`）和现有工具（纯后端参考 `packages/tools/webFetch` 的 `src/v2.ts` + `buildV2.ts`，带 Vue 组件参考 `packages/tools/askUser`）为准。旧 `github` 字段已移除、不兼容。

目录结构：

```text
packages/tools/exampleTool/
  buildV2.ts         桌面 v2 构建入口（声明 capabilities）
  src/v2.ts          默认导出 ToolPluginV2（仅用 @coda/host 与纯 JS）
  build.ts           Android v1 兼容构建入口
  src/index.ts       Android v1 默认导出 ToolPlugin
  package.json       含 "build" 与 "build:v2" 脚本
  tsconfig.json
  readme.md          7 个标准章节，见 docs/developerWhitepaper.md 第 5.3 节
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

新增工具后还需完成宿主登记，清单见 [`docs/developerWhitepaper.md` 第 6 章](../../docs/developerWhitepaper.md#6-宿主登记清单与交付验证流程)。

在仓库根目录运行 `bun run build:tools` 会清空 `build/tools` 与 `build/toolsV2` 后同时构建全部工具的 v1 与 v2 产物，不改动 `data/`；`bun run dev:plugins`（`dev:desktop` 前置）同步构建 v1 与 v2 开发产物。桌面端以 `data/toolsV2/` 为唯一启用事实源（启动时经 Rust `syncBundledV2` 同步随包 `app/toolsV2/`，兼容 `.removed`、`disabledOnFirstInstall` 与 `optionalBundledTools`）；Android 端读取 `data/tools/`。非强制覆盖安装同名工具时必须提供高于已安装版本的严格 SemVer，否则返回 HTTP `409`。

文件首行 `/*! codaTool:<JSON> */` 包含由 `pluginHeader("tool", metadata)` 生成的清单（v2 为 `schemaVersion: 2, apiVersion: 2, backend: "esm", capabilities`，v1 为 `1 / 1`），随单个 `.tool.js` 文件安装和分享。宿主只解析首行注释而不执行插件脚本；缺失或损坏的文件头、或高于宿主上限的 `schemaVersion`/`apiVersion` 均抛出 `PluginManifestError`（HTTP `400`），在已安装列表中通过 `loadError` 显示原因。详情见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

`configRules` 直接使用 `@form-create/element-ui` 的 `Rule[]`，与节点和扩展配置使用相同格式；`type`、`field`、`title`、`value`、`props`、`options`、`validate` 等遵循库的原生规则。`field` 对应配置属性，`value` 为默认值。规则以 JSON 写入元数据，最多 100 项，不能包含函数或其它非 JSON 值。声明 `sensitive: true` 或 `props.type === "password"` 的规则字段（含 `children` 与 `control[].rule`），以及键名匹配 `cookie`、`token`、`apiKey`、`password`、`secret` 等的字段，在对外 MCP 与管理操作输出中统一由 `redactSecrets` 脱敏为 `"[REDACTED]"`。前端共用配置弹窗，通过 `<form-create>` 渲染，并使用 `copyRules` 隔离表单修改。插件必须在 `validateConfig` 中校验配置，不能仅依赖前端表单限制。

配置 `components` 时，构建器使用 Vite 编译 Vue 组件，第二行 `/*! codaToolClient:<JSON> */` 保存独立 UMD 代码及 CSS，元数据只保存组件对应的工具名称。`config` 是保留名称，不可用作聊天组件键。可用 `configComponent: "src/config.vue"` 声明配置界面，元数据的同名布尔值默认为 false，配置界面不进入 `components` 列表。组件必须显式导入所用 UI 组件与样式，不依赖 web 自动导入；Vue、Element Plus、Axios 和 form-create 复用 `codaToolHost` 的宿主实例。其余客户端依赖随组件打包，不生成安装包外的资源文件。

`/api/tools/renderers` 仅列出已启用的组件映射及内容版本地址，`/api/tools/client` 只下发对应浏览器代码与样式，不执行或暴露服务端入口、配置和密钥。web 使用 `@coda/tools-scaffold/client` 的 `loadToolComponent(tool.name)`，统一向组件传入 `{ tool: ToolCall, directory?: string }`；无组件时展示普通工具消息，加载失败时提示用户停止后重试。历史消息可能只有 `args/result`，组件不能假定一定存在实时交互信息。`askUser` 的回答、跳过和历史展示均由包内 `src/questionCard.vue` 维护，web 不导入该组件。
`CanvasToolCall`、`QuestionAnswer`、`QuestionField`、`QuestionRequest`、`ToolCall` 定义在 `@coda/contracts/agent/toolCalls`，并由 `@coda/tools-scaffold/runtime` 重新导出。

配置组件接收 `modelValue`、`disabled`、`callAction(action, input?)`，通过 `update:modelValue` 更新草稿，宿主保存按钮提交草稿；组件可选暴露 `prepareClose()` 供宿主在保存或关闭弹窗前等待在途管理请求收尾并清理临时状态。`callAction` 调用本机 `/api/tools/action` 并按插件串行执行，插件可实现 `manage(action, input, context)` 短时返回，耗时准备留在插件后台。管理上下文只提供该插件的已校验 `config`、`dataDirectory`、请求中断 `signal` 和 `saveConfig(config)`；后者校验并持久化配置，不销毁当前实例。`dispose()` 可用于释放后台资源，保存、禁用、卸载和替换时调用；插件目录 `data/toolData/<name>` 保留。浏览器可通过 `loadToolConfigComponent(pluginName)` 按版本加载配置组件。

`createTools(context)` 返回脚手架的 `ToolDefinition[]`，也支持异步返回，一个插件可提供多个工具。全局工具的 `context.dataDirectory` 指向同一个插件专属目录；团队工具可不提供此字段。宿主传入当前工作区 `cwd`、仅属于该工具且已校验的配置 `config`、统一文件能力 `files`，以及实现 `ToolSdk` 的 `context.sdk`。不传入应用全局设置或其他工具的配置；工具需要的密钥通过自身配置项填写。工作区文件插件通过宿主方法限制路径；只读模式只注册 `read` 与 `ls`。

`context.files` 提供 `readFile`、`access`、`stat`、`readdir`、`detectImageMimeType`、`writeFile`、`mkdir`、`rename`、`remove` 和 `copyFile`，全部接入宿主的统一文件层。读取方法第二个参数 `readOnly=true` 时额外允许读取全局技能目录；写入始终限制在当前工作区。`writeFile(path, content, exclusive?)` 原子保存，`exclusive=true` 禁止覆盖；`mkdir(path, recursive?)` 和 `remove(path, recursive?)` 默认不递归；`rename` 禁止覆盖已有目标；`copyFile(path, target, exclusive?)` 默认允许覆盖。旧 `resolvePath`、`writeFile` 入口继续保留，新工具使用 `files`，避免直接导入文件 API 或把文件层实现打入插件。已有直接调用系统 API 的旧工具需要更新其源码后重新构建。

`context.skills` 提供统一的技能扫描、读取、新建和修改，复用宿主的技能发现与文件读写。`skillOperator` 据此操作工作区 `skill/` 和全局 `data/skills/`。读取、新建、修改默认开启，可在工具配置中分别关闭；目录查询始终保留，普通工作区文件的写入范围不因此扩大。

`await context.asr.transcribe(path, { lang?, signal? })` 将工作区音频识别为文本，`path` 支持工作区内的相对路径或绝对路径，默认语言为 `zh-CN`。音频不能为空且不能超过 100 MB。优先直接调用执行设备服务端已就绪的本机系统转写（SpeechAnalyzer）或 Whisper 引擎；只有自动模式且本机能力不可用、同时当前轮次连接了工作台时才回退到浏览器识别。`packages/tools/ffmpeg` 通过 `transcribeAudio` 工具将此能力统一提供给 Coda、内置 Agent 与对外 MCP。本机引擎限制 20 分钟音频和 10 分钟处理时间，浏览器沿用 30 秒无响应/播放停滞与 15 秒收尾超时。停止整轮对话或切换工作区会取消对应请求；浏览器原生识别可能使用其供应商的在线服务，不能视为离线识别。

工具的浏览器组件可从 `@coda/tools-scaffold/client` 导入 `createBrowserAsr`、`isBrowserAsrSupported`、`isBrowserAudioAsrSupported`、`transcribeBrowserAudio` 及相关类型，直接复用 `@coda/asr`。这些浏览器函数不从服务端 `runtime` 入口导出。

`await context.ffmpeg(signal?)` 获取绑定 `context.cwd` 的原生 `@renmu/fluent-ffmpeg` 工厂，全局工具和团队私有工具均可使用；工具无需打包执行库。在 Coda 中绑定当前助手的 `cd-<uuid>` 专属目录，与 `context.files` 默认读写位置一致；在 Work 中绑定工程目录。工厂构造参数、链式方法、事件、流、`.run()`、`.save()`、`.pipe()`、`.clone()` 和 `ffprobe` 回调均沿用原生 API，不再记录 JSON 计划。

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
- `fishPet`：大肥鱼桌宠，提供伴侣状态联动、Token 投喂升级、互动、台词气泡、对话卡片与本地透明角色桌宠窗口（首次安装且无记录时默认写入 `fishPet.disabled`）。
- `mailbox`：邮箱收件提醒，支持 Microsoft Outlook / Google Gmail OAuth 授权连接并绑定默认 Coda 私聊投递提醒。
- `mediaGeneration`：媒体生成，查询已配置媒体模型并生成图片、视频、音频或操作音乐任务保存到当前工作区。
- `pluginBuilder`：插件构建器，支持 `action: inspect/build/install` 在对话内按 Coda 插件规范构建、静态与干跑校验、打包并可选安装工具插件（`.tool.js`）或流程化技能包（`SKILL.md` + `.skill.zip`），同时在工作区 `plugins/<name>/` 保留完整源码与产物包。
- `qqOfficial`：QQ 官方机器人，连接 QQ 开放平台官方机器人（支持手机 QQ 扫码登录授权或填写 `AppID` + `AppSecret`），通过官方 WebSocket 网关与 API v2 收发群聊、单聊与频道消息。
- `skillOperator`：通过 `action: list/read/create/update` 聚合技能目录与读写，支持按 `name`、`scope`、技能相对 `path` 操作正文及资料。默认同名工作区技能优先；新建默认工作区，`SKILL.md` 校验名称和描述，新建不覆盖、修改只针对已有文件。启用后由此工具按需查询目录，保留 `/skill:名称` 调用。
- `webFetch`：读取网页，提取公开网页、文本与 JSON 静态正文（桌面 v2 仅限公网 HTTPS 且禁重定向）。
- `webSearch`：联网搜索，默认使用免密钥的 DuckDuckGo，可配置切换 DeepSeek 或 Tavily。
- `workspace`：工作区文件，提供 `read`、`write`、`edit`、`ls`、`glob`、`grep` 与 `downloadImage`，可开启只读模式。

安全边界说明：桌面 v2 工具在 `crates/codaPluginHost` 的受限 QuickJS 运行时内执行，所有副作用受 `crates/codaHost` 的 C1 能力交集与主人授权约束（仍不属于操作系统内核级隔离沙箱）；Android v1 工具直接在 Bun 进程内加载，拥有进程级权限。只安装可信来源或经审查确认能力范围的插件。
