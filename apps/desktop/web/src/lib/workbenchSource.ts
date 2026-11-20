// 工作台的取用方式由构建决定：线上 Web、独立 Server 与开发模式直接打包 @coda/workbench；
// 桌面客户端构建把本文件换成 workbenchInstalled.ts，按需加载本机下载的签名包（见 vite.config.ts）。
export function loadWorkbenchModule() {
  return import("@coda/workbench");
}
