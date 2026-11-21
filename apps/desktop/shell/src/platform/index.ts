import { resolve } from "node:path";
import type { BrowserWindow, Rectangle } from "electrobun/main";
import { configureDarwinMainWindow, configureDarwinOverlayWindow, darwinMusicCapture, handleDarwinTitlebarDoubleClick, revealDarwinWindow, showDarwinLaunchSplash } from "./darwin";
import { canLinuxUpdateInPlace, configureLinuxMainWindow, createLinuxUpdater, linuxInstallerUrl, linuxMusicCapture, resolveLinuxAppDataDir, restoreLinuxInstallRegistration } from "./linux";
import { configureWin32MainWindow, handleWin32WindowMessage, restoreWin32InstallRegistration, win32MusicCapture } from "./win32";

export { canLinuxUpdateInPlace, createLinuxUpdater, linuxInstallerUrl, resolveLinuxAppDataDir, restoreLinuxInstallRegistration };

// macOS 与 Windows 隐藏原生标题栏与标题文字：macOS 内嵌左上角红黄绿，Windows 保留原生边框与阴影并由页面右上角渲染窗口控制按钮。
export function resolveMainWindowTitleBarStyle(): "hiddenInset" | undefined {
  return process.platform === "darwin" || process.platform === "win32" ? "hiddenInset" : undefined;
}

export async function restoreInstallRegistration(installDirectory: string, resourcesFolder: string, viewsFolder: string) {
  if (process.platform === "win32") {
    try {
      await restoreWin32InstallRegistration(installDirectory, resourcesFolder);
    } catch (error) {
      console.error("恢复桌面安装注册信息失败：", error);
    }
  } else if (process.platform === "linux") {
    try {
      await restoreLinuxInstallRegistration(resolve(resourcesFolder, "../bin/launcher"), resolve(viewsFolder, "../tray/trayIcon.png"));
    } catch (error) {
      console.error("注册 Linux 桌面协议失败：", error);
    }
  }
}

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
    configureWin32MainWindow(mainWindow, resourcesFolder, minWidth, minHeight);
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
  if (process.platform === "win32") {
    return handleWin32WindowMessage(mainWindow, payload);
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

// 屏幕级启动字标（每次启动应用都显示），theme 取应用设置 ui.theme（缺省深色）。
// 显示成功时返回淡出函数，没有显示时返回 undefined（主窗口照常直接显示，不等字标）。
// ACT: 只有 macOS 用原生毛玻璃实现；Windows（Acrylic）与 Linux（取决于合成器）暂不显示，主窗口照常直接出现，需要时在各自平台文件里补。
export function showLaunchSplash(resourcesFolder: string, theme: unknown): (() => void) | undefined {
  if (process.platform === "darwin") return showDarwinLaunchSplash(resourcesFolder, theme === "light" ? 0 : theme === "system" ? -1 : 1);
  return undefined;
}

// 启动字标淡完后亮出一直隐藏着的主窗口：macOS 淡入并上浮，其他平台直接显示。
export function revealMainWindow(mainWindow: BrowserWindow, resourcesFolder: string) {
  if (process.platform === "darwin" && revealDarwinWindow(mainWindow, resourcesFolder)) return;
  mainWindow.unminimize();
  mainWindow.show();
  mainWindow.activate();
}

// 定位条音乐律动的系统混音来源：sampleRate 缺省时输出以 4 字节小端采样率开头；当前系统不支持时为 undefined。
export type MusicCapture = { command: string; args: string[]; sampleRate?: number };
export function resolveMusicCapture(resourcesFolder: string): MusicCapture | undefined {
  if (process.platform === "darwin") return darwinMusicCapture(resourcesFolder);
  if (process.platform === "win32") return win32MusicCapture(resourcesFolder);
  if (process.platform === "linux") return linuxMusicCapture();
  return undefined;
}
