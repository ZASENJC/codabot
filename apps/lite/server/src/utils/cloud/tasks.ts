import { createHash } from "node:crypto";
import type { IdentitySession } from "@coda/identity/types";
import { resolveMusicVariant } from "@coda/music";
import type { GeneratedMedia, MediaGenerationRequest, MediaType, MusicGenerationRequest } from "@coda/media/types";
import { error, errorFromCause, success } from "@/lib/responseFormat";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { CloudIdentity } from "@/utils/cloud/identity";
import type { createMusicRuntime } from "@coda/music-server/runtime";
import type { createCloudProjects } from "@/utils/cloud/projects";
import type { createCloudMedia } from "@/utils/cloud/media";
import { assertNoLegacyRelay, hasUnresolvedLegacyRelay, legacyRelayConflictMessage, type CloudTask, type CloudTaskData, type ProjectAccess } from "@/utils/cloud/types";
import type { createMusicSources } from "@/utils/music/sources";

type ActiveTask = { projectId: string; userId: string; controller: AbortController; done: Promise<void> };

export class TaskNotCreatedError extends Error {
  constructor(message: string, readonly status: number, readonly requestId: string) { super(message); }
}

function canonical(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonical);
  if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).sort(([a], [b]) => a.localeCompare(b)).map(([key, item]) => [key, canonical(item)]));
  return value;
}

