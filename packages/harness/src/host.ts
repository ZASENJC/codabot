import type { Component, InjectionKey, MaybeRefOrGetter, Ref, VNode } from "vue";
import type { PaneContext } from "@coda/contracts/pane";
import type { PrimaryEntryId } from "@coda/contracts/productModules";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";
import type { AgentSubAgent, SlashActionItem } from "@coda/contracts/agent/types";
import type { HarnessKernelId } from "@coda/contracts/harnessAcp";
import type { HarnessKernelPrefs } from "@coda/contracts/harnessKernels";

// Coda Harness 对宿主的全部依赖（harnessHostVersion = 7）：宿主（apps/desktop/web）实现并在加载前安装，
// 包内只经 useHost() 取用，不导入宿主或工作台源码。

export type HarnessProject = {
  directory: string;
  name: string;
  lastOpenedAt?: number;
};

export type HarnessWorkspace = {
  project: HarnessProject | null;
  readonly projectList: readonly HarnessProject[];
  addProject(path: string, name?: string, signal?: AbortSignal, previousDirectory?: string): Promise<{ project: HarnessProject }>;
  removeProject?(path: string): void;
};

export type HarnessTextSnapshot = {
  text: string;
  revision: string;
  encoding: "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be";
};

export type HarnessWorkspaceEntry = {
  name: string;
  path: string;
  type: "file" | "directory";
};

