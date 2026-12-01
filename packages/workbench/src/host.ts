import type { Component, InjectionKey, MaybeRefOrGetter, Ref, VNode, WatchSource } from "vue";
import type { RouteLocationNormalized } from "vue-router";
import type { ProjectManifest, ProjectOrigin, TenantId } from "@coda/contracts/projectManifest";
import type { PrimaryEntryId } from "@coda/contracts/productModules";
import type { NodeMenuItem } from "@coda/contracts/nodeMenu";
import type { NodeAiHost } from "@coda/nodes-scaffold/nodeAi";
import type { NodeToolInfo } from "@coda/tools-scaffold/runtime";
import type { CanvasShortcuts } from "./canvasShortcuts";

// 工作台（含 Work 首页与模块页）对宿主的全部依赖：宿主（apps/desktop/web）实现并在加载工作台前安装，工作台内部只经 useHost() 取用，不导入宿主源码。
// 字段名与宿主原导出同名，实现就是宿主那份；改动签名时两边一起改，宿主的 createWorkbenchHost 会在类型检查中拦下不一致。

export type TextSnapshot = { text: string; revision: string; encoding: "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be" };
type WorkspaceEntry = { name: string; path: string; type: "file" | "directory" };

// 工作区文件接口（宿主 lib/workspaceFiles.ts）：不传目录时读取当前工程，传入 ref 或 getter 时每次取最新值。
export type WorkspaceFiles = {
  list(path?: string, signal?: AbortSignal): Promise<{ directory: string; empty: boolean; entries: WorkspaceEntry[] }>;
  stat(path: string, signal?: AbortSignal): Promise<{ size: number }>;
  read(path: string): Promise<ArrayBuffer>;
  importImage(url: string): Promise<{ path: string; mimeType: string }>;
  cloneProject(project: { url: string; name: string }, signal?: AbortSignal): Promise<{ directory: string }>;
  acquireUrl(path: string, mimeType?: string): { url: Promise<string>; release(): void };
  readText(path: string, maxBytes?: number, signal?: AbortSignal): Promise<string>;
  readJson<T = unknown>(path: string, signal?: AbortSignal): Promise<T>;
  readTextSnapshot(path: string, options?: { maxBytes?: number; signal?: AbortSignal }): Promise<TextSnapshot>;
  writeTextSnapshot(path: string, text: string, snapshot: Pick<TextSnapshot, "revision" | "encoding">): Promise<string>;
  write(path: string, content: string | Blob | ArrayBuffer, exclusive?: boolean, signal?: AbortSignal): Promise<void>;
  writeAudioResult(path: string, content: Blob): Promise<void>;
  writeJson(path: string, data: unknown, exclusive?: boolean): Promise<void>;
  rename(path: string, target: string): Promise<void>;
  copy(path: string, target: string): Promise<void>;
  reveal(path: string): Promise<void>;
  openFile(path: string): Promise<void>;
  remove(path: string, recursive?: boolean): Promise<void>;
  mkdir(path: string, recursive?: boolean): Promise<void>;
};

// 最近工程列表里的一项（宿主 stores/workspace.ts 的 Project）。
export type WorkbenchProject = {
  directory: string;
  name: string;
  lastOpenedAt: number;
  projectId?: string;
  origin?: ProjectOrigin;
  siteId?: TenantId | null;
  userId?: string | null;
};
type OpenedProject = { project: WorkbenchProject; manifest: ProjectManifest; created: boolean };

// 当前工程与最近工程列表（宿主 stores/workspace.ts 的 Pinia store）：Work 首页与模块页新建、打开、移除工程，工作台回写加载状态、清单与名称。
export type WorkbenchWorkspace = {
  project: WorkbenchProject | null;
  readonly projectList: WorkbenchProject[];
  manifest: ProjectManifest | null;
  projectLoading: boolean;
  readonly projectLoadingVisible: boolean;
  addProject(path: string, name?: string, signal?: AbortSignal, previousDirectory?: string): Promise<OpenedProject>;
  openProject(path: string, previousDirectory?: string, signal?: AbortSignal): Promise<OpenedProject>;
  updateManifest(directory: string, value: ProjectManifest): void;
  renameProject(path: string, name: string): void;
  removeProject(path: string): void;
  setEditing(value: boolean): void;
  loadRelayProjects(): Promise<void>;
  blankCanvas(): object;
};

