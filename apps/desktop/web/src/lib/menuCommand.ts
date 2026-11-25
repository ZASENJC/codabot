import { onBeforeUnmount } from "vue";

// macOS 原生菜单转给页面的命令（Electrobun appMenu.ts / Tauri macMenu.rs）：快捷键由菜单提供，页面只响应命令。
export type MenuCommand = "settings" | "newCoda";

declare global {
  interface WindowEventMap {
    "coda:menu-command": CustomEvent<MenuCommand>;
  }
}

export function useMenuCommand(command: MenuCommand, handler: () => void) {
  const listener = (event: WindowEventMap["coda:menu-command"]) => { if (event.detail === command) handler(); };
  window.addEventListener("coda:menu-command", listener);
  onBeforeUnmount(() => window.removeEventListener("coda:menu-command", listener));
}
