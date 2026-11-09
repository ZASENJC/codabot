import { readdir, readFile } from "@coda/file";
import { resolve } from "node:path";
import { extNameSchema, nodeNameSchema, parseExtMetadata, parseNodeMetadata, supportsEnvironment } from "@coda/server-kit/plugins";

// 线上 Web 只提供随发行包构建、声明支持 web 的内置节点与文件扩展：只读、不可安装、不保存插件配置。
// 发行包内容在进程生命周期内不变，首次列出后缓存元数据，文件读取直接查表。
let roots = { nodes: "", ext: "" };
let nodesCache: Promise<Awaited<ReturnType<typeof readNodes>>> | undefined;
let extensionsCache: Promise<Awaited<ReturnType<typeof readExtensions>>> | undefined;

export function setPluginRoots(value: { nodes: string; ext: string }) {
  roots = value;
  nodesCache = extensionsCache = undefined;
}

async function entries(root: string, pattern: RegExp) {
  if (!root) return [];
  const files = await readdir(root, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return [];
    throw error;
  });
  return files.filter(file => file.isFile() && pattern.test(file.name)).map(file => file.name.slice(0, -7)).sort((a, b) => a.localeCompare(b));
}

async function readNodes() {
  const names = await entries(roots.nodes, /^[a-z][a-zA-Z0-9]*\.umd\.js$/);
  const nodes = await Promise.all(names.map(async name => ({
    loadError: "", ...parseNodeMetadata(await readFile(resolve(roots.nodes, `${name}.umd.js`), "utf8"), name),
    builtin: true, enabled: true, url: `/api/nodes/files?name=${name}`, config: {}, canConfigure: false,
  })));
  return nodes.filter(node => supportsEnvironment(node, "web"));
}

async function readExtensions() {
  const names = await entries(roots.ext, /^ext-[a-z][a-zA-Z0-9]*\.umd\.js$/);
  const extensions = await Promise.all(names.map(async name => {
    const source = await readFile(resolve(roots.ext, `${name}.umd.js`), "utf8");
    return {
      loadError: "", ...parseExtMetadata(source, name), revision: Bun.hash(source).toString(16),
      canManage: false, canConfigure: false, config: {}, builtin: true, enabled: true, url: `/api/ext/read?name=${name}`,
    };
  }));
  return extensions.filter(extension => supportsEnvironment(extension, "web"));
}

export function listNodes() {
  return nodesCache ??= readNodes().catch(error => { nodesCache = undefined; throw error; });
}

export function listExtensions() {
  return extensionsCache ??= readExtensions().catch(error => { extensionsCache = undefined; throw error; });
}

function notFound(): never {
  throw Object.assign(new Error("插件不存在"), { status: 404 });
}

export async function nodePath(name: string) {
  nodeNameSchema.parse(name);
  if (!(await listNodes()).some(node => node.name === name)) notFound();
  return resolve(roots.nodes, `${name}.umd.js`);
}

export async function extPath(name: string) {
  extNameSchema.parse(name);
  if (!(await listExtensions()).some(extension => extension.name === name)) notFound();
  return resolve(roots.ext, `${name}.umd.js`);
}
