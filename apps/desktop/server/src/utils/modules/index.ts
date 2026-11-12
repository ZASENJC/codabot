import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { lstat, mkdir, readFile, readdir, unlink, writeAtomic } from "@coda/file";
import express from "express";
import type { Request } from "express";
import type { DesktopRuntime } from "@coda/contracts/desktop";
import { createMcpRouter, type McpTool } from "@coda/mcp";
import conf from "@/utils/conf";
import { recordOpenAiProtocolOutcome, type OpenAiWireProtocol } from "@coda/server-kit/ai";
import type { TenantId } from "@coda/identity/types";
import { gatewayProtocolScopeKey, listDesktopAiModels } from "@/utils/desktop/ai";
import { gatewayOrigin, siteSession } from "@/utils/desktop/account";
import { resolveCustomTextModel } from "@/utils/desktop/providers";
import { getMcpTools } from "@/utils/mcp/tools";
import { skillResources } from "@/utils/mcp/resources";
import { isLocalWorkspaceRequest } from "@/utils/workspace";
import { getRuntimePlatform } from "@/lib/platform";

const directory = join(dirname(conf.path), "modules");
const namePattern = /^[a-z][a-zA-Z0-9]{0,63}$/;
const require = createRequire(import.meta.url);
let tail = Promise.resolve();

type ModuleInstance = {
  view: string;
  dispatch(action: string, input: unknown): Promise<unknown>;
  dispose(): Promise<void>;
};
type ModuleDefinition = {
  id: string;
  label: string;
  create(context: {
    dataDirectory: string;
    gatewayOrigin: typeof gatewayOrigin;
    listModels: typeof listDesktopAiModels;
    siteSession: typeof siteSession;
    resolveCustomModel?: typeof resolveCustomTextModel;
    allowLocalNavigation(origin: string): () => void;
    createMcpApp(authorize: (request: Request) => boolean, mapTools?: (tools: McpTool[]) => McpTool[]): express.Express;
  }): Promise<ModuleInstance>;
};
type ActiveModule = { definition: ModuleDefinition; instance: ModuleInstance; revision: string; timer: ReturnType<typeof setInterval> };
const active = new Map<string, ActiveModule>();

