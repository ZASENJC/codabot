// 工具调用对应的子代理或后台任务（远程 Claude Code / Antigravity 内核提供，设计 harnessTermViewDesign TV5）：消息流里的子代理小块、
// 展开后的结果与会话记录都从这里取实时状态。不提供时（本机 ACP 内核）只用工具调用自身的状态与输出。
import type { Component, InjectionKey } from "vue";

export type SubagentTask = {
  kind: "subagent" | "background";
  status: "running" | "waiting" | "completed" | "failed" | "stopped";
  title: string;
  subagentType?: string;
  /** 运行中的当前动作与已运行时间。 */
  activity?: string;
  elapsed?: string;
  /** 返回结果：后台子代理的结果晚于工具调用返回，工具自身的输出里没有。 */
  result?: string;
  /** 长结果只带开头。 */
  truncated?: boolean;
  /** 完成通知里的一句说明，失败时是原因。 */
  summary?: string;
  usage?: { tokens?: number; toolUses?: number; durationMs?: number };
};

export interface SubagentSlot {
  /** 工具调用 id → 子代理 id；没有子代理时返回 `undefined`。 */
  agentOf(toolCallId: string): string | undefined;
  /** 工具调用 id → 它启动的子代理或后台任务的最新状态。 */
  taskOf(toolCallId: string): SubagentTask | undefined;
  /** 类型、模型、步数与用量，按显示顺序。 */
  metaOf(toolCallId: string): string[];
  /** 取回被截断的完整结果，读不到时返回空串；会话已结束、取不到全文时为空。 */
  loadResult?: (toolCallId: string) => Promise<string>;
  /** 子代理自己的会话记录：props `agentId`、`running`、`hidePrompt`（指令另有一栏，不再重复开头那条）。 */
  view: Component;
}

export const subagentSlotKey: InjectionKey<SubagentSlot> = Symbol("subagentSlot");
