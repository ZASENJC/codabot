import type { GatewayHost } from "./host";

// 各功能模块共用的运行上下文：宿主接口加上启动时解析好的全局下载白名单与禁止当作产物下载源的内部中转来源。
export type GatewayContext = Omit<GatewayHost, "env"> & {
  globalDownloadOrigins: string[];
  forbiddenDownloadOrigins: ReadonlySet<string>;
};