// 桌面账号状态（宿主 lib/cloudClient.ts 的 DesktopAccount），DSH 模块页按它选择账号模型。
export type WorkbenchAccount = {
  enabled: boolean;
  signedIn: boolean;
  tenant?: TenantId;
  user?: { id: string; username: string; displayName: string; email?: string; tenant?: TenantId };
};

// 宿主的提示与确认框（components/ui/toast.ts、confirmDialog.ts）。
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
export type WorkbenchToast = ShowToast & { success: ShowToast; error: ShowToast; warning: ShowToast; info: ShowToast };
type ConfirmOptions = {
  confirmButtonText?: string;
  cancelButtonText?: string;
  type?: "warning" | "info" | "success" | "error";
  inputValue?: string;
  inputPlaceholder?: string;
  inputPattern?: RegExp;
  inputErrorMessage?: string;
  inputValidator?: (value: string) => boolean | string;
  closeOnClickModal?: boolean;
  closeOnPressEscape?: boolean;
  showClose?: boolean;
};
export type WorkbenchConfirmDialog = {
  confirm(message: string | VNode, title?: string, options?: ConfirmOptions): Promise<"confirm">;
  alert(message: string | VNode, title?: string, options?: ConfirmOptions): Promise<"confirm">;
  prompt(message: string | VNode, title?: string, options?: ConfirmOptions): Promise<{ value: string; action: "confirm" }>;
};

// 宿主组件经 ref 暴露的方法。
export type WorkspacePickerHandle = { chooseDirectory(): Promise<string | null>; readonly selecting: boolean };
export type UserMenuHandle = { openConnect(): void };
export type AgentHandle = { isBusy(): boolean };
// 内置 Agent 对话组件的作用域（宿主 components/agent/scope.ts）：独立打开的 pi Agent 用它指定工程目录。
export type WorkbenchAgentScope = { kind: "project"; directory(): string | undefined };

// 页面控制：工作台挂载后登记，Coda 的工作台调用与对外 MCP 经它操作当前工作区。
export type WorkbenchControlCall = { type: "call"; callId: string; name: string; args: Record<string, unknown>; directory?: string };
export type WorkbenchControl = {
  getState(): { directory: string | null; canvasId: string | null; panel: string; tools: NodeToolInfo[]; document?: unknown };
  call(request: WorkbenchControlCall, signal: AbortSignal): Promise<unknown>;
  flushSave(): Promise<void>;
};

export type WorkbenchGeneralSettings = {
  nodeMenu: NodeMenuItem[];
  canvasCompositingEnabled: boolean;
  canvasEdgeAnimationEnabled: boolean;
  canvasEdgeColorMode: string;
  canvasEdgeColor: string;
  canvasShortcuts: CanvasShortcuts;
};

type UsageEvent = "workspace.canvas" | "workspace.document";
type CanvasSnapshot = { nodes: readonly { type?: string }[]; edgeCount: number };

