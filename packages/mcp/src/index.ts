import { randomUUID } from "node:crypto";
import { CallToolResultSchema } from "@modelcontextprotocol/core";
import { NodeStreamableHTTPServerTransport } from "@modelcontextprotocol/node";
import { fromJsonSchema, isInitializeRequest, McpServer, ProtocolError, ProtocolErrorCode } from "@modelcontextprotocol/server";
import type { CallToolResult, ReadResourceResult, Resource } from "@modelcontextprotocol/server";
import { Router } from "express";
import type { Request } from "express";
import type { MessageDescriptor } from "@coda/i18n";
import { detectLocale, msg, translate } from "@coda/i18n";

export type { ReadResourceResult, Resource } from "@modelcontextprotocol/server";

export type McpTool = {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
  execute(args: Record<string, unknown>, signal: AbortSignal, sessionId?: string): Promise<unknown>;
};

export type McpOptions = {
  getTools(): Promise<McpTool[]>;
  authorize(request: Request): boolean | Promise<boolean>;
  runInRequest?<T>(request: Request, operation: () => T): T;
  translate?(message: string | MessageDescriptor): string;
  translateError?(error: unknown): string;
  resources?: {
    list(signal: AbortSignal): Promise<Resource[]>;
    read(uri: string, signal: AbortSignal): Promise<ReadResourceResult>;
  };
};

function toToolResult(value: unknown): CallToolResult {
  const data = JSON.parse(JSON.stringify(value ?? null));
  if (data && Array.isArray(data.content)) {
    const result = CallToolResultSchema.parse(data);
    return {
      content: result.content,
      structuredContent: result.structuredContent ?? (data.details === undefined ? undefined : { details: data.details }),
      isError: result.isError,
    };
  }
  return {
    content: [{ type: "text", text: typeof data === "string" ? data : JSON.stringify(data) }],
    structuredContent: data && typeof data === "object" && !Array.isArray(data) ? data : { result: data },
  };
}

type McpText = {
  translate(message: string | MessageDescriptor): string;
  translateError(error: unknown): string;
};

export function listMcpTools(tools: McpTool[]) {
  return tools.map(tool => ({ name: tool.name, description: tool.description, inputSchema: { ...tool.inputSchema, type: "object" as const } }));
}

// 参数校验与执行失败返回 isError；工具不存在或已停用是协议错误。
export async function callMcpTool(
  tools: McpTool[], name: string, args: Record<string, unknown> | undefined,
  signal: AbortSignal, sessionId: string | undefined, text: McpText,
): Promise<CallToolResult> {
  const tool = tools.find(item => item.name === name);
  if (!tool) throw new ProtocolError(ProtocolErrorCode.InvalidParams, text.translate(msg`工具不存在或已停用：${name}`));
  try {
    const parsed = await fromJsonSchema<Record<string, unknown>>(tool.inputSchema)["~standard"].validate(args ?? {});
    if (parsed.issues) throw new Error(parsed.issues.map(issue => issue.message).join("；"));
    return toToolResult(await tool.execute(parsed.value, signal, sessionId));
  } catch (error) {
    return { isError: true, content: [{ type: "text", text: text.translateError(error) }] };
  }
}

export async function readMcpResource(
  resources: NonNullable<McpOptions["resources"]>, uri: string, signal: AbortSignal, text: McpText,
): Promise<ReadResourceResult> {
  try { return await resources.read(uri, signal); }
  catch (error) {
    const failure = error as { status?: number; code?: string } | null;
    const message = text.translateError(error);
    if (failure?.status === 404 || failure?.code === "ENOENT") throw new ProtocolError(ProtocolErrorCode.ResourceNotFound, message);
    if (failure?.status === 400 || error instanceof URIError) throw new ProtocolError(ProtocolErrorCode.InvalidParams, message);
    throw error;
  }
}

export function createMcpRouter(options: McpOptions) {
  const translateMessage = options.translate ?? ((message: string | MessageDescriptor) => translate(message, undefined,
    detectLocale([Intl.DateTimeFormat().resolvedOptions().locale])));
  const translateError = options.translateError ?? ((error: unknown) => translateMessage(error instanceof Error ? error.message : String(error)));
  const createServer = (getSessionId?: () => string | undefined) => {
    const resources = options.resources;
    const server = new McpServer({ name: "coda", version: "0.0.0" }, {
      capabilities: { tools: { listChanged: false }, ...(resources ? { resources: { subscribe: false, listChanged: false } } : {}) },
      instructions: "先调用 getAppState 获取连接和工作区；从 tools/list 读取当前工具参数。业务工具使用 {target: {connectionId, directory}, args: {...}}。工作台与节点必须使用实时工具，禁止直接修改工作台 JSON。"
        + (resources ? "通过 resources/list 发现全局技能和附属资料，再以返回的 URI 调用 resources/read 读取最新内容。" : ""),
    });
    if (resources) {
      server.server.setRequestHandler("resources/list", async (_request, context) => ({ resources: await resources.list(context.mcpReq.signal) }));
      server.server.setRequestHandler("resources/read", (request, context) =>
        readMcpResource(resources, request.params.uri, context.mcpReq.signal, { translate: translateMessage, translateError }));
      server.server.setRequestHandler("resources/templates/list", async () => ({ resourceTemplates: [] }));
    }
    server.server.setRequestHandler("tools/list", async () => ({ tools: listMcpTools(await options.getTools()) }));
    server.server.setRequestHandler("tools/call", async (request, context) => callMcpTool(
      await options.getTools(), request.params.name, request.params.arguments, context.mcpReq.signal, getSessionId?.(),
      { translate: translateMessage, translateError },
    ));
    return server;
  };
  // ACT: 使用支持取消通知的 Streamable HTTP 会话；单进程宿主不持久化 MCP 会话。
  const sessions = new Map<string, NodeStreamableHTTPServerTransport>();
  const router = Router();
  router.use((request, response) => (options.runInRequest ?? ((_request, operation) => operation()))(request, async () => {
    try {
      if (!await options.authorize(request)) {
        response.setHeader("WWW-Authenticate", 'Bearer realm="Coda Bot"');
        response.status(401).json({ jsonrpc: "2.0", id: null, error: { code: -32001, message: translateMessage("MCP 未开启或访问凭证无效") } });
        return;
      }
      const sessionId = request.get("mcp-session-id");
      let transport = sessionId ? sessions.get(sessionId) : undefined;
      if (!sessionId && isInitializeRequest(request.body)) {
        transport = new NodeStreamableHTTPServerTransport({
          sessionIdGenerator: randomUUID,
          onsessioninitialized: id => { sessions.set(id, transport!); },
        });
        transport.onclose = () => {
          if (transport?.sessionId) sessions.delete(transport.sessionId);
        };
        await createServer(() => transport?.sessionId).connect(transport);
      }
      if (!transport) {
        response.status(sessionId ? 404 : 400).json({ jsonrpc: "2.0", id: null, error: { code: -32000, message: translateMessage("MCP 会话不存在，请重新连接") } });
        return;
      }
      await transport.handleRequest(request, response, request.body);
    } catch (error) {
      if (response.headersSent) {
        response.end();
        return;
      }
      console.error(error);
      response.status(500).json({ jsonrpc: "2.0", id: null, error: { code: -32603, message: translateError(error) } });
    }
  }));
  return Object.assign(router, { close: async () => {
    await Promise.all([...sessions.values()].map(transport => transport.close()));
  } });
}
