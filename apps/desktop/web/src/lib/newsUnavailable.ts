type NewsModule = typeof import("@coda/news");

// 线上 Web 与独立 App 构建不打包也不提供 @coda/news（由 vite.config.ts 在 disabledNews 时替换 newsSource.ts）。
export function loadNewsModule(): Promise<NewsModule> {
  return Promise.reject(new Error("当前版本不提供 Coda News"));
}
