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
export type AgentHandle = {
  isBusy(): boolean;
  /** 向当前对话发送一条消息；对话正忙、不可用或输入框里有未发送的草稿时返回 `false`（不覆盖草稿）。 */
  send?(text: string): boolean;
};
export type HarnessAgentScope = { kind: "project"; surface?: "harness" | "work"; directory(): string | undefined };

/** 远程请求失败：携带 HTTP 状态与路由错误码（`HarnessRemoteErrorCode`，网络类失败时为空）。 */
export type HarnessRemoteRequestError = Error & { status: number; code: string };

/** 桌面外壳转发的系统拖放事件：`x`、`y` 为窗口内容区的物理像素坐标（用 `devicePixelRatio` 换算为 CSS 像素）。 */
export type HarnessFileDropEvent = {
  phase: "enter" | "over" | "drop" | "leave";
  paths: string[];
  x: number;
  y: number;
};

/** 宿主提供的远程 VPS 桥：只封装请求头、信封与本机能力，业务路由由包内按 `@coda/contracts/harnessRemote` 调用。 */
export type HarnessRemoteBridge = {
  /** 请求 `/api/harness/remote` 下的路由并解开 `{code,data,message}` 信封；失败抛 `HarnessRemoteRequestError`。 */
  request<T>(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown, signal?: AbortSignal): Promise<T>;
  /** 读取 NDJSON 事件流，逐行回调（忽略空心跳行）；流结束或中断时 resolve / reject，由调用方决定重连。 */
  stream(path: string, onEvent: (event: unknown) => void, signal: AbortSignal): Promise<void>;
  revealInFileManager(path: string): Promise<void>;
  /** 仅 http / https。 */
  openExternal(url: string): Promise<void>;
  /** 订阅桌面外壳转发的系统文件拖放（仅桌面外壳提供）；返回取消订阅函数。 */
  onFileDrop?(handler: (event: HarnessFileDropEvent) => void): () => void;
  /** H2a：从远端拖出文件到本机。 */
  startFileDrag?(paths: string[]): Promise<void>;
};

export type HarnessHost = {
  remote: HarnessRemoteBridge;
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
    checkBox: Component;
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
