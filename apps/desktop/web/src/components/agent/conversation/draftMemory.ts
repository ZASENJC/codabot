import type { AnyTagProps } from "x-sender";
import type { AgentMention } from "@coda/contracts/agent/types";
import type { AgentAttachment } from "../types";
import type { QuoteReplyItem } from "./quoteReply";

export type DraftSnapshot = {
  model: AnyTagProps[][] | undefined;
  mentions: AgentMention[];
  attachments: AgentAttachment[];
  quotes?: QuoteReplyItem[];
};

// Harness 输入框里没发出的草稿，按「工程 + 对话文件」记在模块里：对话视图卸载（切换工程、离开 Harness 页面）时存入，
// 同一对话下次挂载时取出填回；还没发过消息的新对话没有文件，按工程记一份。只在本次运行内保留，不写盘。
const drafts = new Map<string, DraftSnapshot>();

export function draftKey(directory: string, sessionFile: string | undefined) {
  return `${directory}\n${sessionFile ?? ""}`;
}

export function keepDraft(key: string, draft: DraftSnapshot) {
  drafts.set(key, draft);
}

export function takeDraft(key: string): DraftSnapshot | undefined {
  const draft = drafts.get(key);
  drafts.delete(key);
  return draft;
}
