import { AsyncLocalStorage } from "node:async_hooks";
import { assertLease } from "@/utils/workspace/lease";
import { isDeepStrictEqual } from "node:util";
import { currentFileAccessScope } from "@coda/file";
import type { HostAgentSession, HostHistory, HostSessionEvent } from "@coda/agent-kernel";
import { kernelCommands, parseKernelInput } from "@coda/contracts/kernelEvent";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { checkpointFormat, compactionSystemPrompt } from "@/agent/runtime/codaExtension";
import { beginCodacliTurn, codacliHistoryBytes, ensureCodacliHistory, finishCodacliTurn, invalidateCodacliMemory, refreshCodacliHistory } from "../history";
import type { SessionOptions } from "../pi/session";
import { compactTokensBefore } from "../pi/history";
import { channelError, digestResult, kernelCommand, kernelErrorMessage, kernelFrames, kernelRequest, openResult, readReply, snapshotResult } from "./control";
import { expandSkill, kernelContext, unsupported } from "./context";
import { steeringQueue, decodeInput } from "./steering";
import { hostEvents } from "./events";
import { productTools, toolCallbacks, toolDescriptors } from "./tools";

type Operation = { runId: string | null; controller: AbortController; handle?: string; finished: Promise<void>; abortRemote?: Promise<void> };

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
  function operate(runId: string | null, prepare: (signal: AbortSignal) => Promise<(handle: string, signal: AbortSignal) => Promise<void>>) {
    assertRecoverableHistory(history);
    if (disposed || active) throw new Error(disposed ? "内核会话已关闭" : "内核会话正在使用");
    const controller = new AbortController();
    const finished = Promise.withResolvers<void>();
    const op: Operation = { runId, controller, finished: finished.promise };
    active = op;
    const onAbort = () => { void abort().catch(error => console.error("无法确认内核取消状态", error)); };
    options.signal?.addEventListener("abort", onAbort, { once: true });
    return (async () => {
      try {
        options.signal?.throwIfAborted();
        if (!memory) await assertLease(cwd, access.clientId);
        const work = await prepare(controller.signal);
        controller.signal.throwIfAborted();
        op.handle = await open();
        try {
          controller.signal.throwIfAborted();
          beginCodacliTurn(history);
          try { await work(op.handle, controller.signal); }
          catch (cause) {
            controller.abort(cause);
            await remoteAbort(op);
            throw cause;
          } finally {
            // 先等内核与 Bun 工具终止，再合并宿主期间追加的 metadata；失败保留原历史并报错。
            if (memory) {
              try {
                const { jsonl } = await readReply(await kernelRequest("snapshot", { handle: op.handle }), snapshotResult);
                finishCodacliTurn(history, undefined, new TextEncoder().encode(jsonl));
              } catch (cause) {
                unavailableMemory.add(history);
                invalidateCodacliMemory(history);
                throw memoryFailure(cause);
              }
            } else {
              const { sha256 } = await readReply(await kernelRequest("snapshot", { handle: op.handle }), digestResult);
              await assertLease(cwd, access.clientId);
              finishCodacliTurn(history, undefined, undefined, sha256);
            }
          }
        } finally {
          try {
            if (op.runId) await queue.clear(true);
            await kernelCommand("close", { handle: op.handle });
          }
          catch (cause) { if (unavailableMemory.has(history)) throw memoryFailure(cause); throw cause; }
        }
      } catch (cause) {
        if (cause instanceof Error) {
          const message = kernelErrorMessage(cause.message, cause.message);
          if (message !== cause.message) throw Object.assign(new Error(message, { cause }), { code: cause.message });
        }
        throw cause;
      } finally { options.signal?.removeEventListener("abort", onAbort); active = undefined; finished.resolve(); }
    })();
  }
  async function route(signal: AbortSignal) {
    if (!binding.resolveKernelRoute) throw new Error("当前模型没有受信的内核路由");
    const grant = await binding.resolveKernelRoute(signal);
    if (grant.target.kind !== "online" && (!access.localOwner || grant.target.deviceAccess !== "localOwner")) {
      throw Object.assign(new Error("仅电脑本机主人可以使用自定义供应商模型"), { status: 403 });
    }
    return grant;
  }

  function prompt(text: string, input?: { expandPromptTemplates?: boolean }) {
    const runId = crypto.randomUUID();
    return operate(runId, async signal => {
      const content = await expandSkill(text, options, input?.expandPromptTemplates !== false, signal);
      const grant = await route(signal);
      signal.throwIfAborted();
      await ensureCodacliHistory(history, cwd);
      const command = parseKernelInput(kernelCommands.runOptions, { runId, model, systemPrompt: context.prepare(), content: [{ type: "text", text: content }],
        thinkingLevel: binding.requestedThinkingLevel, contextWindow: binding.model.contextWindow, maxOutputTokens: binding.model.maxOutputTokens });
      return async (handle, signal) => {
        const initialTools = activeTools;
        const descriptors = toolDescriptors(tools, initialTools);
        events = hostEvents({ ...binding.model, protocol: grant.protocol }, send);
        const io = new AbortController();
        let activity = false;
        let stoppedAtTurn = false;
        let terminal = false;
        let started = false;
        const endActivity = () => { if (activity) { activity = false; options.requestActivity?.end(); } };
        const callbacks = toolCallbacks({ handle, sessionId, runId, signal: AbortSignal.any([signal, io.signal]),
          context: { cwd, mode: "rpc", hasUI: false, model: { id: binding.model.modelId, input: ["text", "image"] }, sessionManager: { getSessionId: () => sessionId } },
          activeTool: name => activeTools.has(name) ? tools.get(name) : undefined,
          fail: error => io.abort(error),
          beforeModel: async (signal, terminate) => {
            events.beginModel();
            endActivity();
            if (options.requestActivity) { await options.requestActivity.begin(signal); activity = true; }
            signal.throwIfAborted();
            if (terminate || options.stopAfterTurn?.()) { stoppedAtTurn = true; return false; }
            if (!isDeepStrictEqual(grant, await route(signal))) throw new Error("本轮模型授权发生变化，请重新发送");
            if (!memory) refreshCodacliHistory(history);
            else {
              const { jsonl } = await readReply(await kernelRequest("snapshot", { handle }, signal), snapshotResult);
              refreshCodacliHistory(history, undefined, new TextEncoder().encode(jsonl));
            }
            context.check(true);
            const overrides = await context.toolResultOverrides(history, toolDescriptors(tools, activeTools), grant, signal);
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
        if (events.error) throw events.error;
      };
    });
  }

  async function compact() {
    if (options.compaction === false) throw new Error("此会话未启用压缩");
    send({ type: "compaction_start" });
    let entryId: string | undefined;
    try {
      await operate(null, async signal => {
        const grant = await route(signal);
        // 压缩按所选分支的原文生成摘要；正常对话的裁剪和进度提示只作用于模型续轮。
        context.check(false);
        const instructions = `${compactionSystemPrompt}\n\n${checkpointFormat}`;
        return async handle => {
          if (grant.target.kind === "magpie" && !isDeepStrictEqual(grant, await route(signal))) {
            throw new Error("本轮模型授权发生变化，请重新发送");
          }
          const tokensBefore = compactTokensBefore(history, () => ({
            content: options.resources.systemPrompt(),
            toolChars: activeTools.size ? JSON.stringify(toolDescriptors(tools, activeTools)).length : 0,
          }));
          const result = await readReply(await kernelRequest("compact", { handle, model, instructions, tokensBefore, route: grant }), kernelCommands.compactionResult);
          entryId = result.entryId;
        };
      });
      const entry = entryId ? history.getEntry(entryId) : undefined;
      if (entry?.type !== "compaction" || !entry.summary.trim()) throw channelError("内核未保存有效的压缩摘要");
      send({ type: "compaction_end", reason: "manual", result: { summary: entry.summary } });
      return { entryId };
    } catch (cause) {
      send({ type: "compaction_end", reason: "manual", errorMessage: cause instanceof Error ? cause.message : "压缩失败" });
      throw Object.assign(cause instanceof Error ? cause : new Error("内核压缩失败"), { stopHostRun: true });
    }
  }
  return {
    contextWindow: binding.model.contextWindow, get lastAssistant() { return events.last; }, get streamingMessage() { return events.streaming; },
    subscribe(listener) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    prompt, compact, abort,
    abortCompaction() { if (active?.runId === null) void abort().catch(error => console.error("内核压缩取消失败", error)); },
    dispose() { disposed = true; listeners.clear(); if (active) void abort().catch(error => console.error("内核会话关闭失败", error)); },
    async steer(text) {
      if (disposed) throw new Error("内核会话已关闭");
      await queue.enqueue({ text: await expandSkill(text, options, true, options.signal ?? new AbortController().signal) });
    },
    async sendCustomMessage(message) {
      if (disposed) throw new Error("内核会话已关闭");
      if (active?.runId) await queue.enqueue(message);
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
