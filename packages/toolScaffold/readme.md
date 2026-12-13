# 工具插件脚手架

`packages/toolScaffold` 提供 v2 工具插件（`ToolPluginV2`）的类型声明、过渡期构建入口与自定义插件浏览器组件回退加载器（`@coda/tools-scaffold/client`）。

> **职责边界**：客户端**内置工具**组全部在 `crates/codaRuntime/src/builtinTools/` 原生 Rust 实现，专属 `.vue` 卡片、浮窗与配置面板放在 `apps/desktop/web/src/components/builtinTools/` 按需懒加载（**严禁在 `packages/tools/*` 新建 TS 内置工具包**）。本包专用于用户自定义/第三方 v2 工具插件类型声明、独立 `.tool.js` 构建与客户端渲染回退加载。完整的清单契约、原生内置工具安全对齐、C1 宿主能力门禁与宿主登记唯一以 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 为准。

每个自定义工具插件包包含：

- **v2 入口**：`buildV2.ts` 调用 `createToolConfig({ name, entry: "src/v2.ts", outDir: "...", capabilities, ... }, import.meta.url)`，输出首行含 `schemaVersion: 2, apiVersion: 2, backend: "esm"` 的单一内联 ESM 包 `<name>.tool.js`（安装至用户数据目录 `<data>/toolsV2/`）；旧版 v1 工具插件入口（`build.ts`、`src/index.ts`、`build/tools/`）已全部退役移除。`src/v2.ts` 默认导出 `ToolPluginV2`，后端**唯一允许的外部导入为 `@coda/host`**，在桌面 `crates/codaPluginHost` 的 QuickJS 沙箱中受 `crates/codaHost` 门禁运行。
- **公共声明与组件**：声明 `name`、`displayName`、`description`（必填，最多 4000 字符）、可选 `author`（最多 100 字符）、可选无凭据 `https://` `repository`（最多 2048 字符）、可选静态 `prompt`（最多 20000 字符）、`configRules`（最多 100 项）、可选对话卡片映射 `components` 与配置面板 `configComponent`。工具禁止声明 `environments`（固定 `["desktop"]`）。同目录 `readme.md`（7 个标准章节）自动内联，`version`（严格 SemVer 2.0.0）与 `license` 自动读取自子包 `package.json`。

## 最小可运行模板

以脚手架源码（`packages/toolScaffold/index.ts`、`src/backend.ts` 与 `src/runtime.ts`）为准。旧 `github` 字段已移除、不兼容。

目录结构（自定义插件示例）：

```text
exampleTool/
  buildV2.ts         v2 构建入口（声明 capabilities）
  src/v2.ts          默认导出 ToolPluginV2（仅用 @coda/host 与纯 JS）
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
    "build": "bun buildV2.ts",
    "build:v2": "bun buildV2.ts",
    "typecheck": "tsc"
  },
  "dependencies": {
    "@coda/host": "workspace:*"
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
    "build": "bun buildV2.ts",
    "build:v2": "bun buildV2.ts",
    "typecheck": "vue-tsc --noEmit"
  },
  "dependencies": {
    "@coda/host": "workspace:*"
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
  "include": ["buildV2.ts", "src"]
}
```

`src/v2.ts`：默认导出 `ToolPluginV2`（QuickJS 内运行，不导入 `zod` 或 `node:*` / `bun:*`，参数使用 Draft-07 JSON Schema，I/O 通过 `@coda/host` 的 `call` 执行）：

```ts
import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

const plugin: ToolPluginV2 = {
  validateConfig: config => ({
    prefix: typeof config.prefix === "string" ? config.prefix.trim() : "",
  }),
  createTools({ config }) {
    const prefix = typeof config.prefix === "string" ? config.prefix : "";
    return [{
      name: "exampleTool",
      description: "处理一段文本并返回结果。",
      parameters: {
        type: "object",
        properties: { text: { type: "string", minLength: 1, maxLength: 2000 } },
        required: ["text"],
        additionalProperties: false,
      },
      async execute(args, signal) {
        signal.throwIfAborted();
        const text = String(args.text ?? "");
        const result = await call("kv.get", { key: "example" }, signal);
        return {
          content: [{ type: "text", text: `已处理：${prefix}${text}` }],
          details: { length: text.length, hasPrefix: prefix !== "", hasState: result.state === "found" },
        };
      },
    }];
  },
};

export default plugin;
```

