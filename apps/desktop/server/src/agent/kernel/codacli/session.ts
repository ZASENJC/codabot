import { AsyncLocalStorage } from "node:async_hooks";
import { assertLease } from "@/utils/workspace/lease";
import { isDeepStrictEqual } from "node:util";
import { currentFileAccessScope } from "@coda/file";
import type { HostAgentSession, HostHistory, HostSessionEvent } from "@coda/agent-kernel";
import { kernelCommands, parseKernelInput, type KernelMediaContent } from "@coda/contracts/kernelEvent";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { checkpointFormat, compactionSystemPrompt } from "@/agent/runtime/codaExtension";
import { beginCodacliTurn, codacliHistoryBytes, ensureCodacliHistory, finishCodacliTurn, invalidateCodacliMemory, refreshCodacliHistory } from "../history";
import type { SessionOptions } from "../sessionOptions";
import { compactTokensBefore, exceedsCompactionThreshold, needsPromptCompaction } from "../historyEstimate";
import { channelError, digestResult, kernelCommand, kernelErrorMessage, kernelFrames, kernelRequest, openResult, readReply, snapshotResult } from "./control";
import { assertImageRoute, expandSkill, kernelContext, unsupported } from "./context";
import { steeringQueue, decodeInput } from "./steering";
import { hostEvents } from "./events";
import { productTools, toolCallbacks, toolDescriptors } from "./tools";

const summaryInstructions = `${compactionSystemPrompt}\n\n${checkpointFormat}`;

type Operation = { turnCompacting?: boolean; prompt: boolean; runId?: string | null; controller: AbortController; handle?: string; finished: Promise<void>; abortRemote?: Promise<void> };

const caller = new AsyncLocalStorage<{ cwd: string; localOwner: boolean; clientId?: string }>();

export function assertCodacliWriteAccess(cwd: string, clientId?: string) {
  const parent = caller.getStore();
  return assertLease(cwd, clientId ?? (parent?.cwd === cwd ? parent.clientId : undefined));
}

const unavailableMemory = new WeakSet<HostHistory>();
function memoryFailure(cause?: unknown) {
  return Object.assign(new Error("内存会话最终快照无法确认，请关闭并新建临时对话或团队任务", { cause }), { status: 409, code: "KERNEL_MEMORY_UNAVAILABLE" });
}
export function assertRecoverableHistory(history: HostHistory) {
  if (unavailableMemory.has(history)) throw memoryFailure();
}

