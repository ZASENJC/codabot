import { computed, reactive, ref } from "vue";
import type {
  AcpMessage,
  AcpMessagePart,
  AcpPromptAttachment,
  AcpSessionDetail,
  AcpSessionSummary,
  AcpSettingsUpdateRequest,
  AcpStatusResponse,
  AcpStreamEvent,
  AcpToolCall,
  AcpVendor,
  AcpVendorFeatures,
  CodexActionResult,
  HarnessKernelId,
} from "@coda/contracts/harnessAcp";
import { tryUseHost, useHost, type HarnessAgentHistory } from "../host";
import { createLiveTpsMeter, estimateJsonTokens, estimateTokens, type LiveTpsMeter } from "../rows/liveTps";
import { focusFromTool, planEntriesFromTool, toolState } from "../rows/toolMeta";
import { createAcpApi } from "./acpApi";
import { acpDraftSessions, type AcpDraft } from "./acpDrafts";
import { applyLiveDelta, assistantTail, attachLiveTail, commitLive, dropLive, endThinkingBefore, forgetLive, liveRunStart } from "./acpLive";
import { findEffortOption, findModelOption, isEffortOption, isModelOption, readRememberedChoice, writeRememberedChoice } from "./acpModelChoices";

/** 左栏默认只读取最近 10 条可读 ACP 会话；点击展开后再按需读取其余会话。 */
export const acpDefaultHistoryLimit = 10;
export const acpExpandedHistoryLimit = 100;

export const acpVendors: readonly AcpVendor[] = ["agy", "dsh", "codex"];
/** 供应商在界面文案里的名字。 */
export const acpVendorLabels: Record<AcpVendor, string> = { agy: "Antigravity", dsh: "DeepSeek Harness", codex: "Codex" };

export type AcpKernelId = Extract<HarnessKernelId, `acp:${AcpVendor}`>;

/** 供应商对应的中栏内核标识（`acp:<供应商>`）。 */
export function acpKernelOf(vendor: AcpVendor): AcpKernelId {
  return `acp:${vendor}`;
}

/** 是否本机外部 ACP 内核（`acp:agy` / `acp:dsh` / `acp:codex`）。 */
export function isAcpKernel(kernel: HarnessKernelId | undefined): kernel is AcpKernelId {
  return acpVendors.some(vendor => kernel === acpKernelOf(vendor));
}

// ACP 会话的文件键 `acp:<供应商>:<sessionId>`：左栏、历史、置顶与归档都以它为准，前缀同时区分供应商（两个供应商的 sessionId 互不相干）。
function acpSessionPrefix(vendor: AcpVendor): string {
  return `${acpKernelOf(vendor)}:`;
}

export function acpFileKey(vendor: AcpVendor, sessionId: string): string {
  return `${acpSessionPrefix(vendor)}${sessionId}`;
}

export type AcpFileKey = { vendor: AcpVendor; sessionId: string };

export function parseAcpFileKey(file: string | undefined): AcpFileKey | null {
  if (!file) return null;
  for (const vendor of acpVendors) {
    const prefix = acpSessionPrefix(vendor);
    if (!file.startsWith(prefix)) continue;
    const sessionId = file.slice(prefix.length);
    return sessionId.length > 0 ? { vendor, sessionId } : null;
  }
  return null;
}

/** 内核标识对应的供应商；不是本机外部 ACP 内核时为 null。 */
export function acpVendorOfKernel(kernel: HarnessKernelId | undefined): AcpVendor | null {
  return acpVendors.find(vendor => kernel === acpKernelOf(vendor)) ?? null;
}

/** 是否 ACP 会话的文件键；带 `vendor` 时只认该供应商的键。 */
export function isAcpFileKey(file: string | undefined, vendor?: AcpVendor): boolean {
  const key = parseAcpFileKey(file);
  return key !== null && (vendor === undefined || key.vendor === vendor);
}

/** 状态里没有 `vendorFeatures`（旧后端、尚未取到状态）时按 `agy` 全有处理。 */
export const defaultVendorFeatures: AcpVendorFeatures = {
  replay: true,
  steering: true,
  modes: true,
  plan: true,
  elicit: true,
  fork: true,
  usage: true,
  auth: true,
  historyLog: false,
};

export function resolveVendorFeatures(status: AcpStatusResponse | null | undefined): AcpVendorFeatures {
  return { ...defaultVendorFeatures, ...status?.vendorFeatures };
}

/** 回合进行中发的消息（供应商不支持回合内追加输入时）：排在输入浮岛上方，回合结束后按顺序自动发出。 */
export type AcpQueuedPrompt = {
  id: string;
  /** 发给后端的正文（引用已拼进去）。 */
  text: string;
  attachments: AcpPromptAttachment[];
  /** 撤回时填回输入框的原稿。 */
  draft: AcpDraft;
  /** 自动发送失败过：留在队首等主人撤回、删除或再发。 */
  failed?: boolean;
};

/** 排队暂停的原因：主人点了停止、排队消息触发的回合出错、自动发送失败。 */
export type AcpQueuePause = "stopped" | "error" | "failed";

// 新建 / 打开会话时表示内核进程没能启动或握手的错误码。
const startFailureCodes = new Set(["ACP_SPAWN_FAILED", "ACP_INIT_FAILED", "CODEX_SPAWN_FAILED", "CODEX_INIT_FAILED"]);

const reconnectMaxMs = 10_000;

function sleep(ms: number, signal: AbortSignal) {
  return new Promise<void>(resolve => {
    const timer = setTimeout(done, ms);
    function done() {
      clearTimeout(timer);
      signal.removeEventListener("abort", done);
      resolve();
    }
    signal.addEventListener("abort", done);
  });
}

// 后端快照里若仍有消息缺时间戳（如尚未落盘或远端协议未带时间），优先从本页已有缓存里保留非零时间。
function preserveSnapshotTimestamps(incoming: AcpMessage[], cached: readonly AcpMessage[]) {
  if (!incoming.some(m => !m.createdAt)) return;
  const byId = new Map<string, number>();
  for (const msg of cached) {
    if (msg.createdAt > 0) byId.set(msg.id, msg.createdAt);
  }
  for (const msg of incoming) {
    if (msg.createdAt > 0) continue;
    const hit = byId.get(msg.id);
    if (hit) msg.createdAt = hit;
  }
  if (!incoming.some(m => !m.createdAt)) return;
  if (incoming.length === cached.length && incoming.every((m, idx) => m.role === cached[idx]!.role)) {
    for (let i = 0; i < incoming.length; i += 1) {
      if (!incoming[i]!.createdAt && cached[i]!.createdAt > 0) {
        incoming[i]!.createdAt = cached[i]!.createdAt;
      }
    }
  }
}

// 一段思考后面接上了别的内容（或回合结束）：记下结束时间，界面据此显示思考用时。
function endThinking(msg: AcpMessage | undefined) {
  const last = msg?.parts?.at(-1);
  if (last?.type === "thinking" && last.startedAt && !last.endedAt) last.endedAt = Date.now();
}

// 后台命令可能在主人发了新消息之后才跑完：按 id 在全部消息里从后往前找。
function findToolPart(session: AcpSessionDetail, toolCallId: string) {
  for (let m = session.messages.length - 1; m >= 0; m--) {
    const parts = session.messages[m]?.parts ?? [];
    for (let i = parts.length - 1; i >= 0; i--) {
      const part = parts[i];
      if (part?.type === "tool" && part.tool.toolCallId === toolCallId) return part;
    }
  }
  return undefined;
}

function upsertMessageTool(session: AcpSessionDetail, incoming: AcpToolCall) {
  const part = findToolPart(session, incoming.toolCallId);
  // 总长随输出一起更新：新事件没带就按新输出的长度算，不沿用旧值。
  if (part) part.tool = { ...part.tool, outputLength: undefined, ...incoming };
  else insertCommitted(session, { type: "tool", tool: incoming });
}

type ToolOutputDelta = { toolCallId: string; offset: number; text: string };

// 把输出增量接到工具已有的输出之后，快照里已经有的部分跳过；中间有缺口或没有这个工具时返回 false。
function appendToolOutput(session: AcpSessionDetail, delta: ToolOutputDelta): boolean {
  const tool = findToolPart(session, delta.toolCallId)?.tool;
  if (!tool) return false;
  const length = tool.outputLength ?? tool.output?.length ?? 0;
  if (delta.offset > length) return false;
  const fresh = delta.text.slice(length - delta.offset);
  if (fresh) {
    tool.output = (tool.output ?? "") + fresh;
    tool.outputLength = length + fresh.length;
  }
  return true;
}

