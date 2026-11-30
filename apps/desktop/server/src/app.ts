import logger from "morgan";
import express from "express";
import cors from "cors";
import { resolve } from "node:path";
import { readdir } from "@coda/file";
import type { Request, Response, NextFunction } from "express";
import type { DesktopRuntime } from "@coda/contracts/desktop";
import buildRoute from "@/core";
import { errorFromCause } from "@/lib/responseFormat";
import desktopRequest from "@/lib/desktop";
import { getRuntimePlatform } from "@/lib/platform";
import initializePlugins from "@/utils/plugins/initialize";
import { languageRequest, resolveRequestLocale, runWithLocale, setLocaleFallback, translateError, translateMessage } from "@/lib/i18n";
import { detectLocale, normalizeLocale } from "@coda/i18n";

export async function createApp({
  webRoot,
  appVersion = "",
  dataDirectory,
  toolsRoot,
  nodesRoot,
  extRoot,
  skillsRoot,
  agentsRoot,
  modulesRoot,
  pluginRevision,
  nativeRoutes,
}: {
  webRoot: string;
  appVersion?: string;
  dataDirectory?: string;
  toolsRoot?: string;
  nodesRoot?: string;
  extRoot?: string;
  skillsRoot?: string;
  agentsRoot?: string;
  modulesRoot?: string;
  pluginRevision?: string;
  nativeRoutes?: {
    relayControlToken: string;
    owns(method: string, path: string): Promise<boolean>;
    handle(req: Request, res: Response, source: { kind: "local" } | { kind: "relay" | "paired"; scope: string }): Promise<void>;
  };
}) {
  // conf 由下方的路由动态加载，必须先确定整个进程共用的数据目录。
  if (dataDirectory) process.env.CODA_DATA_DIR = resolve(dataDirectory);
  const { default: conf } = await import("@/utils/conf");
  setLocaleFallback(() => normalizeLocale((conf.get("settings", {}).ui as { language?: unknown } | undefined)?.language)
    ?? detectLocale([Intl.DateTimeFormat().resolvedOptions().locale]));
  // N2-E / N5-B 前置：桌面端（存在 nativeRoutes）的内置工具（toolsV2）、节点、扩展、技能与团队随包同步已全部由 Rust 宿主启动时执行，
  // 此处 Bun 侧同步仅保留给 Android（不传 nativeRoutes）。
  if (!nativeRoutes && dataDirectory && (toolsRoot || nodesRoot || extRoot)) {
    const [{ default: initializeBundled }, { optionalBundledTools, retiredBundledTools }, { parseToolMetadata }, { parseExtMetadata, parseNodeMetadata }] = await Promise.all([
      import("@/utils/plugins/initializeBundled"), import("@/utils/plugins/tools"), import("@coda/tools-scaffold/runtime"), import("@coda/server-kit/plugins"),
    ]);
    const revision = pluginRevision;
    await Promise.all([
      toolsRoot && initializeBundled({ targetDirectory: resolve(dataDirectory, "tools"), sourceDirectory: toolsRoot, pattern: /^[a-z][a-zA-Z0-9]*\.tool\.js$/,
        suffix: ".tool.js", version: (source, name) => parseToolMetadata(source, name).version, revision, disabledOnFirstInstall: ["fishPet"], skipDefaultInstall: [...optionalBundledTools], retiredBundled: [...retiredBundledTools] }),
      nodesRoot && initializeBundled({ targetDirectory: resolve(dataDirectory, "nodes"), sourceDirectory: nodesRoot, pattern: /^[a-z][a-zA-Z0-9]*\.umd\.js$/,
        suffix: ".umd.js", version: (source, name) => parseNodeMetadata(source, name).version, revision }),
      extRoot && initializeBundled({ targetDirectory: resolve(dataDirectory, "ext"), sourceDirectory: extRoot, pattern: /^ext-[a-z][a-zA-Z0-9]*\.umd\.js$/,
        suffix: ".umd.js", version: (source, name) => parseExtMetadata(source, name).version, revision }),
    ]);
  }
  // ACT: 技能和团队只补首次安装，保留用户修改（桌面端已由 Rust 宿主同步，此处仅为 Android 保留）。
  if (!nativeRoutes && dataDirectory && skillsRoot) await initializePlugins(resolve(dataDirectory, "skills"), skillsRoot);
  if (!nativeRoutes && dataDirectory && agentsRoot) await initializePlugins(resolve(dataDirectory, "agents"), agentsRoot);
  // N2-E：桌面端已由 Rust ModuleRuntime 接管受限 v2 模块并停用旧 unrestricted 模块，此初始化仅保留给 Android。
  if (!nativeRoutes && dataDirectory && modulesRoot) {
    const { initialize } = await import("@/utils/modules");
    await initialize(modulesRoot).catch(error => console.error("独立模块初始化失败", error));
  }
  const app = express();
  app.locals.appVersion = appVersion;
  // N3 / N5-B 前置：桌面端工作台与对外 MCP 全由 Rust 宿主管理，不再初始化 Bun 工作台缓存（仅为 Android 保留）。
  if (!nativeRoutes) {
    const [{ configureWorkbench }, { reloadMcpRuntime }] = await Promise.all([import("@/utils/workbench"), import("@/utils/mcp/runtime")]);
    configureWorkbench({ appVersion, onChange: reloadMcpRuntime });
  }
  app.locals.toolsRoot = toolsRoot;
  app.locals.pluginRevision = pluginRevision;
  const { setDesktopRuntime } = await import("@/utils/audioTranscription");
  setDesktopRuntime(() => app.locals.desktop as DesktopRuntime | undefined);
  // ACT: 内置身份取自当前发行包的目录，不依赖作者或安装记录；更新后的同名插件仍属于内置插件。
  app.locals.builtinPlugins = Object.fromEntries(await Promise.all(
    Object.entries({ tool: toolsRoot, node: nodesRoot, ext: extRoot, skill: skillsRoot, agent: agentsRoot }).map(async ([type, root]) => {
      const entries = root ? await readdir(root, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return [];
        throw error;
      }) : [];
      const pattern = type === "tool" ? /^[a-z][a-zA-Z0-9]*\.tool\.js$/ : type === "ext" ? /^ext-[a-z][a-zA-Z0-9]*\.umd\.js$/ : /^[a-z][a-zA-Z0-9]*\.umd\.js$/;
      const names = entries.filter(entry => type === "skill" || type === "agent" ? entry.isDirectory() : entry.isFile() && pattern.test(entry.name))
        .map(entry => entry.isDirectory() ? entry.name : entry.name.replace(/\.(?:tool|umd)\.js$/, ""));
      return [type, new Set(names)];
    }),
  ));
  const { runWithAgentPluginGuard, setRuntimeBuiltinPlugins } = await import("@/utils/plugins/builtins");
  setRuntimeBuiltinPlugins(app.locals.builtinPlugins, {
    tool: toolsRoot,
    node: nodesRoot,
    ext: extRoot,
    skill: skillsRoot,
    agent: agentsRoot,
  });

  if (getRuntimePlatform().development) {
    await buildRoute();
    app.use(logger("dev"));
  }
  app.use(languageRequest);
  const { default: restrictedDevice, restrictedDeviceWorkspace } = await import("@/lib/restrictedDevice");
  app.use(restrictedDevice);
  app.use(cors());
  const { assertAssetRequest } = await import("@/utils/workspace");
  app.use("/api/assets", (req, _res, next) => {
    assertAssetRequest(req);
    next();
  });
  app.use("/a2a", express.json({ limit: "2mb" }));
  app.use("/api/workspaces/files/write", (req, res, next) => {
    const audioResult = req.query.purpose === "audioResult" && req.query.exclusive === "true" && typeof req.query.path === "string" && /^assets\/[0-9a-f-]{36}\/audio\.(mp3|wav|flac|aac|m4a|ogg|opus)$/.test(req.query.path);
    return express.raw({ type: "application/octet-stream", limit: audioResult ? "128mb" : "100mb" })(req, res, next);
  });
  app.use("/api/assets/save", express.raw({ type: "application/octet-stream", limit: "100mb" }));
  app.use(express.json({ limit: "100mb" }));
  app.use(express.urlencoded({ extended: true, limit: "100mb" }));
  app.use(restrictedDeviceWorkspace);
  app.use((req, _res, next) => {
    if (req.get("x-coda-agent-operation") === "1") return runWithAgentPluginGuard(() => next());
    next();
  });
  app.use("/api/desktop", desktopRequest);

  // ACT: 桌面上账号、供应商、接力控制与工作区占用路由已由原生接管（下面的中间件排在 router 前，同名的 Bun 处理器到不了）；
  // routes/desktop/{account,providers,relay}、routes/workspaces/lease 及其独占代码只为不传 nativeRoutes 的 Android 保留，N1-H/N5-C 删除。
  // 全局素材、工作区文件与工程目录（routes/assets、routes/workspaces/{check,clone,list,files,projects}）同样由原生接管，
  // 这些 Bun 处理器也只为 Android 保留，N1-H/N5-C 删除。
  // N4-F 音乐目录、伙伴连接、上传、网易云取词与歌词静态资源（routes/ai/music 全部 14 条）同样由原生接管，
  // 同名 Bun 处理器只为 Android 保留，N1-H/N5-C 删除。
  // 外壳交互、更新与工作台路由（routes/desktop/{activate,clipboard,devtools,musicPulse,openUrl,ready,saveFile,selectDirectory,selectSaveFile,update}、
  // routes/workbench/{files,install,remove,state}、routes/workspaces/selectDirectory）同样由原生接管，
  // 这些 Bun 处理器只为 Android 保留，N1-H/N5-C 删除。
  // N4-D：设置与个性化（routes/settings/*、routes/audioTranscription/config.ts）同样已由原生接管，这些文件与 utils/conf、restrictedSettings、personalization 的 Bun 实现为 Android 保留；
  // 桌面上 settings.json 的写入以 Rust 为主，本进程的 conf 变更持有同一把跨进程锁（见 utils/conf）。
  // N4-I：桌面端缺省由 Rust NativeLink 接管 6 条 routes/mobileLink/*、2 条接力路由与三路入站转发，
  // 同名 Bun 路由与 utils/mobileLink 运行时仅为 Android 保留，N1-H/N5-C 清理。
  // N4-E2：FFmpeg 工具进程与下载（routes/ffmpeg/{cancel,download,events,execute,progress,status}）及工作区音频转写
  // （routes/workspaces/audio/{capabilities,transcribe}）8 条路由已由原生接管，同名 Bun 处理器为 Android 保留，N1-H/N5-C 删除。
  // N4-E1：桌面端缺省由 Rust 原生接管 10 条 routes/ai/{generate,models,media/*} 与 routes/usage/daily，
  // 与插件 MediaTasks 共用唯一媒体任务引擎（`.coda/tasks.json` 单一写者）；同名 Bun 路由与 media.ts 仅保留给 Android，N1-H/N5-C 删除。
  // N4-G3：桌面端缺省由 Rust 原生接管 19 条 routes/{agents,skills}/*，团队与技能文件读写及 A2A 凭据收归 Rust 单一写者，
  // 远端 A2A 团队调用已原生化；同名 Bun 路由仅保留给 Android，N1-H/N5-C 删除。
  // N4-G2：桌面端缺省由 Rust 原生接管全部 Bot 本体路由（14 条管理路由 + N1 既有 4 条 /api/bot、state、list、workbenchResult），
  // bots.json 与例行任务调度收敛为 Rust 单一写者与单一时钟；同名 Bun 路由与本地写路径仅保留给 Android，N1-H/N5-C 删除。
  // N3 / N4-H2：桌面端缺省由 Rust 原生接管对外 `/mcp`、13 条 routes/mcp/*（管理、状态/技能、页面控制）、
  // N3-A 外部 MCP 客户端、N3-C/D 原生工具注册与页面控制，并锁定 SettingsStore 对 mcpServers/mcpBundles 单一写者；
  // 同名 Bun 路由、`/mcp` 路由器与外部 MCP 客户端仅为 Android 保留，N1-H/N5-C 删除。
  // N2-E / N4-H1 / N2-B2：桌面端缺省由 Rust 原生接管全部插件宿主/服务桥/执行器/安装器/后台实例、22 条 routes/{tools,nodes,ext}/*、
  // routes/plugins/export、routes/desktop/plugins/install、3 条 routes/modules/*（受限 v2）与 2 条 routes/browser/{input,stream}，
  // 并锁定 toolConfigs/nodeConfigs/extConfigs 单一写者与停用 v1 工具插件；同名 Bun 路由与插件运行时仅为 Android 保留，N1-H/N5-C 删除。
  // N4-G1：桌面端缺省由 Rust 原生接管全部 16 条 Work 回合与 singleAgent 路由：13 条由 N1 NativeDispatch 接管（routes/agent.ts、
  // routes/agent/{answer,canvasResult,create,get,list,message,rename}.ts、routes/singleAgent/{answer,control,create,run,toolResult}.ts），
  // 3 条由 ControlRoutes::Agent 接管（routes/agent/{mentionSource,skills}.ts、routes/desktop/convertHistories.ts）；
  // 同名 Bun 处理器只为 Android 保留，N1-H/N5-C 删除。
  if (nativeRoutes) {
    const { nativeRequestSource } = await import("@/utils/mobileLink");
    const { assertAppRequest, getAppOrigin } = await import("@/utils/mcp/control");
    const { isMobileLinkRequest } = await import("@/utils/mobileLink");
    app.use(async (req, res, next) => {
      if (!/^\/api\//i.test(req.path) || !await nativeRoutes.owns(req.method, req.path)) return next();
      // 与旧处理器一致：素材只核对页面来源（上面的 assertAssetRequest）；日文歌词词典为静态公开包，不要求工作区头；
      // 设备连接的工作区读写、音频转写、音乐、AI/媒体、团队/技能与浏览器路由凭设备凭据（原生侧另按来源执行配对保护与本机工作区校验），图片等标签带不了自定义头；
      // 工作台脚本与状态读接口同理（<script>/<link> 带不了自定义头）；FFmpeg 事件流（EventSource）只核对同源 Origin/Referer。导入图片、克隆与价格估算仍要求应用页面。
      const sharedWorkspace = isMobileLinkRequest(req) && /^\/api\/workspaces\/(check|list|projects\/|audio\/|files\/(?!importimage))/i.test(req.path);
      const publicMusicLyrics = /^\/api\/ai\/music\/lyrics\//i.test(req.path);
      const sharedMusic = isMobileLinkRequest(req) && /^\/api\/ai\/music\//i.test(req.path);
      const sharedAiMedia = isMobileLinkRequest(req) && /^\/api\/ai\/(generate|models|media\/(models|generate|tasks\/(list|status|recover|cancel)))$/i.test(req.path);
      const sharedTeamsSkills = isMobileLinkRequest(req) && /^\/api\/(agents|skills)\//i.test(req.path);
      const sharedBrowser = isMobileLinkRequest(req) && /^\/api\/browser\//i.test(req.path);
      const sharedPlugins = isMobileLinkRequest(req) && /^\/api\/(tools|nodes|ext|plugins)\//i.test(req.path);
      const pluginScriptRead = ["GET", "HEAD"].includes(req.method) && /^\/api\/(tools\/(client|renderers)|nodes\/files|ext\/read|modules\/view)$/i.test(req.path);
      const workbenchRead = ["GET", "HEAD"].includes(req.method) && /^\/api\/workbench\/(files|state)$/i.test(req.path);
      const ffmpegEvents = ["GET", "HEAD"].includes(req.method) && /^\/api\/ffmpeg\/events\/?$/i.test(req.path);
      if (ffmpegEvents) {
        getAppOrigin(req);
      } else if (!/^\/api\/assets\//i.test(req.path) && !sharedWorkspace && !publicMusicLyrics && !sharedMusic && !sharedAiMedia && !sharedTeamsSkills && !sharedBrowser && !sharedPlugins && !pluginScriptRead && !workbenchRead) {
        assertAppRequest(req);
      }
      await nativeRoutes.handle(req, res, nativeRequestSource(req));
    });
  }
  if (nativeRoutes) {
    const { default: nativeSettingsControl } = await import("@/utils/mobileLink/nativeSettingsControl");
    app.use("/_control/native/settings", nativeSettingsControl(nativeRoutes.relayControlToken));
  }
  const router = await import("@/router");
  router.default(app);
  // N3 / N5-B 前置：桌面端对外 `/mcp` 路由由 Rust McpHost 接管，不再挂载 Bun `/mcp`（仅为 Android 保留）。
  if (!nativeRoutes) {
    const [{ createMcpRouter }, { getMcpTools }, { authorizeMcp }, { skillResources }] = await Promise.all([
      import("@coda/mcp"),
      import("@/utils/mcp/tools"),
      import("@/utils/mcp/control"),
      import("@/utils/mcp/resources"),
    ]);
    app.use("/mcp", createMcpRouter({ getTools: getMcpTools, authorize: authorizeMcp, resources: skillResources,
      runInRequest: (request, operation) => runWithLocale(resolveRequestLocale(request.get("accept-language")), operation),
      translate: translateMessage,
      translateError,
    }));
  }
  const { createA2aRouter } = await import("@/agent/a2a");
  app.use("/a2a", createA2aRouter());
  app.use(express.static(webRoot));

  // 错误处理
  app.use((err: Error & { status?: number }, request: Request, response: Response, next: NextFunction) => {
    if (response.headersSent) return next(err);
    console.error(err);
    const body = errorFromCause(err);
    response.status(body.code).json(body);
  });

  const { initializeMobileLinkRuntime } = await import("@/utils/mobileLink");
  initializeMobileLinkRuntime(app);
  return app;
}
