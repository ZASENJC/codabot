import { existsSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { dlopen, FFIType, ptr, toArrayBuffer } from "bun:ffi";
import { execFile } from "node:child_process";
import { resolve } from "node:path";
import { promisify } from "node:util";
import type { BrowserWindow } from "electrobun/main";

const execFileAsync = promisify(execFile);
const gwlStyle = -16;
const gwlExStyle = -20;
const gwlpWndProc = -4;
const gclpHIcon = -14;
const gclpHIconSm = -34;
// 补齐 hiddenInset 缺少的 WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX，恢复任务栏最小化、贴靠与系统菜单。
const wsCaptionControls = 0x00080000 | 0x00020000 | 0x00010000;
const swpFrameChangedFlags = 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020;
const wmSetIcon = 0x0080;
const wmSysCommand = 0x0112;
const scSize = 0xf000;
const smtoAbortIfHung = 0x0002;
const imageIcon = 1;
const lrLoadFromFile = 0x00000010;
const smCxIcon = 11;
const smCyIcon = 12;
const smCxSmIcon = 49;
const smCySmIcon = 50;
const gaRoot = 2;
const guiThreadInfoSize = 72;
const guiCaptureOffset = 24;

const resizeEdges: Record<string, number> = {
  top: 3,
  topLeft: 4,
  topRight: 5,
};

type Win32User32 = ReturnType<typeof openUser32>;
type Win32Kernel32 = ReturnType<typeof openKernel32>;
type IconHandle = ReturnType<Win32User32["symbols"]["LoadImageW"]>;

let sharedUser32: Win32User32 | undefined;
let sharedKernel32: Win32Kernel32 | undefined;
let classBigIcon: IconHandle = null;
let classSmallIcon: IconHandle = null;
const deferredIcons: IconHandle[] = [];

function openUser32() {
  return dlopen("user32.dll", {
    IsWindow: { args: [FFIType.ptr], returns: FFIType.i32 },
    GetDpiForWindow: { args: [FFIType.ptr], returns: FFIType.u32 },
    GetSystemMetricsForDpi: { args: [FFIType.i32, FFIType.u32], returns: FFIType.i32 },
    GetWindowLongW: { args: [FFIType.ptr, FFIType.i32], returns: FFIType.i32 },
    SetWindowLongW: { args: [FFIType.ptr, FFIType.i32, FFIType.i32], returns: FFIType.i32 },
    SetWindowPos: { args: [FFIType.ptr, FFIType.ptr, FFIType.i32, FFIType.i32, FFIType.i32, FFIType.i32, FFIType.u32], returns: FFIType.i32 },
    AdjustWindowRectExForDpi: { args: [FFIType.ptr, FFIType.u32, FFIType.i32, FFIType.u32, FFIType.u32], returns: FFIType.i32 },
    GetWindowLongPtrW: { args: [FFIType.ptr, FFIType.i32], returns: FFIType.u64 },
    SetWindowLongPtrW: { args: [FFIType.ptr, FFIType.i32, FFIType.ptr], returns: FFIType.u64 },
    SetClassLongPtrW: { args: [FFIType.ptr, FFIType.i32, FFIType.ptr], returns: FFIType.u64 },
    LoadImageW: { args: [FFIType.ptr, FFIType.ptr, FFIType.u32, FFIType.i32, FFIType.i32, FFIType.u32], returns: FFIType.ptr },
    SendMessageTimeoutW: { args: [FFIType.ptr, FFIType.u32, FFIType.u64, FFIType.ptr, FFIType.u32, FFIType.u32, FFIType.ptr], returns: FFIType.i64 },
    DestroyIcon: { args: [FFIType.ptr], returns: FFIType.i32 },
    GetGUIThreadInfo: { args: [FFIType.u32, FFIType.ptr], returns: FFIType.i32 },
    GetForegroundWindow: { args: [], returns: FFIType.u64 },
    GetAncestor: { args: [FFIType.u64, FFIType.u32], returns: FFIType.u64 },
    GetWindowThreadProcessId: { args: [FFIType.u64, FFIType.ptr], returns: FFIType.u32 },
    AttachThreadInput: { args: [FFIType.u32, FFIType.u32, FFIType.i32], returns: FFIType.i32 },
    ReleaseCapture: { args: [], returns: FFIType.i32 },
    PostMessageW: { args: [FFIType.ptr, FFIType.u32, FFIType.u64, FFIType.i64], returns: FFIType.i32 },
  });
}

function openKernel32() {
  return dlopen("kernel32.dll", {
    GetCurrentThreadId: { args: [], returns: FFIType.u32 },
    VirtualAlloc: { args: [FFIType.ptr, FFIType.u64, FFIType.u32, FFIType.u32], returns: FFIType.ptr },
  });
}

function resolveWin32IconPath(resourcesFolder: string) {
  const bundled = resolve(resourcesFolder, "app.ico");
  if (existsSync(bundled)) return bundled;
  const fallback = resolve(resourcesFolder, "../../../apps/desktop/shell/assets/icon.ico");
  return existsSync(fallback) ? fallback : undefined;
}

function parseRegDefaultStringValue(output: string) {
  for (const rawLine of output.split(/\r?\n/)) {
    const match = /^\s*\(.+?\)\s+REG_SZ\s+(.*)$/i.exec(rawLine);
    if (match) return match[1]!.trim();
  }
  return undefined;
}

export async function restoreWin32InstallRegistration(installDirectory: string, resourcesFolder: string) {
  const uninstaller = resolve(installDirectory, "UninstallNSIS.exe");
  if (!existsSync(uninstaller)) return;
  // SDK 启动和更新会重写卸载入口；安装了 NSIS 时统一交给它处理数据保留选项并补齐图标。
  const { identifier, channel } = await file(resolve(resourcesFolder, "version.json")).json();
  const registryKey = `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${identifier}.${channel}`;
  const appIcon = resolve(resourcesFolder, "app.ico");
  const hasAppIcon = existsSync(appIcon);
  const entries: [string, string][] = [["UninstallString", `"${uninstaller}"`], ["QuietUninstallString", `"${uninstaller}" /S`]];
  if (hasAppIcon) entries.push(["DisplayIcon", appIcon]);
  for (const [name, command] of entries) {
    await execFileAsync("reg.exe", ["add", registryKey, "/v", name, "/t", "REG_SZ", "/d", command, "/f"], { windowsHide: true });
  }
  const protocolLauncher = resolve(resourcesFolder, "app/protocolLauncher.exe");
  if (!existsSync(protocolLauncher)) return;
  const protocolKey = "HKCU\\Software\\Classes\\coda";
  const commandKey = `${protocolKey}\\shell\\open\\command`;
  const iconKey = `${protocolKey}\\DefaultIcon`;
  const command = `"${protocolLauncher}" "%1"`;
  let protocolExists = true;
  try {
    await execFileAsync("reg.exe", ["query", protocolKey], { windowsHide: true });
  } catch (error) {
    if ((error as { code?: number }).code !== 1) throw error;
    protocolExists = false;
  }
  // ACT: 自动更新不经过 NSIS；仅补全缺失协议，或为指向当前安装目录的既有协议补齐图标，不改动其他安装。
  if (!protocolExists) {
    const protocolEntries: [string, string][] = [[protocolKey, "URL:Coda Bot Protocol"], [commandKey, command]];
    if (hasAppIcon) protocolEntries.push([iconKey, `"${appIcon}",0`]);
    for (const [key, value] of protocolEntries) {
      await execFileAsync("reg.exe", ["add", key, "/ve", "/t", "REG_SZ", "/d", value, "/f"], { windowsHide: true });
    }
    await execFileAsync("reg.exe", ["add", protocolKey, "/v", "URL Protocol", "/t", "REG_SZ", "/d", "", "/f"], { windowsHide: true });
  } else if (hasAppIcon) {
    try {
      const result = await execFileAsync("reg.exe", ["query", commandKey, "/ve"], { windowsHide: true });
      const registeredCommand = parseRegDefaultStringValue(result.stdout);
      if (registeredCommand && registeredCommand.toLowerCase() === command.toLowerCase()) {
        await execFileAsync("reg.exe", ["add", iconKey, "/ve", "/t", "REG_SZ", "/d", `"${appIcon}",0`, "/f"], { windowsHide: true });
      }
    } catch (error) {
      if ((error as { code?: number }).code !== 1) throw error;
    }
  }
}

function emitWindowState(mainWindow: BrowserWindow, maximized = mainWindow.isMaximized()) {
  try {
    mainWindow.webview?.executeJavascript(
      `window.dispatchEvent(new CustomEvent("coda:window-state", { detail: { maximized: ${maximized ? "true" : "false"} } }));`,
    );
  } catch {
    // 页面尚未完成首次挂载时忽略，挂载后前端会主动发 sync 拉取一次。
  }
}

export function configureWin32MainWindow(mainWindow: BrowserWindow, resourcesFolder: string, minWidth: number, minHeight: number) {
  const hwnd = mainWindow.ptr;
  if (!hwnd) return;
  try {
    const user32 = sharedUser32 ??= openUser32();
    const kernel32 = sharedKernel32 ??= openKernel32();

    const currentStyle = user32.symbols.GetWindowLongW(hwnd, gwlStyle);
    if ((currentStyle & wsCaptionControls) !== wsCaptionControls) {
      user32.symbols.SetWindowLongW(hwnd, gwlStyle, currentStyle | wsCaptionControls);
      user32.symbols.SetWindowPos(hwnd, null, 0, 0, 0, 0, swpFrameChangedFlags);
    }

    const iconPath = resolveWin32IconPath(resourcesFolder);
    const iconPathBuffer = iconPath ? Buffer.from(`${iconPath}\0`, "utf16le") : undefined;
    let bigIcon: IconHandle = null;
    let smallIcon: IconHandle = null;
    const timeoutResult = new BigUint64Array(1);
    const applyWindowIcons = (dpi: number) => {
      if (!iconPathBuffer) return;
      const bigW = user32.symbols.GetSystemMetricsForDpi(smCxIcon, dpi) || 32;
      const bigH = user32.symbols.GetSystemMetricsForDpi(smCyIcon, dpi) || 32;
      const smallW = user32.symbols.GetSystemMetricsForDpi(smCxSmIcon, dpi) || 16;
      const smallH = user32.symbols.GetSystemMetricsForDpi(smCySmIcon, dpi) || 16;
      // 窗口类默认图标只初始化一次并随进程保留，与单个窗口按 DPI 替换的句柄分离所有权。
      if (!classBigIcon) {
        classBigIcon = user32.symbols.LoadImageW(null, ptr(iconPathBuffer), imageIcon, bigW, bigH, lrLoadFromFile);
        if (classBigIcon) user32.symbols.SetClassLongPtrW(hwnd, gclpHIcon, classBigIcon);
      }
      if (!classSmallIcon) {
        classSmallIcon = user32.symbols.LoadImageW(null, ptr(iconPathBuffer), imageIcon, smallW, smallH, lrLoadFromFile);
        if (classSmallIcon) user32.symbols.SetClassLongPtrW(hwnd, gclpHIconSm, classSmallIcon);
      }
      const nextBig = user32.symbols.LoadImageW(null, ptr(iconPathBuffer), imageIcon, bigW, bigH, lrLoadFromFile);
      const nextSmall = user32.symbols.LoadImageW(null, ptr(iconPathBuffer), imageIcon, smallW, smallH, lrLoadFromFile);
      if (nextBig) {
        if (user32.symbols.SendMessageTimeoutW(hwnd, wmSetIcon, 1n, nextBig, smtoAbortIfHung, 1000, ptr(timeoutResult)) !== 0n) {
          if (bigIcon) user32.symbols.DestroyIcon(bigIcon);
          bigIcon = nextBig;
        } else {
          // 超时结果不确定时保留句柄，避免目标窗口随后完成处理时引用已销毁的 HICON。
          deferredIcons.push(nextBig);
        }
      }
      if (nextSmall) {
        if (user32.symbols.SendMessageTimeoutW(hwnd, wmSetIcon, 0n, nextSmall, smtoAbortIfHung, 1000, ptr(timeoutResult)) !== 0n) {
          if (smallIcon) user32.symbols.DestroyIcon(smallIcon);
          smallIcon = nextSmall;
        } else {
          deferredIcons.push(nextSmall);
        }
      }
    };

    const origWndProc = BigInt(user32.symbols.GetWindowLongPtrW(hwnd, gwlpWndProc));
    if (!origWndProc) return;
    // memCommit | memReserve = 0x3000, pageExecuteReadWrite = 0x40
    const stubPtr = kernel32.symbols.VirtualAlloc(null, 64n, 0x3000, 0x40);
    if (!stubPtr) return;
    const code = new Uint8Array(toArrayBuffer(stubPtr, 0, 64));
    const view = new DataView(code.buffer, code.byteOffset, code.byteLength);
    let offset = 0;
    // cmp edx, 0x24 (WM_GETMINMAXINFO); je handle_minmax (+12)
    code.set([0x83, 0xfa, 0x24, 0x74, 0x0c], offset); offset += 5;
    // mov rax, origWndProc; jmp rax
    code.set([0x48, 0xb8], offset); offset += 2;
    view.setBigUint64(offset, origWndProc, true); offset += 8;
    code.set([0xff, 0xe0], offset); offset += 2;
    // handle_minmax: sub rsp, 40; mov [rsp+32], r9
    code.set([0x48, 0x83, 0xec, 0x28, 0x4c, 0x89, 0x4c, 0x24, 0x20], offset); offset += 9;
    // mov rax, origWndProc; call rax
    code.set([0x48, 0xb8], offset); offset += 2;
    view.setBigUint64(offset, origWndProc, true); offset += 8;
    code.set([0xff, 0xd0], offset); offset += 2;
    // mov r9, [rsp+32]; mov dword ptr [r9+24], minTrackW; mov dword ptr [r9+28], minTrackH
    code.set([0x4c, 0x8b, 0x4c, 0x24, 0x20, 0x41, 0xc7, 0x41, 0x18], offset); offset += 9;
    const minWOffset = offset;
    offset += 4;
    code.set([0x41, 0xc7, 0x41, 0x1c], offset); offset += 4;
    const minHOffset = offset;
    offset += 4;
    // add rsp, 40; ret
    code.set([0x48, 0x83, 0xc4, 0x28, 0xc3], offset);

    let lastDpi = 0;
    const updateMinTrackSize = () => {
      const dpi = user32.symbols.GetDpiForWindow(hwnd) || 96;
      if (dpi === lastDpi) return;
      lastDpi = dpi;
      applyWindowIcons(dpi);
      const scale = dpi / 96;
      const clientW = Math.round(minWidth * scale);
      const clientH = Math.round(minHeight * scale);
      const rect = new Int32Array([0, 0, clientW, clientH]);
      const style = user32.symbols.GetWindowLongW(hwnd, gwlStyle) >>> 0;
      const exStyle = user32.symbols.GetWindowLongW(hwnd, gwlExStyle) >>> 0;
      user32.symbols.AdjustWindowRectExForDpi(ptr(rect), style, 0, exStyle, dpi);
      const minTrackW = Math.max(rect[2]! - rect[0]!, clientW);
      // hiddenInset 已在 WM_NCCALCSIZE 移除顶部标题栏，最小高度仅计入底部非客户区边框。
      const minTrackH = Math.max(rect[3]!, clientH);
      view.setInt32(minWOffset, minTrackW, true);
      view.setInt32(minHOffset, minTrackH, true);
    };
    updateMinTrackSize();
    user32.symbols.SetWindowLongPtrW(hwnd, gwlpWndProc, stubPtr);

    let lastMaximized = mainWindow.isMaximized();
    mainWindow.on("move", updateMinTrackSize);
    mainWindow.on("resize", () => {
      updateMinTrackSize();
      const currentMaximized = mainWindow.isMaximized();
      if (currentMaximized !== lastMaximized) {
        lastMaximized = currentMaximized;
        emitWindowState(mainWindow, currentMaximized);
      }
    });
    mainWindow.on("close", () => {
      const windowGone = user32.symbols.IsWindow(hwnd) === 0;
      if (bigIcon) {
        const detached = windowGone || user32.symbols.SendMessageTimeoutW(hwnd, wmSetIcon, 1n, null, smtoAbortIfHung, 500, ptr(timeoutResult)) !== 0n;
        if (detached) user32.symbols.DestroyIcon(bigIcon);
        else deferredIcons.push(bigIcon);
        bigIcon = null;
      }
      if (smallIcon) {
        const detached = windowGone || user32.symbols.SendMessageTimeoutW(hwnd, wmSetIcon, 0n, null, smtoAbortIfHung, 500, ptr(timeoutResult)) !== 0n;
        if (detached) user32.symbols.DestroyIcon(smallIcon);
        else deferredIcons.push(smallIcon);
        smallIcon = null;
      }
      if (user32.symbols.IsWindow(hwnd) === 0) {
        while (deferredIcons.length) {
          const icon = deferredIcons.pop();
          if (icon) user32.symbols.DestroyIcon(icon);
        }
      }
    });
  } catch (error) {
    console.error("配置 Windows 主窗口样式与图标失败：", error);
  }
}

function startWin32TopResize(mainWindow: BrowserWindow, edge: string) {
  const hwnd = mainWindow.ptr;
  const edgeCode = resizeEdges[edge];
  if (!hwnd || !edgeCode || mainWindow.isMaximized()) return;
  const user32 = sharedUser32 ??= openUser32();
  const kernel32 = sharedKernel32 ??= openKernel32();
  if (user32.symbols.IsWindow(hwnd) === 0) return;
  const mainHwndValue = BigInt(hwnd);
  const foregroundHwnd = user32.symbols.GetForegroundWindow();
  if (!foregroundHwnd || user32.symbols.GetAncestor(foregroundHwnd, gaRoot) !== mainHwndValue) return;
  const currentThread = kernel32.symbols.GetCurrentThreadId();
  const targetThreads = new Set<number>();
  // 查询当前拥有鼠标捕获的真实子窗口（如 WebView2 输入窗口）所属线程并释放捕获，随后向顶层 HWND 投递 SC_SIZE。
  const guiInfo = new Uint8Array(guiThreadInfoSize);
  const guiView = new DataView(guiInfo.buffer);
  guiView.setUint32(0, guiThreadInfoSize, true);
  if (user32.symbols.GetGUIThreadInfo(0, ptr(guiInfo))) {
    const captureHwnd = guiView.getBigUint64(guiCaptureOffset, true);
    if (captureHwnd) {
      if (user32.symbols.GetAncestor(captureHwnd, gaRoot) !== mainHwndValue) return;
      const captureThread = user32.symbols.GetWindowThreadProcessId(captureHwnd, null);
      if (captureThread && captureThread !== currentThread) targetThreads.add(captureThread);
    }
  }
  const uiThread = user32.symbols.GetWindowThreadProcessId(mainHwndValue, null);
  if (uiThread && uiThread !== currentThread) targetThreads.add(uiThread);
  for (const threadId of targetThreads) {
    const attached = Boolean(user32.symbols.AttachThreadInput(currentThread, threadId, 1));
    try {
      if (attached) user32.symbols.ReleaseCapture();
    } finally {
      if (attached) user32.symbols.AttachThreadInput(currentThread, threadId, 0);
    }
  }
  user32.symbols.PostMessageW(hwnd, wmSysCommand, BigInt(scSize | edgeCode), 0n);
}

export function handleWin32WindowMessage(mainWindow: BrowserWindow, payload: unknown) {
  if (!payload || typeof payload !== "object" || !("type" in payload)) return false;
  const message = payload as { type?: unknown; action?: unknown; edge?: unknown };
  if (message.type === "titlebarDoubleClick") {
    if (mainWindow.isMaximized()) mainWindow.unmaximize();
    else mainWindow.maximize();
    emitWindowState(mainWindow);
    return true;
  }
  if (message.type !== "windowControl") return false;
  switch (message.action) {
    case "minimize":
      mainWindow.minimize();
      return true;
    case "toggleMaximize":
      if (mainWindow.isMaximized()) mainWindow.unmaximize();
      else mainWindow.maximize();
      emitWindowState(mainWindow);
      return true;
    case "close":
      // 发送 WM_CLOSE 走主窗口 will-close 拦截，保持关窗隐藏到托盘且后台任务不中断。
      mainWindow.requestClose();
      return true;
    case "sync":
      emitWindowState(mainWindow);
      return true;
    case "resize":
      if (typeof message.edge === "string") startWin32TopResize(mainWindow, message.edge);
      return true;
    default:
      return false;
  }
}

// 系统混音抓取（WASAPI 回环）：辅助程序先输出采样率头，再输出单声道 float32。
export function win32MusicCapture(resourcesFolder: string) {
  const command = resolve(resourcesFolder, "app/systemAudioLoopback.exe");
  return existsSync(command) ? { command, args: [] } : undefined;
}
