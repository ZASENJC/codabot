# 工具插件脚手架

`packages/toolScaffold` 提供 v2 工具插件的构建入口、共享类型与浏览器组件加载器，`packages/tools/<name>` 保存各内置工具包。服务端逻辑与可选的 Vue 组件统一打包为一个 `.tool.js`，安装、升级和卸载均处理这个文件。

每个工具包包含：

- `buildV2.ts`：调用 `createToolConfig({ name, entry: "src/v2.ts", outDir: "../../../build/toolsV2", capabilities, ... }, import.meta.url)`，声明 `name`、`displayName`、`description`（必填，最多 4000 个字符）、可选 `author`（缺省为空字符串，最多 100 个字符）、可选 `repository`（无凭据的 `https://` 地址，最多 2048 个字符）、可选工具包提示词 `prompt`（最多 20000 个字符）、form-create 的纯 JSON 配置规则 `configRules`（最多 100 项），以及可选的对话组件映射 `components` 与配置面板组件 `configComponent`。工具只在桌面后端运行，不能声明 `environments`（清单解析固定为 `["desktop"]`）；旧版 v1 工具插件入口（`build.ts`、`src/index.ts`、`build/tools/`）已全部退役移除。
- 可选的 `readme.md`：构建时自动读取并嵌入首行元数据的 `readme`，无需在 `buildV2.ts` 配置；缺失时为空字符串，最多 200000 个字符。
- `src/v2.ts`：默认导出 `ToolPluginV2`，实现 `validateConfig` 与 `createTools`。后端仅允许导入 `@coda/host` 与内联纯 JS，在 `crates/codaPluginHost` 的 QuickJS 沙箱中运行，详见[插件契约 v2](../../docs/clientContracts.md)。
- 可选的 Vue 组件：通过 `components: { askUser: "src/questionCard.vue" }` 声明工具名到组件入口的映射；一个工具包可提供多个组件。
- `package.json` 与 `tsconfig.json`：声明自身依赖及构建、类型检查命令。构建器自动读取工具子包的 `package.json.version` 与 `package.json.license` 并通过 `@coda/contracts/pluginManifest` 的 `createPluginManifest` 严格校验后嵌入元数据：`version` 必须是严格 SemVer 2.0.0（最多 100 个字符），`license` 最多 64 个字符，不在 `buildV2.ts` 重复配置；发布更新时修改 `package.json.version`。

## 最小可运行模板

以脚手架源码（`packages/toolScaffold/index.ts`、`src/backend.ts` 与 `src/runtime.ts`）和现有工具（纯后端参考 `packages/tools/webFetch`，带 Vue 组件参考 `packages/tools/askUser`）为准。旧 `github` 字段已移除、不兼容。

目录结构：

```text
packages/tools/exampleTool/
  buildV2.ts
  package.json
  tsconfig.json
  readme.md          7 个章节，见 docs/pluginSpecification.md 第 11 节
  src/v2.ts          默认导出 ToolPluginV2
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
    apiKey: typeof config.apiKey === "string" ? config.apiKey : "",
  }),
  createTools({ config }) {
    const apiKey = typeof config.apiKey === "string" ? config.apiKey : "";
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
          content: [{ type: "text", text: `已处理：${text}` }],
          details: { length: text.length, configured: apiKey !== "", hasState: result !== null },
        };
      },
    }];
  },
};

export default plugin;
```

`ToolPluginV2` 还可实现 `manage(action, input, signal)`（配置面板的管理动作）与 `dispose()`（卸载或重载时释放资源）。

```ts
// buildV2.ts
import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "exampleTool",
  entry: "src/v2.ts",
  outDir: "../../../build/toolsV2",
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
    field: "apiKey",
    title: "API Key",
    value: "",
    sensitive: true,
    props: { type: "password", showPassword: true },
  }],
}, import.meta.url);
```

新增工具后还需完成宿主登记，清单见 [`docs/pluginSpecification.md`](../../docs/pluginSpecification.md) 第 12 节。

在仓库根目录运行 `bun run build:tools` 会清空 `build/toolsV2` 后构建全部工具的 v2 产物，不改动 `data/toolsV2`；`bun run dev:plugins` 同步构建全部插件。在“设置 → 插件”中安装内置可选工具或本地 `.tool.js`、启停、卸载或编辑配置；配置写入 `data/settings.json` 的 `toolConfigs`，下一次发送消息时生效。桌面启动时经 Rust `syncBundledV2` 同步随包 `app/toolsV2/`（兼容 `.removed`、`disabledOnFirstInstall` 与 `optionalBundledTools`）。非强制覆盖安装已存在的同名工具时，必须提供高于已安装版本的严格 SemVer，否则返回 HTTP `409`。

