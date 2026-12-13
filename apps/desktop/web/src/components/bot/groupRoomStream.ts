import { clientApi } from "@coda/contracts/clientApi";
import { reactive, ref } from "vue";
import type { AgentQuestion, AgentToolCall } from "@coda/contracts/agent/types";
import type { AgentMessage, GroupMessageReplyTo } from "@/components/agent/types";
import { clientId } from "@/lib/projectLease";
import { isRemoteConnection } from "@/lib/platform";
import { notifyAttention } from "@/lib/notifications";
import { botRequest, confirmMessageRemoval, markGroupDoneNotified, setLiveBotActivity, trackLiveGroupRoom } from "./botState";

export type GroupMemberPhase =
  | "idle"
  | "queued"
  | "thinking"
  | "streaming"
  | "runningTool"
  | "waitingAskUser"
  | "waitingPermission";

export type GroupMemberRuntime = {
  memberFile: string;
  name: string;
  storeId: string;
  phase: GroupMemberPhase;
  queueLen: number;
  runId?: string;
  segmentId?: string;
  replyTo?: GroupMessageReplyTo;
  streamText: string;
  stepDraftText: string;
  tools: AgentToolCall[];
  modelFallback?: { configuredModelId: string; effectiveModelId: string; reason: string };
};

export type GroupPendingCard = {
  callId: string;
  toolCallId: string;
  memberFile: string;
  memberName: string;
  runId: string;
  replyTo?: GroupMessageReplyTo;
  origin: "local" | "relay" | "paired";
  question: AgentQuestion;
  receivedAt: number;
  deadlineMs?: number;
  timeoutSeconds?: number;
  settledReason?: string;
  interruptedBy?: string;
};

export type GroupCascadeNotice = {
  rootId: string;
  reason: "depthLimit" | "totalReplyLimit";
  limit: number;
  droppedMembers: string[];
};

export type GroupRoomRosterItem = {
  file: string;
  name: string;
  storeId: string;
};

const reconnectBaseMs = 1500;
const reconnectMaxMs = 30_000;

async function responseMessage(response: Response, fallback: string): Promise<string> {
  try {
    const body = await response.json() as { message?: unknown };
    return typeof body.message === "string" && body.message.trim() ? body.message : fallback;
  } catch {
    return fallback;
  }
}

function currentClientOrigin(): "local" | "relay" {
  return isRemoteConnection ? "relay" : "local";
}

function isSameOriginCard(cardOrigin: string | undefined): boolean {
  if (!cardOrigin) return true;
  return cardOrigin === currentClientOrigin();
}

function phaseActivityLabel(phase: GroupMemberPhase): string | undefined {
  switch (phase) {
    case "thinking": return "思考中…";
    case "streaming": return "回复中…";
    case "runningTool": return "执行工具中…";
    case "waitingAskUser": return "等你回答…";
    case "waitingPermission": return "等你授权…";
    case "queued": return "排队中…";
    default: return undefined;
  }
}

