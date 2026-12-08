// 工具调用对应的子代理记录（远程 Claude Code 内核提供，设计 harnessTermViewDesign TV5）：`toolStep` 展开时，若这次调用有子代理，
// 就在参数与输出之下渲染宿主给的 `view`（props `agentId`）。不提供时（agy 等内核）照常只显示参数与输出。
import type { Component, InjectionKey } from "vue";

export interface SubagentSlot {
  /** 工具调用 id → 子代理 id；没有子代理时返回 `undefined`。 */
  agentOf(toolCallId: string): string | undefined;
  view: Component;
}

export const subagentSlotKey: InjectionKey<SubagentSlot> = Symbol("subagentSlot");
