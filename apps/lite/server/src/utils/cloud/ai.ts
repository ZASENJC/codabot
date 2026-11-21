import { createHash } from "node:crypto";
import { z } from "zod";
import type { AiAssistantMessage as AssistantMessage, AiHttpContext as Context } from "@coda/contracts/ai";
import type { IdentitySession } from "@coda/identity/types";
import { aiContextSchema, getCurrentAiTools } from "@coda/server-kit/ai";
import { preferredOpenAiProtocol, streamAi } from "./piAi";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { CloudIdentity } from "@/utils/cloud/identity";
import type { CloudModelCatalog } from "@coda/music-server/modelCatalog";
import type { createCloudProjects } from "@/utils/cloud/projects";
import type { ProjectAccess, ProjectChannel } from "@/utils/cloud/types";

const imageUrl = z.string().max(40 * 1024 * 1024).regex(/^data:image\/[a-zA-Z0-9.+-]+;base64,[A-Za-z0-9+/]*={0,2}$/);
const videoUrl = z.string().max(40 * 1024 * 1024).regex(/^data:video\/[a-zA-Z0-9.+-]+;base64,[A-Za-z0-9+/]*={0,2}$/);
const textPart = z.strictObject({ type: z.literal("text"), text: z.string() });
const imagePart = z.strictObject({ type: z.literal("image_url"), image_url: z.strictObject({ url: imageUrl }) });
const videoPart = z.strictObject({ type: z.literal("video_url"), video_url: z.strictObject({ url: videoUrl }) });
const userContent = z.union([z.string(), z.array(z.union([textPart, imagePart, videoPart])).max(1000)]);
const openAiMessageSchema = z.discriminatedUnion("role", [
  z.strictObject({ role: z.enum(["system", "developer"]), content: z.string() }),
  z.strictObject({ role: z.literal("user"), content: userContent }),
  z.looseObject({
    role: z.literal("assistant"), content: z.union([userContent, z.null()]),
    tool_calls: z.array(z.strictObject({
      id: z.string().min(1).max(256), type: z.literal("function"),
      function: z.strictObject({ name: z.string().min(1).max(128), arguments: z.string().max(1000000) }),
    })).max(1000).optional(),
  }),
  z.strictObject({ role: z.literal("tool"), content: z.string(), tool_call_id: z.string().min(1).max(256), name: z.string().min(1).max(128).optional() }),
]);

export const cloudAiReferenceSchema = z.discriminatedUnion("dataType", [
  z.strictObject({ dataType: z.literal("STRING"), value: z.string().max(1000000) }),
  z.strictObject({ dataType: z.literal("IMAGE"), value: imageUrl }),
  z.strictObject({ dataType: z.literal("VIDEO"), value: videoUrl }),
]);

export const cloudAiInputSchema = z.strictObject({
  projectId: z.uuid(), requestId: z.uuid(), modelId: z.string().min(1).max(256).regex(/^[^,\s]+$/),
  context: aiContextSchema,
  references: z.array(cloudAiReferenceSchema).max(32).optional(),
  messages: z.array(openAiMessageSchema).min(1).max(4000).optional(),
});

type CloudAiInput = z.infer<typeof cloudAiInputSchema>;
type AiRequest = {
  id: string; userId: string; projectId: string; requestId: string; requestHash: string;
  state: "running" | "succeeded" | "failed" | "unknown"; sealed: string; createdAt: number; updatedAt: number;
};
type AiRequestData = {
  sessionId: string; modelId: string; context: Context; references?: CloudAiInput["references"]; messages?: unknown[];
  channel: ProjectChannel; deviceId?: string; relayName?: string; relayId?: number; pendingRelayName?: string; pendingRelayId?: number; revokedRelayIds?: number[]; confirmedRelayNames?: string[];
  result?: AssistantMessage; message?: string;
};
type ActiveAi = { controller: AbortController; done: Promise<void>; settle: () => void };

