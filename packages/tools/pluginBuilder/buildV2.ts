import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "pluginBuilder",
  entry: "src/v2.ts",
  outDir: "../../../build/toolsV2",
  capabilities: { services: ["pluginBuilder"] },
  displayName: "插件构建器",
  description: "在对话中按 Coda 插件规范构建、校验、打包并安装专属工具插件（.tool.js）或流程化技能包（SKILL.md / .skill.zip）。",
  prompt: `When the user wants to create a plugin or workflow ("make a plugin", "wrap this as a tool", "save this process for reuse", "always handle this kind of task with this standard process"), use pluginBuilder to build a dedicated plugin per the Coda plugin spec. If the user only wants something run on a schedule with no new plugin, use routine; if they want both a new capability/workflow and a schedule, build and install with pluginBuilder first, then set up routine.
1. Pick the plugin form by responsibility (keep capability and workflow strictly apart):
   - Tool plugin (kind="tool", output .tool.js): for new executable capability, e.g. calling external HTTP/APIs, parsing, computing or converting data, batch-processing workspace files by rule, calling context.ffmpeg / context.asr / context.media, or persistent config items (configRules such as API Key, service URL, default parameters).
   - Skill package (kind="skill", output SKILL.md + .skill.zip): for turning multi-step order, orchestration of existing tools, checklists, or writing/review/production standards into an SOP. Skills only describe orchestration and domain rules; they contain no executable code and never replace tools.
   - Combined delivery: if the intent lacks a dedicated low-level capability and also includes a multi-step process, build the tool plugin for the atomic capability first, then a skill package to orchestrate it.
2. Clarify and check names:
   - For key gaps that affect core behavior and cannot be determined from the conversation (external endpoint, auth method, input/output contract), confirm briefly or ask with askUser; do not repeatedly ask about details you can determine.
   - Before building or upgrading, you may call pluginBuilder(action="inspect") to see existing workspace plugins and installed names and versions, to avoid clashing with built-in or existing tool names. When upgrading, bump strict SemVer (e.g. 0.1.0 -> 0.1.1). Never modify, overwrite or uninstall any built-in system plugin; to customize one, build an independent plugin or skill with a new camelCase name.
3. Tool plugin source rules (code for kind="tool", Coda v2 QuickJS ESM format):
   - All identifiers, the plugin name, exported tool names, configRules[].field and file names under src/ must be camelCase.
   - src/index.ts default-exports a ToolPluginV2 ({ validateConfig(config), createTools({ config }) }). Do NOT import zod, node:*, bun:*, or call global fetch/eval/Function/process/require. For host capabilities, use import { call } from "@coda/host" and declare matching capabilities (e.g. { fs: [{ root: "workspace", access: ["read"] }] }, { network: { origins: ["https://api.example.com"] } }, { kv: true }); for pure computation tools, omit imports and leave capabilities empty {}.
   - validateConfig(config) validates and returns a plain JSON object with safe defaults matching configRules (so the plugin installs and loads without secrets; check required credentials inside execute and remind the user to fill them in 「设置 → 插件 → 工具」). Sensitive config fields (apiKey, token, secret, password, cookie) must set sensitive: true and props: { type: "password", showPassword: true } in configRules.
   - Each tool returned by createTools({ config }) has { name, description, parameters, execute(args, signal) } where parameters is a plain Draft-07 JSON Schema object ({ type: "object", properties: { ... }, required: [...], additionalProperties: false }), and execute(args, signal) starts with signal.throwIfAborted() and returns { content: [{ type: "text", text }], details }.
4. Delivery and activation:
   - If the user wants to use it in Coda right away, pass install: true to build (after authorization it dry-runs, installs, enables and binds the plugin, and keeps the full source and package in the workspace plugins/<name>/). Pass install: false when only the package file is needed.
   - After building, give links to the workspace artifacts and state accurately: an installed skill takes effect in the current session immediately; a newly installed .tool.js plugin is callable from the next message (if it has required config items, remind the user to fill them in 「设置 → 插件 → 工具」).`,
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  configRules: [
    {
      type: "switch",
      field: "allowInstall",
      title: "允许直接安装构建产物",
      value: true,
      info: "开启后可在构建通过且经主人授权后直接安装启用到本机 Coda；关闭后仅在工作区 plugins/ 目录输出源码与安装包文件。",
    },
  ],
}, import.meta.url);
