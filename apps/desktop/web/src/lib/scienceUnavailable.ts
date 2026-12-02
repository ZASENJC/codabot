type ScienceModule = typeof import("@coda/science");

// 线上 Web 构建不打包也不提供 @coda/science（由 vite.config.ts 在 mode === "web" 时替换 scienceSource.ts）。
export function loadScienceModule(): Promise<ScienceModule> {
  return Promise.reject(new Error("当前版本不提供 Coda for Science"));
}
