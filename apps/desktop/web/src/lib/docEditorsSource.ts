// 桌面端通过动态 import() 按需加载共享文档引擎包；线上 Web（--mode web）在 vite.config.ts 中替换为 docEditorsUnavailable.ts。
export function loadDocEditorsModule() {
  return import("@coda/doc-editors");
}

export function loadDocViewerModule() {
  return import("@coda/doc-editors/viewer");
}