// 正式内容插在末尾实时块之前（`dsh` 实时预览，见 acpLive.ts；没有实时块时就是末尾）。
function insertCommitted(session: AcpSessionDetail, part: AcpMessagePart) {
  const msg = assistantTail(session);
  const at = liveRunStart(msg.parts);
  endThinkingBefore(msg.parts, at);
  msg.parts.splice(at, 0, part);
}

function appendAssistantPart(session: AcpSessionDetail, kind: "text" | "thinking", delta: string) {
  const msg = assistantTail(session);
  if (kind === "text") msg.text += delta;
  const last = msg.parts[liveRunStart(msg.parts) - 1];
  if (last && last.type === kind) {
    last.text += delta;
  } else if (kind === "thinking") {
    insertCommitted(session, { type: "thinking", text: delta, startedAt: Date.now() });
  } else {
    insertCommitted(session, { type: "text", text: delta });
  }
}

function appendAssistantRichPart(session: AcpSessionDetail, part: AcpMessagePart) {
  insertCommitted(session, part);
}

type DirectoryLoad = {
  controller: AbortController;
  // 仅记录本次请求发出后的变化。null 表示关闭已确认，不影响后续重开。
  changes: Map<string, Partial<AcpSessionSummary> | null>;
};

type LoadWatch = {
  turn?: "started" | "settled";
  title?: string;
  content: boolean;
  /** 载入途中收到的工具与输出增量：快照可能比它们旧，落地后按原顺序重放，增量按总长核对补上。 */
  tools: (AcpToolCall | ToolOutputDelta)[];
  resync: boolean;
};