function serial<T>(run: () => Promise<T>) {
  const next = tail.then(run);
  tail = next.then(() => {}, () => {});
  return next;
}
function invalid(message: string, status = 400): never { throw Object.assign(new Error(message), { status }); }
function assertName(name: string) { if (!namePattern.test(name)) invalid("模块名称无效"); }
function modulePath(name: string) { assertName(name); return join(directory, `${name}.module.js`); }
function disabledPath(name: string) { return join(directory, `${name}.disabled`); }
function removedPath(name: string) { return join(directory, `${name}.removed`); }
async function exists(path: string) {
  return lstat(path).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return undefined; throw error; });
}
async function readModule(name: string) {
  const path = modulePath(name);
  const info = await exists(path);
  if (!info) invalid("模块不存在", 404);
  if (!info.isFile() || info.isSymbolicLink() || info.size > 20 * 1024 * 1024) invalid("模块必须是不超过 20 MB 的普通文件");
  const source = await readFile(path);
  return { path, revision: Bun.hash(source).toString(16) };
}
async function unload(name: string) {
  const item = active.get(name);
  if (!item) return;
  active.delete(name);
  clearInterval(item.timer);
  await item.instance.dispose();
  delete require.cache[modulePath(name)];
}
function context(app: Request["app"]) {
  return {
    dataDirectory: dirname(conf.path),
    gatewayOrigin,
    // 模块本机桥接同时支持 OpenAI Chat Completions 与 Responses，Anthropic 协议的自定义模型不提供给模块。
    listModels: async (...args: Parameters<typeof listDesktopAiModels>) =>
      (await listDesktopAiModels(...args)).filter(model => model.protocol === "openai-completions" || model.protocol === "openai-responses"),
    siteSession,
    resolveCustomModel: async (...args: Parameters<typeof resolveCustomTextModel>) => {
      const resolved = await resolveCustomTextModel(...args);
      return resolved && (resolved.model.protocol === "openai-completions" || resolved.model.protocol === "openai-responses")
        ? resolved
        : null;
    },
    reportProtocolOutcome(input: {
      modelId: string;
      scopeKey: string;
      verified?: OpenAiWireProtocol;
      unsupported?: OpenAiWireProtocol;
    }) {
      recordOpenAiProtocolOutcome(input.scopeKey, input.modelId, {
        ...(input.verified ? { verified: input.verified } : {}),
        ...(input.unsupported ? { unsupported: input.unsupported } : {}),
      });
    },
    gatewayScopeKey(tenant: TenantId, group?: string) {
      return gatewayProtocolScopeKey(tenant, group);
    },
    allowLocalNavigation(origin: string) {
      const target = new URL(origin);
      if (target.protocol !== "http:" || target.hostname !== "127.0.0.1" || !target.port || target.origin !== origin) invalid("模块地址必须是本机临时端口");
      return (app.locals.desktop as DesktopRuntime | undefined)?.allowLocalNavigation?.(origin) ?? (() => {});
    },
    createMcpApp(authorize: (request: Request) => boolean, mapTools?: (tools: McpTool[]) => McpTool[]) {
      const app = express();
      app.use(express.json({ limit: "32mb" }));
      const router = createMcpRouter({ authorize, getTools: async () => {
        const tools = await getMcpTools({ independent: true });
        return mapTools ? mapTools(tools) : tools;
      }, resources: skillResources });
      app.use("/mcp", router);
      return Object.assign(app, { closeMcp: () => router.close() });
    },
  };
}
async function load(name: string, app: Request["app"]) {
  const { path, revision } = await readModule(name);
  if (await exists(disabledPath(name)) || await exists(removedPath(name))) invalid("模块已停用", 404);
  const previous = active.get(name);
  if (previous?.revision === revision) return previous;
  if (previous) await unload(name);
  delete require.cache[path];
  const definition = (await import(`${pathToFileURL(path).href}?revision=${revision}`)).default as ModuleDefinition;
  if (definition?.id !== name || typeof definition.label !== "string" || !definition.label.trim() || typeof definition.create !== "function") invalid("模块定义无效");
  const instance = await definition.create(context(app));
  if (typeof instance?.view !== "string" || typeof instance.dispatch !== "function" || typeof instance.dispose !== "function") invalid("模块实例无效");
  const after = await exists(path);
  if (!after || await exists(disabledPath(name)) || await exists(removedPath(name))) {
    await instance.dispose();
    invalid("模块已移除或停用", 404);
  }
  const timer = setInterval(() => {
    void serial(async () => {
      if (active.get(name)?.revision !== revision) return;
      const current = await exists(path);
      if (!current || !current.isFile() || current.isSymbolicLink() || await exists(disabledPath(name)) || await exists(removedPath(name))) {
        if (!current && !await exists(removedPath(name))) await writeAtomic(removedPath(name), "", { exclusive: true, mode: 0o600 }).catch((error: NodeJS.ErrnoException) => { if (error.code !== "EEXIST") throw error; });
        await unload(name);
      }
    }).catch(error => console.error("模块状态检查失败", error));
  }, 1000);
  timer.unref();
  const item = { definition, instance, revision, timer };
  active.set(name, item);
  return item;
}

