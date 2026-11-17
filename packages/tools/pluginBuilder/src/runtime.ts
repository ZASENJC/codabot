import { z } from "zod";
import { createPluginManifest, parseSemver, pluginLimits, pluginNamePattern } from "@coda/contracts/pluginManifest";

export const pluginBuilderKindSchema = z.enum(["tool", "skill"]);
export const pluginBuilderSkillScopeSchema = z.enum(["global", "workspace"]);
export type PluginBuilderKind = z.infer<typeof pluginBuilderKindSchema>;
export type PluginBuilderSkillScope = z.infer<typeof pluginBuilderSkillScopeSchema>;

export const requiredToolReadmeChapters = [
  "清单与标识",
  "功能职责",
  "接口与能力",
  "配置规则",
  "运行环境与边界",
  "构建与开发",
  "仓库与许可",
] as const;

const reservedNames = new Set([
  "con", "prn", "aux", "nul", "conin$", "conout$",
  "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
  "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
  "constructor", "prototype", "__proto__",
]);

const secretFieldPattern = /(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$/i;
const folderSegmentPattern = /^[a-z][a-zA-Z0-9]{0,63}$/;
const toolFileLeafPattern = /^[a-z][a-zA-Z0-9]{0,63}\.(?:ts|js|json)$/;
const skillFileLeafPattern = /^[a-z][a-zA-Z0-9]{0,63}\.(?:md|txt|json|csv)$/;

export const pluginBuilderRequestSchema = z.strictObject({
  action: z.enum(["inspect", "build", "install"]).describe(
    "inspect: list plugins in the current workspace and tools/skills installed locally. build: generate the source directory per the Coda plugin spec, strictly validate the manifest and 7-chapter readme, and package the artifact (optionally install). install: install and enable a built workspace artifact in local Coda.",
  ),
  kind: pluginBuilderKindSchema.optional().describe(
    "Plugin type: tool = executable capability (.tool.js); skill = multi-step workflow and domain rules (SKILL.md + .skill.zip). Required for build and install.",
  ),
  name: z.string().trim().min(1).max(pluginLimits.name).regex(pluginNamePattern, "插件 name 必须使用小驼峰命名（如 weatherLookup、dailyReportFlow）").optional().describe(
    "camelCase plugin id. Required for build and install; optional for inspect to read an existing workspace plugin's source. Max 96 chars for tool, 64 for skill.",
  ),
  displayName: z.string().trim().min(1).max(pluginLimits.displayName).optional().describe(
    "Display name, 1–100 chars, e.g. '汇率换算', '周报整理工作流'. Required for build.",
  ),
  description: z.string().trim().min(1).max(pluginLimits.description).optional().describe(
    "Description. Required for build; max 4000 chars for tool, 1024 for skill (must state when to trigger and when not to).",
  ),
  version: z.string().trim().min(1).max(pluginLimits.version).optional().describe(
    "Strict SemVer 2.0.0 version (default 0.1.0); must exceed the installed version when updating, e.g. 0.1.1.",
  ),
  author: z.string().trim().max(pluginLimits.author).optional().describe("Author name, optional, max 100 chars."),
  repository: z.string().trim().max(pluginLimits.url).optional().describe("Repository URL, optional; https:// without credentials."),
  license: z.string().trim().min(1).max(pluginLimits.license).optional().describe("License identifier. Default MIT."),
  code: z.string().min(1).max(200_000).optional().describe(
    "Required for kind=tool with action=build: full TypeScript source of src/index.ts, default-exporting a ToolPlugin (validateConfig and createTools).",
  ),
  files: z.record(z.string().min(1).max(256), z.string().max(200_000)).optional().describe(
    "kind=tool only: extra module files under src/ (keys like src/parser.ts; path segments and file names must be camelCase).",
  ),
  prompt: z.string().max(20_000).optional().describe("kind=tool only: static usage-rule prompt embedded in the tool manifest."),
  configRules: z.array(z.record(z.string(), z.json())).max(100).optional().describe(
    "kind=tool only: form-create config rules as plain JSON. Sensitive fields (apiKey/token/secret/password/cookie) must set sensitive: true or props.type = 'password'.",
  ),
  readme: z.string().max(pluginLimits.readme).optional().describe(
    "kind=tool only: full readme.md with the 7 chapters 清单与标识, 功能职责, 接口与能力, 配置规则, 运行环境与边界, 构建与开发, 仓库与许可 (headings verbatim). Omit to auto-generate a compliant readme.",
  ),
  instructions: z.string().min(1).max(pluginLimits.readme).optional().describe(
    "Required for kind=skill with action=build: SKILL.md body with the workflow and domain rules, as Markdown; YAML frontmatter is generated automatically.",
  ),
  references: z.record(z.string().min(1).max(256), z.string().max(200_000)).optional().describe(
    "kind=skill only: extra reference files under references/ (keys like references/checklist.md; path segments and file names must be camelCase).",
  ),
  install: z.boolean().optional().describe(
    "For action=build: also install and enable in local Coda. Default false; set true when the owner wants it ready to use.",
  ),
  skillScope: pluginBuilderSkillScopeSchema.optional().describe(
    "Install scope for kind=skill: global (default; local global skills shared by Coda, Work and MCP) or workspace (current workspace skill/ only).",
  ),
  force: z.boolean().optional().describe(
    "Force-overwrite a same-name plugin with the same or higher version or local edits. Default false; true only when the owner explicitly asks to overwrite.",
  ),
  config: z.record(z.string(), z.json()).optional().describe(
    "kind=tool install only: initial tool config to validate and save. Never pass [REDACTED] placeholders.",
  ),
});

export type PluginBuilderRequest = z.infer<typeof pluginBuilderRequestSchema>;

function badRequest(message: string): never {
  throw Object.assign(new Error(message), { status: 400 });
}

export function containsRedactedPlaceholder(value: unknown): boolean {
  if (value === "[REDACTED]") return true;
  if (Array.isArray(value)) return value.some(containsRedactedPlaceholder);
  if (value && typeof value === "object") return Object.values(value).some(containsRedactedPlaceholder);
  return false;
}

export function validatePluginIdentifier(name: string, kind: PluginBuilderKind): string {
  const trimmed = name.trim();
  const limit = kind === "skill" ? 64 : pluginLimits.name;
  if (!trimmed || trimmed.length > limit || !pluginNamePattern.test(trimmed)) {
    badRequest(`${kind === "skill" ? "技能" : "工具"}名称必须是不超过 ${limit} 字符的小驼峰名称（如 weatherLookup）`);
  }
  if (reservedNames.has(trimmed.toLowerCase())) {
    badRequest(`插件名称不能使用系统保留字：${trimmed}`);
  }
  return trimmed;
}

export function toKebabPackageSuffix(camelName: string): string {
  return camelName.replace(/([a-z0-9])([A-Z])/g, "$1-$2").toLowerCase();
}

export function normalizePluginExtraFiles(
  rawFiles: Record<string, string> | undefined,
  rootPrefix: "src" | "references",
): Map<string, string> {
  const normalized = new Map<string, string>();
  if (!rawFiles) return normalized;
  const entries = Object.entries(rawFiles);
  const maxCount = rootPrefix === "src" ? 32 : 64;
  if (entries.length > maxCount) {
    badRequest(`${rootPrefix}/ 附加文件最多支持 ${maxCount} 个`);
  }
  const seenLower = new Set<string>();
  const leafPattern = rootPrefix === "src" ? toolFileLeafPattern : skillFileLeafPattern;
  for (const [rawKey, content] of entries) {
    const cleaned = rawKey.replaceAll("\\", "/").replace(/^(?:\.\/)+/, "").trim();
    const withPrefix = cleaned.startsWith(`${rootPrefix}/`) ? cleaned : `${rootPrefix}/${cleaned}`;
    const segments = withPrefix.split("/");
    if (segments.length < 2 || segments.length > 7 || segments[0] !== rootPrefix) {
      badRequest(`附加文件路径必须位于 ${rootPrefix}/ 内且层级不超过 6 层：${rawKey}`);
    }
    const folders = segments.slice(1, -1);
    const leaf = segments.at(-1)!;
    for (const folder of folders) {
      if (!folderSegmentPattern.test(folder) || reservedNames.has(folder.toLowerCase())) {
        badRequest(`文件夹名称必须使用小驼峰命名且不能用保留字：${rawKey}`);
      }
    }
    if (!leafPattern.test(leaf) || reservedNames.has(leaf.split(".")[0]!.toLowerCase())) {
      badRequest(
        rootPrefix === "src"
          ? `源码文件名必须使用小驼峰并以 .ts/.js/.json 结尾：${rawKey}`
          : `参考资料文件名必须使用小驼峰并以 .md/.txt/.json/.csv 结尾：${rawKey}`,
      );
    }
    if (withPrefix.toLowerCase() === "src/index.ts") {
      badRequest("主入口请通过 code 参数提供，不要在 files 中重复传入 src/index.ts");
    }
    if (leaf.toLowerCase() === "skill.md" || leaf.toLowerCase() === ".codaorder.json") {
      badRequest(`不能使用保留文件名：${rawKey}`);
    }
    const lower = withPrefix.toLowerCase();
    if (seenLower.has(lower)) {
      badRequest(`附加文件路径重复或仅大小写不同：${withPrefix}`);
    }
    seenLower.add(lower);
    normalized.set(withPrefix, content);
  }
  return normalized;
}

export function validateToolConfigRules(rules: Record<string, unknown>[]): void {
  if (containsRedactedPlaceholder(rules)) {
    badRequest("configRules 默认值不能包含 [REDACTED] 占位符");
  }
  const fields = new Set<string>();
  const visit = (items: unknown) => {
    if (!Array.isArray(items)) return;
    for (const item of items) {
      if (!item || typeof item !== "object" || Array.isArray(item)) {
        badRequest("configRules 每项必须是纯 JSON 对象");
      }
      const rule = item as Record<string, unknown>;
      if (typeof rule.type !== "string" || !rule.type.trim()) {
        badRequest("configRules 每项必须包含非空控件类型 type（如 input、inputNumber、switch、select）");
      }
      if (rule.field !== undefined) {
        if (typeof rule.field !== "string" || rule.field.length > 64 || !pluginNamePattern.test(rule.field)) {
          badRequest(`configRules 字段名 field 必须是不超过 64 字符的小驼峰名称：${String(rule.field)}`);
        }
        if (fields.has(rule.field)) {
          badRequest(`configRules 包含重复的字段名：${rule.field}`);
        }
        fields.add(rule.field);
        if (typeof rule.title !== "string" || !rule.title.trim()) {
          badRequest(`configRules 字段“${rule.field}”必须提供非空标题 title`);
        }
        if (secretFieldPattern.test(rule.field)) {
          const props = rule.props && typeof rule.props === "object" && !Array.isArray(rule.props)
            ? rule.props as Record<string, unknown>
            : undefined;
          if (rule.sensitive !== true && props?.type !== "password") {
            badRequest(
              `敏感配置字段“${rule.field}”必须标记 sensitive: true 或设置 props: { type: "password", showPassword: true }`,
            );
          }
        }
      }
      visit(rule.children);
      if (Array.isArray(rule.control)) {
        for (const branch of rule.control) {
          if (branch && typeof branch === "object") visit((branch as Record<string, unknown>).rule);
        }
      }
    }
  };
  visit(rules);
}

export function validateSevenChapterReadme(readme: string): string {
  const trimmed = readme.trim();
  if (!trimmed) badRequest("工具插件 readme.md 不能为空");
  if (trimmed.length > pluginLimits.readme) {
    badRequest(`工具插件 readme.md 不能超过 ${pluginLimits.readme} 个字符`);
  }
  const withoutCodeBlocks = trimmed.replace(/```[\s\S]*?```|~~~[\s\S]*?~~~/g, "");
  const headings = new Set<string>();
  for (const line of withoutCodeBlocks.split(/\r?\n/)) {
    const matched = /^##\s+(.+?)\s*$/.exec(line);
    if (matched?.[1]) headings.add(matched[1].trim());
  }
  const missing = requiredToolReadmeChapters.filter(chapter => !headings.has(chapter));
  if (missing.length) {
    badRequest(
      `工具插件 readme.md 缺少规范要求的标准章节：${missing.map(item => `## ${item}`).join("、")}（完整 7 章节顺序：${requiredToolReadmeChapters.join(" → ")}）`,
    );
  }
  return `${trimmed}\n`;
}

function escapeTableCell(value: string): string {
  return value.replaceAll("|", "\\|").replace(/\r?\n/g, " ").trim();
}

export function buildDefaultToolReadme(spec: {
  name: string;
  displayName: string;
  description: string;
  version: string;
  author: string;
  repository: string;
  license: string;
  configRules: Record<string, unknown>[];
  exportedTools?: { name: string; description: string }[];
}): string {
  const pkgName = `@coda/tool-${toKebabPackageSuffix(spec.name)}`;
  const toolLines = spec.exportedTools?.length
    ? [
        `\`createTools(context)\` 注册 ${spec.exportedTools.length} 个工具：`,
        "",
        ...spec.exportedTools.map(tool => `- \`${tool.name}\`：${tool.description.trim()}`),
      ]
    : [
        `\`createTools(context)\` 默认导出 \`${spec.name}\` 工具能力，输入参数通过 Zod Schema 严格校验后执行并返回结构化文本与 \`details\`。`,
      ];

  const ruleRows: string[] = [];
  const collectRules = (items: unknown) => {
    if (!Array.isArray(items)) return;
    for (const item of items) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const rule = item as Record<string, unknown>;
      if (typeof rule.field === "string" && typeof rule.type === "string") {
        const sensitive = rule.sensitive === true
          || (rule.props && typeof rule.props === "object" && (rule.props as Record<string, unknown>).type === "password");
        const defaultLabel = sensitive
          ? "`\"\"`（敏感凭据脱敏保存）"
          : `\`${escapeTableCell(JSON.stringify(rule.value ?? null))}\``;
        const info = typeof rule.info === "string" && rule.info.trim()
          ? escapeTableCell(rule.info)
          : sensitive ? "敏感配置项，对外输出自动脱敏" : "按插件配置规则校验";
        ruleRows.push(
          `| \`${escapeTableCell(rule.field)}\` | \`${escapeTableCell(rule.type)}\` | \`${escapeTableCell(String(rule.title ?? rule.field))}\` | ${defaultLabel} | ${info} |`,
        );
      }
      collectRules(rule.children);
      if (Array.isArray(rule.control)) {
        for (const branch of rule.control) {
          if (branch && typeof branch === "object") collectRules((branch as Record<string, unknown>).rule);
        }
      }
    }
  };
  collectRules(spec.configRules);

  const configSection = ruleRows.length
    ? [
        "| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |",
        "| --- | --- | --- | --- | --- |",
        ...ruleRows,
      ].join("\n")
    : "本工具无外部表单配置项（`configRules: []`）。";

  return [
    `# ${spec.displayName}（\`${pkgName}\`）`,
    "",
    "## 清单与标识",
    "",
    "| 字段 | 值 |",
    "| --- | --- |",
    "| `schemaVersion` / `apiVersion` | `1` / `1` |",
    "| `type` | `\"tool\"` |",
    `| \`name\` | \`${JSON.stringify(spec.name)}\` |`,
    `| 包名 | \`${pkgName}\` |`,
    `| \`displayName\` | \`${JSON.stringify(spec.displayName)}\` |`,
    `| \`version\` | \`${JSON.stringify(spec.version)}\`（取自 \`package.json\`） |`,
    `| \`author\` | \`${JSON.stringify(spec.author)}\` |`,
    `| \`repository\` | \`${JSON.stringify(spec.repository)}\` |`,
    `| \`license\` | \`${JSON.stringify(spec.license)}\` |`,
    "| `environments` | `[\"desktop\"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |",
    "| `components` / `configComponent` | `[]` / `false` |",
    `| 构建产物与运行目录 | \`plugins/${spec.name}/${spec.name}.tool.js\` / \`data/tools/${spec.name}.tool.js\` |`,
    "",
    "## 功能职责",
    "",
    spec.description.trim(),
    "",
    "## 接口与能力",
    "",
    ...toolLines,
    "",
    "## 配置规则",
    "",
    configSection,
    "",
    "## 运行环境与边界",
    "",
    "- 仅在桌面后端运行；由宿主统一注入工作区 `context.files`、取消信号 `signal` 与共享 `zod` 运行时。",
    "- 工作区文件统一通过 `context.files` 读写，遵守当前工作区与 Coda 专属目录边界；敏感配置项在管理接口与 MCP 输出中自动脱敏。",
    "",
    "## 构建与开发",
    "",
    `源码保存在工作区 \`plugins/${spec.name}/\`，可在对话中通过 \`pluginBuilder\` 重新构建与升级版本；若移入 Coda 仓库 \`packages/tools/${spec.name}/\`，执行：`,
    "",
    "```sh",
    `bun run --cwd packages/tools/${spec.name} typecheck`,
    `bun run --cwd packages/tools/${spec.name} build`,
    "```",
    "",
    "## 仓库与许可",
    "",
    `- \`repository\`：${spec.repository ? `\`${spec.repository}\`` : "未指定（本地构建插件）"}`,
    `- \`license\`：\`${spec.license}\``,
    "",
  ].join("\n");
}

