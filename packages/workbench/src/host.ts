import type { Component, MaybeRefOrGetter, Ref, VNode, WatchSource } from "vue";
import type { PaneContext } from "@coda/contracts/pane";
import type { RouteLocationNormalized } from "vue-router";
import type { ProjectManifest, ProjectOrigin, TenantId } from "@coda/contracts/projectManifest";
import type { PrimaryEntryId } from "@coda/contracts/productModules";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";
import type { NodeMenuItem } from "@coda/contracts/nodeMenu";
import type { NodeAiHost } from "@coda/nodes-scaffold/nodeAi";
import type { NodeToolInfo } from "@coda/tools-scaffold/runtime";
import type { CanvasShortcuts } from "./canvasShortcuts";

// 工作台（含 Work 首页与模块页）对宿主的全部依赖：宿主（apps/desktop/web）实现并在加载工作台前安装，工作台内部只经 useHost() 取用，不导入宿主源码。
// 字段名与宿主原导出同名，实现就是宿主那份；改动签名时两边一起改，宿主的 createWorkbenchHost 会在类型检查中拦下不一致。

export type TextSnapshot = { text: string; revision: string; encoding: "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be" };
type WorkspaceEntry = { name: string; path: string; type: "file" | "directory" };

// 工作台「库」里的一项：工程 assets 下生成或导入的图片、视频、音频，就是画布上用的那份文件，不另存副本。
// name 依次取用户起的名字、导入时的原始文件名、生成歌曲的歌名、磁盘文件名；prompt 等只对生成的文件有值。
export type WorkbenchLibraryItem = {
  path: string;
  name: string;
  fileName: string;
  kind: "image" | "video" | "audio";
  source: "generated" | "imported";
  size: number;
  modifiedAt: number;
  renamed: boolean;
  originalName?: string;
  prompt?: string;
  model?: string;
  createdAt?: number;
};

// 工作区文件接口（宿主 lib/workspaceFiles.ts）：不传目录时读取当前工程，传入 ref 或 getter 时每次取最新值。
export type WorkspaceFiles = {
  list(path?: string, signal?: AbortSignal): Promise<{ directory: string; empty: boolean; entries: WorkspaceEntry[] }>;
  stat(path: string, signal?: AbortSignal): Promise<{ size: number; modifiedAt?: number }>;
  read(path: string): Promise<ArrayBuffer>;
  importImage(url: string): Promise<{ path: string; mimeType: string }>;
  // 把系统拖放进来的本机文件（绝对路径）由本机服务直接复制到工程内 target（同扩展名、不存在、父目录已建），只在本机桌面页面可用。
  importLocal(source: string, target: string): Promise<{ path: string; size: number }>;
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
  // 库：列出工程里的媒体文件；改名只改库里的显示名（空字符串恢复默认），不动磁盘文件。
  listLibrary(signal?: AbortSignal): Promise<{ items: WorkbenchLibraryItem[]; truncated: boolean }>;
  renameLibraryItem(path: string, name: string): Promise<{ path: string; name: string }>;
  // 导入画布的文件记下原始文件名并标为导入。
  recordLibraryImports(items: { path: string; originalName: string }[]): Promise<void>;
  // 由本机服务把库里的文件复制到 target（本机绝对目录），同名不覆盖、自动编号；只在本机桌面页面可用。
  exportLibraryItems(paths: string[], target: string): Promise<{ folder: string; exported: { path: string; file: string }[]; failed: { path: string; message: string }[] }>;
};

// 桌面外壳转发的系统拖放事件：x、y 为窗口内容区的物理像素坐标（用 devicePixelRatio 换算为 CSS 像素）。
export type WorkbenchFileDropEvent = { phase: "enter" | "over" | "drop" | "leave"; paths: string[]; x: number; y: number };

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

// 当前工程与最近工程列表（宿主 stores/workspace.ts 的 Pinia store）：Work 首页新建、打开、移除工程，工作台回写加载状态、清单与名称。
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

