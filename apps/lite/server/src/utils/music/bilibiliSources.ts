import { Readable } from "node:stream";
import type { IdentitySession } from "@coda/identity/types";
import type { MediaModel } from "@coda/media/types";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { ProjectAccess } from "@/utils/cloud/types";
import type { createCloudProjects } from "@/utils/cloud/projects";
import type { createCloudAssets } from "@/utils/cloud/assets";
import type { createMusicSourceUploads } from "@/utils/music/sourceUploads";
import type { createMusicCatalog } from "@coda/music-server/catalog";
import type { createMusicPartner } from "@coda/music-server/partner";
import { readBilibiliAudio, resolveBilibiliVideo } from "@coda/music-server/bilibili";

type Receipt = { issuer: string; subject: string; id: string; page: number; stage: "download" | "asset" | "create" | "content"; assetId?: string };
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const fail = (message: string, status: number) => Object.assign(new Error(message), { status });

export function createBilibiliSources(database: CloudDatabase, projects: ReturnType<typeof createCloudProjects>, assets: Awaited<ReturnType<typeof createCloudAssets>>, uploads: ReturnType<typeof createMusicSourceUploads>, catalog: ReturnType<typeof createMusicCatalog>, partner: ReturnType<typeof createMusicPartner>, getModels: (session: IdentitySession) => Promise<MediaModel[]>) {
  const { db, seal, unseal } = database;
  db.exec("CREATE TABLE IF NOT EXISTS musicBilibiliReceipts (userId TEXT NOT NULL, requestId TEXT NOT NULL, projectId TEXT NOT NULL, sealed TEXT NOT NULL, PRIMARY KEY(userId, requestId))");
  const queues = new Map<string, Promise<unknown>>();
  function serialize<T>(key: string, fn: () => Promise<T>): Promise<T> {
    const result = (queues.get(key) ?? Promise.resolve()).then(fn, fn);
    const settled = result.catch(() => {});
    queues.set(key, settled);
    void settled.then(() => { if (queues.get(key) === settled) queues.delete(key); });
    return result;
  }
  function save(session: IdentitySession, projectId: string, requestId: string, receipt: Receipt) {
    db.query("INSERT INTO musicBilibiliReceipts(userId,requestId,projectId,sealed) VALUES(?,?,?,?) ON CONFLICT(userId,requestId) DO UPDATE SET sealed=excluded.sealed")
      .run(session.userId, requestId, projectId, seal(receipt, `musicBilibiliReceipts:${session.userId}:${requestId}`));
  }
  async function limits(session: IdentitySession) {
    const config = await catalog.config(session, await getModels(session));
    if (!config.sifeng || !config.sourceUpload || !config.bilibiliAudio) throw fail("B站音乐来源未开放", 403);
    const response = await partner.publicRequest(session, "/api/partner/tone/v1/catalog");
    if (!response.ok) throw fail("音乐来源配置不可用", 503);
    let value: any;
    try { value = await response.json(); } catch { throw fail("音乐来源配置无效", 502); }
    const source = value?.source_upload;
    if (source?.service_enabled !== true || !Number.isSafeInteger(source.max_bytes) || source.max_bytes <= 0 || !Number.isFinite(source.max_duration_seconds) || source.max_duration_seconds <= 0 || !Array.isArray(source.allowed_mime_types) || !source.allowed_mime_types.includes("audio/mp4")) throw fail("音乐来源配置无效", 502);
    return { maxBytes: Math.min(20 * 1024 * 1024, source.max_bytes), maxDurationSeconds: Math.min(600, source.max_duration_seconds) };
  }
  return {
    async resolve(session: IdentitySession, input: { projectId: string; input: string }, access: ProjectAccess) {
      projects.get(session.userId, input.projectId, access);
      return resolveBilibiliVideo(session.userId, input.input, await limits(session));
    },
    async extract(session: IdentitySession, input: { projectId: string; requestId: string; id: string; page: number }, access: ProjectAccess) {
      if (!uuid.test(input.requestId)) throw fail("请求标识无效", 400);
      return serialize(`${session.userId}:${input.requestId}`, async () => {
        projects.get(session.userId, input.projectId, access);
        const row = db.query<{ projectId: string; sealed: string }, [string, string]>("SELECT projectId,sealed FROM musicBilibiliReceipts WHERE userId=? AND requestId=?").get(session.userId, input.requestId);
        if (row) {
          const receipt = unseal<Receipt>(row.sealed, `musicBilibiliReceipts:${session.userId}:${input.requestId}`);
          if (receipt.issuer !== session.profile.issuer || receipt.subject !== session.profile.subject) throw fail("音乐来源不存在", 404);
          if (row.projectId !== input.projectId || receipt.id !== input.id || receipt.page !== input.page) throw fail("请求标识已用于其他素材", 409);
          if (receipt.stage === "create") {
            if (!receipt.assetId) throw fail("原来源素材记录无效", 409);
            return uploads.create(session, { projectId: input.projectId, requestId: input.requestId, assetId: receipt.assetId }, access);
          }
          if (receipt.stage === "content") return uploads.status(session, input, access);
          throw fail("原来源提取未完成，请使用新请求重试", 409);
        }
        if (db.query("SELECT 1 FROM musicSourceUploads WHERE userId=? AND requestId=?").get(session.userId, input.requestId) || db.query("SELECT 1 FROM assets WHERE userId=? AND projectId=? AND clientRef=?").get(session.userId, input.projectId, input.requestId)) throw fail("请求标识已用于其他素材", 409);
        const limit = await limits(session);
        const receipt: Receipt = { issuer: session.profile.issuer, subject: session.profile.subject, id: input.id, page: input.page, stage: "download" };
        save(session, input.projectId, input.requestId, receipt);
        const audio = await readBilibiliAudio(session.userId, { id: input.id, page: input.page }, limit);
        receipt.stage = "asset";
        save(session, input.projectId, input.requestId, receipt);
        const asset = await assets.upload(session.userId, input.projectId, `bilibili-${input.requestId}.m4a`, "audio/mp4", Readable.from([audio.bytes]), audio.length, { clientRef: input.requestId, access });
        receipt.assetId = asset.id;
        receipt.stage = "create";
        save(session, input.projectId, input.requestId, receipt);
        const result = await uploads.create(session, { projectId: input.projectId, requestId: input.requestId, assetId: asset.id }, access);
        if (result.state !== "awaiting_content") return result;
        receipt.stage = "content";
        save(session, input.projectId, input.requestId, receipt);
        return uploads.content(session, input, access);
      });
    },
  };
}
