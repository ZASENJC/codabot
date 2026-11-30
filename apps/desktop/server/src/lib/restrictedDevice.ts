import type { Request, Response, NextFunction } from "express";
import { isAbsolute, posix, relative, resolve } from "node:path";
import { realpath, stat } from "@coda/file";
import { botHomeDirectory, resolveWorkspace } from "@/utils/workspace";
import { isWithin, resolveWorkspacePath } from "@coda/server-kit/files";
import { isCloudRelayRequest, isMobileLinkRequest, isPairedDeviceRequest } from "@/utils/mobileLink";
import { error } from "@/lib/responseFormat";

// 同账号接力等同电脑本机主人，只拦必须在电脑本机完成或会切断接力本身的操作：
// 自带凭证的对外协议入口、账号登录与供应商密钥、设备配对、切换电脑自身连接、本机模块/DSH 管理，以及在电脑屏幕上弹出的文件对话框与打开文件。
const relayLocalOnlyPrefixes = [
  "/mcp", "/a2a",
  "/api/desktop", "/api/mobilelink", "/api/connection", "/api/modules",
  "/api/workspaces/selectdirectory", "/api/workspaces/files/open", "/api/workspaces/files/reveal",
];
// 本地配对设备未核验账号身份，按此清单限权；保留各接口的本机校验作为纵深防御。
const localOnlyPrefixes = [
  "/mcp", "/a2a", "/api/mcp", // 本机身份执行工具、控制页面及访问凭证。
  "/api/desktop", "/api/mobilelink", "/api/connection", // 账号、供应商、更新与设备授权。
  "/api/settings/personalization", "/api/settings/systemprompt", // 主人的全局提示词、记忆及其索引配置。
  "/api/singleagent", // 可自行选择插件工具，且会话不绑定设备身份。
  "/api/modules", "/api/plugins", "/api/assets", "/api/skills", // 原生模块、全局技能、插件导出与未共享的素材库。
  "/api/agents/a2a", // 对外团队服务开关与凭证。
  "/api/audiotranscription/config", // 本机转写运行环境配置。
  "/api/ffmpeg/download", "/api/ffmpeg/cancel", // 安装或中止安装本机可执行程序。
  "/api/ffmpeg/execute", // 参数白名单不是进程沙箱，受限设备保守禁用本机 FFmpeg 执行。
  "/api/workspaces/selectdirectory", "/api/workspaces/projects/save",
  "/api/workspaces/files/open", "/api/workspaces/files/reveal", // 本机目录选择、登记与系统打开能力。
  "/api/usage", // 整台电脑的模型用量账本。
];
// 工作台的下载与删除同样只在电脑本机或同账号接力中进行；已安装的脚本与样式可读。
const pluginPrefixes = ["/api/agents", "/api/skills", "/api/tools", "/api/nodes", "/api/ext", "/api/workbench"];
// Coda 的登记、人设、插件绑定、工作区与例行任务属于主人的持久化配置；设备只能聊天与查看，修改一律回到电脑本机。
const botConfigPrefixes = [
  "/api/bot/avatar", "/api/bot/create", "/api/bot/dock", "/api/bot/folder", "/api/bot/intro", "/api/bot/members", "/api/bot/persona",
  "/api/bot/remove", "/api/bot/timer", "/api/bot/workbenchResult", "/api/bot/workspace", "/api/bot/model",
];
const readonlyPaths = ["/api/desktop/account/status", "/api/desktop/account/me", "/api/desktop/account/entitlement", "/api/desktop/account/avatar", "/api/mobilelink/heartbeat"];
const matchesPrefix = (path: string, prefix: string) => path === prefix || path.startsWith(`${prefix}/`);
const avatarDenied = () => Object.assign(new Error("头像只能在电脑本机或登录同一账号的接力设备上更换"), { status: 403 });

function normalizedPath(path: string) {
  return posix.normalize(decodeURIComponent(path).replaceAll("\\", "/")).toLowerCase().replace(/\/$/, "");
}

