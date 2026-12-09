import { onBeforeUnmount } from "vue";
import { setupGuidePending } from "@/lib/setupGuide";

// 原生菜单与桌面快捷键转给当前活跃页面的命令：各页面只响应自身前台状态，绝不跨页跳转。
// toggleSidebar 来自 Ctrl/⌘+B，由带左栏的页面（Harness、Science 工作区、News、协作空间）收放自己的左栏。
export type MenuCommand = "settings" | "new" | "toggleSidebar";

declare global {
  interface WindowEventMap {
    "coda:menu-command": CustomEvent<MenuCommand>;
  }
}

export function dispatchMenuCommand(command: MenuCommand) {
  if (setupGuidePending.value) return;
  window.dispatchEvent(new CustomEvent<MenuCommand>("coda:menu-command", { detail: command }));
}

export function useMenuCommand(command: MenuCommand, handler: () => void) {
  const listener = (event: WindowEventMap["coda:menu-command"]) => {
    if (setupGuidePending.value) return;
    if (event.detail === command) handler();
  };
  window.addEventListener("coda:menu-command", listener);
  onBeforeUnmount(() => window.removeEventListener("coda:menu-command", listener));
}
