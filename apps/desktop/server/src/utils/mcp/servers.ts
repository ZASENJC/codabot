import { createHash, randomUUID } from "node:crypto";
import { isAbsolute } from "node:path";
import type { HostKernelTool } from "@/agent/kernel/tools";
import { kernelCommands, prepareKernelToolResult } from "@coda/contracts/kernelEvent";
import { connectMcpServer, getMcpError, mcpServerSchema } from "@coda/mcp/client";
import type { McpServerConfig, SavedMcpServer } from "@coda/mcp/client";
import conf from "@/utils/conf";
import { getRuntimePlatform } from "@/lib/platform";
import { removeMcpBundle } from "@/utils/mcp/dxt";
import { redactSecrets } from "@/utils/mcp/operations";
import { nativeMcp, usesNativeMcp } from "@/utils/mcp/native";

export { mcpServerSchema };

type Connection = Awaited<ReturnType<typeof connectMcpServer>>;
type ServerState = { status: "connected" | "error"; toolCount?: number; loadError?: string };
const connections = new Map<string, { revision: string; pending: Promise<Connection> }>();
const serverStates = new Map<string, ServerState>();

export async function listMcpServers() {
  // 控制通道不通时只显示配置，不让设置页整体 503。
  const states = usesNativeMcp()
    ? new Map(Object.entries(await nativeMcp<Record<string, ServerState>>("status").catch(() => ({}))))
    : serverStates;
  return conf.get("mcpServers", []).map(server => ({
    ...server,
    codaEnabled: server.codaEnabled !== false,
    status: server.enabled ? "idle" : "disabled",
    ...(server.enabled ? states.get(server.id) : {}),
  }));
}

function connectionRevision(server: SavedMcpServer) {
  const parsed = validateServer(server);
  const { id: serverId, codaEnabled, ...config } = parsed;
  void codaEnabled;
  return JSON.stringify({ id: serverId ?? server.id, ...config });
}

function validateServer(input: McpServerConfig) {
  const server = mcpServerSchema.parse(input);
  if (server.transport === "stdio") {
    if (getRuntimePlatform().mobile) throw Object.assign(new Error("当前移动端不支持启动本地 MCP，请添加远程 MCP"), { status: 400 });
    if (server.cwd && !isAbsolute(server.cwd)) throw Object.assign(new Error("MCP 工作目录必须是绝对路径"), { status: 400 });
  }
  return server;
}

async function closeServer(id: string) {
  const entry = connections.get(id);
  connections.delete(id);
  serverStates.delete(id);
  if (entry) await (await entry.pending.catch(() => undefined))?.close().catch(() => {});
}

/** 配置已写盘后让 Rust 宿主立即关闭过期连接；失败时它仍会定期对照并在调用前重核。 */
async function reconcileNative() {
  if (usesNativeMcp()) await nativeMcp("reconcile").catch(error => console.warn("MCP 连接对照失败", error));
}

export async function closeMcpServers() {
  await Promise.all([...connections.keys()].map(closeServer));
}

export async function saveMcpServer(input: McpServerConfig) {
  const parsed = validateServer(input);
  const servers = conf.get("mcpServers", []);
  const index = parsed.id ? servers.findIndex(server => server.id === parsed.id) : -1;
  if (parsed.id && index < 0) throw Object.assign(new Error("MCP 配置不存在，请刷新后重试"), { status: 404 });
  if (index < 0 && servers.length >= 128) throw Object.assign(new Error("最多添加 128 个 MCP 服务"), { status: 400 });
  const previous = index >= 0 ? servers[index] : undefined;
  const id = parsed.id ?? randomUUID();
  const server: SavedMcpServer = { ...validateServer({ ...parsed, id }), id };
  if (index < 0) servers.push(server);
  else servers[index] = server;
  conf.set("mcpServers", servers);
  if (!previous || !server.enabled || connectionRevision(previous) !== connectionRevision(server)) {
    await closeServer(server.id);
  }
  await reconcileNative();
  return server;
}

export function saveImportedMcpServers(inputs: McpServerConfig[], bundleId?: string) {
  const imported = inputs.map(input => ({ ...validateServer({ ...input, id: undefined }), id: randomUUID() }));
  const servers = conf.get("mcpServers", []);
  if (!imported.length || imported.length + servers.length > 128) {
    throw Object.assign(new Error("请导入至少一个 MCP 服务，服务总数不能超过 128 个"), { status: 400 });
  }
  // ACT: 整批校验后一次存盘，任一配置无效时不留下部分导入结果。
  conf.set({
    mcpServers: [...servers, ...imported],
    ...(bundleId ? { mcpBundles: { ...conf.get("mcpBundles", {}), [imported[0]!.id]: bundleId } } : {}),
  });
  return imported;
}