// 页面控制：工作台挂载后登记，Coda 的工作台调用与对外 MCP 经它操作当前工作区。
export type WorkbenchControlCall = { type: "call"; callId: string; name: string; args: Record<string, unknown>; directory?: string };
export type WorkbenchControl = {
  getState(): { directory: string | null; canvasId: string | null; panel: string; tools: NodeToolInfo[]; document?: unknown };
  call(request: WorkbenchControlCall, signal: AbortSignal): Promise<unknown>;
  flushSave(): Promise<void>;
  stopAgents?(): void;
};

export type WorkbenchGeneralSettings = {
  workCanvasVisible?: boolean;
  workCollabVisible?: boolean;
  nodeMenu: NodeMenuItem[];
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
  // 账号模型目录（宿主 stores/settings.ts 的 ResolvedAiModel）。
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
    readonly revealFile: boolean;
  };
  isWeb: boolean;
  isMobile: boolean;
  isDesktop: boolean;
  isWindowsWindow: boolean;
  isCloudRelay: boolean;
  isRemoteConnection: boolean;
  isStandaloneWorkApp: boolean;
  narrowScreen: Readonly<Ref<boolean>>;
  /** 模块分区上下文（docs/moduleSplitDesign.md MS-D7）：活动分区与可用区域尺寸；取代 window.innerWidth / 视口媒体查询，window 级快捷键只在活动时响应。不提供时按整个视口、始终活动处理。 */
  pane?: PaneContext;
  touchInput: Readonly<Ref<boolean>>;
  appMode: Readonly<Ref<PrimaryEntryId>>;
  /** 宿主统一识别的应用快捷键与原生菜单命令（目录见 @coda/contracts/appShortcuts）。 */
  useMenuCommand(command: AppShortcutId, handler: () => void): void;
  anonymousData: { track(event: UsageEvent): void; observeCanvas(read: () => CanvasSnapshot | undefined): () => void };
  // 登录状态
  requireLogin(): boolean;
  sessionUser(): unknown;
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
  // 系统文件拖放（桌面外壳接管后页面收不到 HTML5 文件放置）；返回取消函数，浏览器与远程页面不会触发。
  onFileDrop(handler: (event: WorkbenchFileDropEvent) => void): () => void;
  // 单端占用、页面控制与进出工作台
  acquireLease(directory: string, ask?: boolean): Promise<boolean>;
  releaseLease(): Promise<void>;
  registerWorkspaceControl(control: WorkbenchControl): void;
  waitForControlValue<T>(read: WatchSource<T | undefined>, signal: AbortSignal): Promise<T>;
  // 离开当前 Work 页面去 to 时页面是否留在后台（不保存、不释放占用、不确认放弃）：画布工作台在切到 Coda 或 Harness 时，
  // 首页与协作空间在切到任何其他一级入口时留在后台，切回时原样继续。
  staysInBackground(to: RouteLocationNormalized): boolean;
  // 失去占用等情况下关闭工作台；在后台保活模式时只关闭后台工作台。
  leaveWorkspace(): unknown;
  // 主人从工作台菜单退出工程，回到 Work 首页（/work）。
  exitProject(): Promise<unknown>;
  // Coda Bot openInWorkspace 卡片或外部命令传入的待进入协作空间 ID。
  pendingWorkspaceId: Ref<string | undefined>;
  // 唤起 Cloudflare Worker 部署引导：Coda Bot 下写入待激活引导意图并切回 /coda；独立 Work App 下由页面内浮窗 Agent 承接。
  startCfDeployGuide(options?: { workspaceName?: string }): Promise<"bot" | "floatingAgent">;
  // 关闭或卸载 Work 模块前触发协作空间未保存检查，与 Science 离开守卫对称。
  registerCollabLeaveGuard(guard: (() => Promise<boolean>) | null): void;
  // 工作台与 Work 首页内嵌的宿主界面；Coda 与 Harness 也在用的组件由宿主提供。
  components: {
    qrCode: Component;
    userMenu: Component;
    settings: Component;
    agent: Component;
    mentionThumbnail: Component;
    workspacePicker: Component;
    workMark: Component;
    actionButton: Component;
    dropdownMenu: Component;
    dropdownItem: Component;
    // 沉浸式图片编辑浮层（描述修改、局部重绘、标记、打光、多角度、裁切与切分）。
    imageEditor?: Component;
    // 设计规范 §11.4：8 辐条加载转圈。
    spinnerIcon: Component;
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