export function createCloudAi(database: CloudDatabase, projects: ReturnType<typeof createCloudProjects>, identity: CloudIdentity,
  modelCatalog: CloudModelCatalog, enabled: boolean) {
  const { db, seal, unseal } = database;
  const active = new Map<string, ActiveAi>();
  db.query("UPDATE aiRequests SET state='unknown',updatedAt=? WHERE state='running'").run(Date.now());

  async function models(session: IdentitySession) {
    if (!enabled) return [];
    const current = await identity.authenticateStoredSession(session.id);
    if (current.userId !== session.userId) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
    const entitlement = await identity.entitlement(current);
    return modelCatalog.text(current.profile.issuer, entitlement.modelIds, entitlement.modelMetadata);
  }

  // 读取参考素材前先做功能、工程能力与模型权益预检；start 在落库前仍会重新核验，不能以此替代。
  async function authorize(session: IdentitySession, input: Pick<CloudAiInput, "projectId" | "modelId">, access: ProjectAccess) {
    projects.get(session.userId, input.projectId, access);
    if (!enabled) throw Object.assign(new Error("服务端尚未启用文本生成"), { status: 503 });
    const current = await identity.authenticateStoredSession(session.id);
    if (current.userId !== session.userId) throw Object.assign(new Error("登录身份已失效，请重新登录"), { status: 401 });
    projects.get(session.userId, input.projectId, access);
    const entitlement = await identity.entitlement(current);
    const model = modelCatalog.text(current.profile.issuer, entitlement.modelIds, entitlement.modelMetadata).find(item => item.modelId === input.modelId);
    if (!model || !model.streaming) throw Object.assign(new Error("所选文本模型未开放流式生成"), { status: 400 });
    return model;
  }

  async function start(session: IdentitySession, input: CloudAiInput, access: ProjectAccess, controller: AbortController) {
    projects.get(session.userId, input.projectId, access);
    if (!enabled) throw Object.assign(new Error("服务端尚未启用文本生成"), { status: 503 });
    const requestHash = createHash("sha256").update(JSON.stringify({
      projectId: input.projectId, modelId: input.modelId, context: input.context, references: input.references, messages: input.messages,
    })).digest("hex");
    const data: AiRequestData = {
      sessionId: session.id, modelId: input.modelId, context: input.context, references: input.references, messages: input.messages,
      channel: access.channel, deviceId: access.deviceId,
    };
    identity.assertDeviceAccess(data);
    const turn = db.transaction(() => {
      const previous = db.query<AiRequest, [string, string]>("SELECT * FROM aiRequests WHERE userId=? AND requestId=?").get(session.userId, input.requestId);
      if (previous) throw Object.assign(new Error("原请求标识已提交，请使用新请求标识"), { status: 409, code: "duplicate_request" });
      const running = db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM aiRequests WHERE userId=? AND state='running'").get(session.userId)!.count;
      if (running >= 20) throw Object.assign(new Error("进行中的文本请求过多，请稍后再试"), { status: 429 });
      const count = db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM aiRequests WHERE userId=?").get(session.userId)!.count;
      if (count >= 10000) throw Object.assign(new Error("文本请求记录已达到上限"), { status: 409 });
      const now = Date.now();
      const id = crypto.randomUUID();
      db.query("INSERT INTO aiRequests(id,userId,projectId,requestId,requestHash,state,sealed,createdAt,updatedAt) VALUES(?,?,?,?,?,'running',?,?,?)")
        .run(id, session.userId, input.projectId, input.requestId, requestHash, seal(data, `aiRequests:${id}`), now, now);
      return db.query<AiRequest, [string]>("SELECT * FROM aiRequests WHERE id=?").get(id)!;
    })();
    let settle = () => {};
    const done = new Promise<void>(resolve => { settle = resolve; });
    active.set(turn.id, { controller, done, settle });
    let dispatched = false;
    let upstreamStatus: number | undefined;
    let upstreamReason: string | undefined;
    let hasOutput = false;
    let settled = false;
    const upstreamRejected = () => !hasOutput && upstreamStatus !== undefined && upstreamStatus >= 400 && upstreamStatus < 500 && upstreamStatus !== 429;
    const rejectedMessage = () => upstreamReason ? `上游拒绝（HTTP ${upstreamStatus}）：${upstreamReason}` : `上游拒绝（HTTP ${upstreamStatus}）`;

    async function finish(state: AiRequest["state"], result?: AssistantMessage, cause?: unknown) {
      if (settled) return;
      if (state === "succeeded") identity.assertDeviceAccess(data);
      settled = true;
      if (result) data.result = result;
      const finalState = state;
      data.message = finalState === "unknown" ? "结果待确认，请勿重复提交"
        : finalState === "failed" && (upstreamRejected() || cause instanceof Error && cause.message)
          ? upstreamRejected() ? rejectedMessage() : cause instanceof Error ? cause.message : "文本生成失败"
          : undefined;
      try {
        db.query("UPDATE aiRequests SET state=?,sealed=?,updatedAt=? WHERE id=?")
          .run(finalState, seal(data, `aiRequests:${turn.id}`), Date.now(), turn.id);
      } finally {
        active.get(turn.id)?.settle();
        active.delete(turn.id);
      }
    }

    try {
      identity.assertDeviceAccess(data);
      const model = await authorize(session, input, access);
      identity.assertDeviceAccess(data);
      const toolHistory = data.context.messages.some(message => message.role === "toolResult" || message.role === "assistant" && message.content.some(part => part.type === "toolCall"));
      const rawToolHistory = data.messages?.some(message => {
        const value = message as { role?: unknown; tool_calls?: unknown };
        return value.role === "tool" || value.role === "assistant" && Array.isArray(value.tool_calls) && value.tool_calls.length > 0;
      });
      if ((data.context.tools?.length || getCurrentAiTools(data.context.messages).length || toolHistory || rawToolHistory) && !model.toolCalls) throw Object.assign(new Error("所选文本模型未声明工具调用能力"), { status: 400 });
      identity.assertDeviceAccess(data);
      const gatewayToken = await identity.gatewayAccessToken(data.sessionId);
      controller.signal.throwIfAborted();
      let activeRequestId = turn.requestId;
      const stream = streamAi({
        provider: { apiKey: gatewayToken },
        model: { id: model.modelId, label: model.label, contextWindow: model.contextWindow, maxOutputTokens: model.maxOutputTokens },
        baseUrl: `${identity.gatewayOrigin}/v1`,
      }, data.context, controller.signal, data.references ?? [], {
        requestId: turn.requestId,
        messages: data.messages,
        protocol: "auto",
        preferredProtocol: model.preferredProtocol ?? preferredOpenAiProtocol(model.modelId),
        supportedProtocols: model.supportedProtocols,
        scopeKey: `gateway:${identity.gatewayOrigin}\0${session.profile.issuer}\0${model.group ?? ""}`,
        viaGateway: true,
        onDispatch: () => { dispatched = true; },
        onFallback: ({ requestId: nextId }) => {
          // 前一协议已由网关确认未扣费（endpoint_not_supported + no_charge），重置派发状态进入备用协议尝试。
          dispatched = false;
          upstreamStatus = undefined;
          upstreamReason = undefined;
          if (nextId) activeRequestId = nextId;
        },
        onResponse: ({ status, reason }) => { upstreamStatus = status; upstreamReason = reason; },
      });
      return {
        get requestId() { return activeRequestId; },
        stream,
        markOutput: () => { hasOutput = true; },
        succeed: (message: AssistantMessage) => finish("succeeded", message),
        fail: (cause?: unknown) => finish(upstreamRejected() ? "failed" : dispatched ? "unknown" : "failed", undefined, cause),
        errorMessage: () => upstreamRejected() ? rejectedMessage() : "文本生成未完成，结果可能已提交；请勿重放原请求，新生成请使用新请求标识",
      };
    } catch (error) {
      await finish(dispatched ? "unknown" : "failed", undefined, error).catch(() => {});
      active.delete(turn.id);
      throw error;
    }
  }

  async function logoutDevice( userId: string, deviceId?: string, sessionId?: string) {
    const waiting: Promise<void>[] = [];
    for (const [id, entry] of active) {
      const turn = db.query<AiRequest, [string, string]>("SELECT * FROM aiRequests WHERE id=? AND userId=?").get(id, userId);
      if (!turn) continue;
      const data = unseal<AiRequestData>(turn.sealed, `aiRequests:${id}`);
      if (deviceId !== undefined ? (data.channel !== "device" || data.deviceId !== deviceId) : data.sessionId !== sessionId) continue;
      entry.controller.abort(new Error(deviceId !== undefined ? "设备已退出，文本请求已取消" : "登录已退出，文本请求已取消"));
      waiting.push(entry.done);
    }
    await Promise.all(waiting);
  }

  return { models, authorize, start, logoutDevice, stop: () => { for (const entry of active.values()) entry.controller.abort(); } };
}