文件首行 `/*! codaTool:<JSON> */` 包含由 `pluginHeader("tool", metadata)` 生成的清单（`schemaVersion: 2`、`type: "tool"`、`apiVersion: 2`、`backend: "esm"`、`capabilities`、公共清单字段与工具专属字段），随单个 `.tool.js` 文件安装和分享。宿主通过 `parseToolMetadata(source, name)` 只解析首行注释而不执行插件脚本；缺失或损坏的文件头、或者高于宿主支持版本的 `schemaVersion`/`apiVersion` 均抛出 `PluginManifestError`（HTTP `400`），在已安装列表中通过 `loadError` 显示原因。详情见 [`docs/pluginSpecification.md`](../../docs/pluginSpecification.md) 与 [`docs/clientContracts.md`](../../docs/clientContracts.md)。

`configRules` 直接使用 `@form-create/element-ui` 的 `Rule[]`，与节点和扩展配置使用相同格式；`type`、`field`、`title`、`value`、`props`、`options`、`validate` 等遵循库的原生规则。`field` 对应配置属性，`value` 为默认值。规则以 JSON 写入元数据，最多 100 项，不能包含函数或其它非 JSON 值。声明 `sensitive: true` 或 `props.type === "password"` 的规则字段（含 `children` 与 `control[].rule`），以及键名匹配 `cookie`、`token`、`apiKey`、`password`、`secret` 等的字段，在对外 MCP 与管理操作输出中统一由 `redactSecrets` 脱敏为 `"[REDACTED]"`。前端共用配置弹窗，通过 `<form-create>` 渲染，并使用 `copyRules` 隔离表单修改。插件必须在 `validateConfig` 中校验配置，不能仅依赖前端表单限制。

配置 `components` 时，构建器使用 Vite 编译 Vue 组件，第二行 `/*! codaToolClient:<JSON> */` 保存独立 UMD 代码及 CSS，元数据只保存组件对应的工具名称。`config` 是保留名称，不可用作聊天组件键。可用 `configComponent: "src/config.vue"` 声明配置界面，元数据的同名布尔值默认为 false，配置界面不进入 `components` 列表。组件必须显式导入所用 UI 组件与样式，不依赖 web 自动导入；Vue、Element Plus、Axios 和 form-create 复用 `codaToolHost` 的宿主实例。其余客户端依赖随组件打包，不生成安装包外的资源文件。

`/api/tools/renderers` 仅列出已启用的组件映射及内容版本地址，`/api/tools/client` 只下发对应浏览器代码与样式，不执行或暴露服务端入口、配置和密钥。web 使用 `@coda/tools-scaffold/client` 的 `loadToolComponent(tool.name)`，统一向组件传入 `{ tool: ToolCall, directory?: string }`；无组件时展示普通工具消息，加载失败时提示用户停止后重试。历史消息可能只有 `args/result`，组件不能假定一定存在实时交互信息。`askUser` 的回答、跳过和历史展示均由包内 `src/questionCard.vue` 维护，web 不导入该组件。
`CanvasToolCall`、`QuestionAnswer`、`QuestionField`、`QuestionRequest`、`ToolCall` 定义在 `@coda/contracts/agent/toolCalls`，并由 `@coda/tools-scaffold/runtime` 重新导出。

配置组件接收 `modelValue`、`disabled`、`callAction(action, input?)`，通过 `update:modelValue` 更新草稿，宿主保存按钮提交草稿；组件可选暴露 `prepareClose()` 供宿主在保存或关闭弹窗前等待在途管理请求收尾并清理临时状态。`callAction` 调用本机 `/api/tools/action` 并按插件串行执行，插件可实现 `manage(action, input, signal)` 短时返回。`dispose()` 可用于释放后台资源，保存、禁用、卸载和替换时调用；插件目录 `data/toolData/<name>` 保留。浏览器可通过 `loadToolConfigComponent(pluginName)` 按版本加载配置组件。

工具的浏览器组件可从 `@coda/tools-scaffold/client` 导入 `createBrowserAsr`、`isBrowserAsrSupported`、`isBrowserAudioAsrSupported`、`transcribeBrowserAudio` 及相关类型，直接复用 `@coda/asr`。这些浏览器函数不从服务端 `runtime` 入口导出。

