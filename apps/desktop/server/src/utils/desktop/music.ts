import { createHash } from "node:crypto";
import { createReadStream, lstat, mkdir, readFile, realpath, writeAtomic } from "@coda/file";
import { z } from "zod";
import { parseProjectManifest } from "@coda/contracts/projectManifest";
import * as account from "@/utils/desktop/account";
import { desktopProjectSession, readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";
import { listDesktopLocalMusicWorks } from "@/utils/desktop/media";
import { uploadDesktopFile } from "@/utils/desktop/upload";
import { lockWorkspaceFiles, resolveWorkspacePath } from "@/utils/workspace/files";
import { getPublicMusicConfig } from "@/utils/music/config";

export type MusicAction = "musicConfig" | "musicConnectionStatus" | "musicConnectionStart" | "musicConnectionDisconnect" | "musicUploadCreate" | "musicUploadContent" | "musicUploadStatus" | "musicUploadRemove" | "musicWorks" | "musicBilibiliResolve" | "musicBilibiliExtract";
const siteSchema = z.enum(["coda", "siteA", "siteB"]);
const receiptSchema = z.strictObject({ directory: z.string(), projectId: z.uuid(), siteId: siteSchema, userId: z.string(), requestId: z.uuid(), path: z.string(), sha256: z.string().regex(/^[a-f0-9]{64}$/), state: z.enum(["uploading", "creating", "created"]) });
const conflict = (message: string) => Object.assign(new Error(message), { status: 409 });

async function readProject(directory: string, selected: unknown) {
  const target = await resolveWorkspacePath(directory, ".coda.json");
  let manifest;
  try { manifest = parseProjectManifest(JSON.parse(await readFile(target.path, "utf8"))); }
  catch (cause) { throw Object.assign(new Error("项目清单缺失或无效"), { status: 409, cause }); }
  const requested = selected === undefined ? undefined : siteSchema.parse(selected);
  if (manifest.origin === "cloud" && manifest.siteId && requested && manifest.siteId !== requested) throw conflict("工程已绑定其他站点，请切换到原站点");
  if (manifest.origin === "cloud") {
    const siteId = manifest.siteId ?? requested;
    if (!siteId) throw conflict("请指定当前选中站点");
    return { manifest, siteId };
  }
  const activeTenant = requested ? undefined : (await account.me().catch(() => null))?.tenant;
  const siteId = requested ?? activeTenant ?? manifest.siteId ?? "coda";
  return { manifest, siteId };
}

async function digest(path: string) {
  const before = await lstat(path);
  if (!before.isFile() || before.isSymbolicLink()) throw Object.assign(new Error("只能上传工作区内的普通文件"), { status: 403 });
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(path)) hash.update(chunk as Buffer);
  const after = await lstat(path);
  if (!after.isFile() || after.isSymbolicLink() || before.size !== after.size || before.mtimeMs !== after.mtimeMs) throw conflict("来源文件发生变化");
  return hash.digest("hex");
}

async function createUpload(directory: string, input: Record<string, unknown>, signal?: AbortSignal) {
  const requestId = z.uuid().parse(input.requestId);
  const sourcePath = z.string().min(1).max(4096).parse(input.path);
  const project = await readDesktopManifestAllowOffline(directory);
  if (project.origin === "cloud" && (!project.boundSiteId || !project.userId)) throw conflict("工程尚未完成站点绑定，不能进行联网生产");
  if (project.origin === "cloud" && input.siteId !== undefined && siteSchema.parse(input.siteId) !== project.siteId) throw conflict("工程已绑定其他站点");
  const session = await desktopProjectSession(project);
  const requestedSite = input.siteId !== undefined ? siteSchema.parse(input.siteId) : undefined;
  const effectiveSiteId = project.origin === "cloud" ? project.siteId : (requestedSite ?? session?.tenant ?? project.siteId);
  const effectiveSession = session && session.tenant === effectiveSiteId ? session : await account.siteSession(effectiveSiteId);
  const target = await resolveWorkspacePath(directory, sourcePath);
  const normalized = sourcePath.replaceAll("\\", "/");
  const folder = await resolveWorkspacePath(directory, ".coda/musicUploads", true);
  await mkdir(folder.path, { recursive: true });
  await resolveWorkspacePath(directory, ".coda/musicUploads");
  const receiptPath = (await resolveWorkspacePath(directory, `.coda/musicUploads/${requestId}.json`, true)).path;
  const release = lockWorkspaceFiles([receiptPath, target.path]);
  try {
    const sha256 = await digest(target.path);
    const base = { directory, projectId: project.projectId, siteId: effectiveSiteId, userId: effectiveSession.userId, requestId, path: normalized, sha256 };
    const info = await lstat(receiptPath).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return null; throw error; });
    if (info) {
      if (!info.isFile() || info.isSymbolicLink()) throw conflict("音乐来源收据不是普通文件");
      let previous;
      try { previous = receiptSchema.parse(JSON.parse(await readFile(receiptPath, "utf8"))); }
      catch (cause) { throw Object.assign(conflict("音乐来源收据无效，已保留原文件"), { cause }); }
      if (Object.entries(base).some(([key, value]) => previous[key as keyof typeof previous] !== value)) throw conflict("该请求标识已绑定其他文件或工程");
      return account.cloudJson(effectiveSiteId, "musicUploadStatus", { body: { projectId: project.projectId, requestId }, signal });
    }
    const receipt = { ...base, state: "uploading" as const };
    await writeAtomic(receiptPath, JSON.stringify(receipt), { exclusive: true, mode: 0o600 });
    const saved = receiptSchema.parse(JSON.parse(await readFile(receiptPath, "utf8")));
    if (JSON.stringify(saved) !== JSON.stringify(receipt)) throw conflict("音乐来源收据回读不一致");
    const asset = await uploadDesktopFile({ directory, path: sourcePath, siteId: effectiveSiteId, projectId: project.projectId, kind: "input", signal });
    if (await digest(target.path) !== sha256) throw conflict("上传期间来源文件发生变化，请使用新请求标识");
    await writeAtomic(receiptPath, JSON.stringify({ ...receipt, state: "creating" }), { mode: 0o600 });
    const result = await account.cloudJson(effectiveSiteId, "musicUploadCreate", { body: { projectId: project.projectId, requestId, assetId: asset.id }, signal });
    await writeAtomic(receiptPath, JSON.stringify({ ...receipt, state: "created" }), { mode: 0o600 });
    return result;
  } finally { release(); }
}

export async function musicRequest(directory: string, action: MusicAction, input: Record<string, unknown> = {}, signal?: AbortSignal) {
  directory = await realpath(directory);
  if (action === "musicUploadCreate") return createUpload(directory, input, signal);
  const { manifest, siteId } = await readProject(directory, input.siteId);
  if (action === "musicConfig") return getPublicMusicConfig();
  if (action === "musicConnectionStatus") return { configured: false, connected: false };
  if (action === "musicWorks") {
    if (manifest.origin === "cloud" && !manifest.siteId) throw conflict("工程尚未绑定，请先联网准备工程");
    await account.me(siteId);
    return { works: await listDesktopLocalMusicWorks(directory, manifest.projectId, siteId) };
  }
  if (action === "musicConnectionStart" || action === "musicConnectionDisconnect") return account.cloudJson(siteId, action, { body: {}, signal });
  if (manifest.origin === "cloud" && !manifest.siteId) throw conflict("工程尚未绑定，请先联网准备工程");
  const { siteId: _siteId, ...body } = input;
  return account.cloudJson(siteId, action, { body: { ...body, projectId: manifest.projectId }, signal });
}