export default function restrictedDevice(req: Request, res: Response, next: NextFunction) {
  if (!isMobileLinkRequest(req)) return next();
  let path: string;
  try { path = normalizedPath(req.path); }
  catch { return res.status(403).json(error("共享连接不能访问本机管理接口", null, 403)); }
  // 宿主私有控制入口：配对与接力请求同样从回环进入本进程，一律拒绝（入口另以本代专用令牌把守）。
  if (matchesPrefix(path, "/_control") || /^\/_control(\/|$)/i.test(req.path)) {
    return res.status(403).json(error("共享连接不能访问本机管理接口", null, 403));
  }
  if (req.method === "GET" && readonlyPaths.includes(path)) return next();
  if (isCloudRelayRequest(req)) {
    return relayLocalOnlyPrefixes.some(prefix => matchesPrefix(path, prefix))
      ? res.status(403).json(error("请在电脑本机上完成此操作", null, 403))
      : next();
  }
  // 已安装工具、节点和扩展脚本供设备渲染使用；全局技能及写入、执行 action、配置变更均属于本机管理。
  const pluginWrite = !["GET", "HEAD", "OPTIONS"].includes(req.method) && pluginPrefixes.some(prefix => matchesPrefix(path, prefix));
  const globalAssetQuery = path === "/api/agent/mentionsource" && ["assets", "selectAsset"].includes(String(req.query.operation));
  if (pluginWrite || globalAssetQuery || botConfigPrefixes.some(prefix => matchesPrefix(path, prefix))
    || localOnlyPrefixes.some(prefix => matchesPrefix(path, prefix))) {
    return res.status(403).json(error("共享连接不能访问本机管理接口", null, 403));
  }
  next();
}

// 参数均由调用者先做 realpath 与工作区边界校验；内部名称在任意层级都受保护。
export function assertDeviceBotFile(home: string, target: string) {
  const root = resolve(home).toLowerCase();
  const folded = resolve(target).toLowerCase();
  if (!isWithin(root, folded) && !isWithin(folded, root)) return;
  const parts = relative(root, folded).split(/[\\/]/);
  const top = parts[0] ?? "";
  if (!top || !["shared", "assets"].includes(top) && !/^cd-[0-9a-f-]{36}$/.test(top)
    || parts.some(part => [".agent", ".coda.json", "bots.json", "skill"].includes(part))) {
    throw Object.assign(new Error("共享连接不能访问 Coda 内部文件或未共享目录"), { status: 403 });
  }
}

