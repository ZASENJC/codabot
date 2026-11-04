import { fileNameToRoutePath, generateRouter } from "@coda/server-kit/routes";

// 网关接口统一挂在 /v1 下，地址与 OpenAI 兼容协议保持一致。
export default async function buildRoute(): Promise<void> {
  await generateRouter({ sourceRoot: import.meta.dirname, mountPaths: routeKey => [`/v1${fileNameToRoutePath(routeKey)}`] });
}

if (import.meta.main) await buildRoute();
