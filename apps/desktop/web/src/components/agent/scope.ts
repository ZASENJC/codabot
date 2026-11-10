import { inject, type InjectionKey } from "vue";
import { useWorkspaceStore } from "@/stores/workspace";

// 对话组件的作用域：project 为当前工程的内置 Agent；bot 的会话在 Coda 工作区，发送走 /api/bot，不借用 Work 的工作台。
export type AgentScope = {
  kind: "project" | "bot";
  directory(): string | undefined;
  workspace?(): string | undefined;
  storeId?(): string | undefined;
};

export const agentScopeKey: InjectionKey<AgentScope> = Symbol("agentScope");

export function useAgentScope(): AgentScope {
  const scope = inject(agentScopeKey, undefined);
  if (scope) return scope;
  const workspaceStore = useWorkspaceStore();
  return { kind: "project", directory: () => workspaceStore.project?.directory };
}
