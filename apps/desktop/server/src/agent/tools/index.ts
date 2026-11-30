import { z } from "zod";
import { t } from "@/lib/i18n";
import { createMusicClient, type MusicTaskTransport } from "@coda/media/client";
import { cancelDesktopMedia, generateDesktopMedia, listDesktopMediaModels, recoverDesktopMusic, statusDesktopMedia, statusDesktopMusic, submitDesktopMusic } from "@/utils/desktop/media";
import { createNativeMediaContext, isNativeMediaManaged } from "@/utils/desktop/mediaAuthority";
import { isNativePluginsManaged } from "@/utils/bot/botAuthority";
import { desktopProjectSession, readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";
import { musicRequest } from "@/utils/desktop/music";
import { createWorkspaceFfmpeg } from "@/utils/ffmpeg";
import { createBrowserContext } from "@/utils/browser";
import { importImage } from "@/utils/workspace/chatImages";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { access, constants, copyFile, lstat, mkdir, readFile, readdir, rm, rmdir, stat } from "@coda/file";
import { botSharedDirectory, isBotStoreId } from "@coda/bot";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { HostToolDefinition } from "@coda/agent-kernel";
import { createFileToolSdk, toHostToolDefinition } from "@/agent/kernel/hostTools";
import type { CanvasContext, QuestionContext, ToolContext, ToolFiles } from "@coda/tools-scaffold/runtime";
import { asrRequestSchema } from "@coda/tools-scaffold/runtime";
import u from "@/utils";
import { isWithin, resolveWorkspacePath, writeWorkspaceFile, renameWorkspaceFile, withWorkspaceFileLock, protectWorkspaceRoot } from "@/utils/workspace/files";
import { assertToolActive, getToolConfig, getToolLifecycleSignal, listTools, loadTool, toolDataDirectory, toolsDirectory, validateToolConfig } from "@/utils/plugins/tools";
import { createSkillContext } from "@/agent/skills";
import { parseFrontmatter } from "@/utils/skills/catalog";
import { createAssetContext } from "@/agent/assets";
import { createPluginBuilderContext } from "@/agent/pluginBuilder";
import { isKnownBuiltinPlugin } from "@/utils/plugins/builtins";
import type { PluginBuilderSkillScope } from "@coda/tool-plugin-builder/runtime";
import { createRunTeamTool } from "@/agent/tools/subAgent";
import { readDocument } from "@/utils/documents";
import { createMcpAgentTools } from "@/utils/mcp/servers";
import { isRestrictedToolPlugin, restrictAgentTools } from "@/agent/tools/restricted";
import { getRuntimePlatform } from "@/lib/platform";

export const documentToolSchemas = {
  switchPanel: z.strictObject({ panel: z.enum(["canvas", "document"]) }),
  getDocument: z.strictObject({}),
  openDocument: z.strictObject({ path: z.string().max(4096).optional(), canvasPath: z.string().max(4096).optional(), nodeId: z.string().max(256).optional(), handleId: z.string().max(256).optional() }),
  writeDocument: z.strictObject({ text: z.string().max(10_000_000), expectedText: z.string().max(10_000_000) }),
};

export const documentToolDescriptions: Record<keyof typeof documentToolSchemas, string> = {
  switchPanel: "Switch the workspace between the canvas workbench and the document panel, saving current edits first.",
  getDocument: "Read the current document text and selection. Pass the text returned here as expectedText to writeDocument.",
  openDocument: "Open a document file in the workspace (path), or a text node in a workbench (canvasPath, nodeId, optional handleId).",
  writeDocument: "Save the current document through the document editor. expectedText must match the current content so new user input is not overwritten.",
};

export const workspaceFilesSchema = z.strictObject({
  action: z.enum(["list", "mkdir", "rename", "remove", "readBinary", "writeBinary"]),
  path: z.string().max(4096).default(""),
  target: z.string().max(4096).optional(),
  recursive: z.boolean().default(false),
  base64: z.string().max(28_000_000).base64().optional(),
  exclusive: z.boolean().default(true),
});

export async function assertWorkspaceFileNotOpen(directory: string, path: string) {
  const target = (await resolveWorkspacePath(directory, relative(directory, resolve(directory, path)), true)).path;
  for (const { state } of u.mcpControl.listConnections()) {
    if (state.directory !== directory) continue;
    const document = state.document as { selection?: { filePath?: string; canvasPath?: string } } | undefined;
    const openPaths = [state.canvasId, document?.selection?.filePath, document?.selection?.canvasPath];
    for (const file of openPaths) {
      if (!file) continue;
      const opened = (await resolveWorkspacePath(directory, relative(directory, resolve(directory, file)), true)).path;
      if (isWithin(target, opened)) throw new Error("文件正在 Coda Bot 中打开，请使用工作台或文档工具修改，关闭后再执行文件操作");
    }
  }
}

export async function executeWorkspaceFiles(
  cwd: string, context: ToolContext, input: unknown, signal?: AbortSignal,
) {
  const args = workspaceFilesSchema.parse(input);
  const workspaceTool = (await listTools()).find(tool => tool.name === "workspace");
  if (!workspaceTool?.enabled || workspaceTool.loadError) throw new Error("工作区文件工具未启用或加载失败");
  if (!["list", "readBinary"].includes(args.action) && "readOnly" in workspaceTool.config && workspaceTool.config.readOnly === true) {
    throw new Error("当前工作区文件工具为只读模式");
  }
  signal?.throwIfAborted();
  const readOnly = args.action === "list" || args.action === "readBinary";
  const sourcePath = await context.resolvePath(args.path, readOnly);
  if (args.action === "list") {
    return (await readdir(sourcePath, { withFileTypes: true }))
      .filter(item => item.isFile() || item.isDirectory())
      .map(item => ({ name: item.name, type: item.isDirectory() ? "directory" as const : "file" as const }));
  }
  if (args.action === "readBinary") {
    const info = await stat(sourcePath);
    if (!info.isFile() || info.size > 20 * 1024 * 1024) throw new Error("文件必须是不超过20MB的普通文件");
    return { path: args.path, base64: (await readFile(sourcePath, { signal })).toString("base64") };
  }
  const checkRoot = isWithin(context.cwd, sourcePath) ? context.cwd : cwd;
  await assertWorkspaceFileNotOpen(checkRoot, relative(checkRoot, sourcePath));
  if (args.action === "writeBinary") {
    if (args.base64 === undefined) throw new Error("写入二进制文件需要 base64");
    const bytes = Buffer.from(args.base64, "base64");
    if (bytes.length > 20 * 1024 * 1024) throw new Error("文件不能超过20MB");
    await context.files.writeFile(args.path, bytes, args.exclusive);
  } else if (args.action === "mkdir") {
    await context.files.mkdir(args.path, args.recursive);
  } else if (args.action === "rename") {
    if (!args.target) throw new Error("重命名需要提供 args.target");
    await context.files.rename(args.path, args.target);
  } else {
    await context.files.remove(args.path, args.recursive);
  }
  return { success: true };
}

// 受限设备的技能列表和读取都固定在共享工作区，省略 scope 也不能回退到同名全局技能。
function createRestrictedSkillContext(cwd: string): ReturnType<typeof createSkillContext> {
  const skills = createSkillContext(cwd);
  const scoped = <T extends { scope?: "workspace" | "global" }>(request: T) => {
    if (request.scope === "global") throw Object.assign(new Error("共享连接不能访问全局技能"), { status: 403 });
    return { ...request, scope: "workspace" as const };
  };
  return {
    list: scope => scope === "global" ? [] : skills.list("workspace"),
    read: (request, signal) => skills.read(scoped(request), signal),
    create: (request, signal) => skills.create(scoped(request), signal),
    update: (request, signal) => skills.update(scoped(request), signal),
  };
}

// protectedPaths：宿主的内部文件或目录（如 bot 的会话与登记），工具只能读取不能修改。
// botStoreId：Coda 模式下当前 bot 的专属子目录名（cd-<uuid>），平时默认读写自己的子目录，允许读写 shared/ 与只读其他 Coda 的 cd-<uuid>/。
// botWorkspace：当主人给该 Coda 设定绑定了某个文件夹工作区时，文件读写默认在该工作区内执行。
// restricted：设备互联与 Web 接力的回合，不注册全局素材能力，技能只能读写当前共享工作区。
export function createAgentToolContext(
  cwd: string, config: Record<string, unknown> = {}, canvas?: CanvasContext, question?: QuestionContext, workspaceAvailable = true, protectedPaths: string[] = [],
  botStoreId?: string, botWorkspace?: string | (() => string | undefined), restricted = false,
  localClient = true,
  onPluginInstalled?: (installed: { kind: "tool" | "skill"; name: string; skillScope?: PluginBuilderSkillScope }) => Promise<void>,
): ToolContext {
  const fileTools = createFileToolSdk();
  const skillsDirectory = join(dirname(u.conf.path), "skills");
  const defaultBotRoot = botStoreId ? join(cwd, botStoreId) : cwd;
  const currentBoundWorkspace = () => typeof botWorkspace === "function" ? botWorkspace() : botWorkspace;
  const currentBotRoot = () => currentBoundWorkspace() ?? defaultBotRoot;
  const requireWorkspace = () => { if (!workspaceAvailable) throw new Error("此对话未提供工作目录，无法使用文件或媒体操作"); };
  // 大小写不敏感的文件系统上换个大小写也是同一个文件，统一按小写比较。
  const assertWritable = (target: string) => {
    if (restricted && botStoreId && isWithin(join(cwd, "skill").toLowerCase(), target.toLowerCase())) {
      throw Object.assign(new Error("共享连接不能修改 Coda 共用技能目录"), { status: 403 });
    }
    if (protectedPaths.some(item => isWithin(item.toLowerCase(), target.toLowerCase()))) {
      throw Object.assign(new Error("这是内部文件，不能修改"), { status: 403 });
    }
  };
  const assertHomeWritable = (target: string) => {
    assertWritable(target);
    if (botStoreId) {
      const top = relative(cwd, target).split(/[\\/]/)[0] ?? "";
      if (isBotStoreId(top) && top.toLowerCase() !== botStoreId.toLowerCase()) {
        throw Object.assign(new Error("不能直接修改其他 Coda 的专属文件夹，请写入你自己的文件夹、shared/ 共享目录，或用 copyBotFile 复制过来"), { status: 403 });
      }
      if (top.toLowerCase() !== botStoreId.toLowerCase() && top !== botSharedDirectory && top !== "assets" && top !== "skill") {
        throw Object.assign(new Error(`请将文件保存在你自己的工作区或共享目录（${botSharedDirectory}/）中`), { status: 403 });
      }
    }
  };
  const resolveHomeInputPath = (path: string) => {
    if (!botStoreId) return resolve(cwd, path);
    const candidate = resolve(defaultBotRoot, path);
    const rel = isWithin(defaultBotRoot, candidate) ? relative(defaultBotRoot, candidate) : "";
    const first = rel.split(/[\\/]/)[0] ?? "";
    if (first === botSharedDirectory || first === "assets" || first === "skill" || isBotStoreId(first)) {
      return resolve(cwd, rel);
    }
    return candidate;
  };
  const resolvePath = async (path: string, readOnly = false) => {
    requireWorkspace();
    const boundRoot = currentBoundWorkspace();
    if (!boundRoot) {
      const absolute = resolveHomeInputPath(path);
      const root = !restricted && readOnly && isWithin(skillsDirectory, absolute) ? skillsDirectory : cwd;
      const target = (await resolveWorkspacePath(root, relative(root, absolute), true)).path;
      if (!readOnly) assertHomeWritable(target);
      return target;
    }
    if (isAbsolute(path)) {
      const resolved = resolve(path);
      if (!restricted && readOnly && isWithin(skillsDirectory, resolved)) {
        return (await resolveWorkspacePath(skillsDirectory, relative(skillsDirectory, resolved), true)).path;
      }
      if (isWithin(boundRoot, resolved)) {
        const target = (await resolveWorkspacePath(boundRoot, relative(boundRoot, resolved), true)).path;
        if (!readOnly) assertWritable(target);
        return target;
      }
      if (isWithin(cwd, resolved)) {
        const target = (await resolveWorkspacePath(cwd, relative(cwd, resolved), true)).path;
        if (!readOnly) assertHomeWritable(target);
        return target;
      }
      return (await resolveWorkspacePath(boundRoot, relative(boundRoot, resolved), true)).path;
    }
    const normalized = path.replaceAll("\\", "/").replace(/^(?:\.\/)+/, "");
    const first = normalized.split("/")[0] ?? "";
    if (/^\.\.\/(?:shared|assets|cd-[0-9a-f-]{36})(?:\/|$)/i.test(normalized)) {
      const clean = normalized.slice(3);
      const target = (await resolveWorkspacePath(cwd, clean, true)).path;
      if (!readOnly) assertHomeWritable(target);
      return target;
    }
    const target = (await resolveWorkspacePath(boundRoot, path, true)).path;
    if (readOnly && (first === "assets" || first === ".agent" || first === botSharedDirectory || isBotStoreId(first))) {
      const existsInBound = await stat(target).then(() => true, (err: NodeJS.ErrnoException) => {
        if (err.code === "ENOENT") return false;
        throw err;
      });
      if (!existsInBound) {
        const fallback = await resolveWorkspacePath(cwd, normalized, true).then(item => item.path, () => undefined);
        if (fallback) {
          const existsInHome = await stat(fallback).then(() => true, () => false);
          if (existsInHome) return fallback;
        }
      }
    }
    if (!readOnly) assertWritable(target);
    return target;
  };
  const withWritePaths = async (paths: string[], operation: (targets: string[]) => Promise<void>) => {
    const targets = await Promise.all(paths.map(path => resolvePath(path)));
    await withWorkspaceFileLock(targets, () => operation(targets));
  };
  const files: ToolFiles = {
    importImage: url => { requireWorkspace(); return importImage(cwd, url); },
    readFile: async (path, readOnly = false) => readFile(await resolvePath(path, readOnly)),
    access: async (path, readOnly = false) => access(await resolvePath(path, readOnly)),
    stat: async (path, readOnly = false) => stat(await resolvePath(path, readOnly)),
    readdir: async (path, readOnly = false) => readdir(await resolvePath(path, readOnly)),
    detectImageMimeType: async (path, readOnly = false) => {
      const target = await resolvePath(path, readOnly);
      return fileTools.detectSupportedImageMimeTypeFromFile(target);
    },
    writeFile: (path, content, exclusive = false) => withWritePaths([path], async ([target]) => {
      const workspaceSkillDir = join(cwd, "skill").toLowerCase();
      if (isWithin(workspaceSkillDir, target.toLowerCase()) && basename(target).toLowerCase() === "skill.md") {
        const textContent = typeof content === "string" ? content : Buffer.from(content).toString("utf8");
        try {
          const fmName = parseFrontmatter(textContent).frontmatter.name;
          if (typeof fmName === "string" && isKnownBuiltinPlugin("skill", fmName)) {
            throw Object.assign(new Error(`禁止在工作区创建与内置技能“${fmName}”同名的 SKILL.md`), { status: 403 });
          }
        } catch (err) {
          if (err && typeof err === "object" && "status" in err) throw err;
        }
      }
      await writeWorkspaceFile(target, content, exclusive);
    }),
    mkdir: async (path, recursive = false) => {
      const target = await resolvePath(path);
      // ACT: 递归创建已有目录无需修改，锁父目录会与 Agent 自己持有的会话文件锁冲突。
      if (recursive && (await stat(target).catch((error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return null;
        throw error;
      }))?.isDirectory()) return;
      await withWorkspaceFileLock([target], () => mkdir(target, { recursive }));
    },
    rename: (path, target) => withWritePaths([path, target], async ([source, destination]) => {
      const activeRoot = currentBotRoot();
      protectWorkspaceRoot(activeRoot, source);
      protectWorkspaceRoot(activeRoot, destination);
      protectWorkspaceRoot(cwd, source);
      protectWorkspaceRoot(cwd, destination);
      await renameWorkspaceFile(source, resolve(dirname(destination), basename(destination)));
    }),
    remove: (path, recursive = false) => withWritePaths([path], async ([target]) => {
      const activeRoot = currentBotRoot();
      protectWorkspaceRoot(activeRoot, target);
      protectWorkspaceRoot(cwd, target);
      if ((await lstat(target)).isDirectory() && !recursive) await rmdir(target);
      else await rm(target, { recursive });
    }),
    copyFile: (path, target, exclusive = false) => withWritePaths([path, target], async ([source, destination]) => {
      await copyFile(source, destination, exclusive ? constants.COPYFILE_EXCL : 0);
    }),
  };
  const musicTransport: MusicTaskTransport = {
    submit: (directory, request, signal) => submitDesktopMusic(directory, request, signal),
    async status(directory, taskId, signal) {
      const item = (await statusDesktopMusic(directory, [taskId], signal)).find(value => value.taskId === taskId);
      if (!item) throw new Error("音乐任务响应不完整");
      return item;
    },
    recover: (directory, taskId, signal) => recoverDesktopMusic(directory, taskId, signal),
  };
  const musicClient = createMusicClient(musicTransport);
  const dynamicRootTool = <TOptions, TTool extends { execute: (...args: never[]) => unknown }>(
    initialDirectory: string,
    factory: (directory: string, options?: TOptions) => TTool,
    options?: TOptions,
  ): TTool => {
    const cache = new Map<string, TTool>();
    const getTool = (directory: string) => {
      let cached = cache.get(directory);
      if (!cached) {
        cached = factory(directory, options);
        cache.set(directory, cached);
      }
      return cached;
    };
    const base = getTool(initialDirectory);
    if (typeof botWorkspace !== "function") return base;
    return {
      ...base,
      execute: ((...args: Parameters<TTool["execute"]>) => getTool(currentBotRoot()).execute(...args)) as TTool["execute"],
    };
  };
  const skillContext = workspaceAvailable ? (restricted ? createRestrictedSkillContext(cwd) : createSkillContext(cwd)) : undefined;
  return {
    get cwd() { return currentBotRoot(); },
    config, files, resolvePath, writeFile: files.writeFile, canvas, question,
    skills: skillContext, assets: workspaceAvailable && !restricted ? createAssetContext(cwd, assertWritable) : undefined,
    pluginBuilder: workspaceAvailable && !restricted
      ? createPluginBuilderContext({
          getCwd: () => currentBotRoot(),
          skillWorkspaceRoot: cwd,
          files,
          skills: skillContext,
          localClient,
          onPluginInstalled,
        })
      : undefined,
    // 浏览器插件在受限回合直接不注册；上下文也不暴露浏览器运行时，避免其他插件绕过。
    browser: restricted ? undefined : createBrowserContext(cwd),
    asr: {
      async transcribe(path, options = {}) {
        requireWorkspace();
        options.signal?.throwIfAborted();
        const source = await resolvePath(path, true);
        const file = await lstat(source);
        if (!file.isFile()) throw new Error("请选择支持的音频文件");
        if (!file.size || file.size > 100 * 1024 * 1024) throw new Error("音频不能为空且不能超过 100 MB");
        const status = await u.audioTranscription.getStatus(undefined, options.lang);
        options.signal?.throwIfAborted();
        if (status.supported) return u.audioTranscription.transcribe(source, options.lang, options.signal);
        if (status.browserFallback && canvas && canvas.id !== "mcp") {
          const args = asrRequestSchema.parse({ path: relative(cwd, source).replaceAll("\\", "/"), lang: options.lang });
          const result = await canvas.call({ name: "transcribeAudio", args }, options.signal);
          if (typeof result !== "string") throw new Error("语音识别返回了无效的文本");
          return result;
        }
        throw new Error(status.reason || "本机音频转写未就绪");
      },
    },
    ffmpeg: signal => {
      requireWorkspace();
      // 原始滤镜与参数可读写共享目录以外的文件（P1-3）；受限设备只开放工作区内的文件与媒体生成能力。
      if (restricted) throw Object.assign(new Error("共享连接不能执行 FFmpeg"), { status: 403 });
      return createWorkspaceFfmpeg(currentBotRoot(), signal);
    },
    media: workspaceAvailable ? (isNativeMediaManaged()
      ? createNativeMediaContext({ cwd, restricted, isOwner: localClient })
      : {
      listModels: async () => {
        const project = await readDesktopManifestAllowOffline(cwd);
        const session = await desktopProjectSession(project);
        return listDesktopMediaModels(session?.tenant);
      },
      getStatus: async (requestId, signal) => {
        const project = await readDesktopManifestAllowOffline(cwd);
        await desktopProjectSession(project);
        return (await statusDesktopMedia(cwd, [requestId], signal))[0] ?? { taskId: requestId };
      },
      generateImage: (request, signal, requestId) => generateDesktopMedia(cwd, "image", request, signal, requestId),
      generateVideo: (request, signal, requestId) => generateDesktopMedia(cwd, "video", request, signal, requestId),
      generateAudio: (request, signal, requestId) => generateDesktopMedia(cwd, "audio", request, signal, requestId),
      music: {
        submit: (request, signal) => musicTransport.submit(cwd, request, signal ?? AbortSignal.timeout(30000)),
        status: (taskId, signal) => musicTransport.status(cwd, taskId, signal ?? AbortSignal.timeout(30000)),
        recover: (taskId, signal) => musicClient.recover(cwd, taskId, signal),
        stop: (taskId, signal) => cancelDesktopMedia(cwd, [taskId], signal ?? AbortSignal.timeout(10000)),
        source: (action, input, signal) => musicRequest(cwd, action, input, signal),
      },
    }) : undefined,
    sdk: {
      defineTool: fileTools.defineTool,
      createWriteToolDefinition: (directory, options) => dynamicRootTool(directory, fileTools.createWriteToolDefinition, options),
      createEditToolDefinition: (directory, options) => dynamicRootTool(directory, fileTools.createEditToolDefinition, options),
      createLsToolDefinition: (directory, options) => dynamicRootTool(directory, fileTools.createLsToolDefinition, options),
      createReadToolDefinition: (directory, options) => {
        const buildRead = (targetDir: string) => {
          const operations = options?.operations ?? {
            readFile: (path: string) => files.readFile(path, true),
            access: (path: string) => files.access(path, true),
            detectImageMimeType: (path: string) => files.detectImageMimeType(path, true),
          };
          const tool = fileTools.createReadToolDefinition(targetDir, { ...options, operations: {
            ...operations,
            readFile: async path => readDocument(path, await operations.readFile(path)),
          } });
          return { ...tool, description: `${tool.description}\nHTML, Markdown, JSON, XML, config and code files are read as-is; Office, OpenDocument, RTF, EPUB, CSV and PDF are converted to Markdown locally. offset/limit apply to the converted lines. Scanned PDFs need OCR first.` };
        };
        return dynamicRootTool(directory, buildRead);
      },
      detectSupportedImageMimeTypeFromFile: path => files.detectImageMimeType(path, true),
    },
  };
}

export type AgentToolDefinition = HostToolDefinition & { pluginName?: string };

export type AgentToolsOptions = {
  workspaceAvailable?: boolean;
  mainMailbox?: ToolContext["mainMailbox"];
  modelId?: string;
  thinkingLevel?: ThinkingLevel;
  localClient?: boolean;
  // 设备互联、接力页面及其保存的例行任务；只由服务端按请求来源显式传入。
  restricted?: boolean;
  connectionId?: string;
  // 已由原生插件宿主接管的插件，本进程跳过装配；nativePluginsAll 为真时跳过全部工具插件。
  nativePlugins?: readonly string[];
  nativePluginsAll?: boolean;
  botWorkspace?: string | (() => string | undefined);
  callDocument?: (directory: string, name: string, args: Record<string, unknown>, signal?: AbortSignal) => Promise<unknown>;
  wrapTeamTools?: (tools: HostToolDefinition[], context?: { isBuiltinTeam?: boolean }) => HostToolDefinition[];
  onPluginInstalled?: (installed: { kind: "tool" | "skill"; name: string; skillScope?: PluginBuilderSkillScope }) => Promise<void>;
};

// 并行子任务、群聊成员与对外 MCP 会同时装配插件工具；文件锁占用时直接报 EBUSY，同一进程内先按工具文件排队。
// 卸载、修改工具文件仍走原文件锁，装配期间照常拒绝。
const pendingToolLoads = new Map<string, Promise<void>>();
function withToolLoadLock<T>(path: string, action: () => Promise<T>): Promise<T> {
  const run = (pendingToolLoads.get(path) ?? Promise.resolve()).then(() => withWorkspaceFileLock([path], action));
  const tail = run.then(() => {}, () => {});
  pendingToolLoads.set(path, tail);
  void tail.then(() => { if (pendingToolLoads.get(path) === tail) pendingToolLoads.delete(path); });
  return run;
}

export async function createAgentTools(
  cwd: string, canvas?: CanvasContext, question?: QuestionContext, includeMcp = true, protectedPaths: string[] = [], botStoreId?: string,
  agentOptions: AgentToolsOptions = {},
): Promise<AgentToolDefinition[]> {
  // 只按服务端显式标记判断；QQ 主人等 localClient=false 的既有来源不因此失去插件工具。
  const restricted = agentOptions.restricted === true;
  const localClient = restricted ? false : agentOptions.localClient ?? true;
  const context = createAgentToolContext(
    cwd, {}, canvas, question, agentOptions.workspaceAvailable ?? true, protectedPaths, botStoreId, agentOptions.botWorkspace, restricted, localClient, agentOptions.onPluginInstalled,
  );
  const tools: AgentToolDefinition[] = [];
  const names = new Set<string>();
  const register = (tool: AgentToolDefinition) => {
    for (const definition of restricted ? restrictAgentTools([tool]) : [tool]) {
      if (names.has(definition.name)) throw new Error(t`工具名称重复：${definition.name}`);
      names.add(definition.name);
      tools.push(definition);
    }
  };
  const skipPlugins = agentOptions.nativePluginsAll === true || isNativePluginsManaged();
  if (!skipPlugins) for (const item of await listTools()) {
    if (!item.enabled || agentOptions.nativePlugins?.includes(item.name) || (restricted && isRestrictedToolPlugin(item.name))) continue;
    if (item.loadError) throw new Error(`${item.displayName}：${item.loadError}`);
    await withToolLoadLock(resolve(toolsDirectory, `${item.name}.tool.js`), async () => {
      const disabled = await lstat(resolve(toolsDirectory, `${item.name}.disabled`)).catch((error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return null;
        throw error;
      });
      if (disabled) return;
      const { plugin, metadata } = await loadTool(item.name);
      const lifecycleSignal = getToolLifecycleSignal(item.name);
      const config = validateToolConfig(plugin, getToolConfig(metadata));
      const definitions = await plugin.createTools({ ...context, config, dataDirectory: await toolDataDirectory(item.name),
        ...(item.name === "mailbox" && agentOptions.mainMailbox ? { mainMailbox: agentOptions.mainMailbox } : {}) });
      for (const [index, tool] of definitions.entries()) {
        if (!tool.name || typeof tool.execute !== "function") throw new Error(t`${item.displayName} 返回了无效的工具`);
        register({
          ...tool,
          pluginName: item.name,
          async execute(toolCallId, params, signal, onUpdate, ctx) {
            await assertToolActive(item.name, lifecycleSignal, item.displayName);
            const combinedSignal = signal ? AbortSignal.any([signal, lifecycleSignal]) : lifecycleSignal;
            return tool.execute(toolCallId, params, combinedSignal, onUpdate, ctx);
          },
          // 插件级说明随工具规则写进工具定义，只挂在插件的第一个工具上，避免每个工具重复一遍。
          promptGuidelines: [
            ...(index === 0 && metadata.prompt ? [metadata.prompt] : []),
            ...(tool.promptGuidelines ?? []),
          ],
        });
      }
    });
  }
  register({
    name: "runtimeInfo",
    label: "当前时间与运行环境",
    description: "Return the current local date and time, weekday, time zone, UTC offset and operating system. Call it whenever an answer depends on today's date, the current time or the platform.",
    parameters: { type: "object", properties: {}, additionalProperties: false },
    executionMode: "parallel",
    async execute() {
      const now = new Date();
      const offset = -now.getTimezoneOffset();
      const info = {
        localTime: now.toLocaleString("sv-SE"),
        weekday: now.toLocaleDateString("en-US", { weekday: "long" }),
        timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone,
        utcOffset: `${offset >= 0 ? "+" : "-"}${String(Math.floor(Math.abs(offset) / 60)).padStart(2, "0")}:${String(Math.abs(offset) % 60).padStart(2, "0")}`,
        utc: now.toISOString(),
        platform: getRuntimePlatform().os,
      };
      return { content: [{ type: "text", text: JSON.stringify(info) }], details: info };
    },
  });
  register({
    name: "workspaceFiles",
    label: "工作区文件与二进制传输",
    description: "List, create directories in, rename or delete workspace files. readBinary/writeBinary transfer media up to 20 MB as base64; writes do not overwrite by default. Use the enabled file tools for text reads and writes; change open workbenches or documents only through their dedicated tools.",
    parameters: z.toJSONSchema(workspaceFilesSchema, { io: "input", target: "draft-07" }),
    executionMode: "sequential",
    async execute(toolCallId, params, signal) {
      void toolCallId;
      const result = await executeWorkspaceFiles(cwd, context, params, signal);
      return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
    },
  });
  for (const [name, schema] of Object.entries(documentToolSchemas)) {
    if (botStoreId && !agentOptions.callDocument) continue;
    const botSchema = schema.extend({ directory: z.string().min(1).max(4096).describe("Absolute path of the target project, from listProjects directory") });
    register({
      name,
      label: name === "getDocument" ? "读取当前文档" : name === "openDocument" ? "打开文档" : name === "writeDocument" ? "保存当前文档" : "切换工作区面板",
      description: documentToolDescriptions[name as keyof typeof documentToolSchemas],
      parameters: z.toJSONSchema(botStoreId ? botSchema : schema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(toolCallId, params, signal) {
        void toolCallId;
        let result: unknown;
        if (botStoreId) {
          const { directory, ...args } = botSchema.parse(params);
          result = await agentOptions.callDocument!(directory, name, args, signal);
        } else {
          const args = schema.parse(params);
          const connection = u.mcpControl.getConnection(agentOptions.connectionId, cwd);
          if (!connection) throw new Error("请先打开 Coda Bot 桌面或网页");
          result = await u.mcpControl.callControl(connection.id, name, args, signal ?? new AbortController().signal, cwd);
        }
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    });
  }
  for (const tool of u.mcpOperations.createAppOperationTools(() => cwd, restricted ? false : agentOptions.localClient ?? true, restricted)) register(toHostToolDefinition(tool));
  if (includeMcp && !restricted) {
    for (const tool of await createMcpAgentTools(botStoreId ? "coda" : "work")) register(toHostToolDefinition(tool));
  }
  const defaultModel = agentOptions.modelId ? { modelId: agentOptions.modelId, thinkingLevel: agentOptions.thinkingLevel } : undefined;
  register(await createRunTeamTool({
    cwd, getTools: () => tools.filter(tool => tool.name !== "mailbox"), canvas, protectedPaths, botStoreId, defaultModel, wrapTools: agentOptions.wrapTeamTools,
  }));
  return tools;
}
