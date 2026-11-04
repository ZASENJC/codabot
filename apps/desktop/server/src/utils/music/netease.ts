import type { Request } from "express";
import { neteaseConfig, type NeteaseConfig } from "@coda/music-server/netease";
import { isLocalWorkspaceRequest, resolveWorkspace } from "@/utils/workspace";
import { readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";
import * as desktopAccount from "@/utils/desktop/account";

export * from "@coda/music-server/netease";

export async function desktopNeteaseConfig(req: Request, directory: string): Promise<NeteaseConfig> {
  if (!isLocalWorkspaceRequest(req)) throw Object.assign(new Error("仅允许本机工作区访问"), { status: 403 });
  const root = await resolveWorkspace(req, directory);
  const project = await readDesktopManifestAllowOffline(root);
  if (project.origin === "cloud" && (!project.boundSiteId || !project.userId)) throw Object.assign(new Error("工程尚未完成站点绑定，不能进行联网生产"), { status: 409 });
  const user = await desktopAccount.me(project.origin === "cloud" ? project.siteId : undefined);
  if (project.origin === "cloud" && project.manifest.userId !== user.id) throw Object.assign(new Error("工程绑定的用户与当前账号不一致"), { status: 409 });
  return neteaseConfig(user.tenant, user.id);
}
