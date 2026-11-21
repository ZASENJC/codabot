import type { ExtensionToolContext, ToolDefinition } from "@earendil-works/pi-coding-agent";
import type { HostKernelTool } from "@/agent/kernel/tools";
import { t } from "@/lib/i18n";

export function toPiTool(tool: HostKernelTool): ToolDefinition {
  return {
    name: tool.name, label: tool.label, description: tool.description, parameters: tool.parameters,
    ...(tool.sequential ? { executionMode: "sequential" } : {}),
    async execute(callId, args, signal = new AbortController().signal, onUpdate) {
      signal.throwIfAborted();
      const result = await tool.execute(args as Record<string, unknown>, signal, { callId, update: partial => onUpdate?.(partial) });
      if (result.isError) throw new Error(result.content.filter(part => part.type === "text").map(part => part.text).join("\n") || `${tool.name}: tool failed`);
      return result;
    },
  };
}

// MCP 不提供 Agent 會話；v1 插件只取得原有的 cwd、取消訊號與瀏覽器會話 ID。
export function executeToolForMcp(tool: ToolDefinition, args: Record<string, unknown>, signal: AbortSignal, cwd: string, sessionId?: string) {
  const context = new Proxy({ cwd, mode: "rpc", hasUI: false, model: undefined, signal, sessionManager: { getSessionId: () => sessionId ? `mcp:${sessionId}` : "mcp" } }, {
    get(value, key) { if (Reflect.has(value, key)) return Reflect.get(value, key); throw new Error(t`MCP 不提供内置 Agent 会话能力：${String(key)}`); },
  }) as unknown as ExtensionToolContext;
  return tool.execute(crypto.randomUUID(), args, signal, undefined, context);
}
