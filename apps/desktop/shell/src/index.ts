import { setLocaleFallback, t, translateMessage } from "@coda/server-kit/i18n";
import { setRuntimeHost } from "@coda/server/platform";
import { detectLocale, normalizeLocale } from "@coda/i18n";
import { execFile } from "node:child_process";
import { accessSync, constants, existsSync, mkdirSync, writeAtomicSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { promisify } from "node:util";
import { dlopen } from "bun:ffi";
import type { DesktopProtocolRequest, DesktopRuntime } from "@coda/contracts/desktop";
import Electrobun, { BrowserWindow, PATHS, Screen, Utils, Updater } from "electrobun/main";
import { onMacMenuAction, setMacMenu } from "./appMenu";
import createAppTray from "./appTray";
import { parseProtocolUrl } from "./protocol";
import saveFile, { selectSaveFile } from "./saveFile";
import createMacArchiveVerifier from "./update/macArchive";
import createWindowsUpdater, { confirmWindowsUpdateStartup } from "./update/windowsUpdater";
import prepareWebviewRuntime from "./webviewRuntime";
import createAudioTranscription from "./audioTranscription";
import { configureMainWindow, configureOverlayWindow, createLinuxUpdater, handleMainWindowHostMessage, resolveMainWindowFrame } from "./platform";

const execFileAsync = promisify(execFile);
const pendingProtocols: DesktopProtocolRequest[] = [];
let deliverProtocol: ((request: DesktopProtocolRequest) => void) | undefined;
function sameProtocolRequest(left: DesktopProtocolRequest, right: DesktopProtocolRequest) {
  return left.action === "login" && right.action === "login"
    ? left.siteId === right.siteId && left.id === right.id
    : left.action === "install" && right.action === "install" && left.type === right.type && left.url === right.url;
}
function openUrl(url: string) {
  const request = parseProtocolUrl(url);
  if (deliverProtocol) deliverProtocol(request);
  else if (!pendingProtocols.some(item => sameProtocolRequest(item, request))) {
    if (pendingProtocols.length >= 20) throw new Error(t`待确认的安装请求过多，请稍后重试`);
    pendingProtocols.push(request);
  }
}
// 冷启动的 macOS URL 可能先于窗口就绪到达，先接收再等待页面挂载。
Electrobun.events.on("open-url", event => {
  try { openUrl(event.data.url); }
  catch (error) {
    void Utils.showMessageBox({ type: "error", title: t`安装链接无效`, message: translateMessage(error instanceof Error ? error.message : "无法打开安装链接") });
  }
});

async function restoreInstallRegistration(installDirectory: string) {
  const uninstaller = resolve(installDirectory, "UninstallNSIS.exe");
  if (process.platform === "win32" && existsSync(uninstaller)) {
    try {
      // SDK 启动和更新会重写卸载入口；安装了 NSIS 时统一交给它处理数据保留选项。
      const { identifier, channel } = await file(resolve(PATHS.RESOURCES_FOLDER, "version.json")).json();
      const registryKey = `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${identifier}.${channel}`;
      for (const [name, command] of [["UninstallString", `"${uninstaller}"`], ["QuietUninstallString", `"${uninstaller}" /S`]]) {
        await execFileAsync("reg.exe", ["add", registryKey, "/v", name, "/t", "REG_SZ", "/d", command, "/f"], { windowsHide: true });
      }
      const protocolLauncher = resolve(PATHS.RESOURCES_FOLDER, "app/protocolLauncher.exe");
      if (existsSync(protocolLauncher)) {
        const protocolKey = "HKCU\\Software\\Classes\\coda";
        const commandKey = `${protocolKey}\\shell\\open\\command`;
        const command = `"${protocolLauncher}" "%1"`;
        let protocolExists = true;
        try {
          await execFileAsync("reg.exe", ["query", protocolKey], { windowsHide: true });
        } catch (error) {
          if ((error as { code?: number }).code !== 1) throw error;
          protocolExists = false;
        }
        // ACT: 自动更新不经过 NSIS；仅补全缺失协议，已有注册（包括其他安装）保持不动。
        if (!protocolExists) {
          for (const [key, value] of [[protocolKey, "URL:Coda Bot Protocol"], [commandKey, command]]) {
            await execFileAsync("reg.exe", ["add", key, "/ve", "/t", "REG_SZ", "/d", value, "/f"], { windowsHide: true });
          }
          await execFileAsync("reg.exe", ["add", protocolKey, "/v", "URL Protocol", "/t", "REG_SZ", "/d", "", "/f"], { windowsHide: true });
        }
      }
    } catch (error) {
      console.error("恢复桌面安装注册信息失败：", error);
    }
  } else if (process.platform === "linux") {
    try {
      const applicationsDir = resolve(process.env.XDG_DATA_HOME || resolve(homedir(), ".local/share"), "applications");
      const desktopEntryPath = resolve(applicationsDir, "coda-bot.desktop");
      const launcherPath = resolve(PATHS.RESOURCES_FOLDER, "../bin/launcher");
      if (existsSync(launcherPath) && !existsSync("/usr/share/applications/coda-bot.desktop") && !existsSync(desktopEntryPath)) {
        mkdirSync(applicationsDir, { recursive: true });
        const iconPath = resolve(PATHS.VIEWS_FOLDER, "../tray/trayIcon.png");
        const entry = [
          "[Desktop Entry]",
          "Name=Coda Bot",
          "Comment=Coda Bot AI 创作助手",
          `Exec="${launcherPath}" %u`,
          `Icon=${iconPath}`,
          "Terminal=false",
          "Type=Application",
          "Categories=Utility;Development;",
          "MimeType=x-scheme-handler/coda;",
          "StartupWMClass=coda",
          "",
        ].join("\n");
        writeAtomicSync(desktopEntryPath, entry, { mode: 0o644 });
        await execFileAsync("xdg-mime", ["default", "coda-bot.desktop", "x-scheme-handler/coda"]).catch(() => {});
      }
    } catch (error) {
      console.error("注册 Linux 桌面协议失败：", error);
    }
  }
}

function resolveDefaultDataDirectory(installDirectory: string) {
  const candidate = resolve(installDirectory, "data");
  if (process.platform !== "linux") return candidate;
  try {
    accessSync(existsSync(candidate) ? candidate : installDirectory, constants.W_OK);
    return candidate;
  } catch {
    return resolve(process.env.XDG_DATA_HOME || resolve(homedir(), ".local/share"), "coda-bot/data");
  }
}

async function start() {
  let desktopConnection: Awaited<ReturnType<typeof import("./connection").default>> | undefined;
  let isClosing = false;

  try {
    // Windows 与便携式 Linux 的 data 与 app 同级；系统级只读安装时回退到 XDG_DATA_HOME；macOS 的 data 与 .app 同级。
    const installDirectory = resolve(PATHS.RESOURCES_FOLDER, process.platform === "darwin" ? "../../.." : "../..");
    const dataDirectory = process.env.CODA_DATA_DIR ?? resolveDefaultDataDirectory(installDirectory);
    // ACT: 本地 Windows 包将助手工作区随数据保存在安装盘，避免写入系统盘用户目录。
    if (process.platform === "win32") {
      process.env.CODA_BOT_HOME ??= resolve(dataDirectory, "coda");
      process.env.CODA_SHELL_JOB = resolve(PATHS.RESOURCES_FOLDER, "app/shellJob.exe");
    }
    if (process.platform === "linux") {
      const protocolArg = process.argv.find(arg => arg.startsWith("coda://"));
      if (protocolArg) {
        try { openUrl(protocolArg); }
        catch (error) { console.error("解析启动协议参数失败：", error); }
      }
    }
    const startupSettings = await file(resolve(dataDirectory, "settings.json")).json().catch((error) => {
      if (error.code !== "ENOENT") console.error("读取启动设置失败：", error);
      return null;
    });
    setLocaleFallback(() => normalizeLocale(startupSettings?.settings?.ui?.language)
      ?? detectLocale([Intl.DateTimeFormat().resolvedOptions().locale]));
    if (process.platform === "darwin") setMacMenu();
    setRuntimeHost("desktop");
    process.env.CODA_LYRICS_ROOT = resolve(PATHS.VIEWS_FOLDER, "../lyrics");
    process.env.CODA_SIFENG_ENABLED ??= "1";
    const { createApp } = await import("@coda/server/app");
    const { closeBrowsers } = await import("@coda/server/browser");
    const versionInfo = await file(resolve(PATHS.RESOURCES_FOLDER, "version.json")).json();
    const { hash, version } = versionInfo;
    if (typeof hash !== "string" || !hash) throw new Error(t`应用构建标识缺失，无法同步内置插件`);
    const app = await createApp({
      webRoot: resolve(PATHS.VIEWS_FOLDER, "mainview"),
      appVersion: typeof version === "string" ? version : "",
      dataDirectory,
      toolsRoot: resolve(PATHS.VIEWS_FOLDER, "../tools"),
      nodesRoot: resolve(PATHS.VIEWS_FOLDER, "../nodes"),
      extRoot: resolve(PATHS.VIEWS_FOLDER, "../ext"),
      modulesRoot: resolve(PATHS.VIEWS_FOLDER, "../modules"),
      skillsRoot: resolve(PATHS.VIEWS_FOLDER, "../skills"),
      agentsRoot: resolve(PATHS.VIEWS_FOLDER, "../agents"),
      pluginRevision: hash,
    });
    // 调度模块会加载配置，须在 createApp() 设置数据目录之后导入。
    const { startBotScheduler, startDesktopCompanion, stopBotScheduler } = await import("@coda/server/bot");
    const { default: createDesktopConnection } = await import("./connection");
    const localNavigationOrigins = new Set<string>();
    const connection = desktopConnection = await createDesktopConnection(app, dataDirectory, resolve(PATHS.VIEWS_FOLDER, "../mcp/stdio.js"), (port, remote) => {
      deliverProtocol = undefined;
      saveRuntime(port);
      mainWindow.webview.setNavigationRules(getNavigationRules(port));
      mainWindow.webview.loadURL(`http://127.0.0.1:${port}/?desktop=1${remote ? "&remote=1" : ""}`);
    }, error => {
      console.error("设备连接切换失败：", error);
      void Utils.showMessageBox({ type: "error", title: t`设备连接失败`, message: error instanceof Error ? error.message : String(error) });
    });
    await prepareWebviewRuntime(PATHS.RESOURCES_FOLDER);
    if (isClosing) { await connection.close(); return; }
    // 本机 bot 的例行任务：设备连接到其他电脑时仍按本机数据运行。
    startBotScheduler();
    console.log(`桌面服务：http://127.0.0.1:${connection.port}`);

    const { workArea } = Screen.getPrimaryDisplay();
    // ACT: 宽高分别限制在屏幕可用区域内，设置最小窗口尺寸并预留标题栏和边距，不固定比例。
    const { minWidth, minHeight, frame } = resolveMainWindowFrame(workArea);
    const mainWindow = new BrowserWindow({
      title: "Coda Bot",
      // macOS 隐藏标题栏与标题文字，红黄绿按钮内嵌到页面左上角；页面在 macWindowInset 下预留拖动带并避让按钮。
      ...(process.platform === "darwin" ? { titleBarStyle: "hiddenInset" as const } : {}),
      url: `http://127.0.0.1:${connection.port}/?desktop=1${connection.remote ? "&remote=1" : ""}`,
      navigationRules: JSON.stringify(getNavigationRules(connection.port)),
      // ACT: Windows SDK 未接管普通新窗口请求，在创建 WebView 弹窗前交给宿主。
      preload: `
        (() => {
          function openExternal(url) {
            const target = new URL(url, document.baseURI);
            if (!["http:", "https:", "mailto:"].includes(target.protocol)) return false;
            if (window === window.top && target.origin === window.location.origin) return false;
            window.__electrobunSendToHost({ type: "openExternal", url: target.href });
            return true;
          }
          const openWindow = window.open.bind(window);
          window.open = (url, ...options) => url && openExternal(url) ? null : openWindow(url, ...options);
          function openLink(event) {
            if (event.button !== 0 && event.button !== 1) return;
            const link = event.composedPath().find(element => element instanceof HTMLAnchorElement);
            if (!link?.href || !openExternal(link.href)) return;
            event.preventDefault();
          }
          window.addEventListener("click", openLink, true);
          window.addEventListener("auxclick", openLink, true);
          window.addEventListener("dblclick", event => {
            if (event.button !== 0 || !(event.target instanceof Element)) return;
            if (event.target.closest(".electrobun-webkit-app-region-no-drag, button, a, input, textarea, select, [role='button']")) return;
            if (event.target.closest(".electrobun-webkit-app-region-drag")) {
              window.__electrobunSendToHost({ type: "titlebarDoubleClick" });
            }
          });
        })();
      `,
      frame,
    });
    configureMainWindow(mainWindow, PATHS.RESOURCES_FOLDER, minWidth, minHeight);
    let isControlHeld = () => false;
    let navigationTimer: ReturnType<typeof setTimeout> | undefined;
    function openLink(detail: unknown) {
      if (isClosing) return;
      const url = typeof detail === "string" ? detail : detail && typeof detail === "object" && "url" in detail ? detail.url : undefined;
      if (typeof url !== "string" || !URL.canParse(url)) return;
      const target = new URL(url);
      if (target.protocol !== "http:" && target.protocol !== "https:" && target.protocol !== "mailto:") return;
      if (target.hostname === "challenges.cloudflare.com") return;
      if (localNavigationOrigins.has(target.origin)) return;
      const current = new URL(mainWindow.webview.url!);
      if (process.platform === "win32" && target.origin === current.origin && target.pathname === current.pathname && target.search === current.search) {
        // ACT: SDK 把 Ctrl 刷新误判为新窗口；松开后恢复内部导航，避免再次触发误判。
        clearTimeout(navigationTimer);
        const navigate = () => {
          if (isClosing) return;
          if (isControlHeld()) { navigationTimer = setTimeout(navigate, 50); return; }
          navigationTimer = undefined;
          mainWindow.webview.loadURL(target.href);
        };
        navigate();
        return;
      }
      if (!Utils.openExternal(target.href)) {
        void Utils.showMessageBox({ type: "error", title: t`打开链接失败`, message: t`请检查默认浏览器设置后重试。` });
      }
    }
    // ACT: 两版 SDK 的全局事件不带 WebView ID，使用事件名后缀限定主窗口。
    Electrobun.events.on(`new-window-open-${mainWindow.webview.id}`, (event: { data: { detail: unknown } }) => openLink(event.data.detail));
    Electrobun.events.on(`host-message-${mainWindow.webview.id}`, (event: { data: { detail: unknown } }) => {
      const detail = event.data.detail;
      if (handleMainWindowHostMessage(mainWindow, PATHS.RESOURCES_FOLDER, detail)) return;
      if (detail && typeof detail === "object" && "type" in detail && detail.type === "openExternal") openLink(detail);
    });
    // 页面重载时监听器随旧页面销毁，安装请求等新页面 ready 后再投递。
    Electrobun.events.on(`will-navigate-${mainWindow.webview.id}`, (event: { data: { detail: unknown } }) => {
      let detail = event.data.detail;
      if (typeof detail === "string") {
        try { detail = JSON.parse(detail); }
        catch { /* 兼容直接携带 URL 的导航通知。 */ }
      }
      if (detail && typeof detail === "object" && "url" in detail && typeof detail.url === "string" && URL.canParse(detail.url) && localNavigationOrigins.has(new URL(detail.url).origin)) return;
      if (detail && typeof detail === "object" && "allowed" in detail && detail.allowed === false) {
        openLink(detail);
        return;
      }
      deliverProtocol = undefined;
    });
    let isShowing = false;
    function activateWindow() {
      if (isClosing) return;
      mainWindow.unminimize();
      mainWindow.show();
      mainWindow.activate();
    }
    // 关窗只隐藏窗口：页面留在后台，进行中的回复、例行任务和接力都不中断；退出走状态栏菜单、⌘Q 或系统关机。
    // ACT: Windows 更新取消退出后这里不复位，之后关窗按退出处理；需要时改为监听取消结果。
    let isQuitting = false;
    Electrobun.events.on("before-quit", () => { isQuitting = true; });
    mainWindow.on("will-close", (event: unknown) => {
      if (isQuitting) return;
      (event as { response: { allow: boolean } }).response = { allow: false };
      mainWindow.hide();
    });
    Electrobun.events.on("reopen", activateWindow);
    const tray = createAppTray(activateWindow);
    if (process.platform === "darwin") onMacMenuAction(action => {
      activateWindow();
      mainWindow.webview.executeJavascript(action === "reload" ? "location.reload();"
        : `window.dispatchEvent(new CustomEvent("coda:menu-command", { detail: ${JSON.stringify(action)} }));`);
    });
    app.locals.desktop = {
      audioTranscription: createAudioTranscription(PATHS.RESOURCES_FOLDER),
      openUrl,
      activateWindow,
      showItemInFolder: Utils.showItemInFolder,
      openPath: Utils.openPath,
      readClipboardText: Utils.clipboardReadText,
      readClipboardImage: Utils.clipboardReadImage,
      writeClipboardImage: Utils.clipboardWriteImage,
      writeClipboardText: Utils.clipboardWriteText,
      selectSaveFile,
      saveFile,
      async selectDirectory() {
        const [path] = await Utils.openFileDialog({ canChooseFiles: false, canChooseDirectory: true, allowsMultipleSelection: false });
        return path ?? null;
      },
      allowLocalNavigation(origin) {
        const parsed = new URL(origin);
        if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1" || !parsed.port || parsed.origin !== origin) throw new Error("仅允许本机临时服务地址");
        localNavigationOrigins.add(origin);
        mainWindow.webview.setNavigationRules(getNavigationRules(connection.port));
        return () => {
          localNavigationOrigins.delete(origin);
          if (!isClosing) mainWindow.webview.setNavigationRules(getNavigationRules(connection.port));
        };
      },
      async ready(failed = false) {
        if (isClosing) return;
        if (!isShowing) {
          isShowing = true;
          // ACT: 安装器已完成注册；更新后的修复仅首次展示时执行，不阻塞主窗口。
          void restoreInstallRegistration(installDirectory);
        }
        if (failed && !connection.remote) {
          if (process.platform === "win32") confirmWindowsUpdateStartup(PATHS.RESOURCES_FOLDER, true);
          else await (Updater as DesktopRuntime["updater"]).confirmStartup?.(true);
          deliverProtocol = undefined;
          return;
        }
        if (connection.remote) {
          // 远端离线不代表本机更新启动失败；安装协议等回到独立运行后再投递。
          deliverProtocol = undefined;
          if (process.platform === "win32") confirmWindowsUpdateStartup(PATHS.RESOURCES_FOLDER);
          else await (Updater as DesktopRuntime["updater"]).confirmStartup?.();
          return;
        }
        deliverProtocol = request => {
          activateWindow();
          const eventName = request.action === "login" ? "coda:account-login" : "coda:install-plugin";
          const detail = request.action === "login"
            ? { siteId: request.siteId, id: request.id }
            : { type: request.type, url: request.url, fileName: request.fileName };
          mainWindow.webview.executeJavascript(`window.dispatchEvent(new CustomEvent(${JSON.stringify(eventName)}, { cancelable: true, detail: ${JSON.stringify(detail)} }));`);
        };
        while (pendingProtocols.length) {
          deliverProtocol(pendingProtocols[0]!);
          pendingProtocols.shift();
        }
        if (process.platform === "win32") confirmWindowsUpdateStartup(PATHS.RESOURCES_FOLDER);
        else await (Updater as DesktopRuntime["updater"]).confirmStartup?.();
      },
      openDevTools() { mainWindow.webview.openDevTools(); },
      // ACT: Windows 使用两阶段退出；macOS 与受管目录内的 Linux 使用内置更新器并校验待安装包，Linux 系统级安装改为手动下载安装包。
      updater: process.platform === "win32" ? createWindowsUpdater(PATHS.RESOURCES_FOLDER, Utils as unknown as Parameters<typeof createWindowsUpdater>[1])
        : process.platform === "linux" ? createLinuxUpdater(Updater, versionInfo)
        : { ...Updater, verifyPrepared: createMacArchiveVerifier(Updater) },
    } satisfies DesktopRuntime;
    if (process.platform === "win32") {
      const user32 = dlopen("user32.dll", {
        GetAsyncKeyState: { args: ["i32"], returns: "i16" },
      });
      isControlHeld = () => Boolean(user32.symbols.GetAsyncKeyState(0x11) & 0x8000);
      mainWindow.on("close", () => {
        clearTimeout(navigationTimer);
        user32.close();
      });
    }
    let overlayWindow: BrowserWindow | undefined;
    function openOverlayWindow(url: string, title = "大肥鱼桌面伴侣") {
      if (isClosing) return;
      const parsed = new URL(url);
      if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1" || !parsed.port) return;
      if (overlayWindow) {
        try {
          if (overlayWindow.webview?.url !== url) {
            overlayWindow.webview?.loadURL(url);
          }
          overlayWindow.show();
          overlayWindow.setAlwaysOnTop(true);
          return;
        } catch {
          overlayWindow = undefined;
        }
      }
      const { workArea } = Screen.getPrimaryDisplay();
      const overlayWidth = 384;
      const overlayHeight = 472;
      const win = new BrowserWindow({
        title,
        url,
        titleBarStyle: "hidden",
        transparent: true,
        styleMask: { Resizable: false, Miniaturizable: false },
        frame: {
          width: overlayWidth,
          height: overlayHeight,
          x: Math.max(workArea.x + 16, workArea.x + workArea.width - overlayWidth - 24),
          y: Math.max(workArea.y + 16, workArea.y + workArea.height - overlayHeight - 24),
        },
      });
      win.setAlwaysOnTop(true);
      configureOverlayWindow(win, PATHS.RESOURCES_FOLDER);
      win.on("close", () => {
        if (overlayWindow?.id === win.id) overlayWindow = undefined;
      });
      overlayWindow = win;
    }
    function closeOverlayWindow() {
      if (!overlayWindow) return;
      const win = overlayWindow;
      overlayWindow = undefined;
      try { win.close(); } catch { /* ignore */ }
    }
    const windowsOverlay = process.platform === "win32"
      ? (await import("./overlayHost")).default(PATHS.RESOURCES_FOLDER)
      : undefined;
    (globalThis as Record<string, unknown>).__codaDesktopOverlayHost = windowsOverlay ?? {
      openOverlayWindow,
      closeOverlayWindow,
    };
    void startDesktopCompanion();
    mainWindow.on("close", () => {
      windowsOverlay?.dispose();
      closeOverlayWindow();
      delete (globalThis as Record<string, unknown>).__codaDesktopOverlayHost;
      tray.remove();
      stopBotScheduler();
      void connection.close().catch(error => console.error("设备连接关闭失败：", error));
      void closeBrowsers().catch(error => console.error("浏览器关闭失败：", error));
      isClosing = true;
      deliverProtocol = undefined;
      pendingProtocols.length = 0;
    });
    function saveRuntime(port: number) {
      if (process.platform === "win32") {
        // ACT: 切换连接也更新端口；启动器通过 PID 忽略已退出进程留下的记录。
        writeAtomicSync(resolve(PATHS.RESOURCES_FOLDER, "desktopRuntime.json"), JSON.stringify({ pid: process.pid, port }));
      }
    }
    saveRuntime(connection.port);
    function getNavigationRules(port: number) {
      return [
        "^http://*",
        "^https://*",
        `http://127.0.0.1:${port}/*`,
        "https://challenges.cloudflare.com/*",
        ...[...localNavigationOrigins].map(origin => `${origin}/*`),
      ];
    }
  } catch (error) {
    await desktopConnection?.close().catch(error => console.error("设备连接关闭失败：", error));
    console.error("桌面启动失败：", error);
    if (process.platform === "win32") {
      try { confirmWindowsUpdateStartup(PATHS.RESOURCES_FOLDER, true); }
      catch (resultError) { console.error("更新启动结果写入失败：", resultError); }
    }
    Utils.quit(1);
  }
}

void start();