export async function importMcpServers(source: string) {
  if (usesNativeMcp()) return saveImportedMcpServers(await nativeMcp<McpServerConfig[]>("parseImport", { source }));
  const invalid = (message: string): never => { throw Object.assign(new Error(message), { status: 400 }); };
  const isRecord = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);
  let parsed: unknown;
  try { parsed = JSON.parse(source); }
  catch { return invalid("请输入有效的 MCP JSON 配置"); }
  let entries: [string | undefined, unknown][];
  if (isRecord(parsed) && Object.hasOwn(parsed, "mcpServers")) {
    if (!isRecord(parsed.mcpServers)) return invalid("mcpServers 必须是以服务名称为键的 JSON 对象");
    entries = Object.entries(parsed.mcpServers);
  } else if (Array.isArray(parsed)) {
    entries = parsed.map(value => [undefined, value]);
  } else if (isRecord(parsed)) {
    entries = [[undefined, parsed]];
  } else return invalid("请提供 mcpServers 对象或带名称的 MCP 配置");
  if (!entries.length || entries.length > 128) return invalid("一次可导入 1 至 128 个 MCP 服务");
  const fields = new Set(["id", "name", "type", "transport", "enabled", "disabled", "codaEnabled", "command", "args", "env", "cwd", "url", "headers"]);
  const servers = entries.map(([key, value], index) => {
    const label = `第 ${index + 1} 个 MCP 配置`;
    if (!isRecord(value)) return invalid(`${label}必须是 JSON 对象`);
    if (Object.keys(value).some(field => !fields.has(field))) return invalid(`${label}包含不支持的字段，请保留名称、连接方式和连接参数`);
    const normalizeTransport = (transport: unknown) => transport === "streamable-http" ? "http" : transport;
    if (value.type !== undefined && value.transport !== undefined && normalizeTransport(value.type) !== normalizeTransport(value.transport)) {
      return invalid(`${label}的 type 与 transport 不一致`);
    }
    if (value.disabled !== undefined && typeof value.disabled !== "boolean") return invalid(`${label}的 disabled 必须是布尔值`);
    if (value.enabled !== undefined && value.disabled !== undefined && value.enabled === value.disabled) return invalid(`${label}的 enabled 与 disabled 冲突`);
    const { id: _id, type: _type, disabled, ...config } = value;
    const result = mcpServerSchema.safeParse({
      ...config,
      name: key ?? value.name,
      transport: normalizeTransport(value.transport !== undefined ? value.transport : value.type !== undefined ? value.type : value.url !== undefined ? "http" : "stdio"),
      enabled: value.enabled !== undefined ? value.enabled : disabled === undefined ? true : !disabled,
    });
    if (!result.success) {
      const field = result.error.issues[0]?.path.join(".") || "配置";
      return invalid(`${label}的 ${field} 格式无效，请检查必填项和字段类型`);
    }
    return result.data;
  });
  return saveImportedMcpServers(servers);
}

export async function setMcpServerEnabled(id: string, patch: { enabled?: boolean; codaEnabled?: boolean }) {
  const server = conf.get("mcpServers", []).find(item => item.id === id);
  if (!server) throw Object.assign(new Error("MCP 配置不存在，请刷新后重试"), { status: 404 });
  return saveMcpServer({
    ...server,
    enabled: patch.enabled ?? server.enabled,
    codaEnabled: patch.codaEnabled ?? (server.codaEnabled !== false),
  });
}

export async function removeMcpServer(id: string) {
  const servers = conf.get("mcpServers", []);
  if (!servers.some(server => server.id === id)) throw Object.assign(new Error("MCP 配置不存在，请刷新后重试"), { status: 404 });
  // ACT: 包文件删除失败时保留已停用的配置，用户可重试，Agent 不会重新启动正在删除的服务。
  conf.set("mcpServers", servers.map(server => server.id === id ? { ...server, enabled: false } : server));
  await closeServer(id);
  await reconcileNative();
  await removeMcpBundle(id);
  conf.set("mcpServers", conf.get("mcpServers", []).filter(server => server.id !== id));
}

async function readTools(connection: Connection) {
  if (!connection.client.getServerCapabilities()?.tools) return [];
  return (await connection.client.listTools(undefined, { timeout: 15_000, signal: AbortSignal.timeout(15_000), cacheMode: "refresh" })).tools;
}

export async function testMcpServer(input: McpServerConfig) {
  const server = validateServer(input);
  if (usesNativeMcp()) return nativeMcp<{ serverName?: string; tools: { name: string; description: string }[] }>("test", { server });
  let connection: Connection | undefined;
  try {
    connection = await connectMcpServer(server);
    const tools = await readTools(connection);
    return {
      serverName: connection.client.getServerVersion()?.name,
      tools: tools.map(tool => ({ name: tool.name, description: tool.description ?? "" })),
    };
  } catch (error) {
    throw Object.assign(new Error(getMcpError(error, server)), { status: 400 });
  } finally {
    await connection?.close();
  }
}

