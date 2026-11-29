import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type BuilderAction = "inspect" | "build" | "install";
type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };

const allowedFields = new Set([
  "action", "kind", "name", "displayName", "description", "version", "author",
  "repository", "license", "code", "files", "prompt", "configRules", "capabilities",
  "readme", "instructions", "references", "install", "skillScope", "force", "config",
]);

const pluginBuilderParameters: JsonObject = {
  type: "object",
  properties: {
    action: {
      type: "string",
      enum: ["inspect", "build", "install"],
      description: "inspect: list plugins in the current workspace and tools/skills installed locally. build: generate the source directory per the Coda plugin spec, strictly validate the manifest and 7-chapter readme, and package the artifact (optionally install). install: install and enable a built workspace artifact in local Coda.",
    },
    kind: {
      type: "string",
      enum: ["tool", "skill"],
      description: "Plugin type: tool = executable capability (.tool.js); skill = multi-step workflow and domain rules (SKILL.md + .skill.zip). Required for build and install.",
    },
    name: {
      type: "string",
      minLength: 1,
      maxLength: 96,
      pattern: "^[a-z][a-zA-Z0-9]*$",
      description: "camelCase plugin id. Required for build and install; optional for inspect to read an existing workspace plugin's source. Max 96 chars for tool, 64 for skill.",
    },
    displayName: {
      type: "string",
      minLength: 1,
      maxLength: 100,
      description: "Display name, 1–100 chars, e.g. '汇率换算', '周报整理工作流'. Required for build.",
    },
    description: {
      type: "string",
      minLength: 1,
      maxLength: 4000,
      description: "Description. Required for build; max 4000 chars for tool, 1024 for skill (must state when to trigger and when not to).",
    },
    version: {
      type: "string",
      minLength: 1,
      maxLength: 64,
      description: "Strict SemVer 2.0.0 version (default 0.1.0); must exceed the installed version when updating, e.g. 0.1.1.",
    },
    author: { type: "string", maxLength: 100, description: "Author name, optional, max 100 chars." },
    repository: { type: "string", maxLength: 2048, description: "Repository URL, optional; https:// without credentials." },
    license: { type: "string", minLength: 1, maxLength: 64, description: "License identifier. Default MIT." },
    code: {
      type: "string",
      minLength: 1,
      maxLength: 200000,
      description: "Required for kind=tool with action=build: full TypeScript source of src/index.ts, default-exporting a v2 ToolPluginV2 ({ validateConfig(config), createTools({ config }) }), using optional `import { call } from \"@coda/host\"` for host capabilities and plain Draft-07 JSON Schema parameters. execute(args, signal) returns { content: [{ type: \"text\", text }], details }.",
    },
    files: {
      type: "object",
      additionalProperties: { type: "string", maxLength: 200000 },
      description: "kind=tool only: extra module files under src/ (keys like src/parser.ts; path segments and file names must be camelCase, extensions .ts/.js/.json).",
    },
    prompt: { type: "string", maxLength: 20000, description: "kind=tool only: static usage-rule prompt embedded in the tool manifest." },
    configRules: {
      type: "array",
      maxItems: 100,
      items: { type: "object" },
      description: "kind=tool only: form-create config rules as plain JSON. Sensitive fields (apiKey/token/secret/password/cookie) must set sensitive: true or props.type = 'password'.",
    },
    capabilities: {
      type: "object",
      description: "kind=tool only: optional v2 HostCapabilities declared by the plugin (e.g. { fs, network, kv, services, browser, ffmpeg, asr }); defaults to {} for pure computation tools.",
    },
    readme: {
      type: "string",
      maxLength: 100000,
      description: "kind=tool only: full readme.md with the 7 chapters 清单与标识, 功能职责, 接口与能力, 配置规则, 运行环境与边界, 构建与开发, 仓库与许可 (headings verbatim). Omit to auto-generate a compliant readme.",
    },
    instructions: {
      type: "string",
      minLength: 1,
      maxLength: 100000,
      description: "Required for kind=skill with action=build: SKILL.md body with the workflow and domain rules, as Markdown; YAML frontmatter is generated automatically.",
    },
    references: {
      type: "object",
      additionalProperties: { type: "string", maxLength: 200000 },
      description: "kind=skill only: extra reference files under references/ (keys like references/checklist.md; path segments and file names must be camelCase).",
    },
    install: {
      type: "boolean",
      description: "For action=build: also install and enable in local Coda. Default false; set true when the owner wants it ready to use.",
    },
    skillScope: {
      type: "string",
      enum: ["global", "workspace"],
      description: "Install scope for kind=skill: global (default; local global skills shared by Coda, Work and MCP) or workspace (current workspace skill/ only).",
    },
    force: {
      type: "boolean",
      description: "Force-overwrite a same-name plugin with the same or higher version or local edits. Default false; true only when the owner explicitly asks to overwrite.",
    },
    config: {
      type: "object",
      description: "kind=tool install only: initial tool config to validate and save. Never pass [REDACTED] placeholders.",
    },
  },
  required: ["action"],
  additionalProperties: false,
};

function validateConfig(config: Record<string, unknown>) {
  for (const key of Object.keys(config)) {
    if (key !== "allowInstall") throw new Error("插件构建器配置包含未知字段");
  }
  const allowInstall = config.allowInstall ?? true;
  if (typeof allowInstall !== "boolean") throw new Error("allowInstall 必须是布尔值");
  return { allowInstall };
}

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    const { allowInstall } = validateConfig(config);
    return [{
      name: "pluginBuilder",
      description: `Build and deliver Coda plugins: tool plugins (kind="tool", single-file .tool.js) or workflow skill packages (kind="skill", compliant SKILL.md and .skill.zip). inspect lists workspace plugins and locally installed tools/skills. build writes the full source to plugins/<name>/ in the workspace, strictly validates manifest, 7-chapter readme and config redaction, and packages the artifact${allowInstall ? " (install=true also installs and enables it in local Coda)" : " (direct install is disabled by config; only workspace source and package are produced)"}. install installs a built workspace artifact.`,
      parameters: pluginBuilderParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (!allowedFields.has(key)) throw new Error(`pluginBuilder 不接受字段 ${key}`);
        }
        const action = args.action;
        if (action !== "inspect" && action !== "build" && action !== "install") throw new Error("无效的插件构建器操作 action");
        if (!allowInstall && (action === "install" || args.install === true)) {
          throw new Error("插件构建器当前已关闭直接安装权限，请将 install 设为 false，仅在工作区输出源码与安装包");
        }
        const payload: JsonObject = {};
        for (const [key, value] of Object.entries(args)) {
          if (key !== "action" && value !== undefined) payload[key] = value as JsonValue;
        }
        const result = await call("service", { service: "pluginBuilder", action: action as BuilderAction, args: payload }, signal);
        if (!result || typeof result !== "object" || Array.isArray(result) || !Array.isArray((result as { content?: unknown }).content)) {
          throw new Error("插件构建服务返回了无效结果");
        }
        const typed = result as { content: ({ type: "text"; text: string } | { type: "image"; data: string; mimeType: string })[]; details?: JsonValue; isError?: boolean };
        return { content: typed.content, details: typed.details ?? null, ...(typed.isError !== undefined ? { isError: typed.isError } : {}) };
      },
    }];
  },
};

export default plugin;
