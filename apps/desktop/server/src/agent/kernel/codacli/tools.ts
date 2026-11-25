import { isDeepStrictEqual } from "node:util";
import { randomUUID } from "node:crypto";
import { readAgentImage, saveAgentImage } from "@/agent/runtime/imageAttachments";
import { kernelCommands, parseKernelInput } from "@coda/contracts/kernelEvent";
import type { HostToolDefinition, HostToolExecutionContext, HostToolResult } from "@coda/agent-kernel";
import type { QuestionContext } from "@coda/tools-scaffold/runtime";
import { hasProductReview, authorizeProductTool, reviewTools } from "@/utils/bot/review";
import { redactSecrets } from "@/utils/mcp/redaction";
import type { ToolResultOverride } from "./context";
import { InvalidHostToolResult, prepareHostToolResult, packHostToolResult } from "./toolResult";
import { channelError, kernelCommand, kernelErrorMessage, type Callback } from "./control";

function executionError(cause: unknown): HostToolResult {
  const message = cause instanceof Error ? cause.message : String(cause);
  const text = String(redactSecrets(kernelErrorMessage(message, message)))
    .replace(/\b(?:authorization|proxy-authorization|cookie|set-cookie)\s*:\s*[^\r\n]+/gi, "[REDACTED]")
    .replace(/\b(Bearer|Basic)\s+[^\s,;]+/gi, "$1 [REDACTED]")
    .replace(/(\b(?:api[_-]?key|x-api-key|access[_-]?token|refresh[_-]?token|token|password|(?:client[_-]?)?secret)\b["']?\s*[:=]\s*)(?:"[^"\n]*"|'[^'\n]*'|[^\s,;&}]+)/gi, "$1[REDACTED]")
    .replace(/\b(?:sk-[A-Za-z0-9_-]{8,}|ghp_[A-Za-z0-9]{10,}|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+)\b/g, "[REDACTED]");
  return { content: [{ type: "text", text }], details: {}, isError: true };
}

export function productTools(tools: HostToolDefinition[], cwd: string, question?: QuestionContext) {
  const registered = new Map<string, HostToolDefinition>();
  const unreviewed = tools.filter(tool => !hasProductReview(tool));
  for (const tool of [...tools.filter(hasProductReview), ...reviewTools(unreviewed, question, undefined, () => cwd)]) {
    if (registered.has(tool.name)) throw new Error(`工具名称重复：${tool.name}`);
    registered.set(tool.name, tool);
  }
  return registered;
}

export function toolDescriptors(tools: Map<string, HostToolDefinition>, names: ReadonlySet<string>) {
  return [...names].map(name => {
    const tool = tools.get(name);
    if (!tool) throw new Error(`工具未注册：${name}`);
    // 部分旧插件使用 TypeBox（带 symbol 元数据）；声明按实际 JSON 表示传输。
    const parameters: unknown = JSON.parse(JSON.stringify(tool.parameters));
    return parseKernelInput(kernelCommands.toolDescriptor, { name, description: tool.description, parameters });
  });
}

export function toolCallbacks(input: {
  sessionId: string; runId: string; handle: string; signal: AbortSignal; context: HostToolExecutionContext;
  beforeModel(signal: AbortSignal, terminate: boolean): Promise<ToolResultOverride[] | false>;
  activeTool(name: string): HostToolDefinition | undefined; fail(cause: unknown): void;
}) {
  type Permit = { call: Extract<Callback, { call: unknown }>["call"]; tool: HostToolDefinition; invoke: Awaited<ReturnType<typeof authorizeProductTool>> };
  const requests = new Set<string>();
  const reviewed = new Set<string>();
  const approved = new Map<string, Permit>();
  const pending = new Map<string, { controller: AbortController; task: Promise<void> }>();
  let failure: Error | undefined;
  let batchTermination: boolean[] = [];

  async function respond(frame: Callback, signal: AbortSignal) {
    const { requestId, sessionId, runId } = frame;
    const reply = (fields: object) => kernelCommand("reply", { handle: input.handle, requestId, runId, sessionId, ...fields });
    if (frame.callback === "beforeModel") {
      let overrides: ToolResultOverride[] | false = false;
      try {
        signal.throwIfAborted();
        const terminate = batchTermination.length > 0 && batchTermination.every(Boolean);
        batchTermination = [];
        overrides = await input.beforeModel(signal, terminate);
        signal.throwIfAborted();
      }
      catch (cause) { failure = cause instanceof Error ? cause : new Error("模型请求未获授权"); }
      await reply(overrides === false || signal.aborted ? { approved: false }
        : { approved: true, ...(overrides.length ? { overrides } : {}) });
      return;
    }
    const { call } = frame;
    const tool = input.activeTool(call.name);
    if (frame.callback === "review") {
      if (reviewed.has(call.id)) throw channelError("内核重复请求同一工具授权");
      reviewed.add(call.id);
      let permit: Permit | undefined;
      try {
        signal.throwIfAborted();
        if (!tool) throw new Error("工具未在本轮启用");
        const invoke = await authorizeProductTool(tool, call.id, call.args, signal, { ...input.context, signal }, prepareHostToolResult);
        signal.throwIfAborted();
        if (tool !== input.activeTool(call.name)) throw new Error("工具权限已变更");
        permit = { call, tool, invoke };
      } catch (cause) { failure = cause instanceof Error ? cause : new Error("工具未获授权"); }
      if (permit) approved.set(call.id, permit);
      await reply({ approved: Boolean(permit) });
      return;
    }
    const permit = approved.get(call.id);
    approved.delete(call.id);
    let updates = Promise.resolve();
    const invalidProgress = new AbortController();
    const toolSignal = AbortSignal.any([signal, invalidProgress.signal]);
    let acceptingUpdates = true;
    let final: object;
    try {
      toolSignal.throwIfAborted();
      if (!permit || !tool || permit.tool !== tool || !isDeepStrictEqual(call, permit.call)) throw new Error("工具调用与授权不一致");
      const invoke = () => permit.invoke(toolSignal, partial => {
        if (!acceptingUpdates || toolSignal.aborted) return;
        // 插件可在子进程 onData 等独立回调内发送进度，异常必须在此捕获。
        try {
          const result = packHostToolResult(partial);
          updates = updates.then(async () => { if (!toolSignal.aborted) await reply({ partial: result }); });
          void updates.catch(input.fail);
        } catch (cause) {
          invalidProgress.abort(new Error("工具返回了无效的进度数据，本次调用已停止", { cause }));
        }
      });
      let value: HostToolResult;
      try { value = await invoke(); }
      catch (cause) {
        toolSignal.throwIfAborted();
        if (cause instanceof InvalidHostToolResult || cause instanceof Error && (cause.name === "AbortError"
          || "code" in cause && cause.code === "KERNEL_CONTROL_UNAVAILABLE")) throw cause;
        value = executionError(cause);
      }
      toolSignal.throwIfAborted();
      if (value.content.some(part => part.type === "image")) {
        const content: HostToolResult["content"] = [];
        const observation = randomUUID();
        for (const [index, part] of value.content.entries()) {
          if (part.type === "text") { content.push(part); continue; }
          const saved = await saveAgentImage(input.context.cwd, part, `tool:${observation}:${index}`, toolSignal);
          content.push({ type: "text", text: saved.text }, await readAgentImage(input.context.cwd, saved.codaImage, toolSignal));
        }
        value = { ...value, content };
      }
      final = { result: packHostToolResult(value) };
      batchTermination.push(value.terminate === true);
    } catch (cause) {
      failure = invalidProgress.signal.aborted ? invalidProgress.signal.reason : cause instanceof Error ? cause : new Error("工具执行失败");
      final = { error: true };
    } finally { acceptingUpdates = false; }
    await updates;
    await reply(final);
  }

  return {
    get failure() { return failure; },
    start(frame: Callback) {
      if (frame.sessionId !== input.sessionId || frame.runId !== input.runId || requests.has(frame.requestId)) throw channelError("工具回调标识不匹配");
      requests.add(frame.requestId);
      const controller = new AbortController();
      const signal = AbortSignal.any([input.signal, controller.signal]);
      const task = respond(frame, signal).catch(input.fail).finally(() => pending.delete(frame.requestId));
      pending.set(frame.requestId, { task, controller });
    },
    cancel(id: string) {
      if (!requests.has(id)) throw channelError("内核取消了未知工具回调");
      pending.get(id)?.controller.abort();
    },
    async settle() { await Promise.all([...pending.values()].map(item => item.task)); },
  };
}