async function getConnection(server: SavedMcpServer) {
  const revision = connectionRevision(server);
  const current = conf.get("mcpServers", []).find(item => item.id === server.id);
  if (!current?.enabled || connectionRevision(current) !== revision) throw new Error("MCP 配置已修改，请重新连接");
  const existing = connections.get(server.id);
  if (existing?.revision === revision) return existing.pending;
  const entry = {
    revision,
    pending: Promise.resolve().then(async () => {
      if (existing) await (await existing.pending.catch(() => undefined))?.close().catch(() => {});
      if (connections.get(server.id) !== entry) throw new Error("MCP 配置已修改，请重新连接");
      return connectMcpServer(server);
    }).then(async connection => {
      if (connections.get(server.id) !== entry) {
        await connection.close();
        throw new Error("MCP 配置已修改，请重新连接");
      }
      connection.client.onclose = () => {
        if (connections.get(server.id) !== entry) return;
        connections.delete(server.id);
        serverStates.set(server.id, { status: "error", loadError: "MCP 连接已断开，下次使用时重新连接" });
      };
      return connection;
    }).catch(error => {
      if (connections.get(server.id) === entry) connections.delete(server.id);
      throw error;
    }),
  };
  connections.set(server.id, entry);
  return entry.pending;
}

function toolName(id: string, name: string) {
  return `mcp_${name.replace(/[^a-zA-Z0-9_]/g, "_").slice(0, 32)}_${createHash("sha256").update(`${id}\0${name}`).digest("hex").slice(0, 16)}`;
}

export async function createMcpAgentTools(scope: "work" | "coda" = "work"): Promise<HostKernelTool[]> {
  if (usesNativeMcp()) return [];
  const servers = conf.get("mcpServers", []).filter(server => server.enabled && (scope !== "coda" || server.codaEnabled !== false));
  const groups = await Promise.all(servers.map(async server => {
    try {
      validateServer(server);
      const connection = await getConnection(server);
      const definitions = await readTools(connection);
      serverStates.set(server.id, { status: "connected", toolCount: definitions.length });
      return definitions.map((definition): HostKernelTool => ({
        name: toolName(server.id, definition.name),
        label: `${server.name} · ${definition.title ?? definition.name}`,
        description: `[MCP: ${server.name}] ${definition.description ?? definition.name}`,
        parameters: kernelCommands.toolDescriptor.shape.parameters.parse(definition.inputSchema),
        async execute(args, signal) {
          signal.throwIfAborted();
          const current = conf.get("mcpServers", []).find(item => item.id === server.id);
          if (!current?.enabled || (scope === "coda" && current.codaEnabled === false)) throw new Error(`MCP ${server.name} 已停用或删除`);
          if (connectionRevision(current) !== connectionRevision(server)) throw new Error(`MCP ${server.name} 配置已修改，请重新发送消息以加载工具`);
          const active = await getConnection(current);
          const result = await active.client.callTool({ name: definition.name, arguments: args }, { signal, timeout: 30 * 60_000 })
            .catch(error => { throw new Error(getMcpError(error, current)); });
          const structuredContent = result.structuredContent !== undefined ? redactSecrets(result.structuredContent) : undefined;
          const content = result.content.map(part => {
            if (part.type === "text") return { type: "text" as const, text: String(redactSecrets(part.text)) };
            if (part.type === "image") {
              // MCP 的 Base64 可有空白或省略補位；C3 使用無空白、有補位的表示。
              const data = part.data.replace(/[\t\n\f\r ]/g, "");
              return { type: "image" as const, data: data.padEnd(Math.ceil(data.length / 4) * 4, "="), mimeType: part.mimeType };
            }
            return { type: "text" as const, text: JSON.stringify(redactSecrets(part)) };
          });
          const details = { serverId: server.id, toolName: definition.name };
          if (result.isError) {
            const errorText = content.filter(part => part.type === "text").map(part => part.text).join("\n") || `MCP ${server.name} 工具执行失败`;
            return prepareKernelToolResult({ isError: true, content: [{ type: "text", text: getMcpError(new Error(errorText), current) }], details });
          }
          if (!content.length && structuredContent !== undefined) content.push({ type: "text", text: JSON.stringify(structuredContent) });
          return prepareKernelToolResult({ content, details: structuredContent === undefined ? details : { ...details, structuredContent } });
        },
      }));
    } catch (error) {
      const loadError = getMcpError(error, server);
      serverStates.set(server.id, { status: "error", loadError });
      // ACT: 单个外部服务离线时保留其他工具，并向 Agent 明确提供故障原因。
      return [{
        name: toolName(server.id, "connectionError"), label: `${server.name} · 连接失败`,
        description: `MCP ${server.name} is currently unreachable: ${loadError}. Tell the user to check this MCP under plugin management in Settings.`,
        parameters: { type: "object", properties: {}, additionalProperties: false },
        async execute() { throw new Error(`MCP ${server.name}：${loadError}`); },
      } satisfies HostKernelTool];
    }
  }));
  return groups.flat();
}
