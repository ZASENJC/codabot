import type { Request } from "express";
import { readFile, realpath, stat } from "@coda/file";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { homedir } from "node:os";
import conf from "@/utils/conf";
import { getMobileLinkConfig, isCloudRelayRequest, isMobileLinkRequest } from "@/utils/mobileLink";
import { getCloudRelayConfig } from "@/utils/mobileLink/cloudRelay";
import { getKnownProjects } from "@/utils/workspace/projects";
import { assertAppRequest, getAppOrigin } from "@/utils/mcp/control";
import { getRuntimePlatform } from "@/lib/platform";
import { isWithin } from "@coda/server-kit/files";

export { selectDevelopmentDirectory } from "./selectDirectory";

async function boundBotWorkspaces(botHome: string | null): Promise<string[]> {
  if (!botHome) return [];
  const raw = await readFile(join(botHome, "bots.json"), "utf8").catch(() => "");
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as { bots?: Record<string, { workspace?: unknown; members?: unknown }> };
    if (!parsed?.bots || typeof parsed.bots !== "object") return [];
    return Object.values(parsed.bots).flatMap(item =>
      item && typeof item === "object" && !item.members && typeof item.workspace === "string" && isAbsolute(item.workspace)
        ? [item.workspace]
        : [],
    );
  } catch {
    return [];
  }
}

// Coda 的顶层工作区：宿主可通过 CODA_BOT_HOME 指定目录，否则使用用户主目录下的 .coda。
// 保存所有 Coda 的会话、登记、shared/ 共享目录及各自的 cd-<uuid> 专属文件夹，与 Work 的工程互不相通；访问规则见 resolveWorkspace。
export function botHomeDirectory() {
  return resolve(process.env.CODA_BOT_HOME ?? resolve(homedir(), ".coda"));
}

// 本机主人的页面请求。同账号接力已由接力入口核验本人账号，按电脑本机处理（必须在电脑本机做的操作由 restrictedDevice 拦截）；
// 本地配对设备未核验账号身份，始终不是本机。
export function isLocalWorkspaceRequest(req: Request): boolean {
  if (isCloudRelayRequest(req)) return isMobileLinkRequest(req) && req.get("x-coda-workspace") === "1";
  if (isMobileLinkRequest(req)) return false;
  const localAddress = ["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(req.socket.remoteAddress ?? "") && req.get("x-coda-local-client") !== "0";
  const localHost = ["localhost", "127.0.0.1", "[::1]"].includes(req.hostname);
  const origin = req.get("origin");
  const localOrigin = `${req.protocol}://${req.get("host")}`;
  const sameOrigin = origin === undefined ? req.get("referer")?.startsWith(`${localOrigin}/`) === true : origin === localOrigin;
  return localAddress && localHost && sameOrigin && req.get("x-coda-workspace") === "1";
}

// 全局 CORS 为 *：设备互联与 Web 接力已凭设备凭据鉴权，其余请求只接受本应用页面，任意网页不能跨源读写工作区。
export function assertWorkspaceRequest(req: Request) {
  if (!isMobileLinkRequest(req)) assertAppRequest(req);
}

// 全局素材库同样只接受本应用页面；图片与音视频标签带不了自定义头，只核对页面来源（Referer）。
export function assertAssetRequest(req: Request) {
  if (!isMobileLinkRequest(req)) getAppOrigin(req);
}

export async function resolveWorkspace(req: Request, path: string) {
  assertWorkspaceRequest(req);
  if (!isAbsolute(path)) throw Object.assign(new Error("工作目录必须是绝对路径"), { status: 400 });
  const directory = await realpath(path).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT" || err.code === "ENOTDIR") throw Object.assign(new Error("工作目录不存在，请重新选择文件夹"), { status: 404 });
    throw err;
  });
  if (!(await stat(directory)).isDirectory()) throw Object.assign(new Error("工作目录不是文件夹，请重新选择"), { status: 404 });
  if (getRuntimePlatform().local && isLocalWorkspaceRequest(req)) return directory;
  // bot 家目录：安卓本机、设备互联与 Web 接力都要访问；除已鉴权的设备互联外，只允许本应用页面。
  const botHome = await realpath(botHomeDirectory()).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return null;
    throw err;
  });
  if (botHome && isWithin(botHome, directory)) {
    if (!isMobileLinkRequest(req)) assertAppRequest(req);
    return directory;
  }

  if (isMobileLinkRequest(req)) {
    const primaryDirectory = isCloudRelayRequest(req) ? getCloudRelayConfig().primaryDirectory : "";
    const botWorkspaces = isCloudRelayRequest(req) ? await boundBotWorkspaces(botHome) : [];
    const relayRoots = isCloudRelayRequest(req)
      ? [...getKnownProjects().map(item => item.directory), ...botWorkspaces, ...(primaryDirectory ? [primaryDirectory] : [])]
      : [];
    for (const root of [...getMobileLinkConfig().directories, ...relayRoots]) {
      const offset = relative(root, directory);
      if (offset !== ".." && !offset.startsWith(`..${sep}`) && !isAbsolute(offset)) return directory;
    }
    throw Object.assign(new Error("共享连接只能访问已共享的工作目录"), { status: 403 });
  }

  const root = await realpath(resolve(dirname(conf.path), "workspaces")).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return null;
    throw err;
  });
  if (root) {
    const offset = relative(root, directory);
    if (offset !== ".." && !offset.startsWith(`..${sep}`) && !isAbsolute(offset)) return directory;
  }
  throw Object.assign(new Error("服务器部署只能使用服务器工作区"), { status: 403 });
}
