import { AsyncLocalStorage } from "node:async_hooks";
import { isAbsolute } from "node:path";
import { randomUUID } from "node:crypto";
import { z } from "zod";
import type { HostToolDefinition, HostToolExecutionContext, HostToolResult } from "@coda/agent-kernel";
import { registerTemporaryOwner, closeTemporaryOwner } from "@/utils/browser/temporaryOwners";
import { onOpenDocuments } from "@/utils/mcp/control";
import { bindWorkDocuments, checkedCanvasArgs } from "./pageBinding";
import type { CanvasContext, CanvasInfo, QuestionAnswer, QuestionContext } from "@coda/tools-scaffold/runtime";
import { addCollabTools, collabSchema, addPrivateTeamTools, runTeamControl, teamControl } from "@/utils/bot/teamControl";
import { createAgentTools } from "@/agent/tools";
import { canvasInfoSchema } from "@/agent/bridge/canvas";
import { getToolLifecycleSignal, listTools } from "@/utils/plugins/tools";
import { InvalidHostToolResult, packFinalToolResult, packHostToolResult } from "./toolResult";
import { executionError, toolDescriptors } from "./tools";

// N1-D 过渡协议 v1 的 Bun 执行端：Rust 审查后经父子控制通道调用仍在 Bun 的旧工具。
const maxInflight = 64;
const maxContexts = 256;
const bridgeExcluded = new Set(["read", "write", "edit", "ls", "grep", "glob", "bash", "memory", "otherAgentMemory",
  "loadTools", "runAgent", "runTeam", "subAgent", "delegate", "messageBot", "postToGroup"]);
const nativeRegistryExcluded = new Set([
  "runtimeInfo", "workspaceFiles", "switchPanel", "getDocument", "openDocument", "writeDocument",
  "listProjects", "openInHarness", "workbench", "listAppOperations", "appOperation",
]);
const chunkThreshold = 3 * 1024 * 1024;
const chunkBytes = 2 * 1024 * 1024;
const maxChunkedBytes = 32 * 1024 * 1024;
// ACT: 同时重组的分块请求最多 4 个（每个 ≤ 32 MiB），超出时丢弃新分块；需要更多并发时改为按总字节计。
const maxAssemblies = 4;
const maxDeadlineMs = 2_147_483_647;

