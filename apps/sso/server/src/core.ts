import { fileNameToRoutePath, generateRouter } from "@coda/server-kit/routes";

function resolveMountPaths(routeKey: string): string[] {
  if (routeKey === "oidc/discovery.ts") {
    return ["/oidc/.well-known/openid-configuration", "/oidc/discovery"];
  }
  if (routeKey.startsWith("oidc/")) {
    return [`/oidc${fileNameToRoutePath(routeKey.slice("oidc/".length))}`];
  }
  if (routeKey === "sso/pay/ezpay/notifyPost.ts") {
    return ["/api/sso/pay/ezpay/notify"];
  }
  if (routeKey.startsWith("sso/")) {
    return [`/api/sso${fileNameToRoutePath(routeKey.slice("sso/".length))}`];
  }
  return [`/api${fileNameToRoutePath(routeKey)}`];
}

export default async function buildRoute(): Promise<void> {
  await generateRouter({ sourceRoot: import.meta.dirname, mountPaths: resolveMountPaths });
}

if (import.meta.main) await buildRoute();