export function useGroupRoom(groupFile: () => string, directory: () => string) {
  const messages = ref<AgentMessage[]>([]);
  const members = ref<GroupMemberRuntime[]>([]);
  const roster = ref<GroupRoomRosterItem[]>([]);
  const pendingCards = ref<GroupPendingCard[]>([]);
  const cascadeNotice = ref<GroupCascadeNotice | null>(null);
  const allSkippedNotice = ref<string | null>(null);
  const connected = ref(false);
  const streamError = ref<string | null>(null);
  const latestSeq = ref(0);

  let streamController: AbortController | undefined;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  let reconnectDelayMs = reconnectBaseMs;
  let disposed = false;

  function sortMessages() {
    messages.value.sort((a, b) => {
      // 旧群历史（无 groupMessage.seq）按 0 排在新版 seq 消息之前；乐观消息带 latestSeq + 1_000_000 排末尾。
      const sa = a.groupMessage?.seq ?? 0;
      const sb = b.groupMessage?.seq ?? 0;
      if (sa !== sb) return sa - sb;
      return (a.at ?? "").localeCompare(b.at ?? "");
    });
  }

  function mergeLegacyMessages(legacy: readonly AgentMessage[]) {
    for (const item of legacy) {
      if (item.groupMessage?.seq !== undefined) continue;
      const exists = messages.value.some(m =>
        (item.entryId && m.entryId === item.entryId) || m.id === item.id,
      );
      if (!exists) {
        messages.value.push(reactive({ ...item, streaming: false }));
      }
    }
    sortMessages();
  }

  function upsertMessage(incoming: AgentMessage) {
    const seq = incoming.groupMessage?.seq;
    if (typeof seq === "number" && seq > latestSeq.value) latestSeq.value = seq;
    const reqId = incoming.groupMessage?.clientRequestId;
    const segId = incoming.groupMessage?.segmentId;

    // 1. 按 entryId / id 去重更新
    let idx = messages.value.findIndex(m =>
      (incoming.entryId && m.entryId === incoming.entryId) || m.id === incoming.id,
    );
    // 2. 按 clientRequestId 合并乐观主人消息
    if (idx < 0 && reqId) {
      idx = messages.value.findIndex(m => m.groupMessage?.clientRequestId === reqId);
    }
    // 3. 按 segmentId 原地转正流式气泡（§4.4.2）
    if (idx < 0 && segId) {
      idx = messages.value.findIndex(m => m.streaming && m.groupMessage?.segmentId === segId);
    }

    if (idx >= 0) {
      const existing = messages.value[idx]!;
      Object.assign(existing, incoming, { streaming: false });
    } else {
      messages.value.push(reactive({ ...incoming, streaming: false }));
    }
    sortMessages();
  }

  function findOrCreateMember(memberFile: string, name?: string): GroupMemberRuntime {
    let item = members.value.find(m => m.memberFile === memberFile);
    if (!item) {
      const r = roster.value.find(x => x.file === memberFile);
      item = reactive<GroupMemberRuntime>({
        memberFile,
        name: name || r?.name || memberFile,
        storeId: r?.storeId || "",
        phase: "idle",
        queueLen: 0,
        streamText: "",
        stepDraftText: "",
        tools: [],
      });
      members.value.push(item);
    }
    return item;
  }

  function syncDockActivity() {
    const activeMembers = new Map<string, string>();
    for (const m of members.value) {
      const label = phaseActivityLabel(m.phase);
      if (label) activeMembers.set(m.memberFile, label);
    }
    setLiveBotActivity(groupFile(), activeMembers.size ? { running: true, members: activeMembers } : null);
  }

  function clearDockActivity() {
    setLiveBotActivity(groupFile(), null);
  }

  function applyEvent(event: Record<string, unknown>) {
    const type = event.type;
    switch (type) {
      case "roomSync": {
        if (Array.isArray(event.roster)) {
          roster.value = event.roster as GroupRoomRosterItem[];
        }
        const syncedSeq = typeof event.latestSeq === "number" ? event.latestSeq : undefined;
        if (syncedSeq !== undefined && syncedSeq > latestSeq.value) {
          latestSeq.value = syncedSeq;
        }
        if (Array.isArray(event.messages)) {
          const snapshot = event.messages as AgentMessage[];
          // 每次连接都拿整份日志：本地已有 seq、却不在快照里的消息是断线期间被删掉的，一并移除。
          // 保留旧群历史（无 seq）、未确认的乐观消息，以及快照之后才写入的消息。
          const kept = new Set<string>();
          for (const msg of snapshot) {
            kept.add(msg.id);
            if (msg.entryId) kept.add(msg.entryId);
          }
          messages.value = messages.value.filter(m => {
            const seq = m.groupMessage?.seq;
            if (seq === undefined || m.id.startsWith("optimistic:")) return true;
            if (syncedSeq !== undefined && seq > syncedSeq) return true;
            return kept.has(m.id) || Boolean(m.entryId && kept.has(m.entryId));
          });
          for (const msg of snapshot) {
            upsertMessage(msg);
          }
        }
        if (Array.isArray(event.members)) {
          members.value = (event.members as Partial<GroupMemberRuntime>[]).map(raw => reactive<GroupMemberRuntime>({
            memberFile: String(raw.memberFile ?? ""),
            name: String(raw.name ?? ""),
            storeId: String(raw.storeId ?? ""),
            phase: (raw.phase as GroupMemberPhase) ?? "idle",
            queueLen: Number(raw.queueLen ?? 0),
            runId: typeof raw.runId === "string" ? raw.runId : undefined,
            segmentId: typeof raw.segmentId === "string" ? raw.segmentId : undefined,
            replyTo: raw.replyTo as GroupMessageReplyTo | undefined,
            streamText: String(raw.streamText ?? ""),
            stepDraftText: String(raw.stepDraftText ?? ""),
            tools: Array.isArray(raw.tools) ? (raw.tools as AgentToolCall[]) : [],
          }));
          syncDockActivity();
        }
        if (Array.isArray(event.pendingCards)) {
          // 重连同步时同一张卡（callId 相同）沿用原对象：提问卡已选的选项、表单与倒计时起点都不因整量同步被重置。
          const known = new Map(pendingCards.value.map(card => [card.callId, card]));
          pendingCards.value = (event.pendingCards as Record<string, unknown>[]).map(raw => known.get(String(raw.callId ?? "")) ?? ({
            callId: String(raw.callId ?? ""),
            toolCallId: String(raw.toolCallId ?? ""),
            memberFile: String(raw.memberFile ?? ""),
            memberName: String(raw.memberName ?? findOrCreateMember(String(raw.memberFile ?? "")).name),
            runId: String(raw.runId ?? ""),
            replyTo: raw.replyTo as GroupMessageReplyTo | undefined,
            origin: (raw.origin as "local" | "relay" | "paired") ?? "local",
            question: raw as unknown as AgentQuestion,
            receivedAt: Date.now(),
            deadlineMs: typeof raw.deadlineMs === "number" ? raw.deadlineMs : undefined,
            timeoutSeconds: raw.permission ? undefined : 180,
          } satisfies GroupPendingCard));
        }
        break;
      }
      case "roomMessage": {
        allSkippedNotice.value = null;
        const msg = event.message as AgentMessage | undefined;
        if (msg) {
          upsertMessage(msg);
          // 清除该成员对应 segmentId 的流式占位文本
          const speakerFile = msg.memberSpeaker?.file;
          if (speakerFile) {
            const m = members.value.find(x => x.memberFile === speakerFile);
            if (m && msg.groupMessage?.kind === "memberAck") {
              m.streamText = "";
            } else if (m && (msg.groupMessage?.kind === "memberReply" || msg.groupMessage?.kind === "memberError" || msg.groupMessage?.kind === "memberAborted")) {
              m.streamText = "";
              m.stepDraftText = "";
              m.tools = [];
            }
          }
        }
        break;
      }
      case "memberStreamStart": {
        allSkippedNotice.value = null;
        const memberFile = String(event.memberFile ?? "");
        const m = findOrCreateMember(memberFile, typeof event.memberName === "string" ? event.memberName : undefined);
        m.phase = "streaming";
        m.runId = typeof event.runId === "string" ? event.runId : m.runId;
        m.segmentId = typeof event.segmentId === "string" ? event.segmentId : m.segmentId;
        m.replyTo = event.replyTo as GroupMessageReplyTo | undefined;
        m.modelFallback = event.modelFallback as GroupMemberRuntime["modelFallback"];
        m.streamText = "";
        syncDockActivity();
        break;
      }
      case "memberStreamDelta": {
        const memberFile = String(event.memberFile ?? "");
        const m = findOrCreateMember(memberFile);
        const delta = String(event.delta ?? "");
        const phase = String(event.phase ?? "ack");
        if (typeof event.segmentId === "string") {
          // 跨步切换 segmentId 时清空上一步的中间草稿（#9c）。
          if (m.segmentId && m.segmentId !== event.segmentId) {
            m.stepDraftText = "";
          }
          m.segmentId = event.segmentId;
        }
        if (phase === "stepDraft") {
          m.stepDraftText += delta;
        } else {
          m.streamText += delta;
        }
        m.phase = "streaming";
        break;
      }
      case "memberTool": {
        const memberFile = String(event.memberFile ?? "");
        const m = findOrCreateMember(memberFile, typeof event.memberName === "string" ? event.memberName : undefined);
        m.phase = "runningTool";
        const tool = event.tool as AgentToolCall | undefined;
        if (tool?.id) {
          const existingIdx = m.tools.findIndex(t => t.id === tool.id);
          if (existingIdx >= 0) m.tools.splice(existingIdx, 1, { ...m.tools[existingIdx]!, ...tool });
          else m.tools.push(tool);
        }
        syncDockActivity();
        break;
      }
      case "memberStreamEnd": {
        const memberFile = String(event.memberFile ?? "");
        const m = members.value.find(x => x.memberFile === memberFile);
        if (m && (!event.runId || m.runId === event.runId)) {
          const wasBusy = m.phase === "streaming" || m.phase === "runningTool" || m.phase === "thinking";
          m.phase = m.queueLen > 0 ? "queued" : "idle";
          m.streamText = "";
          m.stepDraftText = "";
          m.tools = [];
          m.runId = undefined;
          m.segmentId = undefined;
          syncDockActivity();
          if (wasBusy && !members.value.some(x => x.phase === "streaming" || x.phase === "runningTool" || x.phase === "thinking")) {
            markGroupDoneNotified(groupFile());
            notifyAttention({
              kind: "done",
              title: `${m.name} 已完成回复`,
              dedupeKey: `groupDone:${groupFile()}:${String(event.runId ?? m.memberFile)}`,
            });
          }
        }
        break;
      }
      case "memberStates": {
        if (Array.isArray(event.members)) {
          const incoming = event.members as Partial<GroupMemberRuntime>[];
          for (const raw of incoming) {
            const file = String(raw.memberFile ?? "");
            if (!file) continue;
            const m = findOrCreateMember(file, typeof raw.name === "string" ? raw.name : undefined);
            m.phase = (raw.phase as GroupMemberPhase) ?? "idle";
            m.queueLen = Number(raw.queueLen ?? 0);
            if (typeof raw.runId === "string") m.runId = raw.runId;
            else if (m.phase === "idle" || m.phase === "queued") m.runId = undefined;
            if (raw.replyTo) m.replyTo = raw.replyTo as GroupMessageReplyTo;
          }
          syncDockActivity();
        }
        break;
      }
      case "question": {
        const callId = String(event.callId ?? "");
        if (!callId) break;
        const answered = event.answered === true;
        if (answered) {
          pendingCards.value = pendingCards.value.filter(c => c.callId !== callId);
          break;
        }
        const memberFile = String(event.memberFile ?? "");
        const card: GroupPendingCard = {
          callId,
          toolCallId: String(event.toolCallId ?? ""),
          memberFile,
          memberName: String(event.memberName ?? findOrCreateMember(memberFile).name),
          runId: String(event.runId ?? ""),
          replyTo: event.replyTo as GroupMessageReplyTo | undefined,
          origin: (event.origin as "local" | "relay" | "paired") ?? "local",
          question: event as unknown as AgentQuestion,
          receivedAt: Date.now(),
          deadlineMs: typeof event.deadlineMs === "number" ? event.deadlineMs : undefined,
          timeoutSeconds: event.permission ? undefined : 180,
        };
        const idx = pendingCards.value.findIndex(c => c.callId === callId);
        if (idx >= 0) pendingCards.value.splice(idx, 1, card);
        else {
          pendingCards.value.push(card);
          notifyAttention({
            kind: event.permission ? "approval" : "ask",
            title: event.permission ? `${card.memberName} 请求授权` : `${card.memberName} 向你提问`,
            body: card.question.question || card.question.title,
            dedupeKey: `q:${callId}`,
          });
        }
        break;
      }
      case "questionSettled": {
        const callId = String(event.callId ?? "");
        const reason = String(event.reason ?? "");
        const interruptedBy = typeof event.interruptedBy === "string" ? event.interruptedBy : undefined;
        const card = pendingCards.value.find(c => c.callId === callId);
        if (card) {
          card.settledReason = reason;
          card.interruptedBy = interruptedBy;
          card.question.answered = true;
          // 保留短暂提示后自动移除卡片
          const delay = reason === "interrupted" || reason === "timedOut" ? 3000 : 0;
          if (delay === 0) {
            pendingCards.value = pendingCards.value.filter(c => c.callId !== callId);
          } else {
            setTimeout(() => {
              pendingCards.value = pendingCards.value.filter(c => c.callId !== callId);
            }, delay);
          }
        }
        break;
      }
      case "groupCascadeInterrupted": {
        cascadeNotice.value = {
          rootId: String(event.rootId ?? ""),
          reason: (event.reason as "depthLimit" | "totalReplyLimit") ?? "depthLimit",
          limit: Number(event.limit ?? 4),
          droppedMembers: Array.isArray(event.droppedMembers) ? (event.droppedMembers as string[]) : [],
        };
        break;
      }
      case "allSkipped": {
        allSkippedNotice.value = "本次未 @ 成员，各位成员判断不在职责范围内，可输入 @成员 指定处理。";
        break;
      }
      case "roomMessagesDeleted": {
        const ids = new Set(Array.isArray(event.deletedIds) ? (event.deletedIds as string[]) : []);
        if (ids.size > 0) {
          messages.value = messages.value.filter(m => !ids.has(m.id) && !(m.entryId && ids.has(m.entryId)));
        }
        break;
      }
      case "roomRosterUpdated": {
        if (Array.isArray(event.members)) {
          roster.value = event.members as GroupRoomRosterItem[];
        }
        break;
      }
    }
  }

  async function connect() {
    if (disposed) return;
    streamController?.abort();
    const controller = new AbortController();
    streamController = controller;
    // ACT: 每次连接都按 sinceSeq=0 整量同步，才能对齐断线期间删掉的消息；长群的同步帧会随之变大，
    // 以后由服务端在 roomSync 里下发删除记录，再改回按 latestSeq 增量追平。
    const url = `/api/bot/group/events?file=${encodeURIComponent(groupFile())}&sinceSeq=0`;
    let retry = true;
    let trackedRoom: string | undefined;
    try {
      const response = await fetch(url, {
        headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() },
        signal: controller.signal,
      });
      if (response.status >= 400 && response.status < 500 && response.status !== 408 && response.status !== 429) {
        // 请求本身不被接受（配对设备无权、会话已删或不是群聊），重连也没用：停下并告诉用户。
        retry = false;
        streamError.value = response.status === 403
          ? "请在电脑本机或接力设备上打开群聊"
          : await responseMessage(response, "群聊暂时无法打开");
        return;
      }
      if (!response.ok || !response.body) {
        throw new Error(`HTTP ${response.status}`);
      }
      connected.value = true;
      // 只在房间流连着时由它发群聊完成提醒；断开、重连或被拒期间交回 loadBots 按群卡补发。
      trackedRoom = groupFile();
      trackLiveGroupRoom(trackedRoom, true);
      streamError.value = null;
      reconnectDelayMs = reconnectBaseMs;
      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        let nl = buffer.indexOf("\n");
        while (nl >= 0) {
          const line = buffer.slice(0, nl).trim();
          buffer = buffer.slice(nl + 1);
          if (line) {
            try {
              applyEvent(JSON.parse(line) as Record<string, unknown>);
            } catch { /* ignore malformed heartbeat or partial frame */ }
          }
          nl = buffer.indexOf("\n");
        }
      }
    } catch {
      // 服务端错误或网络中断：按退避自动重连，重连时整量同步。
    } finally {
      connected.value = false;
      if (trackedRoom) trackLiveGroupRoom(trackedRoom, false);
      if (retry && !disposed && streamController === controller) {
        reconnectTimer = setTimeout(() => { void connect(); }, reconnectDelayMs);
        reconnectDelayMs = Math.min(reconnectMaxMs, reconnectDelayMs * 2);
      }
    }
  }

  function disconnect() {
    disposed = true;
    if (reconnectTimer) {
      clearTimeout(reconnectTimer);
      reconnectTimer = undefined;
    }
    streamController?.abort();
    streamController = undefined;
    clearDockActivity();
  }

  async function sendMessage(prompt: string, attachments: AgentMessage["attachments"] = []) {
    const trimmed = prompt.trim();
    if (!trimmed && !attachments?.length) return;
    allSkippedNotice.value = null;
    cascadeNotice.value = null;

    const clientRequestId = crypto.randomUUID();
    const optimistic: AgentMessage = reactive({
      id: `optimistic:${clientRequestId}`,
      role: "user",
      content: trimmed,
      attachments: attachments?.length ? attachments : undefined,
      at: new Date().toISOString(),
      groupMessage: {
        seq: latestSeq.value + 1_000_000,
        kind: "owner",
        clientRequestId,
      },
    });
    messages.value.push(optimistic);

    try {
      const res = await botRequest<{ messageId: string; seq: number }>("post", clientApi.botGroupSend.path, {
        sessionFile: groupFile(),
        prompt: trimmed,
        attachments: (attachments ?? []).map(({ name, path, mimeType }) => ({ name, path, mimeType })),
        clientRequestId,
      });
      optimistic.id = res.messageId;
      optimistic.entryId = res.messageId;
      if (optimistic.groupMessage) optimistic.groupMessage.seq = res.seq;
      sortMessages();
    } catch (error) {
      messages.value = messages.value.filter(m => m !== optimistic);
      throw error;
    }
  }

  async function stop(memberFile?: string) {
    await botRequest("post", clientApi.botGroupStop.path, {
      sessionFile: groupFile(),
      ...(memberFile ? { memberFile } : {}),
    });
  }

  async function deleteMessage(item: AgentMessage) {
    if (!item.entryId) return;
    const file = groupFile();
    if (!await confirmMessageRemoval(false) || file !== groupFile() || !messages.value.some(m => m.entryId === item.entryId)) return;
    await botRequest("delete", clientApi.agentMessage.path, {
      directory: directory(),
      sessionFile: file,
      entryIds: [item.entryId],
    });
    messages.value = messages.value.filter(m => m.id !== item.id && m.entryId !== item.entryId);
  }

  return {
    messages,
    members,
    roster,
    pendingCards,
    cascadeNotice,
    allSkippedNotice,
    connected,
    streamError,
    latestSeq,
    isSameOriginCard,
    mergeLegacyMessages,
    connect,
    disconnect,
    sendMessage,
    stop,
    deleteMessage,
  };
}
