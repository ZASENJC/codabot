type WorkbenchModule = typeof import("@coda/workbench");

// 线上 Web 或非 Work 独立桌面 App 构建不打包也不提供 @coda/workbench（由 vite.config.ts 在 disabled 时替换 workbenchSource.ts）。
export function loadWorkbenchModule(): Promise<WorkbenchModule> {
  return Promise.reject(new Error("当前版本不提供 Coda for Work"));
}