// 每个供应商一个会话存储，自己的事件流、会话表与左栏历史。请求都带 vendor。
export function createAcpSessionStore(options: { vendor: AcpVendor; onTurnSettled?: (sessionId: string) => void }) {
  const { vendor } = options;
  const { toast } = useHost();
  const api = createAcpApi(vendor);
  const codexGoals = reactive<Record<string, CodexActionResult["goal"]>>({});
  async function refreshGoal(sessionId: string) {
    if (vendor !== "codex") return;
    const previous = codexGoals[sessionId];
    try {
      const data = await api.codexAction(sessionId, { action: "goal" });
      if (openSessions[sessionId] && previous === codexGoals[sessionId]) codexGoals[sessionId] = data.goal;
    } catch { /* 旧 CLI 可能不提供目标，允许继续普通对话。 */ }
  }
  const label = acpVendorLabels[vendor];
  const kernel = acpKernelOf(vendor);
  const fileKey = (sessionId: string) => acpFileKey(vendor, sessionId);
  const status = ref<AcpStatusResponse | null>(null);
  const loadingStatus = ref(false);
  const authenticating = ref(false);
  const authChallenge = ref<{ authUrl?: string; userCode?: string; verificationUrl?: string } | null>(null);
  const loadingSession = ref(false);
  const streamOnline = ref(false);
  const activeSessionId = ref("");
  // 内核没连上的原因：只认显式建连（`connect = 1`）的结果与检测请求本身失败；轻量探测本来就不建连，不算失败。
  const startError = ref("");

  const sessionsByDirectory = reactive<Record<string, AcpSessionSummary[]>>({});
  const hasMoreByDirectory = reactive<Record<string, boolean>>({});
  const loadedLimitByDirectory = reactive<Record<string, number>>({});
  const tpsMeters = new Map<string, LiveTpsMeter>();
  const tpsSeenTools = new Map<string, Set<string>>();
  const tpsBySession = reactive<Record<string, number | null>>({});

  function meterFor(sessionId: string): LiveTpsMeter {
    let meter = tpsMeters.get(sessionId);
    if (!meter) {
      meter = createLiveTpsMeter({
        onChange: value => {
          tpsBySession[sessionId] = value;
        },
      });
      tpsMeters.set(sessionId, meter);
    }
    return meter;
  }

  function clearMeter(sessionId: string) {
    tpsMeters.get(sessionId)?.reset();
    tpsSeenTools.delete(sessionId);
  }

  function dropMeter(sessionId: string) {
    tpsMeters.get(sessionId)?.reset();
    tpsMeters.delete(sessionId);
    tpsSeenTools.delete(sessionId);
    delete tpsBySession[sessionId];
  }

  function liveTps(sessionId: string | undefined): number | null {
    if (!sessionId) return null;
    return tpsBySession[sessionId] ?? null;
  }
  const loadingMoreByDirectory = reactive<Record<string, boolean>>({});
  const directoryLoads = new Map<string, DirectoryLoad>();
  // 刚经显式刷新/展开从 unknown 建连并拉完列表的目录：短时一次性跳过紧随其后的 authState watch 自动重拉。
  const justLoadedUnknownDirs = new Map<string, number>();
  const unknownListDedupMs = 5_000;
  const openSessions = reactive<Record<string, AcpSessionDetail>>({});
  const runningIds = ref<Set<string>>(new Set());
  // 回合进行中追加的输入与被停止（或出错）的回合，按用户消息 id 记：换上后端快照后仍对得上，界面据此判断没有结果的步骤与子代理是在跑还是停了。
  const turnMarks = reactive(new Map<string, "steered" | "stopped">());
  // 回合已结束，但 agy 还有后台命令在跑或自己在接着输出的会话。
  const backgroundIds = ref<Set<string>>(new Set());
  const draftIds = ref<Set<string>>(new Set());

  let controller: AbortController | undefined;
  let backoff = 500;
  let started = false;
  let stopAfterClose = false;
  let pendingCreations = 0;

  // 事件流每次（重）连上加一。本页缓存的会话记下最后一次与后端对齐时的值：相同说明此后它的事件一条不落，内容以本页为准。
  let streamEpoch = 0;
  const syncedEpoch = new Map<string, number>();
  // 同一会话共用一份在途详情及事件记录，关闭时一起失效。
  const loads = new Map<string, { task: Promise<AcpSessionDetail | null>; watch: LoadWatch }>();
  // 通过请求 ID 判断超时前是否已收到同一会话的开始事件。
  const pendingPrompts = new Map<string, string>();
  // 流式途中拍的快照可能缺几段增量：这一回合结束后再对齐一次。
  const resyncAfterTurn = new Set<string>();
  // 每次切换选中的会话加一：只有最后一次选择决定显示哪个会话、是否显示载入中。
  let selection = 0;

  // 供应商能力（`steering` 为 false 时回合中发送进入排队）；按状态里的 `vendorFeatures`，缺省当 `agy` 全有。
  const features = computed(() => resolveVendorFeatures(status.value));
  // 排队：每个会话一条队列，存在本 store 里，回合结束后即使主人已切到别的会话也照常发出。
  const queues = reactive<Record<string, AcpQueuedPrompt[]>>({});
  const queuePauses = reactive<Record<string, AcpQueuePause | undefined>>({});
  const draining = new Set<string>();
  // 上一条是排队自动发出的会话：它出错就暂停排队，避免同一个错误把整个队列逐条打出去。
  const autoSent = new Set<string>();
  // 排队消息的发送请求还没返回时回合就结束了：请求返回后要再出一次队，免得队列卡住。
  const settledWhileDraining = new Set<string>();
  // 打开模型弹层时触发的目录重算在途；记住的模型已经套用过的会话（不重复覆盖主人之后的手动选择）。
  const refreshingCatalog = ref(false);
  const memoryApplied = new Set<string>();
  const memoryApplying = new Set<string>();

  // 探测到本机有这个供应商（可用，或已找到可执行文件，或主人手填了路径）：顶栏据此决定是否显示它的内核段。
  const detected = computed(() => Boolean(
    status.value && (status.value.available || status.value.binaryPath || status.value.configuredPath),
  ));
  // 探测到的版本不在支持表内（`dsh`）：后端拒绝启动，界面落到版本引导卡。状态里的版本校验为准；
  // 状态里没有时，以后端 409 `DSH_VERSION_UNSUPPORTED` 拒绝过为准。
  const versionRejected = ref(false);
  const versionBlocked = computed(() => {
    const check = status.value?.versionCheck;
    return check ? !check.supported : versionRejected.value;
  });

  const activeSession = computed<AcpSessionDetail | null>(() =>
    activeSessionId.value ? (openSessions[activeSessionId.value] ?? null) : null,
  );

  // 回合进行中或后台仍在运行：左栏照样标出运行中，离开与重启 agy 前照样提醒。
  const busyIds = computed<string[]>(() => Array.from(new Set([...runningIds.value, ...backgroundIds.value])));
  const runningFileKeys = computed<string[]>(() => busyIds.value.map(fileKey));
  // 离开页面或更新前要提醒的未完事项（个数）。已删除会话留下的草稿不算。
  const unfinished = computed(() => ({
    running: runningIds.value.size,
    background: backgroundIds.value.size,
    queued: Object.values(queues).reduce((sum, list) => sum + list.length, 0),
    drafts: acpDraftSessions(vendor).filter(id => !id || id in openSessions
      || Object.values(sessionsByDirectory).some(list => list.some(item => item.sessionId === id))).length,
  }));

  function markDraft(sessionId: string, draft: boolean) {
    if (draftIds.value.has(sessionId) === draft) return;
    const next = new Set(draftIds.value);
    if (draft) next.add(sessionId);
    else next.delete(sessionId);
    draftIds.value = next;
  }

  function isDraft(sessionId: string): boolean {
    return draftIds.value.has(sessionId);
  }

  /** 记下最近一个回合被停止或出错。 */
  function markStopped(detail: AcpSessionDetail) {
    const head = detail.messages.findLast(item => item.role === "user" && turnMarks.get(item.id) !== "steered");
    if (head) turnMarks.set(head.id, "stopped");
  }

  function noteListChange(sessionId: string, change: Partial<AcpSessionSummary> | null) {
    for (const { changes } of directoryLoads.values()) {
      const previous = changes.get(sessionId);
      if (previous !== null) changes.set(sessionId, change && { ...previous, ...change });
    }
  }

  function markRunning(sessionId: string, active: boolean, recordChange = true) {
    if (recordChange) noteListChange(sessionId, { running: active });
    if (runningIds.value.has(sessionId) !== active) {
      const next = new Set(runningIds.value);
      if (active) next.add(sessionId);
      else next.delete(sessionId);
      runningIds.value = next;
    }
    const detail = openSessions[sessionId];
    if (detail) detail.running = active;
    for (const list of Object.values(sessionsByDirectory)) {
      const target = list.find(item => item.sessionId === sessionId);
      if (target) target.running = active;
    }
  }

  // 后台运行结束（命令跑完、agy 说完或被停止）：像回合结束一样收起思考并刷新右栏 Git 状态。
  function markBackground(
    sessionId: string,
    active: boolean,
    opts: { notify?: boolean; recordChange?: boolean } = {},
  ) {
    const { notify = true, recordChange = true } = opts;
    if (recordChange) noteListChange(sessionId, { background: active });
    const was = backgroundIds.value.has(sessionId);
    const detail = openSessions[sessionId];
    if (detail) detail.background = active;
    for (const list of Object.values(sessionsByDirectory)) {
      const target = list.find(item => item.sessionId === sessionId);
      if (target) target.background = active;
    }
    if (was === active) return;
    const next = new Set(backgroundIds.value);
    if (active) next.add(sessionId);
    else next.delete(sessionId);
    backgroundIds.value = next;
    if (!active) {
      if (detail) endThinking(detail.messages.at(-1));
      if (notify) options.onTurnSettled?.(sessionId);
    }
  }

  function watchLoad(event: AcpStreamEvent) {
    const sessionId = "sessionId" in event ? event.sessionId : undefined;
    const watch = sessionId ? loads.get(sessionId)?.watch : undefined;
    if (!watch) return;
    if (event.type === "acp.turn.start") watch.turn = "started";
    else if (event.type === "acp.turn.done" || event.type === "acp.turn.error") watch.turn = "settled";
    else if (event.type === "acp.session.updated" && event.title !== undefined) watch.title = event.title;
    else if (event.type === "acp.turn.toolOutput") watch.tools.push({ toolCallId: event.toolCallId, offset: event.offset, text: event.delta });
    else if (
      event.type === "acp.turn.text" || event.type === "acp.turn.thinking" || event.type === "acp.turn.tool" || event.type === "acp.turn.part"
      || event.type === "acp.live.delta" || event.type === "acp.live.commit" || event.type === "acp.live.drop"
    ) {
      watch.content = true;
      if (event.type === "acp.turn.tool") watch.tools.push(event.tool);
    }
  }

  function afterTurn(sessionId: string) {
    if (!resyncAfterTurn.delete(sessionId)) return;
    const detail = openSessions[sessionId];
    if (detail?.directory) void loadSession(detail.directory, sessionId, { force: true, quiet: true });
  }

  // 事件流连上（含首连前已有运行中会话或断线重连）：未连上或断开期间的事件可能漏收，正在运行的会话可能早已结束或
  // 缺了几段回复，立即与后端对齐；其余缓存的同步标记已过期，打开时再对齐。
  function resyncAfterReconnect() {
    const dirsToRefresh = new Set<string>();
    for (const sessionId of busyIds.value) {
      if (syncedEpoch.get(sessionId) === streamEpoch) continue;
      const detail = openSessions[sessionId];
      if (detail?.directory) {
        if (sessionId === activeSessionId.value) void openSession(detail.directory, sessionId, { force: true, quiet: true });
        else void loadSession(detail.directory, sessionId, { force: true, quiet: true });
        continue;
      }
      for (const [dir, list] of Object.entries(sessionsByDirectory)) {
        if (list.some(item => item.sessionId === sessionId)) dirsToRefresh.add(dir);
      }
    }
    for (const dir of dirsToRefresh) {
      void loadDirectorySessions(dir);
    }
  }

  // 高频流式增量按帧合并写入响应式会话（避免每 token 触发整条消息列表重算）；
  // 任何非增量事件（工具、回合结束、快照对齐、关闭）前同步 flush，保证严格先后顺序与零丢字。
  type PendingDelta = { kind: "text" | "thinking"; text: string } | ({ kind: "tool" } & ToolOutputDelta);
  const pendingDeltas = new Map<string, PendingDelta[]>();
  let deltaFlushHandle: number | ReturnType<typeof setTimeout> | undefined;
  let deltaFlushUsesRaf = false;

  function cancelDeltaFlush() {
    if (deltaFlushHandle === undefined) return;
    if (deltaFlushUsesRaf && typeof globalThis.cancelAnimationFrame === "function") {
      globalThis.cancelAnimationFrame(deltaFlushHandle as number);
    } else {
      clearTimeout(deltaFlushHandle as ReturnType<typeof setTimeout>);
    }
    deltaFlushHandle = undefined;
    deltaFlushUsesRaf = false;
  }

  function applyDeltas(sessionId: string, queue: readonly PendingDelta[]) {
    const detail = openSessions[sessionId];
    if (!detail) return;
    let gap = false;
    for (const item of queue) {
      if (item.kind !== "tool") appendAssistantPart(detail, item.kind, item.text);
      else if (!appendToolOutput(detail, item)) gap = true;
    }
    // 工具输出接不上：漏收过事件，向后端重取会话。已经在载入时等它落地，途中的增量都记着。
    if (gap && detail.directory && !loads.has(sessionId)) void loadSession(detail.directory, sessionId, { force: true, quiet: true });
  }

  function flushPendingDeltas(sessionId?: string) {
    if (sessionId) {
      const queue = pendingDeltas.get(sessionId);
      if (!queue?.length) return;
      pendingDeltas.delete(sessionId);
      applyDeltas(sessionId, queue);
      return;
    }
    cancelDeltaFlush();
    if (!pendingDeltas.size) return;
    const snapshot = Array.from(pendingDeltas.entries());
    pendingDeltas.clear();
    for (const [sid, queue] of snapshot) applyDeltas(sid, queue);
  }

  function enqueueDelta(sessionId: string, delta: PendingDelta) {
    if (!delta.text) return;
    let queue = pendingDeltas.get(sessionId);
    if (!queue) {
      queue = [];
      pendingDeltas.set(sessionId, queue);
    }
    const last = queue[queue.length - 1];
    const joins = last?.kind === "tool" && delta.kind === "tool"
      ? last.toolCallId === delta.toolCallId && last.offset + last.text.length === delta.offset
      : last?.kind === delta.kind;
    if (last && joins) last.text += delta.text;
    else queue.push(delta);
    if (deltaFlushHandle !== undefined) return;
    if (typeof globalThis.requestAnimationFrame === "function") {
      deltaFlushUsesRaf = true;
      deltaFlushHandle = globalThis.requestAnimationFrame(() => {
        deltaFlushHandle = undefined;
        deltaFlushUsesRaf = false;
        flushPendingDeltas();
      });
    } else {
      deltaFlushUsesRaf = false;
      deltaFlushHandle = setTimeout(() => {
        deltaFlushHandle = undefined;
        flushPendingDeltas();
      }, 16);
    }
  }

  function applyEvent(raw: unknown) {
    if (!raw || typeof raw !== "object") return;
    const event = raw as AcpStreamEvent;
    watchLoad(event);
    switch (event.type) {
      case "hello":
        streamOnline.value = true;
        backoff = 500;
        streamEpoch += 1;
        if (busyIds.value.length > 0) resyncAfterReconnect();
        return;
      case "acp.status":
        status.value = event.status;
        if (event.status.connected && event.status.authState !== "unknown") startError.value = "";
        if (event.status.authState === "authenticated" && (vendor !== "codex" || event.status.capabilities?.logout)) {
          authChallenge.value = null;
        }
        return;
      case "acp.session.updated": {
        flushPendingDeltas(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail) {
          if (event.title !== undefined) detail.title = event.title;
          if (event.configOptions !== undefined) detail.configOptions = event.configOptions;
          if (event.commands !== undefined) detail.commands = event.commands;
          if (event.usage !== undefined) detail.usage = event.usage;
          if (event.contextUsage !== undefined) detail.contextUsage = event.contextUsage;
          if (event.plan !== undefined) detail.plan = event.plan;
          if (event.focus !== undefined) detail.focus = event.focus || undefined;
          if (event.router !== undefined) detail.router = event.router;
          if (event.browserSessionId !== undefined) detail.browserSessionId = event.browserSessionId || undefined;
          // 草稿会话建好时配置选项可能异步到达：推过来后再补套本工程记住的模型与强度（dsh / agy 均支持）。
          if (event.configOptions !== undefined && isDraft(event.sessionId) && !detail.messages.length) {
            void applyRememberedChoice(event.sessionId);
          }
        }
        if (event.title !== undefined) {
          const updatedAt = new Date().toISOString();
          noteListChange(event.sessionId, { title: event.title, updatedAt });
          for (const list of Object.values(sessionsByDirectory)) {
            const target = list.find(item => item.sessionId === event.sessionId);
            if (target) {
              target.title = event.title;
              target.updatedAt = updatedAt;
            }
          }
        }
        if (event.running !== undefined) {
          markRunning(event.sessionId, event.running);
        }
        if (event.background !== undefined) {
          markBackground(event.sessionId, event.background);
        }
        if (
          (event.running !== undefined || event.background !== undefined)
          && !runningIds.value.has(event.sessionId)
          && !backgroundIds.value.has(event.sessionId)
        ) {
          clearMeter(event.sessionId);
        }
        return;
      }
      case "acp.codex.goal":
        if (vendor === "codex" && openSessions[event.sessionId]) codexGoals[event.sessionId] = event.goal;
        return;
      case "acp.turn.start": {
        if (event.promptId && pendingPrompts.get(event.promptId) === event.sessionId) {
          pendingPrompts.delete(event.promptId);
        }
        flushPendingDeltas(event.sessionId);
        markDraft(event.sessionId, false);
        clearMeter(event.sessionId);
        meterFor(event.sessionId).noteStepStart();
        const detail = openSessions[event.sessionId];
        const exists = detail?.messages.some(m => m.id === event.userMessage?.id);
        if (event.userMessage && !exists && runningIds.value.has(event.sessionId)) turnMarks.set(event.userMessage.id, "steered");
        if (detail) {
          detail.stopReason = undefined;
          detail.focus = undefined;
        }
        if (detail && event.userMessage) {
          if (!exists) {
            detail.messages.push({
              ...event.userMessage,
              createdAt: event.userMessage.createdAt || Date.now(),
            });
          }
          if (detail.directory) {
            const list = sessionsByDirectory[detail.directory] ?? [];
            if (!list.some(item => item.sessionId === detail.sessionId)) {
              sessionsByDirectory[detail.directory] = [
                {
                  sessionId: detail.sessionId,
                  cwd: detail.directory,
                  title: detail.title || event.userMessage.text.slice(0, 48) || `${label} 对话`,
                  updatedAt: new Date().toISOString(),
                  running: true,
                  background: false,
                },
                ...list,
              ];
            }
          }
        }
        markRunning(event.sessionId, true);
        return;
      }
      case "acp.turn.text": {
        if (openSessions[event.sessionId]) enqueueDelta(event.sessionId, { kind: "text", text: event.delta });
        if (event.delta) meterFor(event.sessionId).pushText(event.delta);
        return;
      }
      case "acp.turn.thinking": {
        if (openSessions[event.sessionId]) enqueueDelta(event.sessionId, { kind: "thinking", text: event.delta });
        if (event.delta) meterFor(event.sessionId).pushText(event.delta);
        return;
      }
      case "acp.turn.toolOutput":
        if (openSessions[event.sessionId]) {
          enqueueDelta(event.sessionId, { kind: "tool", toolCallId: event.toolCallId, offset: event.offset, text: event.delta });
        }
        return;
      case "acp.turn.part": {
        flushPendingDeltas(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail) appendAssistantRichPart(detail, event.part);
        return;
      }
      case "acp.live.delta": {
        flushPendingDeltas(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail) applyLiveDelta(detail, event);
        if (event.delta) meterFor(event.sessionId).pushText(event.delta);
        // 参数已逐段计入速率：工具调用到达时不再按参数估算一次。
        if (event.kind === "tool" && event.toolCallId) {
          let seen = tpsSeenTools.get(event.sessionId);
          if (!seen) {
            seen = new Set<string>();
            tpsSeenTools.set(event.sessionId, seen);
          }
          seen.add(event.toolCallId);
        }
        return;
      }
      case "acp.live.commit": {
        flushPendingDeltas(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail) commitLive(detail, event.attempt, event.block);
        return;
      }
      case "acp.live.drop": {
        flushPendingDeltas(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail) dropLive(detail, event.attempt);
        return;
      }
      case "acp.turn.tool": {
        flushPendingDeltas(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail) {
          upsertMessageTool(detail, event.tool);
          const steps = planEntriesFromTool(event.tool);
          if (steps.length) detail.plan = steps;
          const focus = focusFromTool(event.tool);
          if (focus) detail.focus = focus;
        }
        const meter = meterFor(event.sessionId);
        const state = toolState(event.tool.status);
        if (state === "pending" || state === "running") {
          let seen = tpsSeenTools.get(event.sessionId);
          if (!seen) {
            seen = new Set<string>();
            tpsSeenTools.set(event.sessionId, seen);
          }
          if (!seen.has(event.tool.toolCallId)) {
            seen.add(event.tool.toolCallId);
            const argTokens = estimateJsonTokens(event.tool.args)
              + (event.tool.diffs?.reduce((sum, diff) => sum + estimateTokens(diff.newText), 0) ?? 0);
            if (argTokens >= 8) meter.recordStepFallback(argTokens);
          }
          meter.pause();
        } else {
          meter.noteStepStart();
        }
        return;
      }
      case "acp.turn.done": {
        flushPendingDeltas(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail && event.usage) detail.usage = event.usage;
        if (detail) {
          detail.stopReason = event.stopReason;
          detail.focus = undefined;
          if (event.stopReason === "cancelled") markStopped(detail);
          const lastMsg = detail.messages.at(-1);
          endThinking(lastMsg);
          if (lastMsg?.role === "assistant") lastMsg.createdAt = Date.now();
        }
        markRunning(event.sessionId, false);
        if (!backgroundIds.value.has(event.sessionId)) clearMeter(event.sessionId);
        if (event.stopReason !== "cancelled") {
          tryUseHost()?.notifyAttention?.({
            kind: "done",
            title: `${label} 已完成回复`,
            body: detail?.title,
            dedupeKey: `acpDone:${vendor}:${event.sessionId}`,
          });
        }
        options.onTurnSettled?.(event.sessionId);
        afterTurn(event.sessionId);
        autoSent.delete(event.sessionId);
        if (event.stopReason === "cancelled" && queues[event.sessionId]?.length) queuePauses[event.sessionId] ??= "stopped";
        if (draining.has(event.sessionId)) settledWhileDraining.add(event.sessionId);
        void drainQueue(event.sessionId);
        return;
      }
      case "acp.turn.error": {
        flushPendingDeltas(event.sessionId);
        markRunning(event.sessionId, false);
        clearMeter(event.sessionId);
        const detail = openSessions[event.sessionId];
        if (detail) {
          markStopped(detail);
          endThinking(detail.messages.at(-1));
          detail.messages.push({
            id: crypto.randomUUID(),
            role: "assistant",
            text: `请求失败：${event.message}`,
            parts: [{ type: "text", text: `请求失败：${event.message}` }],
            createdAt: Date.now(),
          });
        }
        if (event.code === "ACP_AUTH_REQUIRED" && status.value) {
          status.value = { ...status.value, authState: "authRequired" };
        }
        toast.error(event.message);
        afterTurn(event.sessionId);
        if (autoSent.delete(event.sessionId) && queues[event.sessionId]?.length) queuePauses[event.sessionId] ??= "error";
        if (draining.has(event.sessionId)) settledWhileDraining.add(event.sessionId);
        void drainQueue(event.sessionId);
        return;
      }
      case "acp.permission.requested": {
        meterFor(event.permission.sessionId).pause();
        const detail = openSessions[event.permission.sessionId];
        if (detail && !detail.pendingPermissions.some(p => p.requestId === event.permission.requestId)) {
          detail.pendingPermissions.push(event.permission);
        }
        tryUseHost()?.notifyAttention?.({
          kind: "approval",
          title: `${label} 请求授权`,
          body: event.permission.title,
          dedupeKey: `acpPerm:${vendor}:${event.permission.requestId}`,
        });
        return;
      }
      case "acp.permission.resolved": {
        meterFor(event.sessionId).noteStepStart();
        const detail = openSessions[event.sessionId];
        if (detail) {
          detail.pendingPermissions = detail.pendingPermissions.filter(p => p.requestId !== event.requestId);
        }
        return;
      }
      case "acp.elicit.requested": {
        meterFor(event.elicit.sessionId).pause();
        const detail = openSessions[event.elicit.sessionId];
        if (detail && !detail.pendingElicitations.some(e => e.requestId === event.elicit.requestId)) {
          detail.pendingElicitations.push(event.elicit);
        }
        tryUseHost()?.notifyAttention?.({
          kind: "ask",
          title: `${label} 向你提问`,
          body: event.elicit.message,
          dedupeKey: `acpElicit:${vendor}:${event.elicit.requestId}`,
        });
        return;
      }
      case "acp.elicit.resolved": {
        meterFor(event.sessionId).noteStepStart();
        const detail = openSessions[event.sessionId];
        if (detail) {
          detail.pendingElicitations = detail.pendingElicitations.filter(e => e.requestId !== event.requestId);
        }
        return;
      }
    }
  }

  async function runStreamLoop(signal: AbortSignal) {
    while (!signal.aborted) {
      try {
        await api.streamAcpEvents(event => {
          if (!signal.aborted) applyEvent(event);
        }, signal);
      } catch {
        // 断线自动指数退避重连
      }
      if (signal.aborted) break;
      streamOnline.value = false;
      await sleep(backoff, signal);
      backoff = Math.min(reconnectMaxMs, backoff * 2);
    }
  }

  function start() {
    if (started) return;
    started = true;
    controller = new AbortController();
    void runStreamLoop(controller.signal);
  }

  function stop() {
    flushPendingDeltas();
    controller?.abort();
    controller = undefined;
    started = false;
    stopAfterClose = false;
    streamOnline.value = false;
  }

  function hasActiveSessions(): boolean {
    return Object.keys(openSessions).length > 0 || runningIds.value.size > 0 || backgroundIds.value.size > 0;
  }

  // 关闭最后一个会话时，等在途详情、补载和新建都完成后再判断是否仍需事件流。
  function finishPendingStop() {
    if (!stopAfterClose || loads.size || pendingCreations) return;
    stopAfterClose = false;
    if (!hasActiveSessions()) stop();
  }

  // 后端以 409 `DSH_VERSION_UNSUPPORTED` 拒绝启动：记下并重取状态，返回是否属于这种错误（调用方不再另行提示）。
  async function handleVersionRejected(error: unknown): Promise<boolean> {
    if ((error as { code?: string } | null)?.code !== "DSH_VERSION_UNSUPPORTED") return false;
    versionRejected.value = true;
    await refreshStatus(false);
    return true;
  }

  // 建连后的状态：没连上，或连上了却查不出登录状态，且后端给了原因，都算失败；未登录走登录卡。
  function noteStartResult(res: AcpStatusResponse) {
    const loginNeeded = res.authState === "authRequired" && res.errorCode === "ACP_AUTH_REQUIRED";
    const failed = res.available && !loginNeeded && (!res.connected || res.authState === "unknown");
    startError.value = failed ? res.error ?? "" : "";
  }

  // 新建或打开会话时内核没拉起来：同样落到失败卡。别的工程还连着时只提示，不挡住它们的会话。
  function noteStartFailure(error: unknown): boolean {
    const { code, message } = (error ?? {}) as { code?: string; message?: string };
    if (!code || !startFailureCodes.has(code) || status.value?.connected) return false;
    startError.value = message || `启动 ${label} 失败`;
    return true;
  }

  async function refreshStatus(connect = true): Promise<AcpStatusResponse | null> {
    loadingStatus.value = true;
    try {
      const res = await api.fetchAcpStatus(connect);
      if (connect) noteStartResult(res);
      else if (!status.value || res.connected) startError.value = "";
      status.value = res;
      // 仅在显式连接、后端已连上或存在打开/运行中的 ACP 会话时才建立事件流，避免仅探测可用性就常驻占用 HTTP/1.1 槽位。
      if (res.available && (connect || res.connected || hasActiveSessions())) start();
      return res;
    } catch (error) {
      if (!status.value || (connect && !status.value.connected)) {
        startError.value = (error instanceof Error && error.message) || `检测 ${label} 状态失败`;
      }
      return null;
    } finally {
      loadingStatus.value = false;
    }
  }

  // quiet：只是顺手记住偏好（如盾牌里选的权限预设），不提示成功、也不让设置入口进入忙碌态。
  async function saveSettings(patch: AcpSettingsUpdateRequest, opts: { quiet?: boolean } = {}) {
    if (!opts.quiet) loadingStatus.value = true;
    try {
      const res = await api.updateAcpSettings(patch);
      noteStartResult(res);
      status.value = res;
      if (!opts.quiet) toast.success(`已更新 ${label} 设置`);
      return res;
    } catch (error) {
      toast.error(error instanceof Error ? error.message : `保存 ${label} 设置失败`);
      return null;
    } finally {
      if (!opts.quiet) loadingStatus.value = false;
    }
  }

  async function authenticate(methodId: string) {
    authenticating.value = true;
    try {
      const res = await api.triggerAcpAuth(methodId);
      status.value = res.status;
      if (res.authUrl || res.userCode || res.verificationUrl) {
        authChallenge.value = {
          authUrl: res.authUrl,
          userCode: res.userCode,
          verificationUrl: res.verificationUrl,
        };
        const urlToOpen = res.authUrl || res.verificationUrl;
        if (urlToOpen) {
          void useHost().remote.openExternal(urlToOpen).catch(() => undefined);
        }
        toast.info(res.userCode ? `已生成登录设备码 ${res.userCode}，请在浏览器完成授权` : `已在浏览器打开 ${label} 登录页面，完成后将自动同步状态`);
        return false;
      }
      authChallenge.value = null;
      if (res.ok) toast.success(`${label} 账号登录成功`);
      else toast.warning("登录尚未完成，请检查浏览器或终端提示");
      return res.ok;
    } catch (error) {
      toast.error(error instanceof Error ? error.message : `${label} 登录失败`);
      return false;
    } finally {
      authenticating.value = false;
    }
  }

  async function logout() {
    authenticating.value = true;
    try {
      const next = await api.logoutAcp();
      status.value = next;
      authChallenge.value = null;
      toast.success(`已退出 ${label} 账号`);
      return true;
    } catch (error) {
      toast.error(error instanceof Error ? error.message : `退出 ${label} 账号失败`);
      return false;
    } finally {
      authenticating.value = false;
    }
  }

  function mergeDirectorySessions(directory: string, sessions: AcpSessionSummary[], load: DirectoryLoad) {
    const returned = new Set<string>();
    const rows: AcpSessionSummary[] = [];
    for (const item of sessions) {
      const id = item.sessionId;
      const change = load.changes.get(id);
      if (change === null) continue;
      if (change) Object.assign(item, change);
      markRunning(id, Boolean(item.running), false);
      markBackground(id, Boolean(item.background), { notify: false, recordChange: false });
      returned.add(id);
      rows.push(item);
    }
    // 回合开始、分叉等事件可能先于旧列表落地。仅补入本工程里尚未返回的条目。
    const previous = sessionsByDirectory[directory] ?? [];
    const extras: AcpSessionSummary[] = [];
    for (const id of new Set([...busyIds.value, ...load.changes.keys()])) {
      if (returned.has(id)) continue;
      const prev = previous.find(item => item.sessionId === id);
      // 关闭后只能保留用户重开并重新发言产生的新条目，不能凭迟到的忙碌事件补回。
      if (load.changes.get(id) === null) {
        if (prev) extras.push(prev);
        continue;
      }
      const running = runningIds.value.has(id);
      const background = backgroundIds.value.has(id);
      if (prev) {
        extras.push({ ...prev, running, background });
      } else if (running || background) {
        const detail = openSessions[id];
        if (detail?.directory !== directory) continue;
        extras.push({
          sessionId: id, cwd: directory, title: detail.title || `${label} 对话`,
          updatedAt: new Date().toISOString(), running, background,
        });
      }
    }
    return extras.length ? [...extras, ...rows] : rows;
  }

  async function loadDirectorySessions(
    directory: string,
    options: { limit?: number; expand?: boolean; force?: boolean; allowUnknown?: boolean } = {},
  ) {
    if (!directory) return;
    if (!status.value?.available || versionBlocked.value || status.value.authState === "authRequired") return;
    if (status.value.authState !== "authenticated" && !options.allowUnknown) return;
    if (options.allowUnknown) {
      justLoadedUnknownDirs.delete(directory);
    } else {
      const loadedAt = justLoadedUnknownDirs.get(directory);
      if (loadedAt !== undefined) {
        justLoadedUnknownDirs.delete(directory);
        if (Date.now() - loadedAt < unknownListDedupMs) return;
      }
    }
    // 普通刷新如果接手了尚未完成的展开，也要接手它的条数和加载状态。
    const expanding = options.expand || loadingMoreByDirectory[directory];
    const limit = expanding
      ? acpExpandedHistoryLimit
      : (options.limit ?? loadedLimitByDirectory[directory] ?? acpDefaultHistoryLimit);
    if (options.expand && !options.force && (loadedLimitByDirectory[directory] ?? 0) >= limit) return;
    const wasUnknown = status.value.authState === "unknown";
    const load: DirectoryLoad = { controller: new AbortController(), changes: new Map() };
    directoryLoads.get(directory)?.controller.abort();
    directoryLoads.set(directory, load);
    if (expanding) loadingMoreByDirectory[directory] = true;
    try {
      const res = await api.listAcpSessions(directory, limit, load.controller.signal);
      if (directoryLoads.get(directory) !== load) return;
      const rows = mergeDirectorySessions(directory, res.sessions, load);
      sessionsByDirectory[directory] = rows;
      hasMoreByDirectory[directory] = Boolean(res.hasMore);
      loadedLimitByDirectory[directory] = limit;
      if (wasUnknown || status.value?.authState === "unknown") {
        justLoadedUnknownDirs.set(directory, Date.now());
        if (status.value && status.value.authState === "unknown") {
          status.value = { ...status.value, authState: "authenticated", connected: true };
        }
        start();
        void refreshStatus(false);
      } else if (rows.some(item => item.running || item.background)) {
        start();
      }
    } catch (error) {
      if (directoryLoads.get(directory) !== load) return;
      // 未安装、未登录或版本不受支持时静默保持空列表，不打扰 codacli 正常体验
      if ((error as { code?: string } | null)?.code === "ACP_AUTH_REQUIRED" && status.value) {
        status.value = { ...status.value, authState: "authRequired" };
        void refreshStatus(true);
      }
      void handleVersionRejected(error);
      if (!(directory in sessionsByDirectory)) sessionsByDirectory[directory] = [];
    } finally {
      if (directoryLoads.get(directory) === load) {
        directoryLoads.delete(directory);
        if (expanding) loadingMoreByDirectory[directory] = false;
      }
    }
  }

  function hasMoreForDirectory(directory: string): boolean {
    return Boolean(hasMoreByDirectory[directory]);
  }

  async function createSession(directory: string): Promise<AcpSessionDetail | null> {
    // 刚建连失败时界面已停在失败卡，不再拉起一次。
    if (startError.value) return null;
    start();
    pendingCreations++;
    const mine = ++selection;
    loadingSession.value = true;
    try {
      const detail = await api.createAcpSession(directory);
      openSessions[detail.sessionId] = detail;
      if (streamOnline.value) syncedEpoch.set(detail.sessionId, streamEpoch);
      markDraft(detail.sessionId, true);
      if (mine === selection) activeSessionId.value = detail.sessionId;
      if (!status.value?.connected) void refreshStatus(false);
      // 新会话建好后先切到本工程上次选的模型与强度，再让主人发首条提示词。
      await applyRememberedChoice(detail.sessionId);
      return detail;
    } catch (error) {
      const err = error as { code?: string; message?: string };
      if (err?.code === "ACP_AUTH_REQUIRED") {
        await refreshStatus(true);
      } else if (!noteStartFailure(error) && !(await handleVersionRejected(error))) {
        toast.error(err?.message || `创建 ${label} 会话失败`);
      }
      return null;
    } finally {
      if (mine === selection) loadingSession.value = false;
      pendingCreations--;
      finishPendingStop();
    }
  }

  // 后端快照落到本页。本页一直在收这个会话的事件（缓存同步标记与当前事件流一致、请求途中没重连）时，消息、运行态与
  // 待处理卡片以本页为准，只换上快照带来的配置项、命令与额度；否则换成快照，并按途中收到的事件纠正：途中回合结束了，
  // 快照可能还停在运行中、缺结尾，改为已结束并马上再对齐；途中开始了新回合、流式途中拍的快照或请求时事件流还没连上，
  // 回合结束后再对齐一次。
  function applySnapshot(
    detail: AcpSessionDetail,
    epoch: number,
    force: boolean,
    watch: LoadWatch,
  ): { detail: AcpSessionDetail; resync: boolean } {
    const sessionId = detail.sessionId;
    flushPendingDeltas(sessionId);
    if (watch.title !== undefined) detail.title = watch.title;
    else if (!detail.title) {
      const summary = sessionsByDirectory[detail.directory]?.find(item => item.sessionId === sessionId);
      if (summary?.title) detail.title = summary.title;
    }
    const intact = streamOnline.value && epoch === streamEpoch;
    const cached = openSessions[sessionId];
    if (cached && !cached.codexWriterBusy && !detail.codexWriterBusy && !force && intact && syncedEpoch.get(sessionId) === streamEpoch) {
      if (detail.configOptions.length) cached.configOptions = detail.configOptions;
      if (detail.commands.length) cached.commands = detail.commands;
      if (detail.tier) cached.tier = detail.tier;
      if (detail.usage) cached.usage = detail.usage;
      if (detail.contextUsage) cached.contextUsage = detail.contextUsage;
      if (detail.plan?.length) cached.plan = detail.plan;
      if (detail.focus) cached.focus = detail.focus;
      if (detail.router) cached.router = detail.router;
      if (detail.browserSessionId !== undefined) cached.browserSessionId = detail.browserSessionId || undefined;
      if (detail.stopReason && !cached.stopReason) cached.stopReason = detail.stopReason;
      if (!cached.title && detail.title) cached.title = detail.title;
      return { detail: cached, resync: false };
    }
    if (cached && detail.messages.length && cached.messages.length) {
      preserveSnapshotTimestamps(detail.messages, cached.messages);
    }
    forgetLive(sessionId);
    attachLiveTail(detail);
    openSessions[sessionId] = detail;
    if (intact) syncedEpoch.set(sessionId, streamEpoch);
    else syncedEpoch.delete(sessionId);
    let running = detail.running;
    let resync = false;
    if (watch.turn === "settled") {
      running = false;
      resync = true;
    } else if (watch.turn === "started") {
      running = true;
      resyncAfterTurn.add(sessionId);
    } else if ((watch.content || !intact) && running) {
      resyncAfterTurn.add(sessionId);
    }
    if (!running && (detail.stopReason === "cancelled" || detail.stopReason === "error")) markStopped(detail);
    markRunning(sessionId, running);
    markBackground(sessionId, Boolean(detail.background));
    // 已载入完毕且无任何可读消息的非运行态非草稿会话，立即从左栏列表剔除。
    if (!running && !detail.background && detail.messages.length === 0 && !isDraft(sessionId)) {
      for (const [dir, list] of Object.entries(sessionsByDirectory)) {
        if (list.some(item => item.sessionId === sessionId)) {
          sessionsByDirectory[dir] = list.filter(item => item.sessionId !== sessionId);
        }
      }
    }
    return { detail, resync };
  }

  // 向后端载入会话（后端确认 agy 里已载入，没载入时回放历史）并把快照落到本页；不改变选中的会话。
  function loadSession(
    directory: string,
    sessionId: string,
    opts: { force?: boolean; quiet?: boolean } = {},
  ): Promise<AcpSessionDetail | null> {
    const pending = loads.get(sessionId);
    if (pending) {
      if (opts.force) pending.watch.resync = true;
      return pending.task;
    }
    const epoch = streamEpoch;
    const watch: LoadWatch = { content: false, tools: [], resync: false };
    const current = () => loads.get(sessionId)?.watch === watch;
    const task = (async () => {
      try {
        const detail = await api.openAcpSession(directory, sessionId, "load");
        if (!current()) return null;
        startError.value = "";
        const applied = applySnapshot(detail, epoch, Boolean(opts.force), watch);
        // 沿用本页已有会话时，途中的事件已经实时写入，不再重放。
        const live = openSessions[sessionId];
        if (live && applied.detail === detail) {
          for (const item of watch.tools) {
            if (!("offset" in item)) upsertMessageTool(live, item);
            else if (!appendToolOutput(live, item)) watch.resync = true;
          }
        }
        if (applied.resync) watch.resync = true;
        if (!status.value || !status.value.connected) void refreshStatus(false);
        return applied.detail;
      } catch (error) {
        if (!current()) return null;
        const err = error as { code?: string; message?: string };
        if (err?.code === "ACP_AUTH_REQUIRED") {
          await refreshStatus(true);
        } else if (!noteStartFailure(error) && !(await handleVersionRejected(error)) && current() && !opts.quiet) {
          toast.error(err?.message || `打开 ${label} 会话失败`);
        }
        return null;
      }
    })();
    loads.set(sessionId, { task, watch });
    void task.finally(() => {
      if (!current()) return;
      loads.delete(sessionId);
      if (watch.resync) void loadSession(directory, sessionId, { force: true, quiet: true });
      else finishPendingStop();
    });
    return task;
  }

  /** 先在后台向后端载入，不切换显示（如点了别的工程里的会话，工程还在切换）；之后 openSession 合并到同一请求。 */
  function prefetchSession(directory: string, sessionId: string) {
    start();
    void loadSession(directory, sessionId);
  }

  // 打开会话：立即切过去（本页有缓存直接显示，没有则显示载入中），载入期间不能发送；只有最后一次选择生效。
  // 载入失败时退回原先的会话（不在同一工程则退回新对话）。
  async function openSession(
    directory: string,
    sessionId: string,
    opts: { force?: boolean; quiet?: boolean } = {},
  ): Promise<AcpSessionDetail | null> {
    start();
    const previous = activeSessionId.value;
    const mine = ++selection;
    activeSessionId.value = sessionId;
    loadingSession.value = true;
    try {
      const detail = await loadSession(directory, sessionId, opts);
      if (mine !== selection) return detail;
      if (!detail) {
        activeSessionId.value = openSessions[previous]?.directory === directory ? previous : "";
        return null;
      }
      markDraft(sessionId, false);
      return detail;
    } finally {
      if (mine === selection) loadingSession.value = false;
    }
  }

  /** 切到本页已有的会话（如复用还没发过消息的草稿），不向后端载入。 */
  function selectSession(sessionId: string) {
    selection += 1;
    activeSessionId.value = sessionId;
    loadingSession.value = false;
  }

  /** 关闭并移出左栏；后端没关成时提示原因并保留条目，返回是否已关闭。 */
  async function closeSession(sessionId: string) {
    try {
      await api.closeAcpSession(sessionId);
    } catch (error) {
      toast.error(error instanceof Error && error.message ? error.message : "移除会话失败");
      return false;
    }
    return forgetSession(sessionId);
  }

  function forgetSession(sessionId: string) {
    delete codexGoals[sessionId];
    // 关闭只撤销当时在途的请求。后续重开同一 ID 时，旧快照及其补载不能接管新会话。
    loads.delete(sessionId);
    noteListChange(sessionId, null);
    pendingDeltas.delete(sessionId);
    delete openSessions[sessionId];
    forgetLive(sessionId);
    syncedEpoch.delete(sessionId);
    resyncAfterTurn.delete(sessionId);
    dropMeter(sessionId);
    markDraft(sessionId, false);
    markRunning(sessionId, false);
    markBackground(sessionId, false, { notify: false });
    delete queues[sessionId];
    delete queuePauses[sessionId];
    autoSent.delete(sessionId);
    memoryApplied.delete(sessionId);
    memoryApplying.delete(sessionId);
    // 左栏条目来自会话列表，没在本页打开过的会话也要移掉。
    for (const [directory, list] of Object.entries(sessionsByDirectory)) {
      if (list.some(item => item.sessionId === sessionId)) {
        sessionsByDirectory[directory] = list.filter(item => item.sessionId !== sessionId);
      }
    }
    if (activeSessionId.value === sessionId) selectSession("");
    stopAfterClose = !hasActiveSessions();
    finishPendingStop();
    return true;
  }

  // 返回是否切换成功。`dsh` 的模型与强度按工程目录记住（remember 默认开；套用记住的值时关掉）。
  async function setConfig(
    sessionId: string,
    configId: string,
    value: string,
    opts: { remember?: boolean; quiet?: boolean } = {},
  ): Promise<boolean> {
    const detail = openSessions[sessionId];
    const opt = detail?.configOptions.find(item => item.id === configId);
    const prevValue = opt?.currentValue;
    if (opt && !(vendor === "codex" && configId === "mode")) opt.currentValue = value;
    const remember = opts.remember !== false;
    // 主人亲手选过，首条提示词前不再用记住的值覆盖。
    if (remember && opt && (isModelOption(opt) || isEffortOption(opt))) memoryApplied.add(sessionId);
    try {
      const res = await api.setAcpConfigOption(sessionId, configId, value);
      const current = openSessions[sessionId];
      if (current) current.configOptions = res.configOptions;
      if (remember && opt && current && (isModelOption(opt) || isEffortOption(opt))) rememberChoice(sessionId);
      return true;
    } catch (error) {
      if (opt && prevValue !== undefined) opt.currentValue = prevValue;
      if (!opts.quiet) toast.error(error instanceof Error ? error.message : "切换配置项失败");
      return false;
    }
  }

  function rememberChoice(sessionId: string) {
    const detail = openSessions[sessionId];
    const model = detail && findModelOption(detail.configOptions);
    if (!detail || !model) return;
    writeRememberedChoice(detail.directory, {
      model: model.currentValue,
      effort: findEffortOption(detail.configOptions)?.currentValue || undefined,
    }, vendor);
  }

  /** 把本工程记住的模型与强度套到新会话上（先模型、再强度，模型换了强度会被清空）；记住的值不在选项里就不动。 */
  async function applyRememberedChoice(sessionId: string) {
    if (memoryApplied.has(sessionId) || memoryApplying.has(sessionId)) return;
    const detail = openSessions[sessionId];
    const saved = detail ? readRememberedChoice(detail.directory, vendor) : null;
    if (!detail || !saved) return;
    memoryApplying.add(sessionId);
    try {
      const model = findModelOption(detail.configOptions);
      if (saved.model && model && model.currentValue !== saved.model && model.options.some(item => item.value === saved.model)) {
        if (!(await setConfig(sessionId, model.id, saved.model, { remember: false, quiet: true }))) return;
      }
      // 套用途中主人自己选过（手选会标记已套用）：不再拿记住的强度覆盖。
      if (memoryApplied.has(sessionId)) return;
      const effort = findEffortOption(openSessions[sessionId]?.configOptions ?? []);
      if (saved.effort && effort && effort.currentValue !== saved.effort && effort.options.some(item => item.value === saved.effort)) {
        await setConfig(sessionId, effort.id, saved.effort, { remember: false, quiet: true });
      }
      const applied = findModelOption(openSessions[sessionId]?.configOptions ?? []);
      if (!saved.model || applied?.currentValue === saved.model) memoryApplied.add(sessionId);
    } finally {
      memoryApplying.delete(sessionId);
    }
  }

  /** 打开模型弹层时让后端重算目录（`dsh` / `codex` 的 Coda 模型随登录与供应商变化）；新目录经会话更新事件推回，失败不打扰。 */
  async function refreshCatalog(sessionId: string) {
    if ((vendor !== "dsh" && vendor !== "codex") || refreshingCatalog.value) return;
    refreshingCatalog.value = true;
    try {
      await api.refreshAcpModels(sessionId);
    } catch {
      // 弹层照用现有目录。
    } finally {
      refreshingCatalog.value = false;
    }
  }

  async function dispatchPrompt(sessionId: string, text: string, attachments: AcpPromptAttachment[] = []) {
    const promptId = crypto.randomUUID();
    pendingPrompts.set(promptId, sessionId);
    try {
      return (await api.sendAcpPrompt(sessionId, text, attachments, promptId)).accepted;
    } catch (error) {
      // 开始帧可能先于 HTTP 响应到达。已收到同一请求的开始帧时，超时不再回填或重排。
      if ((error as { code?: string } | null)?.code === "TIMEOUT" && !pendingPrompts.has(promptId)) return true;
      toast.error(error instanceof Error ? error.message : "发送消息失败");
      return false;
    } finally {
      pendingPrompts.delete(promptId);
    }
  }

  // 主人亲自发送：之后排队恢复自动发出（停止、出错造成的暂停到此解除）。
  async function sendPrompt(sessionId: string, text: string, attachments: AcpPromptAttachment[] = []) {
    delete queuePauses[sessionId];
    autoSent.delete(sessionId);
    return dispatchPrompt(sessionId, text, attachments);
  }

  async function cancelTurn(sessionId: string) {
    // 主人点了停止：排队里的消息先不自动发出，由主人决定撤回、删除或继续发送。
    if (queues[sessionId]?.length) queuePauses[sessionId] = "stopped";
    const detail = runningIds.value.has(sessionId) ? undefined : openSessions[sessionId];
    try {
      await api.cancelAcpTurn(sessionId);
      // 停的是回合结束后的后台运行：不会再有回合结束事件，在这里记下。
      if (detail) markStopped(detail);
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "中止对话失败");
    }
  }

  function queuedPrompts(sessionId: string): AcpQueuedPrompt[] {
    return queues[sessionId] ?? [];
  }

  function queuePrompt(sessionId: string, item: Omit<AcpQueuedPrompt, "id" | "failed">) {
    (queues[sessionId] ??= []).push({ ...item, id: crypto.randomUUID() });
  }

  /** 从队列里取走一条（撤回或删除），返回它。 */
  function takeQueued(sessionId: string, id: string): AcpQueuedPrompt | undefined {
    const list = queues[sessionId];
    const index = list?.findIndex(item => item.id === id) ?? -1;
    if (!list || index < 0) return undefined;
    const [item] = list.splice(index, 1);
    if (!list.length) {
      delete queues[sessionId];
      delete queuePauses[sessionId];
    }
    return item;
  }

  /** 解除暂停并立即发出队首（会话不在回合中才会发）。 */
  function resumeQueue(sessionId: string) {
    delete queuePauses[sessionId];
    void drainQueue(sessionId);
  }

  async function drainQueue(sessionId: string) {
    const next = queues[sessionId]?.[0];
    if (!next || queuePauses[sessionId] || runningIds.value.has(sessionId) || draining.has(sessionId)) return;
    draining.add(sessionId);
    // 先记下「这是排队自动发出的回合」：回合可能在请求返回前就报错，那时队列也要据此暂停。
    autoSent.add(sessionId);
    try {
      const accepted = await dispatchPrompt(sessionId, next.text, next.attachments);
      if (accepted) {
        takeQueued(sessionId, next.id);
      } else {
        autoSent.delete(sessionId);
        next.failed = true;
        queuePauses[sessionId] = "failed";
      }
    } finally {
      draining.delete(sessionId);
      if (settledWhileDraining.delete(sessionId)) void drainQueue(sessionId);
    }
  }

  async function replyPermission(sessionId: string, requestId: string, optionId?: string, cancelled?: boolean) {
    try {
      await api.replyAcpPermission(sessionId, requestId, optionId, cancelled);
      const detail = openSessions[sessionId];
      if (detail) {
        detail.pendingPermissions = detail.pendingPermissions.filter(p => p.requestId !== requestId);
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "提交授权决定失败");
    }
  }

  async function replyElicit(sessionId: string, requestId: string, action: "accept" | "decline" | "cancel", content?: unknown) {
    try {
      await api.replyAcpElicit(sessionId, requestId, action, content);
      const detail = openSessions[sessionId];
      if (detail) {
        detail.pendingElicitations = detail.pendingElicitations.filter(e => e.requestId !== requestId);
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "提交答复失败");
    }
  }

  async function forkSession(sessionId: string): Promise<AcpSessionDetail | null> {
    start();
    pendingCreations++;
    const mine = ++selection;
    loadingSession.value = true;
    try {
      const detail = await api.forkAcpSession(sessionId);
      openSessions[detail.sessionId] = detail;
      if (streamOnline.value) syncedEpoch.set(detail.sessionId, streamEpoch);
      markDraft(detail.sessionId, false);
      if (detail.directory) {
        const list = sessionsByDirectory[detail.directory] ?? [];
        if (!list.some(item => item.sessionId === detail.sessionId)) {
          noteListChange(detail.sessionId, { title: detail.title });
          sessionsByDirectory[detail.directory] = [
            {
              sessionId: detail.sessionId,
              cwd: detail.directory,
              title: detail.title || `${label} 对话（分叉）`,
              updatedAt: new Date().toISOString(),
              running: false,
              background: false,
            },
            ...list,
          ];
        }
      }
      if (mine === selection) activeSessionId.value = detail.sessionId;
      toast.success("已分叉出新会话");
      return detail;
    } catch (error) {
      toast.error(error instanceof Error ? error.message : `分叉 ${label} 会话失败`);
      return null;
    } finally {
      if (mine === selection) loadingSession.value = false;
      pendingCreations--;
      finishPendingStop();
    }
  }

  function historyItemsForDirectory(directory: string): HarnessAgentHistory[] {
    // 本页新建、还没发过消息的草稿会话，以及已载入但无可读历史且未运行的空会话，不进左栏。
    const list = (sessionsByDirectory[directory] ?? []).filter(item => {
      const detail = openSessions[item.sessionId];
      if (isDraft(item.sessionId) && !detail?.messages.length) return false;
      if (detail && !detail.running && !detail.background && !item.running && !item.background && detail.messages.length === 0) {
        return false;
      }
      return true;
    });
    return list.map(item => ({
      file: fileKey(item.sessionId),
      name: item.title || `${label} 对话`,
      modified: item.updatedAt || "",
      messageCount: 1,
      kernel,
    }));
  }

  function clearActiveDraft() {
    selectSession("");
  }

  // 终端沙盒、完全访问等启动参数改动后 agy 会重启，旧进程里的会话随之失效：正在看的会话重新载入到新进程；
  // 还没发过消息的草稿直接换一个新会话。其余已打开的会话在左栏点开时本来就会重新载入。
  async function rebindAfterRestart(directory: string) {
    const current = activeSession.value;
    if (!current) return;
    if (isDraft(current.sessionId) && !current.messages.length) {
      delete openSessions[current.sessionId];
      syncedEpoch.delete(current.sessionId);
      dropMeter(current.sessionId);
      markDraft(current.sessionId, false);
      selectSession("");
      await createSession(current.directory || directory);
      return;
    }
    await openSession(current.directory || directory, current.sessionId);
  }

  return {
    vendor,
    kernel,
    fileKey,
    status,
    detected,
    versionBlocked,
    features,
    queues,
    queuePauses,
    refreshingCatalog,
    loadingStatus,
    authenticating,
    authChallenge,
    loadingSession,
    streamOnline,
    activeSessionId,
    activeSession,
    startError,
    sessionsByDirectory,
    hasMoreByDirectory,
    loadingMoreByDirectory,
    openSessions,
    turnMarks,
    runningIds,
    busyIds,
    runningFileKeys,
    unfinished,
    start,
    stop,
    refreshStatus,
    saveSettings,
    authenticate,
    logout,
    loadDirectorySessions,
    hasMoreForDirectory,
    createSession,
    forkSession,
    openSession,
    prefetchSession,
    selectSession,
    closeSession,
    forgetSession,
    codexAction: api.codexAction,
    codexGoals,
    refreshGoal,
    setConfig,
    applyRememberedChoice,
    refreshCatalog,
    sendPrompt,
    queuedPrompts,
    queuePrompt,
    takeQueued,
    resumeQueue,
    cancelTurn,
    replyPermission,
    replyElicit,
    liveTps,
    historyItemsForDirectory,
    isDraft,
    clearActiveDraft,
    rebindAfterRestart,
  };
}

export type AcpSessionStore = ReturnType<typeof createAcpSessionStore>;
export type { AcpMessage };
