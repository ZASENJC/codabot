import { createHash } from "node:crypto";
import { completeChat, type ChatMessage } from "@coda/providers/chat";
import { preferredOpenAiProtocol } from "./piAi";
import type { IdentitySession } from "@coda/identity/types";
import type { CloudDatabase } from "@/utils/cloud/database";
import { mapGatewayErrorMessage, type CloudIdentity } from "@/utils/cloud/identity";
import { resolveOnlineModelId, type CloudModelCatalog } from "@coda/music-server/modelCatalog";
import type { createCloudProjects } from "@/utils/cloud/projects";
import type { ProjectAccess, ProjectChannel } from "@/utils/cloud/types";

type ChatTurn = { id: string; userId: string; projectId: string; requestId: string; requestHash: string;
  state: "running" | "succeeded" | "failed" | "unknown"; sealed: string; createdAt: number; updatedAt: number };
type ChatData = {
  modelId: string; prompt: string; reply?: string; message?: string; noCharge?: boolean;
  sessionId: string; relayName?: string; relayId?: number; pendingRelayName?: string; pendingRelayId?: number; revokedRelayIds?: number[]; confirmedRelayNames?: string[];
  channel?: ProjectChannel; deviceId?: string;
};
type ActiveChat = { controller: AbortController; done: Promise<void> };

