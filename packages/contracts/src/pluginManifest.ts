// 插件清单的公共规则：四类插件（工具、节点、文件扩展、团队）共用。
// 只做结构与取值校验，不读文件、不执行插件代码；浏览器与服务端都可以直接引用。
import { z } from "zod";
import { wireJsonSchema } from "./wire.ts";
import { hostCapabilitiesSchema } from "./hostApi.ts";

export type PluginType = "tool" | "node" | "ext" | "team";
export type PluginEnvironment = "desktop" | "web";
export type PluginManifestErrorKind = "corrupt" | "unsupported";

// 宿主支持的最高清单格式与接口版本；插件声明更高值时拒绝安装并在列表中显示原因。
export const pluginManifestVersion = 1;
export const pluginApiVersion = 1;
export const pluginEnvironments: readonly PluginEnvironment[] = ["desktop", "web"];
export const pluginLimits = {
  name: 96,
  displayName: 100,
  description: 4000,
  version: 100,
  author: 100,
  license: 64,
  url: 2048,
  readme: 200_000,
  icon: 64 * 1024,
  extensions: 64,
} as const;

// 文件头标记：工具、节点、扩展产物首行为 `/*! <标记>:<JSON> */`；团队清单是 team.json。
export const pluginHeaderMarkers = { tool: "codaTool", node: "codaNode", ext: "codaExt" } as const;
export const pluginNamePattern = /^[a-z][a-zA-Z0-9]*$/;
export const extIdPattern = /^ext-[a-z][a-zA-Z0-9]*$/;

// 公共字段之外的键（含工具与团队的 name）由各类型自己的 schema 校验。
export const pluginCommonKeys = [
  "schemaVersion", "type", "apiVersion", "displayName", "description", "version",
  "author", "repository", "license", "readme", "environments",
] as const;

export class PluginManifestError extends Error {
  readonly status = 400;
  readonly kind: PluginManifestErrorKind;
  constructor(kind: PluginManifestErrorKind, message: string) {
    super(message);
    this.kind = kind;
  }
}

export type PluginManifest = {
  schemaVersion: number;
  apiVersion: number;
  type: PluginType;
  displayName: string;
  description: string;
  version: string;
  author: string;
  repository: string;
  license: string;
  readme: string;
  environments: PluginEnvironment[];
};

export type PluginManifestInput = {
  type: PluginType;
  displayName: string;
  description?: string;
  version: string;
  author?: string;
  repository?: string;
  license?: string;
  readme?: string;
  environments?: PluginEnvironment[];
};

const semverPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;

// 严格 SemVer 2.0.0：构建、安装覆盖与内置同步共用这一条规则。
export function parseSemver(value: unknown) {
  if (typeof value !== "string" || value.length > pluginLimits.version) return;
  const match = semverPattern.exec(value);
  if (!match || !match.slice(1, 4).every(part => Number.isSafeInteger(Number(part)))) return;
  const prerelease = match[4]?.split(".") ?? [];
  if (prerelease.some(part => /^\d+$/.test(part) && !Number.isSafeInteger(Number(part)))) return;
  return { version: match[0], core: match.slice(1, 4).map(Number), prerelease };
}

export function compareSemver(left: string, right: string) {
  const [a, b] = [parseSemver(left), parseSemver(right)];
  if (!a || !b) throw new Error("版本号必须是严格 SemVer");
  for (let index = 0; index < 3; index++) if (a.core[index] !== b.core[index]) return Math.sign(a.core[index]! - b.core[index]!);
  if (!a.prerelease.length || !b.prerelease.length) return Math.sign(b.prerelease.length - a.prerelease.length);
  for (let index = 0; index < Math.max(a.prerelease.length, b.prerelease.length); index++) {
    const [x, y] = [a.prerelease[index], b.prerelease[index]];
    if (x === undefined || y === undefined) return x === undefined ? -1 : 1;
    if (x === y) continue;
    const [xNumber, yNumber] = [/^\d+$/.test(x), /^\d+$/.test(y)];
    if (xNumber && yNumber) return Math.sign(Number(x) - Number(y));
    if (xNumber !== yNumber) return xNumber ? -1 : 1;
    return x < y ? -1 : 1;
  }
  return 0;
}

