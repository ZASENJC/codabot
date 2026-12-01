type HarnessModule = typeof import("@coda/harness");

// 线上 Web 构建不打包也不提供 @coda/harness（由 vite.config.ts 在 mode === "web" 时替换 harnessSource.ts）。
export function loadHarnessModule(): Promise<HarnessModule> {
  return Promise.reject(new Error("当前版本不提供 Coda Harness"));
}
