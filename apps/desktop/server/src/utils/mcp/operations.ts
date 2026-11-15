import { getLocale, t, validationOptions } from "@/lib/i18n";
import { z } from "zod";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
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
    name: "listNodes", description: "列出已安装节点的元数据、说明和启用状态。", method: "GET", path: "/api/nodes/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "setNodeEnabled", description: "启用或禁用已安装节点。", method: "PUT", path: "/api/nodes/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: pluginName, enabled: z.boolean() }), refresh: { type: "node", nameField: "name" },
  },
  {
    name: "installNode", description: "通过 fileName/source 安装节点 UMD，或使用 url 下载；force 显式允许覆盖。下载和版本检查沿用现有安装接口。", method: "POST", path: "/api/nodes/install", readOnly: false,
    parameters: z.strictObject({ ...sourceFields, fileName: z.string().max(128).optional() }).refine(sourceRequired, "提供 url 或 fileName/source，不能同时提供 url 和 source"), refresh: { type: "node" },
  },
  {
    name: "uninstallNode", description: "卸载指定节点插件，不删除工作区的工作台和节点输出。", method: "DELETE", path: "/api/nodes/uninstall", readOnly: false,
    parameters: z.strictObject({ name: pluginName }), refresh: { type: "node", nameField: "name" },
  },
  {
    name: "listTools", description: "列出插件列表中的工具（含已安装状态 installed、启用状态 enabled、说明和配置）。访问凭证由输出统一脱敏。", method: "GET", path: "/api/tools/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "setToolEnabled", description: "启用或禁用工具；启用时沿用工具配置校验。", method: "PUT", path: "/api/tools/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema, enabled: z.boolean() }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "saveToolConfig", description: "保存指定工具的完整 config，按该工具的配置规则校验。不要回写脱敏占位符。", method: "PUT", path: "/api/tools/save", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema, config: z.record(z.string(), z.json()) }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "installTool", description: "通过 name 安装插件列表中的内置可选工具，或通过 fileName/source 安装 .tool.js，或使用 url 下载；force 显式允许覆盖。", method: "POST", path: "/api/tools/install", readOnly: false,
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
    name: "uninstallTool", description: "卸载指定工具并删除其配置。", method: "DELETE", path: "/api/tools/uninstall", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "listSkills", description: "列出全局已安装技能的元数据；工作区技能复用 skillOperator 工具。", method: "GET", path: "/api/skills/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "listSkillFiles", description: "列出指定全局技能的文件及主文件路径。", method: "GET", path: "/api/skills/list", readOnly: true, parameters: z.strictObject({ name: skillName }),
  },
  {
    name: "readSkillFile", description: "读取指定全局技能的 UTF-8 文件；省略 path 时读取主 SKILL.md。", method: "GET", path: "/api/skills/read", readOnly: true,
    parameters: z.strictObject({ name: skillName, path: skillPath.optional() }),
  },
  {
    name: "createSkillFile", description: "在已安装技能内新建空白文件，不覆盖已有文件；新技能请使用 installSkill 或 skillOperator。", method: "POST", path: "/api/skills/create", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "saveSkillFile", description: "保存已有技能文件；主 SKILL.md 必须保留相同的 frontmatter name 和有效 description。", method: "PUT", path: "/api/skills/save", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath.optional(), content: z.string().max(maxBytes) }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "moveSkillFile", description: "在指定技能内移动或重命名文件，不覆盖已有目标。", method: "PUT", path: "/api/skills/move", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath, target: skillPath }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "installSkill", description: "使用 fileName/base64 安装技能文件或压缩包，或使用 url 下载；force 显式允许覆盖。", method: "POST", path: "/api/skills/install", readOnly: false,
    parameters: z.strictObject({ fileName: z.string().max(128).optional(), base64: base64.min(1).optional(), url: z.url().max(4096).optional(), force: z.boolean().optional() })
      .refine(value => value.url ? value.base64 === undefined : value.fileName !== undefined && value.base64 !== undefined, "提供 url 或 fileName/base64，不能同时提供 url 和 base64"), refresh: { type: "skill" },
  },
  {
    name: "uninstallSkill", description: "卸载全局技能及其文件，不影响工作区内的同名技能。", method: "DELETE", path: "/api/skills/uninstall", readOnly: false,
    parameters: z.strictObject({ name: skillName }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "listTeams", description: "列出已安装本地团队和远端 A2A 团队的说明及启用状态。", method: "GET", path: "/api/agents/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "readTeam", description: "读取指定本地团队的成员指令与私有资源文件。", method: "GET", path: "/api/agents/read", readOnly: true,
    parameters: z.strictObject({ name: pluginName }),
  },
  {
    name: "setTeamEnabled", description: "启用或禁用本地团队或远端 A2A 团队。", method: "PUT", path: "/api/agents/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: pluginName, enabled: z.boolean() }),
  },
  {
    name: "saveTeamFile", description: "保存指定本地团队的可编辑指令、技能或知识文件。", method: "PUT", path: "/api/agents/save", readOnly: false,
    parameters: z.strictObject({ name: pluginName, path: skillPath, content: z.string().max(maxBytes) }),
  },
  {
    name: "installTeam", description: "使用 fileName/base64 安装团队包，或使用 url 下载；force 显式允许覆盖。", method: "POST", path: "/api/agents/install", readOnly: false,
    parameters: z.strictObject({ fileName: z.string().max(128).optional(), base64: base64.min(1).optional(), url: z.url().max(4096).optional(), force: z.boolean().optional() })
      .refine(value => value.url ? value.base64 === undefined : value.fileName !== undefined && value.base64 !== undefined, "提供 url 或 fileName/base64，不能同时提供 url 和 base64"),
  },
  {
    name: "uninstallTeam", description: "卸载本地团队或移除远端 A2A 团队连接。", method: "DELETE", path: "/api/agents/uninstall", readOnly: false,
    parameters: z.strictObject({ name: pluginName }),
  },
  {
    name: "connectRemoteTeam", description: "连接远端 A2A 团队并登记其 AgentCard。", method: "POST", path: "/api/agents/connect", readOnly: false,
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
    name: "listAssets", description: "列出全局素材库的文件和文件夹树；与工作区 assets 目录不同。", method: "GET", path: "/api/assets/list", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "createAssetDirectory", description: "在全局素材库创建文件夹，path 为素材库内相对路径。", method: "POST", path: "/api/assets/mkdir", readOnly: false, parameters: z.strictObject({ path }),
  },
  {
    name: "renameAsset", description: "在全局素材库移动或重命名文件、文件夹，不覆盖已有目标。", method: "POST", path: "/api/assets/rename", readOnly: false, parameters: z.strictObject({ path, target: path }),
  },
  {
    name: "removeAsset", description: "从全局素材库删除文件或空文件夹，不递归删除内容。", method: "DELETE", path: "/api/assets/remove", readOnly: false, parameters: z.strictObject({ path }),
  },
  {
    name: "readAsset", description: "读取不超过 20 MB 的全局素材文件，返回 base64 和 MIME 类型。", method: "GET", path: "/api/assets/read", readOnly: true, parameters: z.strictObject({ path }),
  },
  {
    name: "saveAsset", description: "以 base64 上传不超过 20 MB 的文件到全局素材库；不覆盖已有文件，父文件夹须存在。", method: "PUT", path: "/api/assets/save", readOnly: false, parameters: z.strictObject({ path, base64 }),
  },
  {
    name: "readDailyUsage",
    description: "读取某天（本机日期 YYYY-MM-DD）经本机发起的文本模型用量：按厂商与模型汇总请求次数、Token，并按目录单价估算美元金额 usd（标准汇率 1 积分 = 1 美元；不含媒体生成；自定义供应商不计价，计入 unpricedTokens）。只限本机主人，共享设备与接力会话返回 403。",
    method: "GET", path: "/api/usage/daily", readOnly: true, parameters: z.strictObject({ date: z.string().regex(/^\d{4}-\d{2}-\d{2}$/) }),
  },
  {
    name: "listAgentSessions", description: "列出目标工作区的内置 Agent 历史对话。directory 由当前工作区或 target.directory 注入。", method: "GET", path: "/api/agent/list", readOnly: true, parameters: z.strictObject({ directory }),
  },
  {
    name: "createAgentSession", description: "在目标工作区创建新的内置 Agent 对话，不启动生成。directory 由当前工作区或 target.directory 注入。", method: "POST", path: "/api/agent/create", readOnly: false, parameters: z.strictObject({ directory }),
  },
  {
    name: "getAgentSession", description: "读取内置 Agent 对话历史，sessionFile 来自 listAgentSessions。directory 由当前工作区或 target.directory 注入。", method: "GET", path: "/api/agent/get", readOnly: true, parameters: z.strictObject({ directory, sessionFile }),
  },
  {
    name: "renameAgentSession", description: "修改内置 Agent 对话名称；directory 由当前工作区或 target.directory 注入。", method: "PATCH", path: "/api/agent/rename", readOnly: false, parameters: z.strictObject({ directory, sessionFile, name: z.string().trim().min(1).max(80) }),
  },
  {
    name: "saveBotModel",
    description: "立即保存指定 Coda 卡片的模型、思考档位和上下文及输出上限，后续单聊与群聊交接共用；省略可选参数即恢复默认。正在回复时返回冲突，不启动生成。",
    method: "POST", path: "/api/bot/model/save", readOnly: false,
    parameters: botModelConfigSchema.extend({ file: sessionFile }).strict(),
  },
  {
    name: "saveBotPersona",
    description: "设置、从角色卡文件（PNG/JSON/MD/TXT）导入或重置指定 Coda 会话的专属角色人设，可选同步修改会话名称。",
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
    description: "设置或重置指定单个 Coda 会话的头像（支持内置动态形象 avatar、本地图片路径 path 或 PNG/JPEG/WebP/GIF 图片 base64 数据 dataBase64；action 为 reset 时恢复默认头像）。",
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
    description: "设定绑定或解除指定单个 Coda 会话的默认文件夹工作区（directory 为 null 或空字符串时解除绑定，恢复默认 ~/.coda/cd-<uuid>）。",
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
    description: "向已创建的 Coda 群聊新增成员（members 传入要加入的单个 Coda 会话 file 列表，群成员总数最多 12 位）。",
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
      schema.required = schema.required?.filter(key => key !== "directory");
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

export function createAppOperationTools(resolveAgentDirectory: () => string | Promise<string>, localClient = true, restricted = false): ToolDefinition[] {
  return [
    {
      name: "listAppOperations",
      label: "查询应用操作",
      description: "按需查询节点、工具、技能、团队、素材库、Agent 历史管理与每日模型用量操作及其参数。先查询 schema，再调用 appOperation。",
      parameters: z.toJSONSchema(listAppOperationsSchema),
      async execute(toolCallId, params) {
        void toolCallId;
        const { name } = listAppOperationsSchema.parse(params);
        const result = listAppOperationsResult(name);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    },
    {
      name: "appOperation",
      label: "执行应用操作",
      description: "执行 listAppOperations 公布的应用管理操作，parameters 必须符合对应 schema。文件与节点操作使用专门工具；安装来源、覆盖和卸载须符合用户请求。",
      parameters: z.toJSONSchema(appOperationSchema),
      executionMode: "sequential",
      async execute(toolCallId, params, signal) {
        void toolCallId;
        const { name, parameters } = appOperationSchema.parse(params);
        const result = await executeAppOperation(name, parameters as Record<string, unknown>, signal ?? new AbortController().signal, resolveAgentDirectory, localClient, restricted);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    },
  ];
}