// 普通文件接口也不能成为读取或修改 Coda 会话、登记、清单、共用技能或其他内部目录的旁路；
// 所有方法都检查（读也能泄露主人的会话与登记），目录与目标都按真实路径比较，覆盖大小写、符号链接与相对路径。
export async function restrictedDeviceWorkspace(req: Request, _res: Response, next: NextFunction) {
  if (!isPairedDeviceRequest(req)) return next();
  if (Array.isArray(req.body?.mentions) && req.body.mentions.some((item: { source?: { kind?: string } } | null) => item?.source?.kind === "asset")) {
    throw Object.assign(new Error("共享连接不能引用未共享的全局素材库"), { status: 403 });
  }
  let path: string;
  try { path = normalizedPath(req.path); }
  catch { throw Object.assign(new Error("请求路径无效"), { status: 400 }); }
  const agentRoute = matchesPrefix(path, "/api/agent");
  const aiReferenceRoute = path === "/api/ai/generate";
  const mediaGenerateRoute = path === "/api/ai/media/generate";
  const fileRoute = matchesPrefix(path, "/api/workspaces/files") || path === "/api/workspaces/audio/transcribe"
    // 音乐来源上传会读取工作区内的任意相对路径；必须阻止把 Coda 内部文件上传到外部站点。
    || path === "/api/ai/music/uploads/create" || aiReferenceRoute || mediaGenerateRoute;
  const input = req.method === "GET" || req.method === "HEAD" || req.method === "PUT" ? req.query : req.body;
  if (!input || typeof input.directory !== "string") return next();
  const home = await realpath(botHomeDirectory()).catch((cause: NodeJS.ErrnoException) => {
    if (cause.code === "ENOENT") return undefined;
    throw cause;
  });
  if (!home) return next();
  // 自定义头像属于 Coda 登记（主人配置），跟着账号走：同账号接力等同电脑本机，不经过这里，可经 /api/bot/avatar 更换；
  // 未核验账号的本地配对设备只能读取 assets/avatars。把头像目录当工作目录时只放行读文件、列目录，其余接口一律拒绝
  // （导入图片、媒体任务记录等会在工作目录下隐式写文件）；工作目录在别处时，另按文末的写入目标判断。
  const avatarsRoot = resolve(home, "assets", "avatars").toLowerCase();
  if (isAbsolute(input.directory) && !["/api/workspaces/files/read", "/api/workspaces/files/list"].includes(path)) {
    const workDirectory = await realpath(input.directory).catch((cause: NodeJS.ErrnoException) => {
      if (cause.code === "ENOENT" || cause.code === "ENOTDIR") return undefined;
      throw cause;
    });
    if (workDirectory && isWithin(avatarsRoot, workDirectory.toLowerCase())) throw avatarDenied();
  }
  if (!fileRoute && path !== "/api/workspaces/clone" && !agentRoute) return next();
  const directory = await resolveWorkspace(req, input.directory);
  if (agentRoute) {
    if (!isWithin(home.toLowerCase(), directory.toLowerCase())) return next();
    // 唯一例外：设备读取 Coda 家目录里合法 botFile 的会话；/api/agent/get 会再核对 bot 并映射到 devices/ 独立线程。
    // 其他 home Agent 操作（列表、创建、改名、删除、答题、技能、画布回调）继续拒绝。
    const deviceBotHistory = path === "/api/agent/get" && req.method === "GET"
      && typeof input.sessionFile === "string" && /^[\w-]+\.jsonl$/.test(input.sessionFile)
      && relative(home, directory) === "";
    if (deviceBotHistory) return next();
    throw Object.assign(new Error("共享连接不能在 Coda 内部目录运行 Agent"), { status: 403 });
  }
  const record = (value: unknown) => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : undefined;
  const requested = path === "/api/workspaces/clone"
    ? [""]
    // 聊天图片固定写入 assets/chatImages；用实际写入目标判断，允许 bot 家目录的共享素材目录。
    : path === "/api/workspaces/files/importimage"
      ? ["assets/chatImages"]
      // AI 文本与媒体生成会把引用文件的内容发给模型供应商，不能借引用路径读取 Coda 内部文件。
      : aiReferenceRoute
        ? (Array.isArray(input.references) ? input.references.flatMap((item: unknown) => {
            const url = record(record(item)?.value)?.url;
            return typeof url === "string" ? [url] : [];
          }) : [])
        : mediaGenerateRoute
          ? [
              ...[input.mask, input.firstFrame, input.lastFrame].flatMap((item: unknown) => {
                const path = record(item)?.path;
                return typeof path === "string" ? [path] : [];
              }),
              ...[input.images, input.videos, input.audios].flatMap((list: unknown) => Array.isArray(list) ? list.flatMap((item: unknown) => {
                const path = record(item)?.path;
                return typeof path === "string" ? [path] : [];
              }) : []),
              typeof input.outputDirectory === "string" ? input.outputDirectory : "assets/generated",
            ]
          : [input.path, input.target].filter((value): value is string => typeof value === "string");
  const root = home.toLowerCase();
  // AI 文本引用为空时没有文件访问，不需要按家目录根判断。
  const targets = requested.length ? requested : aiReferenceRoute ? [] : [""];
  for (const item of targets) {
    const target = (await resolveWorkspacePath(directory, item, true)).path;
    assertDeviceBotFile(home, target);
    // 目录整体复制、移动、删除会连带内部文件；Coda 目录只开放普通文件的这些操作。
    const changesTree = path === "/api/workspaces/clone" || ["/api/workspaces/files/copy", "/api/workspaces/files/rename", "/api/workspaces/files/remove"].includes(path);
    if (changesTree && isWithin(root, resolve(target).toLowerCase())) {
      const info = await stat(target).catch((cause: NodeJS.ErrnoException) => { if (cause.code === "ENOENT") return undefined; throw cause; });
      if (info?.isDirectory()) throw Object.assign(new Error("共享连接不能整体复制、移动或删除 Coda 文件夹，请逐个操作普通文件"), { status: 403 });
    }
  }
  // 工作目录在头像目录之外时，配对设备也不能把文件写入、删除、移入移出头像目录，或把它作为复制与生成目标
  // （克隆到 Coda 家目录内已由上面的整目录规则拒绝）。
  const writeTargets = path === "/api/workspaces/files/copy" ? [input.target]
    : ["/api/workspaces/files/write", "/api/workspaces/files/remove", "/api/workspaces/files/mkdir", "/api/workspaces/files/rename"].includes(path) ? [input.path, input.target]
      : mediaGenerateRoute ? [typeof input.outputDirectory === "string" ? input.outputDirectory : "assets/generated"]
        : [];
  for (const item of writeTargets) {
    if (typeof item !== "string") continue;
    const target = resolve((await resolveWorkspacePath(directory, item, true)).path).toLowerCase();
    if (isWithin(avatarsRoot, target)) throw avatarDenied();
  }
  next();
}
