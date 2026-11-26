import type { HostToolDefinition } from "@coda/agent-kernel";
import type { HostKernelTool } from "./tools";
import { t } from "@/lib/i18n";

export { createFileToolSdk } from "../tools/fileSdk";
export { createHostBashTool } from "../tools/shellTool";

export function toHostToolDefinition(tool: HostKernelTool): HostToolDefinition {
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

// MCP 不提供 Agent 会话；只提供原有的 cwd、取消信号与浏览器会话 ID。
export function executeToolForMcp(tool: HostToolDefinition, args: Record<string, unknown>, signal: AbortSignal, cwd: string, sessionId?: string) {
  const context = new Proxy({ cwd, mode: "rpc", hasUI: false, model: undefined, signal, sessionManager: { getSessionId: () => sessionId ? `mcp:${sessionId}` : "mcp" } }, {
    get(value, key) { if (Reflect.has(value, key)) return Reflect.get(value, key); throw new Error(t`MCP 不提供内置 Agent 会话能力：${String(key)}`); },
  });
  return tool.execute(crypto.randomUUID(), args, signal, undefined, context);
}