export type HarnessWorkspaceFiles = {
  list(path?: string, signal?: AbortSignal): Promise<{ directory: string; empty: boolean; entries: HarnessWorkspaceEntry[] }>;
  stat(path: string, signal?: AbortSignal): Promise<{ size: number }>;
  read(path: string): Promise<ArrayBuffer>;
  acquireUrl(path: string, mimeType?: string): { url: Promise<string>; release(): void };
  readText(path: string, maxBytes?: number, signal?: AbortSignal): Promise<string>;
  readTextSnapshot(path: string, options?: { maxBytes?: number; signal?: AbortSignal }): Promise<HarnessTextSnapshot>;
  writeTextSnapshot(path: string, text: string, snapshot: Pick<HarnessTextSnapshot, "revision" | "encoding">): Promise<string>;
  write(path: string, content: string | Blob | ArrayBuffer, exclusive?: boolean, signal?: AbortSignal): Promise<void>;
  rename(path: string, target: string): Promise<void>;
  remove(path: string, recursive?: boolean): Promise<void>;
  mkdir(path: string, recursive?: boolean): Promise<void>;
  /** 在系统文件管理器里选中；空串打开工程目录本身。 */
  reveal(path: string): Promise<void>;
  openFile(path: string): Promise<void>;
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
export type HarnessArchiveToastOptions = {
  archivingLabel?: string;
  archivedLabel?: string;
  undoLabel?: string;
  undoneLabel?: string;
  countdownMs?: number;
  onUndo: () => void | Promise<void>;
  onComplete?: () => void;
};
export type HarnessToast = ShowToast & {
  success: ShowToast;
  error: ShowToast;
  warning: ShowToast;
  info: ShowToast;
  archive?: (options: HarnessArchiveToastOptions) => { close(): void };
};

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

export type HarnessConfirmDialog = {
  confirm(message: string | VNode, title?: string, options?: ConfirmOptions): Promise<"confirm">;
  alert(message: string | VNode, title?: string, options?: ConfirmOptions): Promise<"confirm">;
  prompt(message: string | VNode, title?: string, options?: ConfirmOptions): Promise<{ value: string; action: "confirm" }>;
};

export type HarnessAgentHistory = {
  file: string;
  name: string;
  modified: string;
  messageCount: number;
  archived?: boolean;
  /** 所属内核标识；缺省为 `codacli`，本机外部内核为 `"acp:agy"`、`"acp:dsh"` 或 `"acp:codex"`，远程 TUI 会话为 `"tui:claudeCode"`、`"tui:agy"` 或 `"tui:codex"`。 */
  kernel?: HarnessKernelId;
  /** 远程 TUI 会话是否在线已连接（所属主机已连接且远端终端处于运行态）。 */
  remoteConnected?: boolean;
};

export type HarnessAgentState = {
  name: string;
  sessionFile?: string;
  parentFile?: string;
  subAgents: AgentSubAgent[];
  history: HarnessAgentHistory[];
  runningFiles: string[];
  loading: boolean;
  historyLoading: boolean;
  initialized: boolean;
};

export type HarnessQuoteItem = {
  id: string;
  text: string;
  /** 针对该条引用的一一对应回复（与 Science `comment` 语义对齐）。 */
  reply?: string;
  source?: string;
  sourceMessageId?: string;
  truncated?: boolean;
};

export type WorkspacePickerHandle = { chooseDirectory(): Promise<string | null>; readonly selecting: boolean };
export type AgentHandle = {
  isBusy(): boolean;
  /** 立即停止当前组件内所有运行中的会话流。 */
  stopAll?(): void;
  /** 向当前对话发送一条消息；对话正忙、不可用或输入框里有未发送的草稿时返回 `false`（不覆盖草稿）。 */
  send?(text: string): boolean;
  /** 仅将外部参考草稿预填进输入框，不自动发送；不可用时返回 `false`。 */
  fillPrompt?: (prompt: string, options?: { append?: boolean }) => Promise<boolean> | boolean;
  /** 将会话中选中的片段挂入输入框引用托盘，供用户补充回复后一并发送；不可用时返回 `false`。 */
  addQuote?: (quote: HarnessQuoteItem) => Promise<boolean> | boolean;
  /** 远程联调：把远端来信投到已打开的会话 `sessionFile`（可不在前台），带 `linkMessageId` 发起回合；会话没打开或正忙时返回 `false`。旧宿主没有。 */
  sendLink?(link: { sessionFile: string; messageId: string; text: string; source: string; kind: "ask" | "tell"; hostId?: string }): boolean;
  newConversation?: () => Promise<void> | void;
  selectConversation?: (file: string) => Promise<void> | void;
  renameConversation?: (file: string, value: string) => Promise<void> | void;
  /** 返回 `false` 表示没有删除（已提示原因）；旧宿主不返回值。 */
  removeConversation?: (file: string) => Promise<boolean | void> | boolean | void;
  /** 返回 `false` 表示未完成归档状态切换（已提示原因）；旧宿主不返回值。 */
  archiveConversation?: (file: string, archived: boolean) => Promise<boolean | void> | boolean | void;
  loadHistory?: (openLatest?: boolean) => Promise<void> | void;
  backToParent?: () => void;
  focusInput?: () => void;
};
export type HarnessAgentScope = {
  kind: "project";
  surface?: "harness" | "work";
  directory(): string | undefined;
  beginHistoryRead?(directory: string): (listed: HarnessAgentHistory[]) => HarnessAgentHistory[] | undefined;
  beginRename?(directory: string, file: string): (name: string) => boolean;
  sessionStart?: Component;
  /** 宿主输入框里的 @ 工程文件浮层（`fileMentionMenu.vue`）；旧宿主忽略此项。 */
  fileMentionMenu?: Component;
  slashActions?(): readonly SlashActionItem[];
  openBrowserInSidebar?(sessionId?: string): boolean;
};

/** 远程请求失败：携带 HTTP 状态与路由错误码（`HarnessRemoteErrorCode`，网络类失败时为空）。 */
/** `hostId`：出错的主机，取自失败信封的 `data.hostId`（目前只有 `HOST_KEY_CHANGED` 填写，经跳板连接时可能是途经的一跳）。 */
export type HarnessRemoteRequestError = Error & { status: number; code: string; hostId?: string };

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
  /** 在系统文件管理器里选中本机的文件或目录，不打开；`path` 为完整路径，可以在工程以外，不收网络位置。 */
  revealInFileManager(path: string): Promise<void>;
  /** 仅 http / https。 */
  openExternal(url: string): Promise<void>;
  /** 写入本机剪贴板文本。桌面外壳走原生剪贴板，不受 WebView 只认按键、点击当下写入的限制；不提供时用 `navigator.clipboard`。 */
  writeClipboard?(text: string): Promise<void>;
  /** 读取本机剪贴板文本（没有文字为空），供终端右键菜单「粘贴」。桌面外壳走原生剪贴板；不提供时用 `navigator.clipboard`。 */
  readClipboard?(): Promise<string>;
  /** 订阅桌面外壳转发的系统文件拖放（仅桌面外壳提供）；返回取消订阅函数。 */
  onFileDrop?(handler: (event: HarnessFileDropEvent) => void): () => void;
  /** H2a：从远端拖出文件到本机。 */
  startFileDrag?(paths: string[]): Promise<void>;
};

