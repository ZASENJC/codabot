/** 桌面外壳转发的系统拖放事件：`x`、`y` 为窗口内容区的物理像素坐标（用 `devicePixelRatio` 换算为 CSS 像素）。 */
export type ShellFileDropEvent = { phase: "enter" | "over" | "drop" | "leave"; paths: string[]; x: number; y: number };

// 桌面外壳接管系统拖放后，页面的 HTML5 放置区收不到本机文件；外壳把阶段、本机路径与坐标以 `coda:file-drop`
// 自定义事件注入本机页面（页面是外部 URL，没有 Tauri JS API；远程电脑页面不转发）。返回取消函数。
export function onFileDrop(handler: (event: ShellFileDropEvent) => void) {
  const listener = (event: Event) => handler((event as CustomEvent<ShellFileDropEvent>).detail);
  window.addEventListener("coda:file-drop", listener);
  return () => window.removeEventListener("coda:file-drop", listener);
}
