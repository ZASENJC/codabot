// Coda Harness 的取用方式由构建决定：开发模式直接打包 @coda/harness；
// 桌面客户端构建把本文件换成 harnessInstalled.ts，线上 Web 换成 harnessUnavailable.ts（见 vite.config.ts）。
export function loadHarnessModule() {
  return import("@coda/harness");
}
