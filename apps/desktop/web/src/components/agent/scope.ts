import { inject, type InjectionKey } from "vue";
import type { SlashActionItem } from "@coda/contracts/agent/types";
import { useWorkspaceStore } from "@/stores/workspace";

export type GroupMentionMember = { file: string; name: string; storeId: string };

export type DialogFileLinkTarget = {
  directory: string;
  path: string;
  absolutePath: string;
  line?: number;
  endLine?: number;
  fallbackDirectory?: string;
  fallbackPath?: string;
};

// 对话组件的作用域：project 为当前工程的内置 Agent；bot 的会话在 Coda 工作区，发送走 /api/bot，不借用 Work 的工作台。
export type AgentScope = {
  kind: "project" | "bot";
  surface?: "harness" | "work";
  directory(): string | undefined;
  slashActions?(): readonly SlashActionItem[];
  workspace?(): string | undefined;
  storeId?(): string | undefined;
  group?(): boolean;
  groupMembers?(): GroupMentionMember[];
  // 页面本地口令（如 Coda 页的「打印我今天的用量小票」）：返回 true 表示已在页面处理，这条消息不再发给模型。
  command?(prompt: string): boolean;
  // Coda 页对话定位条的挂载点（满宽的对话页根节点），让定位条贴近窗口右缘。
  locatorHost?(): HTMLElement | undefined;
  // 接管对话里点击文件链接的打开动作（如 Harness 在右侧查看 diff 或文件）；返回 false 时回退系统默认打开。
  openFile?(file: DialogFileLinkTarget): Promise<boolean | void> | boolean | void;
};

export const agentScopeKey: InjectionKey<AgentScope> = Symbol("agentScope");

export function useAgentScope(): AgentScope {
  const scope = inject(agentScopeKey, undefined);
  if (scope) return scope;
  const workspaceStore = useWorkspaceStore();
  return { kind: "project", directory: () => workspaceStore.project?.directory };
}
