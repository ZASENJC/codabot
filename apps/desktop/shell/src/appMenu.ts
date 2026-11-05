import { t } from "@coda/server-kit/i18n";
import { ApplicationMenu } from "electrobun/main";

export type AppMenuAction = "settings" | "newCoda" | "reload";

// ACT: WKWebView 的 Command 快捷键都由原生菜单提供：编辑与窗口类交给系统角色，设置、新建和重新载入由宿主转给页面。
export function setMacMenu() {
  ApplicationMenu.setApplicationMenu([
    { label: "Coda Bot", submenu: [
      { role: "about", label: t`关于 Coda Bot` },
      { type: "separator" },
      { label: t`设置…`, action: "settings", accelerator: "Command+," },
      { type: "separator" },
      { role: "hide", label: t`隐藏 Coda Bot`, accelerator: "Command+H" },
      { role: "hideOthers", label: t`隐藏其他`, accelerator: "Command+Alt+H" },
      { role: "showAll", label: t`全部显示` },
      { type: "separator" },
      { role: "quit", label: t`退出 Coda Bot`, accelerator: "Command+Q" },
    ] },
    { label: t`文件`, submenu: [
      { label: t`新建 Coda`, action: "newCoda", accelerator: "Command+N" },
      { type: "separator" },
      { role: "close", label: t`关闭窗口`, accelerator: "Command+W" },
    ] },
    { label: t`编辑`, submenu: [
      { role: "undo", label: t`撤销` },
      { role: "redo", label: t`重做` },
      { type: "separator" },
      { role: "cut", label: t`剪切` },
      { role: "copy", label: t`复制` },
      { role: "paste", label: t`粘贴` },
      { role: "pasteAndMatchStyle", label: t`粘贴并匹配样式`, accelerator: "Command+Alt+Shift+V" },
      { role: "delete", label: t`删除` },
      { role: "selectAll", label: t`全选` },
    ] },
    { label: t`显示`, submenu: [
      { label: t`重新载入`, action: "reload", accelerator: "Command+R" },
      { type: "separator" },
      { role: "toggleFullScreen", label: t`切换全屏`, accelerator: "Command+Control+F" },
    ] },
    { label: t`窗口`, submenu: [
      { role: "minimize", label: t`最小化`, accelerator: "Command+M" },
      { role: "zoom", label: t`缩放` },
      { type: "separator" },
      { role: "bringAllToFront", label: t`前置全部窗口` },
    ] },
  ]);
}

export function onMacMenuAction(handler: (action: AppMenuAction) => void) {
  ApplicationMenu.on("application-menu-clicked", event => {
    const { action } = (event as { data: { action?: string } }).data;
    if (action === "settings" || action === "newCoda" || action === "reload") handler(action);
  });
}