const ident = z.string().max(1024);
const envelopeSchema = z.strictObject({
  type: z.literal("legacyTool"), v: z.literal(1), kind: z.string().max(32), generation: ident,
  sessionId: ident, runId: ident, requestId: ident, toolCallId: ident, seq: z.int().nonnegative(), body: z.json(),
});
type Envelope = z.output<typeof envelopeSchema>;
const nonEmpty = ident.min(1);
const bindingSchema = z.strictObject({
  collab: collabSchema.optional(),
  team: z.strictObject({name: nonEmpty, member: nonEmpty}).optional(),
  cwd: z.string().min(1).max(4096).refine(isAbsolute, "工作目录必须是绝对路径"),
  protectedPaths: z.array(z.string().min(1).max(4096)).max(1024),
  botStoreId: nonEmpty.nullable(), botWorkspace: z.string().min(1).max(4096).nullable(),
  workspaceAvailable: z.boolean().optional(), restricted: z.boolean(), localClient: z.boolean(), includeMcp: z.boolean(), question: z.boolean(),
  // 原生宿主已接管的插件：Bun 不得再装配（装配本身可能有副作用）。
  nativePlugins: z.array(nonEmpty).max(64).optional(),
  nativePluginsAll: z.boolean().optional(),
  nativeRegistry: z.boolean().optional(),
  mainMailbox: z.literal("mcp").optional(),
  connectionId: z.uuid().optional(), canvas: canvasInfoSchema.nullable(), documents: z.boolean(), sessionId: nonEmpty, runId: nonEmpty, modelId: nonEmpty.nullable(),
});
type Binding = z.output<typeof bindingSchema>;
const bodySchemas = {
  refresh: z.strictObject({}),
  team: teamControl,
  temporaryOwner: z.discriminatedUnion("action", [
    z.strictObject({action:z.literal("open"),sessionId:z.uuid(),historyId:z.uuid(),directory:z.string().min(1).max(4096).refine(isAbsolute),source:z.string().min(1).max(4096),lease:z.string().nullable(),localOwner:z.boolean()}),
    z.strictObject({action:z.literal("close"),sessionId:z.uuid()}),
  ]),
  bind: z.strictObject({ contextId: nonEmpty, binding: bindingSchema, catalogRevision: z.int().positive() }),
  select: z.strictObject({contextId:nonEmpty, catalogRevision:z.int().positive(), names:z.array(nonEmpty)}),
  execute: z.strictObject({ contextId: nonEmpty, catalogRevision: z.int().positive(), toolName: nonEmpty,
    args: z.record(z.string(), z.json()), deadlineMs: z.int().positive() }),
  cancel: z.strictObject({}),
  release: z.strictObject({ contextId: nonEmpty }),
  answer: z.union([z.strictObject({ interactionId: nonEmpty, error: z.string().max(8000) }),
    z.strictObject({ interactionId: nonEmpty, value: z.json() })]),
  chunk: z.strictObject({ part: z.int().nonnegative(), parts: z.int().positive().max(maxChunkedBytes / chunkBytes + 1),
    data: z.string().max(Math.ceil(chunkBytes / 3) * 4).regex(/^[A-Za-z0-9+/]*={0,2}$/) }),
};
const chunkedSchema = z.strictObject({ chunked: z.strictObject({ parts: z.int().positive(), bytes: z.int().positive().max(maxChunkedBytes) }) });
const answerValueSchema = z.strictObject({ answer: z.string(), skipped: z.boolean().optional(),
  values: z.record(z.string(), z.union([z.string(), z.number(), z.boolean(), z.array(z.string())])).optional() });

type Ids = Pick<Envelope, "sessionId" | "runId" | "requestId" | "toolCallId">;
type Context = { selected: boolean; revision: number; binding: Binding; tools: Map<string, HostToolDefinition> } | { pending: true; released: boolean };
type Inflight = {
  ids: Ids; contextId: string; name: string; canvasArgs: unknown; seq: number; done: boolean; cancelled: boolean;
  controller: AbortController; signal: AbortSignal;
};
type Interaction = { requestId: string; seq: number; settle(result: { value: unknown } | Error): void };
type Assembly = { ids: Ids; timer: ReturnType<typeof setTimeout>; seq: number; parts: number; received: Buffer[]; bytes: number; broken: boolean };

const legacyFailure = (code: string, message: string, outcome: "notStarted" | "unknown") => ({ code, message, outcome });

