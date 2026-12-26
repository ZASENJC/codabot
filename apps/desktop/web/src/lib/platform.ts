// ACT: 客户端切换连接会重新加载页面，运行模式只在启动时读取。
const parameters = new URLSearchParams(window.location.search);

export const isMobile = parameters.get("mobile") === "1";
export const isDesktop = parameters.get("desktop") === "1";
export const isTauriShell = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const isRemoteConnection = (isMobile || isDesktop) && parameters.get("remote") === "1";
export const isRemoteMobile = isMobile && isRemoteConnection;
// 云端接力：线上 Web 经中继打开桌面本机的工作台，页面由桌面提供，项目文件留在桌面。
export const isCloudRelay = import.meta.env.VITE_CODA_HOST !== "web" && !isMobile && !isDesktop && parameters.get("relay") === "1";
// macOS 与 Windows 桌面窗口使用融合无标题栏样式：macOS 避让左上角红黄绿按钮，Windows 在右上角内嵌窗口控制按钮。
export const isMacWindow = isDesktop && /mac/i.test(navigator.platform);
export const isWindowsWindow = isDesktop && /win/i.test(navigator.platform);
const platformUa = `${navigator.platform} ${navigator.userAgent}`;
export const isLinux = !isMacWindow
  && !isWindowsWindow
  && !/mac|win|android|iphone|ipad|ipod/i.test(platformUa)
  && /linux|x11/i.test(platformUa);
export const isLinuxWindow = isDesktop && !isRemoteConnection && isLinux;
export const isLinuxDesktop = isLinuxWindow;
export const hasInsetTitlebar = isMacWindow || isWindowsWindow;
// 模块独立窗口（docs/moduleSplitDesign.md §2.6、MS-D8）：外壳以 `window=<模块>` 打开，只显示这一个模块。
const windowParameter = isDesktop ? parameters.get("window") : null;
export const moduleWindowId = windowParameter === "work" || windowParameter === "harness" || windowParameter === "science" || windowParameter === "news"
  ? windowParameter
  : undefined;
export const isModuleWindow = moduleWindowId !== undefined;

type MacBridgeWindow = Window & {
  __codaMacGlass?: boolean;
  __codaMacSystemDark?: boolean;
  __codaSplashHolding?: boolean;
  __codaSetMacAppearance?: (theme: string) => void;
};

// 仅在 Tauri macOS 原生玻璃窗口启用通透底面，其他端维持原底色。
export const isMacGlassWindow = isMacWindow && typeof window !== "undefined" && Boolean((window as MacBridgeWindow).__codaMacGlass);

export function readMacSystemDark(): boolean | undefined {
  if (!isMacGlassWindow) return undefined;
  const value = (window as MacBridgeWindow).__codaMacSystemDark;
  return typeof value === "boolean" ? value : undefined;
}

export function isMacSplashHolding(): boolean {
  if (!isMacGlassWindow) return false;
  return Boolean((window as MacBridgeWindow).__codaSplashHolding);
}

export function syncMacAppearance(theme: string) {
  if (!isMacGlassWindow) return;
  (window as MacBridgeWindow).__codaSetMacAppearance?.(theme);
}