`ToolPluginV2` 还可实现 `manage(action, input, signal)`（配置面板的管理动作）与 `dispose()`（卸载或重载时释放资源）。

```ts
// buildV2.ts（自定义第三方 v2 工具插件位于独立插件目录，不放在已退役的 packages/tools/ 下）
import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "exampleTool",
  entry: "src/v2.ts",
  outDir: "dist",
  capabilities: { kv: true },
  displayName: "示例工具",
  description: "在沙箱内执行示例操作并返回结构化结果。",
  prompt: "使用 exampleTool 执行示例任务。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  components: { exampleTool: "src/exampleCard.vue" },
  configComponent: "src/configPanel.vue",
  configRules: [{
    type: "input",
    field: "prefix",
    title: "输出前缀",
    value: "",
  }],
}, import.meta.url);
```

外部账号凭据或 API Key 不得经 `validateConfig` 落盘至普通 `toolConfigs`（`settings.json`），须经 C1 `secretStore.bind` 存入系统钥匙串并仅持有不透明 `handle`；`configRules` 的 `sensitive: true` 或密码框标记只控制 `redactSecrets` 脱敏输出（单独返回字段或拼入普通文本时标记不随值传递），不能替代钥匙串。脱敏范围与非主人限权见[白皮书第 4.4 节](../../docs/developerWhitepaper.md#44-错误码版本保护内置管理与脱敏规则)。

新增工具后还需完成宿主登记，清单见 [`docs/developerWhitepaper.md` 第 6 章](../../docs/developerWhitepaper.md#6-宿主登记清单与交付验证流程)。

在“设置 → 插件与 MCP”中导入本地零能力 `.tool.js`（声明非空 `capabilities` 如 `capabilities: { kv: true }` 的自定义工具插件直接经设置 HTTP 导入或 `coda://install` 会返回 HTTP `403`，须通过对话内 `pluginBuilder` 弹出主人能力授权卡确认后安装）、启停、卸载或编辑配置；配置写入 `data/settings.json` 的 `toolConfigs`，下一次发送消息时生效。自定义第三方工具插件安装于 `<data>/toolsV2/<name>.tool.js`（内置工具已原生编译进 `crates/codaRuntime/src/builtinTools/`，启动时 `reconcileStartup` 自动清理历史随包内置 `.tool.js` 残留并保留 `.disabled`/`.removed` 状态）。安装的 `403` / `409` 规则见[白皮书第 4.4 节](../../docs/developerWhitepaper.md#44-错误码版本保护内置管理与脱敏规则)。

文件首行 `/*! codaTool:<JSON> */` 包含由 `pluginHeader("tool", metadata)` 生成的清单（`schemaVersion: 2`、`type: "tool"`、`apiVersion: 2`、`backend: "esm"`、`capabilities`、公共清单字段与工具专属字段），随单个 `.tool.js` 文件安装和分享。宿主只解析首行注释而不执行插件脚本，文件头与 `400` 错误规则见[白皮书第 4.3 节](../../docs/developerWhitepaper.md#43-单行文件头与前端视图加载规范)与第 4.4 节。

`configRules` 直接使用 `@form-create/element-ui` 的 `Rule[]`，与节点和扩展配置使用相同格式；`type`、`field`、`title`、`value`、`props`、`options`、`validate` 等遵循库的原生规则。`field` 对应配置属性，`value` 为默认值。规则以 JSON 写入元数据，最多 100 项，不能包含函数或其它非 JSON 值。`children` 与 `control[].rule` 中的规则同样按 `sensitive` / 密码框标记脱敏，规则见上文。前端共用配置弹窗，通过 `<form-create>` 渲染，并使用 `copyRules` 隔离表单修改。插件必须在 `validateConfig` 中校验配置，不能仅依赖前端表单限制。

配置 `components` 时，构建器使用 Vite 编译 Vue 组件，第二行 `/*! codaToolClient:<JSON> */` 保存独立 UMD 代码及 CSS，元数据只保存组件对应的工具名称。`config` 是保留名称，不可用作聊天组件键。可用 `configComponent: "src/config.vue"` 声明配置界面，元数据的同名布尔值默认为 false，配置界面不进入 `components` 列表。组件必须显式导入所用 UI 组件与样式，不依赖 web 自动导入；Vue、Element Plus、Axios 和 form-create 复用 `codaToolHost` 的宿主实例。其余客户端依赖随组件打包，不生成安装包外的资源文件。

`/api/tools/renderers` 仅列出已启用的组件映射及内容版本地址，`/api/tools/client` 只下发对应浏览器 UMD 代码与样式，不执行或暴露服务端入口、配置和密钥。需要注意的是，前端 UMD 代码由客户端经 `<script src="/api/tools/client?...">` 直接加载进宿主页面 DOM 并以**宿主同源页面权限**执行（不在 QuickJS 沙箱内）；安装含前端卡片或配置界面的第三方插件前应先审阅其前端源码与构建产物。web 使用 `@coda/tools-scaffold/client` 的 `loadToolComponent(tool.name)`，统一向组件传入 `{ tool: ToolCall, directory?: string }`；无组件时展示普通工具消息，加载失败时提示用户停止后重试。历史消息可能只有 `args/result`，组件不能假定一定存在实时交互信息。内置 `askUser` 的回答、跳过和历史展示由 `apps/desktop/web/src/components/builtinTools/askUser/questionCard.vue` 维护。
`CanvasToolCall`、`QuestionAnswer`、`QuestionField`、`QuestionRequest`、`ToolCall` 定义在 `@coda/contracts/agent/toolCalls`，并由 `@coda/tools-scaffold/runtime` 重新导出。

配置组件接收 `modelValue`、`disabled`、`callAction(action, input?)`，通过 `update:modelValue` 更新草稿，宿主保存按钮提交草稿；组件可选暴露 `prepareClose()` 供宿主在保存或关闭弹窗前等待在途管理请求收尾并清理临时状态。`callAction` 调用本机 `/api/tools/action` 并按插件串行执行，插件可实现 `manage(action, input, signal)` 短时返回。`dispose()` 可用于释放后台资源，保存、禁用、卸载和替换时调用；插件目录 `data/toolData/<name>` 保留。浏览器可通过 `loadToolConfigComponent(pluginName)` 按版本加载配置组件。

工具的浏览器组件可从 `@coda/tools-scaffold/client` 导入 `createBrowserAsr`、`isBrowserAsrSupported`、`isBrowserAudioAsrSupported`、`transcribeBrowserAudio` 及相关类型，直接复用 `@coda/asr`。这些浏览器函数不从服务端 `runtime` 入口导出。

`FfmpegFactory`、`FfmpegCommand`、`FfprobeData` 从 `@coda/ffmpeg/types` 和 `@coda/tools-scaffold/runtime` 导出，供前端与节点复用类型。浏览器节点通过 `await useNode().ffmpeg(signal?)` 使用对应的文件型链式 API，由 HTTP 事件流交给同一宿主执行，具体边界见 `packages/nodeScaffold/readme.md`。

工具包的静态提示词在 `buildV2.ts` 的 `createToolConfig({ ..., prompt: "工具操作规则", configRules: [...] }, import.meta.url)` 中声明。`prompt` 为可选字符串，最多 20000 个字符，支持多行文本；未声明时默认为空字符串 `""`。宿主把包级 `prompt` 与工具描述合并后在回合中注入。

原生内置插件（在仓库根目录用 `bun run map --tools` 查询注册位置与编译特性，实现于 [`crates/codaRuntime/src/builtinTools/`](../../crates/codaRuntime/readme.md)，专属视图于 `apps/desktop/web/src/components/builtinTools/`，标识清单以 `packages/bot/src/index.ts` 的 `builtinToolPlugins` 为准）：

- `askUser`：提问器，通过 `services: ["question"]` 一次发送一个或多个问题，支持单选/多选选项（`multiple` 与 `defaultValue`）或最多 12 项动态表单字段（含字段级 `defaultValue`），等待用户回答或明确跳过后继续执行。
- `biliEyes`：B 站冲浪，支持扫码登录管理、个性化推荐流、全站热门、分区排行榜、WBI 搜索、视频详情、弹幕热力分析、CC/AI 字幕文稿提取、评论读取、UP 主投稿查询与关键帧截取。
- `browser`：网页浏览器，操作本机独立 Chrome 或 Edge 并在对话卡片中实时预览与交互；高层动作 `action: "task"` 把多步网页操作交给配置项 `controlModel`（默认 `"auto"`，优先轻量模型）驱动的独立子循环，见 [`docs/browserUseDesign.md`](../../docs/browserUseDesign.md) `B-D13`。
- `canvas`：工作台操作，通过 `services: ["canvas"]` 提供 `getCanvas`、`findCanvasNodes`、`getCanvasNodes`、`getCanvasEdges`、`getNodeTools`、`addCanvas`、`switchCanvas`、`renameCanvas`、`addNode`、`deleteNodes`、`moveNodes`、`renameNodes`、`connectNodes`、`deleteEdges`、`selectNodes`、`arrangeCanvas`、`fitCanvas` 与 `nodeTools`。
- [`documents`](../../crates/codaRuntime/src/builtinTools/documents.rs)：原生文档会话（`docsSession`），提供 `docInspect`、`docRead`、`docRender`、`docEdit`、`docCreate` 与 `docProposeChanges`。
- `ffmpeg`：FFmpeg 媒体处理，提供 `ffprobe`、`ffmpeg` 与 `transcribeAudio`。
- `files`：工作区文件，提供 `read`、`write`、`edit`、`ls`、`glob`、`grep` 与 `downloadImage`，可开启只读模式。
- `fishPet`：大肥鱼桌宠，提供伴侣状态联动、Token 投喂升级、互动、台词气泡、对话卡片与本地透明角色桌宠窗口（首次安装且无记录时默认写入 `fishPet.disabled`）。
- `harnessRemote`：远程 VPS（仅 `harness` 构建特性），24 个 `vps*` 工具操作 Coda Harness 已连接的远程主机终端、文件、端口、Git 审阅与镜像同步；对外开放范围见 [`AGENTS.md`「工具化与 MCP」](../../AGENTS.md#工具化与-mcpcoda-对话可调用详见-cratescodaruntimereadmemd)。
- `mailbox`：邮箱收件提醒，支持 Microsoft Outlook / Google Gmail OAuth 授权连接并绑定默认 Coda 私聊投递提醒。
- `mediaGeneration`：媒体生成，查询已配置媒体模型并生成图片、视频、音频或操作音乐任务保存到当前工作区。
- `permissionConnector`：权限连接器，管理 IM 平台与例行任务上的长期授权（`list` / `propose` / `revoke`，`propose` 每次弹卡由主人确认），只在 App 页面主人的单聊回合可见，见 [`docs/imConnectorDesign.md`](../../docs/imConnectorDesign.md)。
- `pluginBuilder`：插件构建器，支持 `action: inspect/build/install` 在对话内按 Coda 插件规范构建、静态与干跑校验、打包并可选安装工具插件（`.tool.js`）或流程化技能包（`SKILL.md` + `.skill.zip`），同时在工作区 `plugins/<name>/` 保留完整源码与产物包。
- `qqOfficial`：QQ 官方机器人，连接 QQ 开放平台官方机器人（支持手机 QQ 扫码登录授权或填写 `AppID` + `AppSecret`），通过官方 WebSocket 网关与 API v2 收发群聊、单聊与频道消息。
- `skillOperator`：通过 `action: list/read/create/update` 聚合技能目录与读写，支持按 `name`、`scope`、技能相对 `path` 操作正文及资料。默认同名工作区技能优先；新建默认工作区，`SKILL.md` 校验名称和描述，新建不覆盖、修改只针对已有文件。启用后由此工具按需查询目录，保留 `/skill:名称` 调用。
- `webFetch`：读取网页，提取公开网页、文本与 JSON 静态正文（仅限公网 HTTPS 且禁重定向）。
- `webSearch`：联网搜索，默认使用免密钥的 DuckDuckGo，可配置切换 DeepSeek 或 Tavily。
- `workspace`：Coda for Work 协作空间（仅 `work` 构建特性），提供 `workspaceList`、`workspaceSearch`、知识库、待办、问卷汇总、文档草稿、Cloudflare 部署预检与部署及 `openInWorkspace`，完整清单见 [`docs/workWorkspaceToolkitDesign.md`](../../docs/workWorkspaceToolkitDesign.md)。
- `notionImport`：Coda for Work 协作空间 Notion 双轨导入插件（仅 `work` 构建特性，可在插件市场与 Coda for Work 设置自由开关；纯本机桌面真人界面能力，不向大模型或 MCP 暴露工具）。

安全边界说明：v2 工具在 `crates/codaPluginHost` 的受限 QuickJS 运行时内执行，所有副作用受 `crates/codaHost` 的 C1 能力交集与主人授权约束（仍不属于操作系统内核级隔离沙箱）。只安装可信来源或经审查确认能力范围的插件。
