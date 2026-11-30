import { createHash, timingSafeEqual } from "node:crypto";
import { realpath, stat } from "@coda/file";
import { dirname, isAbsolute, resolve } from "node:path";
import type { Request } from "express";
import conf from "@/utils/conf";
import { getAppOrigin } from "@/utils/mcp/control";
import { isWithin } from "@/utils/workspace/files";
import { getRuntimePlatform } from "@/lib/platform";
import { thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";

export type A2aSettings = {
  enabled: boolean;
  directory: string;
  token: string;
  modelId: string;
  thinkingLevel?: ThinkingLevel;
};

let controller = new AbortController();
let nativeA2aBridge: { proxyUrl: string; proxyToken: string } | undefined;

export function attachNativeA2aAuthority(config: { proxyUrl: string; proxyToken: string }): void {
  nativeA2aBridge = config;
}

export function abortA2aTasks(): void {
  const previousController = controller;
  controller = new AbortController();
  previousController.abort(new Error("A2A 设置已修改，当前任务已取消"));
}

export function getA2aSettings(): A2aSettings {
  const value = (conf.get("a2a") ?? {}) as Partial<Record<keyof A2aSettings, unknown>>;
  return {
    enabled: value?.enabled === true,
    directory: typeof value?.directory === "string" ? value.directory : "",
    token: typeof value?.token === "string" ? value.token : "",
    modelId: typeof value?.modelId === "string" ? value.modelId : "",
    thinkingLevel: thinkingLevels.includes(value.thinkingLevel as ThinkingLevel) ? value.thinkingLevel as ThinkingLevel : undefined,
  };
}

export function getA2aUrl(req: Request) {
  return `${req.protocol}://${req.get("host")}/a2a`;
}

export async function resolveA2aWorkspace(path = getA2aSettings().directory) {
  if (!isAbsolute(path)) throw Object.assign(new Error("请配置 A2A 工作目录的绝对路径"), { status: 400 });
  const directory = await realpath(path).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT" || error.code === "ENOTDIR") throw Object.assign(new Error("A2A 工作目录不存在，请重新选择"), { status: 404 });
    throw error;
  });
  if (!(await stat(directory)).isDirectory()) throw Object.assign(new Error("A2A 工作目录必须是文件夹"), { status: 400 });
  if (getRuntimePlatform().local) return directory;
  const root = await realpath(resolve(dirname(conf.path), "workspaces")).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return;
    throw error;
  });
  if (!root || !isWithin(root, directory)) throw Object.assign(new Error("服务器部署只能使用服务器工作区"), { status: 403 });
  return directory;
}

export async function authenticateA2a(req: Request): Promise<string | undefined> {
  if (getRuntimePlatform().requiresLocalHost && !["localhost", "127.0.0.1", "[::1]"].includes(req.hostname)) return;
  if (req.get("origin")) {
    try { getAppOrigin(req); } catch { return; }
  }
  const authorization = req.get("authorization") ?? "";
  if (nativeA2aBridge) {
    if (!authorization.startsWith("Bearer ")) return;
    const candidate = authorization.slice("Bearer ".length);
    if (candidate.length < 32 || candidate.length > 8192) return;
    const response = await fetch(`${nativeA2aBridge.proxyUrl}/_control/native/a2a/verify`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "x-coda-vault-proxy-token": nativeA2aBridge.proxyToken,
      },
      body: JSON.stringify({ bearer: candidate }),
      redirect: "error",
      signal: AbortSignal.timeout(10000),
    }).catch(() => undefined);
    if (!response?.ok) return;
    const body = await response.json().catch(() => undefined) as { ok?: boolean; userId?: unknown } | undefined;
    return body?.ok === true && typeof body.userId === "string" ? body.userId : undefined;
  }
  const { enabled, token } = getA2aSettings();
  if (!enabled || token.length < 32) return;
  const actual = Buffer.from(authorization);
  const expected = Buffer.from(`Bearer ${token}`);
  if (actual.length !== expected.length || !timingSafeEqual(actual, expected)) return;
  return createHash("sha256").update(token).digest("hex");
}

export function getA2aSignal() {
  return controller.signal;
}

conf.onDidChange("a2a", (next, previous) => {
  if (JSON.stringify(next) === JSON.stringify(previous)) return;
  abortA2aTasks();
});
