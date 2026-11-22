import type { Component, MaybeRefOrGetter, Ref, WatchSource } from "vue";
import type { RouteLocationNormalized } from "vue-router";
import type { ProjectManifest } from "@coda/contracts/projectManifest";
import type { NodeMenuItem } from "@coda/contracts/nodeMenu";
import type { NodeAiHost } from "@coda/nodes-scaffold/nodeAi";
import type { NodeToolInfo } from "@coda/tools-scaffold/runtime";
import type { CanvasShortcuts } from "./canvasShortcuts";

// 工作台对宿主的全部依赖：宿主（apps/desktop/web）实现并在加载工作台前安装，工作台内部只经 useHost() 取用，不导入宿主源码。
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

// 当前工程（宿主 stores/workspace.ts 的 Pinia store）：工作台只读工程，回写加载状态、清单与名称。
export type WorkbenchWorkspace = {
  readonly project: { directory: string; name: string } | null;
  projectLoading: boolean;
  readonly projectLoadingVisible: boolean;
  updateManifest(directory: string, value: ProjectManifest): void;
  renameProject(path: string, name: string): void;
};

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
  modelChoices: Readonly<Ref<readonly { modelId: string; label: string }[]>>;
  effectiveCloudSite: NodeAiHost["siteId"];
  prepareCloudProject(directory: string): Promise<{ siteId: ReturnType<NodeAiHost["siteId"]>; manifest: ProjectManifest }>;
  ai: Pick<NodeAiHost, "run">;
  // 僅轉交給已發布的舊節點 UMD；新工作台與節點不得讀取其內部 API。
  legacyNodeAi: object;
  darkTheme: Readonly<Ref<boolean>>;
  changeTheme(theme: string, point?: { x: number; y: number }): void;
  // 运行环境
  hostCapabilities: { readonly agent: boolean; readonly modules: boolean; readonly assetLibrary: boolean; readonly revealFile: boolean };
  isWeb: boolean;
  isMobile: boolean;
  isDesktop: boolean;
  isWindowsWindow: boolean;
  narrowScreen: Readonly<Ref<boolean>>;
  touchInput: Readonly<Ref<boolean>>;
  appMode: Readonly<Ref<"bot" | "harness">>;
  useMenuCommand(command: "settings", handler: () => void): void;
  anonymousData: { track(event: UsageEvent): void; observeCanvas(read: () => CanvasSnapshot | undefined): () => void };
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
  isBuiltinHarness(name: string): boolean;
  selectedHarness(): { module: string };
  // 切到 Coda 时工作台是否留在后台继续运行（不保存、不释放占用）。
  staysInBackground(to: RouteLocationNormalized): boolean;
  // 失去占用等情况下关闭工作台；在 Coda 时只关闭后台工作台。
  leaveWorkspace(): unknown;
  // 主人从工作台菜单退出工程，回到 Work 首页。
  exitProject(): Promise<unknown>;
  // 工作台内嵌的宿主界面
  components: {
    qrCode: Component;
    userMenu: Component;
    settings: Component;
    agent: Component;
    mentionThumbnail: Component;
    codaWork: Component;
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
