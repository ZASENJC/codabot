// 中栏远程 TUI 内核（Claude Code、Codex 与 Antigravity）的前端状态（设计 harnessTermViewDesign §4、§6）：会话索引、
// 当前会话的会话记录（分页 + `term.transcript` 增量推送 + `term.live` 实时层）、中栏发送与新建；
// TV5 的对话框作答、权限模式与模型切换、子代理记录、接入已有终端与续接。
// 终端结束后会话照常留在历史里：只读会话记录，发消息或「继续」即在原目录续接（`--resume` / `--conversation`，§6.2）。
// 会话内容只在内存里，不落盘；只用远端原版 TUI，不用 `claude -p` / `agy -p`。
import { computed, reactive, ref, watch } from "vue";
import {
  harnessCcEfforts,
  type HarnessCcAdapter,
  type HarnessCcEffort,
  type HarnessCcHistory,
  type HarnessCcSession,
  type HarnessConvCompose,
  type HarnessConvComposeOutcome,
  type HarnessConvEntry,
  type HarnessConvLive,
  type HarnessConvMeta,
  type HarnessRemoteTerminal,
} from "@coda/contracts/harnessRemote";
import { useHost, type HarnessAgentHistory, type HarnessQuoteItem } from "../host";
import * as api from "../remote/remoteApi";
import type { ConversationFeedEvent, RemoteSession } from "../remote/remoteSession";
import {
  createLiveTpsMeter,
  diffLiveText,
  estimateJsonTokens,
  estimateTokens,
  parseSpinnerOutputTokens,
  type LiveTpsMeter,
} from "../rows/liveTps";
import { hasCcMessages } from "./ccMessages";
import { createRemoteHistoryScheduler } from "./remoteHistoryScheduler";

export const ccSessionPrefix = "tui:claudeCode:";
export const agyTuiSessionPrefix = "tui:agy:";

export function sessionAdapter(session: Pick<HarnessCcSession, "adapter"> | undefined): HarnessCcAdapter {
  return session?.adapter ?? "claudeCode";
}

export function tuiFileKey(adapter: HarnessCcAdapter | undefined, sessionId: string): string {
  return `tui:${adapter ?? "claudeCode"}:${sessionId}`;
}

export function ccFileKey(sessionId: string): string {
  return `${ccSessionPrefix}${sessionId}`;
}

export function parseTuiFileKey(file: string | undefined): { adapter: HarnessCcAdapter; sessionId: string } | null {
  if (!file) return null;
  if (file.startsWith("tui:codex:")) {
    const id = file.slice("tui:codex:".length);
    return id.length > 0 ? { adapter: "codex", sessionId: id } : null;
  }
  if (file.startsWith(agyTuiSessionPrefix)) {
    const id = file.slice(agyTuiSessionPrefix.length);
    return id.length > 0 ? { adapter: "agy", sessionId: id } : null;
  }
  if (file.startsWith(ccSessionPrefix)) {
    const id = file.slice(ccSessionPrefix.length);
    return id.length > 0 ? { adapter: "claudeCode", sessionId: id } : null;
  }
  return null;
}

export function parseCcFileKey(file: string | undefined): string | null {
  return parseTuiFileKey(file)?.sessionId ?? null;
}

/** 一个会话的会话记录视图。条目 `id` 前加了文件代号（`/clear` 换文件后偏移从 0 重来，两份文件的 id 会撞）。 */
export interface CcConversation {
  terminalId: string;
  path: string;
  entries: HarnessConvEntry[];
  /** 已载入的最早一行的偏移（往前翻页用）。 */
  startOffset: number;
  /** 已载入到的完整行末尾；推送的 `fromOffset` 大于它时有缺口，重拉末页。 */
  endOffset: number;
  hasMore: boolean;
  meta: HarnessConvMeta;
  live: HarnessConvLive | null;
  liveSeq: number;
  loading: boolean;
  loadingOlder: boolean;
  /** 上次往前翻失败：不再随滚动自动重试，由按钮重试。 */
  olderFailed: boolean;
  /** 还没有会话记录（新会话首条消息之前 CC 不建文件）或读取失败的说明。 */
  error: string;
  generation: number;
  /** 终端已结束：会话记录按索引只读（不推送）。 */
  ended: boolean;
  /** 当前内容取自本机缓存（主机未连接或远端记录读不到）时为缓存最近一次同步的时间（毫秒），读自远端时为 0（`TV-D20`）。 */
  cachedAt: number;
  /** 离线往前翻到了本机缓存还没同步到的地方（`CACHE_BEHIND`）：暂停往前翻，连上主机后恢复。 */
  cacheBehind: boolean;
}

/** 一个子代理的会话记录（TV5）。 */
export interface CcSubagentView {
  loading: boolean;
  error: string;
  entries: HarnessConvEntry[];
  truncated: boolean;
  meta?: HarnessConvMeta;
}

/** 中栏附件：选择或粘贴的内存文件，或桌面外壳拖入的本机路径（发送时由后端流式读取）。 */
export type CcAttachment = File | { name: string; path: string };

export interface CcDraft {
  text: string;
  files: CcAttachment[];
  quotes?: HarnessQuoteItem[];
  deliveryUnknown?: boolean;
}

export type CcSendResult =
  | { ok: true; outcome: HarnessConvComposeOutcome }
  | { ok: false; code: string; message: string; deliveryUnknown?: boolean };

/** 中栏当前选中的 CC 会话与它的终端在新建过程中的阶段。 */
export type CcStartPhase = "" | "connecting" | "opening" | "waiting" | "blocked" | "sending";

/** 新建或续接时选的模型（别名或选择器里的名称，空为 CLI 默认）与思考强度（空为 CLI 默认）。 */
export interface CcLaunchChoice {
  model?: string;
  effort?: HarnessCcEffort;
}

/** 模型菜单的一项：`value` 为切换与启动时用的名称（选择器里的名称，启动时换成别名）。 */
export interface CcModelChoice {
  value: string;
  label: string;
  description: string;
}

// 还没在这台主机上见过选择器时的缺省列表。
const fallbackModels: CcModelChoice[] = [
  { value: "Default", label: "默认", description: "按 Claude Code 自己的默认模型" },
  { value: "Opus", label: "Opus", description: "复杂工作与日常任务" },
  { value: "Fable", label: "Fable", description: "最难的问题" },
  { value: "Sonnet", label: "Sonnet", description: "简单任务更省" },
  { value: "Haiku", label: "Haiku", description: "最快的简短回答" },
];

const agyFallbackModels: CcModelChoice[] = [
  { value: "Default", label: "默认", description: "按 Antigravity 自己的默认模型" },
  { value: "Gemini 4 Neon", label: "Gemini 4 Neon", description: "均衡且强劲的默认主力" },
  { value: "Gemini 4 Carbon", label: "Gemini 4 Carbon", description: "轻量快速" },
  { value: "Gemini 4 Hydrogen", label: "Gemini 4 Hydrogen", description: "高性价比快速响应" },
  { value: "Orchestrator", label: "Orchestrator", description: "多步规划编排" },
  { value: "Claude Opus 5.5", label: "Claude Opus 5.5", description: "复杂任务与深度推理" },
  { value: "Claude Sonnet 5.5", label: "Claude Sonnet 5.5", description: "日常编码均衡高效" },
];

const modelsKey = (hostId: string, adapter: HarnessCcAdapter = "claudeCode") =>
  `coda.harness.${adapter === "claudeCode" ? "cc" : adapter}.models:${hostId}`;
const modelEffortsKey = (hostId: string, adapter: HarnessCcAdapter = "claudeCode") =>
  `coda.harness.${adapter === "claudeCode" ? "cc" : adapter}.modelEfforts:${hostId}`;
const modelsCacheKey = (hostId: string, adapter: HarnessCcAdapter = "claudeCode") => `${adapter}:${hostId}`;
// 本次运行里见过的选择器选项与各模型支持的思考强度档位（按主机与适配器），切换或看到选择器后随之更新；重启后从 localStorage 读回。
const knownModels = reactive<Record<string, readonly string[]>>({});
const knownModelEfforts = reactive<Record<string, Record<string, readonly HarnessCcEffort[]>>>({});

export function effortModelKey(model: string | undefined, adapter: HarnessCcAdapter = "claudeCode"): string {
  const raw = model?.trim() ?? "";
  if (!raw || /^(default|默认)\b/i.test(raw)) return "default";
  const cleaned = raw.toLowerCase().replace(/-\d{8}$/, "").replace(/-(?:low|medium|high|xhigh|max)$/, "");
  if (cleaned.includes("orchestrator")) return "orchestrator";
  const base = adapter === "agy" ? cleaned : cleaned.replace(/^claude-/, "");
  return base.replace(/[^a-z0-9]/g, "") || "default";
}

function loadSavedModelEfforts(hostId: string, adapter: HarnessCcAdapter): Record<string, readonly HarnessCcEffort[]> {
  const cacheKey = modelsCacheKey(hostId, adapter);
  const existing = knownModelEfforts[cacheKey];
  if (existing) return existing;
  const loaded: Record<string, readonly HarnessCcEffort[]> = {};
  try {
    const raw = JSON.parse(localStorage.getItem(modelEffortsKey(hostId, adapter)) ?? "{}") as unknown;
    if (raw && typeof raw === "object" && !Array.isArray(raw)) {
      for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
        if (Array.isArray(v)) {
          loaded[k] = v.filter((item): item is HarnessCcEffort => harnessCcEfforts.includes(item as HarnessCcEffort));
        }
      }
    }
  } catch {
    // 缓存损坏时退回内置按模型默认档位
  }
  knownModelEfforts[cacheKey] = loaded;
  return loaded;
}

export function rememberModelEfforts(
  hostId: string,
  model: string | undefined,
  levels: readonly string[] | undefined,
  adapter: HarnessCcAdapter = "claudeCode",
) {
  if (!hostId || !model || levels === undefined) return;
  const key = effortModelKey(model, adapter);
  if (key === "default") return;
  const valid = levels.filter((item): item is HarnessCcEffort => harnessCcEfforts.includes(item as HarnessCcEffort));
  const map = loadSavedModelEfforts(hostId, adapter);
  const prev = map[key];
  if (prev && prev.length === valid.length && prev.every((item, idx) => item === valid[idx])) return;
  map[key] = valid;
  try {
    localStorage.setItem(modelEffortsKey(hostId, adapter), JSON.stringify(map));
  } catch {
    // 存储空间受限时保留内存缓存
  }
}

/**
 * 指定模型支持的思考强度档位（空数组表示该模型不支持调节思考强度，应隐藏滑块）：
 * 优先取这台主机上 `/model` 选择器实测记录到的档位；未观测过时按 CLI 实测默认值匹配（agy 1.5.27 / CC 2.1）。
 */
export function modelEffortLevels(
  hostId: string | undefined,
  model: string | undefined,
  adapter: HarnessCcAdapter = "claudeCode",
): HarnessCcEffort[] {
  const key = effortModelKey(model, adapter);
  if (hostId && key !== "default") {
    const saved = loadSavedModelEfforts(hostId, adapter)[key];
    if (saved !== undefined) return [...saved];
  }
  if (adapter === "agy") {
    if (key === "orchestrator" || key.includes("haiku")) return [];
    if (key.includes("carbon") || key.includes("opus") || key.includes("sonnet")) return ["low", "medium", "high"];
    return ["low", "medium", "high", "xhigh"];
  }
  if (key.includes("haiku")) return [];
  return [...harnessCcEfforts];
}

/** 选择器选项行 → 名称与说明（两个以上空格分隔，去掉当前项的 `✔` 或 `(current)`）。 */
export function parseModelOption(line: string): CcModelChoice & { current: boolean } {
  const [name = line, ...rest] = line.split(/\s{2,}/);
  const rawDesc = rest.join("  ").trim();
  const current = /\s*✔$/.test(name) || /^\(current\)$/i.test(rawDesc);
  const label = name.replace(/\s*✔$/, "").trim();
  const description = /^\(current\)$/i.test(rawDesc) ? "" : rawDesc;
  return { value: label, label: /^default\b/i.test(label) ? "默认" : label, description, current };
}