/** Harness 会话的后台服务（codacli 的 bash 以 background 启动，挂在会话上跨回合运行）。 */
export type HarnessSessionService = {
  id: string;
  command: string;
  cwd: string;
  pid: number;
  /** 毫秒时间戳。 */
  startedAt: number;
  status: "running" | "exited" | "stopped";
  exitCode: number | null;
  endedAt: number | null;
  /** 输出里识别到的本机地址（只认回环地址）。 */
  urls: string[];
};
export type HarnessSessionServiceOutput = HarnessSessionService & { output: string; truncated: boolean };

/** 宿主提供的会话后台服务桥（`/api/agent/services*`，仅本机主人页面）。 */
export type HarnessServicesBridge = {
  list(directory: string, sessionFile: string, signal?: AbortSignal): Promise<HarnessSessionService[]>;
  output(directory: string, sessionFile: string, id: string, signal?: AbortSignal): Promise<HarnessSessionServiceOutput>;
  /** 停止并移出列表；已退出的服务同样移除。 */
  stop(directory: string, sessionFile: string, id: string): Promise<void>;
  /** 工程内挂着运行中服务的会话文件名（左栏标记用）；旧宿主不提供。 */
  sessions?(directory: string, signal?: AbortSignal): Promise<string[]>;
};

/** 外部 ACP 内核请求失败：携带 HTTP 状态与路由错误码。 */
export type HarnessAcpRequestError = Error & { status: number; code: string };

/** 宿主提供的外部 ACP 内核桥（`/api/harness/acp/*`，严格本机守卫）。 */
export type HarnessAcpBridge = {
  request<T>(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown, signal?: AbortSignal): Promise<T>;
  stream(path: string, onEvent: (event: unknown) => void, signal: AbortSignal): Promise<void>;
};

export type HarnessPulseTarget = {
  source?: "codacli" | "acp" | "remote";
  directory?: string;
  sessionId?: string;
  hostId?: string;
  terminalId?: string;
  approvalId?: string;
  requestId?: string;
  /** ACP 条目所属的供应商；缺省按 `agy`（旧宿主不带）。 */
  vendor?: "agy" | "dsh" | "codex";
};

export type HarnessNewsDraft = {
  directory?: string;
  prompt: string;
  requestId?: string;
};

/** 宿主提供的受控浏览器状态桥：用于右侧检视栏动态「浏览器」标签页与会话内嵌小窗协同（零重复流）。 */
export type HarnessBrowserSessionSummary = {
  browserSessionId: string;
  status: "running" | "closed";
  control?: "agent" | "human";
  attention?: "sensitiveInput";
  title: string;
  url: string;
};

export type HarnessBrowserSidebarRequest = {
  sessionId?: string;
  directory?: string;
  seq: number;
};

export type HarnessBrowserBridge = {
  sessions: Readonly<Ref<readonly HarnessBrowserSessionSummary[]>>;
  sidebarRequest: Readonly<Ref<HarnessBrowserSidebarRequest | undefined>>;
  openInSidebar(sessionId?: string, directory?: string): void;
  setSidebarState(visible: boolean, sessionId?: string): void;
};

