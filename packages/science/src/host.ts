import type { Component, Ref, VNode } from "vue";
import type { PaneContext } from "@coda/contracts/pane";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";

export { scienceHostVersion } from "@coda/contracts/desktop";

export type ScienceModelOption = {
  id: string;
  label: string;
  vendor?: string;
  providerLabel?: string;
  category?: string;
  categoryOrder?: number;
  group?: string;
  groups?: readonly string[];
  groupRatio?: number;
  originalGroupRatio?: number;
  customProviderId?: string;
  isPrimary?: boolean;
  upstreamModelId?: string;
  supportsVision?: boolean;
  thinkingLevels?: readonly ThinkingLevel[];
};

export type ScienceToastInput = string | {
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

export type ScienceArchiveToastOptions = {
  archivingLabel?: string;
  archivedLabel?: string;
  undoLabel?: string;
  undoneLabel?: string;
  countdownMs?: number;
  onUndo: () => void | Promise<void>;
  onComplete?: () => void;
};

export type ScienceShowToast = (options: ScienceToastInput) => { close(): void };
export type ScienceToast = ScienceShowToast & {
  success: ScienceShowToast;
  error: ScienceShowToast;
  warning: ScienceShowToast;
  info: ScienceShowToast;
  archive: (options: ScienceArchiveToastOptions) => { close(): void };
};

export type ScienceConfirmOptions = {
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

export type ScienceConfirmDialog = {
  confirm(message: string | VNode, title?: string, options?: ScienceConfirmOptions): Promise<"confirm">;
  alert(message: string | VNode, title?: string, options?: ScienceConfirmOptions): Promise<"confirm">;
  prompt(message: string | VNode, title?: string, options?: ScienceConfirmOptions): Promise<{ value: string; action: "confirm" }>;
};

export type ScienceHostCapabilities = {
  readonly agent?: boolean;
  readonly modules?: boolean;
  readonly revealFile?: boolean;
  readonly desktopAccount?: boolean;
  readonly [key: string]: boolean | undefined;
};

export type ScienceHostComponents = {
  userMenu: Component;
  settings: Component;
  messageMarkdown: Component;
  memoryPanel: Component;
  modelPopover: Component;
  thinkingSlider: Component;
  actionButton: Component;
  modalDialog: Component;
  selectBox: Component;
  selectGroup: Component;
  selectOption: Component;
  textInput: Component;
  // 设计规范 §9.4：输入浮岛下的光云与思考光点。
  glowField: Component;
  thinkingOrb: Component;
  // 会话图片生成占位动效（六边形色散点阵波纹卡片）。
  imageGenCard?: Component;
  // 沉浸式图片编辑浮层（描述修改、局部重绘、标记、打光、多角度、裁切与切分）。
  imageEditor?: Component;
  // 设计规范 §11.4：8 辐条加载转圈。
  spinnerIcon: Component;
  scienceMark?: Component;
  // 多轨分流执行轨迹图（与 Harness 共用，用于单模型研讨过程分流展示）。
  trajectoryGraph?: Component;
};

export type ScienceHost = {
  settings: Ref<Record<string, unknown>>;
  saveSettings(update?: (current: Record<string, unknown>) => Record<string, unknown> | undefined): Promise<unknown>;
  availableModels: Readonly<Ref<readonly ScienceModelOption[]>>;
  ensureModelsLoaded?: () => void;
  defaultModelId: Readonly<Ref<string>>;
  defaultThinkingLevel: Readonly<Ref<ThinkingLevel | string | undefined>>;
  darkTheme: Readonly<Ref<boolean>>;
  changeTheme?: (theme: string, point?: { x: number; y: number }) => void;
  hostCapabilities: ScienceHostCapabilities;
  isStandaloneApp?: boolean;
  harnessAvailable?: Readonly<Ref<boolean>>;
  narrowScreen?: Readonly<Ref<boolean>>;
  /** 模块分区上下文（docs/moduleSplitDesign.md MS-D7）：活动分区与可用区域尺寸；取代 window.innerWidth / 视口媒体查询，window 级快捷键只在活动时响应。不提供时按整个视口、始终活动处理。 */
  pane?: PaneContext;
  appMode?: Readonly<Ref<string>>;
  /** 宿主统一识别的应用快捷键与原生菜单命令（目录见 @coda/contracts/appShortcuts）。 */
  useMenuCommand?: (command: AppShortcutId, handler: () => void) => void;
  /** 提示文字用的当前快捷键，未绑定为空串。 */
  appShortcutHint?: (command: AppShortcutId) => string;
  selectDirectory(): Promise<string | null>;
  selectPdfFile?: () => Promise<string | null>;
  clientId?: () => string;
  confirmLeaseAfterRejection?: (error: unknown) => void;
  acquireLease(directory: string, ask?: boolean): Promise<boolean>;
  releaseLease(): Promise<void>;
  exitToBot: () => void;
  openInHarness?: (directory: string) => void;
  toast: ScienceToast;
  confirmDialog: ScienceConfirmDialog;
  /** 写入本机剪贴板文本；桌面外壳走原生剪贴板，未提供时回退 `navigator.clipboard.writeText`。 */
  writeClipboardText?: (text: string) => Promise<void>;
  registerLeaveGuard?: (guard: (() => Promise<boolean>) | null) => void;
  /** 本次导航后 Science 是否仍在屏上（分屏时切换活动分区）：为真时离开守卫不停流、不释放占用。 */
  staysOnScreen?: (to: { path: string }) => boolean;
  pendingDirectory?: Ref<string | undefined>;
  components: ScienceHostComponents;
};

let installedHost: ScienceHost | undefined;

// 宿主在加载 Science 页面前调用一次；同一页面只允许安装同一个宿主实例。
export function installScience(host: ScienceHost) {
  if (installedHost && installedHost !== host) {
    throw new Error("Science 宿主已安装，不能替换");
  }
  installedHost = host;
}

export function tryUseScienceHost(): ScienceHost | undefined {
  return installedHost;
}

export function useScienceHost(): ScienceHost {
  if (!installedHost) {
    throw new Error("Science 宿主尚未安装");
  }
  return installedHost;
}
