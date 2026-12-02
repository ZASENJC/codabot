// 工作台的取用方式由构建决定：仅开发模式与独立 Coda for Work App 直接打包 @coda/workbench；
// 线上 Web（--mode web）禁用并替换为 workbenchUnavailable.ts；
// 桌面正式构建替换为 workbenchInstalled.ts，按需加载本机下载的签名包（见 vite.config.ts）。
export function loadWorkbenchModule() {
  return import("@coda/workbench");
}
