import { IconBrain, IconFileCode, IconGitCompare, IconMessageCircle, IconMessagePlus, IconServer, IconSettings } from "@tabler/icons-vue";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";

export type HarnessCommandId =
  | "resumeChat"
  | "newChat"
  | "pickDirectory"
  | "refreshSessions"
  | "tabGit"
  | "tabFiles"
  | "tabMemory"
  | "tabRemote"
  | "tabRemoteFiles"
  | "toggleLeft"
  | "toggleRight"
  | "toggleSwap"
  | "toggleMaximize"
  | "openSettings";

// 命令对应的应用快捷键（宿主统一识别，主人可在设置里改键）：搜索面板按它显示当前键位。
export const harnessCommandShortcuts: Record<HarnessCommandId, AppShortcutId> = {
  resumeChat: "harness.resumeChat",
  newChat: "new",
  pickDirectory: "harness.pickDirectory",
  refreshSessions: "harness.refreshSessions",
  tabGit: "harness.toggleDiff",
  tabFiles: "harness.tabFiles",
  tabMemory: "harness.tabMemory",
  tabRemote: "harness.toggleTerminal",
  tabRemoteFiles: "harness.tabRemoteFiles",
  toggleLeft: "toggleSidebar",
  toggleRight: "harness.toggleRight",
  toggleSwap: "harness.toggleSwap",
  toggleMaximize: "harness.toggleMaximize",
  openSettings: "settings",
};

// 同一份动作元数据用于全局搜索、内置会话和 ACP 会话。
export const slashActions = [
  { id: "newChat", name: "new", title: "新建对话", description: "在当前工程开始新对话", keywords: "new chat session", icon: IconMessagePlus },
  { id: "resumeChat", name: "resume", title: "查找历史会话", description: "打开会话搜索并继续对话", keywords: "resume history session", icon: IconMessageCircle },
  { id: "tabGit", name: "diff", title: "查看 Git 变更与 Diff", description: "切换右侧检视栏至「变更」页", keywords: "git diff status review", icon: IconGitCompare },
  { id: "tabFiles", name: "files", title: "浏览与编辑工程文件", description: "切换右侧检视栏至「文件」页", keywords: "files code editor", icon: IconFileCode },
  { id: "tabMemory", name: "memory", title: "查看工程记忆", description: "切换右侧检视栏至「记忆」页", keywords: "memory markdown", icon: IconBrain },
  { id: "tabRemote", name: "vps", title: "打开远程终端（VPS）", description: "切换右侧检视栏至「远程」终端页", keywords: "remote vps ssh terminal", icon: IconServer },
  { id: "openSettings", name: "settings", title: "打开设置", description: "模型、工具与偏好设置", keywords: "settings preferences config", icon: IconSettings },
] as const;

export function availableSlashActions(guidePreview: boolean) {
  return slashActions.filter(action => !guidePreview || action.id !== "tabRemote");
}
