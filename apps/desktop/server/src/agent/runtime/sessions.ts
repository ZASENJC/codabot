import { z } from "zod";
import { basename, dirname, resolve } from "node:path";
import { readFile, readdir } from "@coda/file";
import type { HostAgentSession, HostHistory, HostHistoryEntry, HostHistoryRow } from "@coda/agent-kernel";
import { codacliHistoryBytes, createHistory, listHistories, memoryHistory, openHistory, readStoredRows, recoverHistoryBeforeWrite } from "@/agent/kernel/history";
import { readHistoryRows } from "@/agent/kernel/historyRows";
import { convertedBytes, readHistoryFile, replaceHistoryRows } from "@/agent/kernel/historyStorage";
import type { AgentEvent, AgentMention, AgentSubAgent, AgentToolCall } from "@coda/contracts/agent/types";
import { toolMediaMarkdown, type ToolMedia } from "@coda/contracts/agent/toolCalls";
import { isKernelMediaContent } from "@coda/contracts/kernelEvent";
import { agentMentionsSchema } from "@/agent/runtime/mentions";
import { isQuestionPending } from "@/agent/bridge/question";
import conf from "@/utils/conf";
import { resolveWorkspacePath, withWorkspaceFileLock, writeWorkspaceFile } from "@/utils/workspace/files";
import { getReadableFileMimeType } from "@coda/contracts/documentFormats";
import { thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";

export const agentAttachmentsSchema = z
  .array(
    z.strictObject({
      name: z.string().min(1).max(255),
      path: z.string().min(1).max(4096),
      mimeType: z.string().min(1).max(128),
    }).refine(attachment => /^(?:(image|video|audio)\/[a-zA-Z0-9.+-]+|text\/plain)$/.test(attachment.mimeType)
      || !!getReadableFileMimeType(attachment.path, attachment.mimeType), "不支持此附件格式")
      .transform(attachment => ({ ...attachment, mimeType: getReadableFileMimeType(attachment.path, attachment.mimeType) ?? attachment.mimeType }))
  )
  .max(20);

export type ActiveAgentSession = {
  history: HostHistory; session?: HostAgentSession; send: (event: AgentEvent) => void;
  entryOffset: number; tools: Map<string, AgentToolCall>;
  // 这一轮是否来自本地配对的受限设备；另一类请求不能接入、追加或停止它。
  restricted?: boolean;
  // 这一轮是否由同账号接力发起（只用账号模型）；接力与电脑本机的回合互不接入或追加，避免消息进入另一套模型限制下的执行。
  cloudRelay?: boolean;
  appendable?: boolean; ending?: boolean; modelRetry?: number;
  steer?(prompt: string): Promise<void>;
  // 主人在回复中追加、还没送到模型的文字（按到达顺序）：读取会话时排在末尾，页面刷新时不会看不见。
  queuedOwnerMessages?(): readonly string[] | Promise<readonly string[]>;
  abort(): Promise<void>;
  // 这一轮彻底结束（已注销、释放会话锁）时完成：收尾期间到达的新消息等它结束后再处理。
  settled: Promise<void>;
};
type SessionMessage = {
  id: string; entryId: string; role: "user" | "assistant"; content: string; replyTo?: string; error?: string; cancelled?: boolean;
  streaming?: boolean;
  statusReply?: true;
  memberSpeaker?: { file: string; name: string };
  attachments?: z.infer<typeof agentAttachmentsSchema>; report?: { file: string; name: string; kind?: "group" };
  mentions?: AgentMention[];
  relay?: { kind: "bot" | "group" | "timer"; name: string; file?: string };
  directTo?: { file: string; name: string };
  // 主人追加、还在排队等送达的消息（没有会话条目）。
  queued?: true;
  at?: string;
  parts: ({ id: string; type: "text" | "thinking"; content: string; collapsed?: boolean } | { id: string; type: "tool"; tool: AgentToolCall })[];
};
const relaySchema = z.object({
  messageId: z.string(), kind: z.enum(["bot", "group", "timer"]), name: z.string(), file: z.string().optional(), content: z.string(),
});
const directTalkSchema = z.object({ messageId: z.string(), file: z.string(), name: z.string() });
// 群聊协作进行中主人单独对某位成员说的话（utils/bot/directTalk.ts），只做显示，不进主持的模型上下文。
const groupDirectSchema = z.object({ content: z.string().min(1), file: z.string(), name: z.string(), timestamp: z.string().optional() });
const noticeSchema = z.object({ label: z.string().trim().min(1).max(120), suffix: z.string().trim().max(120).optional() });
const statusReplySchema = z.object({
  id: z.string().min(1).max(128).optional(),
  replyTo: z.string().optional(),
  content: z.string().trim().min(1).max(1000),
  speaker: z.string().trim().min(1).max(120).optional(),
  speakerFile: z.string().trim().min(1).max(128).optional(),
  sourceMessageId: z.string().optional(),
  timestamp: z.string().optional(),
});
// ACT: 复用正在运行的 SDK 会话，文件锁仍由 run 持有；多进程部署时需共享会话所有权。
const activeSessions = new Map<string, ActiveAgentSession>();
const sessionKey = (path: string) => process.platform === "win32" ? resolve(path).toLowerCase() : resolve(path);

export function getActiveAgentSession(path: string) {
  return activeSessions.get(sessionKey(path));
}

// 判断指定单个 Coda 是否有正在运行的群聊专属线程（sessions/groups/<group>/<memberFile>），涵盖主持交接与单独 @ 传话。
export function hasActiveGroupThreadSession(home: string, memberFile: string): boolean {
  const groupsRoot = sessionKey(resolve(home, ".agent", "sessions", "groups"));
  const targetFile = basename(sessionKey(memberFile));
  for (const [key, active] of activeSessions) {
    if (active.ending || active.restricted) continue;
    if (basename(key) === targetFile && dirname(dirname(key)) === groupsRoot) return true;
  }
  return false;
}

export function hasPendingAgentQuestion(active: ActiveAgentSession, visited = new Set<ActiveAgentSession>()): boolean {
  if (visited.has(active)) return false;
  visited.add(active);
  const tools = [...active.tools.values()];
  if (tools.some(tool => tool.status === "running" && tool.question && isQuestionPending(tool.question.callId))) return true;
  if (!tools.some(tool => tool.name === "subAgent" && tool.status === "running")) return false;
  const path = active.history.getSessionFile()!;
  return active.history.getEntries().some(entry => {
    if (entry.type !== "custom" || entry.customType !== "codaSubAgent") return false;
    const file = (entry.data as AgentSubAgent | undefined)?.file;
    if (!file || !/^[\w-]+\.jsonl$/.test(file)) return false;
    const child = getActiveAgentSession(resolve(dirname(path), file));
    return !!child && getParentSessionFile(child.history) === basename(path) && hasPendingAgentQuestion(child, visited);
  });
}

// 正在运行、且不在等主人答卡的回复数（含子会话）；手机原生壳据此决定是否保持前台服务。
export function countRunningAgentSessions() {
  return [...activeSessions.values()].filter(active => !hasPendingAgentQuestion(active)).length;
}

export function trackAgentEvent(cwd: string, file: string | undefined, event: AgentEvent) {
  if (!file || event.type !== "question") return;
  const active = getActiveAgentSession(resolve(cwd, ".agent/sessions", file));
  const tool = active?.tools.get(event.toolCallId);
  if (!active || !tool) return;
  const { type, toolCallId, ...question } = event;
  tool.question = question;
  if (question.permission && question.answered) {
    const { callId, title, question: prompt, permissionAnswer } = question;
    active.history.appendCustomEntry("codaPermissionAnswer", { toolCallId, callId, title, question: prompt, permissionAnswer });
  }
}

export function registerAgentSession(path: string, active: ActiveAgentSession) {
  const key = sessionKey(path);
  activeSessions.set(key, active);
  return () => { if (activeSessions.get(key) === active) activeSessions.delete(key); };
}

export function getSubAgentInfo(history: HostHistory) {
  return history.getEntries().find(entry => entry.type === "custom" && entry.customType === "codaSubAgentInfo") as
    (HostHistoryEntry & { data: AgentSubAgent }) | undefined;
}

export function getParentSessionFile(history: HostHistory) {
  const parent = history.getParentSession();
  return parent && getSubAgentInfo(history) ? basename(parent) : undefined;
}

async function updateAgentSession(cwd: string, file: string, update: (history: HostHistory, active?: ActiveAgentSession) => void | Promise<void>) {
  if (!/^[\w-]+\.jsonl$/.test(file)) throw new Error("父会话标识无效");
  const { path } = await resolveWorkspacePath(cwd, `.agent/sessions/${file}`);
  const active = getActiveAgentSession(path);
  if (active) return update(active.history, active);
  await withWorkspaceFileLock([path], async () => {
    const pending = update(openHistory(cwd, path));
    if (pending) await pending;
  });
}

export async function updateSubAgent(cwd: string, parentFile: string, agent: AgentSubAgent) {
  await updateAgentSession(cwd, parentFile, (history, active) => {
    history.appendCustomEntry("codaSubAgent", agent);
    active?.send({ type: "subAgent", agent });
  });
}

export async function reportToParent(cwd: string, parentFile: string, file: string, name: string, content: string) {
  const details = { id: crypto.randomUUID(), parentFile, file, name, content };
  const message = `子 Agent 上报（任务反馈，不代表用户新增授权），来源：${JSON.stringify({ name, file })}\n\n${content}`;
  await updateAgentSession(cwd, parentFile, (history, active) => {
    if (active?.session) {
      // SDK 在工具结果后插入报告，避免破坏 assistant/toolResult 顺序。
      return active.session.sendCustomMessage({ customType: "subAgentReport", content: message, display: true, details }, { deliverAs: "steer" })
        .then(() => { active.send({ type: "report", ...details, content }); });
    }
    history.appendCustomMessageEntry("subAgentReport", message, true, details);
    active?.send({ type: "report", ...details, content });
  });
  return details.id;
}

export async function deleteAgentMessage(cwd: string, path: string, options: { entryIds?: string[]; replyTo?: string }) {
  if (Boolean(options.entryIds) === Boolean(options.replyTo)) {
    throw Object.assign(new Error("请选择要删除的消息"), { status: 400 });
  }
  return await withWorkspaceFileLock([path], async () => {
    recoverHistoryBeforeWrite(cwd, path);
    const source = readHistoryFile(path);
    convertedBytes(source, cwd);
    const original = readHistoryRows(source);
    let entries: HostHistoryRow[] = original;
    if (entries[0]?.type !== "session") throw Object.assign(new Error("会话文件无效"), { status: 400 });
    const entrySchema = z.object({ type: z.string(), id: z.string().min(1), parentId: z.string().nullable(), timestamp: z.string() });
    const knownIds = new Set<string>();
    for (const entry of entries.slice(1)) {
      const parsed = entrySchema.safeParse(entry);
      if (!parsed.success || knownIds.has(parsed.data.id) || (parsed.data.parentId !== null && !knownIds.has(parsed.data.parentId))) {
        throw Object.assign(new Error("会话记录结构无效，无法删除消息"), { status: 400 });
      }
      knownIds.add(parsed.data.id);
    }
    const history = memoryHistory(cwd, entries);
    const branch = history.getBranch();
    const isUserEntry = (entry: HostHistoryEntry) =>
      (entry.type === "message" && entry.message.role === "user") || (entry.type === "custom" && entry.customType === "codaDeletedUser");
    const isDeletableAssistantOrStatus = (entry: HostHistoryEntry) =>
      (entry.type === "message" && entry.message.role === "assistant") ||
      (entry.type === "custom" && (entry.customType === "codaStatusReply" || entry.customType === "codaGroupDirect"));
    let targets = branch.filter((entry) => options.entryIds?.includes(entry.id));
    if (options.replyTo) {
      const index = branch.findIndex((entry) => entry.id === options.replyTo && isUserEntry(entry));
      if (index < 0) throw Object.assign(new Error("消息不在当前对话中，请重新打开对话"), { status: 400 });
      const nextUser = branch.findIndex((entry, position) => position > index && isUserEntry(entry));
      targets = branch
        .slice(index + 1, nextUser < 0 ? undefined : nextUser)
        .filter(isDeletableAssistantOrStatus);
    }
    if (
      options.entryIds &&
      (new Set(options.entryIds).size !== targets.length ||
        targets.some((entry) => !(entry.type === "message" && entry.message.role === "user") && !isDeletableAssistantOrStatus(entry)))
    ) {
      throw Object.assign(new Error("消息不在当前对话中，请重新打开对话"), { status: 400 });
    }
    if (!targets.length) return await getAgentSession(cwd, path);

    const removedIds = new Set(targets.map((entry) => entry.id));
    const toolCallIds = new Set(
      targets.flatMap((entry) =>
        entry.type === "message" && entry.message.role === "assistant"
          ? entry.message.content.filter((part) => part.type === "toolCall").map((part) => part.id)
          : []
      )
    );
    const affectedIds = new Set(removedIds);
    const timedTurns = new Map<string, boolean>();
    for (const entry of history.getEntries()) {
      if ((entry.parentId && affectedIds.has(entry.parentId)) || (entry.type === "branch_summary" && affectedIds.has(entry.fromId))) {
        affectedIds.add(entry.id);
      }
      const timingChanged = !isUserEntry(entry) && (removedIds.has(entry.id) || Boolean(entry.parentId && timedTurns.get(entry.parentId)));
      timedTurns.set(entry.id, timingChanged);
      if (
        (entry.type === "message" && entry.message.role === "toolResult" && toolCallIds.has(entry.message.toolCallId)) ||
        (entry.type === "custom" &&
          ["codaAttachments", "codaUserMessage", "codaRelay", "codaDirectTalk", "codaRequestReceipt"].includes(entry.customType) &&
          removedIds.has((entry.data as { messageId?: string } | undefined)?.messageId ?? "")) ||
        (entry.type === "custom" && entry.customType === "codaPermissionAnswer" && toolCallIds.has((entry.data as { toolCallId?: string })?.toolCallId ?? "")) ||
        (entry.type === "custom" && entry.customType === "codaTiming" && timingChanged) ||
        ((entry.type === "compaction" || entry.type === "branch_summary") && affectedIds.has(entry.id)) ||
        ((entry.type === "label" || entry.type === "context_edit") && removedIds.has(entry.targetId))
      ) {
        removedIds.add(entry.id);
      }
    }
    // ACT: 清除正文并保留树节点，避免分支、叶指针和实时回复的 user 锚点失效；摘要也不能带回已删内容。
    entries = [
      entries[0],
      ...history.getEntries().map((entry) =>
        removedIds.has(entry.id)
          ? {
              type: "custom" as const,
              id: entry.id,
              parentId: entry.parentId,
              timestamp: new Date().toISOString(),
              customType: isUserEntry(entry) ? "codaDeletedUser" : "codaDeletedEntry",
            }
          : entry
      ),
    ];
    replaceHistoryRows(path, source, original, entries, cwd);
    return await getAgentSession(cwd, path);
  });
}

// model：新建时选定的模型，还没聊过时读取会话也能拿到它。
export async function createAgentConversation(cwd: string, child?: Omit<AgentSubAgent, "file" | "status">, model?: { modelId: string; thinkingLevel?: ThinkingLevel }) {
  const { path: directory } = await resolveWorkspacePath(cwd, ".agent/sessions", true);
  const history = createHistory(cwd, directory, child?.parentFile);
  const path = history.getSessionFile()!;
  const thinkingLevel = child?.thinkingLevel ?? model?.thinkingLevel;
  history.appendCustomEntry("codaReasoning", { thinkingLevel: thinkingLevel ?? null });
  if (child) {
    history.appendSessionInfo(child.name);
    history.appendCustomEntry("codaSubAgentInfo", { ...child, file: basename(path), status: "running" });
    if (child.providerId && child.modelId) history.appendModelChange(child.providerId, child.modelId);
  }
  if (model) history.appendModelChange("newApi", model.modelId);
  if (thinkingLevel) history.appendThinkingLevelChange(thinkingLevel);
  // ACT: 新历史在首条用户或助手消息时落盘；先保存会话头，让空对话也能被历史列表读取。
  await writeWorkspaceFile(path, codacliHistoryBytes(history), true);
  return getAgentSession(cwd, path);
}

export async function renameAgentSession(cwd: string, path: string, name: string) {
  const active = getActiveAgentSession(path);
  if (active) {
    active.history.appendSessionInfo(name);
    return { name: active.history.getSessionName()! };
  }
  return await withWorkspaceFileLock([path], async () => {
    const entries = readHistoryRows(await readFile(path));
    if (entries[0]?.type !== "session") throw Object.assign(new Error("会话文件无效"), { status: 400 });
    const history = openHistory(cwd, path);
    history.appendSessionInfo(name);
    return { name: history.getSessionName()! };
  });
}

export async function listAgentSessions(cwd: string, directory: string) {
  const files = new Set((await readdir(directory, { withFileTypes: true })).filter((item) => item.isFile()).map((item) => item.name));
  const sessions = await listHistories(cwd, directory);
  return sessions
    .filter((item) => files.has(basename(item.path)) && !item.parentSessionPath)
    .sort((left, right) => right.modified.getTime() - left.modified.getTime())
    .map((item) => ({
      file: basename(item.path),
      name: item.name || (item.messageCount ? item.firstMessage.trim().slice(0, 60) : "") || "新对话",
      modified: item.modified,
      messageCount: item.messageCount,
    }));
}

// 主人在回复中追加、还在排队的消息还没写进会话（要等当前这批工具执行完才送到模型，群聊主持可能要等成员很久），
// 读取会话时排在末尾，页面刷新或重新打开时照样看得到；送达后由会话里的正式条目取代。id 由页面另行分配。
async function queuedOwnerMessages(active: ActiveAgentSession | undefined): Promise<(Omit<SessionMessage, "entryId"> & { entryId?: undefined })[]> {
  const at = new Date().toISOString();
  return (await active?.queuedOwnerMessages?.() ?? []).map(content => ({ id: "queued", role: "user", content, parts: [], queued: true, at }));
}

export async function getAgentSession(cwd: string, path: string, leafId?: string) {
  const running = getActiveAgentSession(path);
  const active = leafId === undefined || leafId === running?.history.getLeafId() ? running : undefined;
  const entries = running ? running.history.snapshot() : readStoredRows(cwd, path);
  if (entries[0]?.type !== "session") throw Object.assign(new Error("会话文件无效"), { status: 400 });
  const partial = active?.session?.streamingMessage;
  if (partial?.role === "assistant") entries.push({
    type: "message", id: "streaming", parentId: active!.history.getLeafId(), timestamp: new Date().toISOString(), message: partial,
  });
  const messageIndices = new Map(active ? entries.slice(active.entryOffset + 1)
    .filter(entry => entry.type === "message" && entry.message.role === "assistant")
    .map((entry, index) => [(entry as HostHistoryEntry).id, index + 1]) : []);
  const history = memoryHistory(cwd, entries);
  const selected = leafId ?? running?.history.getLeafId();
  if (!partial && selected !== undefined) {
    if (selected === null) history.resetLeaf();
    else if (history.getEntry(selected)) history.branch(selected);
    else throw Object.assign(new Error("所选会话分支不存在"), { status: 404 });
  }
  const storedEntries = history.getEntries().filter(entry => entry.id !== "streaming" || !partial);
  const parents = new Set(storedEntries.map(entry => entry.parentId));
  const branch = history.getBranch();
  const reasoning = branch.findLast(entry => entry.type === "custom" && entry.customType === "codaReasoning");
  // 旧会话的记录没有上下文与最大输出，读出为未设置（按模型上限）。
  const reasoningSelection = z.object({
    thinkingLevel: z.enum(thinkingLevels).nullable(),
    contextWindow: z.number().int().positive().nullish(),
    maxOutputTokens: z.number().int().positive().nullish(),
  }).safeParse(reasoning?.type === "custom" ? reasoning.data : undefined);
  const attachmentMessages = new Map(
    branch.flatMap((entry) => {
      if (entry.type !== "custom" || !["codaAttachments", "codaUserMessage"].includes(entry.customType)) return [];
      const parsed = z.object({ messageId: z.string(), content: z.string(), attachments: agentAttachmentsSchema, mentions: agentMentionsSchema.optional() }).safeParse(entry.data);
      return parsed.success ? [[parsed.data.messageId, parsed.data] as const] : [];
    })
  );
  const permissions = new Map(branch.flatMap(entry => {
    if (entry.type !== "custom" || entry.customType !== "codaPermissionAnswer") return [];
    const parsed = z.object({ toolCallId: z.string(), callId: z.string(), title: z.string(), question: z.string(), permissionAnswer: z.string().nullable() }).safeParse(entry.data);
    return parsed.success ? [[parsed.data.toolCallId, { ...parsed.data, permission: true, answered: true }] as const] : [];
  }));
  const toolResults = new Map(
    branch.flatMap((entry) =>
      entry.type === "message" && entry.message.role === "toolResult" ? [[entry.message.toolCallId, entry.message] as const] : []
    )
  );
  const relays = new Map(branch.flatMap(entry => {
    const parsed = entry.type === "custom" && entry.customType === "codaRelay" ? relaySchema.safeParse(entry.data) : undefined;
    return parsed?.success ? [[parsed.data.messageId, parsed.data] as const] : [];
  }));
  const directTalks = new Map(branch.flatMap(entry => {
    const parsed = entry.type === "custom" && entry.customType === "codaDirectTalk" ? directTalkSchema.safeParse(entry.data) : undefined;
    return parsed?.success ? [[parsed.data.messageId, { file: parsed.data.file, name: parsed.data.name }] as const] : [];
  }));
  const extractedStatusSourceIds = new Set(branch.flatMap(entry => {
    if (entry.type !== "custom") return [];
    if (entry.customType === "codaStatusReplySource") {
      const id = (entry.data as { sourceMessageId?: unknown } | undefined)?.sourceMessageId;
      return typeof id === "string" && id ? [id] : [];
    }
    if (entry.customType !== "codaStatusReply") return [];
    const parsed = statusReplySchema.safeParse(entry.data);
    return parsed.success && parsed.data.sourceMessageId ? [parsed.data.sourceMessageId] : [];
  }));
  let replyTo: string | undefined;
  // 协作中单独传话的显示消息不开启新的回复：与成员状态回复一样排在本轮主持回复之前，也不算最近一条主人消息。
  const groupDirectIds = new Set<string>();
  const entriesMessages = branch.flatMap<SessionMessage>((entry) => {
    if (entry.type === "custom" && entry.customType === "codaDeletedUser") replyTo = entry.id;
    if (entry.type === "custom" && entry.customType === "codaStatusReply") {
      const parsed = statusReplySchema.safeParse(entry.data);
      if (!parsed.success) return [];
      return [{
        id: entry.id,
        entryId: entry.id,
        replyTo: undefined,
        statusReply: true,
        role: "assistant" as const,
        content: parsed.data.content,
        parts: [{ id: `${entry.id}:0`, type: "text" as const, content: parsed.data.content }],
        ...(parsed.data.speaker && parsed.data.speakerFile
          ? { memberSpeaker: { name: parsed.data.speaker, file: parsed.data.speakerFile } }
          : {}),
        error: undefined,
        attachments: undefined,
        report: undefined,
        at: parsed.data.timestamp ?? entry.timestamp,
      }];
    }
    if (entry.type === "custom" && entry.customType === "codaGroupDirect") {
      const parsed = groupDirectSchema.safeParse(entry.data);
      if (!parsed.success) return [];
      groupDirectIds.add(entry.id);
      return [{
        id: entry.id, entryId: entry.id, replyTo: undefined, role: "user" as const,
        content: parsed.data.content, parts: [], directTo: { file: parsed.data.file, name: parsed.data.name },
        error: undefined, attachments: undefined, report: undefined, at: parsed.data.timestamp ?? entry.timestamp,
      }];
    }
    if (entry.type === "custom" && entry.customType === "codaNotice") {
      const parsed = noticeSchema.safeParse(entry.data);
      if (!parsed.success) return [];
      const tool: AgentToolCall = {
        id: entry.id,
        name: "codaNotice",
        args: { label: parsed.data.label, ...(parsed.data.suffix ? { suffix: parsed.data.suffix } : {}) },
        status: "success",
      };
      return [{
        id: entry.id, entryId: entry.id, replyTo: undefined, role: "assistant" as const,
        content: "", parts: [{ id: `${entry.id}:0`, type: "tool" as const, tool }], error: undefined,
        attachments: undefined, report: undefined, at: entry.timestamp,
      }];
    }
    if (entry.type === "custom_message" && entry.customType === "subAgentReport") {
      const details = entry.details as { id?: string; file: string; name: string; content?: string };
      const content = details.content ?? (typeof entry.content === "string" ? entry.content : getToolResultText(entry.content));
      return [{
        id: details.id ?? entry.id, entryId: entry.id, replyTo: undefined, role: "assistant" as const,
        content, parts: [{ id: details.id ?? entry.id, type: "text", content }], error: undefined,
        attachments: undefined, report: { file: details.file, name: details.name },
      }];
    }
    // bot 在群聊里被叫到后留在单聊里的报告（utils/bot/groupThread.ts），页面只显示请求与回复。
    if (entry.type === "custom_message" && entry.customType === "codaGroupReport") {
      const details = (entry.details ?? {}) as { group?: string; groupFile?: string; content?: string };
      const content = details.content ?? (typeof entry.content === "string" ? entry.content : getToolResultText(entry.content));
      return [{
        id: entry.id, entryId: entry.id, replyTo: undefined, role: "assistant" as const,
        content, parts: [{ id: entry.id, type: "text", content }], error: undefined,
        attachments: undefined, report: { file: details.groupFile ?? "", name: details.group ?? "", kind: "group" as const }, at: entry.timestamp,
      }];
    }
    if (entry.type !== "message" || (entry.message.role !== "user" && entry.message.role !== "assistant")) return [];
    const message = entry.message;
    if (message.role === "user") replyTo = entry.id;
    const attachmentMessage = message.role === "user" ? attachmentMessages.get(entry.id) : undefined;
    const attachments = attachmentMessage?.attachments;
    const hasToolCall = message.role === "assistant" && message.content.some(part => part.type === "toolCall");
    const dropExtractedText = hasToolCall && extractedStatusSourceIds.has(entry.id);
    const parts =
      message.role === "assistant"
        ? message.content
            .map((part, index) => {
              const id = `${messageIndices.get(entry.id) ?? entry.id}:${index}`;
              if (part.type === "text") return dropExtractedText ? undefined : { id, type: "text" as const, content: part.text };
              // 助手块里的 codaKernel/1.1 媒体引用显示为工作区链接，音视频可播放。
              const media = getToolResultMedia([part]);
              if (media) return { id, type: "text" as const, content: toolMediaMarkdown(media) };
              if (part.type === "thinking") return { id, type: "thinking" as const, content: part.thinking, collapsed: true };
              if (part.type === "toolCall") {
                const result = toolResults.get(part.id);
                const liveTool = active?.tools.get(part.id);
                const resolvedLiveTool = liveTool?.question && !isQuestionPending(liveTool.question.callId)
                  ? { ...liveTool, question: { ...liveTool.question, answered: true } }
                  : liveTool;
                return {
                  id,
                  type: "tool" as const,
                  tool: resolvedLiveTool ?? {
                    id: part.id,
                    name: part.name,
                    args: part.arguments,
                    question: permissions.get(part.id),
                    status: result ? (result.isError ? "error" as const : "success" as const) : "interrupted" as const,
                    result: result ? getToolResultText(result.content) : undefined,
                    media: result ? getToolResultMedia(result.content) : undefined,
                  },
                };
              }
            })
            .filter((part) => part !== undefined)
        : [];
    const relay = message.role === "user" ? relays.get(entry.id) : undefined;
    const content =
      message.role === "assistant"
        ? ""
        : relay?.content ?? attachmentMessage?.content ??
          (typeof message.content === "string"
            ? message.content
            : message.content
                .filter((part) => part.type === "text")
                .map((part) => part.text)
                .join(""));
    const cancelled = message.role === "assistant" && message.stopReason === "aborted";
    const error = message.role === "assistant" && !cancelled ? message.errorMessage : undefined;
    return [
      {
        id: entry.id,
        entryId: entry.id,
        replyTo: message.role === "assistant" ? replyTo : undefined,
        role: message.role,
        content,
        parts,
        error,
        cancelled,
        attachments,
        mentions: attachmentMessage?.mentions,
        report: undefined,
        relay: relay && { kind: relay.kind, name: relay.name, file: relay.file },
        directTo: message.role === "user" ? directTalks.get(entry.id) : undefined,
        at: entry.timestamp,
      },
    ];
  });
  const groupedMessages: typeof entriesMessages = [];
  for (const message of entriesMessages) {
    if (message.statusReply || groupDirectIds.has(message.id)) {
      const tail = groupedMessages.at(-1);
      if (tail && tail.role === "assistant" && tail.replyTo && !tail.statusReply && !tail.report) {
        groupedMessages.splice(groupedMessages.length - 1, 0, message);
      } else {
        groupedMessages.push(message);
      }
      continue;
    }
    const existingIndex = message.role === "assistant" && message.replyTo
      ? groupedMessages.findLastIndex(item => item.role === "assistant" && !item.statusReply && !item.report && item.replyTo === message.replyTo)
      : -1;
    if (existingIndex >= 0) {
      const target = groupedMessages[existingIndex]!;
      target.parts.push(...message.parts);
      target.error = message.error;
      target.cancelled = message.cancelled;
      if (existingIndex !== groupedMessages.length - 1) {
        groupedMessages.splice(existingIndex, 1);
        groupedMessages.push(target);
      }
    } else groupedMessages.push(message);
  }
  // ACT: 同轮的工具调用与多步回复合并后，只拼接一次正文（独立状态消息保留原 content）。
  for (const message of groupedMessages) {
    if (message.role === "assistant" && !message.report && !message.statusReply) {
      message.content = message.parts.flatMap(part => part.type === "text" ? [part.content] : []).join("\n\n");
    }
  }
  const latestUser = groupedMessages.findLast(message => message.role === "user" && !groupDirectIds.has(message.id));
  const activeReply = active && latestUser ? groupedMessages.findLast(message =>
    message.role === "assistant" && !message.report && message.replyTo === latestUser.id && messageIndices.has(message.entryId)
  ) : undefined;
  if (activeReply) activeReply.streaming = true;
  const messages = groupedMessages.filter((message) => message.content || message.parts.length || message.error || message.cancelled || message.attachments?.length || message.mentions?.length);
  const firstUserMessage = messages.find((item) => item.role === "user");
  const context = history.selection();
  // 会话选的模型以 model_change 为准：回复里记的是发给上游的模型名，自定义供应商的模型不带 custom: 前缀，对不上可选列表。
  const selection = history.getBranch().findLast((entry) => entry.type === "model_change");
  const model = selection?.type === "model_change" ? { provider: selection.provider, modelId: selection.modelId } : context.model;
  const subAgents = new Map<string, AgentSubAgent>();
  for (const entry of branch) {
    if (entry.type !== "custom" || entry.customType !== "codaSubAgent") continue;
    const agent = entry.data as AgentSubAgent;
    const interrupted = agent.status === "running" && !active && !getActiveAgentSession(resolve(dirname(path), agent.file));
    subAgents.set(agent.file, interrupted ? { ...agent, status: "cancelled", result: "上次运行已中断" } : agent);
  }
  return {
    file: basename(path),
    name: history.getSessionName() || (firstUserMessage?.content.trim() || firstUserMessage?.attachments?.[0]?.name)?.slice(0, 60) || "新对话",
    messages: [...messages, ...await queuedOwnerMessages(active)],
    modelRetry: active?.modelRetry,
    historyId: history.getSessionId(),
    leafId: partial ? active!.history.getLeafId() : history.getLeafId(),
    branches: storedEntries.filter(entry => !parents.has(entry.id)).map(entry => ({ leafId: entry.id, timestamp: entry.timestamp })),
    requestReceipts: branch.flatMap(entry => {
      const id = entry.type === "custom" && entry.customType === "codaRequestReceipt" ? (entry.data as { requestId?: unknown } | undefined)?.requestId : undefined;
      return typeof id === "string" ? [id] : [];
    }),
    stats: getAgentStats(history),
    contextUsage: getAgentContext(history, active?.session?.contextWindow ?? 262144),
    providerId: model?.provider,
    modelId: model?.modelId,
    thinkingLevel: reasoningSelection.success ? reasoningSelection.data.thinkingLevel ?? undefined : context.thinkingLevel,
    contextWindow: reasoningSelection.success ? reasoningSelection.data.contextWindow ?? undefined : undefined,
    maxOutputTokens: reasoningSelection.success ? reasoningSelection.data.maxOutputTokens ?? undefined : undefined,
    parentFile: getParentSessionFile(history),
    subAgents: [...subAgents.values()],
    running: Boolean(active),
  };
}

export function getToolResultText(content: { type: string; text?: string }[]) {
  return content.map((part) => (part.type === "text" ? part.text : `[${part.type}]`)).join("\n");
}

/** 结果里的音视频与资源引用交给页面播放或显示为文件链接；块形状已由内核契约校验。 */
export function getToolResultMedia(content: readonly { type: string }[]): ToolMedia[] | undefined {
  const media = content.filter(isKernelMediaContent).map(({ type, path, mimeType, name }) => ({ type, path, ...(mimeType ? { mimeType } : {}), ...(name ? { name } : {}) }));
  return media.length ? media : undefined;
}

export function getAgentStats(history: HostHistory, timing?: { outputTokens: number; decodeMs: number }) {
  const tokens = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 };
  let outputTokens = timing?.outputTokens ?? 0;
  let decodeMs = timing?.decodeMs ?? 0;
  for (const entry of history.getBranch()) {
    const usage =
      entry.type === "compaction" || entry.type === "branch_summary"
        ? entry.usage
        : entry.type === "message" && (entry.message.role === "assistant" || entry.message.role === "toolResult")
        ? entry.message.usage
        : undefined;
    if (usage) {
      tokens.input += usage.input;
      tokens.output += usage.output;
      tokens.cacheRead += usage.cacheRead;
      tokens.cacheWrite += usage.cacheWrite;
    }
    if (entry.type === "custom" && entry.customType === "codaTiming") {
      const timing = entry.data as { outputTokens?: number; decodeMs?: number } | undefined;
      if (
        typeof timing?.outputTokens === "number" &&
        Number.isFinite(timing.outputTokens) &&
        timing.outputTokens > 0 &&
        typeof timing.decodeMs === "number" &&
        Number.isFinite(timing.decodeMs) &&
        timing.decodeMs > 0
      ) {
        outputTokens += timing.outputTokens;
        decodeMs += timing.decodeMs;
      }
    }
  }
  tokens.total = tokens.input + tokens.output + tokens.cacheRead + tokens.cacheWrite;
  return { tokens, tokensPerSecond: decodeMs > 0 ? (outputTokens * 1000) / decodeMs : undefined };
}

export function getAgentContext(history: HostHistory, contextWindow = 0) {
  if (contextWindow <= 0) return undefined;
  const tokens = history.contextTokens();
  return { tokens, contextWindow, percent: (tokens / contextWindow) * 100 };
}
