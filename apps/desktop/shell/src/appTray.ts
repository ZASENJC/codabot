import { t } from "@coda/server-kit/i18n";
import { resolve } from "node:path";
import { PATHS, Tray, Utils } from "electrobun/main";

// 关窗后应用留在后台，状态栏图标是回到窗口和真正退出的入口。
// 图标是透明底的 LOGO（白色填充加黑色线稿），深浅色菜单栏都看得清，所以不用 macOS 的单色模板。Windows 只能加载 .ico。
export default function createAppTray(openWindow: () => void) {
  const tray = new Tray({
    title: "",
    image: resolve(PATHS.VIEWS_FOLDER, `../tray/trayIcon.${process.platform === "win32" ? "ico" : "png"}`),
    template: false,
    width: 22,
    height: 22,
  });
  tray.setMenu([
    { type: "normal", label: t`打开 Coda Bot`, action: "open" },
    { type: "divider" },
    { type: "normal", label: t`退出 Coda Bot`, action: "quit" },
  ]);
  tray.on("tray-clicked", event => {
    const { action } = (event as { data: { action?: string } }).data;
    if (action === "open") openWindow();
    else if (action === "quit") Utils.quit();
  });
  return tray;
}
