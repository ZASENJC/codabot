import { onBeforeUnmount } from "vue";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";
import { setupGuidePending } from "@/lib/setupGuide";

// 原生菜单与应用快捷键（lib/appShortcuts.ts 统一分发）转给当前活跃页面或宿主组件的命令：各页面只响应自身前台状态，绝不跨页跳转。
// 命令即 @coda/contracts/appShortcuts 目录里的 id；macOS 原生菜单的「设置…」「新建」点击也走这里（settings / new）。
export type MenuCommand = AppShortcutId;

declare global {
  interface WindowEventMap {
    "coda:menu-command": CustomEvent<MenuCommand>;
  }
}

// 新手引导期间其余命令一律不响应，只保留字体大小（引导页本身也要能放大看清）。
const setupGuideCommands = new Set<MenuCommand>(["zoomIn", "zoomOut", "zoomReset"]);
export function isMenuCommandBlocked(command: MenuCommand) {
  return setupGuidePending.value && !setupGuideCommands.has(command);
}

export function dispatchMenuCommand(command: MenuCommand) {
  if (isMenuCommandBlocked(command)) return;
  window.dispatchEvent(new CustomEvent<MenuCommand>("coda:menu-command", { detail: command }));
}

export function useMenuCommand(command: MenuCommand, handler: () => void) {
  const listener = (event: WindowEventMap["coda:menu-command"]) => {
    if (event.detail === command && !isMenuCommandBlocked(command)) handler();
  };
  window.addEventListener("coda:menu-command", listener);
  onBeforeUnmount(() => window.removeEventListener("coda:menu-command", listener));
}