function corrupt(message: string): never {
  throw new PluginManifestError("corrupt", message);
}

function text(value: unknown, field: string, limit: number, required = false) {
  if (value === undefined && !required) return "";
  if (typeof value !== "string" || value.length > limit || (required && !value.trim())) {
    corrupt(`插件清单的 ${field} ${required ? "不能为空，且" : ""}必须是不超过 ${limit} 个字符的字符串`);
  }
  return value.trim();
}

function httpsUrl(value: unknown, field: string) {
  const url = text(value, field, pluginLimits.url);
  if (!url) return "";
  if (!URL.canParse(url)) corrupt(`插件清单的 ${field} 不是有效地址`);
  const parsed = new URL(url);
  if (parsed.protocol !== "https:" || parsed.username || parsed.password) corrupt(`插件清单的 ${field} 必须是不含账号密码的 HTTPS 地址`);
  return parsed.href;
}

function integer(value: unknown, field: string) {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 1) corrupt(`插件清单的 ${field} 必须是正整数`);
  return value;
}

function environments(value: unknown, type: PluginType): PluginEnvironment[] {
  // 只有节点和文件扩展有线上 Web 消费者；工具与团队只在桌面后端运行。
  if (type === "tool" || type === "team") {
    if (value !== undefined) corrupt("工具与团队不声明 environments，只在桌面后端运行");
    return ["desktop"];
  }
  if (value === undefined) return ["desktop"];
  if (!Array.isArray(value) || !value.length || value.some(item => !pluginEnvironments.includes(item as PluginEnvironment))
    || new Set(value).size !== value.length) corrupt("插件清单的 environments 只能包含不重复的 desktop、web");
  return value as PluginEnvironment[];
}

// 只读取产物首行的 JSON 元数据，不扫描整份脚本；缺失或损坏都视为无效插件。
export function readPluginHeader(source: string, type: Exclude<PluginType, "team">) {
  const marker = pluginHeaderMarkers[type];
  const prefix = `/*! ${marker}:`;
  const end = source.indexOf("\n");
  const firstLine = source.slice(0, end < 0 ? source.length : end).replace(/\r$/, "");
  if (!firstLine.startsWith(prefix) || !firstLine.endsWith(" */")) corrupt("插件缺少有效的文件头元数据，请使用脚手架重新构建");
  let value: unknown;
  try { value = JSON.parse(firstLine.slice(prefix.length, -3)); } catch { corrupt("插件文件头元数据不是有效 JSON"); }
  if (!value || typeof value !== "object" || Array.isArray(value)) corrupt("插件文件头元数据必须是对象");
  return value as Record<string, unknown>;
}

// 公共字段严格校验；不接受旧格式。
export function parsePluginManifest(value: Record<string, unknown>, type: PluginType): PluginManifest {
  const schemaVersion = integer(value.schemaVersion, "schemaVersion");
  if (schemaVersion > pluginManifestVersion) {
    throw new PluginManifestError("unsupported", `插件清单格式版本 ${schemaVersion} 高于当前支持的 ${pluginManifestVersion}，请先更新 Coda Bot`);
  }
  const apiVersion = integer(value.apiVersion, "apiVersion");
  if (apiVersion > pluginApiVersion) {
    throw new PluginManifestError("unsupported", `插件需要宿主接口版本 ${apiVersion}，当前只支持 ${pluginApiVersion}，请先更新 Coda Bot`);
  }
  if (value.type !== type) corrupt(`插件清单的 type 必须为 ${type}，与文件类型一致`);
  const version = parseSemver(value.version)?.version;
  if (!version) corrupt("插件清单的 version 必须是严格 SemVer，例如 1.2.0");
  return {
    schemaVersion,
    apiVersion,
    type,
    displayName: text(value.displayName, "displayName", pluginLimits.displayName, true),
    description: text(value.description, "description", pluginLimits.description),
    version,
    author: text(value.author, "author", pluginLimits.author),
    repository: httpsUrl(value.repository, "repository"),
    license: text(value.license, "license", pluginLimits.license),
    readme: text(value.readme, "readme", pluginLimits.readme),
    environments: environments(value.environments, type),
  };
}

