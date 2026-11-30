import { t, translateMessage, validationOptions } from "@/lib/i18n";
import { createHash } from "node:crypto";
import { lstat, mkdir, readFile, readdir, unlink, writeFile } from "@coda/file";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import * as zod from "zod";
import { parseToolMetadata, toolNameSchema, type ToolMetadata, type ToolPlugin } from "@coda/tools-scaffold/runtime";
import conf from "@/utils/conf";
import { assertAgentCanToggleCoreTool, optionalBundledTools, retiredBundledTools } from "@/utils/plugins/builtins";
import { isNativeBackgroundPlugin, isNativePluginsManaged } from "@/utils/bot/botAuthority";

export { optionalBundledTools, retiredBundledTools } from "@/utils/plugins/builtins";

export { toolNameSchema } from "@coda/tools-scaffold/runtime";

const { z } = zod;

// ACT: 工具复用宿主 Zod 4；虚拟模块不依赖安装目录中的 node_modules。
Bun.plugin({
  name: "toolHost",
  setup(build) {
    build.module("coda:tool-zod", () => ({ exports: zod, loader: "object" }));
  },
});

export const toolsDirectory = resolve(dirname(conf.path), "tools");
const toolsV2Directory = resolve(dirname(conf.path), "toolsV2");
const v1RetiredHint = "此插件使用 v1，已停用；请用插件构建器重建为 v2";
const loadedTools = new Map<string, { plugin: ToolPlugin; revision: string }>();
const toolLifecycles = new Map<string, AbortController>();
const require = createRequire(import.meta.url);

export async function toolDataDirectory(name: string) {
  toolNameSchema.parse(name, validationOptions());
  const directory = resolve(dirname(conf.path), "toolData", name);
  await mkdir(directory, { recursive: true });
  return directory;
}

export async function disposeTool(name: string) {
  const lifecycle = toolLifecycles.get(name);
  if (lifecycle) {
    toolLifecycles.delete(name);
    lifecycle.abort(new Error(t`工具「${name}」已停用或卸载`));
  }
  const path = resolve(toolsDirectory, `${name}.tool.js`);
  const plugin = loadedTools.get(path)?.plugin;
  if (plugin?.dispose) await plugin.dispose();
  loadedTools.delete(path);
  delete require.cache[path];
}

export function getToolLifecycleSignal(name: string): AbortSignal {
  let lifecycle = toolLifecycles.get(name);
  if (!lifecycle || lifecycle.signal.aborted) {
    lifecycle = new AbortController();
    toolLifecycles.set(name, lifecycle);
  }
  return lifecycle.signal;
}

export async function assertToolActive(name: string, expectedSignal: AbortSignal, displayName = name) {
  const [toolFile, disabledMarker] = await Promise.all([
    lstat(resolve(toolsDirectory, `${name}.tool.js`)).catch((err: NodeJS.ErrnoException) => {
      if (err.code === "ENOENT") return null;
      throw err;
    }),
    lstat(resolve(toolsDirectory, `${name}.disabled`)).catch((err: NodeJS.ErrnoException) => {
      if (err.code === "ENOENT") return null;
      throw err;
    }),
  ]);
  if (!toolFile?.isFile() || disabledMarker) {
    throw new Error(t`工具「${displayName}」已禁用或卸载`);
  }
  if (expectedSignal.aborted) {
    throw new Error(t`工具「${displayName}」已重新加载（配置、版本或启用状态有变化），本条消息内无法继续调用，新设置从下一条消息起生效，无需重新启用`);
  }
}

export function parseTool(source: string, name: string) {
  const metadata = parseToolMetadata(source, name);
  const client = parseToolClient(source);
  if ((metadata.components.length || metadata.configComponent) && !client) throw Object.assign(new Error("工具声明了组件但缺少客户端界面"), { status: 400 });
  return { metadata, client };
}

