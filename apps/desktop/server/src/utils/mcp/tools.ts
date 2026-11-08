import { t } from "@/lib/i18n";
import { dirname, isAbsolute, resolve } from "node:path";
import { realpath, stat, mkdir } from "@coda/file";
import { z } from "zod";
import type { ExtensionToolContext } from "@earendil-works/pi-coding-agent";
import type { CanvasContext } from "@coda/tools-scaffold/runtime";
import type { McpTool } from "@coda/mcp";
import { assertWorkspaceFileNotOpen, createAgentTools, documentToolDescriptions, documentToolSchemas } from "@/agent/tools";
import { runAgentForReply } from "@/agent";
import conf from "@/utils/conf";
import { callControl, getConnection, listConnections } from "@/utils/mcp/control";
import { appOperationSchema, createAppOperationTools, executeAppOperation, listAppOperationsResult, listAppOperationsSchema, redactSecrets, redactToolOutput } from "@/utils/mcp/operations";
import { isWithin } from "@/utils/workspace/files";
import { getRuntimePlatform } from "@/lib/platform";
import { thinkingLevels } from "@coda/contracts/modelReasoning";

export { redactSecrets };

const targetSchema = z.strictObject({ connectionId: z.uuid().optional(), directory: z.string().min(1).max(4096).optional(), canvasId: z.string().min(1).max(256).optional() });
const requestSchema = z.strictObject({ target: targetSchema.optional(), args: z.record(z.string(), z.unknown()) });
let authorizationController = new AbortController();
for (const key of ["settings.mcp.enabled", "settings.mcp.token"] as const) conf.onDidChange(key, () => {
  authorizationController.abort();
  authorizationController = new AbortController();
});

async function resolveDirectory(directory?: string) {
  if (!directory || !isAbsolute(directory)) throw new Error("请在 target.directory 指定绝对工作目录，或先打开项目");
  const path = await realpath(directory);
  if (!(await stat(path)).isDirectory()) throw new Error("工作目录不是文件夹");
  if (!getRuntimePlatform().local) {
    const root = await realpath(resolve(dirname(conf.path), "workspaces"));
    if (!isWithin(root, path)) throw new Error("服务器部署只能使用 data/workspaces 内的工作区");
  }
  return path;
}

async function resolveTarget(target: z.infer<typeof targetSchema> = {}, requireDirectory = true) {
  const requestedDirectory = target.directory ? await resolveDirectory(target.directory) : undefined;
  const connection = getConnection(target.connectionId, requestedDirectory);
  if (target.connectionId && requestedDirectory && connection?.state.directory !== requestedDirectory) throw new Error("目标页面的工作区已切换，请重新获取 getAppState");
  if (target.canvasId && connection?.state.canvasId !== target.canvasId) throw new Error("目标工作台已切换，请重新获取 getAppState");
  const directory = requireDirectory ? requestedDirectory ?? await resolveDirectory(connection?.state.directory ?? undefined) : undefined;
  return { connection, directory };
}

function wrapTool(
  name: string, description: string, schema: object,
  execute: (args: Record<string, unknown>, target: z.infer<typeof targetSchema>, signal: AbortSignal, sessionId?: string) => Promise<unknown>,
): McpTool {
  // 插件 JSON Schema 的根引用在包裹后仍指向原来的参数对象。
  const argsSchema = JSON.parse(JSON.stringify(schema).replace(/"\$ref":"#(?=\/|")/g, '"$ref":"#/properties/args'));
  return {
    name, description,
    inputSchema: { type: "object", properties: { target: z.toJSONSchema(targetSchema), args: argsSchema }, required: ["args"], additionalProperties: false },
    async execute(input, signal, sessionId) {
      const { args, target = {} } = requestSchema.parse(input);
      return execute(args, target, signal, sessionId);
    },
  };
}

const uiSchemas = {
  openProject: z.strictObject({ directory: z.string().min(1).max(4096) }),
  ...documentToolSchemas,
  getSettings: z.strictObject({}),
  updateSettings: z.strictObject({ patch: z.record(z.string(), z.json()).refine(patch => !["mcp", "stores"].some(key => Object.hasOwn(patch, key)), "不能通过 MCP 修改连接凭证或项目列表") }),
};
const uiDescriptions: Record<keyof typeof uiSchemas, string> = {
  openProject: "在目标 Coda Bot 页面打开已有工作目录，并等待工作区就绪；操作前获取 getAppState 的 connectionId。",
  ...documentToolDescriptions,
  getSettings: "读取页面当前设置，访问凭证脱敏。",
  updateSettings: "合并保存指定顶层设置项，同时更新页面；不修改 mcp 凭证与 stores 项目列表，嵌套设置应先读取再合并。",
};