export function createCloudTasks(database: CloudDatabase, projects: ReturnType<typeof createCloudProjects>, identity: CloudIdentity,
  musicRuntime: ReturnType<typeof createMusicRuntime>, musicSources: ReturnType<typeof createMusicSources>, media: ReturnType<typeof createCloudMedia>, enabled: boolean, musicPartner: ReturnType<typeof import("@coda/music-server/partner").createMusicPartner>) {
  const { db, seal, unseal } = database;
  const active = new Map<string, ActiveTask>();
  let stopped = false;
  let preferQueued = false;
  // running 已跨过提交边界；重启后只能按 unknown 查询恢复，绝不能自动重发付费 POST。
  db.query("UPDATE tasks SET state='unknown',updatedAt=? WHERE state='running'").run(Date.now());

  function getRecord(userId: string, id: string) {
    const task = db.query<CloudTask, [string, string]>("SELECT * FROM tasks WHERE id=? AND userId=?").get(id, userId);
    if (!task) throw Object.assign(new Error("任务不存在"), { status: 404 });
    return task;
  }

  function get(userId: string, id: string, access?: ProjectAccess) {
    const task = getRecord(userId, id);
    projects.get(userId, task.projectId, access);
    return task;
  }

  function dataOf(task: CloudTask) {
    return unseal<CloudTaskData>(task.sealed, `tasks:${task.id}`);
  }

  function schedule(task: CloudTask, data: CloudTaskData, state = task.state) {
    const eligible = task.providerId === "newApi" && !data.recoveryBlocked && !hasUnresolvedLegacyRelay(data) &&
      (state === "queued" || ((state === "unknown" || state === "failed") && (task.upstreamTaskId || "kind" in data.request) &&
        (data.recoveryRequested || (state === "unknown" && !data.trackingStopped))));
    if (!eligible) { db.query("DELETE FROM taskSchedule WHERE taskId=?").run(task.id); return; }
    if (active.has(task.id) && !data.recoveryRequested) return;
    const dueAt = state === "queued" || data.recoveryRequested ? 0 : data.recoveryAfter ?? 0;
    db.query("INSERT INTO taskSchedule(taskId,dueAt) VALUES(?,?) ON CONFLICT(taskId) DO UPDATE SET dueAt=excluded.dueAt").run(task.id, dueAt);
  }

  function saveData(task: CloudTask, data: CloudTaskData) {
    db.transaction(() => {
      db.query("UPDATE tasks SET sealed=?,updatedAt=? WHERE id=?").run(seal(data, `tasks:${task.id}`), Date.now(), task.id);
      schedule(getRecord(task.userId, task.id), data);
    })();
  }

  for (const task of db.query<CloudTask, []>("SELECT * FROM tasks WHERE state IN ('queued','unknown','failed')").all()) {
    let data: CloudTaskData;
    try { data = dataOf(task); } catch { continue; }
    if (hasUnresolvedLegacyRelay(data)) {
      data.recoveryBlocked = true;
      delete data.recoveryRequested;
      delete data.recoveryAfter;
      const blockedState: CloudTask["state"] = task.state === "queued" ? "unknown" : task.state;
      db.transaction(() => {
        db.query("UPDATE tasks SET state=?,sealed=?,updatedAt=? WHERE id=?").run(blockedState, seal(data, `tasks:${task.id}`), Date.now(), task.id);
        db.query("DELETE FROM taskSchedule WHERE taskId=?").run(task.id);
      })();
      continue;
    }
    schedule(task, data);
  }

  function view(task: CloudTask) {
    const data = dataOf(task);
    const legacyRelayResult = (task.state === "queued" || task.state === "running" || task.state === "unknown" || task.state === "failed") && hasUnresolvedLegacyRelay(data)
      ? error(legacyRelayConflictMessage, null, 409)
      : undefined;
    const state = legacyRelayResult && task.state === "queued" ? "unknown" : task.state;
    const result = legacyRelayResult ?? (state === "unknown" && !data.result
      ? error("生成结果待确认，请勿重复提交；可保留原请求标识联系管理员查询", null, 409) : data.result);
    const adapted = "kind" in data.request && result?.code === 200 && Array.isArray(result.data)
      ? { ...result, data: { kind: "media" as const, assets: result.data } } : result;
    const input = "kind" in data.request ? data.request.input : data.request;
    return { id: task.id, requestId: task.requestId, projectId: task.projectId, state, mediaType: data.mediaType, modelId: input.modelId, prompt: input.prompt, result: adapted, evidence: data.evidence, trackingStopped: data.trackingStopped, createdAt: task.createdAt, updatedAt: task.updatedAt };
  }

  function status(userId: string, projectId: string, requestIds: string[], access?: ProjectAccess) {
    projects.get(userId, projectId, access);
    return requestIds.map(requestId => {
      const task = db.query<CloudTask, [string, string, string]>("SELECT * FROM tasks WHERE userId=? AND projectId=? AND requestId=?").get(userId, projectId, requestId);
      if (!task) return { taskId: requestId, result: error("任务不存在", null, 404) };
      const snapshot = view(task);
      return { taskId: requestId, state: snapshot.state, result: snapshot.result, evidence: snapshot.evidence };
    });
  }

  async function recover(session: IdentitySession, projectId: string, requestId: string, access: ProjectAccess) {
    const current = await identity.authenticateStoredSession(session.id);
    if (current.userId !== session.userId || current.profile.issuer !== session.profile.issuer) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
    projects.get(current.userId, projectId, { ...access, action: "produce" });
    const task = db.query<CloudTask, [string, string, string]>("SELECT * FROM tasks WHERE userId=? AND projectId=? AND requestId=?").get(current.userId, projectId, requestId);
    if (!task) throw Object.assign(new Error("任务不存在"), { status: 404 });
    const data = dataOf(task);
    if (!data.issuer || data.issuer !== current.profile.issuer) throw Object.assign(new Error("任务不存在"), { status: 404 });
    if (!("kind" in data.request) || data.request.requestId !== task.requestId) throw Object.assign(new Error("音乐任务记录无效"), { status: 409 });
    assertDeviceAccess({ ...data, sessionId: current.id, channel: access.channel, deviceId: access.deviceId });
    assertNoLegacyRelay(data);
    if (active.has(task.id)) throw Object.assign(new Error("任务正在处理中，请稍后再查询"), { status: 409 });
    if (!("kind" in data.request) || !(task.state === "unknown" || (task.state === "failed" && task.upstreamTaskId))) throw Object.assign(new Error("任务不能恢复"), { status: 409 });
    let finish!: () => void;
    const entry: ActiveTask = { userId: task.userId, projectId, controller: new AbortController(), done: new Promise<void>(resolve => { finish = resolve; }) };
    active.set(task.id, entry);
    try {
      const previousSessionId = data.sessionId;
      entry.controller.signal.throwIfAborted();
      const verified = await identity.authenticateStoredSession(current.id);
      if (verified.userId !== current.userId || verified.profile.issuer !== current.profile.issuer) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
      entry.controller.signal.throwIfAborted();
      projects.get(current.userId, projectId, { ...access, action: "produce" });
      assertDeviceAccess({ ...data, sessionId: current.id, channel: access.channel, deviceId: access.deviceId });
      const latest = getRecord(task.userId, task.id);
      const latestData = dataOf(latest);
      assertNoLegacyRelay(latestData);
      if (latest.state !== task.state || latestData.sessionId !== previousSessionId) throw Object.assign(new Error("任务状态已变化，请重新查询"), { status: 409 });
      latestData.sessionId = current.id;
      latestData.channel = access.channel;
      latestData.deviceId = access.deviceId;
      delete latestData.recoveryBlocked;
      latestData.recoveryRequested = true;
      saveData(latest, latestData);
      return { taskId: requestId };
    } finally {
      active.delete(task.id);
      finish();
      tick();
    }
  }

  function list(userId: string, projectId: string, limit: number, offset: number, access?: ProjectAccess) {
    projects.get(userId, projectId, access);
    return db.query<CloudTask, [string, string, number, number]>("SELECT * FROM tasks WHERE userId=? AND projectId=? ORDER BY createdAt DESC,id LIMIT ? OFFSET ?")
      .all(userId, projectId, limit, offset).map(view);
  }

  function assertDeviceAccess(data: CloudTaskData) {
    identity.assertDeviceAccess(data);
  }

  async function refresh(task: CloudTask, data: CloudTaskData) {
    assertDeviceAccess(data);
    const current = await identity.authenticateStoredSession(data.sessionId);
    if (current.userId !== task.userId || (data.issuer !== undefined && current.profile.issuer !== data.issuer)) {
      throw Object.assign(new Error("任务登录身份或站点已失效"), { status: 401 });
    }
    assertDeviceAccess(data);
    data.issuer ??= current.profile.issuer;
    projects.get(task.userId, task.projectId, { channel: data.channel === "device" ? "device" : "web", action: "produce" });
    return current;
  }

  async function entitledModel(session: IdentitySession, task: CloudTask, data: CloudTaskData) {
    const historicalProvider = "providerId" in data.request ? data.request.providerId : "newApi";
    if (task.providerId !== "newApi" || historicalProvider !== "newApi") throw Object.assign(new Error("旧供应商任务不能由站点媒体协议继续"), { status: 409 });
    const modelId = "kind" in data.request ? data.request.input.modelId : data.request.modelId;
    const models = "kind" in data.request ? await musicRuntime.models(session) : await musicRuntime.ordinaryModels(session);
    const model = models.find(item => item.modelId === modelId && item.type === data.mediaType);
    if (!model) {
      if ("kind" in data.request && task.state === "queued") throw Object.assign(new Error("音乐模型已关闭，任务未派发，请重新提交"), { status: 409, code: "MUSIC_MODEL_CHANGED", submissionOutcome: "rejected", noCharge: true });
      throw Object.assign(new Error("所选媒体模型未开放"), { status: 400 });
    }
    return model;
  }

  function historicalMusicModel(task: CloudTask, data: CloudTaskData) {
    if (!("kind" in data.request) || data.request.kind !== "music" || data.request.requestId !== task.requestId || task.providerId !== "newApi" || data.mediaType !== "audio") throw Object.assign(new Error("音乐任务协议无效"), { status: 409 });
    const model = data.generationModel ?? data.musicModel;
    if (model && (model.modelId !== data.request.input.modelId || model.type !== "audio" || model.protocol !== "newApiMusicAsync")) throw Object.assign(new Error("音乐任务模型记录无效"), { status: 409 });
    if (model) return model;
    // ACT: 旧任务只需固定音乐查询协议，不推断模型能力或重新提交。
    return { modelId: data.request.input.modelId, label: data.request.input.modelId, providerLabel: "站点模型", type: "audio" as const, protocol: "newApiMusicAsync" as const };
  }

  function historicalOrdinaryModel(task: CloudTask, data: CloudTaskData) {
    if ("kind" in data.request || task.providerId !== "newApi") throw Object.assign(new Error("历史任务缺少可信媒体协议"), { status: 409 });
    const model = data.generationModel;
    if (!model || model.modelId !== data.request.modelId || model.type !== data.mediaType || !model.protocol) {
      throw Object.assign(new Error("历史任务缺少可信媒体协议"), { status: 409 });
    }
    return model;
  }

  async function submit(session: IdentitySession, projectId: string, requestId: string, mediaType: MediaType, request: MediaGenerationRequest | MusicGenerationRequest, access?: ProjectAccess) {
    projects.get(session.userId, projectId, access);
    if (!enabled) throw Object.assign(new Error("服务端尚未启用媒体生成"), { status: 503 });
    const current = await identity.authenticateStoredSession(session.id);
    if (current.userId !== session.userId || current.profile.issuer !== session.profile.issuer) {
      throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
    }
    const taskData: CloudTaskData = { sessionId: current.id, issuer: current.profile.issuer, mediaType, request, channel: access?.channel ?? "web", deviceId: access?.deviceId, ...("kind" in request ? { musicAuth: "account" as const } : {}) };
    const modelId = "kind" in request ? request.input.modelId : request.modelId;
    if ("kind" in request && request.requestId !== requestId) throw Object.assign(new Error("音乐请求标识不匹配"), { status: 400 });
    const { outputDirectory: _outputDirectory, ...publicInput } = request;
    const hashInput = { projectId, mediaType, modelId, input: publicInput };
    const requestHash = createHash("sha256").update(JSON.stringify("kind" in request ? canonical(hashInput) : hashInput)).digest("hex");
    assertDeviceAccess(taskData);
    const previous = db.query<CloudTask, [string, string]>("SELECT * FROM tasks WHERE userId=? AND requestId=?").get(session.userId, requestId);
    if (previous) {
      if (previous.requestHash !== requestHash) throw Object.assign(new Error("原请求标识已用于其他内容，请查询原任务"), { status: 409 });
      if (["queued", "running", "unknown", "failed"].includes(previous.state)) assertNoLegacyRelay(dataOf(previous));
      return { taskId: requestId, ...view(previous) };
    }
    const models = "kind" in request ? await musicRuntime.models(current) : await musicRuntime.ordinaryModels(current);
    const model = models.find(item => item.modelId === modelId && item.type === mediaType);
    const sourceAccess: ProjectAccess = { channel: taskData.channel ?? "web", action: "produce", deviceId: taskData.deviceId };
    if ("kind" in request && model) {
      try { media.validate(model, mediaType, request); }
      catch (cause) {
        if ((cause as { status?: number })?.status !== 400) throw cause;
        throw new TaskNotCreatedError("媒体请求不符合模型能力", 400, requestId);
      }
      if (model.music) {
        resolveMusicVariant(model.music, request.input.variantId);
        const variantId = request.input.variantId ?? model.music.defaultVariantId ?? model.music.variants?.[0]?.id;
        taskData.request = { ...request, input: { ...request.input, ...(variantId ? { variantId } : {}) } };
      }
      try { await musicSources.ensure(current, projectId, request.input.sources ?? [], sourceAccess); }
      catch (cause) {
        const status = (cause as { status?: number })?.status;
        if (status !== 400 && status !== 404 && status !== 409 && status !== 501) throw cause;
        throw new TaskNotCreatedError("音乐来源不可用", status, requestId);
      }
    }
    const verified = await identity.authenticateStoredSession(current.id);
    if (verified.userId !== current.userId || verified.profile.issuer !== current.profile.issuer || verified.profile.subject !== current.profile.subject) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
    assertDeviceAccess(taskData);
    const result = db.transaction(() => {
      const previous = db.query<CloudTask, [string, string]>("SELECT * FROM tasks WHERE userId=? AND requestId=?").get(session.userId, requestId);
      if (previous) {
        if (previous.requestHash !== requestHash) throw Object.assign(new Error("原请求标识已用于其他内容，请查询原任务"), { status: 409 });
        if (["queued", "running", "unknown", "failed"].includes(previous.state)) assertNoLegacyRelay(dataOf(previous));
        return { taskId: requestId, ...view(previous) };
      }
      const live = db.query<{ expiresAt: number }, [string, string]>("SELECT expiresAt FROM sessions WHERE id=? AND userId=?").get(current.id, current.userId);
      if (!live || live.expiresAt <= Date.now()) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
      projects.get(current.userId, projectId, sourceAccess);
      assertDeviceAccess(taskData);
      if (!model) throw new TaskNotCreatedError("所选媒体模型未开放", 400, requestId);
      try { media.validate(model, mediaType, request); }
      catch (cause) {
        if ((cause as { status?: number })?.status !== 400) throw cause;
        throw new TaskNotCreatedError("媒体请求不符合模型能力", 400, requestId);
      }
      if ("kind" in request) {
        try {
          musicSources.assertLocal(current, projectId, request.input.sources ?? [], sourceAccess);
        } catch (cause) {
          const status = (cause as { status?: number })?.status;
          if (status !== 400 && status !== 404 && status !== 409 && status !== 501) throw cause;
          throw new TaskNotCreatedError("音乐来源不可用", status, requestId);
        }
      }
      const pending = db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM tasks WHERE userId=? AND state IN ('queued','running')").get(session.userId)!.count;
      if (pending >= 20) throw new TaskNotCreatedError("待处理任务过多，请等待完成", 429, requestId);
      // ACT: 每用户最多保存 10000 条请求记录；归档必须保留幂等收据，不能释放原请求标识。
      const count = db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM tasks WHERE userId=?").get(session.userId)!.count;
      if (count >= 10000) throw new TaskNotCreatedError("任务记录已达到上限，请联系管理员归档", 409, requestId);
      const id = crypto.randomUUID();
      const now = Date.now();
      const data: CloudTaskData = { ...taskData, sessionId: current.id, generationModel: model, ...("kind" in request ? { musicModel: model } : {}) };
      db.query("INSERT INTO tasks(id,userId,projectId,requestId,requestHash,state,providerId,sealed,createdAt,updatedAt) VALUES(?,?,?,?,?,'queued','newApi',?,?,?)")
        .run(id, session.userId, projectId, requestId, requestHash, seal(data, `tasks:${id}`), now, now);
      const task = get(session.userId, id);
      schedule(task, data);
      return { taskId: requestId, ...view(task) };
    })();
    tick();
    return result;
  }

  function cancel(userId: string, projectId: string, requestIds: string[], access?: ProjectAccess) {
    projects.get(userId, projectId, access);
    for (const requestId of requestIds) {
      const task = db.query<CloudTask, [string, string, string]>("SELECT * FROM tasks WHERE userId=? AND projectId=? AND requestId=?").get(userId, projectId, requestId);
      if (!task || !["queued", "running", "unknown"].includes(task.state)) continue;
      const data = dataOf(task);
      const legacyRelay = hasUnresolvedLegacyRelay(data);
      if (legacyRelay) {
        data.recoveryBlocked = true;
        delete data.recoveryRequested;
        delete data.recoveryAfter;
      } else if (task.state === "queued") data.result = error<GeneratedMedia[]>("任务已取消", null, 499);
      else if ("kind" in data.request) { data.trackingStopped = true; delete data.recoveryRequested; }
      else data.recoveryBlocked = true;
      db.transaction(() => {
        db.query("UPDATE tasks SET state=?,sealed=?,updatedAt=? WHERE id=? AND state=?")
          .run(!legacyRelay && task.state === "queued" ? "cancelled" : "unknown", seal(data, `tasks:${task.id}`), Date.now(), task.id, task.state);
        schedule(getRecord(userId, task.id), data);
      })();
      active.get(task.id)?.controller.abort(new Error("生成已取消；上游处理结果待确认"));
    }
  }

  async function execute(task: CloudTask) {
    const running = active.get(task.id)!;
    try {
      const data = dataOf(task);
      const recovery = task.state === "unknown" || task.state === "failed";
      let current: IdentitySession | undefined;
      let dispatched = false;
      let generationModel: Awaited<ReturnType<typeof entitledModel>> | undefined;
      let nextState: CloudTask["state"] = recovery ? "unknown" : "failed";

      function preserveCancellation(latest: CloudTask) {
        const latestData = dataOf(latest);
        data.trackingStopped = latestData.trackingStopped;
        data.recoveryRequested = latestData.recoveryRequested;
        if (latest.state !== "cancelled" && !latestData.recoveryBlocked && !latestData.trackingStopped) return false;
        data.recoveryBlocked = latestData.recoveryBlocked;
        data.result = latestData.result;
        return latest.state === "cancelled";
      }

      function assertActive() {
        const cancelled = preserveCancellation(getRecord(task.userId, task.id));
        assertDeviceAccess(data);
        if (data.recoveryBlocked || data.trackingStopped || cancelled) {
          throw Object.assign(new Error("任务已取消"), { status: 499, taskCancelled: true });
        }
      }

      function dispatch() {
        if (dispatched) return;
        assertNoLegacyRelay(data);
        assertActive();
        running.controller.signal.throwIfAborted();
        const changed = db.query("UPDATE tasks SET state='running',sealed=?,updatedAt=? WHERE id=? AND state='queued'")
          .run(seal(data, `tasks:${task.id}`), Date.now(), task.id).changes;
        if (changed !== 1) throw new Error("任务已停止");
        dispatched = true;
      }

      async function authorize(queryOnly: boolean) {
        assertNoLegacyRelay(data);
        current = await refresh(task, data);
        assertActive();
        assertNoLegacyRelay(data);
        if ("kind" in data.request && recovery && data.musicAuth !== "account" && musicPartner.configured(current)) {
          const connection = await musicPartner.status(current);
          if (!connection.connected) throw Object.assign(new Error("历史音乐任务的查询凭证已失效"), { status: 409, code: "MUSIC_CONNECTION_REQUIRED" });
          return { apiKey: "" };
        }
        if (!queryOnly) {
          const latestModel = await entitledModel(current, task, data);
          if ("kind" in data.request) {
            if (!generationModel || JSON.stringify(canonical(generationModel)) !== JSON.stringify(canonical(latestModel))) throw Object.assign(new Error("音乐模型能力已变化，任务未派发，请重新提交"), { status: 409, code: "MUSIC_MODEL_CHANGED", submissionOutcome: "rejected", noCharge: true });
            media.validate(latestModel, data.mediaType, data.request);
            musicSources.assertLocal(current, task.projectId, data.request.input.sources ?? [], { channel: data.channel ?? "web", action: "produce", deviceId: data.deviceId });
          } else {
            if (!generationModel || JSON.stringify(canonical(generationModel)) !== JSON.stringify(canonical(latestModel))) {
              throw Object.assign(new Error("所选媒体模型能力已变化，任务未派发，请重新提交"), { status: 409, upstreamRejected: true, noCharge: true });
            }
            media.validate(generationModel, data.mediaType, data.request);
            data.generationModel = generationModel;
          }
          assertActive();
          dispatch();
        }
        assertNoLegacyRelay(data);
        return { apiKey: await identity.gatewayAccessToken(data.sessionId) };
      }

      const reportTask = async (upstreamTaskId: string) => {
        if (!upstreamTaskId.trim() || upstreamTaskId.length > 256) throw new Error("上游任务标识无效");
        const latest = getRecord(task.userId, task.id);
        if (latest.upstreamTaskId && latest.upstreamTaskId !== upstreamTaskId) throw new Error("上游返回了多个主任务标识");
        db.query("UPDATE tasks SET upstreamTaskId=?,updatedAt=? WHERE id=?").run(upstreamTaskId, Date.now(), task.id);
      };
      try {
        assertNoLegacyRelay(data);
        current = await refresh(task, data);
        assertActive();
        assertNoLegacyRelay(data);
        if (recovery) {
          const model = "kind" in data.request ? historicalMusicModel(task, data) : historicalOrdinaryModel(task, data);
          if (data.result?.code !== 200 || !data.result.data) {
            const files = await media.recover(task, data, model, running.controller.signal, authorize, reportTask);
            data.result = success(files);
          }
          nextState = "succeeded";
        } else {
          if ("kind" in data.request) {
            await musicSources.ensure(current, task.projectId, data.request.input.sources ?? [], { channel: data.channel ?? "web", action: "produce", deviceId: data.deviceId });
            current = await refresh(task, data);
            assertActive();
          }
          const currentModel = await entitledModel(current, task, data);
          const model = "kind" in data.request ? (data.generationModel ?? data.musicModel) : currentModel;
          if (!model || ("kind" in data.request && JSON.stringify(canonical(model)) !== JSON.stringify(canonical(currentModel)))) throw Object.assign(new Error("音乐模型能力已变化，任务未派发，请重新提交"), { status: 409, code: "MUSIC_MODEL_CHANGED", submissionOutcome: "rejected", noCharge: true });
          data.generationModel = model;
          generationModel = model;
          const files = await media.generate(task, data, model, running.controller.signal, authorize, reportTask);
          data.result = success(files);
          nextState = "succeeded";
        }
        assertActive();
        delete data.recoveryAfter;
      } catch (cause) {
        const pending = cause as { code?: string; upstreamTerminal?: boolean; upstreamRejected?: boolean; taskAccessRevoked?: boolean; submissionOutcome?: string; noCharge?: boolean; localSourceFailure?: boolean; legacyRelayConflict?: boolean };
        const latest = getRecord(task.userId, task.id);
        if (preserveCancellation(latest)) nextState = "cancelled";
        else if (pending.legacyRelayConflict) {
          data.recoveryBlocked = true;
          delete data.recoveryRequested;
          delete data.recoveryAfter;
          nextState = "unknown";
        } else if (data.recoveryBlocked || data.trackingStopped) nextState = "unknown";
        else {
          if (!data.evidence || pending.localSourceFailure || pending.code || pending.submissionOutcome || pending.noCharge !== undefined || pending.upstreamTerminal) data.result = { ...errorFromCause(cause), data: null };
          if ("kind" in data.request && data.musicAuth === "account" && dispatched && !latest.upstreamTaskId && pending.submissionOutcome !== "rejected") {
            data.result = error<NonNullable<NonNullable<CloudTaskData["result"]>["data"]>>("结果待确认，请查询原请求；勿重复提交", null, 409);
          }
          if (pending.code || pending.submissionOutcome || pending.noCharge !== undefined || pending.upstreamTerminal) data.evidence = {
            ...data.evidence, ...(pending.code ? { code: pending.code } : {}), ...(pending.submissionOutcome ? { submissionOutcome: pending.submissionOutcome } : {}),
            ...(pending.noCharge !== undefined ? { noCharge: pending.noCharge } : {}), ...(pending.upstreamTerminal ? { upstreamTerminal: true } : {}),
          };
          if (pending.taskAccessRevoked && (dispatched || recovery)) data.recoveryBlocked = true;
          const rejected = "kind" in data.request ? pending.submissionOutcome === "rejected" && pending.noCharge === true : pending.upstreamRejected;
          nextState = data.recoveryBlocked ? "unknown" :
            pending.upstreamTerminal || (rejected && !recovery && !latest.upstreamTaskId) ? "failed" : dispatched || recovery ? "unknown" : "failed";
          if (nextState === "unknown" && !data.recoveryBlocked) data.recoveryAfter = (cause as { status?: number })?.status === 501 ? Number.MAX_SAFE_INTEGER : Date.now() + 30000;
        }
      }

      const latest = getRecord(task.userId, task.id);
      if (preserveCancellation(latest)) nextState = "cancelled";
      else if (data.recoveryBlocked || data.trackingStopped) nextState = "unknown";
      db.transaction(() => {
        const changed = db.query("UPDATE tasks SET state=?,sealed=?,updatedAt=? WHERE id=? AND state!='cancelled'")
          .run(nextState, seal(data, `tasks:${task.id}`), Date.now(), task.id).changes;
        if (!changed && nextState === "cancelled") db.query("UPDATE tasks SET sealed=?,updatedAt=? WHERE id=?").run(seal(data, `tasks:${task.id}`), Date.now(), task.id);
        schedule(getRecord(task.userId, task.id), data);
      })();
    } finally {
      active.delete(task.id);
      if (!stopped) {
        const latest = getRecord(task.userId, task.id);
        schedule(latest, dataOf(latest));
        tick();
      }
    }
  }

  async function logoutDevice(session: IdentitySession, deviceId?: string) {
    const waiting: Promise<void>[] = [];
    const tasks = db.query<CloudTask, [string]>("SELECT * FROM tasks WHERE userId=? AND state IN ('queued','running','unknown')").all(session.userId);
    for (const task of tasks) {
      const data = dataOf(task);
      if (deviceId !== undefined ? (data.channel !== "device" || data.deviceId !== deviceId) : data.sessionId !== session.id) continue;
      const legacyRelay = hasUnresolvedLegacyRelay(data);
      if (legacyRelay) {
        data.recoveryBlocked = true;
        delete data.recoveryRequested;
        delete data.recoveryAfter;
      } else if (task.state === "queued") data.result = error<GeneratedMedia[]>(deviceId !== undefined ? "设备已退出，任务已取消" : "登录已退出，任务已取消", null, 499);
      else data.recoveryBlocked = true;
      db.transaction(() => {
        db.query("UPDATE tasks SET state=?,sealed=?,updatedAt=? WHERE id=? AND state=?")
          .run(!legacyRelay && task.state === "queued" ? "cancelled" : "unknown", seal(data, `tasks:${task.id}`), Date.now(), task.id, task.state);
        schedule(getRecord(task.userId, task.id), data);
      })();
      const running = active.get(task.id);
      running?.controller.abort(new Error(deviceId !== undefined ? "设备已退出，模型请求已取消" : "登录已退出，模型请求已取消"));
      if (running) waiting.push(running.done);
    }
    await Promise.all(waiting);
  }

  function tick() {
    if (stopped || active.size >= 2) return;
    const groups = enabled ? (preferQueued ? ["queued", "recovery"] : ["recovery", "queued"]) : ["recovery"];
    preferQueued = !preferQueued;
    for (const group of groups) {
      const busy = [...active.values()].map(item => item.userId);
      const placeholders = busy.map(() => "?").join(",");
      const candidates = db.query<CloudTask, any[]>(`SELECT t.* FROM taskSchedule s JOIN tasks t ON t.id=s.taskId
        WHERE s.dueAt<=? AND ${group === "queued" ? "t.state='queued'" : "t.state IN ('unknown','failed')"}
        ${busy.length ? `AND t.userId NOT IN (${placeholders})` : ""} ORDER BY s.lastAttempt,t.createdAt,t.id`).all(Date.now(), ...busy);
      for (const task of candidates) {
        if (active.size >= 2) break;
        if ([...active.values()].some(item => item.userId === task.userId)) continue;
        let data: CloudTaskData;
        try {
          data = dataOf(task);
        } catch {
          db.query("DELETE FROM taskSchedule WHERE taskId=?").run(task.id);
          continue;
        }
        if (hasUnresolvedLegacyRelay(data)) {
          data.recoveryBlocked = true;
          delete data.recoveryRequested;
          delete data.recoveryAfter;
          const blockedState: CloudTask["state"] = task.state === "queued" ? "unknown" : task.state;
          db.transaction(() => {
            db.query("UPDATE tasks SET state=?,sealed=?,updatedAt=? WHERE id=?").run(blockedState, seal(data, `tasks:${task.id}`), Date.now(), task.id);
            db.query("DELETE FROM taskSchedule WHERE taskId=?").run(task.id);
          })();
          continue;
        }
        if (task.state !== "queued") {
          try {
            if (!enabled && !("kind" in data.request)) continue;
            const session = db.query<{ expiresAt: number }, [string, string]>("SELECT expiresAt FROM sessions WHERE id=? AND userId=?").get(data.sessionId, task.userId);
            if (!session || session.expiresAt <= Date.now()) continue;
            assertDeviceAccess(data);
            projects.get(task.userId, task.projectId, { channel: data.channel ?? "web", action: "produce", deviceId: data.deviceId });
            if (data.recoveryRequested) {
              delete data.recoveryRequested;
              delete data.trackingStopped;
              delete data.recoveryAfter;
              saveData(task, data);
            }
            if (task.state === "failed") db.query("UPDATE tasks SET state='unknown',updatedAt=? WHERE id=? AND state='failed'").run(Date.now(), task.id);
          } catch { continue; }
        }
        db.query("UPDATE taskSchedule SET lastAttempt=?,dueAt=? WHERE taskId=?").run(Date.now(), Number.MAX_SAFE_INTEGER, task.id);
        const entry: ActiveTask = { userId: task.userId, projectId: task.projectId, controller: new AbortController(), done: Promise.resolve() };
        active.set(task.id, entry);
        entry.done = execute(task).catch(() => console.error("持久任务保存失败", task.id));
      }
    }
  }

  const timer = setInterval(tick, 1000);
  timer.unref();
  async function stop() {
    stopped = true;
    clearInterval(timer);
    for (const task of active.values()) task.controller.abort();
    await Promise.all([...active.values()].map(task => task.done));
  }

  return { get: (userId: string, id: string, access?: ProjectAccess) => view(get(userId, id, access)), list, status, recover, submit, cancel, stop, logoutDevice,
    isBusy: (projectId: string) => [...active.values()].some(task => task.projectId === projectId) };
}
