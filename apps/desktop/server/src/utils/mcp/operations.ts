import { getLocale, t, validationOptions } from "@/lib/i18n";
import { z } from "zod";
import type { HostKernelTool } from "@/agent/kernel/tools";
import { kernelCommands } from "@coda/contracts/kernelEvent";
import { allBotAvatarIds } from "@coda/bot";
import { toolNameSchema } from "@coda/tools-scaffold/runtime";
import { callControl, listConnections } from "@/utils/mcp/control";
import { getAppRequestHeaders, getMcpRuntime } from "@/utils/mcp/runtime";
import { botModelConfigSchema } from "@/utils/bot/sessionModel";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";

const maxBytes = 20 * 1024 * 1024;
const directory = z.string().min(1).max(4096);
const path = z.string().min(1).max(4096);
const pluginName = z.string().regex(/^[a-z][a-zA-Z0-9]*$/);
const skillName = z.string().min(1).max(1024);
const skillPath = z.string().min(1).max(1024);
const sessionFile = z.string().regex(/^[\w-]+\.jsonl$/);
const base64 = z.string().max(Math.ceil(maxBytes / 3) * 4).base64();
const sourceFields = {
  source: z.string().min(1).max(maxBytes).optional(),
  url: z.url().max(4096).optional(),
  force: z.boolean().optional(),
};
const sourceRequired = (value: { fileName?: string; source?: string; url?: string }) =>
  value.url ? value.source === undefined : value.fileName !== undefined && value.source !== undefined;