export function buildToolProjectScaffold(spec: {
  name: string;
  displayName: string;
  description: string;
  version: string;
  author: string;
  repository: string;
  license: string;
  prompt: string;
  configRules: Record<string, unknown>[];
}): { packageJson: string; tsconfigJson: string; buildTs: string } {
  const pkgName = `@coda/tool-${toKebabPackageSuffix(spec.name)}`;
  const packageJson = `${JSON.stringify({
    name: pkgName,
    version: spec.version,
    license: spec.license,
    private: true,
    type: "module",
    scripts: {
      build: "bun build.ts",
      typecheck: "tsc",
    },
    dependencies: {
      zod: "^4.6.6",
    },
    devDependencies: {
      "@coda/tools-scaffold": "workspace:*",
    },
  }, null, 2)}\n`;

  const tsconfigJson = `${JSON.stringify({
    extends: "../../../tsconfig.base.json",
    include: ["build.ts", "src"],
  }, null, 2)}\n`;

  const toolConfigLiteral: Record<string, unknown> = {
    name: spec.name,
    displayName: spec.displayName,
    description: spec.description,
    ...(spec.prompt ? { prompt: spec.prompt } : {}),
    ...(spec.author ? { author: spec.author } : {}),
    ...(spec.repository ? { repository: spec.repository } : {}),
    ...(spec.configRules.length ? { configRules: spec.configRules } : {}),
  };

  const buildTs = [
    'import { createToolConfig } from "@coda/tools-scaffold";',
    "",
    `await createToolConfig(${JSON.stringify(toolConfigLiteral, null, 2)}, import.meta.url);`,
    "",
  ].join("\n");

  return { packageJson, tsconfigJson, buildTs };
}

