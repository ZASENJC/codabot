import { readFile, writeAtomic } from "@coda/file";
import { z } from "zod";
import { assetPath, parseProjectManifest, type ProjectManifest } from "@coda/contracts/projectManifest";
import * as desktopAccount from "@/utils/desktop/account";
import { resolveWorkspacePath } from "@/utils/workspace/files";

export function generatedAssetPath(id: string, mimeType: string) {
  return assetPath(z.uuid().parse(id), mimeType, "generated");
}

export async function readDesktopManifest(directory: string, projectId?: string) {
  const { path } = await resolveWorkspacePath(directory, ".coda.json");
  let manifest: ProjectManifest;
  try { manifest = parseProjectManifest(JSON.parse(await readFile(path, "utf8"))); }
  catch (cause) {
    if ((cause as NodeJS.ErrnoException).code === "ENOENT") throw Object.assign(new Error("项目清单缺失，不能进行联网生产"), { status: 409 });
    throw Object.assign(new Error("项目清单无效，不能进行联网生产"), { status: 409, cause });
  }
  if (projectId !== undefined && manifest.projectId !== projectId) throw Object.assign(new Error("请求工程与本地清单不一致"), { status: 409 });
  if (!manifest.siteId || !manifest.userId) throw Object.assign(new Error("工程尚未完成站点绑定，不能进行联网生产"), { status: 409 });
  return {
    manifest,
    path,
    siteId: manifest.siteId,
    boundSiteId: manifest.siteId,
    projectId: manifest.projectId,
    origin: manifest.origin,
    userId: manifest.userId,
  };
}

export async function readDesktopManifestAllowOffline(directory: string, projectId?: string) {
  const { path } = await resolveWorkspacePath(directory, ".coda.json");
  let manifest: ProjectManifest;
  try { manifest = parseProjectManifest(JSON.parse(await readFile(path, "utf8"))); }
  catch (cause) {
    if ((cause as NodeJS.ErrnoException).code === "ENOENT") throw Object.assign(new Error("项目清单缺失，不能进行生产"), { status: 409 });
    throw Object.assign(new Error("项目清单无效，不能进行生产"), { status: 409, cause });
  }
  if (projectId !== undefined && manifest.projectId !== projectId) throw Object.assign(new Error("请求工程与本地清单不一致"), { status: 409 });
  return {
    manifest,
    path,
    siteId: manifest.siteId ?? "coda",
    boundSiteId: manifest.siteId,
    projectId: manifest.projectId,
    origin: manifest.origin,
    userId: manifest.userId,
  };
}

export async function writeDesktopManifest(path: string, manifest: ProjectManifest) {
  await writeAtomic(path, `${JSON.stringify(parseProjectManifest(manifest), null, 2)}\n`, { mode: 0o644 });
}

type DesktopProjectIdentity = Pick<Awaited<ReturnType<typeof readDesktopManifestAllowOffline>>, "origin" | "siteId" | "boundSiteId" | "userId">;

// 桌面来源工程不做账号绑定：始终使用当前登录会话，离线返回 null（调用方改走自定义供应商）。
// 线上来源工程仍要求清单绑定，且当前会话必须是绑定账号。
export async function desktopProjectSession(project: DesktopProjectIdentity) {
  if (project.origin === "cloud" && (!project.boundSiteId || !project.userId)) return null;
  const session = await desktopAccount.siteSession(project.origin === "cloud" ? project.siteId : undefined)
    .catch((error: { status?: number }) => {
      if (error?.status === 401) return null;
      throw error;
    });
  if (session && project.origin === "cloud" && session.userId !== project.userId) {
    throw Object.assign(new Error("工程绑定的账号已切换，请切回原账号"), { status: 409 });
  }
  return session;
}
