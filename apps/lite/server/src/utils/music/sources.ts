import { z } from "zod";
import type { MusicSource } from "@coda/music";
import type { IdentitySession } from "@coda/identity/types";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { CloudTask, CloudTaskData, ProjectAccess } from "@/utils/cloud/types";
import type { createCloudProjects } from "@/utils/cloud/projects";
import type { createMusicSourceUploads } from "@/utils/music/sourceUploads";
import type { createMusicPartner } from "@coda/music-server/partner";

const workLifetime = 14 * 24 * 60 * 60 * 1000;
const taskSchema = z.object({ task_id: z.string(), status: z.string(), result: z.object({
  clips: z.array(z.object({ index: z.number().int().nonnegative().safe(), audio_artifact: z.string().nullish() })).optional(),
  files: z.array(z.object({ artifact: z.string().min(1), type: z.string().nullish() })).optional(),
}).optional() });
const unavailable = (status: number) => Object.assign(new Error("音乐来源不可用或已过期"), { status, localSourceFailure: true });

export function createMusicSources({ db, unseal }: CloudDatabase, projects: ReturnType<typeof createCloudProjects>, uploads: ReturnType<typeof createMusicSourceUploads>, partner: ReturnType<typeof createMusicPartner>) {
  function localWorks(session: IdentitySession, projectId: string, access: ProjectAccess) {
    projects.get(session.userId, projectId, access);
    const tasks = db.query<CloudTask, [string, string]>("SELECT * FROM tasks WHERE userId=? AND projectId=? AND state='succeeded' ORDER BY createdAt DESC,id").all(session.userId, projectId);
    return tasks.flatMap(task => {
      const data = unseal<CloudTaskData>(task.sealed, `tasks:${task.id}`);
      if (!task.upstreamTaskId || data.issuer !== session.profile.issuer || !("kind" in data.request) || data.result?.code !== 200) return [];
      const result = data.result.data;
      if (!result || Array.isArray(result) || result.kind !== "media") return [];
      const expiresAt = task.createdAt + workLifetime;
      if (!Number.isSafeInteger(task.createdAt) || task.createdAt > Date.now() || expiresAt <= Date.now()) return [];
      return result.assets.flatMap(asset => {
        const music = asset.music;
        if (asset.mediaType !== "audio" || music?.upstreamTaskId !== task.upstreamTaskId || !Number.isSafeInteger(music.clip) || music.clip! < 0) return [];
        return [{ taskId: task.upstreamTaskId!, clip: music.clip!, title: music.title || "", createdAt: task.createdAt, expiresAt, ...(typeof music.duration === "number" && Number.isFinite(music.duration) && music.duration >= 0 ? { duration: music.duration } : {}) }];
      });
    });
  }
  function assertLocal(session: IdentitySession, projectId: string, sources: readonly MusicSource[], access: ProjectAccess) {
    projects.get(session.userId, projectId, access);
    const works = localWorks(session, projectId, access);
    for (const source of sources) {
      if (source.kind === "work") {
        if (!works.some(work => work.taskId === source.taskId && work.clip === source.clip)) throw unavailable(404);
      } else if (source.kind === "upload") {
        const rows = db.query<{ requestId: string; sealed: string }, [string, string]>("SELECT requestId,sealed FROM musicSourceUploads WHERE userId=? AND projectId=?").all(session.userId, projectId);
        const found = rows.some(row => {
          const r = unseal<{ issuer: string; subject: string; uploadId?: string; state: string; expiresAt?: number }>(row.sealed, `musicSourceUploads:${session.userId}:${row.requestId}`);
          return r.issuer === session.profile.issuer && r.subject === session.profile.subject && r.uploadId === source.uploadId && r.state === "ready" && !!r.expiresAt && r.expiresAt > Date.now();
        });
        if (!found) throw unavailable(409);
      } else throw unavailable(400);
    }
  }
  async function remote(session: IdentitySession, taskId: string) {
    const response = await partner.request(session, `/music/v1/tasks/${encodeURIComponent(taskId)}`);
    if (!response.ok) throw unavailable(response.status === 404 ? 404 : response.status >= 500 ? 503 : response.status);
    let raw: unknown;
    try { raw = await response.json(); } catch { throw unavailable(502); }
    const parsed = taskSchema.safeParse(raw);
    if (!parsed.success || parsed.data.task_id !== taskId) throw unavailable(502);
    if (!["succeeded", "completed", "success"].includes(parsed.data.status.toLowerCase())) throw unavailable(409);
    const clips = parsed.data.result?.clips ?? [];
    const indices = new Set(clips.map(clip => clip.index));
    if (indices.size !== clips.length) throw unavailable(502);
    const entries = clips.map(clip => ({ index: clip.index, artifact: clip.audio_artifact }));
    let index = 0;
    for (const file of parsed.data.result?.files ?? []) {
      if (file.type !== "audio") continue;
      while (indices.has(index)) index++;
      indices.add(index);
      entries.push({ index: index++, artifact: file.artifact });
    }
    const artifacts = entries.flatMap(entry => entry.artifact ? [entry.artifact] : []);
    if (new Set(artifacts).size !== artifacts.length) throw unavailable(502);
    return new Set(entries.filter(entry => typeof entry.artifact === "string" && entry.artifact.length <= 256 && entry.artifact.length > 0 && entry.artifact === entry.artifact.trim() && !/[\u0000-\u001f\u007f]/.test(entry.artifact)).map(entry => entry.index));
  }
  async function ensure(session: IdentitySession, projectId: string, sources: readonly MusicSource[], access: ProjectAccess) {
    assertLocal(session, projectId, sources, access);
    const checked = new Map<string, Set<number>>();
    for (const source of sources) {
      if (source.kind === "upload") await uploads.ensureUpload(session, projectId, source.uploadId, access);
      else {
        let indices = checked.get(source.taskId);
        if (!indices) { indices = await remote(session, source.taskId); checked.set(source.taskId, indices); }
        if (!indices.has(source.clip)) throw unavailable(409);
      }
    }
    assertLocal(session, projectId, sources, access);
  }
  async function list(session: IdentitySession, projectId: string, access: ProjectAccess) {
    const works = localWorks(session, projectId, access);
    const checked = new Map<string, Set<number>>();
    for (const work of works) if (!checked.has(work.taskId)) {
      try { checked.set(work.taskId, await remote(session, work.taskId)); }
      catch (error) { if ([404, 409].includes((error as { status?: number }).status ?? 0)) checked.set(work.taskId, new Set()); else throw error; }
    }
    const current = localWorks(session, projectId, access);
    return { works: current.filter(work => checked.get(work.taskId)?.has(work.clip)) };
  }
  return { ensure, assertLocal, list };
}