function parseToolClient(source: string) {
  const line = source.split(/\r?\n/, 2)[1];
  if (!line?.startsWith("/*! codaToolClient:")) return;
  try {
    const data = line.match(/^\/\*! codaToolClient:([^\r\n]*) \*\/$/)?.[1];
    const client = z.strictObject({ code: z.string().min(1).refine(code => !!code.trim()), css: z.string() }).parse(JSON.parse(data ?? ""));
    new Bun.Transpiler({ loader: "js" }).scan(client.code);
    return client;
  } catch {
    throw Object.assign(new Error("工具客户端界面格式或脚本语法无效"), { status: 400 });
  }
}

export async function readTool(name: string, directory = toolsDirectory) {
  toolNameSchema.parse(name, validationOptions());
  const path = resolve(directory, `${name}.tool.js`);
  const file = await lstat(path);
  if (!file.isFile()) throw Object.assign(new Error("工具文件无效"), { status: 400 });
  if (file.size > 20 * 1024 * 1024) throw Object.assign(new Error("工具文件不能超过 20 MB"), { status: 400 });
  const source = await readFile(path, "utf8");
  return { path, source, revision: createHash("sha256").update(source).digest("hex"), ...parseTool(source, name) };
}

export function getToolConfig(metadata: ToolMetadata): Record<string, unknown> {
  const defaults = Object.fromEntries(metadata.configRules
    .filter(rule => typeof rule.field === "string" && rule.value !== undefined)
    .map(rule => [rule.field, rule.value]));
  const saved = conf.get("toolConfigs", {});
  return { ...defaults, ...(Object.hasOwn(saved, metadata.name) ? saved[metadata.name] : {}) };
}

function parseV2ToolHeader(source: string, name: string): ToolMetadata {
  const first = (source.split(/\r?\n/, 1)[0] ?? "").trim();
  const raw = first.match(/^\/\*! codaTool:([^\r\n]*) \*\/$/)?.[1];
  if (!raw) throw Object.assign(new Error("插件缺少有效的文件头元数据"), { status: 400 });
  const parsed = JSON.parse(raw) as Record<string, unknown>;
  if (parsed.schemaVersion !== 2 || parsed.apiVersion !== 2 || parsed.backend !== "esm" || parsed.type !== "tool" || parsed.name !== name) {
    throw Object.assign(new Error("插件清单版本或类型不符"), { status: 400 });
  }
  const str = (key: string, fallback = "") => typeof parsed[key] === "string" ? parsed[key] : fallback;
  const components = Array.isArray(parsed.components) ? parsed.components.filter((c): c is string => typeof c === "string") : [];
  const configRules = Array.isArray(parsed.configRules) ? parsed.configRules.filter((r): r is Record<string, unknown> => !!r && typeof r === "object" && !Array.isArray(r)) : [];
  return {
    schemaVersion: 2 as unknown as ToolMetadata["schemaVersion"],
    apiVersion: 2 as unknown as ToolMetadata["apiVersion"],
    type: "tool",
    name,
    displayName: str("displayName", name),
    description: str("description"),
    version: str("version"),
    author: str("author"),
    repository: str("repository"),
    license: str("license"),
    readme: str("readme"),
    environments: ["desktop"],
    prompt: str("prompt"),
    components,
    configComponent: parsed.configComponent === true,
    configRules: configRules as ToolMetadata["configRules"],
  };
}

