// ACT: 客户端切换连接会重新加载页面，运行模式只在启动时读取。
const parameters = new URLSearchParams(window.location.search);

export const isMobile = parameters.get("mobile") === "1";
export const isDesktop = parameters.get("desktop") === "1";
export const isRemoteConnection = (isMobile || isDesktop) && parameters.get("remote") === "1";
export const isRemoteMobile = isMobile && isRemoteConnection;
// 云端接力：线上 Web 经中继打开桌面本机的工作台，页面由桌面提供，项目文件留在桌面。
export const isCloudRelay = import.meta.env.VITE_CODA_HOST !== "web" && !isMobile && !isDesktop && parameters.get("relay") === "1";
// macOS 桌面窗口使用内嵌红黄绿按钮的无标题栏样式，页面需预留拖动带并避让左上角按钮。
export const isMacWindow = isDesktop && /mac/i.test(navigator.platform);
