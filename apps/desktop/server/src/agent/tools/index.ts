import { t } from "@/lib/i18n";
import { createMusicClient, type MusicTaskTransport } from "@coda/media/client";
import { cancelDesktopMedia, generateDesktopMedia, listDesktopMediaModels, recoverDesktopMusic, statusDesktopMusic, submitDesktopMusic } from "@/utils/desktop/media";
import { desktopProjectSession, readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";
import { musicRequest } from "@/utils/desktop/music";
import { createWorkspaceFfmpeg } from "@/utils/ffmpeg";
import { createBrowserContext } from "@/utils/browser";
import { importImage } from "@/utils/workspace/chatImages";
import { basename, dirname, join, relative, resolve } from "node:path";
import { access, constants, copyFile, lstat, mkdir, readFile, readdir, rm, rmdir, stat, withFileAccess } from "@coda/file";
import { botSharedDirectory, isBotStoreId } from "@coda/bot";
import {
  defineTool, createReadToolDefinition, createWriteToolDefinition, createEditToolDefinition, createLsToolDefinition,
  detectSupportedImageMimeTypeFromFile, type ToolDefinition,
} from "@earendil-works/pi-coding-agent";
import type { CanvasContext, QuestionContext, ToolContext, ToolFiles } from "@coda/tools-scaffold/runtime";
import { asrRequestSchema } from "@coda/tools-scaffold/runtime";
import conf from "@/utils/conf";
import { isWithin, resolveWorkspacePath, writeWorkspaceFile, renameWorkspaceFile, lockWorkspaceFiles, protectWorkspaceRoot } from "@/utils/workspace/files";
import { getToolConfig, listTools, loadTool, toolDataDirectory, toolsDirectory, validateToolConfig } from "@/utils/plugins/tools";
import { createSkillContext } from "@/agent/skills";
import { createAssetContext } from "@/agent/assets";
import { readDocument } from "@/utils/documents";
import { createMcpAgentTools } from "@/utils/mcp/servers";

// protectedPaths：宿主的内部文件或目录（如 bot 的会话与登记），工具只能读取不能修改。
// botStoreId：Coda 模式下当前 bot 的专属子目录名（cd-<uuid>），平时默认读写自己的子目录，允许读写 shared/ 与只读其他 Coda 的 cd-<uuid>/。
export function createAgentToolContext(
  cwd: string, config: Record<string, unknown> = {}, canvas?: CanvasContext, question?: QuestionContext, workspaceAvailable = true, protectedPaths: string[] = [],
  botStoreId?: string,
): ToolContext {
  const skillsDirectory = join(dirname(conf.path), "skills");
  const botRoot = botStoreId ? join(cwd, botStoreId) : cwd;
  const requireWorkspace = () => { if (!workspaceAvailable) throw new Error("此对话未提供工作目录，无法使用文件或媒体操作"); };
  // 大小写不敏感的文件系统上换个大小写也是同一个文件，统一按小写比较。
  const assertWritable = (target: string) => {
    if (protectedPaths.some(item => isWithin(item.toLowerCase(), target.toLowerCase()))) {
      throw Object.assign(new Error("这是内部文件，不能修改"), { status: 403 });
    }
  };
  const resolveInputPath = (path: string) => {
    if (!botStoreId) return resolve(cwd, path);
    const candidate = resolve(botRoot, path);
    const rel = isWithin(botRoot, candidate) ? relative(botRoot, candidate) : "";
    const first = rel.split(/[\\/]/)[0] ?? "";
    if (first === botSharedDirectory || first === "assets" || first === "skill" || isBotStoreId(first)) {
      return resolve(cwd, rel);
    }
    return candidate;
  };
  const resolvePath = async (path: string, readOnly = false) => {
    requireWorkspace();
    const absolute = resolveInputPath(path);
    const root = readOnly && isWithin(skillsDirectory, absolute) ? skillsDirectory : cwd;
    const target = (await resolveWorkspacePath(root, relative(root, absolute), true)).path;
    if (!readOnly) {
      assertWritable(target);
      if (botStoreId) {
        const top = relative(cwd, target).split(/[\\/]/)[0] ?? "";
        if (isBotStoreId(top) && top.toLowerCase() !== botStoreId.toLowerCase()) {
          throw Object.assign(new Error("不能直接修改其他 Coda 的专属文件夹，请写入你自己的文件夹、shared/ 共享目录，或用 copyBotFile 复制过来"), { status: 403 });
        }
        if (top.toLowerCase() !== botStoreId.toLowerCase() && top !== botSharedDirectory && top !== "assets" && top !== "skill") {
          throw Object.assign(new Error(`请将文件保存在你自己的专属目录（${botStoreId}/）或共享目录（${botSharedDirectory}/）中`), { status: 403 });
        }
      }
    }
    return target;
  };
  const withWritePaths = async (paths: string[], operation: (targets: string[]) => Promise<void>) => {
    const targets = await Promise.all(paths.map(path => resolvePath(path)));
    const release = lockWorkspaceFiles(targets);
    try { await operation(targets); }
    finally { release(); }
  };
  const files: ToolFiles = {
    importImage: url => { requireWorkspace(); return importImage(cwd, url); },
    readFile: async (path, readOnly = false) => readFile(await resolvePath(path, readOnly)),
    access: async (path, readOnly = false) => access(await resolvePath(path, readOnly)),
    stat: async (path, readOnly = false) => stat(await resolvePath(path, readOnly)),
    readdir: async (path, readOnly = false) => readdir(await resolvePath(path, readOnly)),
    detectImageMimeType: async (path, readOnly = false) => {
      const target = await resolvePath(path, readOnly);
      return withFileAccess([target], "read", () => detectSupportedImageMimeTypeFromFile(target));
    },
    writeFile: (path, content, exclusive = false) => withWritePaths([path], async ([target]) => {
      await writeWorkspaceFile(target, content, exclusive);
    }),
    mkdir: async (path, recursive = false) => {
      const target = await resolvePath(path);
      // ACT: 递归创建已有目录无需修改，锁父目录会与 Agent 自己持有的会话文件锁冲突。
      if (recursive && (await stat(target).catch((error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return null;
        throw error;
      }))?.isDirectory()) return;
      const release = lockWorkspaceFiles([target]);
      try { await mkdir(target, { recursive }); }
      finally { release(); }
    },
    rename: (path, target) => withWritePaths([path, target], async ([source, destination]) => {
      protectWorkspaceRoot(botRoot, source);
      protectWorkspaceRoot(botRoot, destination);
      protectWorkspaceRoot(cwd, source);
      protectWorkspaceRoot(cwd, destination);
      await renameWorkspaceFile(source, resolve(dirname(destination), basename(destination)));
    }),
    remove: (path, recursive = false) => withWritePaths([path], async ([target]) => {
      protectWorkspaceRoot(botRoot, target);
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
  return {
    cwd: botRoot, config, files, resolvePath, writeFile: files.writeFile, canvas, question,
    skills: workspaceAvailable ? createSkillContext(cwd) : undefined, assets: workspaceAvailable ? createAssetContext(cwd, assertWritable) : undefined,
    browser: createBrowserContext(cwd),
    asr: {
      async transcribe(path, options = {}) {
        requireWorkspace();
        options.signal?.throwIfAborted();
        if (!canvas) throw new Error("当前对话未连接工作台，无法执行音频转写");
        const source = await resolvePath(path);
        const args = asrRequestSchema.parse({ path: relative(cwd, source).replaceAll("\\", "/"), lang: options.lang });
        options.signal?.throwIfAborted();
        const result = await canvas.call({ name: "transcribeAudio", args }, options.signal);
        if (typeof result !== "string") throw new Error("语音识别返回了无效的文本");
        return result;
      },
    },
    ffmpeg: signal => { requireWorkspace(); return createWorkspaceFfmpeg(cwd, signal); },
    media: workspaceAvailable ? {
      listModels: async () => {
        const project = await readDesktopManifestAllowOffline(cwd);
        const session = await desktopProjectSession(project);
        return listDesktopMediaModels(session?.tenant);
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
    } : undefined,
    sdk: {
      defineTool, createWriteToolDefinition, createEditToolDefinition, createLsToolDefinition,
      createReadToolDefinition: (directory, options) => {
        const operations = options?.operations ?? {
          readFile: (path: string) => files.readFile(path, true),
          access: (path: string) => files.access(path, true),
          detectImageMimeType: (path: string) => files.detectImageMimeType(path, true),
        };
        const tool = createReadToolDefinition(directory, { ...options, operations: {
          ...operations,
          readFile: async path => readDocument(path, await operations.readFile(path)),
        } });
        return { ...tool, description: `${tool.description}\nHTML、Markdown、JSON、XML、配置和代码文件读取原文；Office、OpenDocument、RTF、EPUB、CSV、PDF 在本地解析为 Markdown。offset/limit 对应读取后的行。扫描 PDF 需要先做 OCR。` };
      },
      detectSupportedImageMimeTypeFromFile: path => files.detectImageMimeType(path, true),
    },
  };
}

export type AgentToolDefinition = ToolDefinition & { pluginName?: string };

export async function createAgentTools(
  cwd: string, canvas?: CanvasContext, question?: QuestionContext, includeMcp = true, protectedPaths: string[] = [], botStoreId?: string,
): Promise<AgentToolDefinition[]> {
  const tools: AgentToolDefinition[] = [];
  const names = new Set<string>();
  const context = createAgentToolContext(cwd, {}, canvas, question, true, protectedPaths, botStoreId);
  for (const item of await listTools()) {
    if (!item.enabled) continue;
    if (item.loadError) throw new Error(`${item.displayName}：${item.loadError}`);
    const release = lockWorkspaceFiles([resolve(toolsDirectory, `${item.name}.tool.js`)]);
    try {
      const disabled = await lstat(resolve(toolsDirectory, `${item.name}.disabled`)).catch((error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return null;
        throw error;
      });
      if (disabled) continue;
      const { plugin, metadata } = await loadTool(item.name);
      const config = validateToolConfig(plugin, getToolConfig(metadata));
      const definitions = await plugin.createTools({ ...context, config, dataDirectory: await toolDataDirectory(item.name) });
      for (const tool of definitions) {
        if (!tool.name || typeof tool.execute !== "function") throw new Error(t`${item.displayName} 返回了无效的工具`);
        if (names.has(tool.name)) throw new Error(t`工具名称重复：${tool.name}`);
        names.add(tool.name);
        tools.push({
          ...tool,
          pluginName: item.name,
          promptGuidelines: [
            ...(metadata.prompt ? [metadata.prompt] : []),
            ...(tool.promptGuidelines ?? []),
          ],
        });
      }
    } finally { release(); }
  }
  if (includeMcp) tools.push(...await createMcpAgentTools());
  return tools;
}