export type HarnessHost = {
  remote: HarnessRemoteBridge;
  acp: HarnessAcpBridge;
  /** 会话后台服务；不提供时顶栏不显示服务。 */
  services?: HarnessServicesBridge;
  /** 受控浏览器状态桥；提供时支持点击会话内浏览器小窗在右侧边栏打开「浏览器」栏。 */
  browser?: HarnessBrowserBridge;
  workspace: HarnessWorkspace;
  pendingDirectory?: Ref<string | undefined>;
  pendingPulseTarget?: Ref<HarnessPulseTarget | undefined>;
  pendingNewsDraft?: Ref<HarnessNewsDraft | undefined>;
  useWorkspaceFiles(directory?: MaybeRefOrGetter<string | undefined>): HarnessWorkspaceFiles;
  isMediaFile(path: string): boolean;
  leaseClientId?: () => string;
  hostCapabilities: {
    readonly agent: boolean;
    /** 设置里有「本机内核」（只在电脑本机的桌面窗口提供）。 */
    readonly kernelManage?: boolean;
  };
  /** 切换条显示哪些内核与默认内核；旧宿主没有，按全部显示、沿用当前内核处理。 */
  kernelPrefs?: Readonly<Ref<HarnessKernelPrefs>>;
  hasInsetTitlebar: boolean;
  isStandaloneApp?: boolean;
  narrowScreen: Readonly<Ref<boolean>>;
  /** 模块分区上下文（docs/moduleSplitDesign.md MS-D7）：活动分区与可用区域尺寸；取代 window.innerWidth / 视口媒体查询，window 级快捷键只在活动时响应。不提供时按整个视口、始终活动处理。 */
  pane?: PaneContext;
  appMode: Readonly<Ref<PrimaryEntryId>>;
  /** 宿主统一识别的应用快捷键与原生菜单命令（目录见 @coda/contracts/appShortcuts）；页面只在前台时响应。 */
  useMenuCommand(command: AppShortcutId, handler: () => void): void;
  /** 提示文字用的当前快捷键（如 ⇧⌘M / Ctrl+Shift+M），未绑定为空串。 */
  appShortcutHint?(command: AppShortcutId): string;
  /** 按键是否命中当前生效的应用快捷键：终端据此把它放行给宿主，不发往远端。 */
  isAppShortcut?(event: KeyboardEvent): boolean;
  agentScopeKey: InjectionKey<HarnessAgentScope>;
  toast: HarnessToast;
  confirmDialog: HarnessConfirmDialog;
  /** 宿主通知与提示音入口（任务完成、提问、授权）；未提供时静默忽略。 */
  notifyAttention?(notice: { kind: "done" | "ask" | "approval"; title?: string; body?: string; dedupeKey?: string }): void;
  exitHarness(): Promise<unknown> | unknown;
  /** 离开 /harness 时页面是否留在后台（切到其他一级入口，对话照常进行、不必暂停）；不提供时按离开即卸载处理。 */
  staysInBackground?(): boolean;
  /** 卸载前确认文件、终端草稿和对话。更新时先用同一 id 征求同意，commit 时复核期间的输入变化；返回 false 时保留页面。 */
  registerLeaveGuard?(guard: ((update?: { id: string; commit: boolean }, signal?: AbortSignal) => Promise<boolean>) | null): void;
  components: {
    agent: Component;
    settings: Component;
    workspacePicker: Component;
    actionButton: Component;
    dropdownMenu: Component;
    dropdownItem: Component;
    modalDialog: Component;
    popoverPanel: Component;
    selectBox: Component;
    selectOption: Component;
    checkBox: Component;
    textInput: Component;
    memoryPanel: Component;
    harnessMark?: Component;
    thinkingSlider?: Component;
    modelIcon?: Component;
    // 设计规范 §9.4：输入浮岛下的光云。
    glowField?: Component;
    // 会话图片生成占位动效（六边形色散点阵波纹卡片）。
    imageGenCard?: Component;
    // 沉浸式图片编辑浮层（描述修改、局部重绘、标记、打光、多角度、裁切与切分）。
    imageEditor?: Component;
    // 设计规范 §11.4：8 辐条加载转圈。
    spinnerIcon: Component;
    // Coda Bot 同款 5×5 像素状态矩阵动画图标（thinking / searching / writing / running / asking）；缺省时回退 spinnerIcon。
    pixelStatusIcon?: Component;
    // 远端 Markdown 文档的只读渲染（预览框与「文件」视图）：props `content`，可选 `resolveImage(src)` 把文档里的图片地址
    // 换成可显示的地址；链接点击由 Harness 在外层接管。宿主不提供时只显示源码。
    markdownView?: Component;
    // 对话正文与思考的 Markdown 渲染，与内置内核同一实现（表格、有序列表、代码高亮、工作区文件链接）：props `content`、
    // `streaming`（流式时未闭合的语法先不展开）、`directory`（解析工作区文件链接）与 `localFiles`（`false` 时文件链接只显示文字，
    // 原地址写在 `data-link-href` 上，由 `rows/conversationLinks` 到会话所在的主机上打开）。宿主不提供时 ACP 会话只显示原文。
    messageMarkdown?: Component;
    // 右侧边栏「浏览器」栏承载的受控浏览器交互视图（props `active`、`sessionId`、`directory`）。
    browserPane?: Component;
    // 会话内嵌的受控浏览器实时小窗（供外部 ACP 会话调用 Coda `browser` 工具时复用）。
    browserPreview?: Component;
    // 会话里的步骤与子代理（Harness 与 Science 共用）：步骤排成单列，运行中只露最近几行，结束后收成一行图标计数；子代理在原位显示成小块。
    // 读写文件的步骤把路径写在 `data-step-path` 上，按住 ⌘ / Ctrl 点击由 `rows/conversationLinks` 打开。
    trajectoryGraph?: Component;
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

export function tryUseHost(): HarnessHost | undefined {
  return installed;
}