export const appOperations: {
  name: string;
  description: string;
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  path: string;
  readOnly: boolean;
  parameters: z.ZodType;
  refresh?: { type: "node" | "tool" | "skill"; nameField?: string };
}[] = [
  {
    name: "listNodes", description: "List installed nodes with metadata, descriptions and enabled state.", method: "GET", path: "/api/nodes/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "setNodeEnabled", description: "Enable or disable an installed node.", method: "PUT", path: "/api/nodes/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: pluginName, enabled: z.boolean() }), refresh: { type: "node", nameField: "name" },
  },
  {
    name: "installNode", description: "Install a node UMD from fileName/source, or download it from url; force explicitly allows overwriting. Download and version checks use the existing install endpoint.", method: "POST", path: "/api/nodes/install", readOnly: false,
    parameters: z.strictObject({ ...sourceFields, fileName: z.string().max(128).optional() }).refine(sourceRequired, "提供 url 或 fileName/source，不能同时提供 url 和 source"), refresh: { type: "node" },
  },
  {
    name: "uninstallNode", description: "Uninstall a node plugin. Workspace workbenches and node outputs are kept.", method: "DELETE", path: "/api/nodes/uninstall", readOnly: false,
    parameters: z.strictObject({ name: pluginName }), refresh: { type: "node", nameField: "name" },
  },
  {
    name: "listTools", description: "List tools in the plugin list with installed, enabled, description and config. Credentials are redacted in the output.", method: "GET", path: "/api/tools/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "setToolEnabled", description: "Enable or disable a tool; enabling runs the tool's config validation.", method: "PUT", path: "/api/tools/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema, enabled: z.boolean() }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "saveToolConfig", description: "Save a tool's complete config, validated against that tool's config rules. Never write back redaction placeholders.", method: "PUT", path: "/api/tools/save", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema, config: z.record(z.string(), z.json()) }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "installTool", description: "Install a built-in optional tool from the plugin list by name, a .tool.js from fileName/source, or download from url; force explicitly allows overwriting.", method: "POST", path: "/api/tools/install", readOnly: false,
    parameters: z.strictObject({
      ...sourceFields,
      name: toolNameSchema.optional(),
      fileName: z.string().max(104).regex(/^[a-z][a-zA-Z0-9]*\.tool\.js$/).optional(),
    }).refine(
      value => value.name !== undefined
        ? value.url === undefined && value.fileName === undefined && value.source === undefined
        : sourceRequired(value),
      "提供内置可选工具 name、url 或 fileName/source，三者不能混用",
    ),
    refresh: { type: "tool" },
  },
  {
    name: "uninstallTool", description: "Uninstall a tool and delete its config.", method: "DELETE", path: "/api/tools/uninstall", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "listSkills", description: "List metadata of globally installed skills. For workspace skills use skillOperator.", method: "GET", path: "/api/skills/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "listSkillFiles", description: "List the files and main file path of a global skill.", method: "GET", path: "/api/skills/list", readOnly: true, parameters: z.strictObject({ name: skillName }),
  },
  {
    name: "readSkillFile", description: "Read a UTF-8 file of a global skill; omit path to read the main SKILL.md.", method: "GET", path: "/api/skills/read", readOnly: true,
    parameters: z.strictObject({ name: skillName, path: skillPath.optional() }),
  },
  {
    name: "createSkillFile", description: "Create an empty file inside an installed skill without overwriting existing files. For a new skill use installSkill or skillOperator.", method: "POST", path: "/api/skills/create", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "saveSkillFile", description: "Save an existing skill file. The main SKILL.md must keep the same frontmatter name and a valid description.", method: "PUT", path: "/api/skills/save", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath.optional(), content: z.string().max(maxBytes) }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "moveSkillFile", description: "Move or rename a file inside a skill without overwriting an existing target.", method: "PUT", path: "/api/skills/move", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath, target: skillPath }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "installSkill", description: "Install a skill file or archive from fileName/base64, or download from url; force explicitly allows overwriting.", method: "POST", path: "/api/skills/install", readOnly: false,
    parameters: z.strictObject({ fileName: z.string().max(128).optional(), base64: base64.min(1).optional(), url: z.url().max(4096).optional(), force: z.boolean().optional() })
      .refine(value => value.url ? value.base64 === undefined : value.fileName !== undefined && value.base64 !== undefined, "提供 url 或 fileName/base64，不能同时提供 url 和 base64"), refresh: { type: "skill" },
  },
  {
    name: "uninstallSkill", description: "Uninstall a global skill and its files. Workspace skills with the same name are unaffected.", method: "DELETE", path: "/api/skills/uninstall", readOnly: false,
    parameters: z.strictObject({ name: skillName }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "listTeams", description: "List installed local teams and remote A2A teams with descriptions and enabled state.", method: "GET", path: "/api/agents/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "readTeam", description: "Read a local team's member instructions and private resource files.", method: "GET", path: "/api/agents/read", readOnly: true,
    parameters: z.strictObject({ name: pluginName }),
  },
  {
    name: "setTeamEnabled", description: "Enable or disable a local team or remote A2A team.", method: "PUT", path: "/api/agents/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: pluginName, enabled: z.boolean() }),
  },
  {
    name: "saveTeamFile", description: "Save an editable instruction, skill or knowledge file of a local team.", method: "PUT", path: "/api/agents/save", readOnly: false,
    parameters: z.strictObject({ name: pluginName, path: skillPath, content: z.string().max(maxBytes) }),
  },
  {
    name: "installTeam", description: "Install a team package from fileName/base64, or download from url; force explicitly allows overwriting.", method: "POST", path: "/api/agents/install", readOnly: false,
    parameters: z.strictObject({ fileName: z.string().max(128).optional(), base64: base64.min(1).optional(), url: z.url().max(4096).optional(), force: z.boolean().optional() })
      .refine(value => value.url ? value.base64 === undefined : value.fileName !== undefined && value.base64 !== undefined, "提供 url 或 fileName/base64，不能同时提供 url 和 base64"),
  },
  {
    name: "uninstallTeam", description: "Uninstall a local team or remove a remote A2A team connection.", method: "DELETE", path: "/api/agents/uninstall", readOnly: false,
    parameters: z.strictObject({ name: pluginName }),
  },
  {
    name: "connectRemoteTeam", description: "Connect a remote A2A team and register its AgentCard.", method: "POST", path: "/api/agents/connect", readOnly: false,
    parameters: z.strictObject({
      name: pluginName,
      cardUrl: z.url().max(4096).refine(value => {
        const url = new URL(value);
        return ["http:", "https:"].includes(url.protocol) && !url.username && !url.password && !url.hash;
      }, "请填写不含账号密码和锚点的 HTTP/HTTPS 地址"),
      token: z.string().max(8192).optional(),
    }),
  },
  {
    name: "listAssets", description: "List the file and folder tree of the global asset library (not the workspace assets directory).", method: "GET", path: "/api/assets/list", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "createAssetDirectory", description: "Create a folder in the global asset library; path is relative to the library.", method: "POST", path: "/api/assets/mkdir", readOnly: false, parameters: z.strictObject({ path }),
  },
  {
    name: "renameAsset", description: "Move or rename a file or folder in the global asset library without overwriting an existing target.", method: "POST", path: "/api/assets/rename", readOnly: false, parameters: z.strictObject({ path, target: path }),
  },
  {
    name: "removeAsset", description: "Delete a file or empty folder from the global asset library. Never deletes recursively.", method: "DELETE", path: "/api/assets/remove", readOnly: false, parameters: z.strictObject({ path }),
  },
  {
    name: "readAsset", description: "Read a global asset file up to 20 MB; returns base64 and MIME type.", method: "GET", path: "/api/assets/read", readOnly: true, parameters: z.strictObject({ path }),
  },
  {
    name: "saveAsset", description: "Upload a file up to 20 MB as base64 to the global asset library. Never overwrites; the parent folder must exist.", method: "PUT", path: "/api/assets/save", readOnly: false, parameters: z.strictObject({ path, base64 }),
  },
  {
    name: "readDailyUsage",
    description: "Read text-model usage initiated from this machine on one day (local date YYYY-MM-DD): requests and tokens per vendor and model, with estimated usd from catalog prices (1 credit = 1 USD; excludes media generation; custom providers are unpriced and counted in unpricedTokens). Local owner only; shared devices and relay sessions get 403.",
    method: "GET", path: "/api/usage/daily", readOnly: true, parameters: z.strictObject({ date: z.string().regex(/^\d{4}-\d{2}-\d{2}$/) }),
  },
  {
    name: "listAgentSessions", description: "List built-in Agent conversations in the target workspace. directory is injected from the current workspace or target.directory.", method: "GET", path: "/api/agent/list", readOnly: true, parameters: z.strictObject({ directory }),
  },
  {
    name: "createAgentSession", description: "Create a new built-in Agent conversation in the target workspace without starting generation. directory is injected from the current workspace or target.directory.", method: "POST", path: "/api/agent/create", readOnly: false, parameters: z.strictObject({ directory }),
  },
  {
    name: "getAgentSession", description: "Read a built-in Agent conversation history; sessionFile comes from listAgentSessions. directory is injected from the current workspace or target.directory.", method: "GET", path: "/api/agent/get", readOnly: true, parameters: z.strictObject({ directory, sessionFile }),
  },
  {
    name: "renameAgentSession", description: "Rename a built-in Agent conversation. directory is injected from the current workspace or target.directory.", method: "PATCH", path: "/api/agent/rename", readOnly: false, parameters: z.strictObject({ directory, sessionFile, name: z.string().trim().min(1).max(80) }),
  },
  {
    name: "saveBotModel",
    description: "Immediately save a Coda card's model, thinking level, and context and output limits, shared by later direct chats and group handoffs; omitted optional fields reset to defaults. Returns a conflict while the card is replying; never starts generation.",
    method: "POST", path: "/api/bot/model/save", readOnly: false,
    parameters: botModelConfigSchema.extend({ file: sessionFile }).strict(),
  },
  {
    name: "saveBotPersona",
    description: "Set, import from a character card file (PNG/JSON/MD/TXT), or reset a Coda session's persona; optionally rename the session to match.",
    method: "POST",
    path: "/api/bot/persona/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      action: z.enum(["set", "import", "reset"]).optional(),
      path: z.string().trim().min(1).max(1024).optional(),
      persona: z.string().trim().min(1).max(20000).nullable().optional(),
      name: z.string().trim().min(1).max(40).optional(),
      renameToCard: z.boolean().optional(),
    }),
  },
  {
    name: "saveBotAvatar",
    description: "Set or reset a single Coda session's avatar: a built-in animated avatar, a local image path, or PNG/JPEG/WebP/GIF data in dataBase64. action reset restores the default avatar.",
    method: "POST",
    path: "/api/bot/avatar/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      action: z.enum(["set", "reset"]).optional(),
      avatar: z.enum(allBotAvatarIds).optional(),
      path: z.string().trim().min(1).max(1024).optional(),
      dataBase64: z.string().trim().min(1).max(Math.ceil((5 * 1024 * 1024) / 3) * 4 + 128).optional(),
    }),
  },
  {
    name: "saveBotWorkspace",
    description: "Bind or unbind a single Coda session's default folder workspace. directory null or empty string unbinds and restores the default ~/.coda/cd-<uuid>.",
    method: "POST",
    path: "/api/bot/workspace/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      directory: z.string().trim().max(4096).nullable().optional(),
    }),
  },
  {
    name: "addBotGroupMembers",
    description: "Add members to an existing Coda group chat. members lists the single Coda session files to add; a group holds at most 12 members.",
    method: "POST",
    path: "/api/bot/members/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      members: z.array(sessionFile).min(1).max(12),
    }),
  },
];