export function guard(request: Request, view = false) {
  if ((!request.app.locals.desktop && !getRuntimePlatform().nativeDevelopment) || request.get("x-coda-local-client") === "0" || !["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(request.socket.remoteAddress ?? "") || !["127.0.0.1", "localhost", "[::1]"].includes(request.hostname)) invalid("此功能仅在本机桌面客户端可用", 403);
  if (!view) {
    if (!isLocalWorkspaceRequest(request)) invalid("仅允许本机页面管理模块", 403);
  } else {
    const source = request.get("origin") ?? request.get("referer");
    let origin = "";
    try { if (source) origin = new URL(source).origin; } catch { /* 无效来源直接拒绝。 */ }
    if (origin !== `${request.protocol}://${request.get("host")}`) invalid("仅允许本机页面访问模块", 403);
  }
}
export async function initialize(source: string) {
  await mkdir(directory, { recursive: true, mode: 0o700 });
  if ((await lstat(directory)).isSymbolicLink()) throw new Error("模块目录不能是符号链接");
  const files = await readdir(source, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return []; throw error; });
  const stateFile = join(directory, "bundled.json");
  const stateInfo = await exists(stateFile);
  if (stateInfo && (!stateInfo.isFile() || stateInfo.isSymbolicLink())) throw new Error("模块安装状态必须是普通文件");
  const stateText = await readFile(stateFile, "utf8").catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return "{}"; throw error; });
  const state = JSON.parse(stateText) as Record<string, string>;
  for (const file of files) {
    const match = /^([a-z][a-zA-Z0-9]{0,63})\.module\.js$/.exec(file.name);
    if (!file.isFile() || !match) continue;
    const name = match[1]!;
    const target = modulePath(name);
    const current = await exists(target);
    if (current && (!current.isFile() || current.isSymbolicLink())) continue;
    if (await exists(removedPath(name))) continue;
    if (!current && Object.hasOwn(state, name)) {
      await writeAtomic(removedPath(name), "", { exclusive: true, mode: 0o600 }).catch((error: NodeJS.ErrnoException) => { if (error.code !== "EEXIST") throw error; });
      continue;
    }
    const incoming = await readFile(join(source, file.name));
    const previousHash = current?.isFile() ? Bun.hash(await readFile(target)).toString(16) : undefined;
    const nextHash = Bun.hash(incoming).toString(16);
    if (!current || previousHash === state[name]) {
      if (previousHash !== nextHash) await writeAtomic(target, incoming, { exclusive: !current, mode: 0o600 });
      state[name] = nextHash;
    }
  }
  await writeAtomic(stateFile, JSON.stringify(state), { mode: 0o600 });
}
export function list() {
  return serial(async () => {
    await mkdir(directory, { recursive: true, mode: 0o700 });
    const files = await readdir(directory, { withFileTypes: true });
    const result: { id: string; label: string; enabled: boolean }[] = [];
    for (const file of files) {
      const match = /^([a-z][a-zA-Z0-9]{0,63})\.module\.js$/.exec(file.name);
      if (!file.isFile() || !match) continue;
      const name = match[1]!;
      const enabled = !await exists(disabledPath(name)) && !await exists(removedPath(name));
      try {
        const info = await readModule(name);
        const definition = (await import(`${pathToFileURL(info.path).href}?revision=${info.revision}`)).default as ModuleDefinition;
        if (definition?.id !== name || typeof definition.label !== "string" || typeof definition.create !== "function") throw new Error("模块定义无效");
        result.push({ id: name, label: definition.label, enabled });
      } catch { result.push({ id: name, label: name, enabled: false }); }
    }
    return result;
  });
}
export function view(name: string, app: Request["app"]) { return serial(async () => (await load(name, app)).instance.view); }
export async function run(name: string, action: string, input: unknown, app: Request["app"]) {
  if (!["enable", "disable", "uninstall"].includes(action)) {
    const item = await serial(() => load(name, app));
    return item.instance.dispatch(action, input);
  }
  return serial(async () => {
    await readModule(name);
    if (action === "enable") {
      await unlink(disabledPath(name)).catch((error: NodeJS.ErrnoException) => { if (error.code !== "ENOENT") throw error; });
      return {};
    }
    if (action === "disable") {
      await writeAtomic(disabledPath(name), "", { mode: 0o600 });
      await unload(name);
      return {};
    }
    await writeAtomic(removedPath(name), "", { mode: 0o600 });
    await unload(name);
    await unlink(modulePath(name));
    return {};
  });
}
export async function closeModules() { await serial(async () => { for (const name of [...active.keys()]) await unload(name); }); }
process.once("exit", () => { for (const item of active.values()) void item.instance.dispose(); });