export function createCloudChat(database: CloudDatabase, projects: ReturnType<typeof createCloudProjects>, identity: CloudIdentity,
  modelCatalog: CloudModelCatalog, enabled: boolean) {
  const { db, seal, unseal } = database;
  const active = new Map<string, ActiveChat>();
  db.query("UPDATE chatTurns SET state='unknown',updatedAt=? WHERE state='running'").run(Date.now());

  function view(turn: ChatTurn) {
    const { channel: _channel, deviceId: _deviceId, sessionId: _sessionId, relayName: _relayName, relayId: _relayId,
      pendingRelayName: _pendingRelayName, pendingRelayId: _pendingRelayId, revokedRelayIds: _revokedRelayIds, confirmedRelayNames: _confirmedRelayNames, ...data } = unseal<ChatData>(turn.sealed, `chatTurns:${turn.id}`);
    return { id: turn.id, projectId: turn.projectId, requestId: turn.requestId, state: turn.state, createdAt: turn.createdAt, ...data,
      ...(turn.state === "unknown" ? { message: data.message || "结果待确认，请勿重复发送" } : {}) };
  }
  function get(userId: string, projectId: string, requestId: string, access?: ProjectAccess) {
    projects.get(userId, projectId, access);
    const turn = db.query<ChatTurn, [string, string, string]>("SELECT * FROM chatTurns WHERE userId=? AND projectId=? AND requestId=?").get(userId, projectId, requestId);
    if (!turn) throw Object.assign(new Error("对话记录不存在"), { status: 404 });
    return view(turn);
  }
  function list(userId: string, projectId: string, limit: number, offset: number, access?: ProjectAccess) {
    projects.get(userId, projectId, access);
    return db.query<ChatTurn, [string, string, number, number]>("SELECT * FROM chatTurns WHERE userId=? AND projectId=? ORDER BY createdAt DESC,id LIMIT ? OFFSET ?")
      .all(userId, projectId, limit, offset).map(view);
  }
  async function models(session: IdentitySession) {
    if (!enabled) return [];
    const current = await identity.authenticateStoredSession(session.id);
    if (current.userId !== session.userId) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
    const entitlement = await identity.entitlement(current);
    return modelCatalog.text(current.profile.issuer, entitlement.modelIds, entitlement.modelMetadata);
  }
  async function execute(turn: ChatTurn, data: ChatData, controller: AbortController) {
    let dispatched = false;
    try {
      identity.assertDeviceAccess(data);
      const current = await identity.authenticateStoredSession(data.sessionId);
      if (current.userId !== turn.userId) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
      identity.assertDeviceAccess(data);
      projects.get(turn.userId, turn.projectId, { channel: data.channel === "device" ? "device" : "web", action: "produce" });
      const entitlement = await identity.entitlement(current);
      identity.assertDeviceAccess(data);
      const textModels = modelCatalog.text(current.profile.issuer, entitlement.modelIds, entitlement.modelMetadata);
      const resolvedModelId = resolveOnlineModelId(data.modelId, entitlement.modelIds, entitlement.modelMetadata);
      const selected = resolvedModelId ? textModels.find(model => model.modelId === resolvedModelId) : undefined;
      if (!selected) {
        throw Object.assign(new Error("模型已下线，请重选"), { status: 400, code: "model_not_found" });
      }
      const previous = db.query<ChatTurn, [string, string]>("SELECT * FROM chatTurns WHERE userId=? AND projectId=? AND state='succeeded' ORDER BY createdAt DESC,id LIMIT 20").all(turn.userId, turn.projectId).reverse();
      const messages: ChatMessage[] = previous.flatMap(item => {
        const record = unseal<ChatData>(item.sealed, `chatTurns:${item.id}`);
        return [{ role: "user" as const, content: record.prompt }, { role: "assistant" as const, content: record.reply ?? "" }];
      });
      // ACT: 最多 20 轮且历史最多 64000 字符；超出时从最旧的完整轮次移除，后续可替换为显式会话窗口。
      while (messages.reduce((size, item) => size + item.content.length, 0) > 64000) messages.splice(0, 2);
      messages.push({ role: "user", content: data.prompt });
      identity.assertDeviceAccess(data);
      const gatewayToken = await identity.gatewayAccessToken(data.sessionId);
      controller.signal.throwIfAborted();
      const supported = selected.supportedProtocols;
      const inferredPreferred = selected.preferredProtocol
        ?? (!supported?.length || supported.includes("openai-completions") || supported.includes("openai-responses")
          ? preferredOpenAiProtocol(selected.modelId)
          : supported[0]);
      data.reply = await completeChat({
        apiUrl: identity.gatewayOrigin,
        apiKey: gatewayToken,
        modelId: selected.modelId,
        messages,
        requestId: turn.requestId,
        protocol: "auto",
        preferredProtocol: inferredPreferred,
        supportedProtocols: supported,
        scopeKey: `gateway:${identity.gatewayOrigin}\0${current.profile.issuer}\0${selected.group ?? ""}`,
        viaGateway: true,
        onBeforeAttempt: () => { dispatched = true; },
      }, AbortSignal.any([controller.signal, AbortSignal.timeout(120000)]));
      identity.assertDeviceAccess(data);
      db.query("UPDATE chatTurns SET state='succeeded',sealed=?,updatedAt=? WHERE id=?").run(seal(data, `chatTurns:${turn.id}`), Date.now(), turn.id);
    } catch (err) {
      const detail = err as { status?: number; code?: string; upstreamMessage?: string; noCharge?: boolean; retryAfterSeconds?: number };
      const status = typeof detail?.status === "number" ? detail.status : undefined;
      if (detail?.noCharge === true) {
        dispatched = false;
        data.noCharge = true;
      } else if (status !== undefined && status >= 400 && status < 500 && status !== 409) {
        // 明确 4xx 拒绝（积分不足、鉴权失效、模型下线、限流等）不会在远端继续执行，归类为明确失败。
        // 409（duplicate_request / request_conflict）说明同一请求可能已在执行或已扣费，保持「结果待确认」。
        dispatched = false;
      }
      const explicitMessage = mapGatewayErrorMessage(
        status ?? 503,
        detail?.code,
        detail?.upstreamMessage,
        detail?.retryAfterSeconds,
      );
      const baseMessage = explicitMessage ?? (dispatched ? "结果待确认，请勿重复发送" : "发送前检查未通过，请确认登录、模型权益和文本服务");
      data.message = detail?.noCharge === true && !baseMessage.includes("未扣费") ? `${baseMessage}（本次未扣费，可重试）` : baseMessage;
      db.query("UPDATE chatTurns SET state=?,sealed=?,updatedAt=? WHERE id=?")
        .run(dispatched ? "unknown" : "failed", seal(data, `chatTurns:${turn.id}`), Date.now(), turn.id);
    } finally { active.delete(turn.id); }
  }
  async function send(session: IdentitySession, projectId: string, requestId: string, modelId: string, prompt: string, access?: ProjectAccess) {
    projects.get(session.userId, projectId, access);
    const hash = createHash("sha256").update(JSON.stringify({ projectId, modelId, prompt })).digest("hex");
    const data: ChatData = { sessionId: session.id, modelId, prompt, channel: access?.channel ?? "web", deviceId: access?.deviceId };
    identity.assertDeviceAccess(data);
    const existing = db.query<ChatTurn, [string, string]>("SELECT * FROM chatTurns WHERE userId=? AND requestId=?").get(session.userId, requestId);
    if (existing) {
      if (existing.requestHash !== hash) throw Object.assign(new Error("原请求标识已用于其他内容"), { status: 409 });
      return view(existing);
    }
    if (!enabled) throw Object.assign(new Error("文本对话服务暂未开放"), { status: 400 });
    const current = await identity.authenticateStoredSession(session.id);
    if (current.userId !== session.userId) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
    const entitlement = await identity.entitlement(current);
    const resolvedModelId = resolveOnlineModelId(modelId, entitlement.modelIds, entitlement.modelMetadata);
    if (!resolvedModelId || !modelCatalog.text(current.profile.issuer, entitlement.modelIds, entitlement.modelMetadata).some(model => model.modelId === resolvedModelId)) {
      throw Object.assign(new Error("模型已下线，请重选"), { status: 400, code: "model_not_found" });
    }
    identity.assertDeviceAccess(data);
    const result = db.transaction(() => {
      const previous = db.query<ChatTurn, [string, string]>("SELECT * FROM chatTurns WHERE userId=? AND requestId=?").get(session.userId, requestId);
      if (previous) {
        if (previous.requestHash !== hash) throw Object.assign(new Error("原请求标识已用于其他内容"), { status: 409 });
        return { turn: previous, created: false };
      }
      if (db.query("SELECT id FROM chatTurns WHERE userId=? AND state='running' LIMIT 1").get(session.userId)) throw Object.assign(new Error("请等待当前对话完成"), { status: 409 });
      if (db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM chatTurns WHERE userId=?").get(session.userId)!.count >= 10000) throw Object.assign(new Error("对话记录已达到上限"), { status: 409 });
      const now = Date.now();
      const id = crypto.randomUUID();
      db.query("INSERT INTO chatTurns(id,userId,projectId,requestId,requestHash,state,sealed,createdAt,updatedAt) VALUES(?,?,?,?,?,'running',?,?,?)")
        .run(id, session.userId, projectId, requestId, hash, seal(data, `chatTurns:${id}`), now, now);
      return { turn: db.query<ChatTurn, [string]>("SELECT * FROM chatTurns WHERE id=?").get(id)!, created: true };
    })();
    if (result.created) {
      const entry: ActiveChat = { controller: new AbortController(), done: Promise.resolve() };
      active.set(result.turn.id, entry);
      entry.done = execute(result.turn, data, entry.controller)
        .catch(() => console.error("对话记录保存失败", result.turn.id));
    }
    return view(result.turn);
  }
  async function logoutDevice(userId: string, deviceId?: string, sessionId?: string) {
    const waiting: Promise<void>[] = [];
    for (const [id, entry] of active) {
      const turn = db.query<ChatTurn, [string, string]>("SELECT * FROM chatTurns WHERE id=? AND userId=?").get(id, userId);
      if (!turn) continue;
      const data = unseal<ChatData>(turn.sealed, `chatTurns:${id}`);
      if (deviceId !== undefined ? (data.channel !== "device" || data.deviceId !== deviceId) : data.sessionId !== sessionId) continue;
      entry.controller.abort(new Error(deviceId !== undefined ? "设备已退出，对话请求已取消" : "登录已退出，对话请求已取消"));
      waiting.push(entry.done);
    }
    await Promise.all(waiting);
  }

  return { enabled, models, get, list, send, logoutDevice,
    stop: () => { for (const entry of active.values()) entry.controller.abort(); } };
}
