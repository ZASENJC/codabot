import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { mkdtemp, rmdir, unlink, writeFile } from "@coda/file";
import { detectMimeType } from "@coda/media/assets";
import type { IdentitySession } from "@coda/identity/types";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { ProjectAccess } from "@/utils/cloud/types";
import type { createCloudProjects } from "@/utils/cloud/projects";
import type { createCloudAssets } from "@/utils/cloud/assets";
import type { createMusicPartner } from "@coda/music-server/partner";
import { getToolStatus, target } from "@coda/ffmpeg";
import { translateError } from "@/lib/i18n";

export type MusicUploadState = "unknown" | "awaiting_content" | "processing" | "ready" | "failed" | "deleted" | "expired";
export type MusicUpload = { name?: string; requestId: string; uploadId?: string; state: MusicUploadState; bytes: number; mimeType?: string; durationMs?: number; expiresAt?: number; error?: string };
type Receipt = MusicUpload & { issuer: string; subject: string; assetId: string; sha256: string; contentType: string; putAttempted: boolean };
type Row = { sealed: string };
type Limits = { maxBytes: number; maxDuration: number; mimes: string[] };
const base = "/api/partner/coda/v1/source-uploads";
const maxBytes = 20 * 1024 * 1024;
const fail = (message: string, status: number) => Object.assign(new Error(message), { status });
const states = new Set<MusicUploadState>(["awaiting_content", "processing", "ready", "failed", "deleted", "expired"]);
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

