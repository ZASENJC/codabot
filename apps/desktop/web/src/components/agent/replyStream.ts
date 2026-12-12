import { reactive, type Ref } from "vue";
import { throttle } from "lodash-es";
import type { AgentEvent } from "@coda/contracts/agent/types";
import type { AgentMessage, AgentMessagePart } from "./types";

// 响应流在 done 之前断开（含网络中断时读取抛出的 TypeError），而不是服务端报错或主动停止。
export function isStreamDetached(error: unknown) {
  return error instanceof TypeError || (error as { detached?: boolean } | null)?.detached === true;
}

export async function* readAgentEvents<T extends { type: string; message?: string } = AgentEvent>(response: Response, signal: AbortSignal) {
  if (!response.ok) {
    const error = await response.json().catch(() => null);
    const code = typeof error?.data?.code === "string"
      ? error.data.code
      : typeof error?.code === "string"
        ? error.code
        : undefined;
    throw Object.assign(
      new Error(error?.message || `请求失败（${response.status}）`),
      {
        detached: [502, 503, 504].includes(response.status),
        ...(code ? { code } : {}),
      },
    );
  }
  if (!response.body) throw new Error("未收到响应流");
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = "";
  try {
    while (true) {
      const { value, done } = await reader.read();
      signal.throwIfAborted();
      pending += value ?? "";
      const lines = pending.split("\n");
      pending = lines.pop() ?? "";
      if (done && pending.trim()) {
        try { JSON.parse(pending); }
        catch { throw Object.assign(new Error("连接在事件传输中断开"), { detached: true }); }
        lines.push(pending);
      }
      for (const line of lines) {
        if (!line.trim()) continue;
        const event = JSON.parse(line) as T | Extract<AgentEvent, { type: "done" }>;
        if (event.type === "done") { yield event; return; }
        if (event.type === "error") {
          // 错误码（如追加时回复已结束 ENDED）与免扣费标记随错误带给调用方。
          const { code, noCharge } = event as { code?: unknown; noCharge?: unknown };
          const base = event.message ?? "";
          const text = noCharge === true && base && !base.includes("未扣费")
            ? `${base}（本次未扣费，可重试）`
            : base;
          throw Object.assign(
            new Error(text),
            typeof code === "string" ? { code } : {},
            noCharge === true ? { noCharge: true } : {},
          );
        }
        yield event;
        signal.throwIfAborted();
      }
      // detached：流在 done 之前结束。Coda 的回复仍在服务端运行，调用方据此改为读取会话续上。
      if (done) throw Object.assign(new Error("连接已中断，请重试"), { detached: true });
    }
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

export type ReplyStreamOptions = {
  /** 思考开始流式输出时是否自动展开（Harness 保持默认折叠，避免刷屏）。 */
  autoExpandThinking?: boolean;
};

export function createReplyStream(reply: AgentMessage, options?: ReplyStreamOptions) {
  const autoExpandThinking = options?.autoExpandThinking ?? true;
  const parts = reply.parts!;
  let thinkingPart: Extract<AgentMessagePart, { type: "thinking" }> | undefined;
  let thinkingStartedAt = 0;
  let thinkingDuration = 0;
  const pendingContent = new Map<Exclude<AgentMessagePart, { type: "tool" }>, string>();
  // ACT: 合并 50 ms 内的文本增量，避免 Markdown 每个 token 都重新解析全文；结束时立即补齐。
  const flushContent = throttle(() => {
    for (const [part, content] of pendingContent) part.content = content;
    pendingContent.clear();
    if (thinkingPart) thinkingPart.duration = thinkingDuration + (performance.now() - thinkingStartedAt) / 1000;
  }, 50);

  function finishThinking() {
    if (!thinkingPart) return;
    flushContent.flush();
    thinkingPart.duration = thinkingDuration + (performance.now() - thinkingStartedAt) / 1000;
    if (autoExpandThinking) thinkingPart.collapsed = true;
    thinkingPart = undefined;
  }

  function receive(event: Extract<AgentEvent, { type: "text" | "thinking" | "tool" | "question" }>) {
    if (event.type === "question") {
      const part = parts.find(part => part.type === "tool" && part.tool.id === event.toolCallId);
      if (part?.type !== "tool") throw new Error("提问缺少对应的工具调用");
      const { type, toolCallId, ...question } = event;
      part.tool.question = question;
      return;
    }
    if (event.type === "tool") {
      const part = parts.find((part): part is Extract<AgentMessagePart, { type: "tool" }> => part.type === "tool" && part.id === event.blockId);
      const nowEpoch = Date.now();
      const incomingStart = typeof event.tool.startedAt === "number" && event.tool.startedAt > 0 ? event.tool.startedAt : undefined;
      const incomingDur = typeof event.tool.durationMs === "number" && event.tool.durationMs >= 0 ? event.tool.durationMs : undefined;
      if (part) {
        if (part.startedAt === undefined && (incomingStart !== undefined || event.tool.status === "running")) {
          part.startedAt = incomingStart ?? nowEpoch;
        }
        Object.assign(part.tool, event.tool);
        if (incomingDur !== undefined) {
          part.durationMs = incomingDur;
        } else if (part.startedAt !== undefined && part.durationMs === undefined && event.tool.status !== "running") {
          part.durationMs = Math.max(0, Math.round(nowEpoch - part.startedAt));
        }
      } else {
        finishThinking();
        const startedAt = incomingStart ?? (event.tool.status === "running" ? nowEpoch : undefined);
        parts.push({
          id: event.blockId,
          type: "tool",
          tool: event.tool,
          ...(startedAt !== undefined ? { startedAt } : {}),
          ...(incomingDur !== undefined ? { durationMs: incomingDur } : {}),
        });
      }
      return;
    }
    const existing = parts.find((part): part is Exclude<AgentMessagePart, { type: "tool" }> => part.type !== "tool" && part.id === event.blockId);
    const part = existing ?? reactive<Exclude<AgentMessagePart, { type: "tool" }>>({ id: event.blockId, type: event.type, content: "" });
    if (!existing) parts.push(part);
    if (part.type === "thinking") {
      if (typeof event.startedAt === "number" && event.startedAt > 0 && part.startedAt === undefined) {
        part.startedAt = event.startedAt;
      }
      if (typeof event.durationMs === "number" && event.durationMs >= 0) {
        part.durationMs = event.durationMs;
        part.duration = event.durationMs / 1000;
      }
    }
    if (part.type === "thinking" && !autoExpandThinking && part.collapsed === undefined) {
      part.collapsed = true;
    }
    if (part.type === "thinking" && !event.done && thinkingPart !== part) {
      finishThinking();
      thinkingPart = part;
      thinkingStartedAt = performance.now();
      thinkingDuration = part.duration ?? 0;
      if (part.startedAt === undefined) part.startedAt = Date.now();
      if (autoExpandThinking) part.collapsed = false;
    }
    if (part.type === "text") finishThinking();
    pendingContent.set(part, event.content ?? (pendingContent.get(part) ?? part.content) + (event.delta ?? ""));
    flushContent();
    if (event.done) {
      flushContent.flush();
      if (part.type === "thinking") {
        if (typeof event.durationMs === "number" && event.durationMs >= 0) {
          part.durationMs = event.durationMs;
          part.duration = event.durationMs / 1000;
          if (thinkingPart === part) {
            if (autoExpandThinking) part.collapsed = true;
            thinkingPart = undefined;
          }
        } else if (thinkingPart === part) {
          finishThinking();
        }
      }
    }
  }

  function finish() {
    flushContent.flush();
    flushContent.cancel();
    finishThinking();
    reply.content = parts.filter(part => part.type === "text").map(part => part.content).join("\n\n");
    reply.streaming = false;
    const finishedAt = Date.now();
    for (const part of parts) {
      if (part.type === "tool" && part.tool.status === "running") {
        part.tool.status = "interrupted";
        if (part.startedAt !== undefined && part.durationMs === undefined) {
          part.durationMs = Math.max(0, Math.round(finishedAt - part.startedAt));
        }
      }
    }
  }

  // 连接断开、回复仍在服务端运行：补齐已收到的文字，不收尾（不标记中断），之后由读取会话换上服务端内容。
  function release() {
    flushContent.flush();
    flushContent.cancel();
  }

  return { receive, finish, release };
}

// 父会话请求和转发的子会话事件共用消息归并，切换界面不改变正在接收的回复。
export function createConversationStream(messages: Ref<AgentMessage[]>, options?: ReplyStreamOptions) {
  let reply: AgentMessage | undefined;
  let stream: ReturnType<typeof createReplyStream> | undefined;

  function finish() {
    stream?.finish();
    stream = undefined;
    reply = undefined;
  }

  function begin(message: AgentMessage) {
    finish();
    reply = message;
    stream = createReplyStream(message, options);
  }

  function detach() {
    stream?.release();
    stream = undefined;
    reply = undefined;
  }

  function ensureReply(userId?: string) {
    if (reply && userId && reply.replyTo && reply.replyTo !== userId) {
      const empty = !reply.parts?.length && !reply.content && !reply.error && !reply.cancelled;
      const previous = reply;
      finish();
      if (empty) messages.value = messages.value.filter(item => item !== previous);
    }
    if (!reply) {
      const user = messages.value.findLast(message => message.role === "user");
      const last = messages.value.findLast(message => message.role === "assistant" && message.streaming);
      const message = last ?? reactive<AgentMessage>({ id: crypto.randomUUID(), role: "assistant", content: "", parts: [], streaming: true, replyTo: userId ?? user?.entryId, at: new Date().toISOString() });
      if (!last) {
        // 回复中连续追加了几条时，新回复放在所回复的消息之后、下一条排队消息之前。
        const index = userId ? messages.value.findIndex(item => item.entryId === userId) : -1;
        const next = index < 0 ? -1 : messages.value.findIndex((item, position) => position > index && item.role === "user");
        if (next < 0) messages.value.push(message);
        else messages.value.splice(next, 0, message);
      }
      begin(message);
    }
    if (userId) reply!.replyTo = userId;
    return stream!;
  }

  function receive(event: AgentEvent) {
    if (event.type === "userMessage") {
      // 自动续跑轮的 userMessage 附带 goalRound，绝不匹配未确认的乐观主人气泡，仅按 entryId 去重。
      const existing = event.goalRound
        ? messages.value.find(message => message.entryId === event.id)
        : (messages.value.find(message => message.entryId === event.id)
          // 协作中的单独传话不经主持，服务端不会为它回 userMessage；标着失败的消息没交给服务端。按正文匹配时都跳过。
          ?? messages.value.find(message => message.role === "user" && !message.entryId && !message.directTo && !message.error && !message.goalRound && message.content === event.content));
      if (existing) {
        existing.entryId = event.id;
        existing.error = undefined;
        existing.mentions = event.mentions;
        if (event.goalRound) existing.goalRound = event.goalRound;
      } else {
        messages.value.push({
          id: event.id,
          entryId: event.id,
          role: "user",
          content: event.content ?? "",
          attachments: event.attachments,
          mentions: event.mentions,
          ...(event.goalRound ? { goalRound: event.goalRound } : {}),
          at: new Date().toISOString(),
        });
      }
      ensureReply(event.id);
    } else if (event.type === "statusReply") {
      if (messages.value.some(item => item.id === event.id)) return;
      const statusMessage: AgentMessage = {
        id: event.id,
        entryId: event.id,
        role: "assistant",
        statusReply: true,
        content: event.content,
        parts: [{ id: `${event.id}:0`, type: "text", content: event.content }],
        streaming: false,
        ...(event.speaker && event.speakerFile
          ? { memberSpeaker: { name: event.speaker, file: event.speakerFile } }
          : {}),
        at: event.at,
      };
      const replyIdx = reply ? messages.value.indexOf(reply) : -1;
      if (replyIdx >= 0) messages.value.splice(replyIdx, 0, statusMessage);
      else messages.value.push(statusMessage);
      if (reply?.parts) {
        const lastToolIdx = reply.parts.findLastIndex(part => part.type === "tool");
        if (lastToolIdx >= 0) {
          for (let idx = 0; idx < lastToolIdx; idx += 1) {
            const candidate = reply.parts[idx];
            if (candidate?.type === "text" && candidate.content.includes(event.content)) {
              candidate.content = "";
            }
          }
        }
      }
    } else if (["text", "thinking", "tool", "question"].includes(event.type)) {
      ensureReply().receive(event as Extract<AgentEvent, { type: "text" | "thinking" | "tool" | "question" }>);
    } else if (event.type === "error") {
      ensureReply();
      reply!.error = event.noCharge === true && !event.message.includes("未扣费")
        ? `${event.message}（本次未扣费，可重试）`
        : event.message;
      finish();
    } else if (event.type === "done") {
      if (reply && event.cancelled) reply.cancelled = true;
      finish();
    }
  }

  return { begin, receive, finish, detach };
}
