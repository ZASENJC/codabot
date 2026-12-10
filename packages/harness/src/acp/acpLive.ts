import type { AcpLiveBlock, AcpMessage, AcpMessagePart, AcpSessionDetail } from "@coda/contracts/harnessAcp";

// `dsh` 实时预览（后端对账见 `crates/codaHarness/src/acp/live.rs`）：还没定稿的块带 `live` 标记、总排在最后一条助手
// 消息末尾；定稿一致时去掉标记原地转正，作废时整体移除。正式内容一律插在这段尾巴之前，所以尾巴始终在最后。

type LiveDelta = Omit<AcpLiveBlock, "text"> & { attempt: string; delta: string };

/** 最后一条助手消息；最后一条不是助手消息时新建一条。 */
export function assistantTail(session: AcpSessionDetail): AcpMessage & { parts: AcpMessagePart[] } {
  let msg = session.messages[session.messages.length - 1];
  if (!msg || msg.role !== "assistant") {
    msg = { id: crypto.randomUUID(), role: "assistant", text: "", parts: [], createdAt: Date.now() };
    session.messages.push(msg);
  }
  if (!msg.parts) msg.parts = [];
  return msg as AcpMessage & { parts: AcpMessagePart[] };
}

/** 末尾那段实时块的起点（没有实时块时为长度）：正式内容插在这里。 */
export function liveRunStart(parts: readonly AcpMessagePart[]): number {
  let at = parts.length;
  while (at > 0 && parts[at - 1]?.live) at -= 1;
  return at;
}

// 思考接上了别的内容：记下结束时间，界面据此显示思考用时。
export function endThinkingBefore(parts: readonly AcpMessagePart[], at: number) {
  const part = parts[at - 1];
  if (part?.type === "thinking" && part.startedAt && !part.endedAt) part.endedAt = Date.now();
}

// 工具参数是逐段到达的 JSON：完整时直接解析；还不完整时只取已经写完的短字符串字段（路径、命令等），够界面显示这一行在做什么。
function partialToolArgs(raw: string): Record<string, unknown> {
  const text = raw.trim();
  if (!text) return {};
  if (text.endsWith("}") && text.length <= 256 * 1024) {
    try {
      const value: unknown = JSON.parse(text);
      if (value && typeof value === "object" && !Array.isArray(value)) return value as Record<string, unknown>;
    } catch {
      // 还没写完
    }
  }
  const args: Record<string, unknown> = {};
  for (const match of text.slice(0, 4096).matchAll(/"([A-Za-z_]\w*)"\s*:\s*("(?:[^"\\]|\\.)*")/g)) {
    try {
      args[match[1]!] = JSON.parse(match[2]!);
    } catch {
      // 转义不完整
    }
  }
  return args;
}

// 工具块已到的参数原文（不放进响应式状态，免得每段增量都触发重绘），键为 `<会话>\0<实时标记>`。
const toolArgsText = new Map<string, string>();

function findLive(session: AcpSessionDetail, key: string): { msg: AcpMessage; index: number } | null {
  for (let m = session.messages.length - 1; m >= 0 && m >= session.messages.length - 3; m -= 1) {
    const msg = session.messages[m]!;
    const index = msg.parts?.findIndex(part => part.live === key) ?? -1;
    if (index >= 0) return { msg, index };
  }
  return null;
}

/** 一段实时增量：拼到同一块上，块还没有时接在末尾新建。 */
export function applyLiveDelta(session: AcpSessionDetail, event: LiveDelta) {
  const key = `${event.attempt}:${event.block}`;
  const found = findLive(session, key);
  let part = found?.msg.parts?.[found.index];
  if (!part) {
    const msg = assistantTail(session);
    endThinkingBefore(msg.parts, msg.parts.length);
    if (event.kind === "tool") {
      part = {
        type: "tool",
        live: key,
        tool: { toolCallId: event.toolCallId || key, name: event.toolName ?? "", title: event.toolName ?? "", kind: "other", status: "in_progress", args: {} },
      };
    } else if (event.kind === "thinking") {
      part = { type: "thinking", text: "", startedAt: Date.now(), live: key };
    } else {
      part = { type: "text", text: "", live: key };
    }
    msg.parts.push(part);
  }
  if (part.type === "tool") {
    const argsKey = `${session.sessionId}\0${key}`;
    const raw = (toolArgsText.get(argsKey) ?? "") + event.delta;
    toolArgsText.set(argsKey, raw);
    if (event.toolName && !part.tool.name) part.tool = { ...part.tool, name: event.toolName, title: event.toolName };
    if (event.delta) part.tool = { ...part.tool, args: partialToolArgs(raw) };
  } else if (part.type === "text" || part.type === "thinking") {
    part.text += event.delta;
  }
}

/** 实时块与定稿一致：去掉标记，原地转正。 */
export function commitLive(session: AcpSessionDetail, attempt: string, block: number) {
  const key = `${attempt}:${block}`;
  const found = findLive(session, key);
  if (!found) return;
  const part = found.msg.parts![found.index]!;
  delete part.live;
  if (part.type === "text") found.msg.text += part.text;
  toolArgsText.delete(`${session.sessionId}\0${key}`);
}

/** 这次生成剩下的实时块作废：整体移除；因此变空的末尾助手消息一并移除。 */
export function dropLive(session: AcpSessionDetail, attempt: string) {
  const prefix = `${attempt}:`;
  for (let m = session.messages.length - 1; m >= 0 && m >= session.messages.length - 3; m -= 1) {
    const msg = session.messages[m]!;
    if (!msg.parts?.some(part => part.live?.startsWith(prefix))) continue;
    msg.parts = msg.parts.filter(part => !part.live?.startsWith(prefix));
    if (m === session.messages.length - 1 && msg.role === "assistant" && !msg.parts.length && !msg.text) session.messages.pop();
  }
  for (const key of toolArgsText.keys()) {
    if (key.startsWith(`${session.sessionId}\0${prefix}`)) toolArgsText.delete(key);
  }
}

/** 会话快照里还没定稿的块（载入时生成在途）：接到最后一条助手消息之后。 */
export function attachLiveTail(session: AcpSessionDetail) {
  const tail = session.live;
  if (!tail) return;
  for (const block of tail.blocks) {
    applyLiveDelta(session, { ...block, attempt: tail.attempt, delta: block.text });
  }
}

/** 会话被移出本页：清掉它的工具参数缓存。 */
export function forgetLive(sessionId: string) {
  for (const key of toolArgsText.keys()) {
    if (key.startsWith(`${sessionId}\0`)) toolArgsText.delete(key);
  }
}
