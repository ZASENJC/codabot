// Coda for Science 的取用方式由构建决定：开发模式直接打包 @coda/science；
// 桌面客户端构建把本文件换成 scienceInstalled.ts，线上 Web 换成 scienceUnavailable.ts（见 vite.config.ts）。
export function loadScienceModule() {
  return import("@coda/science");
}
