import type { Component, InjectionKey, Ref } from "vue";
import type { PrimaryEntryId } from "@coda/contracts/productModules";

// Coda Harness 对宿主的全部依赖：宿主（apps/desktop/web）实现并在加载前安装，包内只经 useHost() 取用，不导入宿主或工作台源码。

export type HarnessProject = {
  directory: string;
  name: string;
};

export type HarnessWorkspace = {
  project: HarnessProject | null;
  readonly projectList: readonly HarnessProject[];
  addProject(path: string, name?: string, signal?: AbortSignal, previousDirectory?: string): Promise<{ project: HarnessProject }>;
};

type ToastInput = string | {
  title?: string;
  message: string;
  type?: "success" | "warning" | "info" | "error";
  duration?: number;
  showClose?: boolean;
  customClass?: string;
  polite?: boolean;
  reportError?: boolean;
  onClick?: () => void;
};
type ShowToast = (options: ToastInput) => { close(): void };
export type HarnessToast = ShowToast & { success: ShowToast; error: ShowToast; warning: ShowToast; info: ShowToast };

export type WorkspacePickerHandle = { chooseDirectory(): Promise<string | null>; readonly selecting: boolean };
export type AgentHandle = { isBusy(): boolean };
export type HarnessAgentScope = { kind: "project"; surface?: "harness" | "work"; directory(): string | undefined };

export type HarnessHost = {
  workspace: HarnessWorkspace;
  hostCapabilities: {
    readonly agent: boolean;
  };
  hasInsetTitlebar: boolean;
  isStandaloneApp?: boolean;
  appMode: Readonly<Ref<PrimaryEntryId>>;
  useMenuCommand(command: "settings", handler: () => void): void;
  agentScopeKey: InjectionKey<HarnessAgentScope>;
  toast: HarnessToast;
  exitHarness(): Promise<unknown> | unknown;
  components: {
    agent: Component;
    settings: Component;
    workspacePicker: Component;
    actionButton: Component;
    modalDialog: Component;
    selectBox: Component;
    selectOption: Component;
    memoryPanel: Component;
    harnessMark?: Component;
  };
};

let installed: HarnessHost | undefined;

// 宿主在加载 Coda Harness 页面前调用一次；同一页面只允许一个宿主。
export function installHarness(host: HarnessHost) {
  if (installed && installed !== host) throw new Error("Harness 宿主已安装，不能替换");
  installed = host;
}

export function useHost(): HarnessHost {
  if (!installed) throw new Error("Harness 宿主尚未安装");
  return installed;
}