export async function getMcpTools(options: { independent?: boolean } = {}): Promise<McpTool[]> {
  const authorizationSignal = options.independent ? undefined : authorizationController.signal;
  let pluginError: string | undefined;
  const tools: McpTool[] = [];
  const register = (tool: McpTool) => {
    if (tools.some(item => item.name === tool.name)) throw new Error(t`MCP 工具名称重复：${tool.name}`);
    tools.push(tool);
  };
  register({
    name: "getAppState", description: "列出连接的 Coda Bot 页面及其 connectionId、工作目录、工作台、项目列表和节点能力。多个页面时必须用 target.connectionId 明确操作对象；无页面连接时只有显式 target.directory 的服务端工具可用。",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    async execute() {
      const workspaceRoot = resolve(dirname(conf.path), "workspaces");
      await mkdir(workspaceRoot, { recursive: true });
      return { connections: listConnections(), workspaceRoot, ...(pluginError ? { pluginError } : {}) };
    },
  });
  for (const [name, schema] of Object.entries(uiSchemas)) {
    register(wrapTool(name, uiDescriptions[name as keyof typeof uiSchemas], z.toJSONSchema(schema), async (input, target, signal) => {
      const args = schema.parse(input);
      const { connection, directory } = await resolveTarget(target, !["openProject", "getSettings", "updateSettings"].includes(name));
      if (!connection) throw new Error("请先打开 Coda Bot 桌面或网页");
      if (name === "openProject") await resolveDirectory((args as { directory: string }).directory);
      const result = await callControl(connection.id, name, args, signal, directory);
      return name === "getSettings" || name === "updateSettings" ? redactSecrets(result) : result;
    }));
  }
  const canvasStub: CanvasContext = { id: "mcp", tools: [], async call() { throw new Error("尚未绑定工作台"); } };
  // ACT: 插件损坏时仍保留应用管理工具，允许读取错误并修复插件。
  const definitions = await createAgentTools(dirname(conf.path), canvasStub, undefined, false).catch(error => {
    pluginError = error instanceof Error ? error.message : String(error);
    return [];
  });
  const customWrappedNames = new Set([
    ...Object.keys(documentToolSchemas),
    ...createAppOperationTools(() => "").map(tool => tool.name),
  ]);
  for (const definition of definitions) {
    if (customWrappedNames.has(definition.name)) continue;
    register(wrapTool(definition.name, [definition.description, ...(definition.promptGuidelines ?? [])].join("\n"), definition.parameters, async (args, target, signal, sessionId) => {
      const { connection, directory } = await resolveTarget(target);
      if (["write", "edit"].includes(definition.name) && typeof args.path === "string") await assertWorkspaceFileNotOpen(directory!, args.path);
      const canvas: CanvasContext | undefined = connection ? {
        id: connection.state.canvasId ?? "mcp", tools: connection.state.tools,
        call: (request, callSignal) => callControl(connection.id, request.name, request.args, callSignal ?? signal, directory),
      } : undefined;
      const current = (await createAgentTools(directory!, canvas, undefined, false, [], undefined, { connectionId: connection?.id })).find(tool => tool.name === definition.name);
      if (!current) throw new Error("工具已禁用，或所需 Coda Bot 页面未连接，请重新读取工具列表");
      const browserSessionId = sessionId ? `mcp:${sessionId}` : "mcp";
      // ACT: 现有插件依赖 createTools 注入的宿主能力；MCP 没有 Pi 对话，访问会话能力时明确报错。
      const context = new Proxy({ cwd: directory, mode: "rpc", hasUI: false, model: undefined, signal, sessionManager: { getSessionId: () => browserSessionId } }, {
        get(value, key) { if (Reflect.has(value, key)) return Reflect.get(value, key); throw new Error(t`MCP 不提供内置 Agent 会话能力：${String(key)}`); },
      }) as unknown as ExtensionToolContext;
      const output = await current.execute(crypto.randomUUID(), args, signal, undefined, context);
      if (definition.name === "workspaceFiles") return redactSecrets(output.details);
      return redactToolOutput(output);
    }));
  }
  const [listAppOperationsTool, appOperationTool] = createAppOperationTools(() => "");
  register(wrapTool(listAppOperationsTool!.name, listAppOperationsTool!.description, z.toJSONSchema(listAppOperationsSchema), async args => {
    const { name } = listAppOperationsSchema.parse(args);
    return listAppOperationsResult(name);
  }));
  register(wrapTool(appOperationTool!.name, appOperationTool!.description, z.toJSONSchema(appOperationSchema), async (args, target, signal) => {
    const { name, parameters } = appOperationSchema.parse(args);
    return executeAppOperation(name, parameters as Record<string, unknown>, signal, async () => (await resolveTarget(target)).directory!, true);
  }));
  const runAgentSchema = z.strictObject({
    prompt: z.string().trim().min(1), modelId: z.string().min(1),
    sessionFile: z.string().regex(/^[\w-]+\.jsonl$/).optional(), thinkingLevel: z.enum(thinkingLevels).optional(),
  });
  register(wrapTool("runAgent", "按用户请求调用 Coda Bot 内置 Agent，等待本轮完成并返回对话文件与回复；会使用配置的模型。外部 Agent 可直接操作其他工具，仅需要委托内置 Agent 时调用。支持 MCP 取消，历史保存到工作区。", z.toJSONSchema(runAgentSchema), async (input, target, signal) => {
    const args = runAgentSchema.parse(input);
    const { directory, connection } = await resolveTarget(target);
    const canvas: CanvasContext | undefined = connection ? {
      id: connection.state.canvasId ?? "mcp", tools: connection.state.tools,
      call: (request, callSignal) => callControl(connection.id, request.name, request.args, callSignal ?? signal, directory),
    } : undefined;
    return runAgentForReply({ ...args, providerId: "newApi", cwd: directory!, canvas, localClient: true, signal });
  }));
  return tools.map(tool => ({
    ...tool,
    execute(input, signal, sessionId) {
      const requestSignal = authorizationSignal ? AbortSignal.any([signal, authorizationSignal]) : signal;
      requestSignal.throwIfAborted();
      return tool.execute(input, requestSignal, sessionId);
    },
  }));
}
