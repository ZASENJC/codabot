import type { BrowserWindow, Rectangle } from "electrobun/main";
import { configureDarwinMainWindow, configureDarwinOverlayWindow, handleDarwinTitlebarDoubleClick } from "./darwin";
import { canLinuxUpdateInPlace, configureLinuxMainWindow, createLinuxUpdater, linuxInstallerUrl, resolveLinuxAppDataDir, restoreLinuxInstallRegistration } from "./linux";
import { configureWin32MainWindow } from "./win32";

export { canLinuxUpdateInPlace, createLinuxUpdater, linuxInstallerUrl, resolveLinuxAppDataDir, restoreLinuxInstallRegistration };

export const mainWindowMinWidth = 680;
export const mainWindowMinHeight = 500;
const defaultWindowWidth = 1280;
const defaultWindowHeight = 960;
const workAreaPadding = 64;

export function resolveMainWindowFrame(workArea: Rectangle) {
  const minWidth = Math.min(mainWindowMinWidth, workArea.width);
  const minHeight = Math.min(mainWindowMinHeight, workArea.height);
  const width = Math.max(minWidth, Math.min(defaultWindowWidth, workArea.width - workAreaPadding));
  const height = Math.max(minHeight, Math.min(defaultWindowHeight, workArea.height - workAreaPadding));
  return {
    minWidth,
    minHeight,
    frame: {
      width,
      height,
      x: workArea.x + Math.max(0, Math.round((workArea.width - width) / 2)),
      y: workArea.y + Math.max(0, Math.round((workArea.height - height) / 2)),
    },
  };
}

export function configureMainWindow(mainWindow: BrowserWindow, resourcesFolder: string, minWidth: number, minHeight: number) {
  if (process.platform === "darwin") {
    configureDarwinMainWindow(mainWindow, resourcesFolder, minWidth, minHeight);
  } else if (process.platform === "win32") {
    configureWin32MainWindow(mainWindow, minWidth, minHeight);
  } else if (process.platform === "linux") {
    configureLinuxMainWindow(mainWindow, minWidth, minHeight);
  }

  let clamping = false;
  mainWindow.on("resize", (event: unknown) => {
    if (clamping) return;
    const data = (event as { data?: { width?: number; height?: number } })?.data;
    const width = data?.width ?? 0;
    const height = data?.height ?? 0;
    if (width <= 0 || height <= 0 || (width >= minWidth && height >= minHeight)) return;
    clamping = true;
    try {
      mainWindow.setSize(Math.max(width, minWidth), Math.max(height, minHeight));
    } finally {
      clamping = false;
    }
  });
}

export function configureOverlayWindow(overlayWindow: BrowserWindow, resourcesFolder: string) {
  if (process.platform === "darwin") {
    configureDarwinOverlayWindow(overlayWindow, resourcesFolder);
  }
}

export function handleMainWindowHostMessage(mainWindow: BrowserWindow, resourcesFolder: string, detail: unknown) {
  let payload = detail;
  if (typeof payload === "string") {
    try { payload = JSON.parse(payload); }
    catch { return false; }
  }
  if (
    process.platform === "darwin" &&
    payload &&
    typeof payload === "object" &&
    "type" in payload &&
    payload.type === "titlebarDoubleClick"
  ) {
    handleDarwinTitlebarDoubleClick(mainWindow, resourcesFolder);
    return true;
  }
  return false;
}