/** 这台主机上最近一次见到的模型选择器选项（没有时用缺省列表）。 */
export function modelChoices(hostId: string | undefined, adapter: HarnessCcAdapter = "claudeCode"): CcModelChoice[] {
  if (adapter === "codex") return [];
  const fallback = adapter === "agy" ? agyFallbackModels : fallbackModels;
  if (!hostId) return fallback;
  const known = knownModels[modelsCacheKey(hostId, adapter)];
  if (known?.length) return known.map(line => parseModelOption(line));
  try {
    const lines = JSON.parse(localStorage.getItem(modelsKey(hostId, adapter)) ?? "[]") as unknown;
    if (Array.isArray(lines) && lines.length && lines.every(line => typeof line === "string")) return lines.map(line => parseModelOption(line));
  } catch {
    // 缓存坏了就用缺省列表
  }
  return fallback;
}

export function rememberModels(hostId: string, lines: readonly string[], adapter: HarnessCcAdapter = "claudeCode") {
  const cacheKey = modelsCacheKey(hostId, adapter);
  if (!lines.length || knownModels[cacheKey]?.join("\n") === lines.join("\n")) return;
  knownModels[cacheKey] = [...lines];
  localStorage.setItem(modelsKey(hostId, adapter), JSON.stringify(lines));
}

/**
 * 启动参数 `--model`：
 * - Claude Code：选择器名称取首个词作别名（`Opus 5.5` → `opus`，带 1M 上下文的加 `[1m]`），模型全名与别名原样；
 * - Antigravity：展示名转为 slug（`Gemini 4 Neon` → `gemini-4-neon`、`Orchestrator` → `gemini-pro-orchestrator`、`Claude Opus 5.5` → `claude-opus-5-5`）。
 * `Default` 不传（用 CLI 自己的默认）。
 */
export function launchModel(value: string | undefined, adapter: HarnessCcAdapter = "claudeCode"): string | undefined {
  const text = value?.trim() ?? "";
  const word = text.split(/\s+/)[0]?.toLowerCase() ?? "";
  if (!word || word === "default" || word === "默认") return undefined;
  if (adapter === "agy") {
    const lower = text.toLowerCase();
    if (lower === "orchestrator" || lower.startsWith("orchestrator ")) return "gemini-pro-orchestrator";
    if (/^[a-z0-9._-]+$/i.test(text)) return lower.replace(/-(?:low|medium|high|xhigh|max)$/, "");
    const slug = lower.replace(/[.\s]+/g, "-").replace(/[^a-z0-9-]/g, "").replace(/-+/g, "-").replace(/^-|-$/g, "");
    return slug || undefined;
  }
  if (/^[a-z0-9.\-_]+(\[1m\])?$/i.test(text)) return text.toLowerCase();
  if (!/^[a-z0-9.\-_]+$/.test(word)) return undefined;
  return /\b1m\b/i.test(text) ? `${word}[1m]` : word;
}

/** 状态条上的模型名：`claude-opus-5-5` → `Opus 5.5`（`agy` 保留 `Claude Opus 5.5`）；`gemini-4-neon-high` → `Gemini 4 Neon`；选择器名称原样。 */
export function modelLabel(model: string | undefined, adapter: HarnessCcAdapter = "claudeCode"): string {
  if (!model) return "";
  if (/^default\b/i.test(model)) return "默认";
  if (/^gemini-pro-orchestrator\b/i.test(model)) return "Orchestrator";
  if (/^gemini-/i.test(model)) {
    const stripped = model.replace(/-(?:low|medium|high|xhigh|max)$/i, "");
    return stripped.split("-").map(part => (part ? `${part.charAt(0).toUpperCase()}${part.slice(1)}` : "")).join(" ");
  }
  if (!/^claude-/.test(model)) return model;
  const cleaned = model.replace(/^claude-/, "").replace(/-\d{8}$/, "").replace(/-(?:low|medium|high|xhigh|max)$/i, "");
  const [family = "", ...version] = cleaned.split("-");
  const short = `${family.charAt(0).toUpperCase()}${family.slice(1)}${version.length ? ` ${version.join(".")}` : ""}`;
  return adapter === "agy" ? `Claude ${short}` : short;
}

/** 首屏快速拉取末尾条数（常规一次往返出图）；向上翻页一次拉更多。 */
const initialPageLimit = 60;
const olderPageLimit = 150;
const startWaitMs = 90_000;
/** 接回仍在运行的会话后，等它就绪并定位到当前会话的时限。 */
const reattachWaitMs = 20_000;
/** 连上远程主机后默认每个绑定工作区只验证前 10 条主会话；用户点展开后再按需读取更多。 */
export const remoteDefaultHistoryLimit = 10;
export const remoteExpandedHistoryLimit = 100;
const hiddenHistoryStorageKey = "coda.harness.cc.hiddenHistory";
const maxHiddenHistory = 500;

export interface RemoteHistoryTarget {
  hostId: string;
  cwd: string;
}

export interface BoundWorkspaceEntry {
  project: string;
  hostId: string;
  cwd: string;
}

function normalizeRemoteCwd(cwd: string): string {
  const trimmed = cwd.trim();
  if (!trimmed) return "";
  const stripped = trimmed.replace(/\/+$/, "");
  return stripped || "/";
}

function targetKey(hostId: string, cwd: string): string {
  return `${hostId}|${normalizeRemoteCwd(cwd)}`;
}

function scanKey(hostId: string, adapter: HarnessCcAdapter, cwd: string): string {
  return `${hostId}|${adapter}|${normalizeRemoteCwd(cwd)}`;
}

function hiddenHistoryKey(hostId: string, adapter: HarnessCcAdapter, sessionId: string): string {
  return `${hostId}:${adapter}:${sessionId}`;
}

function loadHiddenHistory(): string[] {
  try {
    const raw = JSON.parse(localStorage.getItem(hiddenHistoryStorageKey) ?? "[]") as unknown;
    if (Array.isArray(raw)) {
      return raw.filter((item): item is string => typeof item === "string" && item.length > 0).slice(-maxHiddenHistory);
    }
  } catch {
    // 存储损坏时退回空列表
  }
  return [];
}

function saveHiddenHistory(list: readonly string[]) {
  try {
    localStorage.setItem(hiddenHistoryStorageKey, JSON.stringify(list.slice(-maxHiddenHistory)));
  } catch {
    // 存储空间受限时保留内存状态
  }
}

function emptyConversation(terminalId: string): CcConversation {
  return {
    terminalId, path: "", entries: [], startOffset: 0, endOffset: 0, hasMore: false, meta: {}, live: null, liveSeq: 0,
    loading: false, loadingOlder: false, olderFailed: false, error: "", generation: 0, ended: false, cachedAt: 0, cacheBehind: false,
  };
}

function tagged(entries: HarnessConvEntry[], generation: number): HarnessConvEntry[] {
  return entries.map(entry => ({ ...entry, id: `${generation}/${entry.id}` }));
}

function mergeMeta(base: HarnessConvMeta, patch: HarnessConvMeta | undefined): HarnessConvMeta {
  if (!patch) return base;
  const next = { ...base };
  for (const [key, value] of Object.entries(patch)) if (value !== undefined && value !== null) (next as Record<string, unknown>)[key] = value;
  return next;
}