export type WorkbenchHost = {
  // 文件、工程与设置
  useWorkspaceFiles(directory?: MaybeRefOrGetter<string | undefined>): WorkspaceFiles;
  workspace: WorkbenchWorkspace;
  settings: Ref<Record<string, unknown>>;
  saveSettings(update?: (current: Record<string, unknown>) => Record<string, unknown> | undefined): Promise<unknown>;
  settingsStorage: { getItem(key: string): string | null; setItem(key: string, value: string): void };
  generalSettings: Readonly<Ref<WorkbenchGeneralSettings>>;
  // 账号模型目录（宿主 stores/settings.ts 的 ResolvedAiModel）；DSH 模块页按分类字段分组展示。
  modelChoices: Readonly<Ref<readonly {
    modelId: string;
    label: string;
    providerLabel: string;
    streaming?: boolean;
    category?: string;
    categoryOrder?: number;
    group?: string;
    vendor?: string;
  }[]>>;
  effectiveCloudSite: NodeAiHost["siteId"];
  prepareCloudProject(directory: string): Promise<{ siteId: ReturnType<NodeAiHost["siteId"]>; manifest: ProjectManifest }>;
  ai: Pick<NodeAiHost, "run">;
  darkTheme: Readonly<Ref<boolean>>;
  changeTheme(theme: string, point?: { x: number; y: number }): void;
  // 运行环境
  hostCapabilities: {
    readonly agent: boolean;
    readonly modules: boolean;
    readonly assetLibrary: boolean;
    readonly revealFile: boolean;
    readonly desktopAccount: boolean;
  };
  isWeb: boolean;
  isMobile: boolean;
  isDesktop: boolean;
  isWindowsWindow: boolean;
  isCloudRelay: boolean;
  isRemoteConnection: boolean;
  hasInsetTitlebar: boolean;
  localDirectorySupported: boolean;
  narrowScreen: Readonly<Ref<boolean>>;
  touchInput: Readonly<Ref<boolean>>;
  appMode: Readonly<Ref<PrimaryEntryId>>;
  harnessAvailable?: Readonly<Ref<boolean>>;
  // 已移除首次分屏，保留兼容 v4 工作台签名包（恒为 true），下一次升 workbenchHostVersion 时移除。
  modeChosen: Readonly<Ref<boolean>>;
  useMenuCommand(command: "settings", handler: () => void): void;
  anonymousData: { track(event: UsageEvent): void; observeCanvas(read: () => CanvasSnapshot | undefined): () => void };
  // 线上 Web 的登录与本地文件夹授权
  requireLogin(): boolean;
  sessionUser(): unknown;
  forgetLocalDirectory(key: string): Promise<void>;
  // 桌面账号与账号模型（DSH 模块页）
  peekDesktopAccount(): WorkbenchAccount | undefined;
  readAccount(siteId?: TenantId): Promise<WorkbenchAccount>;
  isStaleAccountError(error: unknown): boolean;
  selectedSite(): TenantId;
  selectSite(siteId: TenantId): void;
  refreshAiModels(): Promise<unknown>;
  // 宿主的提示、确认框与指针跟随动效
  toast: WorkbenchToast;
  confirmDialog: WorkbenchConfirmDialog;
  createEasedFollow(options: { read(): number; apply(value: number): void; settle: number }): { readonly target: number; to(value: number): void; stop(): void };
  // 剪贴板与下载
  readClipboardFiles(): Promise<File[]>;
  readClipboardText(): Promise<string>;
  writeClipboardImage(image: Blob): Promise<void>;
  writeClipboardText(text: string): Promise<void>;
  saveFile(content: Blob | (() => Promise<Blob>), fileName: string): Promise<boolean>;
  // 单端占用、页面控制与进出工作台
  acquireLease(directory: string, ask?: boolean): Promise<boolean>;
  releaseLease(): Promise<void>;
  mcpEnabled(): boolean;
  setMcpEnabled(enabled: boolean): Promise<unknown>;
  registerWorkspaceControl(control: WorkbenchControl): void;
  waitForControlValue<T>(read: WatchSource<T | undefined>, signal: AbortSignal): Promise<T>;
  agentScopeKey: InjectionKey<WorkbenchAgentScope>;
  // 切到 Coda 时工作台是否留在后台继续运行（不保存、不释放占用）。
  staysInBackground(to: RouteLocationNormalized): boolean;
  // 失去占用等情况下关闭工作台；在 Coda 时只关闭后台工作台。
  leaveWorkspace(): unknown;
  // 主人从工作台菜单退出工程，回到 Work 首页。
  exitProject(): Promise<unknown>;
  // 工作台、Work 首页与模块页内嵌的宿主界面；Coda 也在用的组件（目录选择、账号、背景、界面基础组件）由宿主提供同一份。
  components: {
    qrCode: Component;
    userMenu: Component;
    settings: Component;
    accountPanel: Component;
    agent: Component;
    mentionThumbnail: Component;
    messageMarkdown: Component;
    workspacePicker: Component;
    workMark: Component;
    bg: Component;
    actionButton: Component;
    modalDialog: Component;
    dropdownMenu: Component;
    dropdownItem: Component;
    selectBox: Component;
    selectGroup: Component;
    selectOption: Component;
    textInput: Component;
  };
};

let installed: WorkbenchHost | undefined;

// 宿主在加载工作台页面前调用一次；同一页面只允许一个宿主。
export function installWorkbench(host: WorkbenchHost) {
  if (installed && installed !== host) throw new Error("工作台宿主已安装，不能替换");
  installed = host;
}

export function useHost(): WorkbenchHost {
  if (!installed) throw new Error("工作台宿主尚未安装");
  return installed;
}