export function createMusicSourceUploads(database: CloudDatabase, projects: ReturnType<typeof createCloudProjects>, assets: Awaited<ReturnType<typeof createCloudAssets>>, partner: ReturnType<typeof createMusicPartner>) {
  const { db, seal, unseal } = database;
  db.exec("CREATE TABLE IF NOT EXISTS musicSourceUploads (userId TEXT NOT NULL, requestId TEXT NOT NULL, projectId TEXT NOT NULL, sealed TEXT NOT NULL, PRIMARY KEY(userId, requestId))");
  const queues = new Map<string, Promise<unknown>>();
  const active = new Map<string, number>();
  let total = 0;
  function serialize<T>(key: string, fn: () => Promise<T>): Promise<T> {
    const previous = queues.get(key) ?? Promise.resolve();
    const result = previous.then(fn, fn);
    const settled = result.catch(() => {});
    queues.set(key, settled);
    void settled.then(() => { if (queues.get(key) === settled) queues.delete(key); });
    return result;
  }
  function slot(userId: string) {
    if ((active.get(userId) ?? 0) >= 2 || total >= 8) throw fail("音乐来源上传并发已满", 429);
    active.set(userId, (active.get(userId) ?? 0) + 1); total++;
    return () => { total--; const count = active.get(userId)! - 1; if (count) active.set(userId, count); else active.delete(userId); };
  }
  function context(userId: string, requestId: string) { return `musicSourceUploads:${userId}:${requestId}`; }
  function save(userId: string, projectId: string, receipt: Receipt) {
    db.query("INSERT INTO musicSourceUploads(userId,requestId,projectId,sealed) VALUES(?,?,?,?) ON CONFLICT(userId,requestId) DO UPDATE SET sealed=excluded.sealed")
      .run(userId, receipt.requestId, projectId, seal(receipt, context(userId, receipt.requestId)));
  }
  function load(session: IdentitySession, input: { projectId: string; requestId: string }, access: ProjectAccess) {
    projects.get(session.userId, input.projectId, access);
    const row = db.query<Row, [string, string, string]>("SELECT sealed FROM musicSourceUploads WHERE userId=? AND requestId=? AND projectId=?").get(session.userId, input.requestId, input.projectId);
    if (!row) throw fail("音乐来源不存在", 404);
    const receipt = unseal<Receipt>(row.sealed, context(session.userId, input.requestId));
    if (receipt.issuer !== session.profile.issuer || receipt.subject !== session.profile.subject) throw fail("音乐来源不存在", 404);
    return receipt;
  }
  function view(r: Receipt): MusicUpload {
    return { requestId: r.requestId, state: r.state, bytes: r.bytes, ...(r.name ? { name: r.name } : {}), ...(r.uploadId ? { uploadId: r.uploadId } : {}), ...(r.mimeType ? { mimeType: r.mimeType } : {}), ...(r.durationMs !== undefined ? { durationMs: r.durationMs } : {}), ...(r.expiresAt !== undefined ? { expiresAt: r.expiresAt } : {}), ...(r.error ? { error: r.error } : {}) };
  }
  async function limits(session: IdentitySession): Promise<Limits> {
    const [catalog, settings] = await Promise.all([partner.publicRequest(session, "/api/partner/coda/v1/catalog"), partner.publicRequest(session, "/api/partner/coda/v1/settings/public")]);
    if (!catalog.ok || !settings.ok) throw fail("音乐来源配置不可用", 503);
    let c: any, s: any;
    try { [c, s] = await Promise.all([catalog.json(), settings.json()]); } catch { throw fail("音乐来源配置无效", 502); }
    const u = c?.source_upload;
    if (u?.service_enabled !== true || s?.features?.source_upload !== true) throw fail("音乐来源上传未开放", 403);
    if (!Number.isSafeInteger(u.max_bytes) || u.max_bytes <= 0 || !Number.isFinite(u.max_duration_seconds) || u.max_duration_seconds <= 0 || !Array.isArray(u.allowed_mime_types) || !u.allowed_mime_types.every((v: unknown) => typeof v === "string")) throw fail("音乐来源配置无效", 502);
    return { maxBytes: Math.min(maxBytes, u.max_bytes), maxDuration: Math.min(600, u.max_duration_seconds), mimes: u.allowed_mime_types };
  }
  async function bytesFor(session: IdentitySession, projectId: string, assetId: string, access: ProjectAccess) {
    const asset = assets.get(session.userId, projectId, assetId, access);
    if (!Number.isSafeInteger(asset.size) || asset.size <= 0 || asset.size > maxBytes) throw fail("音乐来源大小超出限制", 413);
    let reader: { read(): Promise<{ done: boolean; value?: Uint8Array }>; cancel(): Promise<void> } | undefined;
    const controller = new AbortController();
    let cancellation: Promise<void> | undefined;
    const timer = setTimeout(() => { controller.abort(); if (reader) cancellation = reader.cancel().catch(() => {}); }, 90000);
    try {
      const { response } = await assets.download(session.userId, projectId, assetId, undefined, access, controller.signal);
      if (!response.ok || !response.body) { await response.body?.cancel().catch(() => {}); throw fail("素材读取失败", 503); }
      reader = response.body.getReader();
      if (controller.signal.aborted) throw fail("素材读取超时", 503);
      const chunks: Uint8Array[] = []; let size = 0;
      while (true) {
        const part = await reader.read();
        if (controller.signal.aborted) throw fail("素材读取超时", 503);
        if (part.done) break;
        if (!part.value) throw fail("素材读取失败", 503);
        size += part.value.byteLength;
        if (size > asset.size || size > maxBytes) throw fail("素材大小不一致", 409);
        chunks.push(part.value);
      }
      if (size !== asset.size) throw fail("素材大小不一致", 409);
      return { asset, bytes: Buffer.concat(chunks, size) };
    } catch (error) {
      if (controller.signal.aborted) throw fail("素材读取超时", 503);
      throw error;
    } finally {
      clearTimeout(timer);
      if (reader) await (cancellation ?? reader.cancel()).catch(() => {});
    }
  }
  async function inspect(bytes: Uint8Array, limits: Limits) {
    if (bytes.byteLength > limits.maxBytes) throw fail("音乐来源大小超出限制", 413);
    let mime = detectMimeType(bytes, "application/octet-stream");
    if (mime === "video/mp4") mime = "audio/mp4";
    if (!limits.mimes.includes(mime)) throw fail("不支持的音乐来源格式", 415);
    const tools = await getToolStatus(join(dirname(database.directory), "ffmpeg", target), "auto", translateError);
    if (!tools.ffprobe.path || tools.ffprobe.error) throw fail("验证音乐来源需要可用的 FFprobe", 503);
    const directory = await mkdtemp(join(tmpdir(), "toneMusicProbe-"));
    const path = join(directory, "source");
    let text: string, code: number;
    try {
      await writeFile(path, bytes, { flag: "wx", mode: 0o600 });
      if (process.platform !== "darwin" && process.platform !== "linux") throw fail("当前平台无法限制音频探测内存", 503);
      const child = Bun.spawn([tools.ffprobe.path, "-v", "error", "-protocol_whitelist", "file", "-show_entries", "format=format_name,duration:stream=codec_type,codec_name,duration:stream_disposition=attached_pic", "-of", "json", "-i", path], { stdin: "ignore", stdout: "pipe", stderr: "ignore", timeout: 30000, windowsHide: true, env: { LANG: "C" } });
      let invalid = false;
      let exited = false;
      void child.exited.then(() => { exited = true; });
      let polling: Promise<void> | undefined;
      const monitor = setInterval(() => {
        if (polling) return;
        polling = (async () => {
          try {
            const ps = Bun.spawn(["/bin/ps", "-o", "rss=", "-p", String(child.pid)], { stdin: "ignore", stdout: "pipe", stderr: "ignore", timeout: 1000, env: { LANG: "C" } });
            const [rss, exit] = await Promise.all([ps.stdout.text(), ps.exited]);
            if (!exited && (exit !== 0 || !rss.trim() || !Number.isFinite(Number(rss.trim())) || Number(rss.trim()) > 256 * 1024)) { invalid = true; child.kill(); }
          } catch { invalid = true; child.kill(); }
        })().finally(() => { polling = undefined; });
      }, 50);
      const reader = child.stdout.getReader();
      const chunks: Uint8Array[] = []; let size = 0;
      try {
        while (true) {
          const part = await reader.read();
          if (part.done) break;
          size += part.value.byteLength;
          if (size > 65536) { invalid = true; child.kill(); break; }
          chunks.push(part.value);
        }
        code = await child.exited;
        text = Buffer.concat(chunks).toString("utf8");
      } finally {
        clearInterval(monitor);
        await reader.cancel().catch(() => {});
        await child.exited;
        await polling;
      }
      if (invalid) throw fail("音乐来源探测超出资源限制", 422);
    } finally {
      await unlink(path).catch((error: NodeJS.ErrnoException) => { if (error.code !== "ENOENT") throw error; });
      await rmdir(directory);
    }
    let info: any; try { info = JSON.parse(text); } catch { throw fail("音乐来源无法解析", 422); }
    const formats: Record<string, string> = { "audio/mpeg": "mp3", "audio/wav": "wav", "audio/flac": "flac", "audio/mp4": "mov", "audio/aac": "aac", "audio/ogg": "ogg" };
    const codecs: Record<string, string[]> = { "audio/mpeg": ["mp3"], "audio/flac": ["flac"], "audio/mp4": ["aac"], "audio/aac": ["aac"], "audio/ogg": ["vorbis", "opus"] };
    const streams = info?.streams;
    const audio = Array.isArray(streams) ? streams.filter(stream => stream.codec_type === "audio") : [];
    const other = Array.isArray(streams) ? streams.filter(stream => stream.codec_type !== "audio") : [];
    if (code !== 0 || !info?.format?.format_name?.split(",").includes(formats[mime]) || audio.length !== 1 || other.some(stream => !["audio/mpeg", "audio/flac"].includes(mime) || stream.codec_type !== "video" || stream.disposition?.attached_pic !== 1 || !["mjpeg", "png"].includes(stream.codec_name)) || (codecs[mime] && !codecs[mime].includes(audio[0].codec_name)) || (mime === "audio/wav" && !/^(pcm_[suif]|pcm_f)/.test(audio[0].codec_name ?? ""))) throw fail("音乐来源格式无效", 422);
    const duration = Number(info.format.duration ?? audio[0].duration);
    if (!Number.isFinite(duration) || duration <= 0) throw fail("无法确定音乐来源时长", 422);
    if (duration > limits.maxDuration) throw fail("音乐来源时长超出限制", 413);
    return { mime, sha256: createHash("sha256").update(bytes).digest("hex") };
  }
  async function update(session: IdentitySession, projectId: string, r: Receipt, response: Response) {
    if (!response.ok) throw fail("音乐来源服务请求失败", response.status >= 500 ? 503 : response.status);
    let data: any; try { data = await response.json(); } catch { throw fail("音乐来源响应无效", 502); }
    if (!/^upl_[a-f0-9]{32}$/.test(data?.upload_id) || data.request_id !== r.requestId || data.bytes !== r.bytes || !states.has(data.state) || !Number.isSafeInteger(data.expires_at) || data.expires_at < 0 || (r.uploadId && r.uploadId !== data.upload_id)) throw fail("音乐来源响应无效", 502);
    if (data.state === "ready" && (typeof data.mime_type !== "string" || data.mime_type !== r.contentType || !Number.isSafeInteger(data.duration_ms) || data.duration_ms <= 0)) throw fail("音乐来源响应无效", 502);
    r.uploadId = data.upload_id; r.state = data.state; r.expiresAt = data.expires_at * 1000;
    delete r.mimeType; delete r.durationMs; delete r.error;
    if (data.state === "ready") { r.mimeType = data.mime_type; r.durationMs = data.duration_ms; }
    if (typeof data.error_code === "string" && /^[a-z0-9_]{1,80}$/.test(data.error_code)) r.error = data.error_code;
    save(session.userId, projectId, r); return view(r);
  }
  async function query(session: IdentitySession, projectId: string, r: Receipt) {
    const path = r.uploadId ? `${base}/${r.uploadId}` : `${base}?request_id=${encodeURIComponent(r.requestId)}`;
    const response = await partner.request(session, path);
    if (response.status === 404 && !r.uploadId) return view(r);
    return update(session, projectId, r, response);
  }
  function key(session: IdentitySession, requestId: string) { return `${session.userId}:${requestId}`; }
  return {
    async create(session: IdentitySession, input: { projectId: string; requestId: string; assetId: string }, access: ProjectAccess) {
      if (!uuid.test(input.requestId)) throw fail("请求标识无效", 400);
      return serialize(key(session, input.requestId), async () => {
        projects.get(session.userId, input.projectId, access);
        const existing = db.query<{ projectId: string; sealed: string }, [string, string]>("SELECT projectId,sealed FROM musicSourceUploads WHERE userId=? AND requestId=?").get(session.userId, input.requestId);
        if (existing) {
          if (existing.projectId !== input.projectId) throw fail("请求标识已用于其他素材", 409);
          const r = load(session, input, access);
          if (r.assetId !== input.assetId) throw fail("请求标识已用于其他素材", 409);
          return query(session, input.projectId, r);
        }
        const release = slot(session.userId);
        try {
          const limit = await limits(session);
          const source = await bytesFor(session, input.projectId, input.assetId, access);
          const inspected = await inspect(source.bytes, limit);
          const r: Receipt = { requestId: input.requestId, state: "unknown", bytes: source.bytes.byteLength, name: source.asset.name, issuer: session.profile.issuer, subject: session.profile.subject, assetId: input.assetId, sha256: inspected.sha256, contentType: inspected.mime, putAttempted: false };
          save(session.userId, input.projectId, r);
          const response = await partner.request(session, base, { method: "POST", body: { request_id: r.requestId, bytes: r.bytes, sha256: r.sha256, content_type: r.contentType } });
          return await update(session, input.projectId, r, response);
        } finally { release(); }
      });
    },
    async content(session: IdentitySession, input: { projectId: string; requestId: string }, access: ProjectAccess) {
      return serialize(key(session, input.requestId), async () => {
        const r = load(session, input, access);
        if (r.state !== "awaiting_content" || r.putAttempted || !r.uploadId) return query(session, input.projectId, r);
        const release = slot(session.userId);
        try {
          const limit = await limits(session);
          const source = await bytesFor(session, input.projectId, r.assetId, access);
          const inspected = await inspect(source.bytes, limit);
          if (source.bytes.byteLength !== r.bytes || inspected.sha256 !== r.sha256 || inspected.mime !== r.contentType) throw fail("素材内容已变化", 409);
          const connection = await partner.status(session);
          if (!connection.configured || !connection.connected) throw Object.assign(fail("请重新连接音乐服务", 409), { code: "MUSIC_CONNECTION_REQUIRED" });
          r.putAttempted = true; r.state = "processing"; save(session.userId, input.projectId, r);
          const response = await partner.request(session, `${base}/${r.uploadId}/content`, { method: "PUT", body: source.bytes, contentType: "application/octet-stream" });
          return await update(session, input.projectId, r, response);
        } finally { release(); }
      });
    },
    async status(session: IdentitySession, input: { projectId: string; requestId: string }, access: ProjectAccess) {
      return serialize(key(session, input.requestId), async () => query(session, input.projectId, load(session, input, access)));
    },
    async ensureUpload(session: IdentitySession, projectId: string, uploadId: string, access: ProjectAccess): Promise<MusicUpload> {
      projects.get(session.userId, projectId, access);
      if (!/^upl_[a-f0-9]{32}$/.test(uploadId)) throw fail("音乐来源不存在", 404);
      const rows = db.query<{ requestId: string; sealed: string }, [string, string]>("SELECT requestId,sealed FROM musicSourceUploads WHERE userId=? AND projectId=?").all(session.userId, projectId);
      const row = rows.find(item => {
        const r = unseal<Receipt>(item.sealed, context(session.userId, item.requestId));
        return r.uploadId === uploadId && r.issuer === session.profile.issuer && r.subject === session.profile.subject;
      });
      if (!row) throw fail("音乐来源不存在", 404);
      return serialize(key(session, row.requestId), async () => {
        const r = load(session, { projectId, requestId: row.requestId }, access);
        if (r.uploadId !== uploadId || r.state !== "ready" || !r.expiresAt || r.expiresAt <= Date.now()) throw fail("音乐来源不可用或已过期", 409);
        const current = await query(session, projectId, r);
        if (current.state !== "ready" || !current.expiresAt || current.expiresAt <= Date.now()) throw fail("音乐来源不可用或已过期", 409);
        return current;
      });
    },
    async remove(session: IdentitySession, input: { projectId: string; requestId: string }, access: ProjectAccess) {
      return serialize(key(session, input.requestId), async () => {
        const r = load(session, input, access);
        if (!r.uploadId) { await query(session, input.projectId, r); if (!r.uploadId) return view(r); }
        const response = await partner.request(session, `${base}/${r.uploadId}`, { method: "DELETE" });
        if (!response.ok) throw fail("音乐来源删除未确认", response.status >= 500 ? 503 : response.status);
        r.state = "deleted"; save(session.userId, input.projectId, r); return view(r);
      });
    },
  };
}
