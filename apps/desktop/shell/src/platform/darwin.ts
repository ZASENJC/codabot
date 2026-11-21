import { existsSync } from "@coda/file";
import { dlopen, FFIType } from "bun:ffi";
import { resolve } from "node:path";
import type { BrowserWindow } from "electrobun/main";

type MacWindowLib = ReturnType<typeof dlopen<{
  configureMacWindow: { args: [typeof FFIType.ptr, typeof FFIType.f64, typeof FFIType.f64]; returns: typeof FFIType.void };
  performMacTitlebarDoubleClick: { args: [typeof FFIType.ptr]; returns: typeof FFIType.void };
  configureMacOverlayWindow: { args: [typeof FFIType.ptr]; returns: typeof FFIType.void };
  showMacLaunchSplash: { args: [typeof FFIType.i32]; returns: typeof FFIType.void };
  hideMacLaunchSplash: { args: []; returns: typeof FFIType.void };
  revealMacWindow: { args: [typeof FFIType.ptr]; returns: typeof FFIType.void };
}>>;

let macWindowLib: MacWindowLib | undefined;

function loadMacWindowLib(resourcesFolder: string) {
  if (macWindowLib) return macWindowLib;
  const dylibPath = resolve(resourcesFolder, "app/libmacWindow.dylib");
  if (!existsSync(dylibPath)) return undefined;
  macWindowLib = dlopen(dylibPath, {
    configureMacWindow: { args: [FFIType.ptr, FFIType.f64, FFIType.f64], returns: FFIType.void },
    performMacTitlebarDoubleClick: { args: [FFIType.ptr], returns: FFIType.void },
    configureMacOverlayWindow: { args: [FFIType.ptr], returns: FFIType.void },
    showMacLaunchSplash: { args: [FFIType.i32], returns: FFIType.void },
    hideMacLaunchSplash: { args: [], returns: FFIType.void },
    revealMacWindow: { args: [FFIType.ptr], returns: FFIType.void },
  });
  return macWindowLib;
}

export function configureDarwinMainWindow(mainWindow: BrowserWindow, resourcesFolder: string, minWidth: number, minHeight: number) {
  const ptr = mainWindow.ptr;
  const lib = loadMacWindowLib(resourcesFolder);
  if (ptr && lib) {
    lib.symbols.configureMacWindow(ptr, minWidth, minHeight);
  }
}

export function configureDarwinOverlayWindow(overlayWindow: BrowserWindow, resourcesFolder: string) {
  const ptr = overlayWindow.ptr;
  const lib = loadMacWindowLib(resourcesFolder);
  if (ptr && lib) {
    lib.symbols.configureMacOverlayWindow(ptr);
  }
}

export function handleDarwinTitlebarDoubleClick(mainWindow: BrowserWindow, resourcesFolder: string) {
  const ptr = mainWindow.ptr;
  const lib = loadMacWindowLib(resourcesFolder);
  if (ptr && lib) {
    lib.symbols.performMacTitlebarDoubleClick(ptr);
  }
}

// 屏幕级启动字标：屏幕正中一块四周渐隐的原生毛玻璃窗口（native/macWindow.m）。appearance 为 1 深色、0 浅色、-1 跟随系统。
// 返回淡出函数；没有原生库（如开发模式）时返回 undefined，表示这次没有显示字标。
export function showDarwinLaunchSplash(resourcesFolder: string, appearance: number) {
  const lib = loadMacWindowLib(resourcesFolder);
  if (!lib) return undefined;
  lib.symbols.showMacLaunchSplash(appearance);
  return () => lib.symbols.hideMacLaunchSplash();
}

// 启动字标淡完后由原生淡入并上浮亮出主窗口；拿不到窗口指针时退回普通显示。
export function revealDarwinWindow(mainWindow: BrowserWindow, resourcesFolder: string) {
  const ptr = mainWindow.ptr;
  const lib = loadMacWindowLib(resourcesFolder);
  if (!ptr || !lib) return false;
  lib.symbols.revealMacWindow(ptr);
  return true;
}

// 系统混音抓取（macOS 14.2+ Process Tap）：辅助程序先输出采样率头，再输出单声道 float32。
export function darwinMusicCapture(resourcesFolder: string) {
  const command = resolve(resourcesFolder, "app/systemAudioTap");
  return existsSync(command) ? { command, args: [] } : undefined;
}