// 脚手架生成新格式清单：字段顺序固定，先过一遍与安装器相同的校验。
export function createPluginManifest(input: PluginManifestInput) {
  const manifest = {
    schemaVersion: pluginManifestVersion,
    type: input.type,
    apiVersion: pluginApiVersion,
    displayName: input.displayName.trim(),
    ...(input.description?.trim() ? { description: input.description.trim() } : {}),
    version: input.version.trim(),
    author: input.author?.trim() ?? "",
    ...(input.repository?.trim() ? { repository: input.repository.trim() } : {}),
    ...(input.license?.trim() ? { license: input.license.trim() } : {}),
    readme: input.readme ?? "",
    ...(input.environments ? { environments: input.environments } : {}),
  };
  parsePluginManifest(manifest, input.type);
  return manifest;
}

export function pluginHeader(type: Exclude<PluginType, "team">, metadata: object) {
  return `/*! ${pluginHeaderMarkers[type]}:${JSON.stringify(metadata).replaceAll("/", "\\u002f")} */`;
}

// 取出类型专属字段，交给各类型自己的 schema 校验。
export function pluginSpecificFields(value: Record<string, unknown>) {
  return Object.fromEntries(Object.entries(value).filter(([key]) => !(pluginCommonKeys as readonly string[]).includes(key)));
}

// Opt-in contract only. Old installers must still reject v2 before importing any code.
const httpsRepository = z.string().max(pluginLimits.url).regex(/^https:\/\/[^/@\s]+(?:\/[^\s]*)?$/).refine(value => {
  if (!URL.canParse(value)) return false;
  const url = new URL(value);
  return url.protocol === "https:" && !url.username && !url.password;
});
export const pluginManifestV2Schema = z.strictObject({
  schemaVersion: z.literal(2), apiVersion: z.literal(2), type: z.enum(["tool", "module"]),
  name: z.string().max(pluginLimits.name).regex(pluginNamePattern),
  displayName: z.string().trim().min(1).max(pluginLimits.displayName),
  description: z.string().trim().min(1).max(pluginLimits.description),
  version: z.string().max(pluginLimits.version).regex(semverPattern).refine(value => !!parseSemver(value)),
  author: z.string().max(pluginLimits.author).optional(), repository: httpsRepository.optional(),
  license: z.string().max(pluginLimits.license).optional(), readme: z.string().max(pluginLimits.readme).optional(),
  backend: z.literal("esm"), capabilities: hostCapabilitiesSchema,
  prompt: z.string().max(20000).optional(), components: z.array(z.string().max(96).regex(pluginNamePattern)).max(100).optional(),
  configComponent: z.boolean().optional(), configRules: z.array(z.record(z.string(), wireJsonSchema)).max(100).optional(),
}).meta({ id: "PluginManifestV2" });
export type PluginManifestV2 = z.infer<typeof pluginManifestV2Schema>;

/** For inventory and the future v2 loader. Never use a successful parse as permission to execute. */
export function parseVersionedPluginManifest(value: Record<string, unknown>, type: PluginType | "module") {
  if (value.schemaVersion === 2) {
    const result = pluginManifestV2Schema.safeParse(value);
    if (!result.success || result.data.type !== type) corrupt("v2 插件清单无效或类型不符");
    return result.data;
  }
  if (type === "module") corrupt("独立模块需要 v2 插件清单");
  return parsePluginManifest(value, type);
}
