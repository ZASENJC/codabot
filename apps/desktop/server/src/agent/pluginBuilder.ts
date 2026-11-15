import { createRequire } from "node:module";
import { dirname, join, relative, resolve } from "node:path";
import { lstat, mkdir, mkdtemp, readFile, readdir, realpath, rm, rmdir, unlink, writeFile } from "@coda/file";
import { zipSync } from "fflate";
import {
  createEditToolDefinition,
  createLsToolDefinition,
  createReadToolDefinition,
  createWriteToolDefinition,
  defineTool,
  detectSupportedImageMimeTypeFromFile,
  loadSkillsFromDir,
  parseFrontmatter,
} from "@earendil-works/pi-coding-agent";
import { botTools, builtinToolPlugins, harnessTools, hostTools } from "@coda/bot";
import { createPluginManifest, parsePluginManifest, parseSemver, pluginHeader } from "@coda/contracts/pluginManifest";
import { toolSpecificSchema, type SkillContext, type ToolContext, type ToolFiles, type ToolMetadata } from "@coda/tools-scaffold/runtime";
import {
  buildDefaultToolReadme,
  buildToolProjectScaffold,
  containsRedactedPlaceholder,
  normalizePluginExtraFiles,
  normalizeSkillMetadataAndBody,
  pluginBuilderRequestSchema,
  validatePluginIdentifier,
  validateSevenChapterReadme,
  validateToolConfigRules,
  type PluginBuilderKind,
  type PluginBuilderSkillScope,
} from "@coda/tool-plugin-builder/runtime";
import conf from "@/utils/conf";
import { callControl, listConnections } from "@/utils/mcp/control";
import { redactSecrets } from "@/utils/mcp/operations";
import { installSkill, installTool, requireNewerVersion, skillZip } from "@/utils/plugins/install";
import {
  getToolConfig,
  listTools,
  loadTool,
  optionalBundledTools,
  parseTool,
  readTool,
  retiredBundledTools,
  setToolEnabled,
  toolDataDirectory,
  toolsDirectory,
  validateToolConfig,
} from "@/utils/plugins/tools";
import { directory as globalSkillsDirectory, isEnabled as isSkillEnabled, setEnabled as setSkillEnabled } from "@/utils/skills/files";
import { isWithin, lockWorkspaceFiles, resolveWorkspacePath, writeWorkspaceFile } from "@/utils/workspace/files";

const maxArtifactBytes = 20 * 1024 * 1024;
const require = createRequire(import.meta.url);

const builtinSkillNames = new Set(["canvas", "episodeWorkflow", "workflow"]);

const allowedNodeBuiltins = new Set([
  "node:assert",
  "node:assert/strict",
  "node:async_hooks",
  "node:buffer",
  "node:crypto",
  "node:diagnostics_channel",
  "node:dns",
  "node:dns/promises",
  "node:events",
  "node:http",
  "node:http2",
  "node:https",
  "node:net",
  "node:os",
  "node:path",
  "node:path/posix",
  "node:path/win32",
  "node:perf_hooks",
  "node:punycode",
  "node:querystring",
  "node:stream",
  "node:stream/consumers",
  "node:stream/promises",
  "node:stream/web",
  "node:string_decoder",
  "node:timers",
  "node:timers/promises",
  "node:tls",
  "node:url",
  "node:util",
  "node:util/types",
  "node:zlib",
]);

const regexStarterKeywords = new Set([
  "return", "throw", "case", "delete", "void", "typeof", "instanceof", "in", "of", "new", "yield", "await", "else", "do",
]);
const regexStarterPunct = new Set([
  "(", ",", "=", ":", "[", "!", "&", "|", "?", "{", "}", ";", "~", "^", "%", "+", "-", "*", "<", ">",
]);

function reservedHostToolNames(): Set<string> {
  return new Set<string>([
    ...Object.values(builtinToolPlugins).flat(),
    "pluginBuilder",
    ...Object.values(harnessTools),
    ...Object.values(botTools),
    ...Object.values(hostTools),
    "workspaceFiles",
    "getDocument",
    "openDocument",
    "writeDocument",
    "switchPanel",
    "runTeam",
    "subAgent",
    "report",
    "memory",
    "loadTools",
    "getMediaStatus",
    "teamResources",
    "codaNotice",
  ]);
}

function badRequest(message: string, status = 400): never {
  throw Object.assign(new Error(message), { status });
}

// 剥离 JS 注释、字符串与正则字面量正文（保留模板字符串 `${...}` 内的真实表达式），供禁用原语与动态加载静态检查。
function stripJsCommentsAndLiterals(input: string): { codeOnly: string; withoutCommentsOnly: string } {
  let code = "";
  let noComments = "";
  let i = 0;
  const n = input.length;
  let lastWord = "";
  let lastSigChar = "";
  const canStartRegex = () =>
    !lastSigChar || regexStarterPunct.has(lastSigChar) || (/[a-zA-Z_$]/.test(lastSigChar) && regexStarterKeywords.has(lastWord));

  const templateBraceStack: number[] = [];
  let braceDepth = 0;

  const readTemplateTail = () => {
    code += "`";
    noComments += "`";
    while (i < n) {
      const ch = input[i]!;
      if (ch === "\\") {
        noComments += input.slice(i, i + 2);
        code += "  ";
        i += 2;
        continue;
      }
      if (ch === "$" && input[i + 1] === "{") {
        noComments += "${";
        code += "${";
        i += 2;
        templateBraceStack.push(braceDepth);
        braceDepth++;
        lastSigChar = "{";
        lastWord = "";
        return;
      }
      if (ch === "`") {
        noComments += "`";
        code += "`";
        i++;
        lastSigChar = "`";
        lastWord = "";
        return;
      }
      noComments += ch;
      code += ch === "\n" ? "\n" : " ";
      i++;
    }
  };

  while (i < n) {
    const ch = input[i]!;
    const next = input[i + 1];
    if (ch === "/" && next === "/") {
      while (i < n && input[i] !== "\n") {
        code += " ";
        noComments += " ";
        i++;
      }
      continue;
    }
    if (ch === "/" && next === "*") {
      code += "  ";
      noComments += "  ";
      i += 2;
      while (i < n && !(input[i] === "*" && input[i + 1] === "/")) {
        const c = input[i] === "\n" ? "\n" : " ";
        code += c;
        noComments += c;
        i++;
      }
      if (i < n) {
        code += "  ";
        noComments += "  ";
        i += 2;
      }
      continue;
    }
    if (ch === "\"" || ch === "'") {
      const quote = ch;
      code += quote;
      noComments += quote;
      i++;
      while (i < n) {
        const c = input[i]!;
        if (c === "\\") {
          noComments += input.slice(i, i + 2);
          code += "  ";
          i += 2;
          continue;
        }
        noComments += c;
        if (c === quote) {
          code += quote;
          i++;
          break;
        }
        code += c === "\n" ? "\n" : " ";
        i++;
      }
      lastSigChar = quote;
      lastWord = "";
      continue;
    }
    if (ch === "`") {
      i++;
      readTemplateTail();
      continue;
    }
    if (ch === "}" && templateBraceStack.length && braceDepth - 1 === templateBraceStack.at(-1)) {
      templateBraceStack.pop();
      braceDepth--;
      i++;
      readTemplateTail();
      continue;
    }
    if (ch === "/" && canStartRegex()) {
      code += "/";
      noComments += "/";
      i++;
      let inClass = false;
      while (i < n) {
        const c = input[i]!;
        if (c === "\\") {
          noComments += input.slice(i, i + 2);
          code += "  ";
          i += 2;
          continue;
        }
        noComments += c;
        if (c === "[") inClass = true;
        else if (c === "]") inClass = false;
        else if (c === "/" && !inClass) {
          code += "/";
          i++;
          break;
        }
        code += " ";
        i++;
      }
      while (i < n && /[a-z]/i.test(input[i]!)) {
        noComments += input[i];
        code += input[i];
        i++;
      }
      lastSigChar = "/";
      lastWord = "";
      continue;
    }
    if (/[a-zA-Z0-9_$]/.test(ch)) {
      let word = "";
      while (i < n && /[a-zA-Z0-9_$]/.test(input[i]!)) {
        word += input[i]!;
        i++;
      }
      code += word;
      noComments += word;
      lastWord = word;
      lastSigChar = word.at(-1)!;
      continue;
    }
    if (ch === "{") braceDepth++;
    else if (ch === "}" && braceDepth > 0) braceDepth--;
    code += ch;
    noComments += ch;
    if (!/\s/.test(ch)) {
      lastSigChar = ch;
      lastWord = "";
    }
    i++;
  }
  return { codeOnly: code, withoutCommentsOnly: noComments };
}

