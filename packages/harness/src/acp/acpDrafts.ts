import type { AcpPromptAttachment } from "@coda/contracts/harnessAcp";

export type AcpDraft = { text: string; attachments: { label: string; payload: AcpPromptAttachment }[] };
export type AcpDraftTarget = { directory: string; sessionId: string; fresh: boolean };

// agy 输入框里没发出的草稿，按「工程 + 会话」记在模块里：切换会话时存下当前会话的、换上目标会话的；切换内核、离开 Harness 页面
// 卸载输入框时也存下，回来取出填回。还没发过消息的新对话按工程记一份（重新进入页面后草稿会话会换新 id）。只在本次运行内保留，不写盘。
const drafts = new Map<string, AcpDraft>();

function keyOf(target: AcpDraftTarget) {
  return `${target.directory}\n${target.fresh ? "" : target.sessionId}`;
}

export function keepAcpDraft(target: AcpDraftTarget, draft: AcpDraft) {
  if (draft.text.trim() || draft.attachments.length) drafts.set(keyOf(target), draft);
  else drafts.delete(keyOf(target));
}

export function takeAcpDraft(target: AcpDraftTarget): AcpDraft | undefined {
  const key = keyOf(target);
  const draft = drafts.get(key);
  drafts.delete(key);
  return draft;
}

// 同一会话从新对话转为正式（第一条消息的回显到达）不算换会话：输入框照旧，期间新打的字不被搬走。
export function sameDraftSession(a: AcpDraftTarget, b: AcpDraftTarget) {
  return a.directory === b.directory && a.sessionId === b.sessionId;
}
