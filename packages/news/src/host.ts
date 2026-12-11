import type { Component, Ref, VNode } from "vue";
import type { PaneContext } from "@coda/contracts/pane";
import type { NewsPulseItem, NewsPulseTarget } from "@coda/contracts/news";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";

export { newsHostVersion } from "@coda/contracts/desktop";

export type NewsModelOption = {
  id: string;
  label: string;
  vendor?: string;
  providerLabel?: string;
  category?: string;
  customProviderId?: string;
};

export type NewsHarnessProject = {
  directory: string;
  name: string;
  lastOpenedAt?: number;
};

export type NewsToastInput = string | {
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

export type NewsShowToast = (options: NewsToastInput) => { close(): void };
export type NewsToast = NewsShowToast & {
  success: NewsShowToast;
  error: NewsShowToast;
  warning: NewsShowToast;
  info: NewsShowToast;
};

export type NewsConfirmOptions = {
  confirmButtonText?: string;
  cancelButtonText?: string;
  type?: "warning" | "info" | "success" | "error";
  tone?: "danger" | "warning" | "success" | "info" | "brand";
  confirmVariant?: "ink" | "brand" | "danger";
  inputValue?: string;
  inputPlaceholder?: string;
  inputPattern?: RegExp;
  inputErrorMessage?: string;
  inputValidator?: (value: string) => boolean | string;
  closeOnClickModal?: boolean;
  closeOnPressEscape?: boolean;
  showClose?: boolean;
};

export type NewsConfirmDialog = {
  confirm(message: string | VNode, title?: string, options?: NewsConfirmOptions): Promise<"confirm">;
  alert(message: string | VNode, title?: string, options?: NewsConfirmOptions): Promise<"confirm">;
  prompt(message: string | VNode, title?: string, options?: NewsConfirmOptions): Promise<{ value: string; action: "confirm" }>;
};

export type NewsHostComponents = {
  messageMarkdown: Component;
  actionButton: Component;
  modalDialog: Component;
  popoverPanel: Component;
  dropdownMenu: Component;
  dropdownItem: Component;
  selectBox: Component;
  selectOption: Component;
  textInput: Component;
  toggleSwitch: Component;
  spinnerIcon: Component;
  glowField?: Component;
  thinkingOrb?: Component;
  newsMark?: Component;
};

export type NewsSettingsUpdater =
  | Record<string, unknown>
  | ((current: Record<string, unknown>) => Record<string, unknown> | undefined | void);

export type NewsHost = {
  settings: Ref<Record<string, unknown>>;
  saveSettings(update?: NewsSettingsUpdater): Promise<unknown>;
  availableModels: Readonly<Ref<readonly NewsModelOption[]>>;
  defaultModelId: Readonly<Ref<string>>;
  darkTheme: Readonly<Ref<boolean>>;
  hasInsetTitlebar?: boolean;
  isStandaloneApp?: boolean;
  narrowScreen: Readonly<Ref<boolean>>;
  /** 模块分区上下文（docs/moduleSplitDesign.md MS-D7）：活动分区与可用区域尺寸；取代 window.innerWidth / 视口媒体查询，window 级快捷键只在活动时响应。不提供时按整个视口、始终活动处理。 */
  pane?: PaneContext;
  appMode: Readonly<Ref<string>>;
  /** 宿主快捷键转来的命令（Ctrl/⌘+B 收放左栏），须在组件 setup 中调用。 */
  /** 宿主统一识别的应用快捷键（目录见 @coda/contracts/appShortcuts）。 */
  useMenuCommand?: (command: AppShortcutId, handler: () => void) => void;
  /** 提示文字用的当前快捷键，未绑定为空串。 */
  appShortcutHint?: (command: AppShortcutId) => string;
  locale?: Readonly<Ref<string>>;
  harnessAvailable: Readonly<Ref<boolean>>;
  harnessProjects: Readonly<Ref<readonly NewsHarnessProject[]>>;
  activeHarnessDirectory?: Readonly<Ref<string | undefined>>;
  setHasUnread?: (hasUnread: boolean) => void;
  toast: NewsToast;
  confirmDialog: NewsConfirmDialog;
  openExternal(url: string): Promise<void> | void;
  askCoda(draft: { prompt: string; botFile?: string }): Promise<void> | void;
  sendToHarness(draft: { directory?: string; prompt: string }): Promise<void> | void;
  jumpToAgentTarget(target: NewsPulseTarget, item?: NewsPulseItem): Promise<void> | void;
  openFullPage(): Promise<void> | void;
  closeDrawer(): void;
  components: NewsHostComponents;
};

let installedHost: NewsHost | undefined;

// 宿主在加载 Coda News 视图前调用一次；同一页面只允许安装同一个宿主实例。
export function installNews(host: NewsHost) {
  if (installedHost && installedHost !== host) {
    throw new Error("News 宿主已安装，不能替换");
  }
  installedHost = host;
}

export function tryUseNewsHost(): NewsHost | undefined {
  return installedHost;
}

export function useNewsHost(): NewsHost {
  if (!installedHost) {
    throw new Error("News 宿主尚未安装");
  }
  return installedHost;
}