export async function listTools() {
  if (isNativePluginsManaged()) {
    const [v2Entries, legacyEntries] = await Promise.all([
      readdir(toolsV2Directory, { withFileTypes: true }).catch((err: NodeJS.ErrnoException) => {
        if (err.code === "ENOENT") return [];
        throw err;
      }),
      readdir(toolsDirectory, { withFileTypes: true }).catch((err: NodeJS.ErrnoException) => {
        if (err.code === "ENOENT") return [];
        throw err;
      }),
    ]);
    const disabledSet = new Set<string>();
    const v2Names = new Set<string>();
    const legacyNames = new Set<string>();
    for (const entry of v2Entries) {
      if (entry.name.endsWith(".disabled")) disabledSet.add(entry.name.slice(0, -9));
      else if (entry.isFile() && /^[a-z][a-zA-Z0-9]*\.tool\.js$/.test(entry.name)) {
        const name = entry.name.slice(0, -8);
        if (!retiredBundledTools.has(name)) v2Names.add(name);
      }
    }
    for (const entry of legacyEntries) {
      if (entry.name.endsWith(".disabled")) disabledSet.add(entry.name.slice(0, -9));
      else if (entry.isFile() && /^[a-z][a-zA-Z0-9]*\.tool\.js$/.test(entry.name)) {
        const name = entry.name.slice(0, -8);
        if (!retiredBundledTools.has(name)) legacyNames.add(name);
      }
    }
    const allNames = [...new Set([...v2Names, ...legacyNames])].sort((a, b) => a.localeCompare(b));
    return Promise.all(allNames.map(async name => {
      if (v2Names.has(name)) {
        const enabled = !disabledSet.has(name);
        try {
          const path = resolve(toolsV2Directory, `${name}.tool.js`);
          const file = await lstat(path);
          if (!file.isFile() || file.size > 20 * 1024 * 1024) throw new Error("工具文件无效");
          const source = await readFile(path, "utf8");
          const revision = createHash("sha256").update(source).digest("hex");
          const metadata = parseV2ToolHeader(source, name);
          return { ...metadata, installed: true as const, enabled, config: getToolConfig(metadata), revision, loadError: "" };
        } catch (err) {
          const loadError = translateMessage(err instanceof Error ? err.message : "工具文件无法读取");
          return { name, version: "", displayName: name, description: loadError, author: "", repository: "", license: "", components: [], configComponent: false, configRules: [], installed: true as const, enabled, config: {}, revision: "", loadError };
        }
      }
      // 仅剩旧 v1 文件：桌面已停用 v1，不加载也不启用，仅返回停用提示。
      try {
        const { metadata, revision } = await readTool(name);
        return { ...metadata, installed: true as const, enabled: false, config: getToolConfig(metadata), revision, loadError: v1RetiredHint };
      } catch {
        return { name, version: "", displayName: name, description: v1RetiredHint, author: "", repository: "", license: "", components: [], configComponent: false, configRules: [], installed: true as const, enabled: false, config: {}, revision: "", loadError: v1RetiredHint };
      }
    }));
  }
  const files = await readdir(toolsDirectory, { withFileTypes: true }).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return [];
    throw err;
  });
  return Promise.all(files.filter(file => {
    if (!file.isFile() || !/^[a-z][a-zA-Z0-9]*\.tool\.js$/.test(file.name)) return false;
    return !retiredBundledTools.has(file.name.slice(0, -8));
  })
    .sort((left, right) => left.name.localeCompare(right.name))
    .map(async file => {
      const name = file.name.slice(0, -8);
      const enabled = !files.some(entry => entry.name === `${name}.disabled`);
      try {
        const { path, metadata, revision } = await readTool(name);
        // 安装文件可能绕过安装器被换掉；模块缓存仍是旧代码，须在交出新修订前丢弃。
        const loaded = loadedTools.get(path);
        if (loaded && loaded.revision !== revision) await disposeTool(name);
        return { ...metadata, installed: true as const, enabled, config: getToolConfig(metadata), revision, loadError: "" };
      } catch (err) {
        const loadError = translateMessage(err instanceof Error ? err.message : "工具文件无法读取");
        return { name, version: "", displayName: name, description: loadError, author: "", repository: "", license: "", components: [], configComponent: false, configRules: [], installed: true as const, enabled, config: {}, revision: "", loadError };
      }
    }));
}

