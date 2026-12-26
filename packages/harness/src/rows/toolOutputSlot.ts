// 会话记录下发时截断了长输出（远程 TUI 内核提供）：`toolStep` 展开后可按工具调用取回全文。不提供时照常只显示已有输出。
import type { InjectionKey } from "vue";

export interface ToolOutputSlot {
  /** 这次调用的输出是否被截断且现在能取回全文。 */
  truncated(toolCallId: string): boolean;
  /** 取全文；读不到时返回空串。 */
  load(toolCallId: string): Promise<string>;
}

export const toolOutputSlotKey: InjectionKey<ToolOutputSlot> = Symbol("toolOutputSlot");