export function normalizeSkillMetadataAndBody(spec: {
  name: string;
  displayName: string;
  description: string;
  version: string;
  author?: string;
  repository?: string;
  license?: string;
  instructions: string;
}): {
  version: string;
  displayName: string;
  description: string;
  author: string;
  repository: string;
  license: string;
  markdown: string;
} {
  validatePluginIdentifier(spec.name, "skill");
  const version = parseSemver(spec.version)?.version;
  if (!version) badRequest("技能 version 必须是严格 SemVer 2.0.0（例如 0.1.0）");
  const description = spec.description.trim();
  if (!description || description.length > 1024) {
    badRequest("技能 description 必须为 1 至 1024 字符");
  }
  const validated = createPluginManifest({
    type: "tool",
    displayName: spec.displayName,
    description,
    version,
    author: spec.author,
    repository: spec.repository,
    license: spec.license ?? "MIT",
  });

  const normalizedRaw = spec.instructions.replace(/\r\n/g, "\n").replace(/\r/g, "\n").replace(/^\uFEFF/, "").trim();
  let body = normalizedRaw;
  const frontmatterMatch = /^---\n([\s\S]*?)\n---(?:\n|$)/.exec(normalizedRaw);
  if (frontmatterMatch) {
    const yamlHeader = frontmatterMatch[1] ?? "";
    if (/^\s*github\s*:/m.test(yamlHeader)) {
      badRequest("技能 frontmatter 中的旧 github 字段已移除，请改用 repository（无凭据 https:// 地址）");
    }
    body = normalizedRaw.slice(frontmatterMatch[0].length).trim();
  }
  if (!body) badRequest("技能 instructions 正文不能为空");

  const metadataLines = [
    `  version: ${JSON.stringify(validated.version)}`,
    `  displayName: ${JSON.stringify(validated.displayName)}`,
    ...(validated.author ? [`  author: ${JSON.stringify(validated.author)}`] : []),
    ...(validated.repository ? [`  repository: ${JSON.stringify(validated.repository)}`] : []),
    `  license: ${JSON.stringify(validated.license || "MIT")}`,
  ];

  const markdown = [
    "---",
    `name: ${spec.name}`,
    `description: ${JSON.stringify(description)}`,
    "metadata:",
    ...metadataLines,
    "---",
    "",
    body,
    "",
  ].join("\n");

  if (markdown.length > pluginLimits.readme) {
    badRequest(`技能 SKILL.md 总长度不能超过 ${pluginLimits.readme} 个字符`);
  }

  return {
    version: validated.version,
    displayName: validated.displayName,
    description,
    author: validated.author,
    repository: validated.repository ?? "",
    license: validated.license || "MIT",
    markdown,
  };
}