export async function listOptionalBundledTools(sourceDirectory: string | undefined, installedNames: ReadonlySet<string>) {
  if (!sourceDirectory) return [];
  const files = await readdir(sourceDirectory, { withFileTypes: true }).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return [];
    throw err;
  });
  return Promise.all(files
    .filter(file => file.isFile() && /^[a-z][a-zA-Z0-9]*\.tool\.js$/.test(file.name))
    .map(file => file.name.slice(0, -8))
    .filter(name => optionalBundledTools.has(name) && !installedNames.has(name))
    .sort((left, right) => left.localeCompare(right))
    .map(async name => {
      try {
        const { metadata, revision } = await readTool(name, sourceDirectory);
        return { ...metadata, installed: false as const, enabled: false, config: {}, revision, loadError: "" };
      } catch (err) {
        const loadError = translateMessage(err instanceof Error ? err.message : "工具文件无法读取");
        return { name, version: "", displayName: name, description: loadError, author: "", repository: "", license: "", components: [], configComponent: false, configRules: [], installed: false as const, enabled: false, config: {}, revision: "", loadError };
      }
    }));
}

export async function loadTool(name: string, directory = toolsDirectory) {
  // N2-E：桌面端已切为原生 v2 插件宿主并停用 v1 工具插件，禁止任何 Bun 旁路（singleAgent、团队私有工具、
  // 插件构建器试装、调度器等）在 Bun 进程内加载 v1 `.tool.js`；Android 仍保留原路径。
  if (isNativePluginsManaged()) {
    throw Object.assign(new Error(v1RetiredHint), { status: 400 });
  }
  if (retiredBundledTools.has(name)) {
    throw Object.assign(new Error(t`工具「${name}」已下线移除`), { status: 404 });
  }
  const { path, metadata, revision } = await readTool(name, directory);
  // ACT: 工具是可信的服务端代码，不是沙箱；安装成功后由安装器清除模块缓存。
  const { default: plugin } = await import(pathToFileURL(path).href) as { default: ToolPlugin };
  if (typeof plugin?.createTools !== "function" || typeof plugin.validateConfig !== "function") {
    throw Object.assign(new Error(t`${metadata.displayName} 未导出有效的工具插件`), { status: 400 });
  }
  if (directory === toolsDirectory) {
    loadedTools.set(path, { plugin, revision });
    getToolLifecycleSignal(name);
  }
  return { plugin, metadata };
}

export function validateToolConfig(plugin: ToolPlugin, config: Record<string, unknown>) {
  try {
    return plugin.validateConfig(config);
  } catch (err) {
    throw Object.assign(err instanceof Error ? err : new Error("工具配置无效"), { status: 400 });
  }
}

export async function setToolEnabled(name: string, enabled: boolean) {
  toolNameSchema.parse(name, validationOptions());
  assertAgentCanToggleCoreTool(name, enabled);
  const toolFile = await lstat(resolve(toolsDirectory, `${name}.tool.js`)).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return null;
    throw err;
  });
  if (!toolFile?.isFile()) throw Object.assign(new Error("工具文件无效"), { status: 400 });
  const markerPath = resolve(toolsDirectory, `${name}.disabled`);
  const marker = await lstat(markerPath).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return null;
    throw err;
  });
  if (marker && !marker.isFile()) throw Object.assign(new Error("工具状态文件无效"), { status: 409 });
  if (isNativePluginsManaged() && isNativeBackgroundPlugin(name)) {
    if (enabled) {
      if (marker) await unlink(markerPath);
    } else if (!marker) {
      await writeFile(markerPath, "", { flag: "wx" });
    }
    return { name, enabled };
  }
  if (enabled) {
    const { plugin, metadata } = await loadTool(name);
    validateToolConfig(plugin, getToolConfig(metadata));
    if (marker) await unlink(markerPath);
  } else {
    await disposeTool(name);
    if (!marker) await writeFile(markerPath, "", { flag: "wx" });
  }
  return { name, enabled };
}