export function isReadOnlyAppOperation(name: string): boolean {
  return appOperations.find(item => item.name === name)?.readOnly === true;
}

const secretKey = /(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$/i;

// 插件配置字段名由插件自定，按 configRules 中的 sensitive 或密码输入框声明脱敏。
function sensitiveFields(rules: unknown): Set<string> {
  const fields = new Set<string>();
  const visit = (items: unknown) => {
    if (!Array.isArray(items)) return;
    for (const rule of items) {
      if (!rule || typeof rule !== "object") continue;
      const { field, sensitive, props, children, control } = rule as Record<string, unknown>;
      if (typeof field === "string" && (sensitive === true || (props as Record<string, unknown> | undefined)?.type === "password")) fields.add(field);
      visit(children);
      if (Array.isArray(control)) for (const item of control) visit((item as Record<string, unknown> | null)?.rule);
    }
  };
  visit(rules);
  return fields;
}

export function redactSecrets(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(redactSecrets);
  if (typeof value === "string") {
    const trimmed = value.trim();
    if ((trimmed.startsWith("{") && trimmed.endsWith("}")) || (trimmed.startsWith("[") && trimmed.endsWith("]"))) {
      try {
        const parsed = JSON.parse(value);
        if (parsed && typeof parsed === "object") return JSON.stringify(redactSecrets(parsed));
      } catch {
        return value;
      }
    }
    return value;
  }
  if (!value || typeof value !== "object") return value;
  const record = value as Record<string, unknown>;
  const masked = record.config && typeof record.config === "object" && !Array.isArray(record.config) ? sensitiveFields(record.configRules) : undefined;
  return Object.fromEntries(Object.entries(record).map(([key, item]) => [
    key,
    secretKey.test(key)
      ? (item ? "[REDACTED]" : "")
      : key === "config" && masked?.size
        ? Object.fromEntries(Object.entries(redactSecrets(item) as Record<string, unknown>).map(([field, fieldValue]) => [field, masked.has(field) && fieldValue ? "[REDACTED]" : fieldValue]))
        : redactSecrets(item),
  ]));
}

export function redactToolOutput<T extends { content: { type: string; text?: string }[]; details?: unknown }>(output: T): T {
  return {
    ...output,
    content: output.content.map(part => part.type === "text" && typeof part.text === "string"
      ? { ...part, text: String(redactSecrets(part.text)) }
      : part),
    ...(output.details !== undefined ? { details: redactSecrets(output.details) } : {}),
  };
}

export async function runAppOperation(name: string, parameters: Record<string, unknown>, signal: AbortSignal, localClient = true): Promise<unknown> {
  const operation = appOperations.find(item => item.name === name);
  if (!operation) throw new Error(t`未知应用操作：${name}`);
  const args = operation.parameters.parse(parameters, validationOptions()) as Record<string, unknown>;
  // 本机 HTTP 转发不会携带接力上下文，主人模型配置的限制须在转发前执行。
  if (operation.name === "saveBotModel" && isCloudRelayActive() && parseCustomModelKey(args.modelId as string)) {
    throw Object.assign(new Error("接力设备只能选择账号模型"), { status: 403 });
  }
  const origin = getMcpRuntime().appOrigin;
  if (!origin) throw new Error("Coda Bot 服务尚未就绪");
  const url = new URL(operation.path, origin);
  const headers: Record<string, string> = {
    ...getAppRequestHeaders(),
    "x-coda-workspace": "1",
    "x-coda-agent-operation": "1",
    "x-coda-local-client": localClient ? "1" : "0",
    Origin: origin,
    Referer: `${origin}/`,
    "Accept-Language": getLocale(),
  };
  let body: string | ArrayBuffer | undefined;
  if (operation.name === "saveAsset") {
    url.searchParams.set("path", args.path as string);
    body = new Uint8Array(Buffer.from(args.base64 as string, "base64")).buffer;
    if (body.byteLength > maxBytes) throw new Error("素材文件不能超过 20 MB");
    headers["Content-Type"] = "application/octet-stream";
  } else if (operation.method === "GET") {
    for (const [key, value] of Object.entries(args)) if (value !== undefined) url.searchParams.set(key, String(value));
  } else {
    body = JSON.stringify(args, (_key, value) => {
      if (value === "[REDACTED]") throw new Error("不能保存脱敏占位符，请填写实际值");
      return value;
    });
    headers["Content-Type"] = "application/json";
  }
  const response = await fetch(url, { method: operation.method, headers, body, signal, redirect: "error" });
  if (operation.name === "readAsset" && response.ok) {
    if (Number(response.headers.get("content-length")) > maxBytes) {
      await response.body?.cancel();
      throw new Error("素材文件不能超过 20 MB");
    }
    const bytes = Buffer.from(await response.arrayBuffer());
    if (bytes.byteLength > maxBytes) throw new Error("素材文件不能超过 20 MB");
    return { path: args.path, mimeType: response.headers.get("content-type"), base64: bytes.toString("base64") };
  }
  const result = await response.json().catch(() => null) as { code?: number; data?: unknown; message?: string } | null;
  if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || t`应用操作失败（${response.status}）`);
  return result.data ?? null;
}

