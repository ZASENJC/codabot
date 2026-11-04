import { readdir, readFile } from "@coda/file";
import { resolve } from "node:path";
import { extNameSchema, nodeNameSchema, parseExtMetadata, parseNodeMetadata } from "@coda/server-kit/plugins";

// 线上 Web 只提供随发行包构建的内置节点与文件扩展：只读、不可安装、不保存插件配置。
let roots = { nodes: "", ext: "" };

export function setPluginRoots(value: { nodes: string; ext: string }) {
  roots = value;
}

async function entries(root: string, pattern: RegExp) {
  if (!root) return [];
  const files = await readdir(root, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return [];
    throw error;
  });
  return files.filter(file => file.isFile() && pattern.test(file.name)).map(file => file.name.slice(0, -7)).sort((a, b) => a.localeCompare(b));
}

export async function listNodes() {
  const names = await entries(roots.nodes, /^[a-z][a-zA-Z0-9]*\.umd\.js$/);
  return Promise.all(names.map(async name => ({
    loadError: "", ...parseNodeMetadata(await readFile(nodePath(name), "utf8"), name),
    builtin: true, enabled: true, url: `/api/nodes/files?name=${name}`, config: {}, canConfigure: false,
  })));
}

export async function listExtensions() {
  const names = await entries(roots.ext, /^ext-[a-z][a-zA-Z0-9]*\.umd\.js$/);
  return Promise.all(names.map(async name => {
    const source = await readFile(extPath(name), "utf8");
    return {
      loadError: "", ...parseExtMetadata(source, name), revision: Bun.hash(source).toString(16),
      canManage: false, canConfigure: false, config: {}, builtin: true, enabled: true, url: `/api/ext/read?name=${name}`,
    };
  }));
}

export function nodePath(name: string) {
  return resolve(roots.nodes, `${nodeNameSchema.parse(name)}.umd.js`);
}

export function extPath(name: string) {
  return resolve(roots.ext, `${extNameSchema.parse(name)}.umd.js`);
}