export function createCodacliSession(options: SessionOptions): HostAgentSession {
  const { cwd, history, binding } = options;
  assertRecoverableHistory(history);
  const parent = caller.getStore();
  const access = { cwd, localOwner: (options.localOwner ?? parent?.localOwner ?? false) && parent?.localOwner !== false,
    clientId: options.clientId ?? (parent?.cwd === cwd ? parent.clientId : undefined) };
  const sessionId = history.getSessionId();
  const tools = productTools(options.tools, cwd, options.question);
  let activeTools = new Set(tools.keys());
  const queue = steeringQueue();
  const listeners = new Set<(event: HostSessionEvent) => void>();
  const send = (event: HostSessionEvent) => { for (const listener of listeners) listener(event); };
  const context = kernelContext(options);
  let events = hostEvents(binding.model, send);
  let active: Operation | undefined;
  let disposed = false;
  const key = parseCustomModelKey(binding.model.modelId);
  const model = key ? { modelId: key.modelId, customProviderId: key.providerId } : { modelId: binding.model.modelId };
  const memory = !history.getSessionFile();

  async function open() {
    const location = await ensureCodacliHistory(history, cwd);
    const root = history.getLeafId() === null && history.getEntries().length > 0;
    const body = { ...location, workspace: cwd, clientId: access.clientId, scopeId: currentFileAccessScope(), ...(root ? { root } : {}),
      ...(memory ? { storage: "memory", directory: "", jsonl: new TextDecoder("utf-8", { fatal: true }).decode(codacliHistoryBytes(history)) } : { storage: "file" }) };
    const result = await readReply(await kernelRequest("open", body), openResult);
    if (result.sessionId !== sessionId) throw channelError("内核打开了不同的会话");
    return result.handle;
  }
  function remoteAbort(op: Operation) {
    if (op.handle) op.abortRemote ??= kernelCommand("abort", { handle: op.handle, sessionId, runId: op.runId });
    return op.abortRemote;
  }
  async function abort() {
    const op = active;
    if (!op) return;
    op.controller.abort();
    try { await remoteAbort(op); } finally { await op.finished; }
  }
  // 整条 prompt（含轮前压缩、溢出恢复）只占用一次，取消也覆盖两段原生操作之间的交接。
  async function operate<T>(prompt: boolean, work: (op: Operation) => Promise<T>): Promise<T> {
    assertRecoverableHistory(history);
    if (disposed || active) throw new Error(disposed ? "内核会话已关闭" : "内核会话正在使用");
    const controller = new AbortController();
    const finished = Promise.withResolvers<void>();
    const op: Operation = { prompt, controller, finished: finished.promise };
    active = op;
    const onAbort = () => { void abort().catch(error => console.error("无法确认内核取消状态", error)); };
    options.signal?.addEventListener("abort", onAbort, { once: true });
    try {
      options.signal?.throwIfAborted();
      if (!memory) await assertLease(cwd, access.clientId);
      return await work(op);
    } catch (cause) {
      if (cause instanceof Error) {
        const message = kernelErrorMessage(cause.message, cause.message);
        if (message !== cause.message) throw Object.assign(new Error(message, { cause }), { code: cause.message });
      }
      throw cause;
    } finally { options.signal?.removeEventListener("abort", onAbort); active = undefined; finished.resolve(); }
  }
  async function withHandle<T>(op: Operation, runId: string | null, work: (handle: string, signal: AbortSignal) => Promise<T>) {
    const signal = op.controller.signal;
    signal.throwIfAborted();
    op.runId = runId;
    const handle = await open();
    op.handle = handle;
    try {
      signal.throwIfAborted();
      beginCodacliTurn(history);
      try { return await work(handle, signal); }
      catch (cause) { await remoteAbort(op); throw cause; }
      finally {
        // 先等内核与 Bun 工具终止，再合并宿主期间追加的 metadata；失败保留原历史并报错。
        if (memory) {
          try {
            const { jsonl } = await readReply(await kernelRequest("snapshot", { handle }), snapshotResult);
            finishCodacliTurn(history, undefined, new TextEncoder().encode(jsonl));
          } catch (cause) {
            unavailableMemory.add(history);
            invalidateCodacliMemory(history);
            throw memoryFailure(cause);
          }
        } else {
          const { sha256 } = await readReply(await kernelRequest("snapshot", { handle }), digestResult);
          await assertLease(cwd, access.clientId);
          finishCodacliTurn(history, undefined, undefined, sha256);
        }
      }
    } finally {
      try {
        if (runId) await queue.clear(true);
        await kernelCommand("close", { handle });
      } catch (cause) { if (unavailableMemory.has(history)) throw memoryFailure(cause); throw cause; }
      finally { op.handle = undefined; op.abortRemote = undefined; op.runId = undefined; }
    }
  }
  async function route(signal: AbortSignal) {
    if (!binding.resolveKernelRoute) throw new Error("当前模型没有受信的内核路由");
    const grant = await binding.resolveKernelRoute(signal);
    if (grant.target.kind !== "online" && (!access.localOwner || grant.target.deviceAccess !== "localOwner")) {
      throw Object.assign(new Error("仅电脑本机主人可以使用自定义供应商模型"), { status: 403 });
    }
    return grant;
  }

  async function runOnce(op: Operation, content: string, media: readonly KernelMediaContent[] = []) {
    op.controller.signal.throwIfAborted();
    const runId = crypto.randomUUID();
    const grant = await route(op.controller.signal);
    op.controller.signal.throwIfAborted();
    if (options.promptHasImages) assertImageRoute(grant);
    await ensureCodacliHistory(history, cwd);
    op.controller.signal.throwIfAborted();
    // 只有媒体附件、没有文字时不发空文字块。
    const parts = [...(content || !media.length ? [{ type: "text", text: content }] : []), ...media];
    const command = parseKernelInput(kernelCommands.runOptions, { runId, model, systemPrompt: context.prepare(), content: parts,
      thinkingLevel: binding.requestedThinkingLevel, contextWindow: binding.model.contextWindow, maxOutputTokens: binding.model.maxOutputTokens });
    return withHandle(op, runId, async (handle, signal) => {
      const initialTools = activeTools;
      const descriptors = toolDescriptors(tools, initialTools);
      events = hostEvents({ ...binding.model, protocol: grant.protocol }, send);
      const io = new AbortController();
      let activity = false;
      let stoppedAtTurn = false;
      let terminal = false;
      let started = false;
      let initialPreflight = true;
      let firstBoundary = true;
      let pendingCompaction: { previousId?: string; tokensBefore: number; end: PromiseWithResolvers<void> } | undefined;
      async function refresh(signal?: AbortSignal) {
        if (!memory) { refreshCodacliHistory(history); return; }
        const { jsonl } = await readReply(await kernelRequest("snapshot", { handle }, signal), snapshotResult);
        refreshCodacliHistory(history, undefined, new TextEncoder().encode(jsonl));
      }
      const endActivity = () => { if (activity) { activity = false; options.requestActivity?.end(); } };
      const callbacks = toolCallbacks({ handle, sessionId, runId, signal: AbortSignal.any([signal, io.signal]),
        context: { cwd, mode: "rpc", hasUI: false, model: { id: binding.model.modelId, input: ["text", "image"] }, sessionManager: { getSessionId: () => sessionId } },
        activeTool: name => activeTools.has(name) ? tools.get(name) : undefined,
        fail: error => io.abort(error),
        beforeRequest: async (signal, pendingTokens, terminate) => {
          // A 步已经检查了这次 run 的首次生成；保留它的首轮预检溢出恢复。
          if (firstBoundary) { firstBoundary = false; return { kind: "continue" }; }
          if (options.compaction === false || terminate || options.stopAfterTurn?.()) return { kind: "continue" };
          await refresh(signal);
          const tokensBefore = compactTokensBefore(history, liveSystem) + pendingTokens;
          if (!exceedsCompactionThreshold(tokensBefore, binding.model)) return { kind: "continue" };
          if (options.requestActivity) { await options.requestActivity.begin(signal); activity = true; }
          if (!isDeepStrictEqual(grant, await route(signal))) throw new Error("本轮模型授权发生变化，请重新发送");
          context.check(true);
          pendingCompaction = { previousId: history.getBranch().findLast(e => e.type === "compaction")?.id, tokensBefore, end: Promise.withResolvers<void>() };
          return { kind: "compact", instructions: summaryInstructions, tokensBefore };
        },
        beforeModel: async (signal, terminate) => {
          // 模型回调与内核事件来自两个发送者。等摘要刷新和通知完成，再投影新一轮。
          const end = pendingCompaction?.end;
          if (end) {
            const release = () => end.resolve();
            signal.addEventListener("abort", release, { once: true });
            try { signal.throwIfAborted(); await end.promise; signal.throwIfAborted(); }
            finally { signal.removeEventListener("abort", release); }
          }
          events.beginModel();
          endActivity();
          if (options.requestActivity) { await options.requestActivity.begin(signal); activity = true; }
          signal.throwIfAborted();
          if (terminate || options.stopAfterTurn?.()) { stoppedAtTurn = true; return false; }
          if (!isDeepStrictEqual(grant, await route(signal))) throw new Error("本轮模型授权发生变化，请重新发送");
          await refresh(signal);
          context.check(true);
          const overrides = await context.modelOverrides(history, toolDescriptors(tools, activeTools), grant, signal);
          signal.throwIfAborted();
          return overrides;
        },
      });
      try {
        const response = await kernelRequest("run", { handle, options: command, tools: descriptors, route: grant }, io.signal);
        await queue.bind({ handle, sessionId, runId });
        if (initialTools !== activeTools) await queue.updateTools(toolDescriptors(tools, activeTools));
        for await (const frame of kernelFrames(response)) {
          if (terminal) throw channelError("内核结束后继续发送了事件");
          // beforeModel、工具或已送达的插话都发生在用户消息提交之后，不能重放。
          if (!("callback" in frame && frame.callback === "beforeRequest") &&
            (!("event" in frame) || !["start", "error", "done"].includes(frame.event.type))) initialPreflight = false;
          if ("inputDelivered" in frame) {
            if (!memory) refreshCodacliHistory(history);
            events.delivered(decodeInput(frame.inputDelivered));
            continue;
          }
          if ("cancel" in frame) { callbacks.cancel(frame.cancel); continue; }
          if ("callback" in frame) {
            if (frame.callback !== "beforeModel") endActivity();
            caller.run(access, () => callbacks.start(frame));
            continue;
          }
          const { event } = frame;
          if (event.type === "compaction") {
            if (!pendingCompaction) throw channelError("内核返回了未经本次请求确认的压缩事件");
            if (event.active) { op.turnCompacting = true; events.beginCompaction(); continue; }
            op.turnCompacting = false;
            endActivity();
            if (!("compactionReason" in frame)) throw channelError("内核未返回压缩结束状态");
            if (frame.compactionReason === "completed") {
              await refresh();
              const entry = history.getBranch().findLast(e => e.type === "compaction");
              if (!entry?.summary.trim() || entry.id === pendingCompaction.previousId || entry.tokensBefore !== pendingCompaction.tokensBefore) {
                throw channelError("内核未保存本次回合内压缩摘要");
              }
              send({ type: "compaction_end", reason: "threshold", result: { summary: entry.summary } });
            } else {
              send({ type: "compaction_end", reason: "threshold", ...(frame.compactionReason === "failed" ? { errorMessage: "回合内压缩失败，本轮已停止。" } : {}) });
            }
            pendingCompaction.end.resolve();
            pendingCompaction = undefined;
            continue;
          }
          if (event.type === "start") {
            if (started || !isDeepStrictEqual(model, event.model)) throw channelError("内核运行模型与授权不一致");
            started = true;
          }
          if (event.type === "toolCall" || event.type === "done") endActivity();
          if (event.type === "done") terminal = true;
          if (!memory && (event.type === "toolCall" || event.type === "done")) refreshCodacliHistory(history);
          if (!stoppedAtTurn || event.type !== "error") events.handle(stoppedAtTurn && event.type === "done" ? { type: "done", reason: "completed" } : event);
        }
        if (!terminal || !started) throw channelError("内核事件流提前结束");
      } finally { io.abort(); endActivity(); await callbacks.settle(); }
      signal.throwIfAborted();
      if (callbacks.failure) throw callbacks.failure;
      if (events.error) {
        if (initialPreflight && "code" in events.error && events.error.code === "MODEL_CONTEXT_LIMIT") return events.error;
        throw events.error;
      }
      return undefined;
    });
  }

  function liveSystem() {
    return { content: options.resources.systemPrompt(), toolChars: activeTools.size ? JSON.stringify(toolDescriptors(tools, activeTools)).length : 0 };
  }
  async function compactPhase(op: Operation, reason: "threshold" | "overflow" | "manual") {
    op.controller.signal.throwIfAborted();
    op.runId = null;
    send({ type: "compaction_start", reason });
    try {
      const grant = await route(op.controller.signal);
      context.check(false);
      const result = await withHandle(op, null, async (handle, signal) => {
        if (grant.target.kind === "magpie" && !isDeepStrictEqual(grant, await route(signal))) {
          throw new Error("本轮模型授权发生变化，请重新发送");
        }
        const tokensBefore = compactTokensBefore(history, liveSystem);
        const response = await kernelRequest("compact", { handle, model, instructions: summaryInstructions, tokensBefore, route: grant }).catch((cause: unknown) => {
          // 一次明确失败的摘要允许阈值路径继续原请求；通道或快照故障必须交回调用方。
          if (cause instanceof Error && "code" in cause && /^(MODEL_|ACCOUNT_REQUIRED$|EMBEDDED_ENGINE$|EMPTY_SESSION$|INCOMPLETE_TOOL_TURN$)/.test(String(cause.code))) return cause;
          throw cause;
        });
        return response instanceof Error ? response : readReply(response, kernelCommands.compactionResult);
      });
      op.controller.signal.throwIfAborted();
      if (result instanceof Error) {
        if (reason === "manual") throw result;
        if (reason === "overflow") throw new Error("上下文超限后未能完成压缩，请减少本次输入、新建对话或选择更大窗口的模型。", { cause: result });
        send({ type: "compaction_end", reason, errorMessage: "自动压缩未能生成摘要，本轮将尝试使用原对话继续。" });
        return;
      }
      const entry = history.getEntry(result.entryId);
      if (entry?.type !== "compaction" || !entry.summary.trim()) throw channelError("内核未保存有效的压缩摘要");
      send({ type: "compaction_end", reason, result: { summary: entry.summary } });
      return result;
    } catch (cause) {
      const error = cause instanceof Error ? cause : new Error("内核压缩失败");
      send({ type: "compaction_end", reason, ...(reason !== "manual" && op.controller.signal.aborted ? {} : { errorMessage: error.message }) });
      throw Object.assign(error, { stopHostRun: true });
    }
  }
  function prompt(text: string, input?: { expandPromptTemplates?: boolean; media?: readonly KernelMediaContent[] }) {
    return operate(true, async op => {
      const content = await expandSkill(text, options, input?.expandPromptTemplates !== false, op.controller.signal);
      const enabled = options.compaction !== false;
      if (enabled && needsPromptCompaction(history, binding.model, liveSystem)) await compactPhase(op, "threshold");
      const overflow = await runOnce(op, content, input?.media);
      if (!overflow) return;
      if (!enabled) throw overflow;
      await compactPhase(op, "overflow");
      const failed = await runOnce(op, content, input?.media);
      if (failed) throw failed;
    });
  }
  async function compact() {
    if (options.compaction === false) throw new Error("此会话未启用压缩");
    return operate(false, op => compactPhase(op, "manual"));
  }
  return {
    contextWindow: binding.model.contextWindow, get lastAssistant() { return events.last; }, get streamingMessage() { return events.streaming; },
    subscribe(listener) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    prompt, compact, abort,
    abortCompaction() { if (active?.runId === null || active?.turnCompacting) void abort().catch(error => console.error("内核压缩取消失败", error)); },
    dispose() { disposed = true; listeners.clear(); if (active) void abort().catch(error => console.error("内核会话关闭失败", error)); },
    async steer(text) {
      if (disposed) throw new Error("内核会话已关闭");
      await queue.enqueue({ text: await expandSkill(text, options, true, options.signal ?? new AbortController().signal) });
    },
    async sendCustomMessage(message) {
      if (disposed) throw new Error("内核会话已关闭");
      if (active?.prompt) await queue.enqueue(message);
      else history.appendCustomMessageEntry(message.customType, message.content, message.display, message.details);
    },
    hasQueuedCustomMessage: async type => (await queue.pending()).some(m => "customType" in m && m.customType === type),
    getSteeringMessages: async () => (await queue.pending()).flatMap(m => "text" in m ? [m.text] : []),
    async clearQueue() {
      const ordered = await queue.clear(false);
      return { ordered, steering: ordered.flatMap(m => "text" in m ? [m.text] : []), followUp: [] };
    },
    refreshContext() { if (active) throw unsupported("运行中的分支切换"); },
    async setActiveTools(names) {
      const selected = new Set(names);
      const descriptors = toolDescriptors(tools, selected);
      activeTools = selected;
      await queue.updateTools(descriptors);
    },
    async reloadResources() { /* 资源闭包在每次请求的 beforeModel 屏障重新读取。 */ },
    setKeepRecentTokens() { /* codacli 压缩生成完整摘要，原文与分支仍保存在历史中。 */ },
    transformMessages: context.transformMessages, transformPayload: context.transformPayload,
  };
}