export const listAppOperationsSchema = z.strictObject({ name: z.string().optional() });
export const appOperationSchema = z.strictObject({ name: z.string(), parameters: z.record(z.string(), z.json()).default({}) });

export function listAppOperationsResult(name?: string) {
  return appOperations.filter(item => !name || item.name === name).map(({ name: operationName, description, readOnly, parameters, path: operationPath }) => {
    const schema = z.toJSONSchema(parameters);
    if (operationPath.startsWith("/api/agent/")) {
      delete schema.properties?.directory;
      if (schema.required) schema.required = schema.required.filter(key => key !== "directory");
    }
    return { name: operationName, description, readOnly, parameters: schema };
  });
}

export async function executeAppOperation(
  name: string, parameters: Record<string, unknown>, signal: AbortSignal, resolveAgentDirectory: () => string | Promise<string>,
  localClient = true, restricted = false,
) {
  const operation = appOperations.find(item => item.name === name);
  if (!operation) throw new Error("应用操作不存在，请查询 listAppOperations");
  // 受限设备不能访问未共享的全局素材库；其余写入仍按 localClient 规则拒绝。
  if (restricted && operation.path.startsWith("/api/assets/")) {
    throw Object.assign(new Error("共享连接不能访问全局素材库"), { status: 403 });
  }
  if (!localClient && !operation.readOnly && !operation.path.startsWith("/api/agent/")) {
    throw Object.assign(new Error("请在桌面端或服务器本机执行此应用管理操作"), { status: 403 });
  }
  const nextParameters = { ...parameters };
  if (operation.path.startsWith("/api/agent/")) nextParameters.directory = await resolveAgentDirectory();
  const result = await runAppOperation(operation.name, nextParameters, signal, localClient);
  const refreshErrors: string[] = [];
  if (operation.refresh) {
    const resourceName = operation.refresh.nameField ? nextParameters[operation.refresh.nameField] : (result as { name?: string } | null)?.name;
    for (const connection of listConnections()) {
      try { await callControl(connection.id, "refreshResources", { type: operation.refresh.type, name: resourceName }, signal); }
      catch (error) { refreshErrors.push(error instanceof Error ? error.message : String(error)); }
    }
  }
  return { result: redactSecrets(result), ...(refreshErrors.length ? { refreshErrors } : {}) };
}