export function attachLegacyToolBridge(send: (message: object) => void, generation: string) {
  const contexts = new Map<string, Context>();
  const temporaryOwners = new Set<string>();
  const inflight = new Map<string, Inflight>();
  const teamCalls = new Map<string, AbortController>();
  let lastExecute = 0;
  const interactions = new Map<string, Interaction>();
  const assemblies = new Map<string, Assembly>();
  const current = new AsyncLocalStorage<Inflight>();
  let catalogRevision = 0;
  let fingerprint = "";
  let signals: AbortSignal[] = [];
  let refreshing: Promise<number> | undefined;
  function refreshCatalog() {
    return refreshing ??= listTools().then(items => {
      const plugins = items.map(({ name, revision, enabled, loadError }) => ({ name, revision, enabled, loadError }))
        .sort((a, b) => a.name.localeCompare(b.name));
      const next = JSON.stringify(plugins);
      if (!closed && (next !== fingerprint || signals.some(signal => signal.aborted))) {
        fingerprint = next;
        signals = plugins.filter(tool => tool.enabled).map(tool => getToolLifecycleSignal(tool.name));
        emit("catalog", { sessionId: "", runId: "", requestId: "", toolCallId: "" }, 0, { revision: ++catalogRevision, plugins });
      }
      return catalogRevision;
    }).finally(() => { refreshing = undefined; });
  }
  let closed = false;

  // 序列化超过 3 MiB 的帧改为分块发送；body 超过 32 MiB 时抛错，由调用方按协议错误结束。
  function emit(kind: string, ids: Ids, seq: number, body: unknown) {
    if (closed) return;
    const frame = { type: "legacyTool", v: 1, kind, generation, ...ids, seq, body };
    const text = JSON.stringify(frame);
    if (Buffer.byteLength(text) <= chunkThreshold) { send(frame); return; }
    const bytes = Buffer.from(JSON.stringify(body));
    if (bytes.length > maxChunkedBytes) throw new Error("工具桥帧超过 32 MiB 上限");
    const parts = Math.ceil(bytes.length / chunkBytes);
    for (let part = 0; part < parts; part++) {
      const data = bytes.subarray(part * chunkBytes, (part + 1) * chunkBytes).toString("base64");
      send({ type: "legacyTool", v: 1, kind: "chunk", generation, ...ids, seq, body: { part, parts, data } });
    }
    send({ ...frame, body: { chunked: { parts, bytes: bytes.length } } });
  }

  // 每个请求只有一个终态；发送失败时退回 error/unknown，仍失败则记 stderr。
  function finish(entry: Inflight, kind: "result" | "error" | "cancelled", body: unknown) {
    if (entry.done) return;
    entry.done = true;
    try { emit(kind, entry.ids, ++entry.seq, body); }
    catch (cause) {
      console.error("工具桥终态发送失败", cause);
      if (kind === "error") return;
      try { emit("error", entry.ids, ++entry.seq, legacyFailure("encodeFailed", "工具结果无法发送", "unknown")); }
      catch (again) { console.error("工具桥错误终态发送失败", again); }
    }
  }

  // 交互只能挂在本上下文一次在途 execute 上，随该次执行的取消或上下文释放以错误结束。
  function interact(kind: "question" | "canvas" | "workbench", contextId: string, body: object, signal?: AbortSignal) {
    const entry = current.getStore();
    if (!entry || entry.contextId !== contextId || entry.done) throw new Error("交互只能在本上下文的工具执行中发起");
    const combined = signal ? AbortSignal.any([signal, entry.signal]) : entry.signal;
    combined.throwIfAborted();
    const interactionId = randomUUID();
    return new Promise<unknown>((resolve, reject) => {
      const abort = () => settle(new Error("交互已取消"));
      const settle = (result: { value: unknown } | Error) => {
        if (!interactions.delete(interactionId)) return;
        combined.removeEventListener("abort", abort);
        if (result instanceof Error) reject(result);
        else resolve(result.value);
      };
      const seq = ++entry.seq;
      interactions.set(interactionId, { requestId: entry.ids.requestId, seq, settle });
      combined.addEventListener("abort", abort, { once: true });
      try { emit(kind, entry.ids, seq, { contextId, interactionId, ...body }); }
      catch (cause) { settle(cause instanceof Error ? cause : new Error("发送交互失败")); }
    });
  }

  async function bind(frame: Envelope, body: z.output<typeof bodySchemas.bind>) {
    const ids = idsOf(frame);
    const reject = (code: string, message: string) => {
      try { emit("error", ids, 1, legacyFailure(code, message, "notStarted")); } catch (cause) { console.error("工具桥绑定错误发送失败", cause); }
    };
    const { contextId, binding } = body;
    if (contexts.has(contextId)) return reject("contextExists", "上下文已存在");
    if (contexts.size >= maxContexts) return reject("tooManyContexts", "工具上下文数量超过上限");
    const slot: Context = { pending: true, released: false };
    contexts.set(contextId, slot);
    const timeout = setTimeout(() => {
      if (contexts.get(contextId) === slot) { contexts.delete(contextId); slot.released = true; reject("bindTimeout", "工具绑定超时"); }
    }, 15_000);
    let tools: Map<string, HostToolDefinition & { pluginName?: string }>;
    const teamOrigins = new Map<string, string>();
    try {
      if (await refreshCatalog() !== body.catalogRevision) throw new Error("插件目录已变更");
      const canvas: CanvasContext | undefined = binding.canvas ? {
        // 名称已由 canvasInfoSchema 的正则限定为 node: 前缀。
        ...binding.canvas as CanvasInfo,
        call(request, signal) {
          const entry = current.getStore();
          if (!entry || entry.contextId !== contextId) throw new Error("工作台调用不属于当前上下文");
          const args = checkedCanvasArgs(entry.name, entry.canvasArgs, request.name, request.args);
          return interact("canvas", contextId, { name: request.name, args }, signal);
        },
      } : undefined;
      const question: QuestionContext | undefined = binding.question ? {
        async ask(_toolCallId, request, signal) {
          return answerValueSchema.parse(await interact("question", contextId, { request }, signal)) as QuestionAnswer;
        },
      } : undefined;
      const bindDocuments = !binding.botStoreId && !binding.nativeRegistry ? bindWorkDocuments(binding.connectionId, binding.cwd) : undefined;
      const list = await createAgentTools(binding.cwd, canvas, question, binding.includeMcp, binding.protectedPaths,
        binding.botStoreId ?? undefined, {
          workspaceAvailable: binding.workspaceAvailable, restricted: binding.restricted, localClient: binding.localClient, botWorkspace: binding.botWorkspace ?? undefined,
          modelId: binding.modelId ?? undefined, connectionId: binding.connectionId, nativePlugins: binding.nativePlugins, nativePluginsAll: binding.nativePluginsAll, mainMailbox: binding.mainMailbox,
          onPluginInstalled: async item => { if (item.kind === "tool") await refreshCatalog(); },
          ...(binding.documents && !binding.nativeRegistry ? { callDocument: (directory: string, name: string, args: Record<string, unknown>, signal?: AbortSignal) =>
            interact("workbench", contextId, { directory, name, args }, signal) } : {}),
        });
      tools = new Map(list
        .filter(tool => !bridgeExcluded.has(tool.name) && (!binding.nativeRegistry || !nativeRegistryExcluded.has(tool.name)))
        .flatMap(tool => bindDocuments ? bindDocuments(tool) : [tool])
        .map(tool => [tool.name, tool]));
      if (binding.collab) await addCollabTools(binding, question, tools);
      if (binding.team) await addPrivateTeamTools(binding, canvas, tools, teamOrigins);
      if (await refreshCatalog() !== body.catalogRevision) throw new Error("插件目录已变更");
    } catch (cause) {
      if (contexts.get(contextId) === slot) contexts.delete(contextId);
      return reject("bindFailed", cause instanceof Error ? cause.message : "工具上下文创建失败");
    } finally { clearTimeout(timeout); }
    if (closed) return;
    if (slot.released || contexts.get(contextId) !== slot) {
      if (contexts.get(contextId) === slot) contexts.delete(contextId);
      return reject("contextReleased", "上下文已释放");
    }
    let descriptors: object[];
    try {
      const plain = toolDescriptors(tools, new Set(tools.keys()));
      descriptors = plain.map(item => {
        const tool = tools.get(item.name)!;
        const origin = teamOrigins.has(item.name) ? `teamPlugin:${teamOrigins.get(item.name)}` : tool.pluginName ? `plugin:${tool.pluginName}` : item.name.startsWith("mcp_") ? "externalMcp" : "host";
        const rules = [...new Set((tool.promptGuidelines ?? []).map(rule => rule.trim()).filter(Boolean))];
        return { ...item, label: tool.label, origin, rules };
      });
    } catch (cause) {
      contexts.delete(contextId);
      return reject("bindFailed", cause instanceof Error ? cause.message : "工具声明无效");
    }
    contexts.set(contextId, { selected:false, revision: catalogRevision, binding, tools });
    try { emit("bound", ids, 1, { contextId, revision: catalogRevision, tools: descriptors }); }
    catch (cause) { contexts.delete(contextId); console.error("工具桥绑定结果发送失败", cause); reject("encodeFailed", "工具声明无法发送"); }
  }

  async function execute(frame: Envelope, body: z.output<typeof bodySchemas.execute>) {
    const ids = idsOf(frame);
    const controller = new AbortController();
    const entry: Inflight = { ids, contextId: body.contextId, name: body.toolName, canvasArgs: structuredClone(body.args), seq: 0, done: false, cancelled: false, controller,
      // deadlineMs 是 Rust 给出的绝对时间（Unix 毫秒），换算成剩余时长作为安全网。
      signal: AbortSignal.any([controller.signal, AbortSignal.timeout(Math.min(maxDeadlineMs, Math.max(0, body.deadlineMs - Date.now())))]) };
    if (inflight.size >= maxInflight) return finish(entry, "error", legacyFailure("tooManyCalls", "在途工具调用过多", "notStarted"));
    inflight.set(ids.requestId, entry);

    // 只有工具实际收束才确认 cancelled。忽略取消的插件超过宽限期后只报告结果未知。
    let timer: ReturnType<typeof setTimeout> | undefined;
    const abandoned = new Promise<void>(resolve => {
      entry.signal.addEventListener("abort", () => {
        if (!entry.done) timer = setTimeout(() => {
          finish(entry, "error", legacyFailure("unconfirmed", "工具未确认停止", "unknown"));
          resolve();
        }, 15_000);
      }, { once: true });
    });
    try { await Promise.race([run(entry, body), abandoned]); }
    catch { finish(entry, "error", legacyFailure("executeFailed", "工具执行失败", "unknown")); }
    finally { inflight.delete(ids.requestId); controller.abort(); clearTimeout(timer); }
  }

  async function run(entry: Inflight, body: z.output<typeof bodySchemas.execute>) {
    const context = contexts.get(body.contextId);
    if (!context || "pending" in context || !context.selected) return finish(entry, "error", legacyFailure("unknownContext", "工具上下文不存在或已释放", "notStarted"));
    if (entry.ids.sessionId !== context.binding.sessionId || entry.ids.runId !== context.binding.runId)
      return finish(entry, "error", legacyFailure("wrongTarget", "工具不属于本轮", "notStarted"));
    if (await refreshCatalog() !== context.revision || context.revision !== body.catalogRevision) return finish(entry, "error", legacyFailure("revisionMismatch", "工具目录修订不符", "notStarted"));
    const tool = context.tools.get(body.toolName);
    if (!tool) return finish(entry, "error", legacyFailure("unknownTool", "工具不在该上下文中", "notStarted"));
    const { binding } = context;
    const invalidProgress = new AbortController();
    const signal = AbortSignal.any([entry.signal, invalidProgress.signal]);
    // 与 session.ts 传给 toolCallbacks 的执行上下文一致。
    const ctx: HostToolExecutionContext = { cwd: binding.cwd, mode: "rpc", hasUI: false, signal,
      ...(binding.modelId ? { model: { id: binding.modelId, input: ["text", "image"] } } : {}),
      sessionManager: { getSessionId: () => binding.sessionId } };
    let accepting = true;
    let taskNotCreated = false;
    const onUpdate = (partial: HostToolResult) => {
      if (!accepting || signal.aborted || entry.done) return;
      // 插件可在独立回调内发送进度，异常必须在此捕获。
      try { emit("update", entry.ids, ++entry.seq, { result: packHostToolResult(partial) }); }
      catch (cause) { invalidProgress.abort(new InvalidHostToolResult("工具返回了无效的进度数据，本次调用已停止", { cause })); }
    };
    const aborted = () => {
      if (entry.cancelled) return finish(entry, "cancelled", {});
      if (invalidProgress.signal.aborted) return finish(entry, "error", legacyFailure("invalidResult", "工具返回了无效的进度数据，本次调用已停止", "unknown"));
      return finish(entry, "error", legacyFailure("deadlineExceeded", "工具执行超过截止时间", "unknown"));
    };
    try {
      let value: HostToolResult;
      if (entry.cancelled || signal.aborted || Date.now() >= body.deadlineMs || contexts.get(body.contextId) !== context)
        return finish(entry, "error", legacyFailure("inactive", "工具调用已失效", "notStarted"));
      try { value = await current.run(entry, () => tool.execute(entry.ids.toolCallId, body.args, signal, onUpdate, ctx)); }
      catch (cause) {
        if (signal.aborted) return aborted();
        if (cause instanceof InvalidHostToolResult) return finish(entry, "error", legacyFailure("invalidResult", cause.message, "unknown"));
        if (cause instanceof Error && (cause.name === "AbortError" || "code" in cause && cause.code === "KERNEL_CONTROL_UNAVAILABLE")) {
          return finish(entry, "error", legacyFailure("aborted", cause.message || "工具执行中止", "unknown"));
        }
        if (["generateImage", "generateVideo", "generateAudio"].includes(body.toolName)) {
          const evidence = z.object({ data: z.object({ taskNotCreated: z.literal(true), requestId: z.string().optional() }) })
            .refine(({ data }) => data.requestId === undefined || data.requestId === body.args.requestId);
          taskNotCreated = cause instanceof Error && (cause.name === "ZodError" || evidence.safeParse(cause).success || evidence.safeParse(cause.cause).success);
        }
        value = executionError(cause);
      }
      if (signal.aborted) return aborted();
      accepting = false;
      let result: unknown;
      try { result = await packFinalToolResult(binding.cwd, value, signal); }
      catch (cause) {
        if (signal.aborted) return aborted();
        return finish(entry, "error", legacyFailure("invalidResult", cause instanceof Error ? cause.message : "工具结果无效", "unknown"));
      }
      if (signal.aborted) return aborted();
      finish(entry, "result", { result, taskNotCreated });
    } finally { accepting = false; }
  }

  function cancelEntry(entry: Inflight, reason: string) {
    entry.cancelled = true;
    entry.controller.abort(new Error(reason));
  }

  // 分块按 requestId 与 seq 重组；不齐全、不连续或总字节不符时返回 Error。
  function assemble(frame: Envelope): unknown {
    const marker = chunkedSchema.safeParse(frame.body);
    if (!marker.success) return frame.body;
    const key = `${frame.requestId}/${frame.seq}`;
    const assembly = assemblies.get(key);
    if (assembly) clearTimeout(assembly.timer);
    assemblies.delete(key);
    const { parts, bytes } = marker.data.chunked;
    if (!assembly || !sameIds(assembly.ids, frame) || assembly.broken || assembly.seq !== frame.seq || assembly.parts !== parts
      || assembly.received.length !== parts || assembly.bytes !== bytes) return new Error("分块不完整或与目标帧不一致");
    try { return JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(assembly.received))); }
    catch { return new Error("分块内容无法解码"); }
  }

  function receiveChunk(frame: Envelope) {
    const parsed = bodySchemas.chunk.safeParse(frame.body);
    const entry = inflight.get(frame.requestId);
    if (entry && !sameIds(entry.ids, frame)) return;
    if (!entry && frame.toolCallId && (frame.seq !== 0 || Number(frame.requestId) <= lastExecute)) return;
    const key = `${frame.requestId}/${frame.seq}`;
    let assembly = assemblies.get(key);
    if (!assembly) {
      if (assemblies.size >= maxAssemblies) { console.error("工具桥同时重组的分块过多，已丢弃"); return; }
      assembly = { ids: idsOf(frame), timer: setTimeout(() => assemblies.delete(key), 15_000), seq: frame.seq, parts: parsed.success ? parsed.data.parts : 0, received: [], bytes: 0, broken: false };
      assemblies.set(key, assembly);
    }
    if (!sameIds(assembly.ids, frame)) return;
    if (!parsed.success || assembly.broken) { assembly.broken = true; return; }
    const { part, parts, data } = parsed.data;
    const bytes = Buffer.from(data, "base64");
    if (parts !== assembly.parts || part >= parts || part !== assembly.received.length
      || assembly.bytes + bytes.length > maxChunkedBytes) { assembly.broken = true; return; }
    assembly.received.push(bytes);
    assembly.bytes += bytes.length;
  }

  function dispatch(frame: Envelope) {
    if (frame.kind === "chunk") return receiveChunk(frame);
    if (!Object.hasOwn(bodySchemas, frame.kind) || frame.kind === "chunk") { console.error("工具桥收到未知帧类型", frame.kind); return; }
    const kind = frame.kind as Exclude<keyof typeof bodySchemas, "chunk">;
    const entry = inflight.get(frame.requestId);
    if (kind === "execute") {
      const serial = Number(frame.requestId);
      if (!Number.isSafeInteger(serial) || serial <= lastExecute || String(serial) !== frame.requestId || frame.seq !== 0
        || !frame.sessionId || !frame.runId || !frame.toolCallId) return;
      lastExecute = serial;
    } else if (kind === "cancel" || kind === "answer") {
      if (!entry || !sameIds(entry.ids, frame) || (kind === "cancel" && frame.seq !== Number.MAX_SAFE_INTEGER)) return;
    } else if (frame.seq !== 0 || frame.toolCallId || frame.runId || frame.sessionId || (kind === "refresh" || kind === "team" || kind === "bind" || kind === "select" || kind === "temporaryOwner") !== Boolean(frame.requestId)) return;
    const raw = assemble(frame);
    const parsed = raw instanceof Error ? undefined : bodySchemas[kind].safeParse(raw);
    const startable = kind === "refresh" || kind === "team" || kind === "bind" || kind === "select" || kind === "temporaryOwner" || kind === "execute";
    if (!parsed?.success) {
      const message = raw instanceof Error ? raw.message : "工具桥帧内容无效";
      if (startable && frame.requestId && !inflight.has(frame.requestId)) {
        try { emit("error", idsOf(frame), 1, legacyFailure("protocolError", message, "notStarted")); }
        catch (cause) { console.error("工具桥错误发送失败", cause); }
      } else console.error("工具桥丢弃无效帧", kind, message);
      return;
    }
    if (kind === "refresh") {
      void (async () => {
        // 进行中的那次可能早于本次改动开始读盘，等它结束后重读。
        await refreshing?.catch(() => {});
        const revision = await refreshCatalog();
        emit("bound", idsOf(frame), 1, { revision });
      })().catch(cause => {
        console.error("工具桥目录刷新失败", cause);
        emit("error", idsOf(frame), 1, legacyFailure("catalog", "插件目录读取失败", "notStarted"));
      });
      return;
    }
    if (kind === "team") {
      if (teamCalls.has(frame.requestId)) return;
      const controller = new AbortController();
      teamCalls.set(frame.requestId, controller);
      void runTeamControl(parsed.data as z.output<typeof teamControl>, controller.signal, event => emit("teamEvent", idsOf(frame), 0, event))
        .then(value => emit("bound", idsOf(frame), 1, { value }))
        .catch(error => emit("error", idsOf(frame), 1, legacyFailure("team", error instanceof Error ? error.message : "团队调用失败", "unknown")))
        .finally(() => teamCalls.delete(frame.requestId));
      return;
    }
    if (kind === "temporaryOwner") {
      const owner = parsed.data as z.output<typeof bodySchemas.temporaryOwner>;
      void (async () => {
        if (owner.action === "open") {
          registerTemporaryOwner(owner);
          temporaryOwners.add(owner.sessionId);
        } else if (temporaryOwners.has(owner.sessionId)) {
          await closeTemporaryOwner(owner.sessionId);
          temporaryOwners.delete(owner.sessionId);
        }
        emit("bound", idsOf(frame), 1, {contextId:owner.sessionId, revision:1});
      })().catch(() => emit("error", idsOf(frame), 1, legacyFailure("browserOwner", "临时浏览器归属更新失败", "unknown")));
      return;
    }
    if (kind === "execute") {
      void execute(frame, parsed.data as z.output<typeof bodySchemas.execute>).catch(cause => console.error("工具桥执行异常", cause));
      return;
    }
    if (kind === "select") {
      const {contextId,catalogRevision: revision,names} = parsed.data as z.output<typeof bodySchemas.select>;
      const candidate = contexts.get(contextId);
      if (!candidate || "pending" in candidate || candidate.selected || revision !== catalogRevision || revision !== candidate.revision
        || signals.some(signal => signal.aborted) || names.some(name => !candidate.tools.has(name))) {
        emit("error",idsOf(frame),1,legacyFailure("inactive","候选目录已失效","notStarted")); return;
      }
      const tools = new Map(names.map(name => [name,candidate.tools.get(name)!]));
      contexts.set(contextId,{...candidate,selected:true,tools});
      emit("bound",idsOf(frame),1,{contextId,revision}); return;
    }
    if (kind === "bind") {
      void bind(frame, parsed.data as z.output<typeof bodySchemas.bind>).catch(cause => console.error("工具桥绑定异常", cause));
      return;
    }
    if (kind === "cancel") {
      if (entry) cancelEntry(entry, "工具调用已取消");
      return;
    }
    if (kind === "release") {
      const { contextId } = parsed.data as z.output<typeof bodySchemas.release>;
      teamCalls.get(contextId)?.abort();
      const context = contexts.get(contextId);
      if (context && "pending" in context) context.released = true;
      contexts.delete(contextId);
      for (const entry of inflight.values()) if (entry.contextId === contextId) cancelEntry(entry, "工具上下文已释放");
      return;
    }
    const answer = parsed.data as z.output<typeof bodySchemas.answer>;
    const interaction = interactions.get(answer.interactionId);
    if (!interaction || interaction.seq !== frame.seq || interaction.requestId !== frame.requestId) { console.error("工具桥收到未知交互的回答", answer.interactionId); return; }
    interaction.settle("error" in answer ? new Error(answer.error || "交互失败") : { value: answer.value });
  }

  const stopDocuments = onOpenDocuments(paths => emit("documents", { sessionId: "", runId: "", requestId: "", toolCallId: "" }, 0, { paths }));
  void refreshCatalog().catch(cause => console.error("工具桥目录发送失败", cause));

  return {
    receive(command: unknown): boolean {
      if (typeof command !== "object" || command === null || (command as { type?: unknown }).type !== "legacyTool") return false;
      if (closed) return true;
      const parsed = envelopeSchema.safeParse(command);
      if (!parsed.success) { console.error("工具桥信封无效，已丢弃"); return true; }
      if (parsed.data.generation !== generation) return true;
      try { dispatch(parsed.data); } catch (cause) { console.error("工具桥处理帧失败", cause); }
      return true;
    },
    close() {
      if (closed) return;
      closed = true;
      stopDocuments();
      for (const entry of inflight.values()) cancelEntry(entry, "工具桥已关闭");
      for (const context of contexts.values()) if ("pending" in context) context.released = true;
      contexts.clear();
      for (const call of teamCalls.values()) call.abort();
      teamCalls.clear();
      for (const id of temporaryOwners) void closeTemporaryOwner(id).catch(cause => console.error("临时浏览器关闭失败", cause));
      temporaryOwners.clear();
      for (const assembly of assemblies.values()) clearTimeout(assembly.timer);
      assemblies.clear();
    },
  };
}

function idsOf(frame: Envelope): Ids {
  return { sessionId: frame.sessionId, runId: frame.runId, requestId: frame.requestId, toolCallId: frame.toolCallId };
}

function sameIds(a: Ids, b: Ids) {
  return a.requestId === b.requestId && a.sessionId === b.sessionId && a.runId === b.runId && a.toolCallId === b.toolCallId;
}