export function createCcStore(remote: RemoteSession) {
  const { toast } = useHost();
  const sessions = ref<HarnessCcSession[]>([]);
  const loaded = ref(false);
  const activeSessionId = ref("");
  let selectionSeq = 0;
  const conversations = reactive<Record<string, CcConversation>>({});
  // 新建与续接的启动阶段按会话分开记：启动要等 CC 就绪（最长 `startWaitMs`），期间左栏可以切到别的会话，
  // 别的会话不显示这次的启动提示、也不因此禁用输入。会话建档前以发起时的 `activeSessionId` 为键（新建时为空串）。
  const startPhases = reactive<Record<string, CcStartPhase>>({});
  const startPhase = computed<CcStartPhase>(() => startPhases[activeSessionId.value] ?? "");
  // 正在发出（上传附件、等启动）的会话：只挡住这些会话的重复发送，别的会话照常可发
  const sendingKeys = reactive(new Set<string>());
  // 输入框草稿按会话存（§6.4）：放在 store 里，切内核卸掉中栏组件后也不丢；只在内存里
  const drafts = reactive(new Map<string, CcDraft>());
  const unsent = reactive(new Map<string, CcDraft[]>());
  // 续接换掉的原条目 → 新会话 id（`/clear` 后续接的 id 与原 id 不同）：中栏据此把输入框内容带到新会话
  const replacements = new Map<string, string>();

  function replaceSession(previous: string, next: string) {
    replacements.delete(next);
    // CLI 换会话时原条目仍可作为历史打开，草稿、冲突和迟到的失败回执都留在原会话。
    if (sessionById(previous)) {
      replacements.delete(previous);
      return;
    }
    const saved = drafts.get(previous);
    const queue = unsent.get(previous) ?? [];
    if (saved) {
      if (drafts.has(next)) queue.push(saved);
      else drafts.set(next, saved);
      drafts.delete(previous);
    }
    if (queue.length) {
      unsent.set(next, [...queue, ...(unsent.get(next) ?? [])]);
      unsent.delete(previous);
    }
    for (const [key, value] of replacements) if (value === previous) replacements.set(key, next);
    replacements.set(previous, next);
  }
  // 新建会话发出的第一条消息：按会话记录，等 CC / agy 启动到空闲后自动发出（遇到信任目录等对话框时先去终端完成）。
  const pendingFirst = reactive(new Map<string, string>());
  // 从已连接远程主机自动发现的未入索引可读主会话（按本机工程目录分桶，仅存内存）。
  const remoteHistoryByProject = reactive<Record<string, HarnessCcSession[]>>({});
  // 工程是否仍有更多未展开的远端主会话（后端精确返回 `hasMore`）。
  const remoteHasMoreByProject = reactive<Record<string, boolean>>({});
  // 工程点击「展开更多」后远端批量拉取中的加载态。
  const loadingMoreByProject = reactive<Record<string, boolean>>({});
  // 已经由用户点击展开过的工程（后续刷新沿用展开条数，未展开工程始终只验证前 10 条）。
  const expandedProjects = reactive(new Set<string>());
  // 按 `(hostId, adapter, cwd)` 缓存最近一次远端扫描出的主会话与 `hasMore`，供多绑定工程无损合流与断线精准清理。
  const remoteGroupsByScan = new Map<
    string,
    { hostId: string; cwd: string; adapter: HarnessCcAdapter; items: HarnessCcHistory["items"]; hasMore: boolean }
  >();
  // 记录每个工程关联的远端工作区目标，便于任意主机单批完成后增量重算对应工程。
  const projectTargetList = new Map<string, RemoteHistoryTarget[]>();
  // 记录每个 `(hostId, cwd)` 在当前连接代次已扫描到或正在扫描的条数上限，避免多主机陆续连上时重复发 SSH。
  const fetchedLimitByTarget = new Map<string, { limit: number; epoch: number }>();
  const inflightLimitByTarget = new Map<string, { limit: number; epoch: number }>();
  const hostConnectEpoch = new Map<string, number>();
  const prevHostStatus = new Map<string, string>();
  // 远端扫描确认含可读历史的会话 ID 与记录文件的修改时间（核验旧索引条目是否仍存在可读历史；在别处接着聊过的按它更新左栏时间）。
  const remoteReadableIds = reactive<Record<string, { ids: Map<string, number>; truncated: boolean }>>({});
  // 本次运行中已确认无可读历史的会话 ID（含空记录或远端记录已不存在的已结束会话）。
  const emptyCheckedIds = reactive(new Set<string>());
  // 用户主动从左栏移除的远端历史会话（持久化键列表，避免下次刷新重新出现；显式续接时自动取消隐藏）。
  const hiddenHistoryList = ref<string[]>(loadHiddenHistory());
  const hiddenHistorySet = computed(() => new Set(hiddenHistoryList.value));

  const terminalsById = computed(() => new Map(remote.terminals.value.map(item => [item.terminalId, item])));
  const indexedIds = computed(() => new Set(sessions.value.map(item => item.sessionId)));

  function isIndexed(sessionId: string): boolean {
    return indexedIds.value.has(sessionId);
  }

  function sessionById(sessionId: string): HarnessCcSession | undefined {
    if (!sessionId) return undefined;
    const indexed = sessions.value.find(item => item.sessionId === sessionId);
    if (indexed) return indexed;
    for (const list of Object.values(remoteHistoryByProject)) {
      const found = list.find(item => item.sessionId === sessionId);
      if (found) return found;
    }
    return undefined;
  }

  // 远端断线时，历史会话可能暂时从列表消失。仅主动隐藏的会话丢弃迟到的草稿。
  function draftTarget(key: string): string | undefined {
    if (!key || key.startsWith("draft:") || sessionById(key)) return key;
    const next = replacements.get(key) ?? key;
    if (sessionById(next)) return next;
    return hiddenHistoryList.value.some(id => id.endsWith(":" + next)) ? undefined : next;
  }

  const activeSession = computed(() => sessionById(activeSessionId.value));
  const activeTerminal = computed<HarnessRemoteTerminal | undefined>(() =>
    activeSession.value ? terminalOf(activeSession.value) : undefined,
  );
  const activeConversation = computed(() => (activeSessionId.value ? conversations[activeSessionId.value] : undefined));

  interface CcTpsTracker {
    meter: LiveTpsMeter;
    lastLiveText: string;
    lastToolKey: string;
  }
  const tpsTrackers = new Map<string, CcTpsTracker>();
  const tpsBySession = reactive<Record<string, number | null>>({});
  const lastAgentStateBySession = new Map<string, string>();

  function trackerFor(sessionId: string): CcTpsTracker {
    let tracker = tpsTrackers.get(sessionId);
    if (!tracker) {
      tracker = {
        meter: createLiveTpsMeter({
          onChange: value => {
            tpsBySession[sessionId] = value;
          },
        }),
        lastLiveText: "",
        lastToolKey: "",
      };
      tpsTrackers.set(sessionId, tracker);
    }
    return tracker;
  }

  function resetTps(sessionId: string) {
    const tracker = tpsTrackers.get(sessionId);
    if (!tracker) return;
    tracker.meter.reset();
    tracker.lastLiveText = "";
    tracker.lastToolKey = "";
  }

  function dropTps(sessionId: string) {
    const tracker = tpsTrackers.get(sessionId);
    if (tracker) {
      tracker.meter.reset();
      tpsTrackers.delete(sessionId);
    }
    lastAgentStateBySession.delete(sessionId);
    delete tpsBySession[sessionId];
  }

  function liveTps(sessionId: string | undefined): number | null {
    if (!sessionId) return null;
    return tpsBySession[sessionId] ?? null;
  }

  function recordLiveTps(sessionId: string, live: HarnessConvLive | null) {
    if (!live) return;
    if (live.dialog) {
      const tracker = tpsTrackers.get(sessionId);
      if (tracker) {
        tracker.meter.pause();
        tracker.lastLiveText = "";
        tracker.lastToolKey = "";
      }
      return;
    }
    if (!live.spinner && !live.text && !live.tool) return;
    const tracker = trackerFor(sessionId);
    if (!tracker.meter.hasStepStart()) tracker.meter.noteStepStart();
    const exact = parseSpinnerOutputTokens(live.spinner?.detail);
    if (exact !== null) {
      tracker.meter.pushExactTotal(exact);
    }
    const toolKey = live.tool ? live.tool.title || "__tool__" : "";
    if (toolKey && toolKey !== tracker.lastToolKey && !live.text) {
      tracker.meter.pause();
    }
    tracker.lastToolKey = toolKey;

    const nextText = live.text ?? "";
    if (nextText) {
      const preferExact = exact !== null && tracker.meter.hasRecentExact();
      if (!tracker.lastLiveText) {
        tracker.lastLiveText = nextText;
        if (!preferExact) tracker.meter.beginBurst();
      } else if (nextText !== tracker.lastLiveText) {
        const added = diffLiveText(tracker.lastLiveText, nextText);
        tracker.lastLiveText = nextText;
        if (added === null) {
          if (!preferExact) tracker.meter.beginBurst();
        } else if (added.length > 0 && !preferExact) {
          tracker.meter.pushText(added);
        }
      }
    } else {
      tracker.lastLiveText = "";
    }
  }

  function recordTranscriptTps(sessionId: string, fresh: readonly HarnessConvEntry[]) {
    const session = sessionById(sessionId);
    const term = session ? terminalOf(session) : undefined;
    if (!term || term.status === "ended" || term.agent.state !== "working") return;
    const tracker = trackerFor(sessionId);
    let pendingTokens = 0;
    let endedWithToolUse = false;
    for (const entry of fresh) {
      if (entry.kind === "thinking" || entry.kind === "text") {
        pendingTokens += estimateTokens(entry.text);
        endedWithToolUse = false;
      } else if (entry.kind === "toolUse") {
        pendingTokens += estimateJsonTokens(entry.input);
        endedWithToolUse = true;
      } else if (entry.kind === "user" || entry.kind === "toolResult") {
        if (pendingTokens > 0) {
          tracker.meter.recordStepFallback(pendingTokens);
          pendingTokens = 0;
        }
        tracker.meter.noteStepStart();
        tracker.lastLiveText = "";
        endedWithToolUse = false;
      }
    }
    if (pendingTokens > 0) {
      tracker.meter.recordStepFallback(pendingTokens);
    }
    if (endedWithToolUse) {
      tracker.meter.pause();
    }
  }

  watch(
    () => {
      const ids = new Set<string>(tpsTrackers.keys());
      if (activeSessionId.value) ids.add(activeSessionId.value);
      for (const item of sessions.value) {
        if (isOpen(item)) ids.add(item.sessionId);
      }
      const rows: string[] = [];
      for (const id of ids) {
        const session = sessionById(id);
        const term = session ? terminalOf(session) : undefined;
        const state = !term || term.status === "ended" ? "ended" : term.agent.state;
        rows.push(`${id}:${state}`);
      }
      return rows.join("\n");
    },
    snapshot => {
      const seen = new Set<string>();
      for (const line of snapshot ? snapshot.split("\n") : []) {
        const sep = line.lastIndexOf(":");
        if (sep < 0) continue;
        const id = line.slice(0, sep);
        const state = line.slice(sep + 1);
        seen.add(id);
        const prev = lastAgentStateBySession.get(id);
        if (prev === state) continue;
        lastAgentStateBySession.set(id, state);
        if (state === "working") {
          const tracker = trackerFor(id);
          if (prev === "awaitingHuman") {
            tracker.meter.noteStepStart();
          } else {
            tracker.meter.reset();
            tracker.meter.noteStepStart();
            tracker.lastLiveText = "";
            tracker.lastToolKey = "";
          }
        } else if (state === "awaitingHuman") {
          const tracker = tpsTrackers.get(id);
          if (tracker) {
            tracker.meter.pause();
            tracker.lastLiveText = "";
          }
        } else {
          resetTps(id);
        }
      }
      for (const id of Array.from(lastAgentStateBySession.keys())) {
        if (!seen.has(id)) {
          lastAgentStateBySession.delete(id);
          resetTps(id);
        }
      }
    },
    { immediate: true },
  );

  function hideHistoryEntries(keys: readonly string[]) {
    const next = [...hiddenHistoryList.value];
    let changed = false;
    for (const key of keys) {
      if (!key || hiddenHistorySet.value.has(key)) continue;
      next.push(key);
      changed = true;
    }
    if (!changed) return;
    hiddenHistoryList.value = next.slice(-maxHiddenHistory);
    saveHiddenHistory(hiddenHistoryList.value);
  }

  function unhideHistoryEntries(keys: readonly string[]) {
    const removeSet = new Set(keys.filter(Boolean));
    if (!removeSet.size) return;
    const next = hiddenHistoryList.value.filter(key => !removeSet.has(key));
    if (next.length === hiddenHistoryList.value.length) return;
    hiddenHistoryList.value = next;
    saveHiddenHistory(next);
  }

  function removeDiscovered(sessionId: string) {
    for (const group of remoteGroupsByScan.values()) {
      if (group.items.some(item => item.sessionId === sessionId)) {
        group.items = group.items.filter(item => item.sessionId !== sessionId);
      }
    }
    for (const [project, list] of Object.entries(remoteHistoryByProject)) {
      if (list.some(item => item.sessionId === sessionId)) {
        remoteHistoryByProject[project] = list.filter(item => item.sessionId !== sessionId);
      }
    }
  }

  function markEmptyHistory(sessionId: string) {
    emptyCheckedIds.add(sessionId);
    const indexed = sessions.value.find(item => item.sessionId === sessionId);
    if (indexed) {
      if (indexed.hasHistory !== false) {
        indexed.hasHistory = false;
        void api.patchCcSession(indexed.sessionId, { hasHistory: false }).catch(() => undefined);
      }
    } else {
      removeDiscovered(sessionId);
    }
  }

  function inspectConversationEntries(sessionId: string, state: CcConversation, finalEmpty: boolean) {
    const session = sessionById(sessionId);
    if (!session) return;
    if (hasCcMessages(state.entries)) {
      emptyCheckedIds.delete(sessionId);
      if (isIndexed(sessionId) && session.hasHistory !== true) {
        session.hasHistory = true;
        void api.patchCcSession(session.sessionId, { hasHistory: true }).catch(() => undefined);
      }
      return;
    }
    if (finalEmpty && state.ended && !state.hasMore) {
      markEmptyHistory(sessionId);
    }
  }

  function terminalOf(session: HarnessCcSession): HarnessRemoteTerminal | undefined {
    const direct = session.terminalId ? terminalsById.value.get(session.terminalId) : undefined;
    if (direct?.status === "running" && direct.agent.adapter !== sessionAdapter(session)) return undefined;
    if (direct && direct.status !== "ended") return direct;
    if (session.tmuxSession) {
      const live = remote.terminals.value.find(
        item => item.hostId === session.hostId && item.sessionName === session.tmuxSession && item.status !== "ended"
          && (item.status !== "running" || item.agent.adapter === sessionAdapter(session)),
      );
      if (live) return live;
    }
    return direct;
  }

  /** 终端仍开着（运行中或重连中）的会话才在左栏列出（§6.2）。 */
  function isOpen(session: HarnessCcSession): boolean {
    const terminal = terminalOf(session);
    return Boolean(terminal && (terminal.status === "running" || terminal.status === "reconnecting"));
  }

  /** 没有终端却还记着 tmux 会话名：连接断开（手动断开、掉线放弃）而非 CLI 退出，远端会话可能仍在运行（确认退出时后端清掉会话名）。 */
  function isDetached(session: HarnessCcSession): boolean {
    return Boolean(session.tmuxSession && !session.terminalId && !isOpen(session));
  }

  /** 远程会话是否在线已连接：所属主机已连接，且该会话的远端终端处于运行态。 */
  function isConnected(session: HarnessCcSession): boolean {
    if (remote.hostStates.value[session.hostId]?.status !== "connected") return false;
    return terminalOf(session)?.status === "running";
  }

  /** 终端里有一轮正在进行；CLI 空闲时自己压缩上下文不算。 */
  const inTurn = (terminal: HarnessRemoteTerminal | undefined) => terminal?.agent.state === "working" && !terminal.agent.compacting;

  /** 左栏展示「进行中」转圈的远程 TUI 会话键（含启动/发送阶段与终端正在工作中的会话，跨工程有效）。 */
  const runningFileKeys = computed<string[]>(() =>
    sessions.value
      .filter(item => {
        const phase = startPhases[item.sessionId];
        if (phase && phase !== "blocked") return true;
        if (sendingKeys.has(item.sessionId)) return true;
        if (pendingFirst.has(item.sessionId) && phase !== "blocked") return true;
        return isOpen(item) && inTurn(terminalOf(item));
      })
      .map(item => tuiFileKey(sessionAdapter(item), item.sessionId)),
  );

  let loadSeq = 0;
  /** 重读索引；返回这次结果是否用上了（被更晚发起的重读取代时为 `false`，由那一次接着跟随换会话）。 */
  async function load(): Promise<boolean> {
    const seq = ++loadSeq;
    try {
      const next = (await api.listCcSessions()).sessions;
      if (seq !== loadSeq) return false;
      const previous = sessions.value;
      sessions.value = next;
      followSwitched(previous);
      return true;
    } catch {
      // 索引读不到时左栏只是暂时不列 CC 会话
      return false;
    } finally {
      loaded.value = true;
    }
  }

  /**
   * 终端里的 CLI 换了会话（`/clear`、`/new`、`/resume`）：后端已把终端交给新会话的索引条目、原会话留作历史（§6.2）。
   * 中栏开着原会话时跟到新会话；原会话的缓存丢掉，之后点开按它自己的会话记录只读重读。
   */
  function followSwitched(previous: readonly HarnessCcSession[]) {
    for (const before of previous) {
      const terminalId = before.terminalId;
      if (!terminalId) continue;
      const successor = sessions.value.find(item => item.terminalId === terminalId && item.sessionId !== before.sessionId);
      if (!successor || sessions.value.some(item => item.sessionId === before.sessionId && item.terminalId === terminalId)) continue;
      dropTps(before.sessionId);
      delete conversations[before.sessionId];
      // 原会话确认有对话时记为远端可读：本次运行里新建的会话不在早先的远端扫描结果里，否则结束后会被左栏当成空会话隐藏
      const kept = sessions.value.find(item => item.sessionId === before.sessionId);
      if (kept?.hasHistory === true) {
        remoteReadableIds[scanKey(kept.hostId, sessionAdapter(kept), kept.cwd)]?.ids.set(kept.lastSessionId ?? kept.sessionId, kept.updatedAt);
      }
      replaceSession(before.sessionId, successor.sessionId);
      if (activeSessionId.value === before.sessionId) {
        selectionSeq += 1;
        activeSessionId.value = successor.sessionId;
      }
    }
  }

  // 正在跟随换会话的会话：后端换文件推送（`reset`）到重读完索引之间，这条终端推来的已是新会话的内容，不并进原会话
  const switching = new Set<string>();

  async function followReset(sessionId: string) {
    switching.add(sessionId);
    let applied = false;
    try {
      applied = await load();
    } finally {
      switching.delete(sessionId);
    }
    // 索引没换主（终端不归任何索引条目时不会拆分）：仍是这个会话，按最新文件重读末页
    if (applied && activeSessionId.value === sessionId && conversations[sessionId]) void loadPage(sessionId);
  }

  // 终端出现或消失（Coda 重启后受管 tmux 接回、关闭标签）或终端里的 CLI 换了会话时重读索引，让后端按 tmux 会话名重新认领终端。
  let reloadTimer: ReturnType<typeof setTimeout> | undefined;
  watch(
    () => remote.terminals.value.map(item => `${item.terminalId}:${item.status}:${item.agentSessionId ?? ""}`).join(","),
    () => {
      if (reloadTimer) clearTimeout(reloadTimer);
      reloadTimer = setTimeout(() => void load(), 300);
    },
  );

  // 重启 Coda 后受管 tmux 会话还在远端：主机连上时按索引里的会话名自动接回（成功或远端会话已不在时记为已处理，
  // 手动断开的不弹回；其余临时失败有限次指数退避重试，最终失败提示一次，断线重连后复位重试配额），接回后由后端认领（§6.2）。
  // 只接回索引里没有认领到终端的会话：刚新建的会话已带终端号，但终端列表可能还没刷新到，不能当成要接回（否则同一个
  // tmux 会话会被接成两个一模一样的标签）。
  const maxReattachRetries = 3;
  const reattachBaseDelayMs = 1000;
  let disposed = false;
  const reattachSeen = new Set<string>();
  const reattachInFlight = new Set<string>();
  const reattachAttempts = new Map<string, number>();
  const reattachExhausted = new Set<string>();
  const reattachTimers = new Map<string, ReturnType<typeof setTimeout>>();

  function clearReattachRetry(sessionId: string) {
    const timer = reattachTimers.get(sessionId);
    if (timer !== undefined) {
      clearTimeout(timer);
      reattachTimers.delete(sessionId);
    }
    reattachAttempts.delete(sessionId);
    reattachExhausted.delete(sessionId);
  }

  function isReattachClaimed(sessionId: string): boolean {
    return reattachSeen.has(sessionId) || reattachInFlight.has(sessionId) || reattachTimers.has(sessionId) || reattachExhausted.has(sessionId);
  }

  /** 接回会话所在的受管 tmux 会话（后端对同一会话只开一个终端）；远端会话已不在时记为已结束。成功后不再自动接回。 */
  async function attachManaged(session: HarnessCcSession, tmuxSession: string): Promise<HarnessRemoteTerminal> {
    try {
      const terminal = await api.openTerminal({ hostId: session.hostId, launch: sessionAdapter(session), persistence: "tmux", cols: 120, rows: 36, attachSession: tmuxSession });
      if (!disposed) {
        reattachSeen.add(session.sessionId);
        clearReattachRetry(session.sessionId);
        remote.upsertTerminal(terminal);
      }
      return terminal;
    } catch (error) {
      if (!disposed && api.errorCode(error) === "SESSION_NOT_FOUND") {
        reattachSeen.add(session.sessionId);
        clearReattachRetry(session.sessionId);
        session.tmuxSession = undefined;
        void api.patchCcSession(session.sessionId, { ended: true }).catch(() => undefined);
      }
      throw error;
    }
  }

  function attemptReattach(sessionId: string) {
    if (disposed || !remote.loaded.value) return;
    const current = sessions.value.find(item => item.sessionId === sessionId);
    if (!current || !current.tmuxSession || isReattachClaimed(sessionId)) return;
    if (current.terminalId || terminalOf(current)) {
      reattachSeen.add(sessionId);
      clearReattachRetry(sessionId);
      return;
    }
    if (remote.hostStates.value[current.hostId]?.status !== "connected") {
      clearReattachRetry(sessionId);
      return;
    }
    if (remote.terminals.value.some(t => t.hostId === current.hostId && t.sessionName === current.tmuxSession)) return;
    if (sessions.value.some(other => isReattachClaimed(other.sessionId) && other.hostId === current.hostId && other.tmuxSession === current.tmuxSession)) return;
    reattachInFlight.add(sessionId);
    void attachManaged(current, current.tmuxSession)
      .then(() => {
        reattachInFlight.delete(sessionId);
        if (!disposed) void load();
      })
      .catch(error => {
        reattachInFlight.delete(sessionId);
        if (disposed || api.errorCode(error) === "SESSION_NOT_FOUND") return;
        const latest = sessions.value.find(item => item.sessionId === sessionId);
        if (!latest || !latest.tmuxSession || latest.terminalId || terminalOf(latest)) {
          clearReattachRetry(sessionId);
          return;
        }
        if (remote.hostStates.value[latest.hostId]?.status !== "connected") {
          clearReattachRetry(sessionId);
          return;
        }
        const retries = (reattachAttempts.get(sessionId) ?? 0) + 1;
        if (retries <= maxReattachRetries) {
          reattachAttempts.set(sessionId, retries);
          const delay = reattachBaseDelayMs * 2 ** (retries - 1);
          const timer = setTimeout(() => {
            reattachTimers.delete(sessionId);
            attemptReattach(sessionId);
          }, delay);
          reattachTimers.set(sessionId, timer);
        } else {
          clearReattachRetry(sessionId);
          reattachExhausted.add(sessionId);
          toast.warning(`自动接回「${title(latest)}」失败：${api.errorMessage(error, "请在右栏手动接入")}`);
        }
      });
  }

  watch(
    () => [sessions.value, remote.hostStates.value, remote.terminals.value, remote.loaded.value] as const,
    () => {
      if (disposed || !remote.loaded.value) return;
      for (const item of sessions.value) {
        if (item.terminalId || terminalOf(item)) {
          reattachSeen.add(item.sessionId);
          clearReattachRetry(item.sessionId);
          continue;
        }
        if (!item.tmuxSession || isReattachClaimed(item.sessionId)) continue;
        if (remote.hostStates.value[item.hostId]?.status !== "connected") continue;
        if (remote.terminals.value.some(t => t.hostId === item.hostId && t.sessionName === item.tmuxSession)) continue;
        if (sessions.value.some(other => isReattachClaimed(other.sessionId) && other.hostId === item.hostId && other.tmuxSession === item.tmuxSession)) continue;
        attemptReattach(item.sessionId);
      }
    },
  );

  /** 本工程的全部中栏会话：终端开着的与已结束的都在（已结束的只读记录，可续接，§6.2）。 */
  function sessionsForProject(project: string): HarnessCcSession[] {
    return sessions.value.filter(item => item.project === project);
  }

  const placeholderTitleRe = /^(?:Claude Code|Antigravity|Codex|终端)(?:\s+[0-9a-f]{4})?$/i;

  function isPlaceholderTitle(value: string | undefined): boolean {
    const trimmed = value?.trim() ?? "";
    return !trimmed || placeholderTitleRe.test(trimmed);
  }

  function title(session: HarnessCcSession): string {
    if (session.title && !isPlaceholderTitle(session.title)) return session.title;
    const liveTitle = terminalOf(session)?.title?.trim();
    if (liveTitle && !isPlaceholderTitle(liveTitle)) return liveTitle;
    const name = session.cwd.split("/").filter(Boolean).at(-1) ?? session.cwd;
    const time = new Date(session.createdAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    return `${name} · ${time}`;
  }

  const historyAdapters: readonly HarnessCcAdapter[] = ["claudeCode", "agy", "codex"];

  function rebuildProjectRemoteHistory(project: string) {
    const targets = projectTargetList.get(project) ?? [];
    if (!targets.length) {
      remoteHistoryByProject[project] = [];
      remoteHasMoreByProject[project] = false;
      return;
    }
    const assignedIndexedIds = new Set<string>();
    const indexedByEffectiveId = new Map<string, HarnessCcSession>();
    for (const item of sessions.value) {
      if (item.project) {
        assignedIndexedIds.add(item.sessionId);
        if (item.lastSessionId) assignedIndexedIds.add(item.lastSessionId);
      }
      indexedByEffectiveId.set(item.sessionId, item);
      if (item.lastSessionId) indexedByEffectiveId.set(item.lastSessionId, item);
    }

    const discovered = new Map<string, HarnessCcSession>();
    let hasMore = false;
    for (const target of targets) {
      if (remote.hostStates.value[target.hostId]?.status !== "connected") continue;
      for (const adapter of historyAdapters) {
        const group = remoteGroupsByScan.get(scanKey(target.hostId, adapter, target.cwd));
        if (!group) continue;
        if (group.hasMore) hasMore = true;
        for (const item of group.items) {
          const existing = indexedByEffectiveId.get(item.sessionId);
          if (existing && existing.hostId === group.hostId && sessionAdapter(existing) === group.adapter) {
            emptyCheckedIds.delete(existing.sessionId);
            if (existing.hasHistory !== true) {
              existing.hasHistory = true;
              void api.patchCcSession(existing.sessionId, { hasHistory: true }).catch(() => undefined);
            }
            if (item.title && (!existing.title || isPlaceholderTitle(existing.title))) {
              existing.title = item.title;
              void api.patchCcSession(existing.sessionId, { title: item.title }).catch(() => undefined);
            }
          }
          if (assignedIndexedIds.has(item.sessionId)) continue;
          if (hiddenHistorySet.value.has(hiddenHistoryKey(group.hostId, group.adapter, item.sessionId))) continue;
          if (emptyCheckedIds.has(item.sessionId)) continue;
          const dedupKey = `${group.adapter}:${item.sessionId}`;
          const prev = discovered.get(dedupKey);
          if (prev && prev.updatedAt >= item.modifiedAt) continue;
          discovered.set(dedupKey, {
            sessionId: item.sessionId,
            adapter: group.adapter,
            hostId: group.hostId,
            cwd: item.cwd || group.cwd,
            title: item.title || "",
            project,
            hasHistory: true,
            createdAt: item.modifiedAt,
            updatedAt: item.modifiedAt,
          });
        }
      }
    }
    remoteHistoryByProject[project] = Array.from(discovered.values()).sort((a, b) => b.updatedAt - a.updatedAt);
    remoteHasMoreByProject[project] = hasMore;
  }

  const scheduler = createRemoteHistoryScheduler({
    getHostState: hostId => remote.hostStates.value[hostId],
    onBatchResult: (hostId, limit, epoch, batch, cwdProjects) => {
      const currentEpoch = hostConnectEpoch.get(hostId) ?? 0;
      if (epoch < currentEpoch) return;
      const affectedProjects = new Set<string>();
      for (const group of batch.groups) {
        const cwd = normalizeRemoteCwd(group.cwd);
        const sKey = scanKey(hostId, group.adapter, cwd);
        remoteGroupsByScan.set(sKey, {
          hostId,
          cwd,
          adapter: group.adapter,
          items: group.items,
          hasMore: Boolean(group.hasMore),
        });
        remoteReadableIds[sKey] = {
          ids: new Map(group.items.map(item => [item.sessionId, item.modifiedAt])),
          truncated: Boolean(group.hasMore),
        };
        const tKey = targetKey(hostId, cwd);
        const prev = fetchedLimitByTarget.get(tKey);
        if (!prev || prev.epoch !== epoch || prev.limit < limit) {
          fetchedLimitByTarget.set(tKey, { limit, epoch });
        }
        for (const project of cwdProjects.get(cwd) ?? []) {
          affectedProjects.add(project);
        }
      }
      for (const project of affectedProjects) {
        rebuildProjectRemoteHistory(project);
      }
    },
  });

  // 监听主机连接状态切换：新连上递增连接代次，断开时取消排队并清理该主机缓存。
  watch(
    () =>
      Object.entries(remote.hostStates.value)
        .map(([id, st]) => `${id}:${st.status}`)
        .sort()
        .join(","),
    () => {
      const currentHosts = new Set(Object.keys(remote.hostStates.value));
      for (const hostId of new Set([...prevHostStatus.keys(), ...currentHosts])) {
        const nextStatus = remote.hostStates.value[hostId]?.status ?? "disconnected";
        const prevStatus = prevHostStatus.get(hostId);
        if (nextStatus === prevStatus) continue;
        prevHostStatus.set(hostId, nextStatus);
        if (nextStatus === "connected") {
          hostConnectEpoch.set(hostId, (hostConnectEpoch.get(hostId) ?? 0) + 1);
        } else {
          scheduler.cancelHost(hostId);
          for (const item of sessions.value) {
            if (item.hostId === hostId && !reattachSeen.has(item.sessionId)) {
              clearReattachRetry(item.sessionId);
            }
          }
          for (const key of Array.from(fetchedLimitByTarget.keys())) {
            if (key.startsWith(`${hostId}|`)) fetchedLimitByTarget.delete(key);
          }
          for (const key of Array.from(inflightLimitByTarget.keys())) {
            if (key.startsWith(`${hostId}|`)) inflightLimitByTarget.delete(key);
          }
          for (const key of Array.from(remoteGroupsByScan.keys())) {
            if (key.startsWith(`${hostId}|`)) remoteGroupsByScan.delete(key);
          }
          for (const key of Object.keys(remoteReadableIds)) {
            if (key.startsWith(`${hostId}|`)) delete remoteReadableIds[key];
          }
          for (const [project, targets] of projectTargetList) {
            if (targets.some(item => item.hostId === hostId)) {
              rebuildProjectRemoteHistory(project);
            }
          }
        }
      }
    },
    { immediate: true },
  );

  /**
   * 按已绑定工作区同步远端可读主会话：连上远程主机后默认每个绑定工作区只验证前 10 条主会话（已由用户展开的工程沿用展开条数），
   * 按主机与工作区分组批量验证，当前激活工程优先调度，其余按主机实时连接状况自适应并发。
   */
  function syncBoundHistories(
    entries: readonly BoundWorkspaceEntry[],
    options: { activeProject?: string; force?: boolean } = {},
  ) {
    const nextByProject = new Map<string, RemoteHistoryTarget[]>();
    for (const entry of entries) {
      const cwd = normalizeRemoteCwd(entry.cwd);
      if (!entry.project || !entry.hostId || !cwd.startsWith("/")) continue;
      let list = nextByProject.get(entry.project);
      if (!list) {
        list = [];
        nextByProject.set(entry.project, list);
      }
      if (!list.some(item => item.hostId === entry.hostId && item.cwd === cwd)) {
        list.push({ hostId: entry.hostId, cwd });
      }
    }

    // 清理已不再有任何绑定工作区的工程缓存（已手动展开过的工程保留其目标直至显式清除或主机断开）。
    for (const project of Array.from(projectTargetList.keys())) {
      if (!nextByProject.has(project) && !expandedProjects.has(project)) {
        projectTargetList.delete(project);
        remoteHistoryByProject[project] = [];
        remoteHasMoreByProject[project] = false;
      }
    }

    for (const [project, targets] of nextByProject) {
      // 保留用户展开工程时额外纳入的目录目标，同时并入最新绑定工作区。
      if (expandedProjects.has(project)) {
        const merged = [...targets];
        for (const old of projectTargetList.get(project) ?? []) {
          if (!merged.some(item => item.hostId === old.hostId && item.cwd === old.cwd)) {
            merged.push(old);
          }
        }
        projectTargetList.set(project, merged);
      } else {
        projectTargetList.set(project, targets);
      }
      rebuildProjectRemoteHistory(project);
    }

    if (options.force) {
      fetchedLimitByTarget.clear();
      inflightLimitByTarget.clear();
    }

    for (const [project, targets] of projectTargetList) {
      const limit = expandedProjects.has(project) ? remoteExpandedHistoryLimit : remoteDefaultHistoryLimit;
      const priority: 0 | 1 = project === options.activeProject ? 0 : 1;
      for (const target of targets) {
        if (remote.hostStates.value[target.hostId]?.status !== "connected") continue;
        const epoch = hostConnectEpoch.get(target.hostId) ?? 1;
        const tKey = targetKey(target.hostId, target.cwd);
        const done = fetchedLimitByTarget.get(tKey);
        if (!options.force && done && done.epoch === epoch && done.limit >= limit) continue;
        const running = inflightLimitByTarget.get(tKey);
        if (!options.force && running && running.epoch === epoch && running.limit >= limit) continue;
        inflightLimitByTarget.set(tKey, { limit, epoch });
        scheduler.enqueue({
          hostId: target.hostId,
          cwd: target.cwd,
          project,
          limit,
          priority,
          epoch,
          onSettled: () => {
            const cur = inflightLimitByTarget.get(tKey);
            if (cur && cur.epoch === epoch && cur.limit <= limit) {
              inflightLimitByTarget.delete(tKey);
            }
          },
        });
      }
    }
  }

  /** 用户在左栏点击某工程的「展开更多」：高优先级按需读取该工程的其余远端主会话。 */
  async function expandProjectHistory(project: string, targets: readonly RemoteHistoryTarget[]) {
    if (!project) return;
    expandedProjects.add(project);
    const merged: RemoteHistoryTarget[] = [...(projectTargetList.get(project) ?? [])];
    for (const target of targets) {
      const cwd = normalizeRemoteCwd(target.cwd);
      if (!target.hostId || !cwd.startsWith("/")) continue;
      if (!merged.some(item => item.hostId === target.hostId && item.cwd === cwd)) {
        merged.push({ hostId: target.hostId, cwd });
      }
    }
    projectTargetList.set(project, merged);

    const pending: Promise<void>[] = [];
    for (const target of merged) {
      if (remote.hostStates.value[target.hostId]?.status !== "connected") continue;
      const epoch = hostConnectEpoch.get(target.hostId) ?? 1;
      const prev = fetchedLimitByTarget.get(targetKey(target.hostId, target.cwd));
      if (prev && prev.epoch === epoch && prev.limit >= remoteExpandedHistoryLimit) continue;
      pending.push(
        new Promise<void>(resolve => {
          scheduler.enqueue({
            hostId: target.hostId,
            cwd: target.cwd,
            project,
            limit: remoteExpandedHistoryLimit,
            priority: 0,
            epoch,
            onSettled: resolve,
          });
        }),
      );
    }

    if (!pending.length) {
      rebuildProjectRemoteHistory(project);
      return;
    }
    loadingMoreByProject[project] = true;
    try {
      await Promise.all(pending);
    } finally {
      loadingMoreByProject[project] = false;
    }
  }

  function hasMoreForProject(project: string): boolean {
    return Boolean(remoteHasMoreByProject[project]);
  }

  function dispose() {
    disposed = true;
    for (const timer of reattachTimers.values()) clearTimeout(timer);
    reattachTimers.clear();
    reattachInFlight.clear();
    if (reloadTimer) {
      clearTimeout(reloadTimer);
      reloadTimer = undefined;
    }
    for (const id of Array.from(tpsTrackers.keys())) dropTps(id);
    scheduler.dispose();
  }

  /** 判断一条索引会话是否应出现在左栏：只保留确认可读（或正在发送/运行中）的会话，过滤无历史信息的空对话。 */
  function isSessionReadableForRail(session: HarnessCcSession): boolean {
    if (drafts.has(session.sessionId) || unsent.has(session.sessionId)) return true;
    const adapter = sessionAdapter(session);
    const open = isOpen(session);
    const activeRun =
      Boolean(startPhases[session.sessionId]) ||
      pendingFirst.has(session.sessionId) ||
      sendingKeys.has(session.sessionId) ||
      (open && (terminalOf(session)?.agent.state === "working" || terminalOf(session)?.agent.state === "awaitingHuman"));
    if (activeRun) return true;
    if (emptyCheckedIds.has(session.sessionId)) return false;
    if (session.hasHistory === false) return false;
    const scan = remoteReadableIds[scanKey(session.hostId, adapter, session.cwd)];
    if (scan) {
      const effectiveId = session.lastSessionId ?? session.sessionId;
      if (scan.ids.has(effectiveId)) return true;
      // 远端未截断扫描结果里查无此会话，说明远端记录为空或已不存在，左栏不再列出
      // Codex 全局日期目录的近期扫描不证明更早的线程已删除，远端没有 Python 时也保留已有索引。
      if (adapter !== "codex" && !scan.truncated && !open) return false;
    }
    return true;
  }

  /** 左栏历史列表项（合并已索引且可读的会话与从已连接远程主机发现的可读历史会话）。 */
  function historyItemsForProject(project: string): HarnessAgentHistory[] {
    const merged: HarnessCcSession[] = [];
    const seen = new Set<string>();
    for (const item of sessionsForProject(project)) {
      if (!isSessionReadableForRail(item)) continue;
      merged.push(item);
      seen.add(item.sessionId);
      if (item.lastSessionId) seen.add(item.lastSessionId);
    }
    for (const item of remoteHistoryByProject[project] ?? []) {
      const adapter = sessionAdapter(item);
      if (seen.has(item.sessionId)) continue;
      if (hiddenHistorySet.value.has(hiddenHistoryKey(item.hostId, adapter, item.sessionId))) continue;
      if (emptyCheckedIds.has(item.sessionId)) continue;
      if (remote.hostStates.value[item.hostId]?.status !== "connected") continue;
      merged.push(item);
      seen.add(item.sessionId);
    }
    return merged.map(item => {
      const adapter = sessionAdapter(item);
      const written = remoteReadableIds[scanKey(item.hostId, adapter, item.cwd)]?.ids.get(item.lastSessionId ?? item.sessionId) ?? 0;
      return {
        file: tuiFileKey(adapter, item.sessionId),
        name: title(item),
        modified: new Date(Math.max(item.updatedAt, written)).toISOString(),
        messageCount: 1,
        kernel: `tui:${adapter}` as const,
        remoteConnected: isConnected(item),
      };
    });
  }

  // —— 会话记录 ——

  let detach: (() => void) | undefined;
  let attachedTerminal = "";
  let attachedSession = "";
  // 同一 `(sessionId, terminalId)` 正在拉取末页时合并并发请求，避免重复发 SSH 短命令。
  const loadingPages = new Map<string, Promise<void>>();

  /** 一页会话记录：终端开着读终端的，已结束的按索引读；未入索引的远端历史带上主机、适配器与目录线索直读。 */
  function fetchPage(sessionId: string, state: CcConversation, before?: number, limit = initialPageLimit, after?: number) {
    if (!state.ended) return api.conversationPage(state.terminalId, before, limit, after);
    if (isIndexed(sessionId)) return api.ccConversationPage(sessionId, before, limit, after);
    const session = sessionById(sessionId);
    const lookup = session
      ? { hostId: session.hostId, adapter: sessionAdapter(session), cwd: session.cwd || undefined }
      : undefined;
    return api.ccConversationPage(sessionId, before, limit, after, lookup);
  }

  /** 增量追平已有缓存：保留当前画面不闪加载态，仅拉取 `endOffset` 之后的新条目（后端命中内存热缓存时 0 次 SSH）。 */
  function syncDelta(sessionId: string) {
    const state = conversations[sessionId];
    if (!state || !state.path) return loadPage(sessionId);
    const terminalId = state.terminalId;
    const ended = state.ended;
    const key = `${sessionId}|${terminalId}|${ended ? "ended" : "live"}`;
    const inflight = loadingPages.get(key);
    if (inflight) return inflight;
    const after = state.endOffset;
    const prevPath = state.path;
    let job!: Promise<void>;
    job = (async () => {
      try {
        const page = await fetchPage(sessionId, state, undefined, initialPageLimit, after);
        if (conversations[sessionId] !== state || state.terminalId !== terminalId || state.ended !== ended) return;
        state.cachedAt = page.cachedAt ?? 0;
        if (page.path !== prevPath || page.endOffset < after) {
          // 离开期间换了文件（`/clear`、`/resume`）或文件被截断重写：替换成最新末页并递增值代次
          const generation = state.generation + 1;
          Object.assign(state, {
            path: page.path,
            entries: tagged(page.entries, generation),
            startOffset: page.startOffset,
            endOffset: page.endOffset,
            hasMore: page.hasMore,
            meta: mergeMeta({}, page.meta),
            error: "",
            generation,
          });
          inspectConversationEntries(sessionId, state, false);
          return;
        }
        if (page.startOffset !== after && page.startOffset > state.endOffset) {
          // 增量过大或后端热缓存已滑过：后端已回退返回最新末页，整体替换
          Object.assign(state, {
            entries: tagged(page.entries, state.generation),
            startOffset: page.startOffset,
            endOffset: page.endOffset,
            hasMore: page.hasMore,
            meta: mergeMeta(state.meta, page.meta),
            error: "",
          });
          inspectConversationEntries(sessionId, state, false);
          return;
        }
        const fresh = page.entries.filter(entry => entry.offset >= state.endOffset);
        if (fresh.length) state.entries = [...state.entries, ...tagged(fresh, state.generation)];
        state.endOffset = Math.max(state.endOffset, page.endOffset);
        state.meta = mergeMeta(state.meta, page.meta);
        state.error = "";
        inspectConversationEntries(sessionId, state, false);
      } catch {
        // 增量追平失败不影响已有缓存展示；后续推送若出现缺口会自动再追平
      } finally {
        if (loadingPages.get(key) === job) loadingPages.delete(key);
      }
    })();
    loadingPages.set(key, job);
    return job;
  }

  function loadPage(sessionId: string) {
    const state = conversations[sessionId];
    if (!state) return Promise.resolve();
    const terminalId = state.terminalId;
    const key = `${sessionId}|${terminalId}|${state.ended ? "ended" : "live"}`;
    const inflight = loadingPages.get(key);
    if (inflight) return inflight;
    const hostOnline = () => {
      const hostId = sessionById(sessionId)?.hostId;
      return Boolean(hostId && remote.hostStates.value[hostId]?.status === "connected");
    };
    const onlineAtStart = hostOnline();
    state.loading = true;
    let job!: Promise<void>;
    job = (async () => {
      try {
        const page = await fetchPage(sessionId, state);
        if (conversations[sessionId] !== state || state.terminalId !== terminalId) return;
        const generation = state.path && state.path !== page.path ? state.generation + 1 : state.generation;
        Object.assign(state, {
          path: page.path,
          entries: tagged(page.entries, generation),
          startOffset: page.startOffset,
          endOffset: page.endOffset,
          hasMore: page.hasMore,
          meta: mergeMeta(state.meta, page.meta),
          error: "",
          generation,
          cachedAt: page.cachedAt ?? 0,
        });
        inspectConversationEntries(sessionId, state, true);
      } catch (error) {
        // 新会话在首条消息之前没有会话记录：保持空列表，等推送；已结束会话确认无记录时标记为空并从左栏剔除。
        // 主机未连接又没有本机缓存：交给「未连接」提示条，不另报错
        const code = api.errorCode(error);
        const unavailable = code === "TRANSCRIPT_UNAVAILABLE";
        if (unavailable && state.ended && !state.entries.length) markEmptyHistory(sessionId);
        if (!state.entries.length) state.error = unavailable || code === "NOT_CONNECTED" ? "" : api.errorMessage(error, "读取会话记录失败");
      } finally {
        state.loading = false;
        if (loadingPages.get(key) === job) loadingPages.delete(key);
        // 离线读取期间主机连上了：那时 watch 因还在加载而跳过，这里补一次（有内容就向远端追平，没有就重读末页）
        if (!onlineAtStart && state.ended && conversations[sessionId] === state && hostOnline()) {
          void (state.path && state.entries.length ? syncDelta(sessionId) : loadPage(sessionId));
        }
      }
    })();
    loadingPages.set(key, job);
    return job;
  }

  /** 载入更早的一页；`beforeInsert` 在插入前同步调用，供视图记下阅读位置。 */
  async function loadOlder(beforeInsert?: () => void) {
    const sessionId = activeSessionId.value;
    const state = conversations[sessionId];
    if (!state || !state.hasMore || state.loadingOlder) return;
    if (state.cacheBehind && !activeHostConnected.value) return;
    state.loadingOlder = true;
    state.olderFailed = false;
    try {
      const page = await fetchPage(sessionId, state, state.startOffset, olderPageLimit);
      state.cacheBehind = false;
      if (page.path !== state.path) return;
      const known = new Set(state.entries.map(entry => entry.id));
      const older = tagged(page.entries, state.generation).filter(entry => !known.has(entry.id));
      if (activeSessionId.value === sessionId) beforeInsert?.();
      state.entries = [...older, ...state.entries];
      state.startOffset = page.startOffset;
      state.hasMore = page.hasMore;
      state.meta = mergeMeta(page.meta, state.meta);
    } catch (error) {
      // 往前翻失败不影响当前内容；本机缓存还没同步到这里时等连上主机再翻
      if (api.errorCode(error) === "CACHE_BEHIND") state.cacheBehind = true;
      else state.olderFailed = true;
    } finally {
      state.loadingOlder = false;
    }
  }

  function onFeed(sessionId: string, event: ConversationFeedEvent) {
    const state = conversations[sessionId];
    if (!state) return;
    if (event.type === "resync") {
      void (state.path ? syncDelta(sessionId) : loadPage(sessionId));
      return;
    }
    if (event.type === "term.live") {
      if (event.seq >= state.liveSeq) {
        state.liveSeq = event.seq;
        state.live = event.live;
        recordLiveTps(sessionId, event.live);
      }
      return;
    }
    if (switching.has(sessionId)) return;
    if (event.reset) {
      // `/clear`、`/new`、`/resume` 换了会话：后端已把终端交给新会话的索引条目，左栏新起一条、中栏跟过去（§6.2）
      resetTps(sessionId);
      void followReset(sessionId);
      return;
    }
    const wasIncremental = Boolean(state.path && event.fromOffset <= state.endOffset);
    if (!state.path) {
      // 页面还没读到（新会话首条消息前）：推送从文件开头来就直接接上，否则读末页
      if (event.fromOffset !== 0) {
        void loadPage(sessionId);
        return;
      }
      state.path = event.path;
      state.error = "";
    }
    if (event.path !== state.path) {
      // 换了会话记录文件却没收到 `reset`（如事件流重连）：同样按换会话跟随
      void followReset(sessionId);
      return;
    }
    if (event.fromOffset > state.endOffset) {
      void syncDelta(sessionId);
      return;
    }
    const fresh = event.entries.filter(entry => entry.offset >= state.endOffset);
    if (fresh.length) state.entries = [...state.entries, ...tagged(fresh, state.generation)];
    state.endOffset = Math.max(state.endOffset, event.nextOffset);
    state.meta = mergeMeta(state.meta, event.meta);
    if (fresh.length) {
      if (wasIncremental) recordTranscriptTps(sessionId, fresh);
      inspectConversationEntries(sessionId, state, false);
    }
  }

  function attach(sessionId: string, terminalId: string) {
    if (attachedTerminal === terminalId && attachedSession === sessionId && detach) return;
    detach?.();
    attachedTerminal = terminalId;
    attachedSession = sessionId;
    const tracker = tpsTrackers.get(sessionId);
    if (tracker) {
      tracker.lastLiveText = "";
      tracker.lastToolKey = "";
    }
    const existing = conversations[sessionId];
    if (existing && existing.path) {
      // 命中前端内存缓存：立即沿用现有列表不闪加载态，后台只按偏移增量追平
      const changedTerminal = existing.terminalId !== terminalId;
      existing.terminalId = terminalId;
      existing.ended = false;
      if (changedTerminal) {
        existing.live = null;
        existing.liveSeq = 0;
      }
      detach = remote.attachConversation(terminalId, event => onFeed(sessionId, event));
      void syncDelta(sessionId);
      return;
    }
    if (!existing || existing.terminalId !== terminalId) conversations[sessionId] = emptyConversation(terminalId);
    detach = remote.attachConversation(terminalId, event => onFeed(sessionId, event));
    void loadPage(sessionId);
  }

  function release() {
    detach?.();
    detach = undefined;
    attachedTerminal = "";
    attachedSession = "";
  }

  /** 终端已结束的会话：主机连着就按索引读末页（不推送），没连上时读本机缓存（`TV-D20`）；已有内容时保留列表仅补齐末尾增量。 */
  function openEnded(sessionId: string) {
    resetTps(sessionId);
    const existing = conversations[sessionId];
    // 先前读的是本机缓存、现在主机连上了：从缓存末尾接着向远端追平
    const refresh = Boolean(existing?.cachedAt && activeHostConnected.value);
    if (existing?.ended && (existing.loading || (existing.path && !refresh))) return;
    if (existing && existing.path && existing.entries.length) {
      existing.ended = true;
      existing.terminalId = "";
      existing.live = null;
      void syncDelta(sessionId);
      return;
    }
    const state = emptyConversation("");
    state.ended = true;
    conversations[sessionId] = state;
    void loadPage(sessionId);
  }

  /** 当前会话的终端还开着时的终端号（结束了的终端不算）。 */
  const liveTerminalId = computed(() => {
    const session = activeSession.value;
    const terminal = session ? terminalOf(session) : undefined;
    return terminal && (terminal.status === "running" || terminal.status === "reconnecting") ? terminal.terminalId : "";
  });
  const activeHostConnected = computed(() => {
    const hostId = activeSession.value?.hostId;
    return Boolean(hostId && remote.hostStates.value[hostId]?.status === "connected");
  });

  watch(
    () => [activeSessionId.value, liveTerminalId.value, activeHostConnected.value] as const,
    ([sessionId, terminalId, connected]) => {
      if (sessionId && terminalId) {
        attach(sessionId, terminalId);
        return;
      }
      release();
      // 中栏会话（本机索引里的）离线时也读：后端按本机缓存只读回答
      if (sessionId && (connected || isIndexed(sessionId)) && startPhase.value !== "opening") openEnded(sessionId);
    },
    { immediate: true },
  );

  // 标题跟随会话记录与远端标题索引（`ai-title` / `custom-title` / `agy` `conversation_summaries.db`，只回写本机索引，§6.2）
  watch(
    () => [activeSessionId.value, activeConversation.value?.meta.title] as const,
    ([sessionId, metaTitle]) => {
      const session = sessionById(sessionId);
      const next = metaTitle?.trim();
      if (!session || !next || isPlaceholderTitle(next) || next === session.title) return;
      session.title = next;
      if (isIndexed(session.sessionId)) {
        void api.patchCcSession(session.sessionId, { title: next }).catch(() => undefined);
      }
    },
    { immediate: true },
  );

  // 终端跟踪器在后台同步到真实会话标题（屏幕顶分隔线或 JSONL）时，及时回写本机索引，使中栏顶栏、左栏与终端栏保持一致
  watch(
    () => sessions.value.map(item => `${item.sessionId}:${item.lastSessionId ?? ""}:${terminalOf(item)?.agentSessionId ?? ""}:${terminalOf(item)?.title ?? ""}`).join("\n"),
    () => {
      for (const item of sessions.value) {
        const terminal = terminalOf(item);
        // 终端里的 CLI 已换到别的会话、索引还没重读：这个标题属于新会话，不写进原条目
        if (terminal?.agentSessionId && terminal.agentSessionId !== (item.lastSessionId ?? item.sessionId)) continue;
        const next = terminal?.title?.trim();
        if (!next || isPlaceholderTitle(next) || next === item.title) continue;
        if (item.title && !isPlaceholderTitle(item.title) && (next.endsWith("…") || next.endsWith("..."))) continue;
        item.title = next;
        void api.patchCcSession(item.sessionId, { title: next }).catch(() => undefined);
      }
    },
    { immediate: true },
  );

  // —— 发送 ——

  function slashCommand(text: string): string | undefined {
    const trimmed = text.trim().replace(/^／/, "/"); // 中文输入法会打出全角斜杠
    return /^\/[A-Za-z][\w:-]*(\s|$)/.test(trimmed) && !trimmed.includes("\n") ? trimmed : undefined;
  }

  async function compose(terminalId: string, body: HarnessConvCompose): Promise<CcSendResult> {
    try {
      if (terminalsById.value.get(terminalId)?.agent.adapter === "codex") {
        body = { ...body, expectedSessionId: body.expectedSessionId ?? activeSessionId.value };
      }
      return { ok: true, outcome: await api.composeInput(terminalId, body) };
    } catch (error) {
      const code = api.errorCode(error);
      const deliveryUnknown = !["PROMPT_NOT_EMPTY", "AWAITING_HUMAN", "AGENT_BUSY", "TERMINAL_NOT_FOUND", "SESSION_LIMIT"].includes(code);
      return { ok: false, code, message: api.errorMessage(error, "发送失败"), deliveryUnknown };
    }
  }

  function setStartPhase(key: string, phase: CcStartPhase) {
    if (phase) startPhases[key] = phase;
    else delete startPhases[key];
  }

  function warnStartFailure(message: string, code?: string) {
    if (!message) return;
    if (code === "SESSION_LIMIT") toast.warning({ message, duration: 6000, showClose: true });
    else toast.warning(message);
  }

  function validTarget(sessionId: string, terminalId: string) {
    const session = sessionById(sessionId);
    const terminal = session && terminalOf(session);
    return !!session && terminal?.terminalId === terminalId && terminal.status === "running" &&
      terminal.hostId === session.hostId && !switching.has(sessionId) &&
      (!terminal.agentSessionId || terminal.agentSessionId === (session.lastSessionId ?? sessionId));
  }

  /**
   * 中栏发送：工作中按 CC 原生排队发出；斜杠命令原样作为命令发送。
   * `terminalId` 为发起发送时所在会话的终端：上传附件或等 CC 启动期间左栏可能已切到别的会话，不能发给届时选中的会话。
   */
  function send(text: string, options: { sessionId: string; terminalId: string; uploaded?: string[]; files?: string[]; clearPrompt?: boolean }): Promise<CcSendResult> {
    const terminal = terminalsById.value.get(options.terminalId);
    if (!terminal || !validTarget(options.sessionId, options.terminalId)) {
      return Promise.resolve({ ok: false, code: "TERMINAL_NOT_FOUND", message: "原终端已关闭或会话已变化，消息未发送" });
    }
    const command = !options.uploaded?.length && !options.files?.length ? slashCommand(text) : undefined;
    const body: HarnessConvCompose = command
      ? { command, clearPrompt: options.clearPrompt }
      : { message: text, uploaded: options.uploaded, files: options.files, queue: terminal.agent.state === "working", clearPrompt: options.clearPrompt };
    if (terminal.agent.adapter === "codex" || sessionById(options.sessionId)?.adapter === "codex") {
      body.expectedSessionId = options.sessionId;
    }
    return compose(terminal.terminalId, body);
  }

  /** 停止：发 `Escape`（CC 打断当前回合）。 */
  function stop(): Promise<CcSendResult> {
    const terminal = activeTerminal.value;
    if (!terminal) return Promise.resolve({ ok: false, code: "TERMINAL_NOT_FOUND", message: "这个会话的终端已经关闭" });
    return compose(terminal.terminalId, { key: "Escape" });
  }

  function composeActive(body: HarnessConvCompose): Promise<CcSendResult> {
    const terminal = activeTerminal.value;
    if (!terminal) return Promise.resolve({ ok: false, code: "TERMINAL_NOT_FOUND", message: "这个会话的终端已经关闭" });
    return compose(terminal.terminalId, body);
  }

  /** 回答编号菜单（权限卡、提问卡，TV5）：带对话框指纹，画面变了后端返回 `DIALOG_CHANGED`。 */
  function answer(key: string, dialogFingerprint?: string): Promise<CcSendResult> {
    return composeActive({ key, dialogFingerprint });
  }

  /** 往终端面板当前的输入位置打字（搜索、自由回答、补充说明），不回车。 */
  function typeInto(input: string, dialogFingerprint: string): Promise<CcSendResult> {
    return composeActive({ input, dialogFingerprint });
  }

  /** 撤回全部排队中的消息：终端里按 `↑` 取回并清空输入框，文字由中栏放回自己的输入框。 */
  function recallQueued(): Promise<CcSendResult> {
    return composeActive({ recall: true });
  }

  /** 把运行中的命令转到后台（终端里的 `Ctrl+B`）。 */
  function toBackground(): Promise<CcSendResult> {
    return composeActive({ key: "Ctrl+B" });
  }

  /** 切权限模式（§6.6）：后端按 `Shift+Tab` 循环并核对终端页脚。 */
  function setMode(mode: string): Promise<CcSendResult> {
    return composeActive({ mode });
  }

  /** 打开模型选择器：发 `/model`，选择器出现后由实时层带成卡片（`picker: "model"`）。 */
  function openModelPicker(): Promise<CcSendResult> {
    return composeActive({ command: "/model" });
  }

  /** 在模型选择器里选第 `index` 项：后端用方向键移过去再按 `s`，只改本会话，绝不回车（回车会改新会话的默认模型）。 */
  function pickModel(index: number, dialogFingerprint: string): Promise<CcSendResult> {
    return composeActive({ modelPick: index, dialogFingerprint });
  }

  /** 正在直接切换模型或思考强度：期间选择器不在中栏弹卡片。 */
  const switchingModel = ref(false);
  /** 正在按需读取某主机 Claude Code `/usage` 面板：期间暂不把瞬时 `/usage` 浮窗当中栏对话框提示。 */
  const checkingUsageHosts = reactive<Record<string, number>>({});

  function markCheckingUsage(hostId: string, active: boolean) {
    if (!hostId) return;
    if (active) {
      checkingUsageHosts[hostId] = (checkingUsageHosts[hostId] ?? 0) + 1;
    } else {
      const next = (checkingUsageHosts[hostId] ?? 0) - 1;
      if (next <= 0) delete checkingUsageHosts[hostId];
      else checkingUsageHosts[hostId] = next;
    }
  }

  function isCheckingUsage(hostId: string | undefined): boolean {
    return Boolean(hostId && (checkingUsageHosts[hostId] ?? 0) > 0);
  }

  /**
   * 直接切换模型与（或）思考强度（§6.6）：后端打开 `/model`、移到目标、`←` / `→` 调强度、按 `s`（只改本会话）。
   * 成功后状态条立即换成新值（会话记录要到下一条回复才写），并记下这台主机的模型列表。
   */
  async function switchModel(target: { model?: string; effort?: HarnessCcEffort }): Promise<CcSendResult> {
    const session = activeSession.value;
    if (switchingModel.value) return { ok: false, code: "BUSY", message: "正在切换，请稍候" };
    switchingModel.value = true;
    try {
      const result = await composeActive({ switchModel: target });
      if (result.ok && session) {
        const adapter = sessionAdapter(session);
        rememberModels(session.hostId, result.outcome.models ?? [], adapter);
        if (result.outcome.effortLevels !== undefined) {
          rememberModelEfforts(session.hostId, result.outcome.model, result.outcome.effortLevels, adapter);
        }
        const state = conversations[session.sessionId];
        if (state) {
          const unsupported = result.outcome.effortLevels !== undefined && result.outcome.effortLevels.length === 0;
          const nextEffort = unsupported
            ? undefined
            : result.outcome.effort ?? (target.model || target.effort ? undefined : state.meta.effort);
          state.meta = {
            ...mergeMeta(state.meta, { model: result.outcome.model }),
            effort: nextEffort,
          };
        }
      }
      return result;
    } finally {
      switchingModel.value = false;
    }
  }

  // —— 子代理（TV5）：工具结果带 `agentId`，按它读主会话记录旁边子代理自己的记录 ——

  /** 当前会话里工具调用 → 子代理 id。 */
  const agentIds = computed(() => {
    const map = new Map<string, string>();
    for (const entry of activeConversation.value?.entries ?? []) {
      if (entry.kind === "toolResult") {
        const agentId = entry.extra?.agentId;
        if (typeof agentId === "string" && agentId) map.set(entry.toolUseId, agentId);
      } else if (entry.kind === "taskNotification" && entry.taskKind === "subagent" && entry.toolUseId && entry.taskId) {
        map.set(entry.toolUseId, entry.taskId);
      }
    }
    return map;
  });

  /** 按偏移取当前会话文件里某一行的完整条目（不截断，供查看完整子代理 / 后台任务输出）。 */
  async function loadConversationItem(offset: number, index: number): Promise<HarnessConvEntry | null> {
    const terminal = liveTerminalId.value ? activeTerminal.value : undefined;
    if (!terminal) return null;
    return api.conversationItem(terminal.terminalId, offset, index);
  }

  const subagents = reactive<Record<string, CcSubagentView>>({});

  function subagentKey(agentId: string) {
    return `${activeTerminal.value?.terminalId ?? ""}/${agentId}`;
  }

  function subagentOf(agentId: string): CcSubagentView | undefined {
    return subagents[subagentKey(agentId)];
  }

  async function loadSubagent(agentId: string, force = false) {
    const terminal = liveTerminalId.value ? activeTerminal.value : undefined;
    const key = subagentKey(agentId);
    if (!terminal) {
      subagents[key] = { loading: false, error: "终端已结束，续接会话后可查看子代理的记录", entries: [], truncated: false };
      return;
    }
    const existing = subagents[key];
    if (existing && (existing.loading || (!force && !existing.error && existing.entries.length))) return;
    // 写完再从响应式表里取：赋值表达式的值是原始对象，改它不会刷新界面。
    if (!existing) subagents[key] = { loading: false, error: "", entries: [], truncated: false };
    const state = subagents[key]!;
    state.loading = true;
    state.error = "";
    try {
      const result = await api.conversationSubagent(terminal.terminalId, agentId);
      state.entries = result.entries;
      state.truncated = result.truncated;
      state.meta = result.meta;
    } catch (error) {
      state.error = api.errorMessage(error, "读取子代理记录失败");
    } finally {
      state.loading = false;
    }
  }

  // —— 接入已有终端与远端历史（TV5） ——

  /** 主机上开着、里面在运行指定 CLI、还没被中栏认领的终端（右栏手动开的或手动启动的 CC / agy）。 */
  function attachableTerminals(hostId: string, adapter: HarnessCcAdapter = "claudeCode"): HarnessRemoteTerminal[] {
    const claimed = new Set(sessions.value.map(item => item.terminalId).filter(Boolean));
    return remote.terminals.value.filter(item => item.hostId === hostId && item.status === "running" && item.agent.adapter === adapter && !claimed.has(item.terminalId));
  }

  /** 把已开着的终端认作中栏会话（后端按会话记录定位会话 id）。 */
  async function attachTerminal(terminalId: string, project?: string, selectAfter = true): Promise<string | undefined> {
    const mine = selectAfter ? ++selectionSeq : selectionSeq;
    try {
      const session = await api.attachCcSession({ terminalId, project });
      loadSeq += 1;
      sessions.value = [session, ...sessions.value.filter(item => item.sessionId !== session.sessionId && item.terminalId !== terminalId)];
      if (selectAfter && mine === selectionSeq) activeSessionId.value = session.sessionId;
      return session.sessionId;
    } catch (error) {
      warnStartFailure(api.errorMessage(error, "接入这个终端失败"), api.errorCode(error));
      return undefined;
    }
  }

  /** 远端最近的 CC（按目录）或 Antigravity（按主机或按目录）可读历史会话（续接用）。 */
  function history(hostId: string, cwd: string, adapter: HarnessCcAdapter = "claudeCode", filterByCwd?: boolean): Promise<HarnessCcHistory> {
    return api.ccHistory(hostId, cwd, adapter, filterByCwd);
  }

  // —— 新建 ——

  type StartResult = "idle" | "gone" | "timeout" | "removed" | "asking" | "unidentified";

  /**
   * 等 CLI 就绪。`reattached`（接回仍在运行的会话）：工作中也算就绪（照常排队发出），正等人作答则不等，交回给用户先处理；
   * 断开期间它可能已在别处换过会话，所以还要等后端定位到当前会话，由 `validTarget` 核对，迟迟定位不到就不发。
   */
  function waitForStart(sessionId: string, reattached: boolean): Promise<StartResult> {
    return new Promise(resolve => {
      const deadline = setTimeout(() => finish(reattached ? "unidentified" : "timeout"), reattached ? reattachWaitMs : startWaitMs);
      const stopWatch = watch(
        () => {
          const session = sessions.value.find(item => item.sessionId === sessionId);
          return { exists: Boolean(session), hasHistory: session?.hasHistory !== false, terminal: session ? terminalOf(session) : undefined };
        },
        ({ exists, hasHistory, terminal }) => {
          if (!exists) {
            finish("removed");
            return;
          }
          if (!terminal) return;
          if (terminal.status === "ended" || terminal.agent.state === "ended") finish("gone");
          else if (terminal.agent.state === "idle" || (reattached && terminal.agent.state === "working")) {
            if (!reattached || !hasHistory || terminal.agentSessionId) finish("idle");
          }
          else if (terminal.agent.state === "awaitingHuman") {
            if (reattached) finish("asking");
            else setStartPhase(sessionId, "blocked");
          }
          else if (startPhases[sessionId] === "blocked") setStartPhase(sessionId, "waiting");
        },
        { immediate: true },
      );
      function finish(result: StartResult) {
        clearTimeout(deadline);
        queueMicrotask(() => stopWatch());
        resolve(result);
      }
    });
  }

  /** 续接被拒（`CC_SESSION_ALIVE`）时接回索引里这个会话的受管终端；索引里找不到它的 tmux 会话名时返回 `undefined`。 */
  async function reattachAlive(hostId: string, resume: string | undefined): Promise<{ session: HarnessCcSession } | { failure: unknown } | undefined> {
    const target = sessions.value.find(item => item.hostId === hostId && item.tmuxSession && (item.sessionId === resume || item.lastSessionId === resume));
    if (!target?.tmuxSession) return undefined;
    try {
      const terminal = await attachManaged(target, target.tmuxSession);
      // 等待期间索引可能已重读：以现在的条目为准，并先记下终端号（后端随下次重读认领）
      const session = sessionById(target.sessionId) ?? target;
      session.terminalId = terminal.terminalId;
      return { session };
    } catch (failure) {
      return { failure };
    }
  }

  /**
   * 在所选主机与远端目录新开受管 tmux 终端运行 CC 或 agy，等它空闲后经 compose 发出第一条消息（§6.2）。
   * 续接的会话其实还在远端运行（`CC_SESSION_ALIVE`，断开后没接回）时改为接回它的终端，就绪后再发。
   * 主机须已连接（连接流程与指纹确认由调用方处理）。返回新会话 id；失败时经顶部提醒提示原因。
   */
  async function create(input: {
    hostId: string;
    cwd: string;
    adapter?: HarnessCcAdapter;
    project?: string;
    text: string;
    resume?: string;
    /** 续接远端发现的历史会话时沿用其既有标题。 */
    title?: string;
    /** 续接的是索引或发现列表里的哪个会话（左栏里它被新条目替换）。 */
    replaces?: string;
    launch?: CcLaunchChoice;
    /** 终端开好后上传附件，返回远端路径。 */
    upload?: (terminalId: string) => Promise<string[]>;
    /** 会话已建好、第一条消息却没发出去（启动超时、CLI 已退出、上传或发送失败）时调用，调用方把消息放回这个会话的草稿。 */
    onUnsent?: (sessionId: string, deliveryUnknown?: boolean) => void;
  }): Promise<string | undefined> {
    const adapter = input.adapter ?? "claudeCode";
    const cliName = adapter === "codex" ? "Codex" : adapter === "agy" ? "Antigravity" : "Claude Code";
    const mine = ++selectionSeq;
    const openingKey = input.replaces ?? activeSessionId.value;
    setStartPhase(openingKey, "opening");
    let session: HarnessCcSession;
    let reattached = false;
    try {
      session = await api.createCcSession({
        hostId: input.hostId,
        cwd: input.cwd,
        adapter,
        project: input.project,
        resume: input.resume,
        model: adapter === "codex" ? undefined : launchModel(input.launch?.model, adapter),
        effort: adapter === "codex" ? undefined : input.launch?.effort,
      });
    } catch (error) {
      const alive = api.errorCode(error) === "CC_SESSION_ALIVE" ? await reattachAlive(input.hostId, input.resume) : undefined;
      if (!alive) {
        setStartPhase(openingKey, "");
        warnStartFailure(api.errorMessage(error, `在远端启动 ${cliName} 失败`), api.errorCode(error));
        return undefined;
      }
      if ("failure" in alive) {
        setStartPhase(openingKey, "");
        warnStartFailure(`接回远端会话失败：${api.errorMessage(alive.failure, "请稍后再试")}`, api.errorCode(alive.failure));
        return undefined;
      }
      session = alive.session;
      reattached = true;
      if (input.launch?.model || input.launch?.effort) toast.info("远端会话仍在运行，已接回，模型与思考强度沿用原会话");
    }
    setStartPhase(openingKey, "");
    if (input.resume) {
      unhideHistoryEntries([hiddenHistoryKey(input.hostId, adapter, input.resume), hiddenHistoryKey(input.hostId, adapter, session.sessionId)]);
      emptyCheckedIds.delete(input.resume);
      emptyCheckedIds.delete(session.sessionId);
    }
    if (!session.title && input.title?.trim()) {
      session.title = input.title.trim();
      void api.patchCcSession(session.sessionId, { title: session.title }).catch(() => undefined);
    }
    removeDiscovered(session.sessionId);
    if (input.replaces) removeDiscovered(input.replaces);
    const key = session.sessionId;
    if (input.replaces && input.replaces !== session.sessionId) {
      dropTps(input.replaces);
      delete conversations[input.replaces];
    }
    loadSeq += 1;
    sessions.value = [session, ...sessions.value.filter(item => item.sessionId !== session.sessionId && item.sessionId !== input.replaces)];
    if (input.replaces && input.replaces !== key) replaceSession(input.replaces, key);
    if (mine === selectionSeq) activeSessionId.value = session.sessionId;
    void remote.refresh();
    if (!input.text.trim() && !input.upload) return session.sessionId;
    pendingFirst.set(key, input.text);
    setStartPhase(key, "waiting");
    try {
      const started = await waitForStart(key, reattached);
      if (started === "removed") {
        if (replacements.has(key)) input.onUnsent?.(key);
        return key;
      }
      const terminalId = session.terminalId;
      // 首次线程认领可能早于终端索引的延迟刷新。重读后仍由 validTarget 核对原绑定。
      const syncFirstThread = async () => {
        if (adapter !== "codex" || input.resume || !terminalId) return;
        const current = sessionById(key);
        const thread = terminalsById.value.get(terminalId)?.agentSessionId;
        if (current?.terminalId === terminalId && !current.lastSessionId && thread && thread !== key) {
          await load();
        }
      };
      if (started === "idle") await syncFirstThread();
      if (started !== "idle" || !terminalId || !validTarget(key, terminalId)) {
        warnStartFailure(
          started === "timeout" ? `等待 ${cliName} 启动超时，请在终端里查看`
            : started === "unidentified" ? `已接回远端终端，但还没确认 ${cliName} 当前所在的会话，消息未发送`
            : started === "asking" ? `${cliName} 正在等待作答，请先处理后再发送`
            : "原终端已关闭或会话已变化，消息未发送",
        );
        input.onUnsent?.(key);
        return key;
      }
      setStartPhase(key, "sending");
      let uploaded: string[] = [];
      try {
        uploaded = input.upload ? await input.upload(terminalId) : [];
      } catch (error) {
        if (!api.isTransferCancelled(error)) warnStartFailure(api.errorMessage(error, "上传附件失败"), api.errorCode(error));
        input.onUnsent?.(key);
        return key;
      }
      if (input.upload) await syncFirstThread();
      const result = await send(input.text, { sessionId: key, terminalId, uploaded });
      if (!result.ok) {
        warnStartFailure(result.message, result.code);
        input.onUnsent?.(key, result.deliveryUnknown);
      }
      return key;
    } finally {
      setStartPhase(key, "");
      pendingFirst.delete(key);
    }
  }

  /** 正在「打开终端」的会话（同一会话同时只续接一次）。 */
  const openingTerminals = new Map<string, Promise<{ sessionId: string; hostId: string; terminalId: string } | undefined>>();

  /** 续接已结束的会话（含从远端历史发现的只读会话）：在原主机与目录以 `--resume` / `--conversation`（换文件后取最新的 id）开新终端，可带消息与新的模型、思考强度。 */

  function resume(sessionId: string, input: { text?: string; launch?: CcLaunchChoice; upload?: (terminalId: string) => Promise<string[]>; onUnsent?: (sessionId: string, deliveryUnknown?: boolean) => void } = {}) {
    const session = sessionById(sessionId);
    if (!session) return Promise.resolve(undefined);
    return create({
      hostId: session.hostId,
      cwd: session.cwd,
      adapter: sessionAdapter(session),
      project: session.project,
      text: input.text ?? "",
      resume: session.lastSessionId ?? session.sessionId,
      title: session.title || undefined,
      replaces: session.sessionId,
      launch: input.launch,
      upload: input.upload,
      onUnsent: input.onUnsent,
    });
  }

  /**
   * 「打开终端」（`TV-D19`）：终端开着就直接给出它；已结束的会话与远端历史会话先在原主机与目录续接（不带消息），再给出新开的终端。
   * 主机未连接时返回 `undefined`（由调用方提示连接）。
   */
  function openInTerminal(sessionId: string, launch?: CcLaunchChoice): Promise<{ sessionId: string; hostId: string; terminalId: string } | undefined> {
    // 连点或左栏与横幅同时点：同一会话只续接一次
    const pending = openingTerminals.get(sessionId);
    if (pending) return pending;
    const job = openTerminalOnce(sessionId, launch).finally(() => openingTerminals.delete(sessionId));
    openingTerminals.set(sessionId, job);
    return job;
  }

  async function openTerminalOnce(sessionId: string, launch?: CcLaunchChoice): Promise<{ sessionId: string; hostId: string; terminalId: string } | undefined> {
    const session = sessionById(sessionId);
    if (!session) return undefined;
    const terminal = terminalOf(session);
    if (terminal && isOpen(session)) return { sessionId, hostId: session.hostId, terminalId: terminal.terminalId };
    if (remote.hostStates.value[session.hostId]?.status !== "connected") return undefined;
    // 没带选择（左栏菜单）时沿用这个会话上次启动选的模型与思考强度
    const effort = harnessCcEfforts.find(item => item === session.effort);
    const resumed = await resume(sessionId, { launch: launch ?? { model: session.model, effort } });
    const terminalId = resumed ? sessionById(resumed)?.terminalId : undefined;
    return resumed && terminalId ? { sessionId: resumed, hostId: session.hostId, terminalId } : undefined;
  }

  function select(sessionId: string) {
    selectionSeq += 1;
    activeSessionId.value = sessionId;
  }

  function clearActive() {
    selectionSeq += 1;
    activeSessionId.value = "";
  }

  function cancelPendingSelect() {
    selectionSeq += 1;
  }

  async function remove(sessionId: string, kill: boolean) {
    const target = sessionById(sessionId);
    const indexed = isIndexed(sessionId);
    if (indexed) {
      await api.deleteCcSession(sessionId, kill ? "kill" : "detach");
      loadSeq += 1;
      sessions.value = sessions.value.filter(item => item.sessionId !== sessionId);
    }
    if (target) {
      const adapter = sessionAdapter(target);
      const keys = [hiddenHistoryKey(target.hostId, adapter, target.sessionId)];
      if (target.lastSessionId) keys.push(hiddenHistoryKey(target.hostId, adapter, target.lastSessionId));
      hideHistoryEntries(keys);
    }
    removeDiscovered(sessionId);
    dropTps(sessionId);
    clearReattachRetry(sessionId);
    reattachInFlight.delete(sessionId);
    reattachSeen.delete(sessionId);
    pendingFirst.delete(sessionId);
    delete startPhases[sessionId];
    sendingKeys.delete(sessionId);
    delete conversations[sessionId];
    drafts.delete(sessionId);
    unsent.delete(sessionId);
    for (const [key, value] of replacements) if (key === sessionId || value === sessionId) replacements.delete(key);
    if (activeSessionId.value === sessionId) clearActive();
  }

  return {
    sessions, remoteHistoryByProject, remoteHasMoreByProject, loadingMoreByProject, loaded, activeSessionId, activeSession, activeTerminal, activeConversation, conversations,
    startPhase, sendingKeys, drafts, unsent, replacements, draftTarget, validTarget, pendingFirst, inTurn, runningFileKeys,
    load, syncBoundHistories, expandProjectHistory, hasMoreForProject, dispose,
    select, clearActive, cancelPendingSelect, remove, create, resume, openInTerminal, send, stop, answer, setMode, openModelPicker, pickModel, switchModel, switchingModel, markCheckingUsage, isCheckingUsage, loadOlder,
    typeInto, recallQueued, toBackground, agentIds, subagentOf, loadSubagent, loadConversationItem, attachableTerminals, attachTerminal, history, liveTerminalId, activeHostConnected, liveTps,
    terminalOf, sessionById, isIndexed, isOpen, isDetached, isConnected, title, sessionsForProject, historyItemsForProject,
  };
}

export type CcStore = ReturnType<typeof createCcStore>;