export function createAppOperationTools(resolveAgentDirectory: () => string | Promise<string>, localClient = true, restricted = false): HostKernelTool[] {
  return [
    {
      name: "listAppOperations",
      label: "查询应用操作",
      description: "Look up app operations and their parameters for nodes, tools, skills, teams, the asset library, Agent history and daily model usage. Query the schema before calling appOperation.",
      parameters: kernelCommands.toolDescriptor.shape.parameters.parse(z.toJSONSchema(listAppOperationsSchema)),
      async execute(params) {
        const { name } = listAppOperationsSchema.parse(params);
        const result = listAppOperationsResult(name);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: z.json().parse(result) };
      },
    },
    {
      name: "appOperation",
      label: "执行应用操作",
      description: "Run an app management operation published by listAppOperations; parameters must match its schema. Use the dedicated tools for file and node work. Install sources, overwrites and uninstalls must match what the user asked for.",
      parameters: kernelCommands.toolDescriptor.shape.parameters.parse(z.toJSONSchema(appOperationSchema)),
      sequential: true,
      async execute(params, signal) {
        const { name, parameters } = appOperationSchema.parse(params);
        const result = await executeAppOperation(name, parameters, signal, resolveAgentDirectory, localClient, restricted);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: z.json().parse(result) };
      },
    },
  ];
}
