type DocEditorsModule = typeof import("@coda/doc-editors");
type DocViewerModule = typeof import("@coda/doc-editors/viewer");

// 线上 Web（--mode web）严格不打包也不提供 @coda/doc-editors（M7 红线与 codaDocsDesign §2.1）。
export function loadDocEditorsModule(): Promise<DocEditorsModule> {
  return Promise.reject(new Error("线上 Web 不提供桌面原生文档引擎"));
}

export function loadDocViewerModule(): Promise<DocViewerModule> {
  return Promise.reject(new Error("线上 Web 不提供桌面原生文档查看器"));
}
