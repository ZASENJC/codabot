import { inject, type Component, type InjectionKey } from "vue";
import type { SlashActionItem } from "@coda/contracts/agent/types";
import type { ResolvedDialogFile } from "@/lib/codaFiles";
import { useWorkspaceStore } from "@/stores/workspace";
import type { AgentHistory } from "./types";

export type GroupMentionMember = { file: string; name: string; storeId: string };

// 对话组件的作用域：project 为当前工程的内置 Agent；bot 的会话在 Coda 工作区，发送走 /api/bot，不借用 Work 的工作台。
export type AgentScope = {
  kind: "project" | "bot";
  surface?: "harness" | "work";
  directory(): string | undefined;
  // Harness 左栏也会读取和修改历史，发起请求时领取本次回执的提交函数。
  beginHistoryRead?(directory: string): (listed: AgentHistory[]) => AgentHistory[] | undefined;
  beginRename?(directory: string, file: string): (name: string) => boolean;
  sessionStart?: Component;
  // Harness 提供的 @ 工程文件浮层，参数与事件见 packages/harness/src/fileMentionMenu.vue；没有时 Harness 里 @ 只是普通文字。
  fileMentionMenu?: Component;
  slashActions?(): readonly SlashActionItem[];
  workspace?(): string | undefined;
  storeId?(): string | undefined;
  group?(): boolean;
  groupMembers?(): GroupMentionMember[];
  // 页面本地口令（如 Coda 页的「打印我今天的用量小票」）：返回 true 表示已在页面处理，这条消息不再发给模型。
  command?(prompt: string): boolean;
  // Coda 页对话定位条的挂载点（满宽的对话页根节点），让定位条贴近窗口右缘。
  locatorHost?(): HTMLElement | undefined;
  // Harness 等带右侧检视栏的宿主：把指定受控浏览器会话在侧边栏展开显示；返回 true 表示宿主已接管。
  openBrowserInSidebar?(sessionId?: string): boolean;
  // Coda Bot 桌面端对话页内嵌文档预览抽屉；返回 true 表示宿主已接管预览，不再外跳系统默认应用。
  previewDocument?(file: ResolvedDialogFile, botFile?: string): boolean;
};

export const agentScopeKey: InjectionKey<AgentScope> = Symbol("agentScope");

export function useAgentScope(): AgentScope {
  const scope = inject(agentScopeKey, undefined);
  if (scope) return scope;
  const workspaceStore = useWorkspaceStore();
  return { kind: "project", directory: () => workspaceStore.project?.directory };
}