function assertNoForbiddenJsPrimitives(jsSource: string, rawSourceForMacroCheck: string, label: string): void {
  const { withoutCommentsOnly: rawNoComments } = stripJsCommentsAndLiterals(rawSourceForMacroCheck);
  if (/\b(?:with|assert)\s*\{[^}]*\btype\s*:\s*["'`]macro["'`]/.test(rawNoComments)) {
    badRequest(`${label}：禁止使用 Bun 编译期 macro 导入属性`);
  }
  const { codeOnly } = stripJsCommentsAndLiterals(jsSource);
  if (/(?<![.\w$])import\s*\(/.test(codeOnly)) {
    badRequest(`${label}：工具插件不支持动态 import()，请使用文件顶部的静态 import 语句`);
  }
  if (/(?<![.\w$])require\s*\(/.test(codeOnly) || /\bimport\s*\.\s*meta\s*\.\s*require\b/.test(codeOnly)) {
    badRequest(`${label}：工具插件不支持 require()，请使用静态 ESM import`);
  }
  if (/(?<![.\w$])Bun\s*(?:\.\s*(?:file|write|spawn|spawnSync|serve|listen|connect|udpSocket|dlopen|mmap|\$)|\[)/.test(codeOnly)) {
    badRequest(`${label}：工具插件禁止直接访问 Bun 文件或子进程原语（文件读写请用 context.files，音视频处理请用 context.ffmpeg）`);
  }
  if (/(?<![.\w$])process\s*(?:\.\s*(?:getBuiltinModule|binding|_linkedBinding|dlopen|kill|chdir)|\[)/.test(codeOnly)) {
    badRequest(`${label}：工具插件禁止调用底层 process 模块加载或进程控制接口`);
  }
  if (/(?<![.\w$])(?:eval|Function)\s*\(/.test(codeOnly)) {
    badRequest(`${label}：工具插件禁止使用 eval 或 Function 动态执行代码`);
  }
}

async function readBundledToolNames(): Promise<Set<string>> {
  const names = new Set<string>([
    ...Object.keys(builtinToolPlugins),
    "pluginBuilder",
    ...optionalBundledTools,
    ...retiredBundledTools,
  ]);
  const bundledPath = resolve(toolsDirectory, "bundled.json");
  const raw = await readFile(bundledPath, "utf8").catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return "";
    throw err;
  });
  if (raw) {
    try {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        for (const key of Object.keys(parsed)) names.add(key);
      }
    } catch { /* bundled.json 损坏不阻塞读取。 */ }
  }
  return names;
}

async function assertCustomPluginName(name: string, kind: PluginBuilderKind): Promise<void> {
  validatePluginIdentifier(name, kind);
  if (kind === "tool") {
    const builtins = await readBundledToolNames();
    if (builtins.has(name)) {
      badRequest(`“${name}”是系统内置工具插件名称，请换用其他小驼峰名称（例如 custom${name[0]!.toUpperCase()}${name.slice(1)}）`);
    }
    return;
  }
  if (builtinSkillNames.has(name)) {
    badRequest(`“${name}”是系统内置技能名称，请换用其他小驼峰名称`);
  }
}

async function notifyUiRefresh(type: "tool" | "skill", name: string, signal?: AbortSignal): Promise<string[]> {
  const refreshErrors: string[] = [];
  for (const connection of listConnections()) {
    try {
      await callControl(connection.id, "refreshResources", { type, name }, signal ?? new AbortController().signal);
    } catch (error) {
      refreshErrors.push(error instanceof Error ? error.message : String(error));
    }
  }
  return refreshErrors;
}

function formatBuildLogs(logs: readonly { message?: string; position?: { file?: string; line?: number; column?: number } | null }[], stagingRoot: string): string {
  if (!logs.length) return "未知编译错误";
  const rootPrefix = stagingRoot.replaceAll("\\", "/");
  return logs.map(log => {
    const file = log.position?.file ? log.position.file.replaceAll("\\", "/").replace(rootPrefix, "").replace(/^\/+/, "") : "";
    const loc = file ? `${file}${log.position?.line ? `:${log.position.line}:${log.position.column ?? 0}` : ""}: ` : "";
    return `${loc}${log.message ?? "编译失败"}`;
  }).join("\n");
}

function assertAllowedSourceSpecifier(specifier: string, currentFilePath: string, stagingSrc: string): void {
  if (specifier === "zod" || specifier === "coda:tool-zod") return;
  if (specifier.startsWith(".")) {
    const resolved = resolve(dirname(currentFilePath), specifier);
    if (!isWithin(stagingSrc, resolved)) {
      badRequest(`相对路径导入不能越出 src/ 目录：${specifier}`);
    }
    return;
  }
  if (specifier === "fs" || specifier === "fs/promises" || specifier === "node:fs" || specifier === "node:fs/promises") {
    badRequest("工具插件请使用 context.files 读写工作区文件，不能直接导入 fs / node:fs");
  }
  if (
    specifier === "child_process"
    || specifier === "node:child_process"
    || specifier === "node:worker_threads"
    || specifier === "node:vm"
    || specifier === "node:module"
    || specifier === "bun"
    || specifier.startsWith("bun:")
  ) {
    badRequest(`工具插件不支持导入 ${specifier}（音视频处理请使用 context.ffmpeg，音频转写请使用 context.asr）`);
  }
  if (specifier.startsWith("node:")) {
    if (!allowedNodeBuiltins.has(specifier)) {
      badRequest(`不支持的 Node 内置模块：${specifier}`);
    }
    return;
  }
  badRequest(
    `工具插件仅支持导入 zod、带 node: 前缀的内置模块与 src/ 内相对模块（宿主能力由 context 提供，网络请求使用全局 fetch），不支持导入：${specifier}`,
  );
}

function scanAndValidateTsSource(source: string, filePath: string, stagingSrc: string, displayRelPath: string): void {
  const transpiler = new Bun.Transpiler({ loader: "ts" });
  let imports: { path: string; kind: string }[];
  let transformedJs: string;
  try {
    imports = transpiler.scanImports(source);
    transformedJs = transpiler.transformSync(source);
  } catch (error) {
    badRequest(`${displayRelPath} 语法无效：${error instanceof Error ? error.message : String(error)}`);
  }
  for (const item of imports) {
    if (item.kind !== "import-statement") {
      badRequest(`${displayRelPath}：仅支持静态 ESM import 语句，不支持 ${item.kind}（${item.path}）`);
    }
    assertAllowedSourceSpecifier(item.path, filePath, stagingSrc);
  }
  assertNoForbiddenJsPrimitives(transformedJs, source, displayRelPath);
}

function isAllowedCompiledImport(specifier: string): boolean {
  return specifier === "coda:tool-zod"
    || allowedNodeBuiltins.has(specifier)
    || (!specifier.startsWith("node:") && allowedNodeBuiltins.has(`node:${specifier}`));
}

function validateCompiledToolScript(scriptBody: string, label: string): void {
  const transpiler = new Bun.Transpiler({ loader: "js" });
  let scanned: { exports: string[]; imports: { path: string; kind: string }[] };
  try {
    scanned = transpiler.scan(scriptBody);
  } catch (error) {
    badRequest(`${label} 脚本语法无效：${error instanceof Error ? error.message : String(error)}`);
  }
  if (!scanned.exports.includes("default")) {
    badRequest("工具插件必须默认导出（export default）包含 validateConfig 与 createTools 的 ToolPlugin 对象");
  }
  for (const item of scanned.imports) {
    if (item.kind !== "import-statement" || !isAllowedCompiledImport(item.path)) {
      badRequest(`${label} 包含未受允许的模块导入：${item.path}（${item.kind}）`);
    }
  }
  assertNoForbiddenJsPrimitives(scriptBody, scriptBody, label);
}

function extractToolScriptBody(bundledSource: string): string {
  const firstNewline = bundledSource.indexOf("\n");
  if (firstNewline < 0) badRequest("工具文件缺少脚本主体");
  const rest = bundledSource.slice(firstNewline + 1);
  if (rest.startsWith("/*! codaToolClient:")) {
    const secondNewline = rest.indexOf("\n");
    if (secondNewline < 0) badRequest("工具文件缺少服务端脚本主体");
    return rest.slice(secondNewline + 1);
  }
  return rest;
}

async function compileToolBundle(options: {
  name: string;
  headerObject: object;
  code: string;
  extraFiles: Map<string, string>;
}): Promise<{ compiledJs: string; bundledSource: string }> {
  const dataRoot = dirname(conf.path);
  await mkdir(dataRoot, { recursive: true });
  const stagingRoot = await mkdtemp(join(dataRoot, ".pluginBuild"));
  const stagingSrc = join(stagingRoot, "src");
  const entryPath = join(stagingSrc, "index.ts");
  try {
    scanAndValidateTsSource(options.code, entryPath, stagingSrc, "src/index.ts");
    await mkdir(stagingSrc, { recursive: true });
    await writeFile(
      join(stagingRoot, "tsconfig.json"),
      JSON.stringify({
        compilerOptions: {
          target: "ESNext",
          module: "ESNext",
          moduleResolution: "bundler",
          strict: true,
        },
      }),
      { flag: "wx", mode: 0o600 },
    );
    await writeFile(entryPath, options.code, { flag: "wx", mode: 0o600 });
    for (const [relPath, content] of options.extraFiles) {
      const targetPath = join(stagingRoot, ...relPath.split("/"));
      if (!isWithin(stagingSrc, targetPath)) {
        badRequest(`源码路径越界：${relPath}`);
      }
      if (!relPath.endsWith(".json")) {
        scanAndValidateTsSource(content, targetPath, stagingSrc, relPath);
      }
      await mkdir(dirname(targetPath), { recursive: true });
      await writeFile(targetPath, content, { flag: "wx", mode: 0o600 });
    }

    const buildConfig: Bun.BuildConfig & { macros?: false } = {
      entrypoints: [entryPath],
      target: "bun",
      format: "esm",
      packages: "bundle",
      external: ["coda:tool-zod"],
      minify: true,
      macros: false,
      plugins: [{
        name: "codaPluginBuilderHost",
        setup(build) {
          build.onResolve({ filter: /.*/ }, args => {
            if (args.path === entryPath || !args.importer) return undefined;
            if (args.path === "zod" || args.path === "coda:tool-zod") {
              return { path: "coda:tool-zod", external: true };
            }
            if (args.path.startsWith(".")) {
              const importerDir = args.importer ? dirname(args.importer) : stagingSrc;
              const resolved = resolve(importerDir, args.path);
              if (!isWithin(stagingSrc, resolved)) {
                throw new Error(`相对路径导入不能越出 src/ 目录：${args.path}`);
              }
              return undefined;
            }
            if (args.path.startsWith("node:") && allowedNodeBuiltins.has(args.path)) {
              return { path: args.path, external: true };
            }
            throw new Error(`不支持导入模块：${args.path}`);
          });
        },
      }],
    };

    const result = await Bun.build(buildConfig).catch((error: unknown) => {
      badRequest(`工具插件编译失败：${error instanceof Error ? error.message : String(error)}`);
    });

    if (!result.success || !result.outputs.length) {
      badRequest(`工具插件编译失败：\n${formatBuildLogs(result.logs, stagingRoot)}`);
    }

    const compiledJs = await result.outputs[0]!.text();
    validateCompiledToolScript(compiledJs, `${options.name}.tool.js`);
    const bundledSource = `${pluginHeader("tool", options.headerObject)}\n${compiledJs}`;
    if (Buffer.byteLength(bundledSource, "utf8") > maxArtifactBytes) {
      badRequest("打包后的工具文件超过 20 MB 上限", 413);
    }
    parseTool(bundledSource, options.name);
    return { compiledJs, bundledSource };
  } finally {
    await rm(stagingRoot, { recursive: true, force: true }).catch(() => {});
  }
}

function collectConfigRuleDefaults(rules: unknown): { defaults: Record<string, unknown>; declaredFields: Set<string> } {
  const defaults: Record<string, unknown> = {};
  const declaredFields = new Set<string>();
  const visit = (items: unknown) => {
    if (!Array.isArray(items)) return;
    for (const item of items) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const rule = item as Record<string, unknown>;
      if (typeof rule.field === "string") {
        declaredFields.add(rule.field);
        if (rule.value !== undefined) defaults[rule.field] = rule.value;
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
  return { defaults, declaredFields };
}

async function collectOtherActiveToolNames(excludePluginName: string, cwd: string): Promise<Set<string>> {
  const occupied = new Set<string>();
  const dryFiles = createDryRunFiles();
  for (const item of await listTools()) {
    if (!item.enabled || item.loadError || item.name === excludePluginName) continue;
    const knownBuiltin = builtinToolPlugins[item.name];
    if (knownBuiltin) {
      for (const toolName of knownBuiltin) occupied.add(toolName);
      continue;
    }
    try {
      const { plugin, metadata } = await loadTool(item.name);
      const config = validateToolConfig(plugin, getToolConfig(metadata));
      const defs = await plugin.createTools({
        cwd,
        dataDirectory: await toolDataDirectory(item.name),
        config,
        files: dryFiles,
        resolvePath: dryFiles.resolvePath,
        writeFile: dryFiles.writeTextFile,
        asr: { transcribe: dryFiles.fail },
        ffmpeg: dryFiles.fail,
        sdk: {
          defineTool,
          createReadToolDefinition,
          createWriteToolDefinition,
          createEditToolDefinition,
          createLsToolDefinition,
          detectSupportedImageMimeTypeFromFile,
        },
      });
      for (const def of defs) if (def?.name) occupied.add(def.name);
    } catch { /* 其他插件异常不在当前插件校验中放大。 */ }
  }
  return occupied;
}

function createDryRunFiles(): ToolFiles & {
  fail: () => never;
  resolvePath: () => Promise<string>;
  writeTextFile: () => Promise<void>;
} {
  const fail = (): never => {
    throw new Error("createTools 注册阶段不能直接读写文件或发起外部请求，请将业务执行逻辑放在工具定义的 execute 方法中");
  };
  return {
    fail,
    resolvePath: async () => fail(),
    writeTextFile: async () => fail(),
    readFile: async () => fail(),
    access: async () => fail(),
    stat: async () => fail(),
    readdir: async () => fail(),
    detectImageMimeType: async () => fail(),
    writeFile: async () => fail(),
    mkdir: async () => fail(),
    rename: async () => fail(),
    remove: async () => fail(),
    copyFile: async () => fail(),
    importImage: async () => fail(),
  };
}

async function dryRunAndInstallTool(options: {
  name: string;
  source: string;
  force: boolean;
  initialConfig?: Record<string, unknown>;
  cwd: string;
  localClient: boolean;
  signal?: AbortSignal;
  rebuildHeaderWithExportedTools?: (exportedTools: { name: string; description: string }[]) => { readme: string; bundledSource: string };
  onPluginInstalled?: (installed: { kind: "tool" | "skill"; name: string; skillScope?: PluginBuilderSkillScope }) => Promise<void>;
}) {
  if (!options.localClient) {
    badRequest("请在桌面端或服务器本机安装工具插件", 403);
  }
  await assertCustomPluginName(options.name, "tool");
  const { metadata } = parseTool(options.source, options.name);
  const scriptBody = extractToolScriptBody(options.source);
  validateCompiledToolScript(scriptBody, `${options.name}.tool.js`);

  if (!options.force) {
    const existingInfo = await lstat(resolve(toolsDirectory, `${options.name}.tool.js`)).catch((err: NodeJS.ErrnoException) => {
      if (err.code === "ENOENT") return null;
      throw err;
    });
    if (existingInfo) {
      if (!existingInfo.isFile()) badRequest("现有工具必须是普通文件", 403);
      const previous = await readTool(options.name).catch(() => undefined);
      requireNewerVersion(previous?.metadata.version, metadata.version, `工具“${options.name}”`);
    }
  }

  if (options.initialConfig !== undefined && containsRedactedPlaceholder(options.initialConfig)) {
    badRequest("初始配置 config 不能包含 [REDACTED] 占位符，请填写真实值");
  }

  const { defaults: pureDefaults, declaredFields } = collectConfigRuleDefaults(metadata.configRules);
  const dataRoot = dirname(conf.path);
  await mkdir(dataRoot, { recursive: true });
  const verifyDir = await mkdtemp(join(dataRoot, ".toolVerify"));
  const stagedPath = join(verifyDir, `${options.name}.tool.js`);
  let nextSavedConfig: Record<string, unknown> | undefined;
  let shouldPersistSavedConfig = false;
  let exportedTools: { name: string; description: string }[] = [];

  try {
    await writeFile(stagedPath, options.source, { flag: "wx", mode: 0o600 });
    const { plugin } = await loadTool(options.name, verifyDir);
    try {
      let pureValidated: Record<string, unknown>;
      try {
        pureValidated = validateToolConfig(plugin, pureDefaults);
      } catch (error) {
        badRequest(
          `validateConfig 默认配置校验失败（请确保 configSchema 各字段声明与 configRules 默认值一致的 .default(...)，必填凭据改在 execute 内检查）：${error instanceof Error ? error.message : String(error)}`,
        );
      }

      let effectiveConfig = pureValidated;
      if (options.initialConfig !== undefined) {
        nextSavedConfig = validateToolConfig(plugin, { ...pureDefaults, ...options.initialConfig });
        effectiveConfig = nextSavedConfig;
        shouldPersistSavedConfig = true;
      } else {
        const savedAll = conf.get("toolConfigs", {});
        if (Object.hasOwn(savedAll, options.name) && savedAll[options.name] && typeof savedAll[options.name] === "object") {
          const rawExisting = savedAll[options.name] as Record<string, unknown>;
          try {
            effectiveConfig = validateToolConfig(plugin, { ...pureDefaults, ...rawExisting });
          } catch {
            const pruned = Object.fromEntries(Object.entries(rawExisting).filter(([key]) => declaredFields.has(key)));
            try {
              nextSavedConfig = validateToolConfig(plugin, { ...pureDefaults, ...pruned });
              effectiveConfig = nextSavedConfig;
              shouldPersistSavedConfig = true;
            } catch (error) {
              badRequest(
                `本机已保存的旧版配置与新版 configSchema 不兼容，请在安装时通过 config 参数提供有效配置：${error instanceof Error ? error.message : String(error)}`,
              );
            }
          }
        }
      }

      const dryFiles = createDryRunFiles();
      const definitions = await plugin.createTools({
        cwd: options.cwd,
        dataDirectory: join(verifyDir, "toolData"),
        config: effectiveConfig,
        files: dryFiles,
        resolvePath: dryFiles.resolvePath,
        writeFile: dryFiles.writeTextFile,
        asr: { transcribe: dryFiles.fail },
        ffmpeg: dryFiles.fail,
        sdk: {
          defineTool,
          createReadToolDefinition,
          createWriteToolDefinition,
          createEditToolDefinition,
          createLsToolDefinition,
          detectSupportedImageMimeTypeFromFile,
        },
      });
      if (!Array.isArray(definitions) || !definitions.length) {
        badRequest("createTools 必须返回至少包含 1 个 ToolDefinition 的非空数组");
      }

      const reserved = reservedHostToolNames();
      const occupiedByOthers = await collectOtherActiveToolNames(options.name, options.cwd);
      const seenNames = new Set<string>();
      for (const def of definitions) {
        if (!def || typeof def.name !== "string" || !/^[a-z][a-zA-Z0-9_]{0,95}$/.test(def.name) || def.name.startsWith("mcp_")) {
          badRequest(`导出的工具名“${String(def?.name)}”无效：必须为不超过 96 字符的小驼峰名称，且不能以 mcp_ 开头`);
        }
        if (reserved.has(def.name)) {
          badRequest(`导出的工具名“${def.name}”与系统内置或宿主保留工具重名，请换用其他小驼峰名称`);
        }
        if (occupiedByOthers.has(def.name)) {
          badRequest(`导出的工具名“${def.name}”已被本机其他启用中的工具插件占用，请换用唯一名称`);
        }
        if (seenNames.has(def.name)) {
          badRequest(`同一工具插件内导出了重复的工具名：${def.name}`);
        }
        if (typeof def.description !== "string" || !def.description.trim()) {
          badRequest(`工具“${def.name}”必须提供非空 description`);
        }
        if (!def.parameters || typeof def.parameters !== "object" || Array.isArray(def.parameters)) {
          badRequest(`工具“${def.name}”缺少有效的 JSON Schema parameters（请使用 z.toJSONSchema(argsSchema, { io: "input", target: "draft-07" })）`);
        }
        if (typeof def.execute !== "function") {
          badRequest(`工具“${def.name}”缺少 execute 执行函数`);
        }
        seenNames.add(def.name);
        exportedTools.push({ name: def.name, description: def.description.trim() });
      }
    } finally {
      await plugin.dispose?.();
      delete require.cache[stagedPath];
    }
  } finally {
    await rm(verifyDir, { recursive: true, force: true }).catch(() => {});
  }

  let finalBundledSource = options.source;
  let finalReadme: string | undefined;
  if (options.rebuildHeaderWithExportedTools) {
    const rebuilt = options.rebuildHeaderWithExportedTools(exportedTools);
    if (Buffer.byteLength(rebuilt.bundledSource, "utf8") > maxArtifactBytes) {
      badRequest("打包后的工具文件超过 20 MB 上限", 413);
    }
    parseTool(rebuilt.bundledSource, options.name);
    finalBundledSource = rebuilt.bundledSource;
    finalReadme = rebuilt.readme;
  }

  options.signal?.throwIfAborted();
  await installTool(`${options.name}.tool.js`, finalBundledSource, options.force);
  if (shouldPersistSavedConfig && nextSavedConfig !== undefined) {
    conf.set("toolConfigs", { ...conf.get("toolConfigs", {}), [options.name]: nextSavedConfig });
  }
  await setToolEnabled(options.name, true);
  await options.onPluginInstalled?.({ kind: "tool", name: options.name });
  const refreshErrors = await notifyUiRefresh("tool", options.name, options.signal);
  return {
    installed: true as const,
    enabled: true as const,
    version: metadata.version,
    exportedTools,
    finalBundledSource,
    finalReadme,
    ...(options.initialConfig !== undefined && nextSavedConfig
      ? { savedConfig: redactSecrets({ config: nextSavedConfig, configRules: metadata.configRules }) }
      : {}),
    ...(refreshErrors.length ? { refreshErrors } : {}),
  };
}

async function cleanDirectoryTree(rootDir: string, keepRelPaths: ReadonlySet<string>): Promise<void> {
  const walk = async (currentDir: string, relPrefix: string) => {
    const entries = await readdir(currentDir, { withFileTypes: true }).catch(() => []);
    for (const entry of entries) {
      const childAbs = join(currentDir, entry.name);
      const childRel = relPrefix ? `${relPrefix}/${entry.name}` : entry.name;
      if (entry.isSymbolicLink()) {
        await unlink(childAbs).catch(() => {});
        continue;
      }
      if (entry.isDirectory()) {
        await walk(childAbs, childRel);
        const remaining = await readdir(childAbs).catch(() => ["nonEmpty"]);
        if (!remaining.length) await rmdir(childAbs).catch(() => {});
      } else if (entry.isFile() && !keepRelPaths.has(childRel.toLowerCase())) {
        await unlink(childAbs).catch(() => {});
      }
    }
  };
  await walk(rootDir, "");
}

async function installWorkspaceSkillFiles(options: {
  skillWorkspaceRoot: string;
  name: string;
  version: string;
  mainContent: string;
  references: Map<string, string>;
  force: boolean;
}) {
  const realRoot = await realpath(options.skillWorkspaceRoot);
  const { path: skillsScopeDir } = await resolveWorkspacePath(realRoot, "skill", true);
  await mkdir(skillsScopeDir, { recursive: true });
  const scopeStat = await lstat(skillsScopeDir);
  if (scopeStat.isSymbolicLink() || !scopeStat.isDirectory()) {
    badRequest("工作区技能目录必须是普通目录", 403);
  }

  const release = lockWorkspaceFiles([skillsScopeDir]);
  try {
    const existingEntry = (await readdir(skillsScopeDir)).find(item => item.toLowerCase() === options.name.toLowerCase());
    if (existingEntry && existingEntry !== options.name) {
      badRequest(`工作区技能目录“${existingEntry}”与“${options.name}”大小写冲突`, 409);
    }
    const { path: targetDir } = await resolveWorkspacePath(skillsScopeDir, options.name, true);
    if (existingEntry) {
      const targetInfo = await lstat(targetDir);
      if (targetInfo.isSymbolicLink() || !targetInfo.isDirectory()) {
        badRequest("现有工作区技能必须是普通文件夹", 403);
      }
      if (!options.force) {
        let prevVersion: unknown;
        const prevMain = await readFile(join(targetDir, "SKILL.md"), "utf8").catch(() => "");
        if (prevMain) {
          try {
            prevVersion = (parseFrontmatter(prevMain).frontmatter.metadata as Record<string, unknown> | undefined)?.version;
          } catch { /* 损坏的旧元数据按缺失版本拒绝非强制覆盖。 */ }
        }
        requireNewerVersion(prevVersion, options.version, `工作区技能“${options.name}”`);
      }
    }

    await mkdir(targetDir, { recursive: true });
    const keepSet = new Set<string>(["skill.md"]);
    await writeWorkspaceFile(join(targetDir, "SKILL.md"), options.mainContent, false);
    for (const [relPath, text] of options.references) {
      const { path: destFile } = await resolveWorkspacePath(targetDir, relPath, true);
      if (!isWithin(targetDir, destFile)) badRequest(`技能参考资料路径无效：${relPath}`);
      await mkdir(dirname(destFile), { recursive: true });
      await writeWorkspaceFile(destFile, text, false);
      keepSet.add(relative(targetDir, destFile).replaceAll("\\", "/").toLowerCase());
    }
    await cleanDirectoryTree(targetDir, keepSet);
  } finally {
    release();
  }
}

async function installSkillArtifact(options: {
  name: string;
  zipBytes: Uint8Array;
  skillScope: PluginBuilderSkillScope;
  force: boolean;
  localClient: boolean;
  skillWorkspaceRoot: string;
  signal?: AbortSignal;
  onPluginInstalled?: (installed: { kind: "tool" | "skill"; name: string; skillScope?: PluginBuilderSkillScope }) => Promise<void>;
}) {
  await assertCustomPluginName(options.name, "skill");
  const archive = skillZip(options.zipBytes);
  const manifests = [...archive.keys()].filter(path => path === "SKILL.md" || path.endsWith("/SKILL.md"));
  if (manifests.length !== 1) badRequest("技能压缩包必须包含且仅包含一个 SKILL.md");
  const manifestEntry = manifests[0]!;
  const prefix = manifestEntry.slice(0, -8);
  if (prefix !== "" && prefix !== `${options.name}/`) {
    badRequest(`技能压缩包目录前缀必须为空或“${options.name}/”`);
  }
  if ([...archive.keys()].some(path => !path.startsWith(prefix))) {
    badRequest("技能资源必须全部位于 SKILL.md 所在目录内");
  }

  const decoder = new TextDecoder("utf-8", { fatal: true });
  const decodeUtf8 = (bytes: Uint8Array, pathLabel: string): string => {
    try {
      return decoder.decode(bytes);
    } catch {
      return badRequest(`技能文件不是有效的 UTF-8 文本：${pathLabel}`);
    }
  };

  const mainContent = decodeUtf8(archive.get(manifestEntry)!, manifestEntry);
  const rawRefs: Record<string, string> = {};
  for (const [entryPath, bytes] of archive) {
    if (entryPath === manifestEntry) continue;
    const rel = entryPath.slice(prefix.length);
    if (!rel.startsWith("references/")) {
      badRequest(`技能附属资料必须放在 references/ 目录下：${rel}`);
    }
    rawRefs[rel] = decodeUtf8(bytes, entryPath);
  }
  const validatedRefs = normalizePluginExtraFiles(rawRefs, "references");

  let frontmatter: Record<string, unknown>;
  let body: string;
  try {
    ({ frontmatter, body } = parseFrontmatter(mainContent));
  } catch {
    badRequest("SKILL.md 前言 YAML 格式无效");
  }
  if (frontmatter.name !== options.name) {
    badRequest(`SKILL.md 的 frontmatter.name（${String(frontmatter.name ?? "")}）必须与插件名称“${options.name}”一致`);
  }
  if (Object.hasOwn(frontmatter, "github")) {
    badRequest("SKILL.md 不支持已移除的 github 字段，请使用 metadata.repository");
  }
  if (typeof frontmatter.description !== "string" || !frontmatter.description.trim() || frontmatter.description.length > 1024) {
    badRequest("SKILL.md 的 description 必须为 1 至 1024 字符");
  }
  if (!body.trim()) {
    badRequest("SKILL.md 正文不能为空");
  }
  const metadata = frontmatter.metadata && typeof frontmatter.metadata === "object" && !Array.isArray(frontmatter.metadata)
    ? frontmatter.metadata as Record<string, unknown>
    : {};
  if (Object.hasOwn(metadata, "github")) {
    badRequest("SKILL.md 的 metadata.github 已移除，请使用 metadata.repository");
  }
  const version = parseSemver(metadata.version)?.version;
  if (!version) badRequest("SKILL.md 的 metadata.version 必须是严格 SemVer 2.0.0（如 0.1.0）");
  createPluginManifest({
    type: "tool",
    displayName: typeof metadata.displayName === "string" && metadata.displayName.trim() ? metadata.displayName : options.name,
    description: frontmatter.description,
    version,
    author: typeof metadata.author === "string" ? metadata.author : undefined,
    repository: typeof metadata.repository === "string" ? metadata.repository : undefined,
    license: typeof metadata.license === "string" && metadata.license.trim() ? metadata.license : "MIT",
  });

  options.signal?.throwIfAborted();
  if (options.skillScope === "workspace") {
    await installWorkspaceSkillFiles({
      skillWorkspaceRoot: options.skillWorkspaceRoot,
      name: options.name,
      version,
      mainContent,
      references: validatedRefs,
      force: options.force,
    });
    await options.onPluginInstalled?.({ kind: "skill", name: options.name, skillScope: "workspace" });
    return {
      installed: true as const,
      enabled: true as const,
      skillScope: "workspace" as const,
      version,
    };
  }

  if (!options.localClient) {
    badRequest("请在桌面端或服务器本机安装全局技能插件", 403);
  }
  await installSkill(`${options.name}.zip`, options.zipBytes, options.force);
  await setSkillEnabled(options.name, true);
  await options.onPluginInstalled?.({ kind: "skill", name: options.name, skillScope: "global" });
  const refreshErrors = await notifyUiRefresh("skill", options.name, options.signal);
  return {
    installed: true as const,
    enabled: true as const,
    skillScope: "global" as const,
    version,
    ...(refreshErrors.length ? { refreshErrors } : {}),
  };
}

async function listWorkspaceTree(files: ToolFiles, dir: string): Promise<{ files: string[]; dirs: string[] }> {
  const statInfo = await files.stat(dir, true).catch(() => null);
  if (!statInfo?.isDirectory()) return { files: [], dirs: [] };
  const entries = await files.readdir(dir, true).catch(() => []);
  const foundFiles: string[] = [];
  const foundDirs: string[] = [];
  for (const entry of entries) {
    const childPath = `${dir}/${entry}`;
    const info = await files.stat(childPath, true).catch(() => null);
    if (!info) continue;
    if (info.isDirectory()) {
      const nested = await listWorkspaceTree(files, childPath);
      foundFiles.push(...nested.files);
      foundDirs.push(...nested.dirs, childPath);
    } else if (info.isFile()) {
      foundFiles.push(childPath);
    }
  }
  return { files: foundFiles, dirs: foundDirs };
}

async function syncWorkspaceSubtree(files: ToolFiles, subRoot: string, expectedFiles: Map<string, string | Uint8Array>) {
  const existing = await listWorkspaceTree(files, subRoot);
  const expectedSet = new Set([...expectedFiles.keys()].map(item => item.toLowerCase()));
  for (const oldFile of existing.files) {
    if (!expectedSet.has(oldFile.toLowerCase())) {
      await files.remove(oldFile).catch(() => {});
    }
  }
  for (const oldDir of existing.dirs) {
    const remaining = await files.readdir(oldDir, true).catch(() => ["keep"]);
    if (!remaining.length) {
      await files.remove(oldDir, false).catch(() => {});
    }
  }
  await files.mkdir(subRoot, true);
  const createdDirs = new Set<string>([subRoot]);
  for (const [relPath, content] of expectedFiles) {
    const slashIdx = relPath.lastIndexOf("/");
    if (slashIdx > 0) {
      const parent = relPath.slice(0, slashIdx);
      if (!createdDirs.has(parent)) {
        await files.mkdir(parent, true);
        createdDirs.add(parent);
      }
    }
    await files.writeFile(relPath, content, false);
  }
}

async function inspectWorkspaceAndInstalled(options: {
  files: ToolFiles;
  skills?: SkillContext;
  name?: string;
  kind?: PluginBuilderKind;
}) {
  const builtinTools = await readBundledToolNames();
  const installedTools = (await listTools()).map(item => ({
    name: item.name,
    displayName: item.displayName,
    version: item.version,
    builtin: builtinTools.has(item.name),
    enabled: item.enabled,
    ...(item.loadError ? { loadError: item.loadError } : {}),
  }));

  const globalSkillRoot = globalSkillsDirectory();
  const globalLoaded = await lstat(globalSkillRoot).then(
    info => (info.isDirectory() ? loadSkillsFromDir({ dir: globalSkillRoot, source: "user" }).skills : []),
    () => [],
  );
  const globalSkills = await Promise.all(globalLoaded.map(async skill => {
    const raw = await readFile(skill.filePath, "utf8").catch(() => "");
    const meta = raw ? (parseFrontmatter(raw).frontmatter.metadata as Record<string, unknown> | undefined) : undefined;
    return {
      name: skill.name,
      displayName: typeof meta?.displayName === "string" && meta.displayName.trim() ? meta.displayName.trim() : skill.name,
      version: typeof meta?.version === "string" ? meta.version.trim() : "",
      scope: "global" as const,
      builtin: builtinSkillNames.has(skill.name),
      enabled: isSkillEnabled(skill.name),
    };
  }));
  const workspaceSkills = (options.skills?.list("workspace") ?? []).map(skill => ({
    name: skill.name,
    displayName: skill.name,
    version: "",
    scope: "workspace" as const,
    builtin: false,
    enabled: true,
  }));

  const workspacePlugins: {
    name: string;
    kind: PluginBuilderKind;
    displayName: string;
    version: string;
    sourceDir: string;
    artifactPath: string;
  }[] = [];

  const pluginsDirStat = await options.files.stat("plugins", true).catch(() => null);
  if (pluginsDirStat?.isDirectory()) {
    const dirs = (await options.files.readdir("plugins", true).catch(() => [])).sort();
    for (const entry of dirs) {
      const folder = `plugins/${entry}`;
      const info = await options.files.stat(folder, true).catch(() => null);
      if (!info?.isDirectory()) continue;
      const toolArtifact = `${folder}/${entry}.tool.js`;
      const skillArtifact = `${folder}/${entry}.skill.zip`;
      const hasTool = await options.files.stat(toolArtifact, true).then(s => s.isFile(), () => false);
      const hasSkill = await options.files.stat(`${folder}/SKILL.md`, true).then(s => s.isFile(), () => false);
      if (hasTool) {
        if (options.kind && options.kind !== "tool") continue;
        const bundleText = await options.files.readFile(toolArtifact, true).then(buf => buf.toString("utf8"), () => "");
        const parsed = bundleText ? (() => { try { return parseTool(bundleText, entry).metadata; } catch { return undefined; } })() : undefined;
        workspacePlugins.push({
          name: entry,
          kind: "tool",
          displayName: parsed?.displayName ?? entry,
          version: parsed?.version ?? "",
          sourceDir: folder,
          artifactPath: toolArtifact,
        });
      } else if (hasSkill) {
        if (options.kind && options.kind !== "skill") continue;
        const md = await options.files.readFile(`${folder}/SKILL.md`, true).then(buf => buf.toString("utf8"), () => "");
        const meta = md ? (parseFrontmatter(md).frontmatter.metadata as Record<string, unknown> | undefined) : undefined;
        workspacePlugins.push({
          name: entry,
          kind: "skill",
          displayName: typeof meta?.displayName === "string" ? meta.displayName : entry,
          version: typeof meta?.version === "string" ? meta.version : "",
          sourceDir: folder,
          artifactPath: skillArtifact,
        });
      }
    }
  }

  let selectedPlugin: {
    name: string;
    sourceDir: string;
    files: Record<string, string>;
  } | null = null;

  if (options.name) {
    const folder = `plugins/${options.name}`;
    const tree = await listWorkspaceTree(options.files, folder);
    if (tree.files.length) {
      const fileContents: Record<string, string> = {};
      for (const filePath of tree.files) {
        if (filePath.endsWith(".tool.js") || filePath.endsWith(".zip")) continue;
        const statInfo = await options.files.stat(filePath, true).catch(() => null);
        if (!statInfo?.isFile() || statInfo.size > 200_000) continue;
        const text = await options.files.readFile(filePath, true).then(buf => buf.toString("utf8"), () => "");
        fileContents[filePath.slice(folder.length + 1)] = text;
      }
      selectedPlugin = { name: options.name, sourceDir: folder, files: fileContents };
    }
  }

  return {
    action: "inspect" as const,
    workspacePlugins,
    ...(options.name ? { selectedPlugin } : {}),
    installedTools: options.kind === "skill" ? undefined : installedTools,
    installedSkills: options.kind === "tool" ? undefined : [...globalSkills, ...workspaceSkills],
    reservedToolNames: options.kind === "skill" ? undefined : [...reservedHostToolNames()].sort(),
  };
}

export function createPluginBuilderContext(options: {
  getCwd: () => string;
  skillWorkspaceRoot: string;
  files: ToolFiles;
  skills?: SkillContext;
  localClient: boolean;
  onPluginInstalled?: (installed: { kind: "tool" | "skill"; name: string; skillScope?: PluginBuilderSkillScope }) => Promise<void>;
}): NonNullable<ToolContext["pluginBuilder"]> {
  return {
    async execute(_id, params, signal) {
      const request = pluginBuilderRequestSchema.parse(params);
      signal?.throwIfAborted();

      if (request.action === "inspect") {
        const result = await inspectWorkspaceAndInstalled({
          files: options.files,
          skills: options.skills,
          name: request.name,
          kind: request.kind,
        });
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      }

      if (!request.kind) badRequest("请提供插件类型 kind（\"tool\" 或 \"skill\"）");
      if (!request.name) badRequest("请提供小驼峰插件名称 name");
      await assertCustomPluginName(request.name, request.kind);

      const sourceDir = `plugins/${request.name}`;

      if (request.action === "install") {
        if (request.kind === "tool") {
          const artifactPath = `${sourceDir}/${request.name}.tool.js`;
          const exists = await options.files.stat(artifactPath, true).then(info => info.isFile(), () => false);
          if (!exists) badRequest(`工作区尚未构建该工具产物：${artifactPath}，请先调用 action="build"`);
          const source = (await options.files.readFile(artifactPath, true)).toString("utf8");
          const { finalBundledSource: _finalBundle, finalReadme: _finalReadme, ...installOutcome } = await dryRunAndInstallTool({
            name: request.name,
            source,
            force: request.force ?? false,
            initialConfig: request.config as Record<string, unknown> | undefined,
            cwd: options.getCwd(),
            localClient: options.localClient,
            signal,
            onPluginInstalled: options.onPluginInstalled,
          });
          const details = {
            action: "install" as const,
            kind: "tool" as const,
            name: request.name,
            sourceDir,
            docPath: `${sourceDir}/readme.md`,
            artifactPath,
            ...installOutcome,
            activationNote: "工具插件已安装并启用，从下一条消息起即可直接调用。",
          };
          return { content: [{ type: "text", text: JSON.stringify(details) }], details };
        }

        const artifactPath = `${sourceDir}/${request.name}.skill.zip`;
        const exists = await options.files.stat(artifactPath, true).then(info => info.isFile(), () => false);
        if (!exists) badRequest(`工作区尚未构建该技能包：${artifactPath}，请先调用 action="build"`);
        const zipBytes = new Uint8Array(await options.files.readFile(artifactPath, true));
        const installOutcome = await installSkillArtifact({
          name: request.name,
          zipBytes,
          skillScope: request.skillScope ?? "global",
          force: request.force ?? false,
          localClient: options.localClient,
          skillWorkspaceRoot: options.skillWorkspaceRoot,
          signal,
          onPluginInstalled: options.onPluginInstalled,
        });
        const details = {
          action: "install" as const,
          kind: "skill" as const,
          name: request.name,
          sourceDir,
          docPath: `${sourceDir}/SKILL.md`,
          artifactPath,
          ...installOutcome,
          activationNote: "技能已安装启用，当前会话立即生效。",
        };
        return { content: [{ type: "text", text: JSON.stringify(details) }], details };
      }

      if (!request.displayName?.trim()) badRequest("build 需要提供插件显示名称 displayName");
      if (!request.description?.trim()) badRequest("build 需要提供功能说明 description");
      const version = parseSemver(request.version ?? "0.1.0")?.version;
      if (!version) badRequest("version 必须是严格 SemVer 2.0.0（例如 0.1.0）");
      const license = request.license?.trim() || "MIT";

      if (request.kind === "tool") {
        if (!request.code?.trim()) {
          badRequest("构建工具插件（kind=\"tool\"）需要提供 src/index.ts 源码参数 code");
        }
        const toolName = request.name;
        const displayName = request.displayName;
        const description = request.description;
        const configRules = (request.configRules ?? []) as Record<string, unknown>[];
        validateToolConfigRules(configRules);
        const extraFiles = normalizePluginExtraFiles(request.files, "src");
        const prompt = request.prompt?.trim() ?? "";

        const rawHeaderManifest = createPluginManifest({
          type: "tool",
          displayName,
          description,
          version,
          author: request.author,
          repository: request.repository,
          license,
          readme: "",
        });
        const baseManifestCheck = parsePluginManifest(rawHeaderManifest, "tool");

        const specific = toolSpecificSchema.parse({
          name: toolName,
          prompt,
          components: [],
          configComponent: false,
          configRules,
        });

        const buildHeaderForReadme = (targetReadme: string) => ({
          ...createPluginManifest({
            type: "tool",
            displayName,
            description,
            version,
            author: request.author,
            repository: request.repository,
            license,
            readme: targetReadme,
          }),
          ...specific,
        });

        let readme = request.readme
          ? validateSevenChapterReadme(request.readme)
          : validateSevenChapterReadme(buildDefaultToolReadme({
              name: toolName,
              displayName: baseManifestCheck.displayName,
              description: baseManifestCheck.description,
              version: baseManifestCheck.version,
              author: baseManifestCheck.author,
              repository: baseManifestCheck.repository,
              license: baseManifestCheck.license || "MIT",
              configRules,
            }));

        const headerObject = buildHeaderForReadme(readme);
        const metadata: ToolMetadata = {
          ...parsePluginManifest(headerObject, "tool"),
          ...specific,
          configRules: specific.configRules as ToolMetadata["configRules"],
        };

        let { compiledJs, bundledSource } = await compileToolBundle({
          name: toolName,
          headerObject,
          code: request.code,
          extraFiles,
        });

        let installSummary: Omit<Awaited<ReturnType<typeof dryRunAndInstallTool>>, "finalBundledSource" | "finalReadme"> | undefined;
        if (request.install) {
          const outcome = await dryRunAndInstallTool({
            name: toolName,
            source: bundledSource,
            force: request.force ?? false,
            initialConfig: request.config as Record<string, unknown> | undefined,
            cwd: options.getCwd(),
            localClient: options.localClient,
            signal,
            rebuildHeaderWithExportedTools: !request.readme
              ? exportedTools => {
                  const nextReadme = validateSevenChapterReadme(buildDefaultToolReadme({
                    name: toolName,
                    displayName: baseManifestCheck.displayName,
                    description: baseManifestCheck.description,
                    version: baseManifestCheck.version,
                    author: baseManifestCheck.author,
                    repository: baseManifestCheck.repository,
                    license: baseManifestCheck.license || "MIT",
                    configRules,
                    exportedTools,
                  }));
                  const nextHeader = buildHeaderForReadme(nextReadme);
                  return {
                    readme: nextReadme,
                    bundledSource: `${pluginHeader("tool", nextHeader)}\n${compiledJs}`,
                  };
                }
              : undefined,
            onPluginInstalled: options.onPluginInstalled,
          });
          bundledSource = outcome.finalBundledSource;
          if (outcome.finalReadme) readme = outcome.finalReadme;
          const { finalBundledSource: _fb, finalReadme: _fr, ...restOutcome } = outcome;
          installSummary = restOutcome;
        }

        const scaffold = buildToolProjectScaffold({
          name: toolName,
          displayName: metadata.displayName,
          description: metadata.description,
          version: metadata.version,
          author: metadata.author,
          repository: metadata.repository,
          license: metadata.license || "MIT",
          prompt: metadata.prompt,
          configRules,
        });

        const artifactPath = `${sourceDir}/${toolName}.tool.js`;
        const docPath = `${sourceDir}/readme.md`;
        const workspaceEntries = new Map<string, string | Uint8Array>([
          [`${sourceDir}/package.json`, scaffold.packageJson],
          [`${sourceDir}/tsconfig.json`, scaffold.tsconfigJson],
          [`${sourceDir}/build.ts`, scaffold.buildTs],
          [docPath, readme],
          [`${sourceDir}/src/index.ts`, request.code],
          ...[...extraFiles.entries()].map(([rel, text]) => [`${sourceDir}/${rel}`, text] as const),
          [artifactPath, bundledSource],
        ]);
        await syncWorkspaceSubtree(options.files, sourceDir, workspaceEntries);

        const details = {
          action: "build" as const,
          kind: "tool" as const,
          name: toolName,
          displayName: metadata.displayName,
          version: metadata.version,
          sourceDir,
          docPath,
          artifactPath,
          installed: Boolean(installSummary?.installed),
          ...(installSummary ?? {}),
          activationNote: installSummary
            ? "工具插件已安装并启用，从下一条消息起即可直接调用。"
            : "已在当前工作区生成完整插件源码与 .tool.js 安装包（尚未安装到本机 Coda）。",
        };
        return { content: [{ type: "text", text: JSON.stringify(details) }], details };
      }

      if (!request.instructions?.trim()) {
        badRequest("构建技能包（kind=\"skill\"）需要提供流程规范正文参数 instructions");
      }
      const extraRefs = normalizePluginExtraFiles(request.references, "references");
      const normalizedSkill = normalizeSkillMetadataAndBody({
        name: request.name,
        displayName: request.displayName,
        description: request.description,
        version,
        author: request.author,
        repository: request.repository,
        license,
        instructions: request.instructions,
      });

      const parsedMain = parseFrontmatter(normalizedSkill.markdown);
      if (parsedMain.frontmatter.name !== request.name || typeof parsedMain.frontmatter.description !== "string") {
        badRequest("生成的 SKILL.md frontmatter 校验未通过");
      }

      const encoder = new TextEncoder();
      const zipEntries: Record<string, Uint8Array> = {
        [`${request.name}/SKILL.md`]: encoder.encode(normalizedSkill.markdown),
      };
      let totalSkillBytes = zipEntries[`${request.name}/SKILL.md`]!.byteLength;
      for (const [relPath, text] of extraRefs) {
        const encoded = encoder.encode(text);
        totalSkillBytes += encoded.byteLength;
        if (totalSkillBytes > maxArtifactBytes) badRequest("技能资源总大小超过 20 MB 上限", 413);
        zipEntries[`${request.name}/${relPath}`] = encoded;
      }

      const zipBytes = zipSync(zipEntries, { level: 6 });
      if (zipBytes.byteLength > maxArtifactBytes) badRequest("技能压缩包超过 20 MB 上限", 413);
      skillZip(zipBytes);

      let installOutcome: Awaited<ReturnType<typeof installSkillArtifact>> | undefined;
      if (request.install) {
        installOutcome = await installSkillArtifact({
          name: request.name,
          zipBytes,
          skillScope: request.skillScope ?? "global",
          force: request.force ?? false,
          localClient: options.localClient,
          skillWorkspaceRoot: options.skillWorkspaceRoot,
          signal,
          onPluginInstalled: options.onPluginInstalled,
        });
      }

      const artifactPath = `${sourceDir}/${request.name}.skill.zip`;
      const docPath = `${sourceDir}/SKILL.md`;
      const workspaceEntries = new Map<string, string | Uint8Array>([
        [docPath, normalizedSkill.markdown],
        ...[...extraRefs.entries()].map(([rel, text]) => [`${sourceDir}/${rel}`, text] as const),
        [artifactPath, zipBytes],
      ]);
      await syncWorkspaceSubtree(options.files, sourceDir, workspaceEntries);

      const details = {
        action: "build" as const,
        kind: "skill" as const,
        name: request.name,
        displayName: normalizedSkill.displayName,
        version: normalizedSkill.version,
        sourceDir,
        docPath,
        artifactPath,
        installed: Boolean(installOutcome?.installed),
        ...(installOutcome ?? {}),
        activationNote: installOutcome
          ? "技能包已安装启用，当前会话立即生效。"
          : "已在当前工作区生成完整 SKILL.md 源码与 .skill.zip 安装包（尚未安装到本机 Coda）。",
      };
      return { content: [{ type: "text", text: JSON.stringify(details) }], details };
    },
  };
}
