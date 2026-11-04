import { z } from "zod";

// 节点与文件扩展插件的文件头元数据：只解析首行注释，不执行插件脚本。桌面后端与线上 Web 后端共用。
export const nodeNameSchema = z.string().max(96).regex(/^[a-z][a-zA-Z0-9]*$/);
export const extNameSchema = z.string().max(96).regex(/^ext-[a-z][a-zA-Z0-9]*$/);
export const configRulesSchema = z.array(z.record(z.string(), z.json())).max(100);

const extMetadataSchema = z.object({
  id: extNameSchema,
  displayName: z.string().trim().min(1),
  extensions: z.array(z.string().regex(/^[a-z0-9]+$/)),
  resourceKind: z.enum(["file", "canvasNode"]),
  text: z.boolean().optional(),
  version: z.string().trim().min(1),
  readme: z.string().default(""),
  author: z.string().default(""),
  github: z.string().default(""),
  icon: z.string().refine(icon => !icon || /^data:image\/(?:svg\+xml|png|jpeg|webp|gif|avif)(?:;[^,]*)?,/i.test(icon)
    || (URL.canParse(icon) && ["http:", "https:"].includes(new URL(icon).protocol))).optional(),
  configRules: configRulesSchema.default([]),
});

export function parseNodeMetadata(source: string, name: string) {
  nodeNameSchema.parse(name);
  let metadata: Record<string, unknown> = {};
  try {
    const header = source.match(/^\/\*! codaNode:([^\r\n]*) \*\/(?:\r?\n|$)/)?.[1];
    const parsed = header ? JSON.parse(header) : null;
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) metadata = parsed;
  } catch {
    // 旧节点或损坏的元数据继续使用文件名，不执行节点脚本。
  }
  let github = "";
  if (typeof metadata.github === "string" && URL.canParse(metadata.github)) {
    const url = new URL(metadata.github);
    if (url.origin === "https://github.com" && !url.username && !url.password) github = url.href;
  }
  const rules = configRulesSchema.safeParse(metadata.configRules ?? []);
  if (!rules.success) throw Object.assign(new Error("节点配置表单规则无效，请重新构建节点"), { status: 400 });
  return {
    name,
    displayName: typeof metadata.displayName === "string" && metadata.displayName.trim() ? metadata.displayName : name,
    version: typeof metadata.version === "string" ? metadata.version.trim() : "",
    author: typeof metadata.author === "string" ? metadata.author : "",
    readme: typeof metadata.readme === "string" ? metadata.readme : "",
    github,
    configRules: rules.data,
  };
}

export function parseExtMetadata(source: string, name: string) {
  extNameSchema.parse(name);
  try {
    const header = source.match(/^\/\*! codaExt:([^\r\n]*) \*\/(?:\r?\n|$)/)?.[1];
    const metadata = extMetadataSchema.parse(JSON.parse(header ?? ""));
    if (metadata.id !== name || (metadata.resourceKind === "file" && !metadata.extensions.length)
      || new Set(metadata.extensions).size !== metadata.extensions.length) throw new Error("metadata");
    if (metadata.github) {
      const url = new URL(metadata.github);
      if (url.origin !== "https://github.com" || url.username || url.password) throw new Error("github");
    }
    return { name, ...metadata };
  } catch {
    throw Object.assign(new Error("文件扩展元数据无效，请使用扩展脚手架重新构建，且文件名必须与扩展 ID 一致"), { status: 400 });
  }
}
