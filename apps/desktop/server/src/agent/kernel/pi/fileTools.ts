import type { HostToolDefinition } from "@coda/agent-kernel";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";

// 宿主包装后的 execute 是唯一执行入口；保留原对象上的内置参数预处理与插件元数据。
export function toPiToolDefinition(tool: HostToolDefinition): ToolDefinition {
  return tool;
}