`FfmpegFactory`、`FfmpegCommand`、`FfprobeData` 从 `@coda/ffmpeg/types` 和 `@coda/tools-scaffold/runtime` 导出，供前端与节点复用类型。浏览器节点通过 `await useNode().ffmpeg(signal?)` 使用对应的文件型链式 API，由 HTTP 事件流交给同一宿主执行，具体边界见 `packages/nodeScaffold/readme.md`。

工具包的静态提示词在 `buildV2.ts` 的 `createToolConfig({ ..., prompt: "工具操作规则", configRules: [...] }, import.meta.url)` 中声明。`prompt` 为可选字符串，最多 20000 个字符，支持多行文本；未声明时默认为空字符串 `""`。宿主把包级 `prompt` 与工具描述合并后在回合中注入。

现有内置工具插件（详见 [`packages/tools/readme.md`](../tools/readme.md) 与各子包 `readme.md`）：

- `askUser`：提问器，通过 `services: ["question"]` 一次发送一个或多个问题，支持单选/多选选项（`multiple` 与 `defaultValue`）或最多 12 项动态表单字段（含字段级 `defaultValue`），等待用户回答或明确跳过后继续执行。
- `assetOperator`：全局资产管理，通过 `list`/`read`/`create`/`update`/`mkdir`/`move`/`delete`/`import` 查询、读取和维护全局素材库，或将素材复制到当前工作区，支持只读模式。
- `biliEyes`：B 站冲浪，支持扫码登录管理、个性化推荐流、全站热门、分区排行榜、WBI 搜索、视频详情、弹幕热力分析、CC/AI 字幕文稿提取、评论读取、UP 主投稿查询与关键帧截取。
- `browser`：网页浏览器，操作本机独立 Chrome 或 Edge 并在对话卡片中实时预览与交互。
- `canvas`：工作台操作，通过 `services: ["canvas"]` 提供 `getCanvas`、`findCanvasNodes`、`getCanvasNodes`、`getCanvasEdges`、`getNodeTools`、`addCanvas`、`switchCanvas`、`renameCanvas`、`addNode`、`deleteNodes`、`moveNodes`、`renameNodes`、`connectNodes`、`deleteEdges`、`selectNodes`、`arrangeCanvas`、`fitCanvas` 与 `nodeTools`。
- `ffmpeg`：FFmpeg 媒体处理，提供 `ffprobe`、`ffmpeg` 与 `transcribeAudio`。
- `fishPet`：大肥鱼桌宠，提供伴侣状态联动、Token 投喂升级、互动、台词气泡、对话卡片与本地透明角色桌宠窗口（首次安装且无记录时默认写入 `fishPet.disabled`）。
- `mailbox`：邮箱收件提醒，支持 Microsoft Outlook / Google Gmail OAuth 授权连接并绑定默认 Coda 私聊投递提醒。
- `mediaGeneration`：媒体生成，查询已配置媒体模型并生成图片、视频、音频或操作音乐任务保存到当前工作区。
- `pluginBuilder`：插件构建器，支持 `action: inspect/build/install` 在对话内按 Coda 插件规范构建、静态与干跑校验、打包并可选安装工具插件（`.tool.js`）或流程化技能包（`SKILL.md` + `.skill.zip`），同时在工作区 `plugins/<name>/` 保留完整源码与产物包。
- `qqOfficial`：QQ 官方机器人，连接 QQ 开放平台官方机器人（支持手机 QQ 扫码登录授权或填写 `AppID` + `AppSecret`），通过官方 WebSocket 网关与 API v2 收发群聊、单聊与频道消息。
- `skillOperator`：通过 `action: list/read/create/update` 聚合技能目录与读写，支持按 `name`、`scope`、技能相对 `path` 操作正文及资料。默认同名工作区技能优先；新建默认工作区，`SKILL.md` 校验名称和描述，新建不覆盖、修改只针对已有文件。启用后由此工具按需查询目录，保留 `/skill:名称` 调用。
- `webFetch`：读取网页，提取公开网页、文本与 JSON 静态正文（仅限公网 HTTPS 且禁重定向）。
- `webSearch`：联网搜索，默认使用免密钥的 DuckDuckGo，可配置切换 DeepSeek 或 Tavily。
- `workspace`：工作区文件，提供 `read`、`write`、`edit`、`ls`、`glob`、`grep` 与 `downloadImage`，可开启只读模式。

安全边界说明：v2 工具在 `crates/codaPluginHost` 的受限 QuickJS 运行时内执行，所有副作用受 `crates/codaHost` 的 C1 能力交集与主人授权约束（仍不属于操作系统内核级隔离沙箱）。只安装可信来源或经审查确认能力范围的插件。
