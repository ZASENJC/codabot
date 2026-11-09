import { z } from "zod";
import {
  PluginManifestError, extIdPattern, parsePluginManifest, pluginLimits, pluginNamePattern, pluginSpecificFields, readPluginHeader,
} from "@coda/contracts/pluginManifest";

// 节点与文件扩展插件的文件头元数据：只解析首行注释，不执行插件脚本。桌面后端与线上 Web 后端共用。
export const nodeNameSchema = z.string().max(pluginLimits.name).regex(pluginNamePattern);
export const extNameSchema = z.string().max(pluginLimits.name).regex(extIdPattern);
export const configRulesSchema = z.array(z.record(z.string(), z.json())).max(100);

const iconSchema = z.string().max(pluginLimits.icon).refine(icon => !icon || /^data:image\/(?:svg\+xml|png|jpeg|webp|gif|avif)(?:;[^,]*)?,/i.test(icon)
  || (URL.canParse(icon) && ["http:", "https:"].includes(new URL(icon).protocol)));

// 扩展身份仍是 ext-<名称>：文件名、全局导出、配置键、标记文件与文件关联都依赖它，改名会让用户数据失联。
const extSpecificSchema = z.strictObject({
  id: extNameSchema,
  extensions: z.array(z.string().max(32).regex(/^[a-z0-9]+$/)).max(pluginLimits.extensions)
    .refine(items => new Set(items).size === items.length, "文件后缀不能重复"),
  resourceKind: z.enum(["file", "canvasNode"]),
  text: z.boolean().optional(),
  icon: iconSchema.optional(),
  configRules: configRulesSchema.default([]),
});

const nodeSpecificSchema = z.strictObject({ configRules: configRulesSchema.default([]) });

// 节点必须带脚手架生成的新格式头部。
export function parseNodeMetadata(source: string, name: string) {
  nodeNameSchema.parse(name);
  const header = readPluginHeader(source, "node");
  const common = parsePluginManifest(header, "node");
  if (!common.displayName) throw Object.assign(new Error("节点清单缺少 displayName"), { status: 400 });
  const specific = nodeSpecificSchema.safeParse(pluginSpecificFields(header));
  if (!specific.success) throw Object.assign(new Error("节点元数据或配置表单规则无效，请使用节点脚手架重新构建"), { status: 400 });
  return { name, ...common, configRules: specific.data.configRules };
}

export function parseExtMetadata(source: string, name: string) {
  extNameSchema.parse(name);
  try {
    const header = readPluginHeader(source, "ext");
    const common = parsePluginManifest(header, "ext");
    if (!common.displayName) throw new Error("metadata");
    const specific = extSpecificSchema.parse(pluginSpecificFields(header));
    if (specific.id !== name || (specific.resourceKind === "file" && !specific.extensions.length)) throw new Error("metadata");
    return { name, ...common, ...specific };
  } catch (error) {
    if (error instanceof PluginManifestError && error.kind === "unsupported") throw error;
    throw Object.assign(new Error("文件扩展元数据无效，请使用扩展脚手架重新构建，且文件名必须与扩展 ID 一致"), { status: 400 });
  }
}

// 线上 Web 只列出声明支持 web 的插件。
export function supportsEnvironment(metadata: { environments: readonly string[] }, environment: "desktop" | "web") {
  return metadata.environments.includes(environment);
}
